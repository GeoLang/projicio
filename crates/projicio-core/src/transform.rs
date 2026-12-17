// adapted from PROJ src/iso19111/crs.cpp, src/iso19111/operation/singleoperation.cpp, src/iso19111/c_api.cpp (proj_normalize_for_visualization) and src/trans.cpp (proj_trans) (MIT), see LICENSES/PROJ-MIT.txt

use std::sync::Arc;

use crate::horizontal_shift_grid::{NULL_GRID, accepted_names, grid_list_entries, is_available};
use crate::iso19111::authority_factory::create_coordinate_reference_system;
use crate::iso19111::common::UnitOfMeasure;
use crate::iso19111::coordinate_system::{
    AxisDirection, CartesianCs, CoordinateSystem, CoordinateSystemAxis, EllipsoidalCs,
};
use crate::iso19111::metadata::Identifier;
use crate::iso19111::{
    BoundCrs, CompoundCrs, Crs, DerivedProjectedCrs, GeographicCrs, ProjectedCrs,
};
use crate::operation_factory::{
    CandidateOperation, CandidateOperations, CrsToCrsOptions,
    operations_with_known_grids_available, operations_with_known_grids_available_at,
};
use crate::{Coord3d, Error};

fn in_native_order(point: Coord3d, swap_axes: bool) -> [f64; 3] {
    // CoordinateOperation::normalizeForVisualization swaps the first two axes and never the height
    let Coord3d { x, y, z } = point;
    if swap_axes { [y, x, z] } else { [x, y, z] }
}

pub struct Transform {
    operations: CandidateOperations,
    swap_source_axes: bool,
    swap_target_axes: bool,
}

impl Transform {
    pub fn new(from: &str, to: &str) -> Result<Self, Error> {
        Self::build(from, to, None, CrsToCrsOptions::default())
    }

    pub fn at_epoch(from: &str, to: &str, epoch: f64) -> Result<Self, Error> {
        Self::build(from, to, Some(epoch), CrsToCrsOptions::default())
    }

    pub fn between_epochs(
        from: &str,
        source_epoch: f64,
        to: &str,
        target_epoch: f64,
    ) -> Result<Self, Error> {
        let source = Crs::from_user_input(from)?;
        let target = Crs::from_user_input(to)?;
        Ok(Self::from_operations(CandidateOperations::between_epochs(
            &source,
            source_epoch,
            &target,
            target_epoch,
        )?))
    }

    pub fn with_options(from: &str, to: &str, options: CrsToCrsOptions) -> Result<Self, Error> {
        Self::build(from, to, None, options)
    }

    fn build(
        from: &str,
        to: &str,
        epoch: Option<f64>,
        options: CrsToCrsOptions,
    ) -> Result<Self, Error> {
        let crs_from_user_input = if options.proj4_init_rules {
            Crs::from_user_input_with_proj4_init_rules
        } else {
            Crs::from_user_input
        };
        let source = Arc::new(crs_from_user_input(from)?);
        let target = Arc::new(crs_from_user_input(to)?);
        Ok(Self::from_operations(CandidateOperations::build(
            source, target, epoch, None, options,
        )?))
    }

    fn from_operations(operations: CandidateOperations) -> Self {
        Self {
            swap_source_axes: visualization_order_swaps_axes(operations.source_crs()),
            swap_target_axes: visualization_order_swaps_axes(operations.target_crs()),
            operations,
        }
    }

    pub fn convert(&self, point: Coord3d) -> Result<Coord3d, Error> {
        let [first, second, third] = self
            .operations
            .convert(in_native_order(point, self.swap_source_axes))?;
        let (x, y) = if self.swap_target_axes {
            (second, first)
        } else {
            (first, second)
        };
        Ok(Coord3d { x, y, z: third })
    }

    pub fn convert_batch(&self, points: &[Coord3d]) -> Result<Vec<Coord3d>, Error> {
        points.iter().map(|&point| self.convert(point)).collect()
    }

    pub fn source_crs(&self) -> &Crs {
        self.operations.source_crs()
    }

    pub fn target_crs(&self) -> &Crs {
        self.operations.target_crs()
    }
}

impl std::fmt::Debug for Transform {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Transform")
            .field("source", &self.operations.source_crs().name())
            .field("target", &self.operations.target_crs().name())
            .finish()
    }
}

