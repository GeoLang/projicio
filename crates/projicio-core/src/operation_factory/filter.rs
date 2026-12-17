// adapted from PROJ src/iso19111/operation/coordinateoperationfactory.cpp (FilterResults, SortFunction, filterAndSort) and src/iso19111/factory.cpp (lookForGridInfo) (MIT), see LICENSES/PROJ-MIT.txt

use std::collections::HashSet;

use super::candidate::{
    BALLPARK_GEOGRAPHIC_OFFSET, BALLPARK_VERTICAL_TRANSFORMATION, CandidateOperation,
    is_null_transformation, operations_strictly_equivalent,
};
use super::context::{GridAvailabilityUse, OperationContext};
use super::execution::{
    pipeline_key, proj_string_export, proj_string_text, runs_at_coordinate_epoch,
};
use super::extent::{AreaOfUse, pseudo_area};
use crate::horizontal_shift_grid::NULL_GRID;
use crate::iso19111::CoordinateOperation;

pub(crate) struct GridInfo {
    pub(crate) available: bool,
    known: bool,
}

pub(crate) fn grid_info(file_name: &str, consider_known_grids_as_available: bool) -> GridInfo {
    // proj's lookForGridInfo with the network off
    if file_name == NULL_GRID {
        return GridInfo {
            available: true,
            known: true,
        };
    }
    let alternative = crate::registry::grid_alternative_for_file(file_name).filter(|alternative| {
        alternative.proj_grid_name == Some(file_name)
            || alternative.old_proj_grid_name == Some(file_name)
    });
    let downloadable = alternative
        .is_some_and(|alternative| alternative.url.is_some() && alternative.open_license);
    // proj counts a grid it can open as available, here a registered one
    let available = crate::horizontal_shift_grid::is_available(file_name)
        || (consider_known_grids_as_available && downloadable);
    GridInfo {
        available,
        known: downloadable || available,
    }
}

pub(crate) fn rejected_for_missing_grid(
    operation: &CandidateOperation,
    consider_known_grids_as_available: bool,
) -> bool {
    // proj's rejectOpDueToMissingGrid
    operation
        .grid_file_names()
        .iter()
        .any(|file_name| !grid_info(file_name, consider_known_grids_as_available).available)
}

pub(crate) struct Extents<'a> {
    pub(crate) source: Option<&'a AreaOfUse>,
    pub(crate) target: Option<&'a AreaOfUse>,
}

pub(crate) struct Filtered {
    pub(crate) operations: Vec<CandidateOperation>,
    has_operation_containing_area_of_interest_without_grid: bool,
    area_of_interest: Option<AreaOfUse>,
}

fn area_of_interest(context: &OperationContext, extents: &Extents) -> Option<AreaOfUse> {
    // proj's computeAreaOfInterest under SourceTargetCRSExtentUse::SMALLEST
    if let Some(area) = &context.area_of_interest {
        return Some(area.clone());
    }
    match (extents.source, extents.target) {
        (Some(source), Some(target)) => {
            if pseudo_area(Some(source)) < pseudo_area(Some(target)) {
                Some(source.clone())
            } else {
                Some(target.clone())
            }
        }
        (Some(source), None) => Some(source.clone()),
        (None, target) => target.cloned(),
    }
}

fn within_desired_accuracy(operation: &CandidateOperation, context: &OperationContext) -> bool {
    let Some(desired_accuracy) = context.desired_accuracy else {
        return true;
    };
    (0.0..=desired_accuracy).contains(&operation.accuracy_or_unknown())
}

fn ballpark_allowed(operation: &CandidateOperation, context: &OperationContext) -> bool {
    context.allow_ballpark || !operation.has_ballpark_transformation
}

fn acceptable(operation: &CandidateOperation, context: &OperationContext) -> bool {
    within_desired_accuracy(operation, context) && ballpark_allowed(operation, context)
}

struct Selection {
    kept: Vec<bool>,
    keeps_every_acceptable: bool,
    has_operation_containing_area_of_interest_without_grid: bool,
    area_of_interest: Option<AreaOfUse>,
}

