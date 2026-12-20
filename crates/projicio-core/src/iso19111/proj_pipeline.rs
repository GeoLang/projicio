// adapted from PROJ src/iso19111/io.cpp (PROJStringSyntaxParser, PROJStringFormatter::startInversion, stopInversion, toString, getUsedGridNames and requiresPerCoordinateInputTime) (MIT), see LICENSES/PROJ-MIT.txt

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use super::proj_string::words_with_whole_title;
use super::projjson::proj_to_string;
use super::wkt::as_double;
use crate::{Error, ProjErrorCode};

const UNITCONVERT_HORIZONTAL_KEYS: [&str; 2] = ["xy_in", "xy_out"];
const UNITCONVERT_VERTICAL_KEYS: [&str; 2] = ["z_in", "z_out"];
const UNITCONVERT_THREE_DIMENSIONAL_KEYS: [&str; 4] = ["xy_in", "z_in", "xy_out", "z_out"];

#[derive(Debug, Clone)]
pub(crate) struct StepParameter {
    pub(crate) key: String,
    // io.cpp Step::KeyValue holds an empty value for a parameter written without '='
    pub(crate) value: String,
    // param.cpp pj_param marks the parameter it finds as used, and every clone of a parameter shares the mark
    used: Arc<AtomicBool>,
}

impl StepParameter {
    pub(crate) fn new(key: &str, value: &str) -> Self {
        Self {
            key: key.to_string(),
            value: value.to_string(),
            used: Arc::new(AtomicBool::new(false)),
        }
    }

    pub(crate) fn mark_used(&self) {
        self.used.store(true, Ordering::Relaxed);
    }

    pub(crate) fn is_used(&self) -> bool {
        self.used.load(Ordering::Relaxed)
    }
}

impl PartialEq for StepParameter {
    fn eq(&self, other: &Self) -> bool {
        self.key == other.key && self.value == other.value
    }
}

impl Eq for StepParameter {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PipelineStep {
    pub(crate) name: String,
    pub(crate) inverted: bool,
    pub(crate) parameters: Vec<StepParameter>,
}

impl PipelineStep {
    pub(crate) fn value(&self, key: &str) -> Option<&str> {
        let parameter = self
            .parameters
            .iter()
            .find(|parameter| parameter.key == key)?;
        parameter.mark_used();
        Some(parameter.value.as_str())
    }

    pub(crate) fn has(&self, key: &str) -> bool {
        self.value(key).is_some()
    }

    pub(crate) fn has_only(&self, key: &str, value: &str) -> bool {
        matches!(self.parameters.as_slice(), [parameter] if parameter.key == key && parameter.value == value)
    }
}

fn refused(text: &str, reason: &str) -> Error {
    Error::Factory {
        kind: "PROJ-based operation",
        code: text.to_string(),
        reason: reason.to_string(),
    }
}

fn wrong_syntax(text: &str, reason: &str) -> Error {
    // pipeline.cpp, and c_api.cpp proj_create for a string that is no PROJ string, refuse with this error code
    Error::Proj {
        code: ProjErrorCode::InvalidOpWrongSyntax,
        reason: format!("{text}: {reason}"),
    }
}

fn parameter(word: &str) -> StepParameter {
    let (key, value) = word.split_once('=').unwrap_or((word, ""));
    StepParameter::new(key, value)
}

pub(crate) fn parse_pipeline(text: &str) -> Result<Vec<PipelineStep>, Error> {
    // io.cpp PROJStringSyntaxParser, without +init= steps and parameters given to every step
    let words = words_with_whole_title(text)?;
    let is_title = |word: &str| word.starts_with("title=");
    if let Some(word) = words.iter().find(|word| word.starts_with("init=")) {
        return Err(refused(text, &format!("+{word} is not supported")));
    }
    if !words.iter().any(|word| word == "proj=pipeline") {
        let mut step = PipelineStep {
            name: String::new(),
            inverted: false,
            parameters: Vec::new(),
        };
        for word in words
            .iter()
            .filter(|word| *word != "step" && !is_title(word))
        {
            match word.strip_prefix("proj=") {
                Some(name) if step.name.is_empty() => step.name = name.to_string(),
                _ if word == "inv" => step.inverted = true,
                _ => step.parameters.push(parameter(word)),
            }
        }
        if step.name.is_empty() && words.first().is_some_and(|word| is_title(word)) {
            // init.cpp refuses a string that starts with +title= and has no +proj= with this error code
            return Err(Error::Proj {
                code: ProjErrorCode::InvalidOpMissingArg,
                reason: format!("{text}: it names no +proj= step"),
            });
        }
        if step.name.is_empty() {
            return Err(wrong_syntax(text, "it names no +proj= step"));
        }
        return Ok(vec![step]);
    }
    let mut steps: Vec<PipelineStep> = Vec::new();
    let mut in_pipeline = false;
    let mut inverted_globally = false;
    for word in &words {
        if word == "proj=pipeline" {
            if in_pipeline {
                return Err(wrong_syntax(text, "nested pipeline not supported"));
            }
            in_pipeline = true;
            continue;
        }
        if word == "step" {
            if !in_pipeline {
                return Err(wrong_syntax(text, "+step found outside pipeline"));
            }
            steps.push(PipelineStep {
                name: String::new(),
                inverted: false,
                parameters: Vec::new(),
            });
            continue;
        }
        // io.cpp PROJStringSyntaxParser keeps a +title= after +proj=pipeline as a parameter
        if !in_pipeline && is_title(word) {
            continue;
        }
        let Some(step) = steps.last_mut() else {
            if word == "inv" {
                inverted_globally = true;
                continue;
            }
            return Err(refused(
                text,
                &format!(
                    "+{word} before the first step applies to every step, which is not supported"
                ),
            ));
        };
        match word.strip_prefix("proj=") {
            Some(name) if step.name.is_empty() => step.name = name.to_string(),
            _ if word == "inv" => step.inverted = true,
            _ => step.parameters.push(parameter(word)),
        }
    }
    if inverted_globally {
        // PROJStringSyntaxParser reverses and inverts the steps of a leading +inv, and leaves their omit_fwd and omit_inv as written
        steps.reverse();
        for step in &mut steps {
            step.inverted = !step.inverted;
        }
    }
    if steps.iter().any(|step| step.name.is_empty()) {
        return Err(wrong_syntax(text, "a step names no +proj="));
    }
    Ok(steps)
}

fn inverted_steps(steps: Vec<PipelineStep>) -> Vec<PipelineStep> {
    // io.cpp PROJStringFormatter::stopInversion
    steps
        .into_iter()
        .rev()
        .map(|mut step| {
            step.inverted = !step.inverted;
            for parameter in &mut step.parameters {
                parameter.key = match parameter.key.as_str() {
                    "omit_fwd" => "omit_inv".to_string(),
                    "omit_inv" => "omit_fwd".to_string(),
                    _ => std::mem::take(&mut parameter.key),
                };
            }
            step
        })
        .collect()
}

pub(crate) fn inverted_pipeline_text(text: &str) -> Result<String, Error> {
    // projbasedoperation.cpp PROJBasedOperation::inverse ingests the string between startInversion and stopInversion and writes it with toString
    Ok(written(inverted_steps(parse_pipeline(text)?)))
}

fn is_zero_helmert(step: &PipelineStep) -> bool {
    let equals = |index: usize, key: &str, value: &str| {
        step.parameters[index].key == key && step.parameters[index].value == value
    };
    let count = step.parameters.len();
    step.name == "helmert"
        && (count == 3 || count == 8)
        && equals(0, "x", "0")
        && equals(1, "y", "0")
        && equals(2, "z", "0")
        && (count == 3
            || (equals(3, "rx", "0")
                && equals(4, "ry", "0")
                && equals(5, "rz", "0")
                && equals(6, "s", "0")
                && step.parameters[7].key == "convention"))
}

fn swap_values(step: &mut PipelineStep, first: usize, second: usize) {
    let value = std::mem::take(&mut step.parameters[first].value);
    step.parameters[first].value = std::mem::replace(&mut step.parameters[second].value, value);
}

fn keys_are(step: &PipelineStep, keys: &[&str]) -> bool {
    step.parameters.len() == keys.len()
        && step
            .parameters
            .iter()
            .zip(keys)
            .all(|(parameter, key)| parameter.key == *key)
}

fn without_inversion(step: &mut PipelineStep) {
    // io.cpp PROJStringFormatter::toString writes these inverted steps as their forward equivalent
    if step.name == "axisswap"
        && (step.has_only("order", "2,1")
            || step.has_only("order", "1,-2")
            || step.has_only("order", "1,2,-3"))
    {
        step.inverted = false;
    } else if step.name == "axisswap" && step.has_only("order", "2,-1") {
        step.inverted = false;
        step.parameters[0].value = "-2,1".to_string();
    } else if step.name == "unitconvert"
        && (keys_are(step, &UNITCONVERT_HORIZONTAL_KEYS)
            || keys_are(step, &UNITCONVERT_VERTICAL_KEYS))
    {
        swap_values(step, 0, 1);
        step.inverted = false;
    } else if step.name == "unitconvert" && keys_are(step, &UNITCONVERT_THREE_DIMENSIONAL_KEYS) {
        swap_values(step, 0, 2);
        swap_values(step, 1, 3);
        step.inverted = false;
    } else if step.name == "set" {
        step.inverted = false;
    }
}

enum PairRewrite {
    Unchanged,
    ResumeAt(usize),
    StopPass,
}

type PairRule = fn(&mut Vec<PipelineStep>, usize) -> PairRewrite;

fn removed_previous_and_current(steps: &mut Vec<PipelineStep>, current: usize) -> PairRewrite {
    steps.drain(current - 1..=current);
    // io.cpp deletePrevAndCurIter resumes one pair before the removed steps, and never before the second step
    PairRewrite::ResumeAt(current.saturating_sub(2).max(1))
}

fn removed_previous(steps: &mut Vec<PipelineStep>, current: usize) -> PairRewrite {
    steps.remove(current - 1);
    // io.cpp deletePrevIter resumes where deletePrevAndCurIter does
    PairRewrite::ResumeAt(current.saturating_sub(2).max(1))
}

fn removed_current(steps: &mut Vec<PipelineStep>, current: usize) -> PairRewrite {
    steps.remove(current);
    PairRewrite::ResumeAt(current)
}

fn internal_longlat_with_ellipsoid_only(
    steps: &mut Vec<PipelineStep>,
    current: usize,
) -> PairRewrite {
    let step = &steps[current];
    if current + 1 < steps.len() && step.name == "longlat" && keys_are(step, &["ellps"]) {
        return removed_current(steps, current);
    }
    PairRewrite::Unchanged
}

fn push_and_pop_of_one_value(steps: &mut Vec<PipelineStep>, current: usize) -> PairRewrite {
    let (previous, step) = (&steps[current - 1], &steps[current]);
    let names = [previous.name.as_str(), step.name.as_str()];
    if (names == ["push", "pop"] || names == ["pop", "push"])
        && !previous.inverted
        && !step.inverted
        && previous.parameters.len() == 1
        && step.parameters.len() == 1
        && previous.parameters[0].key == step.parameters[0].key
    {
        return removed_previous_and_current(steps, current);
    }
    PairRewrite::Unchanged
}

fn unitconvert_values<'a>(step: &'a PipelineStep, keys: &[&str]) -> Option<Vec<&'a str>> {
    (step.name == "unitconvert" && !step.inverted && keys_are(step, keys)).then(|| {
        step.parameters
            .iter()
            .map(|parameter| parameter.value.as_str())
            .collect()
    })
}

