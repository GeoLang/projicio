// adapted from PROJ src/iso19111/operation/coordinateoperationfactory.cpp (createOperationsVertToVert, createOperationsVertToGeog, createOperationsVertToGeogSynthetized, createOperationsBoundToVert, createOperationsBoundToGeog, createOperationsGeogToVertFromGeoid, createOperationsGeogToVertWithIntermediateVert, createOperationsVertToVertWithIntermediateVert, createOperationsGeogToVertWithAlternativeGeog, createOperationsFromDatabaseWithVertCRS, findOpsInRegistryDirectTo, findCandidateVertCRSForDatum, createOperationsCompoundToGeog, createOperationsCompoundToCompound, getInterpolationGeogCRS, useCompatibleTransformationsForSameSourceTarget, createHorizVerticalPROJBased, createHorizVerticalHorizPROJBased, createHorizNullVerticalPROJBased) and src/iso19111/crs.cpp (promoteTo3D, demoteTo2D, is2DPartOf3D) (MIT), see LICENSES/PROJ-MIT.txt

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Arc, OnceLock};

use super::{
    RegistryAuthority, Search, exact_name_search_up_to_two, geographic_to_geographic, inverses,
    operations_from_any, registered_crs_code,
};
use crate::Error;
use crate::iso19111::authority_factory::{
    GridNames, OperationOrConversion, create_vertical_datum_of, operation_or_conversion,
};
use crate::iso19111::common::{Measure, ObjectDomain, UnitOfMeasure};
use crate::iso19111::coordinate_operation::{
    PARAMETER_X_AXIS_TRANSLATION, PARAMETER_Z_AXIS_TRANSLATION, build_operation_name,
};
use crate::iso19111::coordinate_system::{
    AxisDirection, CartesianCs, CoordinateSystem, CoordinateSystemAxis, EllipsoidalCs, VerticalCs,
};
use crate::iso19111::datum::VerticalReferenceFrame;
use crate::iso19111::metadata::Identifier;
use crate::iso19111::method_and_parameter_codes::{
    HEIGHT_TO_GEOGRAPHIC_3D, HORIZONTAL_SHIFT_GTIFF, METHOD_CARTESIAN_GRID_OFFSETS,
    METHOD_CHANGE_VERTICAL_UNIT, METHOD_GEOCENTRIC_TRANSLATION_GEOCENTRIC,
    METHOD_GEOCENTRIC_TRANSLATION_GEOGRAPHIC_2D, METHOD_GEOCENTRIC_TRANSLATION_GEOGRAPHIC_3D,
    METHOD_HEIGHT_DEPTH_REVERSAL, PARAMETER_EASTING_OFFSET, PARAMETER_GEOID_CORRECTION_FILE,
    PARAMETER_NORTHING_OFFSET, PARAMETER_UNIT_CONVERSION_SCALAR,
};
use crate::iso19111::operation::{
    Conversion, OperationMethod, OperationParameter, OperationParameterValue, ParameterValue,
    Transformation,
};
use crate::iso19111::{
    BoundCrs, CompoundCrs, CoordinateOperation, Crs, DerivedGeodeticBaseCrs, DerivedGeographicCrs,
    EngineeringCrs, ExtractedGeographicCrs, ExtractedVerticalCrs, GeodeticBaseCrs, GeographicCrs,
    GeoidModel, NameTable, ProjBasedOperation, ProjectedCrs, VerticalCrs, VerticalHorizontalCrs,
    first_epsg_geographic_crs_named, objects_named, proj_to_string,
};
use crate::operation_factory::candidate::{
    BALLPARK_VERTICAL_TRANSFORMATION, CandidateOperation, INVERSE_OF, NULL_GEOGRAPHIC_OFFSET,
    accuracy_of_steps, candidates_equivalent, concatenate, concatenated_name, crs_equivalent,
    extent_of, extent_of_steps,
};
use crate::operation_factory::context::GridAvailabilityUse;
use crate::operation_factory::extent::{AreaOfUse, crs_area_of_use};
use crate::operation_factory::filter::grid_info;
use crate::operation_factory::synthesized::{
    datum_name, epsg_method, geodetic_datum, measure_value, transformation,
};
use crate::registry::{
    self, Authority, AuthorityCode, AuthorityCrsKind, CrsCode, DirectedOperation, GeodeticCrsType,
    ObjectCode, ObjectNameRecord, ObjectNameTable, OperationCode, OperationKind,
};

const BALLPARK_VERTICAL_TRANSFORMATION_WITHOUT_ELLIPSOIDAL_HEIGHT: &str =
    "ballpark vertical transformation, without ellipsoid height to vertical height correction";
const PROMOTED_TO_3D_PRELUDE: &str = "Promoted to 3D from ";
// Helmert methods around which MyPROJStringExportableHorizVerticalHorizPROJBased writes a push and pop of the horizontal coordinates
const GEOCENTRIC_TRANSLATION_METHODS: [i32; 3] = [
    METHOD_GEOCENTRIC_TRANSLATION_GEOCENTRIC,
    METHOD_GEOCENTRIC_TRANSLATION_GEOGRAPHIC_2D,
    METHOD_GEOCENTRIC_TRANSLATION_GEOGRAPHIC_3D,
];
const ROTATING_HELMERT_METHODS: [i32; 16] = [
    1032, 1132, 9607, 1133, 1038, 1149, 1140, 1056, 1057, 1058, 1033, 9606, 1037, 1053, 1054, 1055,
];

fn ellipsoidal_height_metre() -> CoordinateSystemAxis {
    CoordinateSystemAxis::ellipsoidal_height_up(&UnitOfMeasure::metre())
}

pub(super) fn is_2d_part_of_3d(
    geographic: ExtractedGeographicCrs<'_>,
    other: &GeographicCrs,
) -> bool {
    // proj's GeographicCRS::is2DPartOf3D
    let (axes, other_axes) = (
        &geographic.coordinate_system().axes,
        &other.coordinate_system.axes,
    );
    axes.len() == 2
        && other_axes.len() == 3
        && axes[0].is_equivalent_to(&other_axes[0])
        && axes[1].is_equivalent_to(&other_axes[1])
        && geographic
            .datum()
            .reference_frame_is_equivalent_without_aliases_to(&other.datum)
}

fn promoted_domains(domains: &[ObjectDomain]) -> Vec<ObjectDomain> {
    // proj propagates only the extent, not the scope
    domains
        .iter()
        .filter(|domain| domain.domain_of_validity.is_some())
        .map(|domain| ObjectDomain {
            scope: None,
            domain_of_validity: domain.domain_of_validity.clone(),
        })
        .collect()
}

fn promoted_remarks(identifiers: &[Identifier], remarks: &str) -> String {
    if identifiers.len() != 1 {
        return remarks.to_string();
    }
    let mut promoted = format!(
        "{PROMOTED_TO_3D_PRELUDE}{}:{}",
        identifiers[0].code_space, identifiers[0].code
    );
    if !remarks.is_empty() {
        promoted.push_str(". ");
        promoted.push_str(remarks);
    }
    promoted
}

pub(crate) fn promote_to_3d(crs: &Crs) -> Crs {
    // proj's CRS::promoteTo3D takes the height unit from the first axis of a projected or engineering CRS, or of a BoundCRS's base CRS
    let unit_crs = match crs {
        Crs::Bound(bound) => &*bound.source_crs,
        other => other,
    };
    let vertical_axis = match unit_crs {
        Crs::Projected(projected) => {
            CoordinateSystemAxis::ellipsoidal_height_up(&projected.coordinate_system.axes[0].unit)
        }
        Crs::Engineering(engineering) => {
            CoordinateSystemAxis::engineering_up(&engineering.coordinate_system.axes()[0].unit)
        }
        Crs::DerivedEngineering(derived) => {
            CoordinateSystemAxis::engineering_up(&derived.coordinate_system.axes()[0].unit)
        }
        _ => ellipsoidal_height_metre(),
    };
    promote_to_3d_with_axis(crs, &vertical_axis)
}

fn promote_geographic_to_3d(
    geographic: &GeographicCrs,
    vertical_axis: &CoordinateSystemAxis,
) -> GeographicCrs {
    let axes = &geographic.coordinate_system.axes;
    if axes.len() != 2 {
        return geographic.clone();
    }
    // the EPSG dataset gives a geographic 3D CRS the name of its 2D one
    if let Some(registered) =
        first_epsg_geographic_crs_named(geographic, GeodeticCrsType::Geographic3D)
    {
        if registered.coordinate_system.axes[2].is_equivalent_to(vertical_axis)
            && is_2d_part_of_3d(ExtractedGeographicCrs::Geographic(geographic), &registered)
        {
            return registered;
        }
    }
    GeographicCrs {
        name: geographic.name.clone(),
        identifiers: Vec::new(),
        remarks: promoted_remarks(&geographic.identifiers, &geographic.remarks),
        domains: promoted_domains(&geographic.domains),
        deprecated: false,
        datum: geographic.datum.clone(),
        coordinate_system: EllipsoidalCs {
            identifiers: Vec::new(),
            axes: vec![axes[0].clone(), axes[1].clone(), vertical_axis.clone()],
        },
        coordinate_system_is_implicit: false,
        wkt1_compound_form: None,
    }
}

fn promote_derived_geographic_to_3d(
    derived: &DerivedGeographicCrs,
    vertical_axis: &CoordinateSystemAxis,
) -> DerivedGeographicCrs {
    let axes = &derived.coordinate_system.axes;
    if axes.len() != 2 {
        return derived.clone();
    }
    // proj's CRS::promoteTo3D promotes the base CRS with its default height axis, and returns a GeodeticCRS other than geographic unchanged
    let base_crs = match &*derived.base_crs {
        DerivedGeodeticBaseCrs::Geographic(base) => DerivedGeodeticBaseCrs::Geographic(
            promote_geographic_to_3d(base, &ellipsoidal_height_metre()),
        ),
        DerivedGeodeticBaseCrs::DerivedGeographic(base) => {
            DerivedGeodeticBaseCrs::DerivedGeographic(promote_derived_geographic_to_3d(
                base,
                &ellipsoidal_height_metre(),
            ))
        }
        base @ (DerivedGeodeticBaseCrs::Geodetic(_)
        | DerivedGeodeticBaseCrs::DerivedGeodetic(_)) => base.clone(),
    };
    DerivedGeographicCrs {
        name: derived.name.clone(),
        identifiers: Vec::new(),
        remarks: promoted_remarks(&derived.identifiers, &derived.remarks),
        domains: promoted_domains(&derived.domains),
        base_crs: Box::new(base_crs),
        deriving_conversion: derived.deriving_conversion.clone(),
        coordinate_system: EllipsoidalCs {
            identifiers: Vec::new(),
            axes: vec![axes[0].clone(), axes[1].clone(), vertical_axis.clone()],
        },
    }
}

fn promote_to_3d_with_axis(crs: &Crs, vertical_axis: &CoordinateSystemAxis) -> Crs {
    // proj's CRS::promoteTo3D, without derived projected CRSs
    match crs {
        Crs::Bound(bound) => {
            let source_crs = Arc::new(promote_to_3d_with_axis(&bound.source_crs, vertical_axis));
            let transformation = &bound.transformation;
            let has_towgs84 = transformation.towgs84_parameters().is_some();
            // proj keeps the 2D hub of a transformation by grid
            if !has_towgs84 {
                return Crs::Bound(BoundCrs {
                    source_crs,
                    ..bound.clone()
                });
            }
            Crs::Bound(BoundCrs {
                source_crs,
                target_crs: Arc::new(promote_to_3d(&bound.target_crs)),
                transformation: Transformation {
                    source_crs: Arc::new(promote_to_3d(&transformation.source_crs)),
                    target_crs: Arc::new(promote_to_3d(&transformation.target_crs)),
                    ..transformation.clone()
                },
                ..bound.clone()
            })
        }
        Crs::Geographic(geographic) => {
            Crs::Geographic(promote_geographic_to_3d(geographic, vertical_axis))
        }
        Crs::DerivedGeographic(derived) => {
            Crs::DerivedGeographic(promote_derived_geographic_to_3d(derived, vertical_axis))
        }
        Crs::Projected(projected) if projected.coordinate_system.axes.len() == 2 => {
            let axes = &projected.coordinate_system.axes;
            Crs::Projected(ProjectedCrs {
                name: projected.name.clone(),
                identifiers: Vec::new(),
                remarks: promoted_remarks(&projected.identifiers, &projected.remarks),
                domains: promoted_domains(&projected.domains),
                deprecated: false,
                base_crs: Box::new(match &*projected.base_crs {
                    GeodeticBaseCrs::Geographic(base) => GeodeticBaseCrs::Geographic(
                        promote_geographic_to_3d(base, &ellipsoidal_height_metre()),
                    ),
                    base @ GeodeticBaseCrs::Geodetic(_) => base.clone(),
                }),
                conversion: projected.conversion.clone(),
                coordinate_system: CartesianCs {
                    identifiers: Vec::new(),
                    axes: vec![axes[0].clone(), axes[1].clone(), vertical_axis.clone()],
                },
                coordinate_system_is_implicit: false,
                wkt1_compound_form: None,
            })
        }
        Crs::Engineering(engineering) if engineering.coordinate_system.axes().len() == 2 => {
            let axes = engineering.coordinate_system.axes();
            Crs::Engineering(EngineeringCrs {
                name: engineering.name.clone(),
                identifiers: Vec::new(),
                remarks: promoted_remarks(&engineering.identifiers, &engineering.remarks),
                domains: promoted_domains(&engineering.domains),
                datum: engineering.datum.clone(),
                coordinate_system: CoordinateSystem::Cartesian(CartesianCs {
                    identifiers: Vec::new(),
                    axes: vec![axes[0].clone(), axes[1].clone(), vertical_axis.clone()],
                }),
            })
        }
        _ => crs.clone(),
    }
}