fn select(
    operations: &[CandidateOperation],
    context: &OperationContext,
    extents: &Extents,
    force_strict_containment: bool,
) -> Selection {
    // proj's FilterResults::filterOut
    let strict_containment = force_strict_containment
        || context.spatial_criterion == super::context::SpatialCriterion::StrictContainment;
    let area_of_interest = area_of_interest(context, extents);
    let mut has_only_ballpark = true;
    let mut has_non_ballpark_without_extent = false;
    let mut has_non_ballpark_with_extent = false;
    let mut has_operation_containing_area_of_interest_without_grid = false;
    let expected_description = context
        .area_of_interest
        .as_ref()
        .and_then(|area| area.description.clone())
        .filter(|description| {
            operations.iter().any(|operation| {
                operation
                    .area_of_use()
                    .is_some_and(|area| area.description.as_ref() == Some(description))
            })
        });

    let mut kept = vec![false; operations.len()];
    let mut kept_any = false;
    for (index, operation) in operations.iter().enumerate() {
        if !acceptable(operation, context) {
            continue;
        }
        if let Some(area_of_interest) = &area_of_interest {
            let Some(extent) = operation.area_of_use() else {
                if !operation.has_ballpark_transformation {
                    has_non_ballpark_without_extent = true;
                }
                continue;
            };
            if let Some(description) = &expected_description {
                if extent.description.as_ref() != Some(description) {
                    continue;
                }
            }
            if !operation.has_ballpark_transformation {
                has_non_ballpark_with_extent = true;
            }
            let extent_contains = extent.contains(area_of_interest);
            if !has_operation_containing_area_of_interest_without_grid
                && extent_contains
                && !operation.has_ballpark_transformation
                && operation.grid_file_names().is_empty()
            {
                has_operation_containing_area_of_interest_without_grid = true;
            }
            if strict_containment && !extent_contains {
                continue;
            }
            if !strict_containment && !extent.intersects(area_of_interest) {
                continue;
            }
        }
        if !operation.has_ballpark_transformation {
            has_only_ballpark = false;
        }
        kept[index] = true;
        kept_any = true;
    }

    Selection {
        kept,
        keeps_every_acceptable: (!kept_any && !has_non_ballpark_with_extent)
            || (has_only_ballpark && has_non_ballpark_without_extent),
        has_operation_containing_area_of_interest_without_grid,
        area_of_interest,
    }
}

pub(crate) fn filter_results(
    operations: Vec<CandidateOperation>,
    context: &OperationContext,
    extents: &Extents,
    force_strict_containment: bool,
) -> Filtered {
    let selection = select(&operations, context, extents, force_strict_containment);
    let operations = if selection.keeps_every_acceptable {
        // proj's filterOut appends every acceptable operation after the ones it kept, kept ones included
        let mut kept: Vec<CandidateOperation> = operations
            .iter()
            .zip(&selection.kept)
            .filter(|(_, kept)| **kept)
            .map(|(operation, _)| operation.clone())
            .collect();
        kept.extend(
            operations
                .into_iter()
                .filter(|operation| acceptable(operation, context)),
        );
        kept
    } else {
        operations
            .into_iter()
            .zip(selection.kept)
            .filter_map(|(operation, kept)| kept.then_some(operation))
            .collect()
    };
    Filtered {
        operations,
        has_operation_containing_area_of_interest_without_grid: selection
            .has_operation_containing_area_of_interest_without_grid,
        area_of_interest: selection.area_of_interest,
    }
}

pub(crate) fn has_perfect_accuracy_result(
    operations: &[CandidateOperation],
    context: &OperationContext,
    extents: &Extents,
) -> bool {
    let selection = select(operations, context, extents, true);
    operations
        .iter()
        .zip(&selection.kept)
        .filter(|(operation, kept)| {
            **kept || (selection.keeps_every_acceptable && acceptable(operation, context))
        })
        .any(|(operation, _)| operation.accuracy_or_unknown() == 0.0)
}

struct Characteristics {
    area: f64,
    accuracy: f64,
    proj_exportable: bool,
    has_grids: bool,
    grids_available: bool,
    grids_known: bool,
    step_count: usize,
    proj_string_step_count: usize,
    ballpark: bool,
    ballpark_vertical: bool,
    null_transformation: bool,
    has_xyz_gridshift: bool,
    etrs89_to_etrs89: bool,
    uses_etrf2000: bool,
    uses_generic_etrs89: bool,
}