fn unitconvert_parameters(keys: &[&str], values: &[&str]) -> Vec<StepParameter> {
    keys.iter()
        .zip(values)
        .map(|(key, value)| StepParameter::new(key, value))
        .collect()
}

fn unitconvert_and_its_inverse(steps: &mut Vec<PipelineStep>, current: usize) -> PairRewrite {
    for keys in [
        &UNITCONVERT_HORIZONTAL_KEYS[..],
        &UNITCONVERT_VERTICAL_KEYS[..],
        &UNITCONVERT_THREE_DIMENSIONAL_KEYS[..],
    ] {
        let (Some(previous), Some(values)) = (
            unitconvert_values(&steps[current - 1], keys),
            unitconvert_values(&steps[current], keys),
        ) else {
            continue;
        };
        let half = keys.len() / 2;
        let inverse =
            (0..keys.len()).all(|index| values[index] == previous[(index + half) % keys.len()]);
        if inverse {
            return removed_previous_and_current(steps, current);
        }
    }
    PairRewrite::Unchanged
}

fn horizontal_and_vertical_unitconvert(
    steps: &mut Vec<PipelineStep>,
    current: usize,
) -> PairRewrite {
    let (previous, step) = (&steps[current - 1], &steps[current]);
    let horizontal = unitconvert_values(previous, &UNITCONVERT_HORIZONTAL_KEYS)
        .or_else(|| unitconvert_values(step, &UNITCONVERT_HORIZONTAL_KEYS));
    let vertical = unitconvert_values(step, &UNITCONVERT_VERTICAL_KEYS)
        .or_else(|| unitconvert_values(previous, &UNITCONVERT_VERTICAL_KEYS));
    let (Some(horizontal), Some(vertical)) = (horizontal, vertical) else {
        return PairRewrite::Unchanged;
    };
    let parameters = unitconvert_parameters(
        &UNITCONVERT_THREE_DIMENSIONAL_KEYS,
        &[horizontal[0], vertical[0], horizontal[1], vertical[1]],
    );
    steps[current].parameters = parameters;
    removed_previous(steps, current)
}

fn horizontal_unitconvert_undoing_three_dimensional(
    steps: &mut Vec<PipelineStep>,
    current: usize,
) -> PairRewrite {
    let (previous, step) = (&steps[current - 1], &steps[current]);
    let pair = unitconvert_values(step, &UNITCONVERT_THREE_DIMENSIONAL_KEYS)
        .zip(unitconvert_values(previous, &UNITCONVERT_HORIZONTAL_KEYS))
        .or_else(|| {
            unitconvert_values(previous, &UNITCONVERT_THREE_DIMENSIONAL_KEYS)
                .zip(unitconvert_values(step, &UNITCONVERT_HORIZONTAL_KEYS))
        });
    let Some((three_dimensional, horizontal)) = pair else {
        return PairRewrite::Unchanged;
    };
    if three_dimensional[0] != horizontal[1] || three_dimensional[2] != horizontal[0] {
        return PairRewrite::Unchanged;
    }
    if three_dimensional[1] == three_dimensional[3] {
        return removed_previous_and_current(steps, current);
    }
    let parameters = unitconvert_parameters(
        &UNITCONVERT_VERTICAL_KEYS,
        &[three_dimensional[1], three_dimensional[3]],
    );
    steps[current].parameters = parameters;
    removed_previous(steps, current)
}