fn demote_geographic_to_2d(geographic: &GeographicCrs) -> GeographicCrs {
    // proj's GeographicCRS::demoteTo2D
    let axes = &geographic.coordinate_system.axes;
    if axes.len() != 3 {
        return geographic.clone();
    }
    if let Some(registered) =
        first_epsg_geographic_crs_named(geographic, GeodeticCrsType::Geographic2D)
    {
        if is_2d_part_of_3d(ExtractedGeographicCrs::Geographic(&registered), geographic) {
            return registered;
        }
    }
    GeographicCrs {
        name: geographic.name.clone(),
        identifiers: Vec::new(),
        remarks: String::new(),
        domains: Vec::new(),
        deprecated: false,
        datum: geographic.datum.clone(),
        coordinate_system: EllipsoidalCs {
            identifiers: Vec::new(),
            axes: vec![axes[0].clone(), axes[1].clone()],
        },
        coordinate_system_is_implicit: false,
        wkt1_compound_form: None,
    }
}

fn demote_derived_geographic_to_2d(derived: &DerivedGeographicCrs) -> DerivedGeographicCrs {
    // proj's DerivedGeographicCRS::demoteTo2D
    let axes = &derived.coordinate_system.axes;
    if axes.len() != 3 {
        return derived.clone();
    }
    // proj's CRS::demoteTo2D returns a GeodeticCRS other than geographic unchanged
    let base_crs = match &*derived.base_crs {
        DerivedGeodeticBaseCrs::Geographic(base) => {
            DerivedGeodeticBaseCrs::Geographic(demote_geographic_to_2d(base))
        }
        DerivedGeodeticBaseCrs::DerivedGeographic(base) => {
            DerivedGeodeticBaseCrs::DerivedGeographic(demote_derived_geographic_to_2d(base))
        }
        base @ (DerivedGeodeticBaseCrs::Geodetic(_)
        | DerivedGeodeticBaseCrs::DerivedGeodetic(_)) => base.clone(),
    };
    DerivedGeographicCrs {
        name: derived.name.clone(),
        identifiers: Vec::new(),
        remarks: String::new(),
        domains: Vec::new(),
        base_crs: Box::new(base_crs),
        deriving_conversion: derived.deriving_conversion.clone(),
        coordinate_system: EllipsoidalCs {
            identifiers: Vec::new(),
            axes: vec![axes[0].clone(), axes[1].clone()],
        },
    }
}

pub(in crate::operation_factory) fn demote_to_2d(crs: &Crs) -> Crs {
    // proj's CRS::demoteTo2D, without derived projected CRSs and bound CRSs
    match crs {
        Crs::Geographic(geographic) => Crs::Geographic(demote_geographic_to_2d(geographic)),
        Crs::DerivedGeographic(derived) => {
            Crs::DerivedGeographic(demote_derived_geographic_to_2d(derived))
        }
        Crs::Projected(projected) if projected.coordinate_system.axes.len() == 3 => {
            let axes = &projected.coordinate_system.axes;
            Crs::Projected(ProjectedCrs {
                name: projected.name.clone(),
                identifiers: Vec::new(),
                remarks: String::new(),
                domains: Vec::new(),
                deprecated: false,
                base_crs: Box::new(match &*projected.base_crs {
                    GeodeticBaseCrs::Geographic(base) => {
                        GeodeticBaseCrs::Geographic(demote_geographic_to_2d(base))
                    }
                    base @ GeodeticBaseCrs::Geodetic(_) => base.clone(),
                }),
                conversion: projected.conversion.clone(),
                coordinate_system: CartesianCs {
                    identifiers: Vec::new(),
                    axes: vec![axes[0].clone(), axes[1].clone()],
                },
                coordinate_system_is_implicit: false,
                wkt1_compound_form: None,
            })
        }
        Crs::Compound(compound) if compound.components.len() >= 2 => compound.components[0].clone(),
        // proj's EngineeringCRS::demoteTo2D keeps the name alone
        Crs::Engineering(engineering) if engineering.coordinate_system.axes().len() == 3 => {
            let axes = engineering.coordinate_system.axes();
            Crs::Engineering(EngineeringCrs {
                name: engineering.name.clone(),
                identifiers: Vec::new(),
                remarks: String::new(),
                domains: Vec::new(),
                datum: engineering.datum.clone(),
                coordinate_system: CoordinateSystem::Cartesian(CartesianCs {
                    identifiers: Vec::new(),
                    axes: vec![axes[0].clone(), axes[1].clone()],
                }),
            })
        }
        _ => crs.clone(),
    }
}

fn geodetic_datum_name(crs: &Crs) -> Option<String> {
    // proj's extractGeodeticCRS followed by datumNonNull()->nameStr()
    match crs {
        Crs::Geographic(_) | Crs::Geodetic(_) => geodetic_datum(crs).map(datum_name),
        Crs::Projected(projected) => Some(datum_name(projected.base_crs.datum())),
        Crs::DerivedProjected(derived) => Some(datum_name(derived.base_crs.base_crs.datum())),
        Crs::DerivedGeographic(derived) => Some(datum_name(derived.base_crs.datum())),
        Crs::DerivedGeodetic(derived) => Some(datum_name(derived.base_crs.datum())),
        Crs::Bound(bound) => geodetic_datum_name(&bound.source_crs),
        Crs::Compound(compound) => compound.components.first().and_then(geodetic_datum_name),
        Crs::Vertical(_)
        | Crs::Engineering(_)
        | Crs::DerivedVertical(_)
        | Crs::Temporal(_)
        | Crs::Parametric(_)
        | Crs::DerivedEngineering(_)
        | Crs::DerivedTemporal(_)
        | Crs::DerivedParametric(_) => None,
    }
}

fn vertical_axis(vertical: &VerticalCrs) -> &CoordinateSystemAxis {
    &vertical.coordinate_system.axes[0]
}

fn height_depth_reversal(source: AxisDirection, target: AxisDirection) -> bool {
    matches!(
        (source, target),
        (AxisDirection::Up, AxisDirection::Down) | (AxisDirection::Down, AxisDirection::Up)
    )
}

fn shared_area(source: &Crs, target: &Crs) -> AreaOfUse {
    let source_extent = crs_area_of_use(source);
    match source_extent {
        Some(extent) if Some(&extent) == crs_area_of_use(target).as_ref() => extent,
        _ => AreaOfUse::world(),
    }
}

pub(super) fn unit_conversion_scalar(factor: f64) -> OperationParameterValue {
    measure_value(
        PARAMETER_UNIT_CONVERSION_SCALAR,
        Measure::new(factor, UnitOfMeasure::scale_unity()),
    )
}

fn change_vertical_unit_transformation(
    name: String,
    source: &Crs,
    target: &Crs,
    factor: f64,
    area: AreaOfUse,
) -> CandidateOperation {
    // proj's Transformation::createChangeVerticalUnit, which vertToVert marks as ballpark
    transformation(
        name,
        source,
        target,
        epsg_method(METHOD_CHANGE_VERTICAL_UNIT, "Change of Vertical Unit"),
        vec![unit_conversion_scalar(factor)],
        Vec::new(),
        Some(area),
    )
    .with_ballpark(true)
}

pub(super) fn vertical_conversion(
    name: String,
    source: &Crs,
    target: &Crs,
    method: OperationMethod,
    parameter_values: Vec<OperationParameterValue>,
) -> CandidateOperation {
    // proj's conversions keep their domain in the conversion, which projicio's Conversion does not hold
    CandidateOperation::new(CoordinateOperation::Conversion {
        conversion: Conversion {
            name,
            identifiers: Vec::new(),
            method,
            parameter_values,
            interpolation_crs: None,
        },
        source_crs: Arc::new(source.clone()),
        target_crs: Arc::new(target.clone()),
    })
}

fn ballpark_vertical_to_vertical_name(source: &Crs, target: &Crs) -> String {
    // proj's getBallparkTransformationVertToVert
    format!(
        "Transformation from {} to {} ({BALLPARK_VERTICAL_TRANSFORMATION})",
        source.name(),
        target.name()
    )
}

pub(super) fn vertical_to_vertical(
    source: &Crs,
    source_vertical: &VerticalCrs,
    target: &Crs,
    target_vertical: &VerticalCrs,
) -> Result<CandidateOperation, Error> {
    // proj's createOperationsVertToVert
    let equivalent_datum = source_vertical
        .datum
        .is_equivalent_to(&target_vertical.datum);
    let (source_axis, target_axis) = (
        vertical_axis(source_vertical),
        vertical_axis(target_vertical),
    );
    let source_factor = source_axis.unit.conversion_to_si;
    let target_factor = target_axis.unit.conversion_to_si;
    let reversal = height_depth_reversal(source_axis.direction, target_axis.direction);
    if target_factor == 0.0 {
        return Err(Error::Factory {
            kind: "coordinate operation",
            code: format!("{} to {}", source.name(), target.name()),
            reason: "Conversion factor of target unit is 0".to_string(),
        });
    }
    let factor = source_factor / target_factor;
    let signed_factor = if reversal { -factor } else { factor };
    let area = shared_area(source, target);
    if !equivalent_datum {
        return Ok(change_vertical_unit_transformation(
            ballpark_vertical_to_vertical_name(source, target),
            source,
            target,
            signed_factor,
            area,
        ));
    }
    let name = format!("Conversion from {} to {}", source.name(), target.name());
    if source_factor != target_factor || !reversal {
        return Ok(vertical_conversion(
            name,
            source,
            target,
            epsg_method(METHOD_CHANGE_VERTICAL_UNIT, "Change of Vertical Unit"),
            vec![unit_conversion_scalar(signed_factor)],
        ));
    }
    Ok(vertical_conversion(
        name,
        source,
        target,
        epsg_method(METHOD_HEIGHT_DEPTH_REVERSAL, "Height Depth Reversal"),
        Vec::new(),
    ))
}

pub(super) fn engineering_identity(source: &Crs, target: &Crs) -> CandidateOperation {
    // the identity transformation createOperations ends on for two equivalent engineering CRSs
    transformation(
        format!(
            "Identity transformation from {} to {}",
            source.name(),
            target.name()
        ),
        source,
        target,
        epsg_method(METHOD_CARTESIAN_GRID_OFFSETS, "Cartesian Grid Offsets"),
        [PARAMETER_EASTING_OFFSET, PARAMETER_NORTHING_OFFSET]
            .iter()
            .map(|code| measure_value(*code, Measure::new(0.0, UnitOfMeasure::metre())))
            .collect(),
        vec!["0".to_string()],
        Some(AreaOfUse::world()),
    )
}

fn is_noop_horizontal(operation: &CandidateOperation) -> bool {
    operation.name().starts_with(NULL_GEOGRAPHIC_OFFSET) && !operation.name().contains(" + ")
}

fn accuracies_of(operations: &[CoordinateOperation]) -> Vec<String> {
    let accuracy = accuracy_of_steps(operations);
    if accuracy >= 0.0 {
        vec![proj_to_string(accuracy, 15)]
    } else {
        Vec::new()
    }
}

fn remarks_of(operations: &[&CoordinateOperation]) -> String {
    // proj's getRemarks
    let without_wrapper = |authority: &str, wrapper: &str| -> String {
        authority
            .strip_prefix(wrapper)
            .and_then(|inner| inner.strip_suffix(')'))
            .unwrap_or(authority)
            .to_string()
    };
    let mut remarks = String::new();
    for operation in operations {
        let operation_remarks = operation.remarks();
        if operation_remarks.is_empty() {
            continue;
        }
        if !remarks.is_empty() {
            remarks.push('\n');
        }
        let name = operation.name();
        remarks.push_str("For ");
        remarks.push_str(name.strip_prefix(INVERSE_OF).unwrap_or(name));
        if let Some(identifier) = operation.identifiers().first() {
            let forward_authority = without_wrapper(identifier.code_space.as_str(), "INVERSE(");
            let authority = without_wrapper(forward_authority.as_str(), "DERIVED_FROM(");
            remarks.push_str(&format!(" ({authority}:{})", identifier.code));
        }
        remarks.push_str(": ");
        remarks.push_str(operation_remarks);
    }
    remarks
}

fn horizontal_vertical_proj_based(
    source: &Crs,
    target: &Crs,
    horizontal: &CandidateOperation,
    vertical: &CandidateOperation,
) -> Option<CandidateOperation> {
    // proj's createHorizVerticalPROJBased with checkExtent
    let steps = vec![horizontal.operation.clone(), vertical.operation.clone()];
    let (name, remarks, domains, accuracies, ballpark) = if is_noop_horizontal(horizontal) {
        let mut accuracies = vertical.operation.accuracies().to_vec();
        if accuracies.is_empty()
            && matches!(vertical.operation, CoordinateOperation::Conversion { .. })
        {
            accuracies.push("0".to_string());
        }
        (
            vertical.name().to_string(),
            vertical.operation.remarks().to_string(),
            extent_of(&vertical.operation)
                .area
                .iter()
                .map(AreaOfUse::to_domain)
                .collect(),
            accuracies,
            vertical.has_ballpark_transformation,
        )
    } else {
        let extent = extent_of_steps(&steps);
        if extent.empty_intersection {
            return None;
        }
        (
            concatenated_name(&steps),
            remarks_of(&[&horizontal.operation, &vertical.operation]),
            extent.area.iter().map(AreaOfUse::to_domain).collect(),
            accuracies_of(&steps),
            horizontal.has_ballpark_transformation || vertical.has_ballpark_transformation,
        )
    };
    Some(
        CandidateOperation::new(CoordinateOperation::ProjBased(ProjBasedOperation {
            name,
            remarks,
            domains,
            source_crs: Arc::new(source.clone()),
            target_crs: Arc::new(target.clone()),
            interpolation_crs: None,
            steps,
            inverse: false,
            horizontal_crs: VerticalHorizontalCrs::Target,
            restores_horizontal: false,
            accuracies,
        }))
        .with_ballpark(ballpark),
    )
}