fn axes_list_north_first(axes: &[CoordinateSystemAxis]) -> bool {
    // crs.cpp mustAxisOrderBeSwitchedForVisualizationInternal
    let meridian_degrees = |axis: &CoordinateSystemAxis| {
        axis.meridian
            .as_ref()
            .map(|meridian| meridian.longitude.convert_to_unit(&UnitOfMeasure::degree()))
    };
    let meridians_are = |first: f64, second: f64| {
        matches!(
            (meridian_degrees(&axes[0]), meridian_degrees(&axes[1])),
            (Some(meridian0), Some(meridian1))
                if (meridian0 - first).abs() < 1e-10 && (meridian1 - second).abs() < 1e-10
        )
    };
    match (axes[0].direction, axes[1].direction) {
        (AxisDirection::North, AxisDirection::East) => true,
        // EPSG:32661, WGS 84 / UPS North (N,E)
        (AxisDirection::South, AxisDirection::South) => meridians_are(180.0, 90.0),
        // EPSG:32761, WGS 84 / UPS South (N,E), and EPSG:5482, RSRGD2000 / RSPS2000
        (AxisDirection::North, AxisDirection::North) => {
            meridians_are(0.0, 90.0) || meridians_are(180.0, -90.0)
        }
        _ => false,
    }
}

pub(crate) fn axis_order_must_be_switched(crs: &Crs) -> bool {
    // crs.cpp CRS::mustAxisOrderBeSwitchedForVisualization
    match crs {
        Crs::Geographic(geographic) => axes_list_north_first(&geographic.coordinate_system.axes),
        Crs::DerivedGeographic(derived) => axes_list_north_first(&derived.coordinate_system.axes),
        Crs::Projected(projected) => axes_list_north_first(&projected.coordinate_system.axes),
        Crs::DerivedProjected(derived) => {
            let axes = derived.coordinate_system.axes();
            axes.len() >= 2 && axes_list_north_first(axes)
        }
        Crs::Compound(compound) => compound
            .components
            .first()
            .is_some_and(axis_order_must_be_switched),
        Crs::Bound(_)
        | Crs::Geodetic(_)
        | Crs::Vertical(_)
        | Crs::Engineering(_)
        | Crs::DerivedGeodetic(_)
        | Crs::DerivedVertical(_)
        | Crs::Temporal(_)
        | Crs::Parametric(_)
        | Crs::DerivedEngineering(_)
        | Crs::DerivedTemporal(_)
        | Crs::DerivedParametric(_) => false,
    }
}

pub(crate) const NORMALIZED_AXIS_ORDER_SUFFIX: &str =
    " (with axis order normalized for visualization)";

fn axis_order_reversed_name(name: &str) -> String {
    // crs.cpp CRS::applyAxisOrderReversal drops the suffix an earlier reversal added
    let earlier_reversal = name
        .strip_suffix(NORMALIZED_AXIS_ORDER_SUFFIX)
        .or_else(|| name.strip_suffix(" (with axis order reversed)"));
    match earlier_reversal {
        Some(original) => original.to_string(),
        None => format!("{name}{NORMALIZED_AXIS_ORDER_SUFFIX}"),
    }
}

fn axis_order_reversed_remarks(identifiers: &[Identifier], remarks: &str) -> String {
    // crs.cpp CRS::applyAxisOrderReversal
    let prefix = "Axis order reversed compared to ";
    let [identifier] = identifiers else {
        return remarks.to_string();
    };
    if remarks.starts_with(prefix) {
        return String::new();
    }
    let reference = format!("{prefix}{}:{}", identifier.code_space, identifier.code);
    if remarks.is_empty() {
        return reference;
    }
    format!("{reference}. {remarks}")
}