fn characteristics(
    operation: &CandidateOperation,
    context: &OperationContext,
    area_of_interest: Option<&AreaOfUse>,
    database: bool,
) -> Characteristics {
    // proj's PrecomputedOpCharacteristics
    let area = match (operation.area_of_use(), area_of_interest) {
        (Some(extent), Some(area_of_interest)) => {
            pseudo_area(extent.intersection(area_of_interest).as_ref())
        }
        (Some(extent), None) => pseudo_area(Some(&extent)),
        (None, _) => 0.0,
    };
    let mut has_grids = false;
    let mut grids_available = true;
    let mut grids_known = true;
    if database {
        for file_name in operation.grid_file_names() {
            has_grids = true;
            let info = grid_info(&file_name, context.consider_known_grids_as_available());
            if context.grid_availability == GridAvailabilityUse::UseForSorting && !info.available {
                grids_available = false;
            }
            if !info.known {
                grids_known = false;
            }
        }
    }
    let name = operation.name();
    let proj_string = proj_string_export(operation);
    Characteristics {
        area,
        accuracy: operation.accuracy_or_unknown(),
        proj_exportable: proj_string.exportable
            && runs_at_coordinate_epoch(operation, context.coordinate_epoch),
        has_grids,
        grids_available,
        grids_known,
        step_count: operation.steps().len(),
        proj_string_step_count: proj_string.step_count,
        ballpark: operation.has_ballpark_transformation,
        ballpark_vertical: name.contains(BALLPARK_VERTICAL_TRANSFORMATION),
        null_transformation: is_null_transformation(name),
        has_xyz_gridshift: proj_string.has_xyz_gridshift,
        etrs89_to_etrs89: operation.source_crs().name().starts_with("ETRS89-")
            && operation.target_crs().name().starts_with("ETRS89-"),
        uses_etrf2000: name.contains("ETRF2000"),
        uses_generic_etrs89: name.contains("ETRS89 to ETRS89-"),
    }
}

fn first_is_true(a: bool, b: bool) -> Option<bool> {
    (a != b).then_some(a)
}

fn ballpark_offset_names_similar_crs(name: &str) -> Option<bool> {
    let from = format!("{BALLPARK_GEOGRAPHIC_OFFSET} from ");
    let start = name.find(&from)? + from.len();
    let to_offset = name[start..].find(" to ")? + start;
    let source = &name[start..to_offset];
    let rest = &name[to_offset + " to ".len()..];
    let target = match rest.find(" + ") {
        Some(end) => &rest[..end],
        None => rest,
    };
    Some(source.starts_with(target) || target.starts_with(source))
}