struct UnitconvertMerge {
    previous_keys: &'static [&'static str],
    current_keys: &'static [&'static str],
    applies: fn(&[&str], &[&str]) -> bool,
    merged: for<'a> fn(&[&'a str], &[&'a str]) -> [&'a str; 4],
}

// io.cpp PROJStringFormatter::toString writes each of these unitconvert pairs as one xy and z unitconvert, in this order
static UNITCONVERT_MERGES: [UnitconvertMerge; 5] = [
    UnitconvertMerge {
        previous_keys: &UNITCONVERT_THREE_DIMENSIONAL_KEYS,
        current_keys: &UNITCONVERT_VERTICAL_KEYS,
        applies: |previous, current| previous[3] == current[0],
        merged: |previous, current| [previous[0], previous[1], previous[2], current[1]],
    },
    UnitconvertMerge {
        previous_keys: &UNITCONVERT_VERTICAL_KEYS,
        current_keys: &UNITCONVERT_THREE_DIMENSIONAL_KEYS,
        applies: |previous, current| previous[1] == current[1],
        merged: |previous, current| [current[0], previous[0], current[2], current[3]],
    },
    UnitconvertMerge {
        previous_keys: &UNITCONVERT_THREE_DIMENSIONAL_KEYS,
        current_keys: &UNITCONVERT_HORIZONTAL_KEYS,
        applies: |previous, current| previous[2] == current[0],
        merged: |previous, current| [previous[0], previous[1], current[1], previous[3]],
    },
    UnitconvertMerge {
        previous_keys: &UNITCONVERT_THREE_DIMENSIONAL_KEYS,
        current_keys: &UNITCONVERT_THREE_DIMENSIONAL_KEYS,
        applies: |previous, current| previous[2] == current[0] && current[1] == current[3],
        merged: |previous, current| [previous[0], previous[1], current[2], previous[3]],
    },
    UnitconvertMerge {
        previous_keys: &UNITCONVERT_THREE_DIMENSIONAL_KEYS,
        current_keys: &UNITCONVERT_THREE_DIMENSIONAL_KEYS,
        applies: |previous, current| previous[1] == previous[3] && current[0] == previous[2],
        merged: |previous, current| [previous[0], current[1], current[2], current[3]],
    },
];

fn merged_unitconvert_pair(steps: &mut Vec<PipelineStep>, current: usize) -> PairRewrite {
    for merge in &UNITCONVERT_MERGES {
        let (Some(previous), Some(values)) = (
            unitconvert_values(&steps[current - 1], merge.previous_keys),
            unitconvert_values(&steps[current], merge.current_keys),
        ) else {
            continue;
        };
        if (merge.applies)(&previous, &values) {
            let parameters = unitconvert_parameters(
                &UNITCONVERT_THREE_DIMENSIONAL_KEYS,
                &(merge.merged)(&previous, &values),
            );
            steps[current].parameters = parameters;
            return removed_previous(steps, current);
        }
    }
    PairRewrite::Unchanged
}

fn is_first_two_axes_swap(step: &PipelineStep) -> bool {
    step.name == "axisswap" && step.has_only("order", "2,1")
}

fn first_two_axes_swap_between_unitconverts(
    steps: &mut Vec<PipelineStep>,
    current: usize,
) -> PairRewrite {
    let next_is_unitconvert = steps
        .get(current + 1)
        .is_some_and(|next| next.name == "unitconvert");
    if steps[current - 1].name == "unitconvert"
        && is_first_two_axes_swap(&steps[current])
        && next_is_unitconvert
    {
        let first_two_axes_swap = steps.remove(current);
        steps.insert(current - 1, first_two_axes_swap);
        return PairRewrite::ResumeAt(current + 1);
    }
    PairRewrite::Unchanged
}

fn first_two_axes_swapped_twice(steps: &mut Vec<PipelineStep>, current: usize) -> PairRewrite {
    if is_first_two_axes_swap(&steps[current - 1]) && is_first_two_axes_swap(&steps[current]) {
        return removed_previous_and_current(steps, current);
    }
    PairRewrite::Unchanged
}

struct AxisswapPair {
    previous_order: &'static str,
    previous_may_be_inverted: bool,
    current_order: &'static str,
    current_may_be_inverted: bool,
    merged_order: Option<&'static str>,
}

// io.cpp PROJStringFormatter::toString writes each of these axisswap pairs as one axisswap, or as none
static AXISSWAP_PAIRS: [AxisswapPair; 4] = [
    AxisswapPair {
        previous_order: "2,-1",
        previous_may_be_inverted: false,
        current_order: "-2,1",
        current_may_be_inverted: false,
        merged_order: None,
    },
    AxisswapPair {
        previous_order: "2,-1",
        previous_may_be_inverted: false,
        current_order: "1,-2",
        current_may_be_inverted: false,
        merged_order: Some("2,1"),
    },
    AxisswapPair {
        previous_order: "2,1",
        previous_may_be_inverted: true,
        current_order: "2,-1",
        current_may_be_inverted: false,
        merged_order: Some("1,-2"),
    },
    AxisswapPair {
        previous_order: "-2,1",
        previous_may_be_inverted: false,
        current_order: "2,1",
        current_may_be_inverted: true,
        merged_order: Some("1,-2"),
    },
];

fn merged_axisswap_pair(steps: &mut Vec<PipelineStep>, current: usize) -> PairRewrite {
    let (previous, step) = (&steps[current - 1], &steps[current]);
    let found = AXISSWAP_PAIRS.iter().find(|pair| {
        previous.name == "axisswap"
            && step.name == "axisswap"
            && previous.has_only("order", pair.previous_order)
            && step.has_only("order", pair.current_order)
            && (pair.previous_may_be_inverted || !previous.inverted)
            && (pair.current_may_be_inverted || !step.inverted)
    });
    let Some(pair) = found else {
        return PairRewrite::Unchanged;
    };
    let Some(order) = pair.merged_order else {
        return removed_previous_and_current(steps, current);
    };
    let previous = &mut steps[current - 1];
    previous.inverted = false;
    previous.parameters = vec![parameter(&format!("order={order}"))];
    removed_current(steps, current)
}

fn unitconvert_between_first_two_axes_swaps(
    steps: &mut Vec<PipelineStep>,
    current: usize,
) -> PairRewrite {
    let next_is_swap = steps.get(current + 1).is_some_and(is_first_two_axes_swap);
    if is_first_two_axes_swap(&steps[current - 1])
        && steps[current].name == "unitconvert"
        && next_is_swap
    {
        steps.remove(current + 1);
        return removed_previous(steps, current);
    }
    PairRewrite::Unchanged
}

fn same_time_set_twice(steps: &mut Vec<PipelineStep>, current: usize) -> PairRewrite {
    let (previous, step) = (&steps[current - 1], &steps[current]);
    let forward_sets =
        previous.name == "set" && step.name == "set" && !previous.inverted && !step.inverted;
    if forward_sets
        && keys_are(previous, &["v_4"])
        && keys_are(step, &["v_4", "omit_fwd"])
        && previous.parameters[0].value == step.parameters[0].value
    {
        return removed_current(steps, current);
    }
    if forward_sets
        && keys_are(previous, &["v_4", "omit_inv"])
        && keys_are(step, &["v_4"])
        && previous.parameters[0].value == step.parameters[0].value
    {
        return removed_previous(steps, current);
    }
    PairRewrite::Unchanged
}

