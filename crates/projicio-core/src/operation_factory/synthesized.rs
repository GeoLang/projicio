// adapted from PROJ src/iso19111/operation/coordinateoperationfactory.cpp, transformation.cpp, conversion.cpp and singleoperation.cpp (CoordinateOperation::normalizeForVisualization) (MIT), see LICENSES/PROJ-MIT.txt

use std::sync::Arc;

use super::candidate::{
    BALLPARK_GEOCENTRIC_TRANSLATION, BALLPARK_GEOGRAPHIC_OFFSET, CandidateOperation,
    NULL_GEOCENTRIC_TRANSLATION, NULL_GEOGRAPHIC_OFFSET,
};
use super::extent::{AreaOfUse, crs_area_of_use};
use crate::Error;
use crate::iso19111::common::{Measure, ObjectDomain, UnitOfMeasure};
use crate::iso19111::coordinate_operation::{
    PARAMETER_X_AXIS_TRANSLATION, PARAMETER_Y_AXIS_TRANSLATION, PARAMETER_Z_AXIS_TRANSLATION,
    build_operation_name, epsg_parameter, modified_identifiers,
};
use crate::iso19111::coordinate_system::EllipsoidalCs;
use crate::iso19111::datum::{Ellipsoid, GeodeticDatum, GeodeticReferenceFrame, PrimeMeridian};
use crate::iso19111::metadata::Identifier;
use crate::iso19111::method_and_parameter_codes::{
    GEOGRAPHIC_GEOCENTRIC_LATITUDE, METHOD_AXIS_ORDER_REVERSAL_2D, METHOD_AXIS_ORDER_REVERSAL_3D,
    METHOD_GEOCENTRIC_TRANSLATION_GEOCENTRIC, METHOD_GEOGRAPHIC_2D_OFFSETS,
    METHOD_GEOGRAPHIC_3D_OFFSETS, METHOD_GEOGRAPHIC_GEOCENTRIC, METHOD_LONGITUDE_ROTATION,
    PARAMETER_LATITUDE_OFFSET, PARAMETER_LONGITUDE_OFFSET, PARAMETER_VERTICAL_OFFSET,
};
use crate::iso19111::operation::{
    Conversion, OperationMethod, OperationParameterValue, ParameterValue, Transformation,
};
use crate::iso19111::{ConcatenatedOperation, CoordinateOperation, Crs, GeographicCrs};
use crate::transform::{
    NORMALIZED_AXIS_ORDER_SUFFIX, axis_order_must_be_switched,
    axis_swaps_with_horizontal_pass_through,
};

pub(crate) fn epsg_method(code: i32, name: &str) -> OperationMethod {
    OperationMethod {
        name: name.to_string(),
        approximate_transverse_mercator: false,
        identifiers: vec![Identifier::new("EPSG", &code.to_string())],
    }
}

pub(crate) fn measure_value(code: i32, measure: Measure) -> OperationParameterValue {
    OperationParameterValue {
        parameter: epsg_parameter(code),
        value: ParameterValue::Measure(measure),
    }
}

pub(crate) fn transformation(
    name: String,
    source: &Crs,
    target: &Crs,
    method: OperationMethod,
    parameter_values: Vec<OperationParameterValue>,
    accuracies: Vec<String>,
    area: Option<AreaOfUse>,
) -> CandidateOperation {
    // transformation.cpp Transformation::create marks a transformation whose name holds "ballpark", in any case, as a ballpark one
    let has_ballpark_transformation = name.to_ascii_lowercase().contains("ballpark");
    CandidateOperation::new(CoordinateOperation::Transformation(Transformation {
        name,
        identifiers: Vec::new(),
        remarks: String::new(),
        domains: area.iter().map(AreaOfUse::to_domain).collect(),
        source_crs: Arc::new(source.clone()),
        target_crs: Arc::new(target.clone()),
        interpolation_crs: None,
        method,
        parameter_values,
        accuracies,
        is_inverse_transformation: false,
        operation_version: None,
    }))
    .with_ballpark(has_ballpark_transformation)
}