fn sort_before(
    a: &CandidateOperation,
    a_info: &Characteristics,
    b: &CandidateOperation,
    b_info: &Characteristics,
) -> bool {
    // proj's SortFunction::compare, true when a goes before b
    if let Some(a_first) = first_is_true(a_info.proj_exportable, b_info.proj_exportable) {
        return a_first;
    }
    if let Some(a_first) = first_is_true(!a_info.ballpark, !b_info.ballpark) {
        return a_first;
    }
    if let Some(a_first) = first_is_true(!a_info.ballpark_vertical, !b_info.ballpark_vertical) {
        return a_first;
    }
    if let Some(a_first) = first_is_true(!a_info.null_transformation, !b_info.null_transformation) {
        return a_first;
    }
    if let Some(a_first) = first_is_true(a_info.grids_available, b_info.grids_available) {
        return a_first;
    }
    if let Some(a_first) = first_is_true(a_info.grids_known, b_info.grids_known) {
        return a_first;
    }
    let (accuracy_a, accuracy_b) = (a_info.accuracy, b_info.accuracy);
    if accuracy_a >= 0.0 && accuracy_b < 0.0 {
        return true;
    }
    if accuracy_b >= 0.0 && accuracy_a < 0.0 {
        return false;
    }
    if accuracy_a < 0.0 && accuracy_b < 0.0 {
        if let Some(a_first) = first_is_true(a_info.has_grids, b_info.has_grids) {
            return a_first;
        }
    }
    let (area_a, area_b) = (a_info.area, b_info.area);
    if area_a > 0.0 {
        if area_a > area_b {
            return true;
        }
        if area_a < area_b {
            return false;
        }
    } else if area_b > 0.0 {
        return false;
    }
    if accuracy_a >= 0.0 && accuracy_a < accuracy_b {
        return true;
    }
    if accuracy_b >= 0.0 && accuracy_b < accuracy_a {
        return false;
    }
    if accuracy_a >= 0.0 && accuracy_a == accuracy_b {
        if let Some(a_first) = first_is_true(!a_info.has_grids, !b_info.has_grids) {
            return a_first;
        }
    }
    // operations whose PROJ string has an xyzgridshift step sort first at this point of proj's SortFunction
    if let Some(a_first) = first_is_true(a_info.has_xyz_gridshift, b_info.has_xyz_gridshift) {
        return a_first;
    }
    // proj's IOGP 373-07-7 check, whose first test can never hold as proj writes it
    if a_info.etrs89_to_etrs89
        && b_info.etrs89_to_etrs89
        && b_info.uses_etrf2000
        && !b_info.uses_generic_etrs89
        && !a_info.uses_etrf2000
        && a_info.uses_generic_etrs89
    {
        return false;
    }
    if a_info.step_count < b_info.step_count {
        return true;
    }
    if b_info.step_count < a_info.step_count {
        return false;
    }
    let (a_count, b_count) = (a_info.proj_string_step_count, b_info.proj_string_step_count);
    if a_count != 0 && b_count != 0 && a_count != b_count {
        return a_count < b_count;
    }
    let (a_name, b_name) = (a.name(), b.name());
    if let (Some(similar_a), Some(similar_b)) = (
        ballpark_offset_names_similar_crs(a_name),
        ballpark_offset_names_similar_crs(b_name),
    ) {
        if let Some(a_first) = first_is_true(similar_a, similar_b) {
            return a_first;
        }
    }
    if a_name.len() != b_name.len() {
        return a_name.len() < b_name.len();
    }
    for (first, second) in [
        ("NTF (Paris) to NTF (1)", "NTF (Paris) to NTF (2)"),
        (
            "NTF (Paris) to ETRS89-FRA [RGF93 v1] (1)",
            "NTF (Paris) to ETRS89-FRA [RGF93 v1] (2)",
        ),
    ] {
        if a_name.contains(first) && b_name.contains(second) {
            return true;
        }
        if a_name.contains(second) && b_name.contains(first) {
            return false;
        }
    }
    a_name > b_name
}

fn transformation_step_count(operation: &CandidateOperation) -> usize {
    match &operation.operation {
        CoordinateOperation::Concatenated(concatenated) => concatenated
            .steps
            .iter()
            .filter(|step| !matches!(step, CoordinateOperation::Conversion { .. }))
            .count(),
        _ => 1,
    }
}

fn same_extent(extent: Option<&AreaOfUse>, other: Option<&AreaOfUse>) -> bool {
    match (extent, other) {
        (None, None) => true,
        (Some(extent), Some(other)) => extent.contains(other) && other.contains(extent),
        _ => false,
    }
}

// libstdc++'s _S_threshold
const INSERTION_SORT_THRESHOLD: usize = 16;

fn adjust_heap(
    items: &mut [usize],
    mut hole: usize,
    length: usize,
    value: usize,
    less: &dyn Fn(usize, usize) -> bool,
) {
    // libstdc++'s __adjust_heap and __push_heap
    let top = hole;
    let mut second_child = hole;
    while second_child < (length - 1) / 2 {
        second_child = 2 * (second_child + 1);
        if less(items[second_child], items[second_child - 1]) {
            second_child -= 1;
        }
        items[hole] = items[second_child];
        hole = second_child;
    }
    if length.is_multiple_of(2) && second_child == (length - 2) / 2 {
        second_child = 2 * (second_child + 1);
        items[hole] = items[second_child - 1];
        hole = second_child - 1;
    }
    while hole > top {
        let parent = (hole - 1) / 2;
        if !less(items[parent], value) {
            break;
        }
        items[hole] = items[parent];
        hole = parent;
    }
    items[hole] = value;
}