fn cart_round_trip_between_wgs84_and_grs80(
    steps: &mut Vec<PipelineStep>,
    current: usize,
) -> PairRewrite {
    let (previous, step) = (&steps[current - 1], &steps[current]);
    let wgs84_and_grs80 = (previous.has_only("ellps", "GRS80") && step.has_only("ellps", "WGS84"))
        || (previous.has_only("ellps", "WGS84") && step.has_only("ellps", "GRS80"));
    if previous.name == "cart"
        && step.name == "cart"
        && previous.inverted != step.inverted
        && wgs84_and_grs80
    {
        return removed_previous_and_current(steps, current);
    }
    PairRewrite::Unchanged
}

fn parameter_map(step: &PipelineStep) -> BTreeMap<&str, &str> {
    // io.cpp fills a std::map, where the last of two parameters of one key wins
    step.parameters
        .iter()
        .map(|parameter| (parameter.key.as_str(), parameter.value.as_str()))
        .collect()
}

fn helmert_pair_of_equal_length(previous: &PipelineStep, step: &PipelineStep) -> bool {
    previous.name == "helmert"
        && step.name == "helmert"
        && previous.parameters.len() == step.parameters.len()
}

fn summed_helmert_translations(steps: &mut Vec<PipelineStep>, current: usize) -> PairRewrite {
    let (previous, step) = (&steps[current - 1], &steps[current]);
    if !helmert_pair_of_equal_length(previous, step) || step.parameters.len() != 3 {
        return PairRewrite::Unchanged;
    }
    // io.cpp reads every value into a std::map, where the last of two parameters of one key wins
    let [left, right] = [previous, step].map(|step| {
        step.parameters
            .iter()
            .map(|parameter| Some((parameter.key.as_str(), as_double(&parameter.value).ok()?)))
            .collect::<Option<BTreeMap<_, _>>>()
    });
    let (Some(left), Some(right)) = (left, right) else {
        return PairRewrite::StopPass;
    };
    let translation = |numbers: &BTreeMap<&str, f64>| -> Option<[f64; 3]> {
        Some([*numbers.get("x")?, *numbers.get("y")?, *numbers.get("z")?])
    };
    let (Some(left), Some(right)) = (translation(&left), translation(&right)) else {
        return PairRewrite::Unchanged;
    };
    // inverted translation-only helmerts move by the negated translation
    let sign = |inverted: bool| if inverted { -1.0 } else { 1.0 };
    let (left_sign, right_sign) = (sign(previous.inverted), sign(step.inverted));
    let sum: [f64; 3] =
        std::array::from_fn(|axis| left_sign * left[axis] + right_sign * right[axis]);
    if sum == [0.0; 3] {
        return removed_previous_and_current(steps, current);
    }
    steps[current - 1].inverted = false;
    steps[current - 1].parameters = ["x", "y", "z"]
        .iter()
        .zip(sum)
        .map(|(key, value)| StepParameter::new(key, &proj_to_string(value, 15)))
        .collect();
    removed_current(steps, current)
}

fn helmert_and_its_negation(steps: &mut Vec<PipelineStep>, current: usize) -> PairRewrite {
    let (previous, step) = (&steps[current - 1], &steps[current]);
    if !helmert_pair_of_equal_length(previous, step) || previous.inverted != step.inverted {
        return PairRewrite::Unchanged;
    }
    let (left, right) = (parameter_map(previous), parameter_map(step));
    if !left.keys().eq(right.keys()) {
        return PairRewrite::Unchanged;
    }
    for ((key, left_value), right_value) in left.iter().zip(right.values()) {
        if matches!(*key, "convention" | "t_epoch" | "t_obs") {
            if left_value != right_value {
                return PairRewrite::Unchanged;
            }
            continue;
        }
        let (Ok(left_number), Ok(right_number)) = (as_double(left_value), as_double(right_value))
        else {
            return PairRewrite::StopPass;
        };
        if left_number != -right_number {
            return PairRewrite::Unchanged;
        }
    }
    removed_previous_and_current(steps, current)
}

fn helmert_and_its_inverse_in_the_other_convention(
    steps: &mut Vec<PipelineStep>,
    current: usize,
) -> PairRewrite {
    let (previous, step) = (&steps[current - 1], &steps[current]);
    if previous.name != "helmert"
        || step.name != "helmert"
        || previous.inverted == step.inverted
        || previous.parameters.len() != step.parameters.len()
    {
        return PairRewrite::Unchanged;
    }
    let (left, right) = (parameter_map(previous), parameter_map(step));
    if !left.keys().eq(right.keys()) {
        return PairRewrite::Unchanged;
    }
    for ((key, left_value), right_value) in left.iter().zip(right.values()) {
        match *key {
            "convention" if left_value == right_value => return PairRewrite::Unchanged,
            "convention" => {}
            "rx" | "ry" | "rz" | "drx" | "dry" | "drz" => {
                let (Ok(left_number), Ok(right_number)) =
                    (as_double(left_value), as_double(right_value))
                else {
                    return PairRewrite::StopPass;
                };
                if left_number != -right_number {
                    return PairRewrite::Unchanged;
                }
            }
            _ if left_value != right_value => return PairRewrite::Unchanged,
            _ => {}
        }
    }
    removed_previous_and_current(steps, current)
}

fn starts_south_west(step: &PipelineStep) -> bool {
    step.parameters
        .first()
        .is_some_and(|parameter| parameter.key == "axis" && parameter.value == "swu")
}

fn south_west_and_east_north_projection(
    steps: &mut Vec<PipelineStep>,
    current: usize,
) -> PairRewrite {
    let (previous, step) = (&steps[current - 1], &steps[current]);
    if previous.inverted == step.inverted || previous.name != step.name {
        return PairRewrite::Unchanged;
    }
    let previous_is_south_west =
        previous.parameters.len() == step.parameters.len() + 1 && starts_south_west(previous);
    let step_is_south_west =
        step.parameters.len() == previous.parameters.len() + 1 && starts_south_west(step);
    if !previous_is_south_west && !step_is_south_west {
        return PairRewrite::Unchanged;
    }
    let (south_west, east_north) = if previous_is_south_west {
        (previous, step)
    } else {
        (step, previous)
    };
    if south_west.parameters[1..] != east_north.parameters[..] {
        return PairRewrite::Unchanged;
    }
    steps[current] = PipelineStep {
        name: "axisswap".to_string(),
        inverted: false,
        parameters: vec![parameter("order=-2,-1")],
    };
    removed_previous(steps, current)
}

pub(crate) fn is_inverse_step(previous: &PipelineStep, step: &PipelineStep) -> bool {
    previous.inverted != step.inverted
        && previous.name == step.name
        && previous.parameters == step.parameters
}

fn step_and_its_inverse(steps: &mut Vec<PipelineStep>, current: usize) -> PairRewrite {
    if is_inverse_step(&steps[current - 1], &steps[current]) {
        return removed_previous_and_current(steps, current);
    }
    PairRewrite::Unchanged
}