pub(crate) fn geodetic_datum(crs: &Crs) -> Option<&GeodeticDatum> {
    match crs {
        Crs::Geographic(geographic) => Some(&geographic.datum),
        Crs::Geodetic(geodetic) => Some(&geodetic.datum),
        Crs::Projected(_)
        | Crs::Bound(_)
        | Crs::Vertical(_)
        | Crs::Compound(_)
        | Crs::Engineering(_)
        | Crs::Temporal(_)
        | Crs::Parametric(_)
        | Crs::DerivedProjected(_) => None,
        // proj's createOperations sends a derived CRS through createOperationsDerivedTo, never between geodetic datums
        Crs::DerivedGeographic(_)
        | Crs::DerivedGeodetic(_)
        | Crs::DerivedVertical(_)
        | Crs::DerivedEngineering(_)
        | Crs::DerivedTemporal(_)
        | Crs::DerivedParametric(_) => None,
    }
}

pub(crate) fn datum_name(datum: &GeodeticDatum) -> String {
    match datum {
        GeodeticDatum::ReferenceFrame(frame) => frame.name.clone(),
        GeodeticDatum::Ensemble(ensemble) => ensemble.as_datum().name,
    }
}

pub(crate) fn is_same_geodetic_datum(datum: &GeodeticDatum, other: &GeodeticDatum) -> bool {
    // proj's isSameGeodeticDatum
    let (name, other_name) = (datum_name(datum), datum_name(other));
    if (name == "unknown") != (other_name == "unknown") {
        return false;
    }
    datum.reference_frame_is_equivalent_to(other)
}

pub(crate) fn axis_count(crs: &Crs) -> usize {
    match crs {
        Crs::Geographic(geographic) => geographic.coordinate_system.axes.len(),
        Crs::Geodetic(geodetic) => geodetic.coordinate_system.axes().len(),
        Crs::Projected(projected) => projected.coordinate_system.axes.len(),
        Crs::Bound(bound) => axis_count(&bound.source_crs),
        Crs::Vertical(vertical) => vertical.coordinate_system.axes.len(),
        Crs::Compound(compound) => compound.components.iter().map(axis_count).sum(),
        Crs::Engineering(engineering) => engineering.coordinate_system.axes().len(),
        Crs::DerivedProjected(derived) => derived.coordinate_system.axes().len(),
        Crs::DerivedGeographic(derived) => derived.coordinate_system.axes.len(),
        Crs::DerivedGeodetic(derived) => derived.coordinate_system.axes().len(),
        Crs::DerivedVertical(derived) => derived.coordinate_system.axes.len(),
        Crs::Temporal(crs) => crs.coordinate_system.axes.len(),
        Crs::Parametric(crs) => crs.coordinate_system.axes.len(),
        Crs::DerivedEngineering(crs) => crs.coordinate_system.axes().len(),
        Crs::DerivedTemporal(crs) => crs.coordinate_system.axes.len(),
        Crs::DerivedParametric(crs) => crs.coordinate_system.axes.len(),
    }
}

pub(crate) fn ballpark_geographic_offset(
    source: &Crs,
    target: &Crs,
    force_ballpark: bool,
) -> CandidateOperation {
    // proj's createBallparkGeographicOffset
    let same_datum = !force_ballpark
        && matches!((source, target), (Crs::Geographic(_), Crs::Geographic(_)))
        && match (geodetic_datum(source), geodetic_datum(target)) {
            (Some(datum), Some(other)) => is_same_geodetic_datum(datum, other),
            _ => false,
        };
    let name_prefix = if same_datum {
        NULL_GEOGRAPHIC_OFFSET
    } else {
        BALLPARK_GEOGRAPHIC_OFFSET
    };
    let source_extent = crs_area_of_use(source);
    let same_extent = source_extent.is_some() && source_extent == crs_area_of_use(target);
    let area = match source_extent {
        Some(extent) if same_extent => extent,
        _ => AreaOfUse::world(),
    };
    let accuracies = if same_datum {
        vec!["0".to_string()]
    } else {
        Vec::new()
    };
    let zero_angle = || Measure::new(0.0, UnitOfMeasure::degree());
    let three_dimensional = axis_count(source) == 3 || axis_count(target) == 3;
    let method = if three_dimensional {
        epsg_method(METHOD_GEOGRAPHIC_3D_OFFSETS, "Geographic3D offsets")
    } else {
        epsg_method(METHOD_GEOGRAPHIC_2D_OFFSETS, "Geographic2D offsets")
    };
    let mut parameter_values = vec![
        measure_value(PARAMETER_LATITUDE_OFFSET, zero_angle()),
        measure_value(PARAMETER_LONGITUDE_OFFSET, zero_angle()),
    ];
    if three_dimensional {
        parameter_values.push(measure_value(
            PARAMETER_VERTICAL_OFFSET,
            Measure::new(0.0, UnitOfMeasure::metre()),
        ));
    }
    transformation(
        build_operation_name(name_prefix, source, target),
        source,
        target,
        method,
        parameter_values,
        accuracies,
        Some(area),
    )
}

