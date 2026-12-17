use projicio_core::iso19111::Crs;
use projicio_core::iso19111::coordinate_system::{AxisDirection, CoordinateSystemAxis};

fn axes(crs: &Crs) -> &[CoordinateSystemAxis] {
    match crs {
        Crs::Geographic(geographic) => &geographic.coordinate_system.axes,
        Crs::Geodetic(geodetic) => geodetic.coordinate_system.axes(),
        Crs::Projected(projected) => &projected.coordinate_system.axes,
        Crs::Bound(bound) => axes(&bound.source_crs),
        Crs::Vertical(vertical) => &vertical.coordinate_system.axes,
        // the first component of an EPSG compound CRS is its horizontal CRS
        Crs::Compound(compound) => axes(&compound.components[0]),
        Crs::Engineering(engineering) => engineering.coordinate_system.axes(),
        Crs::DerivedProjected(derived) => derived.coordinate_system.axes(),
        Crs::DerivedGeographic(derived) => &derived.coordinate_system.axes,
        Crs::DerivedGeodetic(derived) => derived.coordinate_system.axes(),
        Crs::DerivedVertical(derived) => &derived.coordinate_system.axes,
        Crs::Temporal(crs) => &crs.coordinate_system.axes,
        Crs::Parametric(crs) => &crs.coordinate_system.axes,
        Crs::DerivedEngineering(crs) => crs.coordinate_system.axes(),
        Crs::DerivedTemporal(crs) => &crs.coordinate_system.axes,
        Crs::DerivedParametric(crs) => &crs.coordinate_system.axes,
    }
}

pub fn northing_first(crs: &Crs) -> bool {
    // compare.py reads proj.db's orientation, where a polar axis such as "North along 90°E" is neither north nor south
    let first = &axes(crs)[0];
    matches!(first.direction, AxisDirection::North | AxisDirection::South)
        && first.meridian.is_none()
}

pub fn units_per_degree(crs: &Crs) -> f64 {
    match crs {
        Crs::Geographic(geographic) => {
            1.0_f64.to_radians() / geographic.coordinate_system.axes[0].unit.conversion_to_si
        }
        Crs::DerivedGeographic(derived) => {
            1.0_f64.to_radians() / derived.coordinate_system.axes[0].unit.conversion_to_si
        }
        Crs::Compound(compound) => units_per_degree(&compound.components[0]),
        Crs::Geodetic(_)
        | Crs::Projected(_)
        | Crs::Bound(_)
        | Crs::Vertical(_)
        | Crs::Engineering(_)
        | Crs::DerivedProjected(_)
        | Crs::DerivedGeodetic(_)
        | Crs::DerivedVertical(_)
        | Crs::Temporal(_)
        | Crs::Parametric(_)
        | Crs::DerivedEngineering(_)
        | Crs::DerivedTemporal(_)
        | Crs::DerivedParametric(_) => 1.0,
    }
}