fn first_two_values_step(name: &str) -> PipelineStep {
    PipelineStep {
        name: name.to_string(),
        inverted: false,
        parameters: vec![parameter("v_1"), parameter("v_2")],
    }
}

fn vertical_grid_shift_between_horizontal_grid_shifts(
    steps: &mut Vec<PipelineStep>,
    current: usize,
) -> PairRewrite {
    let (previous, step) = (&steps[current - 1], &steps[current]);
    let Some(next) = steps.get(current + 1) else {
        return PairRewrite::Unchanged;
    };
    if previous.name != "hgridshift"
        || previous.parameters.len() != 1
        || step.name != "vgridshift"
        || next.name != "hgridshift"
        || next.inverted == previous.inverted
        || next.parameters.len() != 1
        || previous.parameters[0] != next.parameters[0]
    {
        return PairRewrite::Unchanged;
    }
    steps[current - 1].parameters.push(parameter("omit_inv"));
    steps[current + 1].parameters.push(parameter("omit_fwd"));
    steps.insert(current + 2, first_two_values_step("pop"));
    steps.insert(current - 1, first_two_values_step("push"));
    PairRewrite::ResumeAt(current + 1)
}

fn is_unitconvert_between(step: &PipelineStep, input: &str, output: &str) -> bool {
    step.name == "unitconvert"
        && keys_are(step, &UNITCONVERT_HORIZONTAL_KEYS)
        && step.parameters[0].value == input
        && step.parameters[1].value == output
}

fn is_radians_to_degrees(step: &PipelineStep) -> bool {
    is_unitconvert_between(step, "rad", "deg")
}

fn is_degrees_to_radians(step: &PipelineStep) -> bool {
    is_unitconvert_between(step, "deg", "rad")
}

fn is_first_two_values_push(step: &PipelineStep) -> bool {
    step.name == "push" && keys_are(step, &["v_1", "v_2"])
}

fn is_first_two_values_pop(step: &PipelineStep) -> bool {
    step.name == "pop" && keys_are(step, &["v_1", "v_2"])
}

fn is_vertical_grid_shift(step: &PipelineStep) -> bool {
    step.name == "vgridshift"
}

fn steps_match(
    steps: &[PipelineStep],
    start: usize,
    pattern: &[fn(&PipelineStep) -> bool],
) -> bool {
    steps.len() >= start + pattern.len()
        && steps[start..]
            .iter()
            .zip(pattern)
            .all(|(step, matches)| matches(step))
}

fn vertical_grid_shift_inside_geographic_round_trip(
    steps: &mut Vec<PipelineStep>,
    current: usize,
) -> PairRewrite {
    let pattern: [fn(&PipelineStep) -> bool; 9] = [
        is_radians_to_degrees,
        is_first_two_axes_swap,
        is_first_two_values_push,
        is_first_two_axes_swap,
        is_degrees_to_radians,
        is_vertical_grid_shift,
        is_radians_to_degrees,
        is_first_two_axes_swap,
        is_first_two_values_pop,
    ];
    if !steps_match(steps, current - 1, &pattern) {
        return PairRewrite::Unchanged;
    }
    steps.remove(current + 7);
    steps.drain(current - 1..current + 4);
    // io.cpp steps back before the first step when this run starts the pipeline, and projinfo then writes what resuming at the second step writes
    PairRewrite::ResumeAt((current - 1).max(1))
}

fn vertical_grid_shift_before_geographic_round_trip(
    steps: &mut Vec<PipelineStep>,
    current: usize,
) -> PairRewrite {
    let pattern: [fn(&PipelineStep) -> bool; 8] = [
        is_first_two_axes_swap,
        |step| !step.inverted && is_degrees_to_radians(step),
        is_vertical_grid_shift,
        |step| !step.inverted && is_radians_to_degrees(step),
        is_first_two_axes_swap,
        is_first_two_values_push,
        is_first_two_axes_swap,
        |step| !step.inverted && is_degrees_to_radians(step),
    ];
    if !steps_match(steps, current - 1, &pattern) {
        return PairRewrite::Unchanged;
    }
    let vertical_grid_shift = steps.remove(current + 1);
    steps.drain(current - 1..current + 3);
    steps.insert(current + 2, vertical_grid_shift);
    PairRewrite::ResumeAt(current)
}

// io.cpp PROJStringFormatter::toString's first scan of adjacent steps, in its order
static FIRST_PASS_RULES: [PairRule; 17] = [
    internal_longlat_with_ellipsoid_only,
    push_and_pop_of_one_value,
    unitconvert_and_its_inverse,
    horizontal_and_vertical_unitconvert,
    horizontal_unitconvert_undoing_three_dimensional,
    merged_unitconvert_pair,
    first_two_axes_swap_between_unitconverts,
    first_two_axes_swapped_twice,
    merged_axisswap_pair,
    unitconvert_between_first_two_axes_swaps,
    same_time_set_twice,
    cart_round_trip_between_wgs84_and_grs80,
    summed_helmert_translations,
    helmert_and_its_negation,
    helmert_and_its_inverse_in_the_other_convention,
    south_west_and_east_north_projection,
    step_and_its_inverse,
];

static SECOND_PASS_RULES: [PairRule; 3] = [
    vertical_grid_shift_between_horizontal_grid_shifts,
    vertical_grid_shift_inside_geographic_round_trip,
    vertical_grid_shift_before_geographic_round_trip,
];

static THIRD_PASS_RULES: [PairRule; 2] = [first_two_axes_swapped_twice, step_and_its_inverse];

fn rewrite_pairs(steps: &mut Vec<PipelineStep>, rules: &[PairRule]) {
    let mut current = 1;
    'scan: while current < steps.len() {
        for rule in rules {
            match rule(steps, current) {
                PairRewrite::Unchanged => {}
                PairRewrite::ResumeAt(resumed) => {
                    current = resumed;
                    continue 'scan;
                }
                // io.cpp breaks out of the scan when a helmert value is no number
                PairRewrite::StopPass => return,
            }
        }
        current += 1;
    }
}

pub(crate) fn written(mut steps: Vec<PipelineStep>) -> String {
    // io.cpp PROJStringFormatter::toString without its coordinate operation optimizations
    let mut index = 0;
    while index < steps.len() {
        // io.cpp removes noops in the same pass as zero helmerts while more than one step is left
        let removed =
            is_zero_helmert(&steps[index]) || (steps[index].name == "noop" && steps.len() > 1);
        if removed {
            steps.remove(index);
            continue;
        }
        let step = &mut steps[index];
        if step.inverted && (step.name == "push" || step.name == "pop") {
            step.name = if step.name == "push" { "pop" } else { "push" }.to_string();
            step.inverted = false;
        }
        index += 1;
    }
    for step in steps.iter_mut().filter(|step| step.inverted) {
        without_inversion(step);
    }
    for rules in [
        &FIRST_PASS_RULES[..],
        &SECOND_PASS_RULES[..],
        &THIRD_PASS_RULES[..],
    ] {
        rewrite_pairs(&mut steps, rules);
    }
    let pipeline = steps.len() > 1
        || steps
            .first()
            .is_some_and(|step| step.inverted || step.has("omit_inv") || step.has("omit_fwd"));
    let mut result = if pipeline {
        "+proj=pipeline".to_string()
    } else {
        String::new()
    };
    for step in &steps {
        if !result.is_empty() {
            result.push_str(" +step ");
        }
        result.push_str(&step_text(step));
    }
    if result.is_empty() {
        return "+proj=noop".to_string();
    }
    result
}