pub(crate) fn transformation_name(source: &Crs, target: &Crs) -> String {
    // proj's buildTransfName, which adds no 2D, 3D or geocentric qualifier
    format!("Transformation from {} to {}", source.name(), target.name())
}

pub(crate) fn longitude_rotation(
    name: String,
    source: &Crs,
    target: &Crs,
    offset: Measure,
) -> CandidateOperation {
    // proj's Transformation::createLongitudeRotation stores an accuracy of 0 from buildAccuracyZero
    transformation(
        name,
        source,
        target,
        epsg_method(METHOD_LONGITUDE_ROTATION, "Longitude rotation"),
        vec![measure_value(PARAMETER_LONGITUDE_OFFSET, offset)],
        vec!["0".to_string()],
        Some(AreaOfUse::world()),
    )
}

pub(crate) fn null_geocentric_translation(source: &Crs, target: &Crs) -> CandidateOperation {
    zero_geocentric_translation(
        NULL_GEOCENTRIC_TRANSLATION,
        source,
        target,
        vec!["0".to_string()],
    )
}

pub(crate) fn ballpark_geocentric_translation(source: &Crs, target: &Crs) -> CandidateOperation {
    zero_geocentric_translation(BALLPARK_GEOCENTRIC_TRANSLATION, source, target, Vec::new())
}

fn zero_geocentric_translation(
    name_prefix: &str,
    source: &Crs,
    target: &Crs,
    accuracies: Vec<String>,
) -> CandidateOperation {
    // proj names these without the qualifiers buildOpName adds
    let name = format!("{name_prefix} from {} to {}", source.name(), target.name());
    let zero_metres = || Measure::new(0.0, UnitOfMeasure::metre());
    transformation(
        name,
        source,
        target,
        epsg_method(
            METHOD_GEOCENTRIC_TRANSLATION_GEOCENTRIC,
            "Geocentric translations (geocentric domain)",
        ),
        vec![
            measure_value(PARAMETER_X_AXIS_TRANSLATION, zero_metres()),
            measure_value(PARAMETER_Y_AXIS_TRANSLATION, zero_metres()),
            measure_value(PARAMETER_Z_AXIS_TRANSLATION, zero_metres()),
        ],
        accuracies,
        Some(AreaOfUse::world()),
    )
}

pub(crate) fn conversion(
    name: String,
    method: OperationMethod,
    source: &Crs,
    target: &Crs,
) -> CandidateOperation {
    CandidateOperation::new(CoordinateOperation::Conversion {
        conversion: Conversion {
            name,
            identifiers: Vec::new(),
            method,
            parameter_values: Vec::new(),
            interpolation_crs: None,
        },
        source_crs: Arc::new(source.clone()),
        target_crs: Arc::new(target.clone()),
    })
}

pub(crate) fn axis_order_reversal(
    three_dimensional: bool,
    source: &Crs,
    target: &Crs,
) -> CandidateOperation {
    // proj's Conversion::createAxisOrderReversal
    if three_dimensional {
        return conversion(
            "axis order change (geographic3D horizontal)".to_string(),
            epsg_method(
                METHOD_AXIS_ORDER_REVERSAL_3D,
                "Axis Order Reversal (Geographic3D horizontal)",
            ),
            source,
            target,
        );
    }
    conversion(
        "axis order change (2D)".to_string(),
        epsg_method(METHOD_AXIS_ORDER_REVERSAL_2D, "Axis Order Reversal (2D)"),
        source,
        target,
    )
}

