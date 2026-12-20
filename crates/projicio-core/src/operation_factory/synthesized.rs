// adapted from PROJ src/iso19111/operation/coordinateoperationfactory.cpp, transformation.cpp, conversion.cpp and singleoperation.cpp (CoordinateOperation::normalizeForVisualization) (MIT), see LICENSES/PROJ-MIT.txt

#[cfg(feature = "registry")]
mod search_only;
#[cfg(feature = "registry")]
pub(crate) use search_only::{
    ballpark_geocentric_translation, ballpark_geographic_offset, datum_name,
    geographic_geocentric_conversion, geographic_geocentric_latitude_conversion,
    intermediate_geographic_crs, is_same_geodetic_datum, longitude_rotation, measure_value,
    normalized_for_visualization, null_geocentric_translation, transformation, transformation_name,
    unnamed_datum,
};

use std::sync::Arc;

use super::candidate::CandidateOperation;
use crate::iso19111::coordinate_system::CoordinateSystemAxis;
use crate::iso19111::datum::GeodeticDatum;
use crate::iso19111::metadata::Identifier;
use crate::iso19111::method_and_parameter_codes::{
    METHOD_AXIS_ORDER_REVERSAL_2D, METHOD_AXIS_ORDER_REVERSAL_3D,
};
use crate::iso19111::operation::{Conversion, OperationMethod};
use crate::iso19111::{CoordinateOperation, Crs};

pub(crate) fn epsg_method(code: i32, name: &str) -> OperationMethod {
    OperationMethod {
        name: name.to_string(),
        approximate_transverse_mercator: false,
        identifiers: vec![Identifier::new("EPSG", &code.to_string())],
    }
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

pub(crate) fn axis_count(crs: &Crs) -> usize {
    axes_of_crs(crs).len()
}

pub(crate) fn axes_of_crs(crs: &Crs) -> Vec<&CoordinateSystemAxis> {
    match crs {
        Crs::Geographic(geographic) => geographic.coordinate_system.axes.iter().collect(),
        Crs::Geodetic(geodetic) => geodetic.coordinate_system.axes().iter().collect(),
        Crs::Projected(projected) => projected.coordinate_system.axes.iter().collect(),
        Crs::Bound(bound) => axes_of_crs(&bound.source_crs),
        Crs::Vertical(vertical) => vertical.coordinate_system.axes.iter().collect(),
        Crs::Compound(compound) => compound.components.iter().flat_map(axes_of_crs).collect(),
        Crs::Engineering(engineering) => engineering.coordinate_system.axes().iter().collect(),
        Crs::DerivedProjected(derived) => derived.coordinate_system.axes().iter().collect(),
        Crs::DerivedGeographic(derived) => derived.coordinate_system.axes.iter().collect(),
        Crs::DerivedGeodetic(derived) => derived.coordinate_system.axes().iter().collect(),
        Crs::DerivedVertical(derived) => derived.coordinate_system.axes.iter().collect(),
        Crs::Temporal(crs) => crs.coordinate_system.axes.iter().collect(),
        Crs::Parametric(crs) => crs.coordinate_system.axes.iter().collect(),
        Crs::DerivedEngineering(crs) => crs.coordinate_system.axes().iter().collect(),
        Crs::DerivedTemporal(crs) => crs.coordinate_system.axes.iter().collect(),
        Crs::DerivedParametric(crs) => crs.coordinate_system.axes.iter().collect(),
    }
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
