// adapted from PROJ src/iso19111/crs.cpp (CRS::promoteTo3D, CRS::demoteTo2D, GeographicCRS::is2DPartOf3D) (MIT), see LICENSES/PROJ-MIT.txt

use std::sync::Arc;

use projicio_epsg_format::records::GeodeticCrsType;

use super::common::{ObjectDomain, UnitOfMeasure};
use super::coordinate_system::{
    CartesianCs, CoordinateSystem, CoordinateSystemAxis, EllipsoidalCs,
};
use super::metadata::Identifier;
use super::operation::Transformation;
use super::{
    BoundCrs, Crs, DerivedGeodeticBaseCrs, DerivedGeographicCrs, EngineeringCrs,
    ExtractedGeographicCrs, GeodeticBaseCrs, GeographicCrs, ProjectedCrs,
    first_epsg_geographic_crs_named,
};

pub(crate) const PROMOTED_TO_3D_PRELUDE: &str = "Promoted to 3D from ";

pub(crate) fn ellipsoidal_height_metre() -> CoordinateSystemAxis {
    CoordinateSystemAxis::ellipsoidal_height_up(&UnitOfMeasure::metre())
}

pub(crate) fn is_2d_part_of_3d(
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

pub(crate) fn promote_geographic_to_3d(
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

pub(crate) fn promote_to_3d_with_axis(crs: &Crs, vertical_axis: &CoordinateSystemAxis) -> Crs {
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

pub(crate) fn demote_geographic_to_2d(geographic: &GeographicCrs) -> GeographicCrs {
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

pub(crate) fn demote_to_2d(crs: &Crs) -> Crs {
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