pub(crate) fn normalized_for_visualization(
    operation: &CoordinateOperation,
) -> Result<CoordinateOperation, Error> {
    // CoordinateOperation::normalizeForVisualization
    let (source, target) = (operation.source_crs(), operation.target_crs());
    let (swap_source, swap_target) = axis_swaps_with_horizontal_pass_through(
        source,
        target,
        axis_order_must_be_switched(source),
        axis_order_must_be_switched(target),
    );
    if !swap_source && !swap_target {
        return Ok(operation.clone());
    }
    let mut steps = Vec::new();
    let normalized_source = if swap_source {
        let normalized = source.normalized_for_visualization()?;
        steps.push(axis_order_reversal(false, &normalized, source).operation);
        normalized
    } else {
        source.clone()
    };
    match operation {
        CoordinateOperation::Concatenated(concatenated) => {
            steps.extend(concatenated.steps.iter().cloned());
        }
        single => steps.push(single.clone()),
    }
    let normalized_target = if swap_target {
        let normalized = target.normalized_for_visualization()?;
        steps.push(axis_order_reversal(false, target, &normalized).operation);
        normalized
    } else {
        target.clone()
    };
    let name = operation.name();
    Ok(CoordinateOperation::Concatenated(ConcatenatedOperation {
        name: if name.is_empty() {
            String::new()
        } else {
            format!("{name}{NORMALIZED_AXIS_ORDER_SUFFIX}")
        },
        identifiers: modified_identifiers(operation.identifiers(), false, true),
        remarks: operation.remarks().to_string(),
        domains: Vec::new(),
        source_crs: Arc::new(normalized_source),
        target_crs: Arc::new(normalized_target),
        steps,
        accuracies: Vec::new(),
    }))
}

pub(crate) fn geographic_geocentric_conversion(source: &Crs, target: &Crs) -> CandidateOperation {
    // proj's Conversion::createGeographicGeocentric
    conversion(
        build_operation_name("Conversion", source, target),
        epsg_method(
            METHOD_GEOGRAPHIC_GEOCENTRIC,
            "Geographic/geocentric conversions",
        ),
        source,
        target,
    )
}

pub(crate) fn geographic_geocentric_latitude_conversion(
    source: &Crs,
    target: &Crs,
) -> CandidateOperation {
    // proj's Conversion::createGeographicGeocentricLatitude
    conversion(
        build_operation_name("Conversion", source, target),
        OperationMethod {
            name: GEOGRAPHIC_GEOCENTRIC_LATITUDE.to_string(),
            identifiers: Vec::new(),
            approximate_transverse_mercator: false,
        },
        source,
        target,
    )
}

pub(crate) fn unnamed_datum(
    ellipsoid: &Ellipsoid,
    prime_meridian: &PrimeMeridian,
) -> GeodeticDatum {
    // proj's GeodeticReferenceFrame::create with an empty property map
    GeodeticDatum::ReferenceFrame(Arc::new(GeodeticReferenceFrame {
        name: String::new(),
        identifiers: Vec::new(),
        remarks: String::new(),
        domains: Vec::new(),
        anchor: None,
        anchor_epoch: None,
        ellipsoid: ellipsoid.clone(),
        prime_meridian: prime_meridian.clone(),
        dynamic: None,
    }))
}

pub(crate) fn intermediate_geographic_crs(
    name: String,
    domains: Vec<ObjectDomain>,
    datum: GeodeticDatum,
    coordinate_system: EllipsoidalCs,
) -> Crs {
    Crs::Geographic(GeographicCrs {
        name,
        identifiers: Vec::new(),
        remarks: String::new(),
        domains,
        deprecated: false,
        datum,
        coordinate_system,
        coordinate_system_is_implicit: false,
        wkt1_compound_form: None,
    })
}