fn heap_sort(items: &mut [usize], less: &dyn Fn(usize, usize) -> bool) {
    // libstdc++'s __partial_sort over the whole range: __make_heap then __sort_heap
    let length = items.len();
    if length < 2 {
        return;
    }
    let mut parent = (length - 2) / 2;
    loop {
        adjust_heap(items, parent, length, items[parent], less);
        if parent == 0 {
            break;
        }
        parent -= 1;
    }
    let mut last = length;
    while last > 1 {
        last -= 1;
        let value = items[last];
        items[last] = items[0];
        adjust_heap(&mut items[..last], 0, last, value, less);
    }
}

fn median_to_first(
    items: &mut [usize],
    a: usize,
    b: usize,
    c: usize,
    less: &dyn Fn(usize, usize) -> bool,
) {
    // libstdc++'s __move_median_to_first, with the result at index 0
    let chosen = if less(items[a], items[b]) {
        if less(items[b], items[c]) {
            b
        } else if less(items[a], items[c]) {
            c
        } else {
            a
        }
    } else if less(items[a], items[c]) {
        a
    } else if less(items[b], items[c]) {
        c
    } else {
        b
    };
    items.swap(0, chosen);
}

fn partition_around_first(items: &mut [usize], less: &dyn Fn(usize, usize) -> bool) -> usize {
    // libstdc++'s __unguarded_partition_pivot; the bounds checks stop where libstdc++ reads out of range
    let length = items.len();
    median_to_first(items, 1, length / 2, length - 1, less);
    let pivot = items[0];
    let (mut first, mut last) = (1, length);
    loop {
        while first < length && less(items[first], pivot) {
            first += 1;
        }
        last -= 1;
        while last > 0 && less(pivot, items[last]) {
            last -= 1;
        }
        if first >= last {
            return first;
        }
        items.swap(first, last);
        first += 1;
    }
}

fn introsort_loop(
    mut items: &mut [usize],
    mut depth_limit: usize,
    less: &dyn Fn(usize, usize) -> bool,
) {
    // libstdc++'s __introsort_loop
    while items.len() > INSERTION_SORT_THRESHOLD {
        if depth_limit == 0 {
            heap_sort(items, less);
            return;
        }
        depth_limit -= 1;
        let cut = partition_around_first(items, less);
        let (head, tail) = std::mem::take(&mut items).split_at_mut(cut);
        introsort_loop(tail, depth_limit, less);
        items = head;
    }
}

fn linear_insert(items: &mut [usize], mut last: usize, less: &dyn Fn(usize, usize) -> bool) {
    // libstdc++'s __unguarded_linear_insert, stopping at the start where libstdc++ reads before it
    let value = items[last];
    while last > 0 && less(value, items[last - 1]) {
        items[last] = items[last - 1];
        last -= 1;
    }
    items[last] = value;
}

fn insertion_sort(items: &mut [usize], less: &dyn Fn(usize, usize) -> bool) {
    // libstdc++'s __insertion_sort
    for index in 1..items.len() {
        if less(items[index], items[0]) {
            let value = items[index];
            items.copy_within(0..index, 1);
            items[0] = value;
        } else {
            linear_insert(items, index, less);
        }
    }
}

fn standard_library_sort(items: &mut [usize], less: &dyn Fn(usize, usize) -> bool) {
    // proj sorts with std::sort, which tolerates SortFunction not being a strict weak order where Rust's sort panics; this is libstdc++'s std::sort
    let length = items.len();
    if length < 2 {
        return;
    }
    introsort_loop(items, 2 * length.ilog2() as usize, less);
    if length > INSERTION_SORT_THRESHOLD {
        insertion_sort(&mut items[..INSERTION_SORT_THRESHOLD], less);
        for index in INSERTION_SORT_THRESHOLD..length {
            linear_insert(items, index, less);
        }
    } else {
        insertion_sort(items, less);
    }
}