pub(crate) fn step_text(step: &PipelineStep) -> String {
    let mut text = if step.inverted {
        "+inv +proj=".to_string()
    } else {
        "+proj=".to_string()
    };
    text.push_str(&step.name);
    for parameter in &step.parameters {
        text.push_str(" +");
        text.push_str(&parameter.key);
        if !parameter.value.is_empty() {
            text.push('=');
            text.push_str(&quoted_if_needed(&parameter.value));
        }
    }
    text
}

pub(crate) fn quoted_if_needed(value: &str) -> String {
    // io.cpp pj_double_quote_string_param_if_needed quotes only for a space, but a tab or ';' in a bare value also ends the word when the string is read again
    if !value.contains(|character: char| character.is_whitespace() || character == ';') {
        return value.to_string();
    }
    format!("\"{}\"", value.replace('"', "\"\""))
}

pub(crate) fn grid_names(text: &str) -> Vec<&str> {
    // io.cpp PROJStringFormatter::getUsedGridNames, and none for a string projbasedoperation.cpp gridsNeeded cannot parse
    if parse_pipeline(text).is_err() {
        return Vec::new();
    }
    let mut names: Vec<&str> = text
        .split_whitespace()
        .map(|word| word.trim_start_matches('+'))
        .filter_map(|word| {
            word.strip_prefix("grids=")
                .or_else(|| word.strip_prefix("file="))
        })
        .flat_map(|value| value.split(','))
        .collect();
    names.sort_unstable();
    names.dedup();
    names
}

#[cfg(feature = "registry")]
pub(crate) fn requires_per_coordinate_input_time(steps: &[PipelineStep]) -> bool {
    // io.cpp PROJStringFormatter::requiresPerCoordinateInputTime
    for step in steps {
        match step.name.as_str() {
            "set" if !step.inverted && step.has("v_4") => return false,
            "helmert" | "deformation" if step.has("t_epoch") => return true,
            "defmodel" => return true,
            _ => {}
        }
    }
    false
}

#[cfg(all(test, feature = "registry"))]
mod tests {
    use super::*;

    #[test]
    fn single_inverted_step_is_written_as_a_pipeline() {
        // projinfo writes the inverse of PROJ:S_JTSK_E_N_TO_S_JTSK05_E_N with this method name
        assert_eq!(
            inverted_pipeline_text("+proj=gridshift +grids=cz_cuzk_table_-y-x_3_v1710.tif")
                .unwrap(),
            "+proj=pipeline +step +inv +proj=gridshift +grids=cz_cuzk_table_-y-x_3_v1710.tif"
        );
        assert_eq!(
            inverted_pipeline_text(
                "+proj=pipeline +step +inv +proj=gridshift +grids=cz_cuzk_table_-y-x_3_v1710.tif"
            )
            .unwrap(),
            "+proj=gridshift +grids=cz_cuzk_table_-y-x_3_v1710.tif"
        );
    }

    #[test]
    fn grid_names_and_epoch_need_follow_the_steps() {
        let text = "+proj=pipeline +step +inv +proj=vgridshift +grids=b.tif,a.tif +multiplier=1 +step +proj=set +v_4=0 +step +proj=helmert +x=1 +t_epoch=2000";
        let steps = parse_pipeline(text).unwrap();
        assert_eq!(grid_names(text), ["a.tif", "b.tif"]);
        assert!(!requires_per_coordinate_input_time(&steps));
        assert!(requires_per_coordinate_input_time(&steps[2..]));
    }

    #[test]
    fn leading_inv_reverses_and_inverts_the_steps_and_keeps_their_omit_parameters() {
        let steps = parse_pipeline(
            "+proj=pipeline +inv +step +proj=push +v_3 +omit_inv +step +proj=cart +ellps=GRS80",
        )
        .unwrap();
        assert_eq!(
            steps
                .iter()
                .map(|step| (step.name.as_str(), step.inverted, step.has("omit_inv")))
                .collect::<Vec<_>>(),
            [("cart", true, false), ("push", true, true)]
        );
    }

    #[test]
    fn nested_pipeline_and_init_are_refused() {
        for text in [
            "+proj=pipeline +step +proj=pipeline",
            "+init=epsg:4326",
            "+proj=pipeline +ellps=GRS80 +step +proj=cart",
        ] {
            assert!(parse_pipeline(text).is_err(), "{text}");
        }
    }

    #[test]
    fn titles_are_dropped_or_kept_as_projinfo_writes_them() {
        // PROJ 9.9.0 projinfo -o PROJ -q --single-line "<input>" for each input
        for (input, expected) in [
            (
                "+title=several south words +proj=utm +zone=32",
                "+proj=utm +zone=32",
            ),
            (
                "+proj=utm +zone=32 +title=several south words",
                "+proj=utm +zone=32 +south +words",
            ),
            (
                "+title=several south words +proj=pipeline +step +proj=utm +zone=32",
                "+proj=utm +zone=32",
            ),
            (
                "+proj=pipeline +step +title=several south words +proj=utm +zone=32",
                "+proj=utm +title=several +south +words +zone=32",
            ),
            (
                "+proj=pipeline +step +proj=utm +zone=32 +title=\"several south words\"",
                "+proj=utm +zone=32 +title=\"several south words\"",
            ),
        ] {
            assert_eq!(written(parse_pipeline(input).unwrap()), expected, "{input}");
        }
    }