fn helmert_method_code(operation: &CoordinateOperation) -> Option<i32> {
    // the method code proj compares for an inverted transformation is its forward method's
    let CoordinateOperation::Transformation(transformation) = operation else {
        return None;
    };
    let identifier = transformation.method.identifiers.first()?;
    if !matches!(identifier.code_space.as_str(), "EPSG" | "INVERSE(EPSG)") {
        return None;
    }
    identifier.code.parse().ok()
}

fn restores_horizontal(
    source_to_interpolation: &CandidateOperation,
    interpolation_to_target: &CandidateOperation,
) -> bool {
    // the saveHorizontalCoords test of MyPROJStringExportableHorizVerticalHorizPROJBased
    let CoordinateOperation::Transformation(transformation) = &source_to_interpolation.operation
    else {
        return false;
    };
    if !crs_equivalent(
        &transformation.source_crs,
        &demote_to_2d(interpolation_to_target.target_crs()),
    ) {
        return false;
    }
    let Some(method_code) = helmert_method_code(&source_to_interpolation.operation) else {
        return false;
    };
    let nonzero_translation = transformation.parameter_values.iter().any(|value| {
        matches!(
            value.parameter.epsg_code(),
            PARAMETER_X_AXIS_TRANSLATION..=PARAMETER_Z_AXIS_TRANSLATION
        ) && matches!(&value.value, ParameterValue::Measure(measure) if measure.si_value() != 0.0)
    });
    (GEOCENTRIC_TRANSLATION_METHODS.contains(&method_code) && nonzero_translation)
        || ROTATING_HELMERT_METHODS.contains(&method_code)
}

fn horizontal_vertical_horizontal_proj_based(
    source: &Crs,
    target: &Crs,
    source_to_interpolation: &CandidateOperation,
    vertical: &CandidateOperation,
    interpolation_to_target: &CandidateOperation,
    interpolation_crs: &Crs,
) -> Result<Option<CandidateOperation>, Error> {
    // proj's createHorizVerticalHorizPROJBased with checkExtent
    let mut named: Vec<&CandidateOperation> = Vec::new();
    if !is_noop_horizontal(source_to_interpolation) {
        named.push(source_to_interpolation);
    }
    named.push(vertical);
    if !is_noop_horizontal(interpolation_to_target) {
        named.push(interpolation_to_target);
    }
    let named_steps: Vec<CoordinateOperation> = named
        .iter()
        .map(|operation| operation.operation.clone())
        .collect();
    let cancelling = named.len() == 3
        && candidates_equivalent(&interpolation_to_target.inverse()?, source_to_interpolation);
    let name = if cancelling {
        let horizontal_name = if source_to_interpolation.name().starts_with("Inverse of") {
            interpolation_to_target.name()
        } else {
            source_to_interpolation.name()
        };
        format!("{} using {horizontal_name}", vertical.name())
    } else {
        concatenated_name(&named_steps)
    };
    let remarks = if cancelling {
        remarks_of(&[&source_to_interpolation.operation, &vertical.operation])
    } else {
        remarks_of(&named_steps.iter().collect::<Vec<_>>())
    };
    let ballpark = named
        .iter()
        .any(|operation| operation.has_ballpark_transformation);
    let extent = extent_of_steps(&named_steps);
    if extent.empty_intersection {
        return Ok(None);
    }
    Ok(Some(
        CandidateOperation::new(CoordinateOperation::ProjBased(ProjBasedOperation {
            name,
            remarks,
            domains: extent.area.iter().map(AreaOfUse::to_domain).collect(),
            source_crs: Arc::new(source.clone()),
            target_crs: Arc::new(target.clone()),
            interpolation_crs: Some(Arc::new(interpolation_crs.clone())),
            steps: vec![
                source_to_interpolation.operation.clone(),
                vertical.operation.clone(),
                interpolation_to_target.operation.clone(),
            ],
            inverse: false,
            horizontal_crs: VerticalHorizontalCrs::Interpolation,
            restores_horizontal: restores_horizontal(
                source_to_interpolation,
                interpolation_to_target,
            ),
            accuracies: accuracies_of(&named_steps),
        }))
        .with_ballpark(ballpark),
    ))
}

fn horizontal_null_vertical_proj_based(
    source: &Crs,
    target: &Crs,
    horizontal: &CandidateOperation,
    vertical: &CandidateOperation,
) -> CandidateOperation {
    // proj's createHorizNullVerticalPROJBased, whose pipeline is the horizontal operation alone
    let named_steps = vec![horizontal.operation.clone(), vertical.operation.clone()];
    CandidateOperation::new(CoordinateOperation::ProjBased(ProjBasedOperation {
        name: concatenated_name(&named_steps),
        remarks: remarks_of(&[&horizontal.operation, &vertical.operation]),
        domains: extent_of_steps(&named_steps)
            .area
            .iter()
            .map(AreaOfUse::to_domain)
            .collect(),
        source_crs: Arc::new(source.clone()),
        target_crs: Arc::new(target.clone()),
        interpolation_crs: None,
        steps: vec![horizontal.operation.clone()],
        inverse: false,
        horizontal_crs: VerticalHorizontalCrs::Target,
        restores_horizontal: false,
        accuracies: Vec::new(),
    }))
    .with_ballpark(true)
}

fn interpolation_geographic_crs(vertical: &CandidateOperation) -> Option<Crs> {
    // proj's getInterpolationGeogCRS
    let transformation = match &vertical.operation {
        CoordinateOperation::Transformation(transformation) => Some(transformation),
        CoordinateOperation::Concatenated(concatenated) => {
            let mut transformations = concatenated.steps.iter().filter_map(|step| match step {
                CoordinateOperation::Transformation(transformation) => Some(transformation),
                _ => None,
            });
            let first = transformations.next();
            if transformations.next().is_some() {
                None
            } else {
                first
            }
        }
        CoordinateOperation::Conversion { .. }
        | CoordinateOperation::PointMotion(_)
        | CoordinateOperation::ProjBased(_)
        | CoordinateOperation::ProjString(_) => None,
    }?;
    if vertical.has_ballpark_transformation {
        return None;
    }
    let crs = match &transformation.interpolation_crs {
        Some(interpolation) => &**interpolation,
        None => &*transformation.target_crs,
    };
    let Crs::Geographic(geographic) = crs else {
        return None;
    };
    Some(Crs::Geographic(demote_geographic_to_2d(geographic)))
}

fn operation_interpolation_crs(operation: &CoordinateOperation) -> Option<&Crs> {
    // proj's CoordinateOperation::interpolationCRS, where createPROJBased passes no interpolation CRS
    match operation {
        CoordinateOperation::Transformation(transformation) => {
            transformation.interpolation_crs.as_deref()
        }
        CoordinateOperation::Conversion { conversion, .. } => {
            conversion.interpolation_crs.as_deref()
        }
        CoordinateOperation::Concatenated(concatenated) => {
            concatenated_interpolation_crs(&concatenated.steps)
        }
        CoordinateOperation::PointMotion(_)
        | CoordinateOperation::ProjBased(_)
        | CoordinateOperation::ProjString(_) => None,
    }
}

fn concatenated_interpolation_crs(steps: &[CoordinateOperation]) -> Option<&Crs> {
    // proj's ConcatenatedOperation::create: the interpolation CRS every step shares, or the geographic CRS between two vertical CRSs
    let mut shared: Option<&Crs> = None;
    for step in steps {
        let step_crs = operation_interpolation_crs(step);
        match (shared, step_crs) {
            (None, _) => shared = step_crs,
            (Some(crs), Some(step_crs)) if crs_equivalent(step_crs, crs) => {}
            (Some(_), _) => {
                shared = None;
                break;
            }
        }
    }
    if shared.is_some() {
        return shared;
    }
    let [first, second] = steps else {
        return None;
    };
    let through_geographic = matches!(first.source_crs(), Crs::Vertical(_))
        && matches!(second.target_crs(), Crs::Vertical(_))
        && matches!(first.target_crs(), Crs::Geographic(_))
        && matches!(second.source_crs(), Crs::Geographic(_))
        && crs_equivalent(first.target_crs(), second.source_crs());
    through_geographic.then(|| first.target_crs())
}

fn normalized_2d_3d_name(name: &str) -> String {
    // proj's normalize2D3DInName
    [
        " (2D)",
        " (geographic3D horizontal)",
        " (geog2D)",
        " (geog3D)",
    ]
    .iter()
    .fold(name.to_string(), |text, pattern| text.replace(pattern, ""))
}

fn compatible_for_same_source_and_target(
    first: &CandidateOperation,
    second: &CandidateOperation,
) -> Result<bool, Error> {
    // proj's useCompatibleTransformationsForSameSourceTarget
    let transformations = |operation: &CandidateOperation| -> Vec<(usize, CoordinateOperation)> {
        operation
            .steps()
            .iter()
            .cloned()
            .enumerate()
            .filter(|(_, step)| matches!(step, CoordinateOperation::Transformation(_)))
            .collect()
    };
    for (_, step) in transformations(first) {
        let step_name = normalized_2d_3d_name(step.name());
        let (step_source, step_target) = (step.source_crs().name(), step.target_crs().name());
        if step_source == "unknown" || step_target == "unknown" {
            continue;
        }
        for (other_index, other) in transformations(second) {
            let (other_source, other_target) =
                (other.source_crs().name(), other.target_crs().name());
            if other_source == "unknown" || other_target == "unknown" {
                continue;
            }
            let both_null = step_name.starts_with(NULL_GEOGRAPHIC_OFFSET)
                && other.name().starts_with(NULL_GEOGRAPHIC_OFFSET);
            if step_source == other_source && step_target == other_target {
                if !both_null && step_name != normalized_2d_3d_name(other.name()) {
                    return Ok(false);
                }
            } else if step_source == other_target && step_target == other_source {
                // proj's InverseTransformation::inverse is the forward operation, which inverted_steps keeps
                let inverse = second.inverse_of_step(other_index)?;
                if !both_null && step_name != normalized_2d_3d_name(inverse.name()) {
                    return Ok(false);
                }
            }
        }
    }
    Ok(true)
}

fn datums_used(operation: &CandidateOperation) -> BTreeSet<String> {
    // the makeDatumSet lambda in proj's createOperationsCompoundToGeog
    let mut datums = BTreeSet::new();
    for step in operation.steps() {
        if !matches!(step, CoordinateOperation::Transformation(_)) {
            continue;
        }
        datums.extend(geodetic_datum_name(step.source_crs()));
        datums.extend(geodetic_datum_name(step.target_crs()));
    }
    datums
}

fn has_known_grid(operation: &CandidateOperation) -> bool {
    // proj's gridsNeeded with considerKnownGridsAsAvailable
    let grids = operation.grid_file_names();
    !grids.is_empty() && grids.iter().any(|grid| grid_info(grid, true).available)
}

fn is_non_trivial(operations: &[CandidateOperation]) -> bool {
    operations
        .first()
        .is_some_and(|first| !first.has_ballpark_transformation || has_known_grid(first))
}

fn contains_ballpark_vertical(operation: &CandidateOperation) -> bool {
    operation.name().contains(BALLPARK_VERTICAL_TRANSFORMATION)
}

struct GridCheck {
    found_with_all_grids: bool,
    found_registered: bool,
}

fn check_registered_with_all_grids(
    operations: &[CandidateOperation],
    grid_availability: GridAvailabilityUse,
) -> GridCheck {
    // the hasAtLeastOneOpWithNonTrivialAndWithAllGrids lambda in proj's createOperationsCompoundToGeog
    let ignore_missing = grid_availability == GridAvailabilityUse::IgnoreGridAvailability;
    let consider_known = grid_availability == GridAvailabilityUse::KnownAvailable;
    let mut found_registered = false;
    for operation in operations {
        if !operation.has_identifiers() {
            continue;
        }
        let missing = !ignore_missing
            && operation
                .grid_file_names()
                .iter()
                .any(|grid| !grid_info(grid, consider_known).available);
        found_registered = true;
        if !missing {
            return GridCheck {
                found_with_all_grids: true,
                found_registered,
            };
        }
    }
    GridCheck {
        found_with_all_grids: false,
        found_registered,
    }
}

fn derived_crs_base(crs: &Crs) -> Option<Crs> {
    // the crs::DerivedCRS of proj's createOperationsCompoundToGeog, which a ProjectedCRS is
    match crs {
        Crs::Projected(projected) => Some(Crs::from((*projected.base_crs).clone())),
        Crs::DerivedProjected(derived) => Some(Crs::Projected((*derived.base_crs).clone())),
        Crs::DerivedGeographic(derived) => Some(Crs::from((*derived.base_crs).clone())),
        _ => None,
    }
}