fn axis_order_reversed(crs: &Crs) -> Result<Crs, Error> {
    // crs.cpp CRS::applyAxisOrderReversal
    match crs {
        Crs::Compound(compound) if !compound.components.is_empty() => {
            let mut components = vec![axis_order_reversed(&compound.components[0])?];
            components.extend(compound.components[1..].iter().cloned());
            let name = components
                .iter()
                .map(Crs::name)
                .collect::<Vec<_>>()
                .join(" + ");
            Ok(Crs::Compound(CompoundCrs {
                name,
                identifiers: Vec::new(),
                remarks: axis_order_reversed_remarks(&compound.identifiers, &compound.remarks),
                domains: compound.domains.clone(),
                components,
            }))
        }
        Crs::Geographic(geographic) => {
            let mut axes = geographic.coordinate_system.axes.clone();
            axes.swap(0, 1);
            Ok(Crs::Geographic(GeographicCrs {
                name: axis_order_reversed_name(&geographic.name),
                identifiers: Vec::new(),
                remarks: axis_order_reversed_remarks(&geographic.identifiers, &geographic.remarks),
                domains: geographic.domains.clone(),
                deprecated: false,
                datum: geographic.datum.clone(),
                coordinate_system: EllipsoidalCs {
                    identifiers: Vec::new(),
                    axes,
                },
                coordinate_system_is_implicit: false,
                wkt1_compound_form: None,
            }))
        }
        Crs::Projected(projected) => {
            let mut axes = projected.coordinate_system.axes.clone();
            axes.swap(0, 1);
            Ok(Crs::Projected(ProjectedCrs {
                name: axis_order_reversed_name(&projected.name),
                identifiers: Vec::new(),
                remarks: axis_order_reversed_remarks(&projected.identifiers, &projected.remarks),
                domains: projected.domains.clone(),
                deprecated: false,
                base_crs: projected.base_crs.clone(),
                conversion: projected.conversion.clone(),
                coordinate_system: CartesianCs {
                    identifiers: Vec::new(),
                    axes,
                },
                coordinate_system_is_implicit: false,
                wkt1_compound_form: None,
            }))
        }
        Crs::DerivedProjected(derived) => {
            let mut axes = derived.coordinate_system.axes().to_vec();
            axes.swap(0, 1);
            Ok(Crs::DerivedProjected(DerivedProjectedCrs {
                name: axis_order_reversed_name(&derived.name),
                identifiers: Vec::new(),
                remarks: axis_order_reversed_remarks(&derived.identifiers, &derived.remarks),
                domains: derived.domains.clone(),
                base_crs: derived.base_crs.clone(),
                deriving_conversion: derived.deriving_conversion.clone(),
                coordinate_system: CoordinateSystem::Cartesian(CartesianCs {
                    identifiers: Vec::new(),
                    axes,
                }),
            }))
        }
        _ => Err(Error::UnsupportedCrs(format!(
            "axis order reversal not supported on {}, which is not a geographic, projected or compound CRS",
            crs.name()
        ))),
    }
}

impl Crs {
    pub fn normalized_for_visualization(&self) -> Result<Crs, Error> {
        // crs.cpp CRS::normalizeForVisualization
        match self {
            Crs::Bound(bound) => {
                let base = bound.source_crs.normalized_for_visualization()?;
                // BoundCRS::create names the BoundCRS after its base CRS
                Ok(Crs::Bound(BoundCrs {
                    name: base.name().to_string(),
                    identifiers: Vec::new(),
                    remarks: String::new(),
                    domains: Vec::new(),
                    source_crs: Arc::new(base),
                    target_crs: Arc::clone(&bound.target_crs),
                    transformation: bound.transformation.clone(),
                }))
            }
            crs if axis_order_must_be_switched(crs) => axis_order_reversed(crs),
            crs => Ok(crs.clone()),
        }
    }
}

pub fn visualization_order_swaps_axes(crs: &Crs) -> bool {
    // crs.cpp CRS::normalizeForVisualization, which normalizes a BoundCRS's base CRS
    match crs {
        Crs::Bound(bound) => visualization_order_swaps_axes(&bound.source_crs),
        other => axis_order_must_be_switched(other),
    }
}

const WGS84_GEOGRAPHIC: u32 = 4326;

fn missing_grid_names(operations: &[CandidateOperation]) -> Vec<String> {
    let mut missing: Vec<String> = Vec::new();
    for operation in operations {
        for grid in operation.operation().grids_needed() {
            for entry in grid_list_entries(grid.file_name) {
                if entry.name == NULL_GRID || is_available(entry.name) {
                    continue;
                }
                for name in accepted_names(entry.name) {
                    if !missing.contains(&name) {
                        missing.push(name);
                    }
                }
            }
        }
    }
    missing
}

pub fn missing_grids(spec: &str) -> Result<Vec<String>, Error> {
    let crs = Crs::from_user_input(spec)?;
    let wgs84 = create_coordinate_reference_system(WGS84_GEOGRAPHIC)?;
    Ok(missing_grid_names(&operations_with_known_grids_available(
        &crs, &wgs84, None,
    )?))
}