    #[test]
    fn adjacent_steps_merge_or_drop_as_projinfo_writes_them() {
        // PROJ 9.9.0 projinfo -o PROJ -q --single-line "<input>" for each input
        let cases = [
            (
                "+proj=pipeline +step +proj=axisswap +order=2,1 +step +proj=unitconvert +xy_in=deg +xy_out=rad +step +proj=unitconvert +z_in=ft +z_out=m +step +proj=cart +ellps=GRS80 +step +inv +proj=cart +ellps=WGS84 +step +proj=unitconvert +xy_in=rad +xy_out=deg +step +proj=axisswap +order=2,1",
                "+proj=unitconvert +z_in=ft +z_out=m",
            ),
            (
                "+proj=pipeline +step +proj=unitconvert +xy_in=deg +xy_out=rad +step +proj=cart +ellps=GRS80 +step +proj=helmert +x=1 +y=2 +z=3 +step +proj=helmert +x=1.5 +y=-2 +z=0.25 +step +inv +proj=cart +ellps=GRS80 +step +proj=unitconvert +xy_in=rad +xy_out=deg",
                "+proj=pipeline +step +proj=unitconvert +xy_in=deg +xy_out=rad +step +proj=cart +ellps=GRS80 +step +proj=helmert +x=2.5 +y=0 +z=3.25 +step +inv +proj=cart +ellps=GRS80 +step +proj=unitconvert +xy_in=rad +xy_out=deg",
            ),
            (
                "+proj=pipeline +step +proj=unitconvert +xy_in=deg +xy_out=rad +step +proj=cart +ellps=GRS80 +step +proj=helmert +x=1 +y=2 +z=3 +step +proj=helmert +x=-1 +y=-2 +z=-3 +step +inv +proj=cart +ellps=GRS80 +step +proj=unitconvert +xy_in=rad +xy_out=deg",
                "+proj=noop",
            ),
            (
                "+proj=pipeline +step +proj=cart +ellps=GRS80 +step +proj=helmert +x=25 +y=-141 +z=-78.5 +rx=0 +ry=-0.35 +rz=-0.736 +s=0 +convention=coordinate_frame +step +inv +proj=helmert +x=25 +y=-141 +z=-78.5 +rx=0 +ry=0.35 +rz=0.736 +s=0 +convention=position_vector +step +inv +proj=cart +ellps=GRS80",
                "+proj=noop",
            ),
            (
                "+proj=pipeline +step +proj=cart +ellps=GRS80 +step +inv +proj=helmert +x=1 +y=2 +z=3 +step +proj=helmert +x=1.5 +y=-2 +z=0.25 +step +inv +proj=cart +ellps=GRS80",
                "+proj=pipeline +step +proj=cart +ellps=GRS80 +step +proj=helmert +x=0.5 +y=-4 +z=-2.75 +step +inv +proj=cart +ellps=GRS80",
            ),
            (
                "+proj=pipeline +step +proj=cart +ellps=GRS80 +step +inv +proj=helmert +x=1 +y=2 +z=3 +step +inv +proj=helmert +x=1.5 +y=-2 +z=0.25 +step +inv +proj=cart +ellps=GRS80",
                "+proj=pipeline +step +proj=cart +ellps=GRS80 +step +proj=helmert +x=-2.5 +y=0 +z=-3.25 +step +inv +proj=cart +ellps=GRS80",
            ),
            (
                "+proj=pipeline +step +proj=cart +ellps=GRS80 +step +inv +proj=helmert +x=25 +y=-141 +z=-78.5 +rx=1 +ry=-0.35 +rz=-0.736 +s=2 +convention=coordinate_frame +step +inv +proj=helmert +x=-25 +y=141 +z=78.5 +rx=-1 +ry=0.35 +rz=0.736 +s=-2 +convention=coordinate_frame +step +inv +proj=cart +ellps=GRS80",
                "+proj=noop",
            ),
            (
                "+proj=pipeline +step +proj=cart +ellps=GRS80 +step +proj=helmert +x=25 +y=-141 +z=-78.5 +rx=1 +ry=-0.35 +rz=-0.736 +s=2 +convention=coordinate_frame +step +proj=helmert +x=-25 +y=141 +z=78.5 +rx=-1 +ry=0.35 +rz=0.736 +s=-2 +convention=coordinate_frame +step +inv +proj=cart +ellps=GRS80",
                "+proj=noop",
            ),
            (
                "+proj=pipeline +step +proj=unitconvert +xy_in=deg +xy_out=rad +step +proj=cart +ellps=GRS80 +step +proj=helmert +x=1 +y=a +z=3 +step +proj=helmert +x=-1 +y=-2 +z=-3 +step +inv +proj=cart +ellps=GRS80 +step +proj=cart +ellps=WGS84 +step +inv +proj=cart +ellps=WGS84 +step +proj=unitconvert +xy_in=rad +xy_out=deg",
                "+proj=pipeline +step +proj=unitconvert +xy_in=deg +xy_out=rad +step +proj=cart +ellps=GRS80 +step +proj=helmert +x=1 +y=a +z=3 +step +proj=helmert +x=-1 +y=-2 +z=-3 +step +inv +proj=cart +ellps=GRS80 +step +proj=unitconvert +xy_in=rad +xy_out=deg",
            ),
            (
                "+proj=pipeline +step +inv +proj=krovak +axis=swu +lat_0=49.5 +lon_0=24.8333333333333 +alpha=30.2881397527778 +k=0.9999 +x_0=0 +y_0=0 +ellps=bessel +step +proj=krovak +lat_0=49.5 +lon_0=24.8333333333333 +alpha=30.2881397527778 +k=0.9999 +x_0=0 +y_0=0 +ellps=bessel",
                "+proj=axisswap +order=-2,-1",
            ),
            (
                "+proj=pipeline +step +proj=axisswap +order=2,-1 +step +proj=axisswap +order=1,-2 +step +proj=unitconvert +xy_in=deg +xy_out=rad +step +proj=tmerc +ellps=GRS80",
                "+proj=pipeline +step +proj=axisswap +order=2,1 +step +proj=unitconvert +xy_in=deg +xy_out=rad +step +proj=tmerc +ellps=GRS80",
            ),
            (
                "+proj=pipeline +step +proj=axisswap +order=2,1 +step +proj=axisswap +order=2,-1 +step +proj=unitconvert +xy_in=deg +xy_out=rad +step +proj=tmerc +ellps=GRS80",
                "+proj=pipeline +step +proj=axisswap +order=1,-2 +step +proj=unitconvert +xy_in=deg +xy_out=rad +step +proj=tmerc +ellps=GRS80",
            ),
            (
                "+proj=pipeline +step +proj=axisswap +order=-2,1 +step +proj=axisswap +order=2,1 +step +proj=unitconvert +xy_in=deg +xy_out=rad +step +proj=tmerc +ellps=GRS80",
                "+proj=pipeline +step +proj=axisswap +order=1,-2 +step +proj=unitconvert +xy_in=deg +xy_out=rad +step +proj=tmerc +ellps=GRS80",
            ),
            (
                "+proj=pipeline +step +proj=axisswap +order=2,-1 +step +proj=axisswap +order=-2,1 +step +proj=unitconvert +xy_in=deg +xy_out=rad +step +proj=tmerc +ellps=GRS80",
                "+proj=pipeline +step +proj=unitconvert +xy_in=deg +xy_out=rad +step +proj=tmerc +ellps=GRS80",
            ),
            (
                "+proj=pipeline +step +inv +proj=noop +step +inv +proj=noop",
                "+proj=pipeline +step +inv +proj=noop",
            ),
            (
                "+proj=pipeline +step +inv +proj=noop +step +proj=helmert +x=0 +y=0 +z=0",
                "+proj=noop",
            ),
            (
                "+proj=pipeline +step +proj=unitconvert +xy_in=deg +xy_out=rad +step +proj=push +v_3 +step +proj=pop +v_3 +step +proj=set +v_4=2000 +step +proj=set +v_4=2000 +omit_fwd +step +proj=tmerc +ellps=GRS80",
                "+proj=pipeline +step +proj=unitconvert +xy_in=deg +xy_out=rad +step +proj=set +v_4=2000 +step +proj=tmerc +ellps=GRS80",
            ),
            (
                "+proj=pipeline +step +proj=unitconvert +xy_in=deg +xy_out=rad +step +proj=set +v_4=2000 +omit_inv +step +proj=set +v_4=2000 +step +proj=pop +v_3 +step +proj=push +v_3 +step +proj=tmerc +ellps=GRS80",
                "+proj=pipeline +step +proj=unitconvert +xy_in=deg +xy_out=rad +step +proj=set +v_4=2000 +step +proj=tmerc +ellps=GRS80",
            ),
            (
                "+proj=pipeline +step +proj=unitconvert +xy_in=deg +xy_out=rad +step +proj=longlat +ellps=GRS80 +step +proj=tmerc +ellps=GRS80",
                "+proj=pipeline +step +proj=unitconvert +xy_in=deg +xy_out=rad +step +proj=tmerc +ellps=GRS80",
            ),
            (
                "+proj=pipeline +step +proj=unitconvert +xy_in=deg +z_in=ft +xy_out=rad +z_out=m +step +proj=unitconvert +z_in=m +z_out=us-ft +step +proj=tmerc +ellps=GRS80",
                "+proj=pipeline +step +proj=unitconvert +xy_in=deg +z_in=ft +xy_out=rad +z_out=us-ft +step +proj=tmerc +ellps=GRS80",
            ),
            (
                "+proj=pipeline +step +proj=unitconvert +z_in=ft +z_out=m +step +proj=unitconvert +xy_in=deg +z_in=m +xy_out=rad +z_out=us-ft +step +proj=tmerc +ellps=GRS80",
                "+proj=pipeline +step +proj=unitconvert +xy_in=deg +z_in=ft +xy_out=rad +z_out=us-ft +step +proj=tmerc +ellps=GRS80",
            ),
            (
                "+proj=pipeline +step +proj=unitconvert +xy_in=grad +z_in=ft +xy_out=deg +z_out=m +step +proj=unitconvert +xy_in=deg +xy_out=rad +step +proj=tmerc +ellps=GRS80",
                "+proj=pipeline +step +proj=unitconvert +xy_in=grad +z_in=ft +xy_out=rad +z_out=m +step +proj=tmerc +ellps=GRS80",
            ),
            (
                "+proj=pipeline +step +proj=unitconvert +xy_in=deg +z_in=ft +xy_out=rad +z_out=us-ft +step +proj=unitconvert +xy_in=rad +z_in=m +xy_out=grad +z_out=m +step +proj=unitconvert +xy_in=grad +xy_out=rad +step +proj=tmerc +ellps=GRS80",
                "+proj=pipeline +step +proj=unitconvert +xy_in=deg +z_in=ft +xy_out=rad +z_out=us-ft +step +proj=tmerc +ellps=GRS80",
            ),
            (
                "+proj=pipeline +step +proj=unitconvert +xy_in=deg +z_in=ft +xy_out=grad +z_out=ft +step +proj=unitconvert +xy_in=grad +z_in=m +xy_out=rad +z_out=us-ft +step +proj=tmerc +ellps=GRS80",
                "+proj=pipeline +step +proj=unitconvert +xy_in=deg +z_in=m +xy_out=rad +z_out=us-ft +step +proj=tmerc +ellps=GRS80",
            ),
            (
                "+proj=pipeline +step +proj=unitconvert +xy_in=deg +z_in=ft +xy_out=rad +z_out=m +step +proj=unitconvert +xy_in=rad +z_in=m +xy_out=deg +z_out=ft +step +proj=unitconvert +xy_in=deg +xy_out=rad +step +proj=tmerc +ellps=GRS80",
                "+proj=pipeline +step +proj=unitconvert +xy_in=deg +xy_out=rad +step +proj=tmerc +ellps=GRS80",
            ),
            (
                "+proj=pipeline +step +proj=unitconvert +xy_in=deg +xy_out=rad +step +proj=axisswap +order=2,1 +step +proj=unitconvert +xy_in=rad +xy_out=grad +step +proj=unitconvert +xy_in=grad +xy_out=rad +step +proj=tmerc +ellps=GRS80",
                "+proj=pipeline +step +proj=axisswap +order=2,1 +step +proj=unitconvert +xy_in=deg +xy_out=rad +step +proj=tmerc +ellps=GRS80",
            ),
            (
                "+proj=pipeline +step +proj=hgridshift +grids=at_bev_AT_GIS_GRID.tif +step +proj=vgridshift +grids=cz_cuzk_CR-2005.tif +multiplier=1 +step +inv +proj=hgridshift +grids=at_bev_AT_GIS_GRID.tif",
                "+proj=pipeline +step +proj=push +v_1 +v_2 +step +proj=hgridshift +grids=at_bev_AT_GIS_GRID.tif +omit_inv +step +proj=vgridshift +grids=cz_cuzk_CR-2005.tif +multiplier=1 +step +inv +proj=hgridshift +grids=at_bev_AT_GIS_GRID.tif +omit_fwd +step +proj=pop +v_1 +v_2",
            ),
            (
                "+proj=pipeline +step +proj=axisswap +order=2,1 +step +proj=unitconvert +xy_in=deg +xy_out=rad +step +proj=vgridshift +grids=cz_cuzk_CR-2005.tif +multiplier=1 +step +proj=unitconvert +xy_in=rad +xy_out=deg +step +proj=axisswap +order=2,1 +step +proj=push +v_1 +v_2 +step +proj=axisswap +order=2,1 +step +proj=unitconvert +xy_in=deg +xy_out=rad +step +proj=tmerc +ellps=GRS80",
                "+proj=pipeline +step +proj=push +v_1 +v_2 +step +proj=axisswap +order=2,1 +step +proj=unitconvert +xy_in=deg +xy_out=rad +step +proj=vgridshift +grids=cz_cuzk_CR-2005.tif +multiplier=1 +step +proj=tmerc +ellps=GRS80",
            ),
            (
                "+proj=pipeline +step +proj=unitconvert +xy_in=rad +xy_out=deg +step +proj=axisswap +order=2,1 +step +proj=push +v_1 +v_2 +step +proj=axisswap +order=2,1 +step +proj=unitconvert +xy_in=deg +xy_out=rad +step +proj=vgridshift +grids=cz_cuzk_CR-2005.tif +multiplier=1 +step +proj=unitconvert +xy_in=rad +xy_out=deg +step +proj=axisswap +order=2,1 +step +proj=pop +v_1 +v_2",
                "+proj=pipeline +step +proj=vgridshift +grids=cz_cuzk_CR-2005.tif +multiplier=1 +step +proj=unitconvert +xy_in=rad +xy_out=deg +step +proj=axisswap +order=2,1",
            ),
        ];
        for (input, expected) in cases {
            assert_eq!(written(parse_pipeline(input).unwrap()), expected, "{input}");
        }
    }