fn compound_of(horizontal: Crs, vertical: Crs) -> Crs {
    Crs::Compound(CompoundCrs {
        name: format!("{} + {}", horizontal.name(), vertical.name()),
        identifiers: Vec::new(),
        remarks: String::new(),
        domains: Vec::new(),
        components: vec![horizontal, vertical],
    })
}

fn concatenated_or_error(
    operations: Vec<CandidateOperation>,
    source: &Crs,
    target: &Crs,
) -> Result<CandidateOperation, Error> {
    concatenate(operations, true)?.ok_or_else(|| Error::Factory {
        kind: "coordinate operation",
        code: format!("{} to {}", source.name(), target.name()),
        reason: "empty intersection of area of validity of concatenated operations".to_string(),
    })
}

pub(crate) fn records_named_ignoring_ascii_case(
    table: ObjectNameTable,
    name: &str,
) -> impl Iterator<Item = &'static ObjectNameRecord> {
    static BY_TABLE_AND_LENGTH: OnceLock<
        HashMap<(ObjectNameTable, usize), Vec<&'static ObjectNameRecord>>,
    > = OnceLock::new();
    let by_table_and_length = BY_TABLE_AND_LENGTH.get_or_init(|| {
        let mut by_table_and_length: HashMap<_, Vec<_>> = HashMap::new();
        for record in registry::crs_and_vertical_datum_names() {
            by_table_and_length
                .entry((record.table, record.name.len()))
                .or_default()
                .push(record);
        }
        by_table_and_length
    });
    by_table_and_length
        .get(&(table, name.len()))
        .map_or(&[][..], Vec::as_slice)
        .iter()
        .copied()
        .filter(move |record| record.name.eq_ignore_ascii_case(name))
}

fn registered_vertical_datum_code(code_space: &str, code: &str) -> Option<ObjectCode<'static>> {
    match code_space {
        "EPSG" => code.parse().ok().map(ObjectCode::Epsg),
        code_space => {
            let authority = Authority::from_name(code_space)?;
            let datum = registry::authority_vertical_datum(ObjectCode::Authority(AuthorityCode {
                authority,
                code,
            }))?;
            Some(datum.code)
        }
    }
}

fn vertical_crs_codes_with_datum(
    datum: ObjectCode<'static>,
    authority: RegistryAuthority,
) -> Vec<CrsCode<'static>> {
    // proj's createVerticalCRSFromDatum, whose query has deprecated = 0 and no ORDER BY, which leaves proj.db's EPSG rows before its ESRI and IGNF ones
    let epsg_codes: Vec<CrsCode<'static>> = match datum {
        ObjectCode::Epsg(datum_code) => registry::vertical_crs_with_datum(datum_code)
            .into_iter()
            .filter(|code| registry::is_current_crs(*code))
            .map(CrsCode::Epsg)
            .collect(),
        ObjectCode::Proj(_) | ObjectCode::Authority(_) => Vec::new(),
    };
    let authority_codes = registry::authority_crs_definitions()
        .iter()
        .filter(|definition| {
            !definition.deprecated
                && matches!(
                    definition.kind,
                    AuthorityCrsKind::Vertical { datum_code, .. } if datum_code == datum
                )
        })
        .map(|definition| CrsCode::Authority(definition.code));
    epsg_codes
        .into_iter()
        .chain(authority_codes)
        .filter(|code| authority.issues(code.authority()))
        .collect()
}

fn identified_by_name_only(identifiers: &[Identifier], name: &str) -> bool {
    // proj's lookup by name applies to a vertical CRS or datum with no identifier, unless the name is unknown or unnamed
    identifiers.is_empty() && name != "unknown" && name != "unnamed"
}

fn vertical_with_datum(crs: &Crs) -> Option<&VerticalCrs> {
    // proj's DerivedVerticalCRS is a VerticalCRS on its base CRS's datum, the only part of it the search through an intermediate vertical CRS reads
    match crs {
        Crs::Vertical(vertical) => Some(vertical),
        Crs::DerivedVertical(derived) => Some(&derived.base_crs),
        _ => None,
    }
}

fn geoid_grid_operation_codes(grid_name: &str) -> Vec<OperationCode<'static>> {
    // proj's DatabaseContext::getTransformationsForGridName
    let is_grid = |file_name: &str| {
        file_name == grid_name
            || registry::grid_alternative(file_name)
                .is_some_and(|alternative| alternative.proj_grid_name == Some(grid_name))
    };
    registry::non_geodetic_operations()
        .iter()
        .filter(|operation| match &operation.kind {
            OperationKind::GridTransformation(parameters) => {
                parameters.grids.iter().any(|grid| is_grid(grid.file_name))
            }
            _ => false,
        })
        .map(|operation| operation.code)
        .collect()
}

fn name_in_metres(vertical_name: &str) -> String {
    // the getNameVertCRSMetre lambda in proj's createOperationsGeogToVertFromGeoid
    if vertical_name.is_empty() {
        return "unnamed".to_string();
    }
    let without_unit = vertical_name
        .ends_with(')')
        .then(|| vertical_name.rsplit_once(" ("))
        .flatten()
        .map(|(without_unit, _)| without_unit);
    let name = without_unit.unwrap_or(vertical_name);
    let height_name = match name.rsplit_once(" depth") {
        Some((before_depth, _)) => format!("{before_depth} height"),
        None => name.to_string(),
    };
    if without_unit.is_some() {
        height_name
    } else {
        format!("{height_name} (metre)")
    }
}