pub(crate) fn filter_and_sort(
    operations: Vec<CandidateOperation>,
    context: &OperationContext,
    extents: &Extents,
    database: bool,
) -> Vec<CandidateOperation> {
    let filtered = filter_results(operations, context, extents, false);
    let infos: Vec<Characteristics> = filtered
        .operations
        .iter()
        .map(|operation| {
            characteristics(
                operation,
                context,
                filtered.area_of_interest.as_ref(),
                database,
            )
        })
        .collect();
    let mut order: Vec<usize> = (0..filtered.operations.len()).collect();
    standard_library_sort(&mut order, &|a, b| {
        sort_before(
            &filtered.operations[a],
            &infos[a],
            &filtered.operations[b],
            &infos[b],
        )
    });
    let mut rank = vec![0; order.len()];
    for (position, index) in order.into_iter().enumerate() {
        rank[index] = position;
    }
    let mut ranked: Vec<(usize, CandidateOperation)> =
        rank.into_iter().zip(filtered.operations).collect();
    ranked.sort_unstable_by_key(|(rank, _)| *rank);
    let mut sorted: Vec<CandidateOperation> =
        ranked.into_iter().map(|(_, operation)| operation).collect();

    let remove_synthetic_null_transforms = |sorted: &mut Vec<CandidateOperation>| {
        if filtered.has_operation_containing_area_of_interest_without_grid && sorted.len() > 1 {
            let last = &sorted[sorted.len() - 1];
            if last.has_ballpark_transformation || is_null_transformation(last.name()) {
                sorted.pop();
            }
        }
    };
    remove_synthetic_null_transforms(&mut sorted);
    let mut interesting = remove_uninteresting_operations(sorted);
    interesting = remove_duplicate_operations(interesting);
    remove_synthetic_null_transforms(&mut interesting);
    interesting
}

fn remove_uninteresting_operations(sorted: Vec<CandidateOperation>) -> Vec<CandidateOperation> {
    // proj's removeUninterestingOps
    let mut kept: Vec<CandidateOperation> = Vec::new();
    let mut last_extent: Option<AreaOfUse> = None;
    let mut last_accuracy = -1.0;
    let mut last_step_count = 0;
    for operation in sorted {
        let accuracy = operation.accuracy_or_unknown();
        let extent = operation.area_of_use();
        // proj counts a concatenated operation with an identifier as one step, which keeps EPSG:8537
        let step_count = if operation.operation.identifiers().is_empty() {
            transformation_step_count(&operation)
        } else {
            1
        };
        if let Some(last) = kept.last() {
            // proj's removeUninterestingOps compares with _isEquivalentTo's default criterion, STRICT
            if operations_strictly_equivalent(last.operation(), operation.operation()) {
                continue;
            }
            let worse_or_equal = (accuracy >= last_accuracy && last_accuracy >= 0.0)
                || (accuracy < 0.0 && last_accuracy >= 0.0);
            if worse_or_equal
                && same_extent(extent.as_ref(), last_extent.as_ref())
                && step_count > last_step_count
            {
                continue;
            }
        }
        kept.push(operation);
        last_step_count = step_count;
        last_extent = extent;
        last_accuracy = accuracy;
    }
    kept
}

fn remove_duplicate_operations(operations: Vec<CandidateOperation>) -> Vec<CandidateOperation> {
    // proj's removeDuplicateOps
    if operations.len() <= 1 {
        return operations;
    }
    let mut seen = HashSet::new();
    let mut kept = Vec::new();
    for operation in operations {
        // proj_string_text raises for a gridshift step whose grid is not registered, where proj writes the step
        let proj_string = proj_string_text(operation.operation()).ok();
        let Some(mut key) = proj_string.or_else(|| pipeline_key(operation.operation())) else {
            kept.push(operation);
            continue;
        };
        if let Some(area) = operation.area_of_use() {
            let bounding_box = area.bounding_box;
            key.push_str(&format!(
                "-{}-{}-{}-{}",
                bounding_box.west, bounding_box.south, bounding_box.east, bounding_box.north
            ));
        }
        if seen.insert(key) {
            kept.push(operation);
        }
    }
    kept
}