    #[test]
    fn inverses_merge_or_drop_adjacent_steps_as_projinfo_writes_them() {
        // projinfo -o PROJ -q --single-line "+proj=pipeline +inv <the input's steps>", whose leading +inv reverses and inverts the steps as stopInversion does
        let cases = [
            (
                "+proj=pipeline +step +inv +proj=krovak +axis=swu +lat_0=49.5 +lon_0=24.8333333333333 +alpha=30.2881397527778 +k=0.9999 +x_0=0 +y_0=0 +ellps=bessel +step +proj=krovak +lat_0=49.5 +lon_0=24.8333333333333 +alpha=30.2881397527778 +k=0.9999 +x_0=0 +y_0=0 +ellps=bessel",
                "+proj=axisswap +order=-2,-1",
            ),
            (
                "+proj=pipeline +step +proj=hgridshift +grids=at_bev_AT_GIS_GRID.tif +step +proj=vgridshift +grids=cz_cuzk_CR-2005.tif +multiplier=1 +step +inv +proj=hgridshift +grids=at_bev_AT_GIS_GRID.tif",
                "+proj=pipeline +step +proj=push +v_1 +v_2 +step +proj=hgridshift +grids=at_bev_AT_GIS_GRID.tif +omit_inv +step +inv +proj=vgridshift +grids=cz_cuzk_CR-2005.tif +multiplier=1 +step +inv +proj=hgridshift +grids=at_bev_AT_GIS_GRID.tif +omit_fwd +step +proj=pop +v_1 +v_2",
            ),
        ];
        for (input, expected) in cases {
            assert_eq!(inverted_pipeline_text(input).unwrap(), expected, "{input}");
        }
    }
}
