// adapted from PROJ src/iso19111/io.cpp (PROJStringSyntaxParser, PROJStringFormatter::startInversion, stopInversion, toString, getUsedGridNames and requiresPerCoordinateInputTime) (MIT), see LICENSES/PROJ-MIT.txt

use super::proj_string::words;
use crate::Error;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StepParameter {
    pub(crate) key: String,
    // io.cpp Step::KeyValue holds an empty value for a parameter written without '='
    pub(crate) value: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PipelineStep {
    pub(crate) name: String,
    pub(crate) inverted: bool,
    pub(crate) parameters: Vec<StepParameter>,
}

impl PipelineStep {
    pub(crate) fn value(&self, key: &str) -> Option<&str> {
        self.parameters
            .iter()
            .find(|parameter| parameter.key == key)
            .map(|parameter| parameter.value.as_str())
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

fn parameter(word: &str) -> StepParameter {
    let (key, value) = word.split_once('=').unwrap_or((word, ""));
    StepParameter {
        key: key.to_string(),
        value: value.to_string(),
    }
}

pub(crate) fn parse_pipeline(text: &str) -> Result<Vec<PipelineStep>, Error> {
    // io.cpp PROJStringSyntaxParser, without +init= steps, +title= and parameters given to every step
    let words = words(text)?;
    let unsupported = |word: &str| word.starts_with("init=") || word.starts_with("title=");
    if let Some(word) = words.iter().find(|word| unsupported(word)) {
        return Err(refused(text, &format!("+{word} is not supported")));
    }
    if !words.iter().any(|word| word == "proj=pipeline") {
        let mut step = PipelineStep {
            name: String::new(),
            inverted: false,
            parameters: Vec::new(),
        };
        for word in words.iter().filter(|word| *word != "step") {
            match word.strip_prefix("proj=") {
                Some(name) if step.name.is_empty() => step.name = name.to_string(),
                _ if word == "inv" => step.inverted = true,
                _ => step.parameters.push(parameter(word)),
            }
        }
        if step.name.is_empty() {
            return Err(refused(text, "it names no +proj= step"));
        }
        return Ok(vec![step]);
    }
    let mut steps: Vec<PipelineStep> = Vec::new();
    let mut in_pipeline = false;
    let mut inverted_globally = false;
    for word in &words {
        if word == "proj=pipeline" {
            if in_pipeline {
                return Err(refused(text, "nested pipeline not supported"));
            }
            in_pipeline = true;
            continue;
        }
        if word == "step" {
            if !in_pipeline {
                return Err(refused(text, "+step found outside pipeline"));
            }
            steps.push(PipelineStep {
                name: String::new(),
                inverted: false,
                parameters: Vec::new(),
            });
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
        return Err(refused(text, "a step names no +proj="));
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
        && (keys_are(step, &["xy_in", "xy_out"]) || keys_are(step, &["z_in", "z_out"]))
    {
        swap_values(step, 0, 1);
        step.inverted = false;
    } else if step.name == "unitconvert" && keys_are(step, &["xy_in", "z_in", "xy_out", "z_out"]) {
        swap_values(step, 0, 2);
        swap_values(step, 1, 3);
        step.inverted = false;
    } else if step.name == "set" {
        step.inverted = false;
    }
}

fn written(mut steps: Vec<PipelineStep>) -> String {
    // io.cpp PROJStringFormatter::toString without its coordinate operation optimizations and its pair rules between unitconvert, axisswap, cart, helmert, krovak, set, push and pop steps
    steps.retain(|step| !is_zero_helmert(step));
    for step in &mut steps {
        if step.inverted && (step.name == "push" || step.name == "pop") {
            step.name = if step.name == "push" { "pop" } else { "push" }.to_string();
            step.inverted = false;
        }
    }
    if steps.len() > 1 {
        steps.retain(|step| step.name != "noop");
    }
    for step in steps.iter_mut().filter(|step| step.inverted) {
        without_inversion(step);
    }
    let mut current = 1;
    while current < steps.len() {
        let (previous_step, current_step) = (&steps[current - 1], &steps[current]);
        let swaps_back = previous_step.name == "axisswap"
            && current_step.name == "axisswap"
            && previous_step.has_only("order", "2,1")
            && current_step.has_only("order", "2,1");
        let inverts_back = previous_step.inverted != current_step.inverted
            && previous_step.name == current_step.name
            && previous_step.parameters == current_step.parameters;
        if swaps_back || inverts_back {
            steps.drain(current - 1..=current);
            // io.cpp deletePrevAndCurIter resumes one pair before the removed steps, and never before the second step
            current = current.saturating_sub(2).max(1);
        } else {
            current += 1;
        }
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
        let mut line = if result.is_empty() {
            String::new()
        } else {
            " +step".to_string()
        };
        if step.inverted {
            line.push_str(" +inv");
        }
        if !line.is_empty() {
            line.push(' ');
        }
        line.push_str("+proj=");
        line.push_str(&step.name);
        for parameter in &step.parameters {
            line.push_str(" +");
            line.push_str(&parameter.key);
            if !parameter.value.is_empty() {
                line.push('=');
                line.push_str(&quoted_if_needed(&parameter.value));
            }
        }
        result.push_str(&line);
    }
    if result.is_empty() {
        return "+proj=noop".to_string();
    }
    result
}

fn quoted_if_needed(value: &str) -> String {
    // io.cpp pj_double_quote_string_param_if_needed
    if !value.contains(' ') {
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

#[cfg(test)]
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
}