impl Search<'_> {
    pub(super) fn bound_to_vertical(
        &mut self,
        bound: &BoundCrs,
        target: &Crs,
        target_vertical: &VerticalCrs,
        found: &mut Vec<CandidateOperation>,
    ) -> Result<(), Error> {
        // proj's createOperationsBoundToVert
        let hub_is_target = matches!(&*bound.source_crs, Crs::Vertical(_))
            && matches!(&*bound.target_crs, Crs::Vertical(hub) if target_vertical.is_equivalent_to(hub));
        if hub_is_target {
            found.push(CandidateOperation::new(
                CoordinateOperation::Transformation(bound.transformation.clone()),
            ));
            return Ok(());
        }
        *found = self.operations(&bound.source_crs, target)?;
        Ok(())
    }

    pub(super) fn vertical_bound_to_geographic(
        &mut self,
        source: &Crs,
        bound: &BoundCrs,
        hub_geographic: &GeographicCrs,
        target: &Crs,
        target_geographic: &GeographicCrs,
        found: &mut Vec<CandidateOperation>,
    ) -> Result<(), Error> {
        // proj's createOperationsBoundToGeog branches for a BoundCRS of a vertical CRS with a geographic hub
        let (base, hub) = (&*bound.source_crs, &*bound.target_crs);
        let transformation = CandidateOperation::new(CoordinateOperation::Transformation(
            bound.transformation.clone(),
        ));
        if crs_equivalent(hub, target) {
            let transformation_source = &*bound.transformation.source_crs;
            if matches!(transformation_source, Crs::Vertical(_))
                && !crs_equivalent(base, transformation_source)
            {
                for first in self.operations(base, transformation_source)? {
                    found.extend(concatenate(vec![first, transformation.clone()], true)?);
                }
                return Ok(());
            }
            found.push(transformation);
            return Ok(());
        }
        let firsts = self.operations(source, hub)?;
        if self.skip_horizontal_transformation {
            let hub_axes = &hub_geographic.coordinate_system.axes;
            let target_axes = &target_geographic.coordinate_system.axes;
            let other_height_axis = hub_axes.len() == 3
                && target_axes.len() == 3
                && !hub_axes[2].is_equivalent_to(&target_axes[2]);
            if !other_height_axis {
                *found = firsts;
                return Ok(());
            }
            let (hub_axis, target_axis) = (&hub_axes[2], &target_axes[2]);
            if target_axis.unit.conversion_to_si == 0.0 {
                return Err(Error::Factory {
                    kind: "coordinate operation",
                    code: format!("{} to {}", source.name(), target.name()),
                    reason: "Conversion factor of target unit is 0".to_string(),
                });
            }
            let factor = hub_axis.unit.conversion_to_si / target_axis.unit.conversion_to_si;
            let signed_factor = if height_depth_reversal(hub_axis.direction, target_axis.direction)
            {
                -factor
            } else {
                factor
            };
            let change_of_unit = vertical_conversion(
                "Change of vertical unit".to_string(),
                hub,
                &promote_to_3d_with_axis(&demote_to_2d(hub), target_axis),
                epsg_method(METHOD_CHANGE_VERTICAL_UNIT, "Change of Vertical Unit"),
                vec![unit_conversion_scalar(signed_factor)],
            );
            for first in firsts {
                found.extend(concatenate(vec![first, change_of_unit.clone()], true)?);
            }
            return Ok(());
        }
        let lasts = self.operations(hub, target)?;
        if !firsts.is_empty() && !lasts.is_empty() {
            for first in &firsts {
                // proj leaves out the artificial transformations from the hub to the target
                for last in lasts
                    .iter()
                    .filter(|last| !last.has_ballpark_transformation)
                {
                    found.extend(concatenate(vec![first.clone(), last.clone()], true)?);
                }
            }
            if !found.is_empty() {
                return Ok(());
            }
        }
        *found = self.operations(base, target)?;
        Ok(())
    }

    fn operations_skipping_horizontal_transformation(
        &mut self,
        source: &Crs,
        target: &Crs,
    ) -> Result<Vec<CandidateOperation>, Error> {
        // proj's SetSkipHorizontalTransform guard
        self.skip_horizontal_transformation = true;
        let operations = self.operations(source, target);
        self.skip_horizontal_transformation = false;
        operations
    }

    pub(super) fn vertical_to_geographic(
        &mut self,
        source: &Crs,
        source_vertical: &VerticalCrs,
        target: &Crs,
        target_geographic: &GeographicCrs,
    ) -> Result<Vec<CandidateOperation>, Error> {
        // proj's createOperationsVertToGeog
        if self.database
            && identified_by_name_only(&source_vertical.identifiers, &source_vertical.name)
        {
            if let Some(registered) = self.registered_vertical_crs_named(source_vertical)? {
                return self.operations(&registered, target);
            }
        }
        Ok(vec![self.vertical_to_geographic_synthesized(
            source,
            source_vertical,
            target,
            target_geographic,
        )?])
    }

    pub(super) fn vertical_to_geographic_synthesized(
        &mut self,
        source: &Crs,
        source_vertical: &VerticalCrs,
        target: &Crs,
        target_geographic: &GeographicCrs,
    ) -> Result<CandidateOperation, Error> {
        // proj's createOperationsVertToGeogSynthetized
        let source_axis = vertical_axis(source_vertical);
        let source_factor = source_axis.unit.conversion_to_si;
        let (target_factor, target_direction) =
            match target_geographic.coordinate_system.axes.get(2) {
                Some(axis) => (axis.unit.conversion_to_si, axis.direction),
                None => (1.0, AxisDirection::Up),
            };
        if target_factor == 0.0 {
            return Err(Error::Factory {
                kind: "coordinate operation",
                code: format!("{} to {}", source.name(), target.name()),
                reason: "Conversion factor of target unit is 0".to_string(),
            });
        }
        let factor = source_factor / target_factor;
        let signed_factor = if height_depth_reversal(source_axis.direction, target_direction) {
            -factor
        } else {
            factor
        };
        let area = shared_area(source, target);
        let vertical_datum_name = source_vertical.datum.as_reference_frame().name;
        let geographic_datum_name = datum_name(&target_geographic.datum);
        // proj's same datum test also passes for a datum named "Ellipsoid" in a compound CRS whose horizontal datum has the target's name
        let ellipsoid_of_horizontal = vertical_datum_name == "Ellipsoid"
            && self
                .geographic_datum_of_vertical_crs
                .last()
                .is_some_and(|datum| datum_name(datum) == geographic_datum_name);
        let same_datum = vertical_datum_name != "unknown"
            && (vertical_datum_name == geographic_datum_name || ellipsoid_of_horizontal);
        if same_datum {
            let name_source = if factor != 1.0 { source } else { target };
            return Ok(vertical_conversion(
                format!(
                    "Conversion from {} to {}",
                    name_source.name(),
                    target.name()
                ),
                source,
                target,
                epsg_method(METHOD_CHANGE_VERTICAL_UNIT, "Change of Vertical Unit"),
                vec![unit_conversion_scalar(signed_factor)],
            ));
        }
        Ok(change_vertical_unit_transformation(
            format!(
                "Transformation from {} to {} ({BALLPARK_VERTICAL_TRANSFORMATION_WITHOUT_ELLIPSOIDAL_HEIGHT})",
                source.name(),
                target.name()
            ),
            source,
            target,
            signed_factor,
            area,
        ))
    }

    fn geoid_grid_operation(
        &mut self,
        source: &Crs,
        target: &Crs,
        target_vertical: &VerticalCrs,
        model: &GeoidModel,
        grid_name: &str,
    ) -> Result<CandidateOperation, Error> {
        // the getProjGeoidTransformation lambda in proj's createOperationsGeogToVertFromGeoid
        let geographic = match model.interpolation_crs.as_deref() {
            Some(interpolation @ Crs::Geographic(_)) => interpolation.clone(),
            _ => promote_to_3d(&demote_to_2d(source)),
        };
        let metre = UnitOfMeasure::metre();
        let axis = vertical_axis(target_vertical);
        let vertical = if axis.unit.has_same_name(&metre) && axis.direction == AxisDirection::Up {
            target.clone()
        } else {
            Crs::Vertical(VerticalCrs {
                name: name_in_metres(&target_vertical.name),
                identifiers: Vec::new(),
                remarks: String::new(),
                domains: Vec::new(),
                datum: target_vertical.datum.clone(),
                coordinate_system: VerticalCs::gravity_related_height(&metre),
                geoid_models: Vec::new(),
            })
        };

        let registered = geoid_grid_operation_codes(grid_name)
            .into_iter()
            .map(|code| self.registry_operation(code))
            .collect::<Result<Vec<_>, Error>>()?;
        // the g2018p0 grid has one operation to the Puerto Rico datum and one to the Virgin Islands datum
        let on_target_datum: Vec<CandidateOperation> = registered
            .iter()
            .filter(|operation| {
                matches!(operation.target_crs(), Crs::Vertical(vertical) if vertical.datum.is_equivalent_to(&target_vertical.datum))
            })
            .cloned()
            .collect();
        let representatives = if on_target_datum.is_empty() {
            registered
        } else {
            on_target_datum
        };
        let least_accurate = representatives
            .iter()
            .filter_map(|operation| Some((operation, operation.accuracy()?)))
            .reduce(|least, other| {
                if other.1 - least.1 > 1e-10 {
                    other
                } else {
                    least
                }
            });
        let accuracies = least_accurate
            .iter()
            .map(|(_, accuracy)| proj_to_string(*accuracy, 15))
            .collect();
        let area = least_accurate
            .map(|(operation, _)| operation)
            .or(representatives.first())
            .and_then(CandidateOperation::area_of_use);
        Ok(transformation(
            build_operation_name("Transformation", &vertical, &geographic),
            &vertical,
            &geographic,
            OperationMethod {
                name: HEIGHT_TO_GEOGRAPHIC_3D.to_string(),
                approximate_transverse_mercator: false,
                identifiers: Vec::new(),
            },
            vec![OperationParameterValue {
                parameter: OperationParameter {
                    name: "Geoid (height correction) model file".to_string(),
                    identifiers: vec![Identifier::new(
                        "EPSG",
                        &PARAMETER_GEOID_CORRECTION_FILE.to_string(),
                    )],
                },
                value: ParameterValue::Filename(grid_name.to_string()),
            }],
            accuracies,
            area,
        ))
    }

    fn geoid_model_operations(
        &mut self,
        source: &Crs,
        target: &Crs,
        target_vertical: &VerticalCrs,
    ) -> Result<Vec<CandidateOperation>, Error> {
        let mut operations = Vec::new();
        for model in &target_vertical.geoid_models {
            let Some(identifier) = model.identifiers.first() else {
                if let Some(grid_name) = model.name.strip_prefix("PROJ ") {
                    operations.push(self.geoid_grid_operation(
                        source,
                        target,
                        target_vertical,
                        model,
                        grid_name,
                    )?);
                    continue;
                }
                for code in registry::geoid_model_operation_codes(&model.name) {
                    operations.push(self.registry_operation(code)?);
                }
                continue;
            };
            let registered = operation_or_conversion(
                &identifier.code_space,
                &identifier.code,
                GridNames::ProjAlternatives,
            )?;
            if let OperationOrConversion::Operation(operation) = registered {
                operations.push(CandidateOperation::new(operation));
            }
        }
        Ok(operations)
    }

    pub(super) fn geographic_to_vertical_from_geoid(
        &mut self,
        source: &Crs,
        target: &Crs,
        target_vertical: &VerticalCrs,
    ) -> Result<Vec<CandidateOperation>, Error> {
        // proj's createOperationsGeogToVertFromGeoid
        let mut found = Vec::new();
        for model_operation in self.geoid_model_operations(source, target, target_vertical)? {
            let geographic_to_vertical =
                match (model_operation.source_crs(), model_operation.target_crs()) {
                    (Crs::Geographic(_), Crs::Vertical(_)) => true,
                    (Crs::Vertical(_), Crs::Geographic(_)) => false,
                    _ => continue,
                };
            let oriented = if geographic_to_vertical {
                model_operation
            } else {
                model_operation.inverse()?
            };
            found.push(self.use_geoid_transformation(source, target, target_vertical, oriented)?);
        }
        Ok(found)
    }

    fn use_geoid_transformation(
        &mut self,
        source: &Crs,
        target: &Crs,
        target_vertical: &VerticalCrs,
        operation: CandidateOperation,
    ) -> Result<CandidateOperation, Error> {
        // the useTransf lambda in proj's createOperationsGeogToVertFromGeoid
        let mut steps = Vec::new();
        if let (Crs::Geographic(geographic), Crs::Geographic(operation_source)) =
            (source, operation.source_crs())
        {
            let axes = &geographic.coordinate_system.axes;
            if axes.len() == 3 && axes[2].unit.conversion_to_si != 1.0 {
                let with_source_height =
                    promote_geographic_to_3d(&demote_geographic_to_2d(operation_source), &axes[2]);
                steps.push(geographic_to_geographic(
                    &Crs::Geographic(with_source_height.clone()),
                    &with_source_height,
                    operation.source_crs(),
                    operation_source,
                    false,
                )?);
            }
        }
        let operation_target = operation.target_crs().clone();
        steps.push(operation);
        let Crs::Vertical(operation_vertical) = &operation_target else {
            return Err(Error::Factory {
                kind: "coordinate operation",
                code: format!("{} to {}", source.name(), target.name()),
                reason: "the geoid model operation does not end at a vertical CRS".to_string(),
            });
        };
        if !operation_vertical.is_equivalent_to(target_vertical) {
            steps.push(vertical_to_vertical(
                &operation_target,
                operation_vertical,
                target,
                target_vertical,
            )?);
        }
        concatenated_or_error(steps, source, target)
    }

    pub(super) fn create_operations_from_database_with_vertical_crs(
        &mut self,
        source: &Crs,
        target: &Crs,
        found: &mut Vec<CandidateOperation>,
    ) -> Result<(), Error> {
        // proj's createOperationsFromDatabaseWithVertCRS
        if found.is_empty() && !self.in_geographic_to_vertical_with_intermediate_vertical {
            match (source, target) {
                (Crs::Geographic(_), Crs::Vertical(vertical)) => {
                    *found = self.geographic_to_vertical_with_intermediate_vertical(
                        source, target, vertical,
                    )?;
                }
                (Crs::Vertical(vertical), Crs::Geographic(_)) => {
                    *found = inverses(self.geographic_to_vertical_with_intermediate_vertical(
                        target, source, vertical,
                    )?)?;
                }
                _ => {}
            }
        }

        let source_through_2d = self.geographic_3d_to_vertical_through_2d(source, target, found)?;
        if !source_through_2d && self.geographic_3d_to_vertical_through_2d(target, source, found)? {
            *found = inverses(std::mem::take(found))?;
        }

        if found.is_empty() && !self.in_vertical_to_vertical_with_intermediate_vertical {
            if let (Some(source_vertical), Some(target_vertical)) =
                (vertical_with_datum(source), vertical_with_datum(target))
            {
                *found = self.vertical_to_vertical_with_intermediate_vertical(
                    source,
                    source_vertical,
                    target,
                    target_vertical,
                )?;
            }
        }

        if found.is_empty() && !self.in_geographic_to_vertical_with_alternative_geographic {
            match (source, target) {
                (Crs::Geographic(_), Crs::Vertical(_)) => {
                    *found =
                        self.geographic_to_vertical_with_alternative_geographic(source, target)?;
                }
                (Crs::Vertical(_), Crs::Geographic(_)) => {
                    *found = inverses(
                        self.geographic_to_vertical_with_alternative_geographic(target, source)?,
                    )?;
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn geographic_3d_to_vertical_through_2d(
        &mut self,
        geographic_crs: &Crs,
        vertical_crs: &Crs,
        found: &mut Vec<CandidateOperation>,
    ) -> Result<bool, Error> {
        // the geog3DToVertTryThroughGeog2D lambda: NAD83 has only a 2D version in EPSG
        let (Crs::Geographic(geographic), Crs::Vertical(_)) = (geographic_crs, vertical_crs) else {
            return Ok(false);
        };
        if !found.is_empty() || geographic.coordinate_system.axes.len() != 3 {
            return Ok(false);
        }
        for candidate in self.candidates_for_datum(geographic_crs, &geographic.datum)? {
            if let Crs::Geographic(candidate_geographic) = &candidate {
                if candidate_geographic.coordinate_system.axes.len() == 2 {
                    *found = self
                        .find_ops_in_registry_direct(&candidate, vertical_crs)?
                        .operations;
                    break;
                }
            }
        }
        Ok(true)
    }

    fn vertical_crs_for_datum(&mut self, vertical: &VerticalCrs) -> Result<Vec<Crs>, Error> {
        // proj's findCandidateVertCRSForDatum
        let datum = vertical.datum.as_reference_frame();
        if identified_by_name_only(&datum.identifiers, &datum.name) {
            return self.vertical_crs_for_datum_named(&datum);
        }
        let mut candidates = Vec::new();
        for identifier in &datum.identifiers {
            let code_space = if identifier.code_space.eq_ignore_ascii_case("EPSG") {
                "EPSG"
            } else {
                identifier.code_space.as_str()
            };
            let Some(datum_code) = registered_vertical_datum_code(code_space, &identifier.code)
            else {
                continue;
            };
            for code in vertical_crs_codes_with_datum(
                datum_code,
                RegistryAuthority::from(self.context.authority),
            ) {
                candidates.push(self.registered_crs(code)?);
            }
        }
        Ok(candidates)
    }

    fn vertical_crs_for_datum_named(
        &mut self,
        datum: &VerticalReferenceFrame,
    ) -> Result<Vec<Crs>, Error> {
        // the lookup by name in proj's findCandidateVertCRSForDatum, which goes on only with a single match
        let matches = objects_named(
            NameTable::VerticalReferenceFrame,
            &datum.name,
            exact_name_search_up_to_two(self.context.authority),
        );
        let [found] = matches.as_slice() else {
            return Ok(Vec::new());
        };
        let code = registered_vertical_datum_code(found.code_space, found.code)
            .expect("vertical datums of the name table are registered");
        if !datum.is_equivalent_to(&create_vertical_datum_of(code)?) {
            return Ok(Vec::new());
        }
        vertical_crs_codes_with_datum(code, RegistryAuthority::from(self.context.authority))
            .into_iter()
            .map(|crs_code| self.registered_crs(crs_code))
            .collect()
    }

    fn registered_vertical_crs_named(
        &mut self,
        vertical: &VerticalCrs,
    ) -> Result<Option<Crs>, Error> {
        // the lookup by name in proj's createOperationsVertToGeog, which goes on only with a single match
        let matches = objects_named(
            NameTable::VerticalCrs,
            &vertical.name,
            exact_name_search_up_to_two(self.context.authority),
        );
        let [found] = matches.as_slice() else {
            return Ok(None);
        };
        let code = registered_crs_code(found.code_space, found.code)
            .expect("CRSs of the name table are registered");
        let registered = self.registered_crs(code)?;
        let equivalent = matches!(&registered, Crs::Vertical(registered_vertical) if vertical.is_equivalent_to(registered_vertical));
        Ok(equivalent.then_some(registered))
    }

    fn geographic_to_vertical_with_intermediate_vertical(
        &mut self,
        source: &Crs,
        target: &Crs,
        target_vertical: &VerticalCrs,
    ) -> Result<Vec<CandidateOperation>, Error> {
        // proj's createOperationsGeogToVertWithIntermediateVert
        self.in_geographic_to_vertical_with_intermediate_vertical = true;
        let result = (|| -> Result<Vec<CandidateOperation>, Error> {
            let mut found = Vec::new();
            for candidate in self.vertical_crs_for_datum(target_vertical)? {
                let firsts = self.operations(source, &candidate)?;
                if firsts.is_empty() {
                    continue;
                }
                let seconds = self.operations(&candidate, target)?;
                let Some(second) = seconds.first() else {
                    continue;
                };
                for first in firsts {
                    if !first.has_identifiers() {
                        continue;
                    }
                    if crs_equivalent(&candidate, target) {
                        found.push(first);
                    } else {
                        found.push(concatenated_or_error(
                            vec![first, second.clone()],
                            source,
                            target,
                        )?);
                    }
                }
                if !found.is_empty() {
                    break;
                }
            }
            Ok(found)
        })();
        self.in_geographic_to_vertical_with_intermediate_vertical = false;
        result
    }

    fn vertical_to_vertical_with_intermediate_vertical(
        &mut self,
        source: &Crs,
        source_vertical: &VerticalCrs,
        target: &Crs,
        target_vertical: &VerticalCrs,
    ) -> Result<Vec<CandidateOperation>, Error> {
        // proj's createOperationsVertToVertWithIntermediateVert
        self.in_vertical_to_vertical_with_intermediate_vertical = true;
        let result = (|| -> Result<Vec<CandidateOperation>, Error> {
            let mut found = Vec::new();
            for candidate in self.vertical_crs_for_datum(target_vertical)? {
                if crs_equivalent(&candidate, target) {
                    continue;
                }
                let firsts = self.operations(source, &candidate)?;
                if firsts.is_empty() {
                    continue;
                }
                let seconds = self.operations(&candidate, target)?;
                let Some(second) = seconds.first() else {
                    continue;
                };
                for first in firsts {
                    if first.has_identifiers() {
                        found.extend(concatenate(vec![first, second.clone()], true)?);
                    }
                }
            }
            if !found.is_empty() {
                return Ok(found);
            }
            for candidate in self.vertical_crs_for_datum(source_vertical)? {
                if crs_equivalent(&candidate, source) {
                    continue;
                }
                let seconds = self.operations(&candidate, target)?;
                if seconds.is_empty() {
                    continue;
                }
                let firsts = self.operations(source, &candidate)?;
                let Some(first) = firsts.first() else {
                    continue;
                };
                for second in seconds {
                    if second.has_identifiers() {
                        found.extend(concatenate(vec![first.clone(), second], true)?);
                    }
                }
            }
            Ok(found)
        })();
        self.in_vertical_to_vertical_with_intermediate_vertical = false;
        result
    }

    pub(super) fn find_ops_in_registry_direct_to(
        &mut self,
        target: &Crs,
    ) -> Result<Vec<CandidateOperation>, Error> {
        // proj's findOpsInRegistryDirectTo: every operation from or to the CRS, inverted where needed so that it ends at the CRS, as factory.cpp createFromCoordinateReferenceSystemCodes does with tryReverseOrder
        for code in self.registry_crs_codes(target)? {
            let mut found = Vec::new();
            for authority in self.registry_authorities_between(code, code) {
                let ending_at_target: Vec<DirectedOperation> = operations_from_any(code)
                    .into_iter()
                    .map(|directed| DirectedOperation {
                        operation: directed.operation,
                        inverse: !directed.inverse,
                    })
                    .collect();
                let report_only_intersecting = true;
                found.extend(self.registry_rows(
                    ending_at_target,
                    authority,
                    report_only_intersecting,
                )?);
                if authority == super::PROJ_AUTHORITY {
                    continue;
                }
                if !found.is_empty() {
                    return Ok(crate::operation_factory::filter::filter_results(
                        found,
                        self.context,
                        &self.extents(),
                        false,
                    )
                    .operations);
                }
            }
        }
        Ok(Vec::new())
    }

    fn geographic_to_vertical_with_alternative_geographic(
        &mut self,
        source: &Crs,
        target: &Crs,
    ) -> Result<Vec<CandidateOperation>, Error> {
        // proj's createOperationsGeogToVertWithAlternativeGeog
        self.in_geographic_to_vertical_with_alternative_geographic = true;
        let result = (|| -> Result<Vec<CandidateOperation>, Error> {
            let operations = self.find_ops_in_registry_direct_to(target)?;
            let Crs::Geographic(geographic) = source else {
                return Ok(Vec::new());
            };
            let axes = &geographic.coordinate_system.axes;
            let mut found = Vec::new();
            for operation in operations {
                let Crs::Geographic(operation_source) = operation.source_crs().clone() else {
                    continue;
                };
                if axes.len() == 3 && axes[2].unit.conversion_to_si != 1.0 {
                    let with_source_height = promote_geographic_to_3d(
                        &demote_geographic_to_2d(&operation_source),
                        &axes[2],
                    );
                    let unit_conversion = geographic_to_geographic(
                        &Crs::Geographic(with_source_height.clone()),
                        &with_source_height,
                        operation.source_crs(),
                        &operation_source,
                        false,
                    )?;
                    found.push(concatenated_or_error(
                        vec![unit_conversion, operation],
                        source,
                        target,
                    )?);
                } else {
                    found.push(operation);
                }
            }
            Ok(found)
        })();
        self.in_geographic_to_vertical_with_alternative_geographic = false;
        result
    }

    fn nad83_csrs_v7_at_1997_or_2002(
        &mut self,
        components: &[Crs],
        target_geographic: &GeographicCrs,
    ) -> Result<Option<(Crs, Crs)>, Error> {
        // proj's createOperationsCompoundToGeog goes from NAD83(CSRS)v7 + CGVD2013a(1997) height at 1997 to NAD83(CSRS)v7 3D through NAD83(CSRS)v3, and from the 2002 height at 2002 through NAD83(CSRS)v4
        let Crs::Geographic(source_geographic) = &components[0] else {
            return Ok(None);
        };
        let Some(epochs) = self.coordinate_epochs else {
            return Ok(None);
        };
        let applies = self.database
            && source_geographic.name == "NAD83(CSRS)v7"
            && target_geographic.coordinate_system.axes.len() == 3
            && target_geographic.name == source_geographic.name
            && epochs.source == epochs.target;
        if !applies {
            return Ok(None);
        }
        // EPSG:8240 and 8239 are NAD83(CSRS)v3 in 2D and 3D, EPSG:8246 and 8244 NAD83(CSRS)v4
        let realizations = [
            (1997.0, "CGVD2013a(1997) height", 8240, 8239),
            (2002.0, "CGVD2013a(2002) height", 8246, 8244),
        ];
        let realization = realizations
            .into_iter()
            .find(|(year, vertical_name, _, _)| {
                (epochs.source - year).abs() < 1e-10 && components[1].name() == *vertical_name
            });
        let Some((_, _, horizontal_code, geographic_3d_code)) = realization else {
            return Ok(None);
        };
        // EPSG:8255 and 8254 are NAD83(CSRS)v7 in 2D and 3D
        let registered_nad83_csrs_v7 = crs_equivalent(&components[0], &self.registry_crs(8255)?)
            && crs_equivalent(
                &Crs::Geographic(target_geographic.clone()),
                &self.registry_crs(8254)?,
            );
        if !registered_nad83_csrs_v7 {
            return Ok(None);
        }
        let intermediate = compound_of(self.registry_crs(horizontal_code)?, components[1].clone());
        Ok(Some((intermediate, self.registry_crs(geographic_3d_code)?)))
    }

    fn bound_components_to_another_datum(
        &mut self,
        source: &Crs,
        components: &[Crs],
        target: &Crs,
        target_geographic: &GeographicCrs,
    ) -> Result<Vec<CandidateOperation>, Error> {
        // proj's createOperationsCompoundToGeog branch for "+proj=something +geoidgrids +nadgrids/+towgs84" to another datum
        let (Crs::Bound(horizontal_bound), Crs::Bound(vertical_bound)) =
            (&components[0], &components[1])
        else {
            return Ok(Vec::new());
        };
        let Some(horizontal_geographic) = components[0].extract_geographic_crs() else {
            return Ok(Vec::new());
        };
        let horizontal_geographic_crs = horizontal_geographic.to_crs();
        let vertical_hub = &*vertical_bound.target_crs;
        let vertical_hub_is_horizontal =
            crs_equivalent(&demote_to_2d(vertical_hub), &horizontal_geographic_crs);
        let same_datum = horizontal_geographic
            .datum()
            .reference_frame_is_equivalent_without_aliases_to(&target_geographic.datum);
        if !vertical_hub_is_horizontal || same_datum {
            return Ok(Vec::new());
        }

        let without_horizontal_bound = compound_of(
            (*horizontal_bound.source_crs).clone(),
            components[1].clone(),
        );
        let to_ellipsoidal_height = self.operations(&without_horizontal_bound, vertical_hub)?;
        let horizontal_hub = promote_to_3d(&horizontal_bound.target_crs);
        let geographic_bound = promote_to_3d(&Crs::Bound(BoundCrs {
            name: horizontal_geographic_crs.name().to_string(),
            identifiers: Vec::new(),
            remarks: String::new(),
            domains: Vec::new(),
            source_crs: Arc::new(horizontal_geographic_crs),
            target_crs: horizontal_bound.target_crs.clone(),
            transformation: horizontal_bound.transformation.clone(),
        }));
        let to_horizontal_hub = self.operations(&geographic_bound, &horizontal_hub)?;
        let to_target = self.operations(&horizontal_hub, target)?;

        let mut found = Vec::new();
        for first in to_ellipsoidal_height {
            let first = first.with_crs(source, vertical_hub);
            for second in &to_horizontal_hub {
                let second = second.clone().with_crs(vertical_hub, &horizontal_hub);
                for third in &to_target {
                    let steps = vec![first.clone(), second.clone(), third.clone()];
                    found.extend(concatenate(steps, true)?);
                }
            }
        }
        Ok(found)
    }

    pub(super) fn compound_to_geographic(
        &mut self,
        source: &Crs,
        compound: &CompoundCrs,
        target: &Crs,
        target_geographic: &GeographicCrs,
        found: &mut Vec<CandidateOperation>,
    ) -> Result<(), Error> {
        // proj's createOperationsCompoundToGeog
        let components = &compound.components;
        if components.is_empty() {
            return Ok(());
        }
        if components.len() == 2 {
            // proj puts the base CRS in place of a derived CRS, or of the base of a BoundCRS of one
            let intermediate_horizontal = match &components[0] {
                Crs::Bound(bound) => derived_crs_base(&bound.source_crs).map(|base| {
                    Crs::Bound(BoundCrs {
                        name: base.name().to_string(),
                        identifiers: Vec::new(),
                        remarks: String::new(),
                        domains: Vec::new(),
                        source_crs: Arc::new(base),
                        target_crs: bound.target_crs.clone(),
                        transformation: bound.transformation.clone(),
                    })
                }),
                horizontal => derived_crs_base(horizontal),
            };
            if let Some(intermediate_horizontal) = intermediate_horizontal {
                let intermediate = compound_of(intermediate_horizontal, components[1].clone());
                let firsts = self.operations(source, &intermediate)?;
                let Some(first) = firsts.first() else {
                    return Ok(());
                };
                for last in self.operations(&intermediate, target)? {
                    found.extend(concatenate(vec![first.clone(), last], true)?);
                }
                return Ok(());
            }
            if let Some((intermediate, geographic_3d)) =
                self.nad83_csrs_v7_at_1997_or_2002(components, target_geographic)?
            {
                for operation in self.operations(&intermediate, &geographic_3d)? {
                    found.push(operation.with_crs(source, target));
                }
                return Ok(());
            }
            let through_hubs = self.bound_components_to_another_datum(
                source,
                components,
                target,
                target_geographic,
            )?;
            if !through_hubs.is_empty() {
                found.extend(through_hubs);
                return Ok(());
            }
        }

        let target_axes = &target_geographic.coordinate_system.axes;
        if target_axes.len() <= 2 {
            for operation in self.operations(&components[0], target)? {
                found.push(operation.with_crs(source, target));
            }
            return Ok(());
        }

        let source_geographic = components[0]
            .extract_geographic_crs()
            .map(|geographic| geographic.datum().clone());
        let horizontal_transforms = if source_geographic.is_some() {
            self.operations(&components[0], target)?
        } else {
            Vec::new()
        };

        let mut vertical_transforms = Vec::new();
        if components.len() >= 2 && components[1].extract_vertical_crs().is_some() {
            let pushed = source_geographic.is_some();
            if let Some(datum) = &source_geographic {
                self.geographic_datum_of_vertical_crs.push(datum.clone());
            }
            let result = self.compound_vertical_transforms(
                source,
                &components[1],
                target,
                target_geographic,
                &horizontal_transforms,
                found,
            );
            if pushed {
                self.geographic_datum_of_vertical_crs.pop();
            }
            vertical_transforms = result?;
        }

        if horizontal_transforms.is_empty() || vertical_transforms.is_empty() {
            *found = horizontal_transforms;
            return Ok(());
        }

        let mut horizontal_to_interpolation_cache: HashMap<
            String,
            (Vec<CandidateOperation>, Vec<CandidateOperation>),
        > = HashMap::new();
        let mut has_vertical_with_interpolation = false;
        for vertical in &vertical_transforms {
            let Some(interpolation) = interpolation_geographic_crs(vertical) else {
                continue;
            };
            let key = interpolation
                .identifiers()
                .first()
                .map(|identifier| format!("{}:{}", identifier.code_space, identifier.code));
            let cached = key
                .as_ref()
                .and_then(|key| horizontal_to_interpolation_cache.get(key))
                .cloned();
            let (source_to_interpolation, interpolation_to_target) = match cached {
                Some(pair) => pair,
                None => {
                    let pair = self.operations_through_interpolation(
                        &components[0],
                        &interpolation,
                        target,
                        target_axes,
                    )?;
                    if let Some(key) = key {
                        horizontal_to_interpolation_cache.insert(key, pair.clone());
                    }
                    pair
                }
            };

            let same_geographic = crs_equivalent(&components[0], &demote_to_2d(target));
            let only_one = source_to_interpolation.len() == 1 && interpolation_to_target.len() == 1;
            for first in &source_to_interpolation {
                for last in &interpolation_to_target {
                    let inconsistent = !only_one
                        && ((same_geographic && datums_used(first) != datums_used(last))
                            || !compatible_for_same_source_and_target(first, last)?);
                    if inconsistent {
                        continue;
                    }
                    if let Some(operation) = horizontal_vertical_horizontal_proj_based(
                        source,
                        target,
                        first,
                        vertical,
                        last,
                        &interpolation,
                    )? {
                        found.push(operation);
                        has_vertical_with_interpolation = true;
                    }
                }
            }
        }

        for vertical in &vertical_transforms {
            let without_interpolation = interpolation_geographic_crs(vertical).is_none();
            if without_interpolation
                && (!has_vertical_with_interpolation || vertical.has_ballpark_transformation)
            {
                for horizontal in &horizontal_transforms {
                    found.extend(horizontal_vertical_proj_based(
                        source, target, horizontal, vertical,
                    ));
                }
            }
        }
        Ok(())
    }

    fn compound_vertical_transforms(
        &mut self,
        source: &Crs,
        vertical_component: &Crs,
        target: &Crs,
        target_geographic: &GeographicCrs,
        horizontal_transforms: &[CandidateOperation],
        found: &mut Vec<CandidateOperation>,
    ) -> Result<Vec<CandidateOperation>, Error> {
        // the vertical transforms of proj's createOperationsCompoundToGeog, between its pushes and pops of geogCRSOfVertCRSStack
        let source_geographic = source.extract_geographic_crs();
        let grid_availability = self.context.grid_availability;
        let mut vertical_transforms =
            self.operations_skipping_horizontal_transformation(vertical_component, target)?;
        let found_with_all_grids =
            check_registered_with_all_grids(&vertical_transforms, grid_availability)
                .found_with_all_grids;
        if let Some(geographic) = source_geographic {
            let geographic_crs = geographic.to_crs();
            let differs = !crs_equivalent(&geographic_crs, target)
                && !is_2d_part_of_3d(geographic, target_geographic);
            if differs {
                let with_target_height = promote_to_3d_with_axis(
                    &demote_to_2d(&geographic_crs),
                    &target_geographic.coordinate_system.axes[2],
                );
                let through_source = self.operations_skipping_horizontal_transformation(
                    vertical_component,
                    &with_target_height,
                )?;
                let check = check_registered_with_all_grids(&through_source, grid_availability);
                if check.found_with_all_grids && !found_with_all_grids {
                    vertical_transforms = through_source;
                } else if check.found_registered {
                    vertical_transforms.extend(through_source);
                }
            }
        }

        // proj's case for EPSG:5550+7651 to EPSG:9754, where only a ballpark vertical transformation exists
        let only_ballpark = vertical_transforms
            .iter()
            .all(|operation| operation.has_ballpark_transformation);
        if only_ballpark {
            let mut intermediates: BTreeMap<String, Crs> = BTreeMap::new();
            for horizontal in horizontal_transforms {
                let CoordinateOperation::Concatenated(concatenated) = &horizontal.operation else {
                    continue;
                };
                if horizontal.has_ballpark_transformation {
                    continue;
                }
                for step in &concatenated.steps {
                    let promoted = promote_to_3d(step.target_crs());
                    if !promoted.identifiers().is_empty()
                        && !crs_equivalent(&promoted, target)
                        && !intermediates.contains_key(promoted.name())
                    {
                        intermediates.insert(promoted.name().to_string(), promoted);
                    }
                }
            }
            for intermediate in intermediates.values() {
                let through = self.operations(vertical_component, intermediate)?;
                if through
                    .iter()
                    .all(|operation| operation.has_ballpark_transformation)
                {
                    continue;
                }
                let firsts = self.operations(source, intermediate)?;
                let lasts = self.operations(intermediate, target)?;
                for first in firsts
                    .iter()
                    .filter(|first| !first.has_ballpark_transformation)
                {
                    for last in lasts
                        .iter()
                        .filter(|last| !last.has_ballpark_transformation)
                    {
                        found.extend(concatenate(vec![first.clone(), last.clone()], true)?);
                    }
                }
            }
        }
        Ok(vertical_transforms)
    }

    fn operations_through_interpolation(
        &mut self,
        horizontal: &Crs,
        interpolation: &Crs,
        target: &Crs,
        target_axes: &[CoordinateSystemAxis],
    ) -> Result<(Vec<CandidateOperation>, Vec<CandidateOperation>), Error> {
        // the computeOpsToInterp lambda: the source to the interpolation CRS in 2D, the interpolation CRS to the target in 3D
        let source_to_interpolation = self.operations(horizontal, interpolation)?;
        // the BoundCRS of a COMPOUND_CRS such as NAD83(CRS)+TOWGS84[0,0,0] goes back to the target through the same horizontal transformation
        if let Crs::Bound(bound) = horizontal {
            let back_through_hub = crs_equivalent(&bound.source_crs, &demote_to_2d(target))
                && crs_equivalent(&bound.target_crs, &demote_to_2d(interpolation));
            if back_through_hub {
                let interpolation_to_target = inverses(source_to_interpolation.clone())?;
                return Ok((source_to_interpolation, interpolation_to_target));
            }
        }
        let height_axis = target_axes.get(2).cloned().unwrap_or_else(|| {
            VerticalCs::gravity_related_height(&UnitOfMeasure::metre()).axes[0].clone()
        });
        let interpolation_3d = promote_to_3d_with_axis(&demote_to_2d(interpolation), &height_axis);
        let interpolation_to_target = self
            .operations(&interpolation_3d, target)?
            .into_iter()
            .filter(|operation| match &operation.operation {
                CoordinateOperation::Transformation(transformation) => {
                    !transformation.method.name.contains(HORIZONTAL_SHIFT_GTIFF)
                }
                CoordinateOperation::Conversion { conversion, .. } => {
                    !conversion.method.name.contains(HORIZONTAL_SHIFT_GTIFF)
                }
                CoordinateOperation::PointMotion(point_motion) => {
                    !point_motion.method.name.contains(HORIZONTAL_SHIFT_GTIFF)
                }
                CoordinateOperation::Concatenated(_)
                | CoordinateOperation::ProjBased(_)
                | CoordinateOperation::ProjString(_) => true,
            })
            .collect();
        Ok((source_to_interpolation, interpolation_to_target))
    }

    fn operations_through_crs(
        &mut self,
        source: &Crs,
        intermediate: &Crs,
        target: &Crs,
    ) -> Result<Vec<CandidateOperation>, Error> {
        let firsts = self.operations_at_source_epoch(source, intermediate)?;
        let lasts = self.operations_at_target_epoch(intermediate, target)?;
        let mut found = Vec::new();
        for first in &firsts {
            for last in &lasts {
                found.extend(concatenate(vec![first.clone(), last.clone()], true)?);
            }
        }
        Ok(found)
    }

    fn point_motion_chains_through_geographic_3d(
        &mut self,
        source: &Crs,
        geographic_3d: &Crs,
        target: &Crs,
    ) -> Result<Vec<CandidateOperation>, Error> {
        // proj's createOperationsCompoundToCompound moves the points between the epochs in the geographic 3D CRS, leaving out chains with a ballpark step
        let firsts = self.operations_at_source_epoch(source, geographic_3d)?;
        let middles = self.operations(geographic_3d, geographic_3d)?;
        let lasts = self.operations_at_target_epoch(geographic_3d, target)?;
        let without_ballpark = |operations: &[CandidateOperation]| -> Vec<CandidateOperation> {
            operations
                .iter()
                .filter(|operation| !operation.has_ballpark_transformation)
                .cloned()
                .collect()
        };
        let (middles, lasts) = (without_ballpark(&middles), without_ballpark(&lasts));
        let mut chains = Vec::new();
        for first in without_ballpark(&firsts) {
            for middle in &middles {
                for last in &lasts {
                    chains.extend(concatenate(
                        vec![first.clone(), middle.clone(), last.clone()],
                        true,
                    )?);
                }
            }
        }
        Ok(chains)
    }

    pub(super) fn compound_to_compound(
        &mut self,
        source: &Crs,
        compound: &CompoundCrs,
        target: &Crs,
        other: &CompoundCrs,
        found: &mut Vec<CandidateOperation>,
    ) -> Result<(), Error> {
        // proj's createOperationsCompoundToCompound, without its NAD83(CSRS)v7 interpolation case, which matches only the deprecated EPSG:10113 and 10114 the registry leaves out
        let (source_components, target_components) = (&compound.components, &other.components);
        if source_components.is_empty() || source_components.len() != target_components.len() {
            return Ok(());
        }
        let (Some(source_geographic), Some(target_geographic)) = (
            source_components[0].extract_geographic_crs(),
            target_components[0].extract_geographic_crs(),
        ) else {
            return Ok(());
        };
        let (source_geographic, target_geographic) =
            (source_geographic.to_crs(), target_geographic.to_crs());
        let same_geographic = crs_equivalent(&source_geographic, &target_geographic);
        let intermediate_source = promote_to_3d(&source_geographic);
        let intermediate_target = if same_geographic {
            intermediate_source.clone()
        } else {
            promote_to_3d(&target_geographic)
        };
        let geographic_operations = self.operations(&intermediate_source, &intermediate_target)?;

        let epoch_change = self
            .coordinate_epochs
            .is_some_and(|epochs| epochs.source != epochs.target);
        if epoch_change
            && self.database
            && same_geographic
            && self.has_point_motion_operations(&intermediate_source)?
        {
            found.extend(self.point_motion_chains_through_geographic_3d(
                source,
                &intermediate_source,
                target,
            )?);
            if !found.is_empty() {
                return Ok(());
            }
        }

        // proj's case for "+proj=something +geoidgrids +nadgrids/+towgs84" on both sides, through the 3D hub
        if let (
            [Crs::Bound(source_horizontal), Crs::Bound(_)],
            [Crs::Bound(target_horizontal), Crs::Bound(_)],
        ) = (source_components.as_slice(), target_components.as_slice())
        {
            let through_hub =
                crs_equivalent(&source_horizontal.target_crs, &target_horizontal.target_crs)
                    && !crs_equivalent(&source_components[1], &target_components[1]);
            if through_hub {
                let hub_3d = promote_to_3d(&source_horizontal.target_crs);
                found.extend(self.operations_through_crs(source, &hub_3d, target)?);
                return Ok(());
            }
        }

        let mut vertical_transforms = Vec::new();
        let mut tried_vertical_transforms = false;
        let mut through_intermediate = false;
        if source_components.len() >= 2 {
            let vertical_crs = (
                source_components[1].extract_vertical_crs(),
                target_components[1].extract_vertical_crs(),
            );
            if let (Some(source_vertical), Some(target_vertical)) = vertical_crs {
                if !crs_equivalent(&source_components[1], &target_components[1]) {
                    if has_geoid_model_to_go_through(source_vertical, target_vertical) {
                        through_intermediate = true;
                    } else {
                        tried_vertical_transforms = true;
                        vertical_transforms =
                            self.operations(&source_components[1], &target_components[1])?;
                        // proj's createOperationsCompoundToCompound goes through the geographic CRSs only between different vertical datums
                        let same_vertical_datum = source_vertical
                            .datum()
                            .as_reference_frame()
                            .is_equivalent_to(&target_vertical.datum().as_reference_frame());
                        through_intermediate = !same_vertical_datum
                            && ((vertical_transforms.len() == 1
                                && vertical_transforms[0].has_ballpark_transformation)
                                || (!same_geographic
                                    && !intermediate_source.identifiers().is_empty()
                                    && !intermediate_target.identifiers().is_empty()
                                    && geographic_operations.first().is_some_and(|operation| {
                                        !operation.has_ballpark_transformation
                                    })));
                    }
                }
            }
        }

        if through_intermediate {
            // proj's case for CompoundCRS[something_with_TOWGS84, ...] to CompoundCRS[WGS84, ...] and back
            let hub_component = match (&source_components[0], &target_components[0]) {
                (Crs::Bound(bound), horizontal) | (horizontal, Crs::Bound(bound))
                    if !matches!(horizontal, Crs::Bound(_))
                        && crs_equivalent(&bound.target_crs, horizontal) =>
                {
                    Some(horizontal)
                }
                _ => None,
            };
            if let Some(hub_component) = hub_component {
                found.extend(self.operations_through_crs(
                    source,
                    &promote_to_3d(hub_component),
                    target,
                )?);
                if !found.is_empty() {
                    return Ok(());
                }
            }

            let source_to_geographic =
                self.operations_at_source_epoch(source, &intermediate_source)?;
            let geographic_to_target =
                self.operations_at_target_epoch(&intermediate_target, target)?;
            let source_non_trivial = is_non_trivial(&source_to_geographic);
            let target_non_trivial = is_non_trivial(&geographic_to_target);
            let mut best = BestAccuracy::default();
            if source_non_trivial && target_non_trivial {
                for pass in 0..=1 {
                    if !found.is_empty() {
                        break;
                    }
                    for first in &source_to_geographic {
                        if (pass == 0 && first.has_ballpark_transformation)
                            || contains_ballpark_vertical(first)
                        {
                            continue;
                        }
                        for middle in &geographic_operations {
                            for last in &geographic_to_target {
                                if (pass == 0 && last.has_ballpark_transformation)
                                    || contains_ballpark_vertical(last)
                                {
                                    continue;
                                }
                                let steps = if same_geographic {
                                    vec![first.clone(), last.clone()]
                                } else {
                                    vec![first.clone(), middle.clone(), last.clone()]
                                };
                                if let Some(operation) = concatenate(steps, true)? {
                                    best.consider(&operation);
                                    found.push(operation);
                                }
                            }
                        }
                    }
                }
            }

            let unknown_intermediate = intermediate_source.identifiers().is_empty()
                || intermediate_target.identifiers().is_empty();
            if found.is_empty() || unknown_intermediate {
                if !source_geographic.identifiers().is_empty()
                    && !intermediate_target.identifiers().is_empty()
                    && target_non_trivial
                {
                    // createOperationsCompoundToCompound searches the two-step chains without epochs
                    let firsts = self.operations_at_epochs(source, &intermediate_target, None)?;
                    if is_non_trivial(&firsts) {
                        two_steps(&firsts, &geographic_to_target, &mut best, found)?;
                    }
                }
                if !target_geographic.identifiers().is_empty()
                    && !intermediate_source.identifiers().is_empty()
                    && source_non_trivial
                {
                    let lasts = self.operations_at_epochs(&intermediate_source, target, None)?;
                    if is_non_trivial(&lasts) {
                        two_steps(&source_to_geographic, &lasts, &mut best, found)?;
                    }
                }
            }
            if !found.is_empty() {
                return Ok(());
            }
            if !tried_vertical_transforms {
                vertical_transforms =
                    self.operations(&source_components[1], &target_components[1])?;
            }
        }

        // proj's interpolation CRS for a vertical transform that has none
        let interpolation_without_one = match (&source_components[0], &target_components[0]) {
            (Crs::Bound(source_bound), Crs::Bound(target_bound))
                if matches!(&*source_bound.target_crs, Crs::Geographic(_))
                    && crs_equivalent(&source_bound.target_crs, &target_bound.target_crs) =>
            {
                (*source_bound.target_crs).clone()
            }
            (Crs::Bound(source_bound), target_horizontal)
                if !matches!(target_horizontal, Crs::Bound(_))
                    && crs_equivalent(&source_bound.target_crs, &target_geographic) =>
            {
                target_geographic
            }
            _ => source_geographic,
        };
        let mut interpolation_names = BTreeSet::new();
        let mut interpolation_crs_3d = Vec::new();
        for vertical in &vertical_transforms {
            let own_interpolation = operation_interpolation_crs(&vertical.operation);
            if let Some(own_interpolation) = own_interpolation {
                if interpolation_names.insert(own_interpolation.name().to_string()) {
                    let promoted = promote_to_3d(own_interpolation);
                    if !promoted.identifiers().is_empty() {
                        interpolation_crs_3d.push(promoted);
                    }
                }
            }
            let interpolation = own_interpolation
                .cloned()
                .unwrap_or_else(|| interpolation_without_one.clone());
            // createOperationsCompoundToCompound searches the horizontal steps around a vertical transform without epochs
            let source_to_interpolation =
                self.operations_at_epochs(&source_components[0], &interpolation, None)?;
            let interpolation_to_target =
                self.operations_at_epochs(&interpolation, &target_components[0], None)?;
            for first in &source_to_interpolation {
                for last in &interpolation_to_target {
                    found.extend(horizontal_vertical_horizontal_proj_based(
                        source,
                        target,
                        first,
                        vertical,
                        last,
                        &interpolation,
                    )?);
                }
            }

            let ballpark_between_projected = vertical_transforms.len() == 1
                && vertical.has_ballpark_transformation
                && matches!(source_components[0], Crs::Projected(_))
                && matches!(target_components[0], Crs::Projected(_))
                && vertical.name()
                    == ballpark_vertical_to_vertical_name(
                        &source_components[1],
                        &target_components[1],
                    );
            if ballpark_between_projected {
                // proj's case for EPSG:3912+5779 to EPSG:3794+8690 through the transformations between the projected CRSs
                let mut horizontal_operations = Vec::new();
                let coordinate_epochs = self.coordinate_epochs.take();
                let searched = self.create_operations_from_database(
                    &source_components[0],
                    &target_components[0],
                    &mut horizontal_operations,
                );
                self.coordinate_epochs = coordinate_epochs;
                searched?;
                for horizontal in &horizontal_operations {
                    found.push(horizontal_null_vertical_proj_based(
                        source, target, horizontal, vertical,
                    ));
                }
            }
        }

        // proj's case for BD72 + Ostend height to Amersfoort + NAP height, whose Ostend height to NAP height interpolates in ETRS89, through ETRS89 3D
        for interpolation in &interpolation_crs_3d {
            let firsts: Vec<CandidateOperation> = self
                .operations_at_source_epoch(source, interpolation)?
                .into_iter()
                .filter(|operation| !operation.has_ballpark_transformation)
                .collect();
            if firsts.is_empty() {
                continue;
            }
            let lasts: Vec<CandidateOperation> = self
                .operations_at_target_epoch(interpolation, target)?
                .into_iter()
                .filter(|operation| !operation.has_ballpark_transformation)
                .collect();
            for first in &firsts {
                for last in &lasts {
                    found.extend(concatenate(vec![first.clone(), last.clone()], true)?);
                }
            }
        }

        if vertical_transforms.is_empty() {
            for operation in
                self.operations_at_epochs(&source_components[0], &target_components[0], None)?
            {
                found.push(operation.with_crs(source, target));
            }
        }
        Ok(())
    }
}

fn has_geoid_model_to_go_through(
    source: ExtractedVerticalCrs<'_>,
    target: ExtractedVerticalCrs<'_>,
) -> bool {
    // proj's search goes through a geoid model, except from CGVD28 with HT2 to the CGVD2013a height of the same year and back
    if source.geoid_models().is_empty() && target.geoid_models().is_empty() {
        return false;
    }
    let first_model = |vertical: ExtractedVerticalCrs<'_>| {
        vertical
            .geoid_models()
            .first()
            .map(|model| model.name.clone())
    };
    let ht2_pair = |from: ExtractedVerticalCrs<'_>, to: ExtractedVerticalCrs<'_>| {
        ["1997", "2002", "2010"].iter().any(|year| {
            from.name() == "CGVD28 height"
                && first_model(from).is_some_and(|name| name == format!("HT2_{year}"))
                && to.name() == format!("CGVD2013a({year}) height")
                && to.geoid_models().is_empty()
        })
    };
    !ht2_pair(source, target) && !ht2_pair(target, source)
}

#[derive(Default)]
struct BestAccuracy {
    accuracy: Option<f64>,
    step_count: usize,
}

impl BestAccuracy {
    fn is_better(&self, accuracy: f64, step_count: usize) -> bool {
        accuracy >= 0.0
            && self.accuracy.is_none_or(|best| {
                accuracy < best || (accuracy == best && step_count < self.step_count)
            })
    }

    fn consider(&mut self, operation: &CandidateOperation) {
        let accuracy = operation.accuracy_or_unknown();
        // proj's getStepCount
        let steps = match &operation.operation {
            CoordinateOperation::Concatenated(concatenated) => concatenated.steps.len(),
            _ => 1,
        };
        if self.is_better(accuracy, steps) {
            self.accuracy = Some(accuracy);
            self.step_count = steps;
        }
    }
}

fn two_steps(
    firsts: &[CandidateOperation],
    seconds: &[CandidateOperation],
    best: &mut BestAccuracy,
    found: &mut Vec<CandidateOperation>,
) -> Result<(), Error> {
    // the createOpsInTwoSteps lambda in proj's createOperationsCompoundToCompound
    let mut attempt = Vec::new();
    let mut attempt_best = BestAccuracy::default();
    for pass in 0..=1 {
        if !attempt.is_empty() {
            break;
        }
        for first in firsts {
            if (pass == 0 && first.has_ballpark_transformation) || contains_ballpark_vertical(first)
            {
                continue;
            }
            for second in seconds {
                if (pass == 0 && second.has_ballpark_transformation)
                    || contains_ballpark_vertical(second)
                {
                    continue;
                }
                if let Some(operation) = concatenate(vec![first.clone(), second.clone()], true)? {
                    attempt_best.consider(&operation);
                    attempt.push(operation);
                }
            }
        }
    }
    if let Some(accuracy) = attempt_best.accuracy {
        if best.is_better(accuracy, attempt_best.step_count) {
            *best = attempt_best;
            *found = attempt;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::iso19111::Criterion;
    use crate::iso19111::authority_factory::{
        create_coordinate_operation, create_coordinate_reference_system,
    };

    #[test]
    fn engineering_crs_promotes_with_an_up_axis_in_its_unit_and_demotes_back() {
        // test_crs.cpp promoteTo3D_and_demoteTo2D of PROJ 9.9.1
        let crs = Crs::from_wkt(
            r#"LOCAL_CS["Engineering CRS (ft)",LOCAL_DATUM["Engineering datum",12345],UNIT["foot",0.3048],AXIS["Northing",NORTH],AXIS["Easting",EAST]]"#,
        )
        .unwrap();
        let promoted = promote_to_3d(&crs);
        let Crs::Engineering(engineering) = &promoted else {
            panic!("{promoted:?}");
        };
        let axes = engineering.coordinate_system.axes();
        assert_eq!(
            axes.iter().map(|axis| axis.direction).collect::<Vec<_>>(),
            [AxisDirection::North, AxisDirection::East, AxisDirection::Up]
        );
        assert_eq!(
            (axes[2].name.as_str(), axes[2].abbreviation.as_str()),
            ("Up", "Z")
        );
        assert_eq!(axes[2].unit.conversion_to_si, 0.3048);
        assert!(demote_to_2d(&promoted).is_equivalent_to(&crs, Criterion::Equivalent));
    }

    #[test]
    fn bound_crs_promotes_with_the_height_in_its_base_crs_unit() {
        // test_crs.cpp promoteTo3D_and_demoteTo2D_bound_feetUS of PROJ 9.9.1, from projinfo ESRI:102630 --boundcrs-to-wgs84 -o wkt1_gdal -q
        let crs = Crs::from_wkt(
            r#"PROJCS["NAD_1983_StatePlane_Alabama_West_FIPS_0102_Feet",GEOGCS["NAD83",DATUM["North_American_Datum_1983",SPHEROID["GRS 1980",6378137,298.257222101,AUTHORITY["EPSG","7019"]],TOWGS84[0.9956,-1.9013,-0.5215,-0.025915,-0.009426,-0.011599,0.00062],AUTHORITY["EPSG","6269"]],PRIMEM["Greenwich",0,AUTHORITY["EPSG","8901"]],UNIT["degree",0.0174532925199433,AUTHORITY["EPSG","9122"]],AUTHORITY["EPSG","4269"]],PROJECTION["Transverse_Mercator"],PARAMETER["latitude_of_origin",30],PARAMETER["central_meridian",-87.5],PARAMETER["scale_factor",0.999933333333333],PARAMETER["false_easting",1968500],PARAMETER["false_northing",0],UNIT["US survey foot",0.304800609601219,AUTHORITY["EPSG","9003"]],AXIS["Easting",EAST],AXIS["Northing",NORTH],AUTHORITY["ESRI","102630"]]"#,
        )
        .unwrap();
        let promoted = promote_to_3d(&crs);
        let Crs::Bound(bound) = &promoted else {
            panic!("{promoted:?}");
        };
        let Crs::Projected(base) = &*bound.source_crs else {
            panic!("{:?}", bound.source_crs);
        };
        let axes = &base.coordinate_system.axes;
        assert_eq!(axes.len(), 3);
        assert_eq!(axes[2].direction, AxisDirection::Up);
        assert_eq!(axes[2].unit.name, axes[0].unit.name);
    }

    #[test]
    fn promote_takes_the_first_same_named_3d_crs_only_when_it_is_on_the_same_datum() {
        // projinfo -q --3d -o PROJJSON EPSG:<code>: the name search for RRAF 1991 finds the current EPSG:4557 on datum 1047 first, and for RGNC 1991 the deprecated EPSG:4969
        for (code, expected) in [
            (
                4640,
                include_str!("../../../tests/data/projjson/epsg_4640_promoted_to_3d.json"),
            ),
            (
                4645,
                include_str!("../../../tests/data/projjson/epsg_4645_promoted_to_3d.json"),
            ),
        ] {
            let expected = Crs::from_projjson(expected).unwrap();
            let promoted = promote_to_3d(&create_coordinate_reference_system(code).unwrap());
            assert!(
                promoted.is_equivalent_to(&expected, Criterion::Strict),
                "EPSG:{code}: {promoted:?}"
            );
            assert_eq!(
                promoted.identifiers(),
                expected.identifiers(),
                "EPSG:{code}"
            );
        }
    }

    #[test]
    fn every_named_vertical_datum_is_registered() {
        for record in registry::crs_and_vertical_datum_names() {
            if record.table != ObjectNameTable::VerticalDatum {
                continue;
            }
            let datum_code = registered_vertical_datum_code(record.auth_name, record.code)
                .unwrap_or_else(|| panic!("{record:?}"));
            create_vertical_datum_of(datum_code).unwrap();
        }
    }

    #[test]
    fn chain_from_vertical_through_geographic_to_vertical_interpolates_in_the_geographic_crs() {
        // EPSG:9229 NAD83(2011) to NAVD88 height (3) has no interpolation CRS in proj.db
        let forward = create_coordinate_operation(OperationCode::Epsg(9229)).unwrap();
        let backward = CandidateOperation::new(forward.clone())
            .inverse()
            .unwrap()
            .operation;
        let geographic = forward.source_crs().clone();
        let chain = [backward, forward];
        assert_eq!(concatenated_interpolation_crs(&chain), Some(&geographic));
        assert_eq!(concatenated_interpolation_crs(&chain[1..]), None);
    }

    #[test]
    fn remarks_name_each_step_and_its_authority_as_proj_get_remarks_does() {
        let CoordinateOperation::Transformation(mut transformation) =
            create_coordinate_operation(OperationCode::Epsg(9229)).unwrap()
        else {
            panic!("EPSG:9229 is a transformation");
        };
        transformation.remarks = "Uses GEOID18.".to_string();
        let forward = CoordinateOperation::Transformation(transformation);
        let backward = CandidateOperation::new(forward.clone())
            .inverse()
            .unwrap()
            .operation;
        assert_eq!(
            remarks_of(&[&forward, &backward]),
            "For NAD83(2011) to NAVD88 height (3) (EPSG:9229): Uses GEOID18.\nFor NAD83(2011) to NAVD88 height (3) (EPSG:9229): Uses GEOID18."
        );
    }
}