pub fn missing_grids_at(spec: &str, points: &[Coord3d]) -> Result<Vec<String>, Error> {
    let crs = Crs::from_user_input(spec)?;
    let wgs84 = create_coordinate_reference_system(WGS84_GEOGRAPHIC)?;
    let swap_axes = visualization_order_swaps_axes(&crs);
    let native_points: Vec<[f64; 3]> = points
        .iter()
        .map(|&point| in_native_order(point, swap_axes))
        .collect();
    Ok(missing_grid_names(
        &operations_with_known_grids_available_at(&crs, &wgs84, &native_points)?,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn web_mercator_takes_longitude_and_latitude_in_that_order() {
        let t = Transform::new("EPSG:4326", "EPSG:3857").unwrap();
        let Coord3d { x, y, .. } = t.convert(Coord3d::new(-74.006, 40.7128, 0.0)).unwrap();
        assert!((x - (-8_238_310.24)).abs() < 1.0, "{x}");
        assert!((y - 4_970_071.58).abs() < 1.0, "{y}");
    }

    #[test]
    fn crs_urns_convert_as_cs2cs_converts_them() {
        // cs2cs -d 9 "urn:ogc:def:crs,crs:EPSG::27700,crs:EPSG::5701" EPSG:4277 at 530000 180000 10 with PROJ_DATA holding proj.db and proj.ini
        let combined = Transform::new(
            "urn:ogc:def:crs,crs:EPSG::27700,crs:EPSG::5701",
            "EPSG:4277",
        )
        .unwrap();
        let Coord3d { x, y, z } = combined
            .convert(Coord3d::new(530_000.0, 180_000.0, 10.0))
            .unwrap();
        assert!((y - 51.503_480_037).abs() < 1e-9, "{y}");
        assert!((x - (-0.126_747_680)).abs() < 1e-9, "{x}");
        assert!((z - 10.0).abs() < 1e-6, "{z}");
        let single = Transform::new("urn:ogc:def:crs:EPSG::4326", "EPSG:3857").unwrap();
        let by_code = Transform::new("EPSG:4326", "EPSG:3857").unwrap();
        let point = Coord3d::new(-74.006, 40.7128, 0.0);
        assert_eq!(
            single.convert(point).unwrap(),
            by_code.convert(point).unwrap()
        );
    }

    // the content of a typical ESRI .prj: NAD83 UTM zone 18N
    const UTM_18N_WKT: &str = r#"PROJCS["NAD_1983_UTM_Zone_18N",GEOGCS["GCS_North_American_1983",DATUM["D_North_American_1983",SPHEROID["GRS_1980",6378137.0,298.257222101]],PRIMEM["Greenwich",0.0],UNIT["Degree",0.0174532925199433]],PROJECTION["Transverse_Mercator"],PARAMETER["False_Easting",500000.0],PARAMETER["False_Northing",0.0],PARAMETER["Central_Meridian",-75.0],PARAMETER["Scale_Factor",0.9996],PARAMETER["Latitude_Of_Origin",0.0],UNIT["Meter",1.0]]"#;

    #[test]
    fn esri_wkt_without_a_code_matches_its_epsg_code() {
        let from_wkt = Transform::new(UTM_18N_WKT, "EPSG:4269").unwrap();
        let from_code = Transform::new("EPSG:26918", "EPSG:4269").unwrap();
        let point = Coord3d::new(585_000.0, 4_510_000.0, 0.0);
        let from_wkt = from_wkt.convert(point).unwrap();
        let from_code = from_code.convert(point).unwrap();
        assert!(
            (from_wkt.x - from_code.x).abs() < 1e-9 && (from_wkt.y - from_code.y).abs() < 1e-9,
            "{from_wkt:?} vs {from_code:?}"
        );
    }

    #[test]
    fn utm_round_trip_returns_the_start() {
        let forward = Transform::new("EPSG:4326", "EPSG:32618").unwrap();
        let inverse = Transform::new("EPSG:32618", "EPSG:4326").unwrap();
        let projected = forward
            .convert(Coord3d::new(-74.006, 40.7128, 0.0))
            .unwrap();
        let Coord3d { x: lon, y: lat, .. } = inverse.convert(projected).unwrap();
        assert!((lon - (-74.006)).abs() < 1e-9);
        assert!((lat - 40.7128).abs() < 1e-9);
    }

    #[test]
    fn osgb_1936_takes_the_helmert_operation_cs2cs_takes_without_grids() {
        // cs2cs -d 9 EPSG:4277 EPSG:4326 with PROJ_DATA holding proj.db and proj.ini, which runs EPSG:1314
        let osgb = Transform::new("EPSG:4277", "EPSG:4326").unwrap();
        let Coord3d { x: lon, y: lat, .. } =
            osgb.convert(Coord3d::new(-0.1275, 51.5072, 0.0)).unwrap();
        assert!((lat - 51.507_710_348).abs() < 1e-9, "{lat}");
        assert!((lon - (-0.129_106_327)).abs() < 1e-9, "{lon}");
    }

    #[test]
    fn osgb_1936_to_etrs89_through_wgs84_matches_cs2cs_both_ways() {
        // cs2cs -d 12 with PROJ_DATA holding proj.db and proj.ini, which runs EPSG:1314 and the zero ETRS89 to WGS 84 (1)
        let to_etrs89 = Transform::new("EPSG:4277", "EPSG:4258").unwrap();
        let Coord3d { x: lon, y: lat, .. } = to_etrs89
            .convert(Coord3d::new(-0.1275, 51.5072, 0.0))
            .unwrap();
        assert!((lat - 51.507_710_349_028).abs() < 1e-10, "{lat}");
        assert!((lon - (-0.129_106_327_436)).abs() < 1e-10, "{lon}");
        let from_etrs89 = Transform::new("EPSG:4258", "EPSG:4277").unwrap();
        let Coord3d { x: lon, y: lat, .. } = from_etrs89
            .convert(Coord3d::new(-0.1275, 51.5072, 0.0))
            .unwrap();
        assert!((lat - 51.506_689_562_556).abs() < 1e-10, "{lat}");
        assert!((lon - (-0.125_893_498_175)).abs() < 1e-10, "{lon}");
    }

    #[test]
    fn itrf2014_to_itrf2008_at_an_epoch_matches_cs2cs() {
        // printf '50 10 0 2025.0\n-33.85 151.2 0 2025.0\n' | PROJ_DATA=<proj.db and proj.ini> PROJ_NETWORK=OFF cs2cs -d 12 EPSG:9000 EPSG:8999
        let t = Transform::at_epoch("EPSG:9000", "EPSG:8999", 2025.0).unwrap();
        for ((lon, lat), (expected_lon, expected_lat)) in [
            ((10.0, 50.0), (10.000_000_022_223, 49.999_999_991_995)),
            ((151.2, -33.85), (151.199_999_973_680, -33.849_999_995_629)),
        ] {
            let Coord3d {
                x: got_lon,
                y: got_lat,
                ..
            } = t.convert(Coord3d::new(lon, lat, 0.0)).unwrap();
            assert!(
                (got_lon - expected_lon).abs() < 1e-10 && (got_lat - expected_lat).abs() < 1e-10,
                "{got_lon} {got_lat}"
            );
        }
    }

    #[test]
    fn wgs72_at_an_epoch_runs_the_static_helmert_cs2cs_runs() {
        // printf '50 10 0 2025.0\n' | PROJ_DATA=<proj.db and proj.ini> PROJ_NETWORK=OFF cs2cs -d 12 EPSG:4322 EPSG:4326
        let t = Transform::at_epoch("EPSG:4322", "EPSG:4326", 2025.0).unwrap();
        let Coord3d { x: lon, y: lat, .. } = t.convert(Coord3d::new(10.0, 50.0, 0.0)).unwrap();
        assert!((lat - 50.000_027_786_608).abs() < 1e-10, "{lat}");
        assert!((lon - 10.000_153_888_889).abs() < 1e-10, "{lon}");
    }

    #[test]
    fn time_dependent_helmert_without_an_epoch_runs_at_its_central_epoch_as_cs2cs() {
        // echo "-25 135 100" | cs2cs -d 6 EPSG:4979 EPSG:4938 with PROJ 9.9.0, which runs the inverse of GDA94 to WGS 84 (G1762) (1) at its t_epoch of 2020
        let t = Transform::new("EPSG:4979", "EPSG:4938").unwrap();
        let Coord3d { x, y, z } = t.convert(Coord3d::new(135.0, -25.0, 100.0)).unwrap();
        for (got, expected) in [
            (x, -4_089_978.713_721),
            (y, 4_089_979.879_754),
            (z, -2_679_118.143_295),
        ] {
            assert!((got - expected).abs() < 1e-5, "{x} {y} {z}");
        }
    }

    #[test]
    fn deprecated_geographic_crs_takes_the_operation_of_its_datum_as_cs2cs_does() {
        // echo "45.4215 -75.6972" | cs2cs -d 12 EPSG:4326 EPSG:4140 with only proj.db in PROJ_DATA, which runs the inverse of EPSG:1946 from NAD83(CSRS)
        let t = Transform::new("EPSG:4326", "EPSG:4140").unwrap();
        let Coord3d { x: lon, y: lat, .. } =
            t.convert(Coord3d::new(-75.6972, 45.4215, 0.0)).unwrap();
        assert!((lat - 45.421_490_951_876).abs() < 1e-10, "{lat}");
        assert!((lon - (-75.697_197_823_854)).abs() < 1e-10, "{lon}");
    }

    #[test]
    fn deprecated_projected_crs_converts_as_cs2cs_does() {
        // echo "21.3069 -157.8583" | cs2cs -d 9 EPSG:4326 EPSG:3349 with only proj.db in PROJ_DATA
        let t = Transform::new("EPSG:4326", "EPSG:3349").unwrap();
        let Coord3d { x, y, .. } = t.convert(Coord3d::new(-157.8583, 21.3069, 0.0)).unwrap();
        assert!((x - (-874_781.954_500_783)).abs() < 1e-6, "{x}");
        assert!((y - 2_412_991.636_293_301).abs() < 1e-6, "{y}");
    }

    #[test]
    fn deprecated_geographic_2d_crs_with_three_axes_converts_as_cs2cs_does() {
        // echo 40 -100 10 | PROJ_DATA=<proj.db and proj.ini> PROJ_NETWORK=OFF cs2cs -d 12 EPSG:4326 EPSG:8449
        let t = Transform::new("EPSG:4326", "EPSG:8449").unwrap();
        let converted = t.convert(Coord3d::new(-100.0, 40.0, 10.0)).unwrap();
        assert!(
            (converted.x - (-99.999_991_168_992)).abs() < 1e-10
                && (converted.y - 39.999_993_182_722).abs() < 1e-10
                && (converted.z - 10.0).abs() < 1e-6,
            "{converted:?}"
        );
    }

    #[test]
    fn null_towgs84_on_grs80_matches_cs2cs() {
        // cs2cs -f %.12f +proj=longlat +datum=WGS84 +no_defs +to the target string
        let t = Transform::new(
            "+proj=longlat +datum=WGS84 +no_defs",
            "+proj=utm +zone=33 +ellps=GRS80 +towgs84=0,0,0 +units=m +no_defs",
        )
        .unwrap();
        let Coord3d { x, y, .. } = t.convert(Coord3d::new(15.0, 52.0, 0.0)).unwrap();
        assert!((x - 500_000.0).abs() < 1e-6, "{x}");
        assert!((y - 5_761_038.212_466_6).abs() < 1e-6, "{y}");
    }

    #[test]
    fn projjson_and_proj_string_inputs_read() {
        let projjson = Crs::from_wkt(UTM_18N_WKT).unwrap().to_projjson();
        let from_projjson = Transform::new(&projjson, "EPSG:4269").unwrap();
        let from_proj_string = Transform::new(
            "+proj=utm +zone=18 +datum=NAD83 +units=m +no_defs",
            "EPSG:4269",
        )
        .unwrap();
        let point = Coord3d::new(585_000.0, 4_510_000.0, 0.0);
        let a = from_projjson.convert(point).unwrap();
        let b = from_proj_string.convert(point).unwrap();
        assert!(
            (a.x - b.x).abs() < 1e-9 && (a.y - b.y).abs() < 1e-9,
            "{a:?} {b:?}"
        );
    }

    const INTERNATIONAL_ELLIPSOID_ONLY: &str = "+proj=longlat +ellps=intl +no_defs";

    #[test]
    fn a_datum_known_by_its_ellipsoid_alone_gets_the_ballpark_answer_as_cs2cs() {
        // echo 10 50 | cs2cs -d 12 +proj=longlat +ellps=intl +no_defs +to EPSG:4326 prints 50.000000000000 10.000000000000, and the same with --only-best
        let t = Transform::new(INTERNATIONAL_ELLIPSOID_ONLY, "EPSG:4326").unwrap();
        let Coord3d { x: lon, y: lat, .. } = t.convert(Coord3d::new(10.0, 50.0, 0.0)).unwrap();
        assert!((lon - 10.0).abs() < 1e-12 && (lat - 50.0).abs() < 1e-12);
        let only_best = CrsToCrsOptions {
            only_best: true,
            ..CrsToCrsOptions::default()
        };
        let t =
            Transform::with_options(INTERNATIONAL_ELLIPSOID_ONLY, "EPSG:4326", only_best).unwrap();
        let Coord3d { x: lon, y: lat, .. } = t.convert(Coord3d::new(10.0, 50.0, 0.0)).unwrap();
        assert!((lon - 10.0).abs() < 1e-12 && (lat - 50.0).abs() < 1e-12);
    }

    #[test]
    fn without_ballpark_a_datum_known_by_its_ellipsoid_alone_raises_naming_the_pair() {
        // cs2cs --no-ballpark +proj=longlat +ellps=intl +no_defs +to EPSG:4326 exits 3 with "cannot initialize transformation"
        let no_ballpark = CrsToCrsOptions {
            allow_ballpark: false,
            ..CrsToCrsOptions::default()
        };
        let error = Transform::with_options(INTERNATIONAL_ELLIPSOID_ONLY, "EPSG:4326", no_ballpark)
            .unwrap_err();
        assert!(matches!(error, Error::NoOperation { .. }), "{error}");
        assert!(error.to_string().contains("WGS 84"), "{error}");
    }

    fn assert_close_to(point: Coord3d, expected: [f64; 3], horizontal_tolerance: f64) {
        assert!(
            (point.x - expected[0]).abs() < horizontal_tolerance
                && (point.y - expected[1]).abs() < horizontal_tolerance
                && (point.z - expected[2]).abs() < 1e-6,
            "{point:?} is not {expected:?}"
        );
    }

    #[test]
    fn a_2d_source_and_target_pass_the_height_through_as_cs2cs() {
        // echo 51.5072 -0.1275 100 | PROJ_DATA=<proj.db and proj.ini> PROJ_NETWORK=OFF cs2cs -d 12 EPSG:4277 EPSG:4326
        let t = Transform::new("EPSG:4277", "EPSG:4326").unwrap();
        assert_close_to(
            t.convert(Coord3d::new(-0.1275, 51.5072, 100.0)).unwrap(),
            [-0.129_106_299_460, 51.507_710_339_027, 100.0],
            1e-10,
        );
    }

    #[test]
    fn las_heights_in_wgs84_3d_reach_a_utm_zone_as_cs2cs() {
        // echo 51.05 3.72 45.5 | PROJ_DATA=<proj.db and proj.ini> PROJ_NETWORK=OFF cs2cs -d 12 EPSG:4979 EPSG:32631
        let t = Transform::new("EPSG:4979", "EPSG:32631").unwrap();
        assert_close_to(
            t.convert(Coord3d::new(3.72, 51.05, 45.5)).unwrap(),
            [550_467.514_243_124_9, 5_655_631.711_398_396, 45.5],
            1e-6,
        );
    }

    #[test]
    fn dutch_compound_without_grids_keeps_the_height_as_cs2cs() {
        // echo 52.155 5.387 50 | PROJ_DATA=<proj.db and proj.ini> PROJ_NETWORK=OFF cs2cs -d 12 EPSG:4979 EPSG:7415
        let t = Transform::new("EPSG:4979", "EPSG:7415").unwrap();
        assert_close_to(
            t.convert(Coord3d::new(5.387, 52.155, 50.0)).unwrap(),
            [154_986.073_151_309_42, 462_980.829_371_939_4, 50.0],
            1e-6,
        );
    }

    #[test]
    fn wgs84_3d_to_geocentric_matches_cs2cs() {
        // echo 52.155 5.387 50 | PROJ_DATA=<proj.db and proj.ini> PROJ_NETWORK=OFF cs2cs -d 12 EPSG:4979 EPSG:4978
        let t = Transform::new("EPSG:4979", "EPSG:4978").unwrap();
        assert_close_to(
            t.convert(Coord3d::new(5.387, 52.155, 50.0)).unwrap(),
            [
                3_904_066.617_404_649,
                368_149.249_541_406_17,
                5_013_442.542_134_495,
            ],
            1e-6,
        );
    }

    #[test]
    fn a_vertical_offset_between_vertical_crss_changes_only_the_height_as_cs2cs() {
        // echo 3.0501 -0.6432 10 | PROJ_DATA=<proj.db and proj.ini> PROJ_NETWORK=OFF cs2cs -d 12 EPSG:4440 EPSG:5759 prints 3.0501 -0.6432 10.34 for 174.76 -36.85 in radians
        let t = Transform::new("EPSG:4440", "EPSG:5759").unwrap();
        assert_close_to(
            t.convert(Coord3d::new(174.76, -36.85, 10.0)).unwrap(),
            [174.76, -36.85, 10.34],
            1e-12,
        );
    }

    #[test]
    fn a_geocentric_proj_string_reaches_wgs84_3d_as_cs2cs() {
        // echo 3904066.617404649034 368149.249541406170 5013442.542134495452 | PROJ_DATA=<proj.db and proj.ini> PROJ_NETWORK=OFF cs2cs -d 12 +proj=geocent +datum=WGS84 +to EPSG:4979
        let t = Transform::new("+proj=geocent +datum=WGS84", "EPSG:4979").unwrap();
        assert_close_to(
            t.convert(Coord3d::new(
                3_904_066.617_404_649,
                368_149.249_541_406_17,
                5_013_442.542_134_495,
            ))
            .unwrap(),
            [5.387, 52.155, 49.999_999_998_137],
            1e-10,
        );
    }

    #[test]
    fn an_engineering_crs_to_wgs84_raises_as_cs2cs_fails() {
        // echo 100 200 0 | PROJ_DATA=<proj.db and proj.ini> PROJ_NETWORK=OFF cs2cs EPSG:5800 EPSG:4326 exits 3 with "cannot initialize transformation"
        let error = Transform::new("EPSG:5800", "EPSG:4326").unwrap_err();
        assert!(matches!(error, Error::NoOperation { .. }), "{error}");
    }

    #[test]
    fn unknown_codes_and_specs_raise() {
        assert!(Transform::new("EPSG:4326", "EPSG:99999").is_err());
        assert!(Transform::new("not_a_crs", "EPSG:4326").is_err());
        assert!(Transform::new("PROJCS[\"broken\"", "EPSG:4326").is_err());
    }

    #[test]
    fn a_grid_list_reports_every_unregistered_name_as_missing() {
        let missing = missing_grids(
            "+proj=longlat +ellps=clrk66 +nadgrids=@projicio-unit-a.gsb,@projicio-unit-b.gsb",
        )
        .unwrap();
        assert_eq!(missing, ["projicio-unit-a.gsb", "projicio-unit-b.gsb"]);
        assert!(missing_grids("EPSG:32618").unwrap().is_empty());
    }

    #[test]
    fn missing_grids_at_lists_the_grids_of_operations_whose_area_holds_a_point() {
        // projinfo -s EPSG:4608 -t EPSG:4326 --spatial-test intersects --grid-check known_available lists ca_nrc_MAY76V20.tif for --bbox -79.4,43.6,-79.3,43.7 and only the ballpark operation for --bbox -123.2,49.2,-123.1,49.3
        let toronto = Coord3d::new(-79.38, 43.65, 0.0);
        let vancouver = Coord3d::new(-123.12, 49.28, 0.0);
        assert_eq!(
            missing_grids_at("EPSG:4608", &[toronto]).unwrap(),
            ["ca_nrc_MAY76V20.tif", "MAY76V20.gsb"]
        );
        assert!(
            missing_grids_at("EPSG:4608", &[vancouver])
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            missing_grids_at("EPSG:4608", &[vancouver, toronto]).unwrap(),
            ["ca_nrc_MAY76V20.tif", "MAY76V20.gsb"]
        );
        // echo 43.65 -79.38 | cs2cs EPSG:4608 EPSG:2029, NAD27(76) / UTM zone 17N, prints 630647.726 4834059.575
        assert_eq!(
            missing_grids_at(
                "EPSG:2029",
                &[Coord3d::new(630_647.726, 4_834_059.575, 0.0)]
            )
            .unwrap(),
            ["ca_nrc_MAY76V20.tif", "MAY76V20.gsb"]
        );
    }

    #[test]
    fn missing_grids_at_keeps_the_order_of_missing_grids() {
        // projinfo -s EPSG:4267 -t EPSG:4326 --spatial-test intersects --grid-check known_available lists us_noaa_conus.tif and us_noaa_okhpgn.tif for --bbox -99.5001,34.9999,-99.4999,35.0001, and us_noaa_conus.tif, us_noaa_nyhpgn.tif and ca_nrc_ntv2_0.tif for --bbox -79.3801,43.6499,-79.3799,43.6501
        let cases = [
            (
                Coord3d::new(-99.5, 35.0, 0.0),
                vec![
                    "us_noaa_conus.tif",
                    "conus",
                    "us_noaa_okhpgn.tif",
                    "okhpgn.gsb",
                ],
            ),
            (
                Coord3d::new(-79.38, 43.65, 0.0),
                vec![
                    "us_noaa_conus.tif",
                    "conus",
                    "us_noaa_nyhpgn.tif",
                    "nyhpgn.gsb",
                    "ca_nrc_ntv2_0.tif",
                    "ntv2_0.gsb",
                ],
            ),
        ];
        let everywhere = missing_grids("EPSG:4267").unwrap();
        for (point, names) in cases {
            let expected: Vec<&String> = everywhere
                .iter()
                .filter(|name| names.contains(&name.as_str()))
                .collect();
            assert_eq!(expected.len(), names.len(), "{names:?} in {everywhere:?}");
            let at_point = missing_grids_at("EPSG:4267", &[point]).unwrap();
            assert_eq!(at_point.iter().collect::<Vec<_>>(), expected, "{point:?}");
        }
    }
}
