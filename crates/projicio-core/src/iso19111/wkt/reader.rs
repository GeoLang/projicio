// adapted from PROJ src/iso19111/io.cpp WKTParser (MIT), see LICENSES/PROJ-MIT.txt

use std::collections::BTreeMap;
use std::f64::consts::PI;
use std::sync::Arc;

use super::WKT1_ELLIPSOIDAL;
use super::database::{
    geodetic_datum_aliases, geodetic_datums_named, geographic_crs_coordinate_system,
    is_known_datum_name, official_name_from_esri_alias, registered_geodetic_datum,
    registered_geographic_crs_with_axes, registered_projected_crs,
};
use super::mappings::{EsriMethodMapping, MethodMapping};
use super::methods::{
    METHOD_EQUIDISTANT_CYLINDRICAL, METHOD_EQUIDISTANT_CYLINDRICAL_SPHERICAL,
    METHOD_HOTINE_OBLIQUE_MERCATOR_VARIANT_A, METHOD_HOTINE_OBLIQUE_MERCATOR_VARIANT_B,
    METHOD_KROVAK, METHOD_KROVAK_NORTH_ORIENTED, METHOD_LAMBERT_AZIMUTHAL_EQUAL_AREA,
    METHOD_LAMBERT_AZIMUTHAL_EQUAL_AREA_SPHERICAL, METHOD_LAMBERT_CONIC_CONFORMAL_1SP,
    METHOD_LAMBERT_CONIC_CONFORMAL_2SP, METHOD_LAMBERT_CONIC_CONFORMAL_2SP_MICHIGAN,
    METHOD_LAMBERT_CYLINDRICAL_EQUAL_AREA, METHOD_LAMBERT_CYLINDRICAL_EQUAL_AREA_SPHERICAL,
    METHOD_MERCATOR_VARIANT_B, METHOD_POLAR_STEREOGRAPHIC_VARIANT_A,
    METHOD_POLAR_STEREOGRAPHIC_VARIANT_B, METHOD_POPULAR_VISUALISATION_PSEUDO_MERCATOR,
    METHOD_POSITION_VECTOR_GEOCENTRIC, METHOD_POSITION_VECTOR_GEOGRAPHIC_2D,
    METHOD_POSITION_VECTOR_GEOGRAPHIC_3D, METHOD_TRANSVERSE_MERCATOR,
    METHOD_TRANSVERSE_MERCATOR_SOUTH_ORIENTATED, PARAMETER_ANGLE_RECTIFIED_TO_SKEW_GRID,
    PARAMETER_AZIMUTH_PROJECTION_CENTRE, PARAMETER_FALSE_EASTING, PARAMETER_FALSE_NORTHING,
    PARAMETER_LATITUDE_1ST_STD_PARALLEL, PARAMETER_LATITUDE_OF_NATURAL_ORIGIN,
    PARAMETER_LATITUDE_STD_PARALLEL, PARAMETER_LONGITUDE_OF_NATURAL_ORIGIN,
    PARAMETER_SCALE_DIFFERENCE, PARAMETER_SCALE_FACTOR_AT_NATURAL_ORIGIN,
    PARAMETER_X_AXIS_ROTATION, PARAMETER_X_AXIS_TRANSLATION, PARAMETER_Y_AXIS_ROTATION,
    PARAMETER_Y_AXIS_TRANSLATION, PARAMETER_Z_AXIS_ROTATION, PARAMETER_Z_AXIS_TRANSLATION,
    are_equivalent_parameters, esri_mappings_from_esri_name, mapping_by_code, mapping_by_wkt2_name,
    mapping_from_wkt1, method_epsg_code, method_name_of_code, parameter_mapping_from_wkt1,
    parameter_name_of_code, parameter_value_by_name_or_code, parameter_value_in_unit,
};
use super::node::{WktNode, as_double, parse_error, strip_quotes};
use super::other_method::conversion_from_method_code;
use super::writer::demoted_geographic_crs;
use crate::Error;
use crate::iso19111::authority_factory::{
    create_coordinate_reference_system, create_coordinate_reference_system_of,
    create_datum_ensemble, create_vertical_datum_ensemble, crs_code,
};
use crate::iso19111::common::{Measure, ObjectDomain, UnitOfMeasure, UnitType, leading_integer};
use crate::iso19111::coordinate_system::{
    AffineCs, AxisDirection, CartesianCs, CoordinateSystem, CoordinateSystemAxis, EllipsoidalCs,
    GeodeticCs, Meridian, OrdinalCs, ParametricCs, RangeMeaning, SphericalCs, TemporalCs,
    TemporalCsType, VerticalCs,
};
use crate::iso19111::crs::{
    BoundCrs, CompoundCrs, Criterion, Crs, DerivedGeodeticCrs, DerivedGeographicCrs,
    DerivedProjectedCrs, DerivedSingleBaseCrs, DerivedSingleCrs, DerivedVerticalCrs,
    EngineeringCrs, GeodeticBaseCrs, GeodeticCrs, GeographicCrs, GeoidModel, ProjectedCrs,
    SingleCrs, VerticalCrs, Wkt1CompoundForm,
};
use crate::iso19111::datum::{
    DatumEnsemble, DynamicFrame, EARTH, Ellipsoid, EllipsoidShape, EngineeringDatum, GeodeticDatum,
    GeodeticReferenceFrame, PROLEPTIC_GREGORIAN_CALENDAR, ParametricDatum, PrimeMeridian,
    TemporalDatum, UNKNOWN_ENGINEERING_DATUM, VerticalDatum, VerticalReferenceFrame,
    WKT1_GEOID_MODEL_DERIVED, ensemble_name_to_non_ensemble_name, guess_body_name,
};
use crate::iso19111::identify::{
    EPSG_NAME_SEARCH, NameTable, objects_named, registered_ensemble_code_named,
};
use crate::iso19111::metadata::{
    EPSG, Extent, GeographicBoundingBox, Identifier, TemporalExtent, VerticalExtent,
    is_equivalent_name, versioned_authority_name,
};
use crate::iso19111::method_and_parameter_codes::{
    HEIGHT_TO_GEOGRAPHIC_3D, METHOD_COORDINATE_FRAME_FULL_MATRIX_GEOCENTRIC,
    METHOD_COORDINATE_FRAME_GEOCENTRIC, METHOD_GEOCENTRIC_TRANSLATION_GEOCENTRIC,
    METHOD_GEOCENTRIC_TRANSLATION_GEOGRAPHIC_2D, METHOD_GEOCENTRIC_TRANSLATION_GEOGRAPHIC_3D,
    METHOD_NTV2, METHOD_TIME_DEPENDENT_COORDINATE_FRAME_GEOCENTRIC,
    METHOD_TIME_DEPENDENT_POSITION_VECTOR_GEOCENTRIC, PARAMETER_LATITUDE_LONGITUDE_DIFFERENCE_FILE,
};
use crate::iso19111::operation::{
    Conversion, METHOD_COORDINATE_FRAME_GEOGRAPHIC_2D, OperationMethod, OperationParameter,
    OperationParameterValue, PARAMETER_EPSG_CODE_FOR_HORIZONTAL_CRS,
    PARAMETER_EPSG_CODE_FOR_INTERPOLATION_CRS, ParameterValue, Transformation,
};
use crate::iso19111::projjson::bound_crs_transformation_source;
use crate::iso19111::remarks_with_proj_string_extension;
use crate::operation_factory::promote_to_3d;
use crate::registry::{self, OperationKind};

// io.cpp MAX_PROPERTY_SIZE, the number of property maps one WKT may build
const MAX_PROPERTY_COUNT: usize = 1024;

fn unsupported(kind: &str) -> Error {
    Error::UnsupportedCrs(kind.to_string())
}

fn not_enough_children(node_name: &str) -> Error {
    parse_error(format!("not enough children in {node_name} node"))
}

fn is_keyword(name: &str, keywords: &[&str]) -> bool {
    keywords
        .iter()
        .any(|keyword| name.eq_ignore_ascii_case(keyword))
}

pub(in crate::iso19111) fn starts_with_ignoring_case(text: &str, prefix: &str) -> bool {
    text.get(..prefix.len())
        .is_some_and(|start| start.eq_ignore_ascii_case(prefix))
}

fn contains_ignoring_case(text: &str, needle: &str) -> bool {
    text.to_ascii_lowercase()
        .contains(&needle.to_ascii_lowercase())
}

pub(in crate::iso19111) fn epsg_identifier(code: i32) -> Identifier {
    Identifier::new(EPSG, &code.to_string())
}

pub(in crate::iso19111) fn grad() -> UnitOfMeasure {
    UnitOfMeasure {
        name: "grad".to_string(),
        conversion_to_si: PI / 200.0,
        unit_type: UnitType::Angular,
        code_space: EPSG.to_string(),
        code: "9105".to_string(),
    }
}

fn unknown_unit(unit_type: UnitType) -> UnitOfMeasure {
    UnitOfMeasure {
        name: "unknown".to_string(),
        unit_type,
        ..UnitOfMeasure::none()
    }
}

pub(in crate::iso19111) fn axis(
    name: &str,
    abbreviation: &str,
    direction: AxisDirection,
    unit: &UnitOfMeasure,
) -> CoordinateSystemAxis {
    CoordinateSystemAxis {
        name: name.to_string(),
        identifiers: Vec::new(),
        abbreviation: abbreviation.to_string(),
        direction,
        unit: unit.clone(),
        minimum_value: None,
        maximum_value: None,
        range_meaning: None,
        meridian: None,
    }
}

pub(in crate::iso19111) fn with_meridian(
    mut axis: CoordinateSystemAxis,
    longitude_degrees: f64,
) -> CoordinateSystemAxis {
    axis.meridian = Some(Meridian {
        longitude: Measure::new(longitude_degrees, UnitOfMeasure::degree()),
    });
    axis
}

pub(in crate::iso19111) fn easting_northing(unit: &UnitOfMeasure) -> CartesianCs {
    // CartesianCS::createEastingNorthing
    CartesianCs {
        identifiers: Vec::new(),
        axes: vec![
            axis("Easting", "E", AxisDirection::East, unit),
            axis("Northing", "N", AxisDirection::North, unit),
        ],
    }
}

pub(in crate::iso19111) fn geocentric(unit: &UnitOfMeasure) -> CartesianCs {
    // CartesianCS::createGeocentric
    CartesianCs {
        identifiers: Vec::new(),
        axes: vec![
            axis("Geocentric X", "X", AxisDirection::GeocentricX, unit),
            axis("Geocentric Y", "Y", AxisDirection::GeocentricY, unit),
            axis("Geocentric Z", "Z", AxisDirection::GeocentricZ, unit),
        ],
    }
}

pub(in crate::iso19111) fn wgs84_datum() -> GeodeticReferenceFrame {
    // GeodeticReferenceFrame::EPSG_6326
    GeodeticReferenceFrame {
        name: "World Geodetic System 1984".to_string(),
        identifiers: vec![epsg_identifier(6326)],
        remarks: String::new(),
        domains: Vec::new(),
        anchor: None,
        anchor_epoch: None,
        ellipsoid: Ellipsoid {
            name: "WGS 84".to_string(),
            identifiers: vec![epsg_identifier(7030)],
            semi_major_axis: Measure::new(6378137.0, UnitOfMeasure::metre()),
            shape: EllipsoidShape::InverseFlattening(298.257223563),
            celestial_body: EARTH.to_string(),
        },
        prime_meridian: PrimeMeridian::greenwich(),
        dynamic: None,
    }
}

pub(in crate::iso19111) fn wgs84_geographic_crs() -> GeographicCrs {
    // GeographicCRS::EPSG_4326
    GeographicCrs {
        name: "WGS 84".to_string(),
        identifiers: vec![epsg_identifier(4326)],
        remarks: String::new(),
        domains: Vec::new(),
        deprecated: false,
        datum: GeodeticDatum::ReferenceFrame(Arc::new(wgs84_datum())),
        coordinate_system: EllipsoidalCs::latitude_longitude(&UnitOfMeasure::degree()),
        coordinate_system_is_implicit: false,
        wkt1_compound_form: None,
    }
}

pub(in crate::iso19111) fn wgs84_geographic_3d_crs() -> GeographicCrs {
    // GeographicCRS::EPSG_4979
    GeographicCrs {
        identifiers: vec![epsg_identifier(4979)],
        coordinate_system: EllipsoidalCs::latitude_longitude_ellipsoidal_height(
            &UnitOfMeasure::degree(),
            &UnitOfMeasure::metre(),
        ),
        ..wgs84_geographic_crs()
    }
}

fn wgs84_geocentric_crs() -> GeodeticCrs {
    // GeodeticCRS::EPSG_4978
    GeodeticCrs {
        name: "WGS 84".to_string(),
        identifiers: vec![epsg_identifier(4978)],
        remarks: String::new(),
        domains: Vec::new(),
        deprecated: false,
        datum: GeodeticDatum::ReferenceFrame(Arc::new(wgs84_datum())),
        coordinate_system: GeodeticCs::Cartesian(geocentric(&UnitOfMeasure::metre())),
    }
}

pub(in crate::iso19111) fn epsg_parameter(
    code: i32,
    value: ParameterValue,
) -> OperationParameterValue {
    OperationParameterValue {
        parameter: OperationParameter {
            name: parameter_name_of_code(code).to_string(),
            identifiers: vec![epsg_identifier(code)],
        },
        value,
    }
}

fn epsg_method(code: i32) -> OperationMethod {
    OperationMethod {
        name: method_name_of_code(code).to_string(),
        approximate_transverse_mercator: false,
        identifiers: vec![epsg_identifier(code)],
    }
}

fn is_dialect_wkt1_esri(text: &str) -> bool {
    // WKTParser::guessDialect answering WKT1_ESRI
    let wkt = text.trim_start_matches([' ', '\t', '\r', '\n']);
    if starts_with_ignoring_case(wkt, "VERTCS") {
        return true;
    }
    let wkt1_keyword = [
        "GEOCCS", "GEOGCS", "COMPD_CS", "PROJCS", "VERT_CS", "LOCAL_CS",
    ]
    .iter()
    .any(|keyword| starts_with_ignoring_case(wkt, keyword));
    if !wkt1_keyword {
        return false;
    }
    let looks_esri = contains_ignoring_case(wkt, "GEOGCS[\"GCS_")
        || (!starts_with_ignoring_case(wkt, "LOCAL_CS")
            && !contains_ignoring_case(wkt, "AXIS[")
            && !contains_ignoring_case(wkt, "AUTHORITY["));
    looks_esri && !contains_ignoring_case(wkt, "PARAMETER[\"rectified_grid_angle")
}

fn promoted_remarks(identifiers: &[Identifier], remarks: &str) -> String {
    // the remarks of CRS::promoteTo3D's createProperties
    match (identifiers, remarks) {
        ([identifier], "") => format!(
            "Promoted to 3D from {}:{}",
            identifier.code_space, identifier.code
        ),
        ([identifier], remarks) => format!(
            "Promoted to 3D from {}:{}. {remarks}",
            identifier.code_space, identifier.code
        ),
        (_, remarks) => remarks.to_string(),
    }
}

fn promoted_domains(domains: &[ObjectDomain]) -> Vec<ObjectDomain> {
    // CRS::promoteTo3D keeps the extent of each domain and drops its scope
    domains
        .iter()
        .filter_map(|domain| {
            let extent = domain.domain_of_validity.clone()?;
            Some(ObjectDomain {
                scope: None,
                domain_of_validity: Some(extent),
            })
        })
        .collect()
}

fn promoted_geographic_crs(
    crs: GeographicCrs,
    name: String,
    vertical_axis: CoordinateSystemAxis,
) -> GeographicCrs {
    // CRS::promoteTo3D of a GeographicCRS
    if crs.coordinate_system.axes.len() != 2 {
        return crs;
    }
    let mut axes = crs.coordinate_system.axes.clone();
    axes.push(vertical_axis);
    if crs.identifiers.len() == 1 {
        if let Some(registered) = registered_geographic_crs_with_axes(&crs, &axes) {
            return registered;
        }
    }
    GeographicCrs {
        name,
        identifiers: Vec::new(),
        remarks: promoted_remarks(&crs.identifiers, &crs.remarks),
        domains: promoted_domains(&crs.domains),
        deprecated: false,
        datum: crs.datum,
        coordinate_system: EllipsoidalCs {
            identifiers: Vec::new(),
            axes,
        },
        coordinate_system_is_implicit: false,
        wkt1_compound_form: None,
    }
}

fn promoted_projected_crs(
    crs: ProjectedCrs,
    name: String,
    vertical_axis: CoordinateSystemAxis,
) -> Result<ProjectedCrs, Error> {
    // CRS::promoteTo3D of a ProjectedCRS, whose base CRS takes an ellipsoidal height in metres
    if crs.coordinate_system.axes.len() != 2 {
        return Ok(crs);
    }
    let first_unit = &crs.coordinate_system.axes[0].unit;
    let mixed_units = crs.coordinate_system.axes[1..]
        .iter()
        .chain([&vertical_axis])
        .any(|axis| !axis.unit.has_same_name(first_unit));
    if mixed_units {
        // proj 9.9.0's CartesianCS::create refuses axes whose unit names differ
        return Err(parse_error(
            "All axis of a CartesianCS must have the same unit",
        ));
    }
    let remarks = promoted_remarks(&crs.identifiers, &crs.remarks);
    let domains = promoted_domains(&crs.domains);
    let base_height = axis(
        "Ellipsoidal height",
        "h",
        AxisDirection::Up,
        &UnitOfMeasure::metre(),
    );
    // CRS::promoteTo3D returns a GeodeticCRS other than geographic unchanged
    let base_crs = match *crs.base_crs {
        GeodeticBaseCrs::Geographic(base) => {
            let base_name = base.name.clone();
            GeodeticBaseCrs::Geographic(promoted_geographic_crs(base, base_name, base_height))
        }
        base @ GeodeticBaseCrs::Geodetic(_) => base,
    };
    let mut axes = crs.coordinate_system.axes;
    axes.push(vertical_axis);
    Ok(ProjectedCrs {
        name,
        identifiers: Vec::new(),
        remarks,
        domains,
        deprecated: false,
        base_crs: Box::new(base_crs),
        conversion: crs.conversion,
        coordinate_system: CartesianCs {
            identifiers: Vec::new(),
            axes,
        },
        coordinate_system_is_implicit: false,
        wkt1_compound_form: None,
    })
}

impl Crs {
    pub fn from_wkt(text: &str) -> Result<Self, Error> {
        read_wkt(text, true)
    }

    pub(crate) fn from_wkt_keeping_identifiers(text: &str) -> Result<Self, Error> {
        // proj_create_from_wkt with UNSET_IDENTIFIERS_IF_INCOMPATIBLE_DEF=NO, which gdal passes when it reads back its node tree
        read_wkt(text, false)
    }
}

fn read_wkt(text: &str, unset_identifiers_if_incompatible_definition: bool) -> Result<Crs, Error> {
    let (root, index_end) = WktNode::parse_prefix(text)?;
    let maybe_esri_style = is_dialect_wkt1_esri(text);
    let mut parser = Parser {
        esri_style: false,
        maybe_esri_style,
        unset_identifiers_if_incompatible_definition,
        towgs84_parameters: Vec::new(),
        datum_proj4_grids: None,
        property_count: 0,
        compound_geographic_crs: None,
    };
    if maybe_esri_style && text.contains("PARAMETER[\"X_Scale\",") {
        parser.esri_style = true;
        parser.maybe_esri_style = false;
    }
    if is_keyword(&root.value, &["GEOGCS", "PROJCS"]) {
        // ESRI writes a compound CRS as PROJCS[...],VERTCS[...]
        let rest = text[index_end..].trim_start();
        if let Some(after_comma) = rest.strip_prefix(',') {
            let vertical_text = after_comma.trim_start();
            if starts_with_ignoring_case(vertical_text, "VERTCS") {
                let horizontal = parser.build_crs(&root)?;
                let (vertical_node, _) = WktNode::parse_prefix(vertical_text)?;
                let vertical = parser.build_vertical_or_bound_crs(&vertical_node)?;
                return create_compound_crs_lax_named_by_components(vec![horizontal, vertical]);
            }
        }
    }
    parser.build_crs(&root)
}

struct Properties {
    name: String,
    identifiers: Vec<Identifier>,
    remarks: String,
    domains: Vec<ObjectDomain>,
    deprecated: bool,
    operation_version: Option<String>,
}

impl Properties {
    fn without_usage(self, keyword: &str) -> Result<(String, Vec<Identifier>), Error> {
        if !self.remarks.is_empty() || !self.domains.is_empty() {
            return Err(parse_error(format!(
                "REMARK and USAGE on {keyword} are not supported"
            )));
        }
        Ok((self.name, self.identifiers))
    }
}

struct SingleCrsGrammar<Datum, Cs> {
    base_keyword: &'static str,
    datum_keywords: [&'static str; 2],
    build_datum: fn(&mut Parser, &WktNode) -> Result<Datum, Error>,
    coordinate_system_of_type: fn(CoordinateSystem) -> Result<Cs, Error>,
}

const ENGINEERING_CRS: SingleCrsGrammar<EngineeringDatum, CoordinateSystem> = SingleCrsGrammar {
    base_keyword: "BASEENGCRS",
    datum_keywords: ["EDATUM", "ENGINEERINGDATUM"],
    build_datum: Parser::build_engineering_datum,
    coordinate_system_of_type: Ok,
};

const TEMPORAL_CRS: SingleCrsGrammar<TemporalDatum, TemporalCs> = SingleCrsGrammar {
    base_keyword: "BASETIMECRS",
    datum_keywords: ["TDATUM", "TIMEDATUM"],
    build_datum: Parser::build_temporal_datum,
    coordinate_system_of_type: |coordinate_system| {
        coordinate_system
            .into_temporal()
            .ok_or_else(|| parse_error("CS node is not of type temporal"))
    },
};

const PARAMETRIC_CRS: SingleCrsGrammar<ParametricDatum, ParametricCs> = SingleCrsGrammar {
    base_keyword: "BASEPARAMCRS",
    datum_keywords: ["PDATUM", "PARAMETRICDATUM"],
    build_datum: Parser::build_parametric_datum,
    coordinate_system_of_type: |coordinate_system| {
        coordinate_system
            .into_parametric()
            .ok_or_else(|| parse_error("CS node is not of type parametric"))
    },
};

struct Parser {
    esri_style: bool,
    maybe_esri_style: bool,
    unset_identifiers_if_incompatible_definition: bool,
    towgs84_parameters: Vec<f64>,
    datum_proj4_grids: Option<String>,
    property_count: usize,
    compound_geographic_crs: Option<Crs>,
}

impl Parser {
    fn build_crs(&mut self, node: &WktNode) -> Result<Crs, Error> {
        self.build_crs_if_keyword(node)?
            .ok_or_else(|| parse_error(format!("{} is not a CRS", node.value)))
    }

    fn build_crs_if_keyword(&mut self, node: &WktNode) -> Result<Option<Crs>, Error> {
        // WKTParser::Private::buildCRS, which gives no CRS for a node of another kind
        let name = node.value.as_str();
        if is_keyword(
            name,
            &[
                "GEODCRS",
                "GEODETICCRS",
                "GEOGCRS",
                "GEOGRAPHICCRS",
                "GEOGCS",
                "GEOCCS",
            ],
        ) {
            let crs = match node.look_for_child(&["BASEGEOGCRS", "BASEGEODCRS"]) {
                Some(base_node) => self.build_derived_geodetic_crs(node, base_node)?,
                None => Crs::from(self.build_geodetic_crs(node)?),
            };
            return self.apply_horizontal_bound_crs_parameters(crs).map(Some);
        }
        if is_keyword(name, &["PROJCS", "PROJCRS", "PROJECTEDCRS"]) {
            // io.cpp reads the DerivedGeographicCRS of this PROJ string in place of the projected CRS
            let rotated_geographic = extension_proj4(node).filter(|proj_string| {
                ["longlat", "lonlat", "latlong", "latlon"]
                    .iter()
                    .any(|geographic| {
                        proj_string.starts_with(&format!("+proj=ob_tran +o_proj={geographic}"))
                    })
            });
            let rotated_geographic = match rotated_geographic {
                Some(proj_string) => crs_of_extension_proj4(&proj_string)?,
                None => None,
            };
            let crs = match rotated_geographic {
                Some(crs) => crs,
                None => Crs::Projected(self.build_projected_crs(node)?),
            };
            return self.apply_horizontal_bound_crs_parameters(crs).map(Some);
        }
        if is_keyword(name, &["VERT_CS", "VERTCS", "VERTCRS", "VERTICALCRS"]) {
            if let Some(base_node) = node.look_for_child(&["BASEVERTCRS"]) {
                return Ok(Some(Crs::DerivedVertical(
                    self.build_derived_vertical_crs(node, base_node)?,
                )));
            }
            return self.build_vertical_or_bound_crs(node).map(Some);
        }
        if is_keyword(name, &["COMPD_CS", "COMPOUNDCRS"]) {
            return self.build_compound_crs(node).map(Some);
        }
        if is_keyword(name, &["BOUNDCRS"]) {
            return Ok(Some(Crs::Bound(self.build_bound_crs(node)?)));
        }
        if is_keyword(name, &["TIMECRS"]) {
            return Ok(Some(
                match node.look_for_child(&[TEMPORAL_CRS.base_keyword]) {
                    Some(base_node) => Crs::DerivedTemporal(self.build_derived_single_crs(
                        node,
                        base_node,
                        &TEMPORAL_CRS,
                    )?),
                    None => Crs::Temporal(self.build_single_crs(node, &TEMPORAL_CRS)?),
                },
            ));
        }
        if is_keyword(name, &["DERIVEDPROJCRS"]) {
            return Ok(Some(Crs::DerivedProjected(
                self.build_derived_projected_crs(node)?,
            )));
        }
        if is_keyword(name, &["ENGCRS", "ENGINEERINGCRS"]) {
            return Ok(Some(
                match node.look_for_child(&[ENGINEERING_CRS.base_keyword]) {
                    Some(base_node) => Crs::DerivedEngineering(self.build_derived_single_crs(
                        node,
                        base_node,
                        &ENGINEERING_CRS,
                    )?),
                    None => Crs::Engineering(self.build_single_crs(node, &ENGINEERING_CRS)?),
                },
            ));
        }
        if is_keyword(name, &["LOCAL_CS"]) {
            return Ok(Some(Crs::Engineering(
                self.build_engineering_crs_from_local_cs(node)?,
            )));
        }
        if is_keyword(name, &["PARAMETRICCRS"]) {
            return Ok(Some(
                match node.look_for_child(&[PARAMETRIC_CRS.base_keyword]) {
                    Some(base_node) => Crs::DerivedParametric(self.build_derived_single_crs(
                        node,
                        base_node,
                        &PARAMETRIC_CRS,
                    )?),
                    None => Crs::Parametric(self.build_single_crs(node, &PARAMETRIC_CRS)?),
                },
            ));
        }
        Ok(None)
    }

    fn apply_horizontal_bound_crs_parameters(&mut self, crs: Crs) -> Result<Crs, Error> {
        if !self.towgs84_parameters.is_empty() {
            let parameters = std::mem::take(&mut self.towgs84_parameters);
            return bound_crs_from_towgs84(crs, &parameters).map(Crs::Bound);
        }
        if let Some(filename) = self.datum_proj4_grids.take() {
            return bound_crs_from_nadgrids(crs, filename).map(Crs::Bound);
        }
        Ok(crs)
    }

    fn build_vertical_reference_frame(
        &mut self,
        node: &WktNode,
        dynamic_node: Option<&WktNode>,
    ) -> Result<VerticalReferenceFrame, Error> {
        // WKTParser::Private::buildVerticalReferenceFrame
        let mut properties = self.build_properties(node, true)?;
        let anchor = anchor_of(node);
        if let Some(dynamic_node) = dynamic_node {
            return Ok(VerticalReferenceFrame {
                name: properties.name,
                identifiers: properties.identifiers,
                remarks: properties.remarks,
                domains: properties.domains,
                anchor,
                anchor_epoch: None,
                dynamic: Some(parse_dynamic(dynamic_node)?),
                wkt1_datum_type: WKT1_GEOID_MODEL_DERIVED.to_string(),
            });
        }
        if let (true, Some(first)) = (self.esri_style, node.children.first()) {
            if let Some(official) =
                official_name_from_esri_alias(strip_quotes(&first.value), "vertical_datum")
            {
                properties.name = official.name.to_string();
            }
        }
        // a WKT1 VERT_DATUM has a datum type after its name
        let wkt1_datum_type = match node.children.get(1) {
            Some(datum_type) if node.value.eq_ignore_ascii_case("VERT_DATUM") => {
                datum_type.value.clone()
            }
            _ => WKT1_GEOID_MODEL_DERIVED.to_string(),
        };
        Ok(VerticalReferenceFrame {
            name: properties.name,
            identifiers: properties.identifiers,
            remarks: properties.remarks,
            domains: properties.domains,
            anchor,
            anchor_epoch: anchor_epoch_of(node)?,
            dynamic: None,
            wkt1_datum_type,
        })
    }

    fn build_ensemble<Member>(
        &mut self,
        node: &WktNode,
        mut build_member: impl FnMut(&mut Self, Properties) -> Result<Member, Error>,
        registered_members: impl Fn(u32) -> Result<Vec<Member>, Error>,
    ) -> Result<DatumEnsemble<Member>, Error> {
        // WKTParser::Private::buildDatumEnsemble, with the REMARK and USAGE of each member read into it
        let (name, identifiers) = self
            .build_properties(node, true)?
            .without_usage(&node.value)?;
        let mut members = Vec::new();
        for child in &node.children {
            if !child.value.eq_ignore_ascii_case("MEMBER") {
                continue;
            }
            if child.children.is_empty() {
                return Err(parse_error("Invalid MEMBER node"));
            }
            let properties = self.build_properties(child, true)?;
            members.push(build_member(self, properties)?);
        }
        if members.is_empty() {
            let searched_name = strip_quotes(&node.children[0].value);
            let code = registered_ensemble_code_named(searched_name).ok_or_else(|| {
                parse_error(format!(
                    "No entry for datum ensemble '{searched_name}' in database, and no explicit member specified"
                ))
            })?;
            members = registered_members(code)?;
        }
        let accuracy = node
            .look_for_child(&["ENSEMBLEACCURACY"])
            .and_then(|accuracy| accuracy.children.first())
            .map(|accuracy| accuracy.value.clone())
            .ok_or_else(|| parse_error("missing ENSEMBLEACCURACY node"))?;
        if members.len() < 2 {
            return Err(parse_error("ensemble should have at least 2 datums"));
        }
        Ok(DatumEnsemble {
            name,
            identifiers,
            members,
            accuracy,
        })
    }

    fn build_vertical_crs(&mut self, node: &WktNode) -> Result<VerticalCrs, Error> {
        // WKTParser::Private::buildVerticalCRS
        let node_name = node.value.as_str();
        let vertical_datum_node =
            node.look_for_child(&["VDATUM", "VERT_DATUM", "VERTICALDATUM", "VRF"]);
        let ensemble_node = node.look_for_child(&["ENSEMBLE"]);
        // ESRI writes ellipsoidal heights as VERTCS["WGS_1984",DATUM["D_WGS_1984",SPHEROID[...]],...]
        let geodetic_datum_node = if node_name.eq_ignore_ascii_case("VERTCS") {
            node.look_for_child(&["DATUM"])
        } else {
            None
        };
        if vertical_datum_node.is_none() && geodetic_datum_node.is_none() && ensemble_node.is_none()
        {
            return Err(parse_error("Missing VDATUM or ENSEMBLE node"));
        }
        let vertical_shift = node.children.iter().any(|child| {
            child.children.len() == 2
                && child.value.eq_ignore_ascii_case("PARAMETER")
                && child.children[0].value == "\"Vertical_Shift\""
        });
        if vertical_shift {
            self.esri_style = true;
        }

        let dynamic_node = node.look_for_child(&["DYNAMIC"]);
        let mut frame = match (geodetic_datum_node, vertical_datum_node) {
            (Some(geodetic_datum_node), _) => {
                let geodetic =
                    self.build_geodetic_reference_frame(geodetic_datum_node, None, None)?;
                Some(VerticalReferenceFrame {
                    name: geodetic.name,
                    identifiers: Vec::new(),
                    remarks: String::new(),
                    domains: Vec::new(),
                    anchor: None,
                    anchor_epoch: None,
                    dynamic: None,
                    wkt1_datum_type: WKT1_ELLIPSOIDAL.to_string(),
                })
            }
            (None, Some(vertical_datum_node)) => {
                Some(self.build_vertical_reference_frame(vertical_datum_node, dynamic_node)?)
            }
            (None, None) => None,
        };
        let ensemble = match ensemble_node {
            Some(ensemble_node) => Some(self.build_ensemble(
                ensemble_node,
                |_, properties| {
                    Ok(VerticalReferenceFrame {
                        name: properties.name,
                        identifiers: properties.identifiers,
                        remarks: properties.remarks,
                        domains: properties.domains,
                        anchor: None,
                        anchor_epoch: None,
                        dynamic: None,
                        wkt1_datum_type: WKT1_GEOID_MODEL_DERIVED.to_string(),
                    })
                },
                |code| {
                    if registry::vertical_datum(code).is_none() {
                        return Err(parse_error(
                            "Ensemble should contain VerticalReferenceFrame",
                        ));
                    }
                    Ok(create_vertical_datum_ensemble(code)?.members)
                },
            )?),
            None => None,
        };

        let cs_node = node.look_for_child(&["CS"]);
        if cs_node.is_none() && !is_keyword(node_name, &["VERT_CS", "VERTCS", "BASEVERTCRS"]) {
            return Err(parse_error("missing CS node"));
        }
        let CoordinateSystem::Vertical(mut coordinate_system) =
            self.build_cs(cs_node, node, &UnitOfMeasure::none())?
        else {
            return Err(parse_error("CS node is not of type vertical"));
        };
        let ellipsoidal_up = frame
            .as_ref()
            .is_some_and(|frame| frame.wkt1_datum_type == WKT1_ELLIPSOIDAL)
            && coordinate_system.axes[0].direction == AxisDirection::Up;
        if ellipsoidal_up {
            let unit = coordinate_system.axes[0].unit.clone();
            coordinate_system = VerticalCs {
                identifiers: Vec::new(),
                axes: vec![axis("ellipsoidal height", "h", AxisDirection::Up, &unit)],
            };
        }

        let mut properties = self.build_properties(node, true)?;
        if self.esri_style {
            let crs_name = node
                .children
                .first()
                .map(|first| strip_quotes(&first.value))
                .unwrap_or_default();
            if let Some(official) = official_name_from_esri_alias(crs_name, "vertical_crs") {
                properties.name = official.name.to_string();
            }
        }

        let mut geoid_models = Vec::new();
        if is_keyword(node_name, &["VERT_CS", "VERTCS"]) {
            // USGS Lidar WKT1 names the geoid model in the vertical CRS name, tm11-B4 page 9
            let geoid_name = navd88_geoid_name(
                &properties.name,
                self.compound_geographic_crs.as_ref().map(Crs::name),
            );
            if let Some(geoid_name) = geoid_name {
                let height = &coordinate_system.axes[0];
                if height.direction == AxisDirection::Up {
                    if height.unit.has_same_name(&UnitOfMeasure::metre()) {
                        properties.name = "NAVD88 height".to_string();
                        properties.identifiers = vec![epsg_identifier(5703)];
                    } else if height.unit.name == "US survey foot" {
                        properties.name = "NAVD88 height (ftUS)".to_string();
                        properties.identifiers = vec![epsg_identifier(6360)];
                    }
                }
                frame = Some(VerticalReferenceFrame {
                    name: "North American Vertical Datum 1988".to_string(),
                    identifiers: vec![epsg_identifier(5103)],
                    remarks: String::new(),
                    domains: Vec::new(),
                    anchor: None,
                    anchor_epoch: None,
                    dynamic: None,
                    wkt1_datum_type: WKT1_GEOID_MODEL_DERIVED.to_string(),
                });
                geoid_models = vec![GeoidModel {
                    name: geoid_name.to_ascii_uppercase(),
                    identifiers: Vec::new(),
                    interpolation_crs: None,
                }];
            }
        }
        if node.look_for_child(&["GEOIDMODEL"]).is_some() {
            geoid_models.clear();
            for child in &node.children {
                if !child.children.is_empty() && child.value.eq_ignore_ascii_case("GEOIDMODEL") {
                    let model = self.build_properties(child, true)?;
                    geoid_models.push(GeoidModel {
                        name: model.name,
                        identifiers: model.identifiers,
                        interpolation_crs: None,
                    });
                }
            }
        }

        let datum = match (frame, ensemble) {
            (Some(frame), None) => VerticalDatum::ReferenceFrame(frame),
            (None, Some(ensemble)) => VerticalDatum::Ensemble(ensemble),
            (Some(_), Some(_)) => {
                return Err(parse_error("Datum and DatumEnsemble should not be defined"));
            }
            (None, None) => {
                return Err(parse_error(
                    "One of Datum or DatumEnsemble should be defined",
                ));
            }
        };

        Ok(VerticalCrs {
            name: properties.name,
            identifiers: properties.identifiers,
            remarks: properties.remarks,
            domains: properties.domains,
            datum,
            coordinate_system,
            geoid_models,
        })
    }

    fn build_vertical_or_bound_crs(&mut self, node: &WktNode) -> Result<Crs, Error> {
        // the end of WKTParser::Private::buildVerticalCRS, which binds a vertical CRS with a PROJ4_GRIDS extension
        let vertical = Crs::Vertical(self.build_vertical_crs(node)?);
        let Some(geoid_grids) = node
            .look_for_child(&["VDATUM", "VERT_DATUM", "VERTICALDATUM", "VRF"])
            .and_then(|datum| extension_value(datum, "PROJ4_GRIDS"))
        else {
            return Ok(vertical);
        };
        // old GDAL expanded EPSG:5703 to these grids, which PROJ ignores
        let ignored = [
            "g2003conus.gtx,g2003alaska.gtx,g2003h01.gtx,g2003p01.gtx",
            "g2012a_conus.gtx,g2012a_alaska.gtx,g2012a_guam.gtx,g2012a_hawaii.gtx,g2012a_puertorico.gtx,g2012a_samoa.gtx",
        ];
        if ignored.contains(&geoid_grids) {
            return Ok(vertical);
        }
        let hub = self
            .compound_geographic_crs
            .as_ref()
            .and_then(Crs::extract_geographic_crs)
            .filter(|geographic| {
                geographic.datum().prime_meridian().longitude.si_value() == 0.0
                    && geographic.coordinate_system().axes[0]
                        .unit
                        .has_same_name(&UnitOfMeasure::degree())
            })
            .map_or_else(
                || Crs::Geographic(wgs84_geographic_3d_crs()),
                |geographic| promote_to_3d(&geographic.to_crs()),
            );
        let transformation_source = bound_crs_transformation_source(&vertical, &hub)?;
        Ok(Crs::Bound(bound_crs_from_geoid_grids(
            vertical,
            transformation_source,
            hub,
            geoid_grids.to_string(),
        )))
    }

    fn build_compound_crs(&mut self, node: &WktNode) -> Result<Crs, Error> {
        // WKTParser::Private::buildCompoundCRS
        let mut components = Vec::new();
        for child in &node.children {
            let Some(crs) = self.build_crs_if_keyword(child)? else {
                continue;
            };
            if components.is_empty() {
                self.compound_geographic_crs = crs
                    .extract_geographic_crs()
                    .map(|geographic| geographic.to_crs());
            }
            components.push(crs);
        }
        let properties = self.build_properties(node, true)?;
        if node.value.eq_ignore_ascii_case("COMPD_CS") {
            return create_compound_crs_lax(properties, components);
        }
        create_compound_crs(properties, components).map(Crs::Compound)
    }

    fn build_engineering_datum(&mut self, node: &WktNode) -> Result<EngineeringDatum, Error> {
        // WKTParser::Private::buildEngineeringDatum
        let properties = self.build_properties(node, true)?;
        Ok(EngineeringDatum {
            name: properties.name,
            identifiers: properties.identifiers,
            remarks: properties.remarks,
            domains: properties.domains,
            anchor: anchor_of(node),
        })
    }

    fn build_temporal_datum(&mut self, node: &WktNode) -> Result<TemporalDatum, Error> {
        // WKTParser::Private::buildTemporalDatum
        let single_child_text = |keyword: &str| {
            node.look_for_child(&[keyword])
                .filter(|child| child.children.len() == 1)
                .map(|child| strip_quotes(&child.children[0].value).to_string())
        };
        let properties = self.build_properties(node, true)?;
        Ok(TemporalDatum {
            name: properties.name,
            identifiers: properties.identifiers,
            remarks: properties.remarks,
            domains: properties.domains,
            calendar: single_child_text("CALENDAR")
                .unwrap_or_else(|| PROLEPTIC_GREGORIAN_CALENDAR.to_string()),
            temporal_origin: single_child_text("TIMEORIGIN").filter(|origin| !origin.is_empty()),
        })
    }

    fn build_parametric_datum(&mut self, node: &WktNode) -> Result<ParametricDatum, Error> {
        // WKTParser::Private::buildParametricDatum
        let properties = self.build_properties(node, true)?;
        Ok(ParametricDatum {
            name: properties.name,
            identifiers: properties.identifiers,
            remarks: properties.remarks,
            domains: properties.domains,
            anchor: anchor_of(node),
        })
    }

    fn build_single_crs<Datum, Cs>(
        &mut self,
        node: &WktNode,
        grammar: &SingleCrsGrammar<Datum, Cs>,
    ) -> Result<SingleCrs<Datum, Cs>, Error> {
        // WKTParser::Private::buildEngineeringCRS, buildTemporalCRS and buildParametricCRS
        let datum_node = node
            .look_for_child(&grammar.datum_keywords)
            .ok_or_else(|| {
                parse_error(format!(
                    "Missing {} node",
                    grammar.datum_keywords.join(" / ")
                ))
            })?;
        let cs_node = node.look_for_child(&["CS"]);
        if cs_node.is_none() && !node.value.eq_ignore_ascii_case(grammar.base_keyword) {
            return Err(parse_error("missing CS node"));
        }
        let coordinate_system = self.build_cs(cs_node, node, &UnitOfMeasure::none())?;
        let properties = self.build_properties(node, true)?;
        Ok(SingleCrs {
            name: properties.name,
            identifiers: properties.identifiers,
            remarks: properties.remarks,
            domains: properties.domains,
            datum: (grammar.build_datum)(self, datum_node)?,
            coordinate_system: (grammar.coordinate_system_of_type)(coordinate_system)?,
        })
    }

    fn build_derived_single_crs<Datum, Cs>(
        &mut self,
        node: &WktNode,
        base_node: &WktNode,
        grammar: &SingleCrsGrammar<Datum, Cs>,
    ) -> Result<DerivedSingleCrs<Datum, Cs>, Error> {
        // WKTParser::Private::buildDerivedEngineeringCRS, buildDerivedTemporalCRS and buildDerivedParametricCRS
        let base_crs = self.build_single_crs(base_node, grammar)?;
        let (deriving_conversion, coordinate_system) =
            self.build_deriving_conversion_and_cs(node)?;
        let properties = self.build_properties(node, true)?;
        Ok(DerivedSingleCrs {
            name: properties.name,
            identifiers: properties.identifiers,
            remarks: properties.remarks,
            domains: properties.domains,
            base_crs: Box::new(DerivedSingleBaseCrs::Single(base_crs)),
            deriving_conversion,
            coordinate_system: (grammar.coordinate_system_of_type)(coordinate_system)?,
        })
    }

    fn build_engineering_crs_from_local_cs(
        &mut self,
        node: &WktNode,
    ) -> Result<EngineeringCrs, Error> {
        // WKTParser::Private::buildEngineeringCRSFromLocalCS
        let coordinate_system = self.build_cs(None, node, &UnitOfMeasure::none())?;
        let datum = match node.look_for_child(&["LOCAL_DATUM"]) {
            Some(datum_node) => {
                let properties = self.build_properties(datum_node, true)?;
                EngineeringDatum {
                    name: properties.name,
                    identifiers: properties.identifiers,
                    remarks: properties.remarks,
                    domains: properties.domains,
                    anchor: None,
                }
            }
            // OGC 01-009 requires LOCAL_DATUM, GDAL has a tradition of writing just LOCAL_CS["foo"]
            None => EngineeringDatum {
                name: UNKNOWN_ENGINEERING_DATUM.to_string(),
                identifiers: Vec::new(),
                remarks: String::new(),
                domains: Vec::new(),
                anchor: None,
            },
        };
        let properties = self.build_properties(node, true)?;
        Ok(EngineeringCrs {
            name: properties.name,
            identifiers: properties.identifiers,
            remarks: properties.remarks,
            domains: properties.domains,
            datum,
            coordinate_system,
        })
    }

    fn build_id(
        &mut self,
        parent: &WktNode,
        node: &WktNode,
        tolerant: bool,
    ) -> Result<Option<Identifier>, Error> {
        let children = &node.children;
        if children.len() < 2 {
            // PROJ only warns about a short ID outside strict mode
            return if tolerant {
                Ok(None)
            } else {
                Err(not_enough_children(&node.value))
            };
        }
        let mut code_space = strip_quotes(&children[0].value).to_string();
        let mut version = children
            .get(2)
            .filter(|child| child.children.is_empty())
            .map(|child| strip_quotes(&child.value).to_string())
            .filter(|version| !version.is_empty());
        // WKTParser::Private::buildId reads IAU and 2015 as IAU_2015
        if let Some(versioned_name) = version
            .as_deref()
            .and_then(|version| versioned_authority_name(&code_space, version))
        {
            code_space = versioned_name.to_string();
            version = None;
        }
        let mut code = strip_quotes(&children[1].value).to_string();
        // PROJ before 9.5 wrote a wrong code for a synthesized "UTM Zone <n>S" conversion
        if parent.value == "CONVERSION" && code_space == EPSG {
            if let Some(parent_name) = parent.children.first() {
                let parent_name = strip_quotes(&parent_name.value);
                let prefix = "UTM Zone ";
                if starts_with_ignoring_case(parent_name, prefix) && parent_name.contains('S') {
                    let zone = leading_integer(&parent_name[prefix.len()..]).unwrap_or(0);
                    if (1..=60).contains(&zone) {
                        code = (16100 + zone).to_string();
                    }
                }
            }
        }
        let single_child_text = |keyword: &str| {
            node.look_for_child(&[keyword])
                .filter(|child| child.children.len() == 1)
                .map(|child| strip_quotes(&child.children[0].value).to_string())
        };
        Ok(Some(Identifier {
            code_space,
            code,
            version,
            authority_citation: single_child_text("CITATION"),
            uri: single_child_text("URI"),
        }))
    }

    fn build_properties(&mut self, node: &WktNode, has_name: bool) -> Result<Properties, Error> {
        self.property_count += 1;
        if self.property_count > MAX_PROPERTY_COUNT {
            return Err(parse_error("MAX_PROPERTY_SIZE reached"));
        }
        let mut identifiers = Vec::new();
        for child in &node.children {
            if is_keyword(&child.value, &["ID", "AUTHORITY"]) {
                if let Some(identifier) = self.build_id(node, child, true)? {
                    identifiers.push(identifier);
                }
            }
        }

        let mut name = String::new();
        let mut deprecated = false;
        let mut identifier_from_alias: Option<Identifier> = None;
        if let (true, Some(first)) = (has_name, node.children.first()) {
            name = strip_quotes(&first.value).to_string();
            // proj's buildProperties strips this suffix, which WKT1 GDAL writes, and sets the deprecated flag
            if let Some(length) = name.strip_suffix(" (deprecated)").map(str::len) {
                name.truncate(length);
                deprecated = true;
            }
            // Oracle WKT names an EPSG object "... (EPSG ID 6171)"
            if identifiers.is_empty() {
                if let Some(position) = name.find(" (EPSG ID ") {
                    if name.ends_with(')') {
                        let code = name[position + " (EPSG ID ".len()..name.len() - 1].to_string();
                        name.truncate(position);
                        identifiers.push(Identifier::new(EPSG, &code));
                    }
                }
            }
            let mut table_for_alias = None;
            if node.value.eq_ignore_ascii_case("GEOGCS") {
                if name.starts_with("GCS_") {
                    self.esri_style = true;
                    if name == "GCS_WGS_1984" {
                        name = "WGS 84".to_string();
                    } else if name == "GCS_unknown" {
                        name = "unknown".to_string();
                    } else {
                        table_for_alias = Some("geodetic_crs");
                    }
                }
            } else if self.esri_style && node.value.eq_ignore_ascii_case("SPHEROID") {
                if name == "WGS_1984" {
                    name = "WGS 84".to_string();
                    identifier_from_alias = Some(epsg_identifier(7030));
                } else {
                    table_for_alias = Some("ellipsoid");
                }
            }
            if let Some(table) = table_for_alias {
                if let Some(official) = official_name_from_esri_alias(&name, table) {
                    name = official.name.to_string();
                    // PROJ drops the alias code of a geodetic CRS, whose axis order may differ
                    if table != "geodetic_crs" {
                        identifier_from_alias = Some(official.identifier);
                    }
                }
            }
        }
        if identifiers.is_empty() {
            identifiers.extend(identifier_from_alias);
        }

        let remarks = match node.look_for_child(&["REMARK"]) {
            None => String::new(),
            Some(remark) if remark.children.len() == 1 => {
                strip_quotes(&remark.children[0].value).to_string()
            }
            Some(remark) => {
                return Err(parse_error(format!(
                    "not required number of children in {} node",
                    remark.value
                )));
            }
        };

        let mut domains = Vec::new();
        for child in &node.children {
            if child.value.eq_ignore_ascii_case("USAGE") {
                let domain = self
                    .build_object_domain(child)?
                    .ok_or_else(|| not_enough_children(&child.value))?;
                domains.push(domain);
            }
        }
        if domains.is_empty() {
            domains.extend(self.build_object_domain(node)?);
        }

        let operation_version = match node.look_for_child(&["VERSION"]) {
            None => None,
            Some(version) if version.children.len() == 1 => {
                Some(strip_quotes(&version.children[0].value).to_string())
            }
            Some(version) => {
                return Err(parse_error(format!(
                    "not required number of children in {} node",
                    version.value
                )));
            }
        };
        Ok(Properties {
            name,
            identifiers,
            remarks,
            domains,
            deprecated,
            operation_version,
        })
    }

    fn build_object_domain(&mut self, node: &WktNode) -> Result<Option<ObjectDomain>, Error> {
        let scope_node = node.look_for_child(&["SCOPE"]);
        let area_node = node.look_for_child(&["AREA"]);
        let bbox_node = node.look_for_child(&["BBOX"]);
        let vertical_node = node.look_for_child(&["VERTICALEXTENT"]);
        let temporal_node = node.look_for_child(&["TIMEEXTENT"]);
        let any = scope_node.is_some()
            || area_node.is_some()
            || bbox_node.is_some()
            || vertical_node.is_some()
            || temporal_node.is_some();
        if !any {
            return Ok(None);
        }
        let scope = scope_node
            .filter(|scope| scope.children.len() == 1)
            .map(|scope| strip_quotes(&scope.children[0].value).to_string());
        // PROJ builds the extent only when there is an AREA or a BBOX
        if area_node.is_none() && bbox_node.is_none() {
            return Ok(Some(ObjectDomain {
                scope,
                domain_of_validity: None,
            }));
        }
        let description = match area_node {
            None => None,
            Some(area) if area.children.len() == 1 => {
                Some(strip_quotes(&area.children[0].value).to_string())
            }
            Some(area) => {
                return Err(parse_error(format!(
                    "not required number of children in {} node",
                    area.value
                )));
            }
        };
        let geographic_bounding_box = match bbox_node {
            None => None,
            Some(bbox) if bbox.children.len() == 4 => {
                let values = bbox
                    .children
                    .iter()
                    .map(|child| as_double(&child.value))
                    .collect::<Result<Vec<_>, Error>>()
                    .map_err(|_| {
                        parse_error(format!("not 4 double values in {} node", bbox.value))
                    })?;
                let (south, west, north, east) = (values[0], values[1], values[2], values[3]);
                Some(
                    GeographicBoundingBox::new(west, south, east, north)
                        .map_err(|e| parse_error(format!("Invalid {} node: {e}", bbox.value)))?,
                )
            }
            Some(bbox) => {
                return Err(parse_error(format!(
                    "not required number of children in {} node",
                    bbox.value
                )));
            }
        };
        let vertical_extent = match vertical_node {
            None => None,
            Some(vertical) if (2..=3).contains(&vertical.children.len()) => {
                let minimum = as_double(&vertical.children[0].value);
                let maximum = as_double(&vertical.children[1].value);
                let (Ok(minimum), Ok(maximum)) = (minimum, maximum) else {
                    return Err(parse_error(format!(
                        "not 2 double values in {} node",
                        vertical.value
                    )));
                };
                let unit = match vertical.children.get(2) {
                    Some(unit_node) => self.build_unit(unit_node, UnitType::Linear)?,
                    None => UnitOfMeasure::metre(),
                };
                Some(VerticalExtent {
                    minimum,
                    maximum,
                    unit,
                })
            }
            Some(vertical) => {
                return Err(parse_error(format!(
                    "not required number of children in {} node",
                    vertical.value
                )));
            }
        };
        let temporal_extent = match temporal_node {
            None => None,
            Some(temporal) if temporal.children.len() == 2 => Some(TemporalExtent {
                start: strip_quotes(&temporal.children[0].value).to_string(),
                end: strip_quotes(&temporal.children[1].value).to_string(),
            }),
            Some(temporal) => {
                return Err(parse_error(format!(
                    "not required number of children in {} node",
                    temporal.value
                )));
            }
        };
        Ok(Some(ObjectDomain {
            scope,
            domain_of_validity: Some(Extent {
                description,
                geographic_bounding_box,
                vertical_extent,
                temporal_extent,
            }),
        }))
    }

    fn build_unit(&mut self, node: &WktNode, unit_type: UnitType) -> Result<UnitOfMeasure, Error> {
        let children = &node.children;
        let minimum_children = if unit_type == UnitType::Time { 1 } else { 2 };
        if children.len() < minimum_children {
            return Err(not_enough_children(&node.value));
        }
        let mut unit_type = unit_type;
        let mut name = strip_quotes(&children[0].value).to_string();
        self.build_properties(node, true)?
            .without_usage(&node.value)?;
        let identifier_node = node
            .look_for_child(&["ID", "AUTHORITY"])
            .filter(|identifier| identifier.children.len() >= 2);
        let mut code_space = identifier_node
            .map(|identifier| strip_quotes(&identifier.children[0].value).to_string())
            .unwrap_or_default();
        let mut code = identifier_node
            .map(|identifier| strip_quotes(&identifier.children[1].value).to_string())
            .unwrap_or_default();
        let mut query_database = true;
        if unit_type == UnitType::Unknown {
            if name.eq_ignore_ascii_case("METER") || name.eq_ignore_ascii_case("METRE") {
                unit_type = UnitType::Linear;
                name = "metre".to_string();
                if code_space.is_empty() {
                    code_space = EPSG.to_string();
                    code = "9001".to_string();
                    query_database = false;
                }
            } else if name.eq_ignore_ascii_case("DEGREE") || name.eq_ignore_ascii_case("GRAD") {
                unit_type = UnitType::Angular;
            }
        }
        if self.esri_style && query_database {
            if let Some(official) = official_name_from_esri_alias(&name, "unit_of_measure") {
                name = official.name.to_string();
                code_space = official.identifier.code_space;
                code = official.identifier.code;
            }
        }
        let mut conversion_to_si = match children.get(1) {
            Some(factor) => as_double(&factor.value)?,
            None => 0.0,
        };
        // PROJ fixes common rounding of the degree and the US survey foot
        let degree = UnitOfMeasure::degree().conversion_to_si;
        let us_foot = 12.0 / 39.37;
        if (conversion_to_si - degree).abs() < 1e-10 * conversion_to_si {
            conversion_to_si = degree;
        } else if (conversion_to_si - us_foot).abs() < 1e-10 * conversion_to_si {
            conversion_to_si = us_foot;
        }
        Ok(UnitOfMeasure {
            name,
            conversion_to_si,
            unit_type,
            code_space,
            code,
        })
    }

    fn build_unit_in_sub_node(
        &mut self,
        node: &WktNode,
        unit_type: UnitType,
    ) -> Result<UnitOfMeasure, Error> {
        let typed_keywords = [
            ("LENGTHUNIT", UnitType::Linear),
            ("ANGLEUNIT", UnitType::Angular),
            ("SCALEUNIT", UnitType::Scale),
            ("TIMEUNIT", UnitType::Time),
            ("TEMPORALQUANTITY", UnitType::Time),
            ("PARAMETRICUNIT", UnitType::Parametric),
            ("UNIT", unit_type),
        ];
        for (keyword, keyword_unit_type) in typed_keywords {
            if let Some(unit_node) = node.look_for_child(&[keyword]) {
                return self.build_unit(unit_node, keyword_unit_type);
            }
        }
        Ok(UnitOfMeasure::none())
    }

    fn build_ellipsoid(&mut self, node: &WktNode) -> Result<Ellipsoid, Error> {
        let children = &node.children;
        if children.len() < 3 {
            return Err(not_enough_children(&node.value));
        }
        let mut unit = self.build_unit_in_sub_node(node, UnitType::Linear)?;
        if unit.name.is_empty() {
            unit = UnitOfMeasure::metre();
        }
        let semi_major_axis = Measure::new(as_double(&children[1].value)?, unit);
        // some WKT in the wild writes SPHEROID["unnamed",6370997,"inf"]
        let inverse_flattening = if children[2].value == "\"inf\"" {
            0.0
        } else {
            as_double(&children[2].value)?
        };
        let (name, identifiers) = self
            .build_properties(node, true)?
            .without_usage(&node.value)?;
        let celestial_body = guess_body_name(semi_major_axis.si_value(), &name)?;
        let shape = if inverse_flattening == 0.0 {
            EllipsoidShape::Sphere
        } else {
            EllipsoidShape::InverseFlattening(inverse_flattening)
        };
        Ok(Ellipsoid {
            name,
            identifiers,
            semi_major_axis,
            shape,
            celestial_body,
        })
    }

    fn build_prime_meridian(
        &mut self,
        node: &WktNode,
        default_angular_unit: &UnitOfMeasure,
    ) -> Result<PrimeMeridian, Error> {
        let children = &node.children;
        if children.len() < 2 {
            return Err(not_enough_children(&node.value));
        }
        let name = strip_quotes(&children[0].value).to_string();
        let mut unit = self.build_unit_in_sub_node(node, UnitType::Angular)?;
        if unit.name.is_empty() {
            unit = default_angular_unit.clone();
            if unit.name.is_empty() {
                unit = UnitOfMeasure::degree();
            }
        }
        let mut angle = as_double(&children[1].value)?;
        // GDAL WKT1 and ESRI write the Paris meridian in degrees under a grad unit
        if name == "Paris" && (angle - 2.33722917).abs() < 1e-8 && unit.is_equivalent_to(&grad()) {
            angle = 2.5969213;
        } else {
            let meridians_dms: [(&str, f64, f64, f64); 13] = [
                ("Lisbon", -9.0, 7.0, 54.862),
                ("Bogota", -74.0, 4.0, 51.3),
                ("Madrid", -3.0, 41.0, 14.55),
                ("Rome", 12.0, 27.0, 8.4),
                ("Bern", 7.0, 26.0, 22.5),
                ("Jakarta", 106.0, 48.0, 27.79),
                ("Ferro", -17.0, 40.0, 0.0),
                ("Brussels", 4.0, 22.0, 4.71),
                ("Stockholm", 18.0, 3.0, 29.8),
                ("Athens", 23.0, 42.0, 58.815),
                ("Oslo", 10.0, 43.0, 22.5),
                ("Paris RGS", 2.0, 20.0, 13.95),
                ("Paris_RGS", 2.0, 20.0, 13.95),
            ];
            if let Some((_, degrees, minutes, seconds)) = meridians_dms
                .iter()
                .find(|(meridian_name, ..)| *meridian_name == name)
            {
                // epsg.org may give the sexagesimal DMS unit 9110, or WKT1 a decimal degree value under a grad unit
                let sign = if *degrees >= 0.0 { 1.0 } else { -1.0 };
                let as_dms = sign * (degrees.abs() + minutes / 100.0 + seconds / 10000.0);
                let as_decimal_degrees = sign * (degrees.abs() + minutes / 60.0 + seconds / 3600.0);
                if (angle - as_dms).abs() < 1e-8 || (angle - as_decimal_degrees).abs() < 1e-8 {
                    angle = as_decimal_degrees;
                    unit = UnitOfMeasure::degree();
                }
            }
        }
        let (mut name, mut identifiers) = self
            .build_properties(node, true)?
            .without_usage(&node.value)?;
        if self.esri_style {
            if let Some(official) = official_name_from_esri_alias(&name, "prime_meridian") {
                name = official.name.to_string();
                identifiers = vec![official.identifier];
            }
        }
        Ok(PrimeMeridian {
            name,
            identifiers,
            longitude: Measure::new(angle, unit),
        })
    }

    fn identify_datum_from_name(
        &mut self,
        node: &WktNode,
        name: &str,
        properties: &mut Properties,
    ) -> bool {
        // the identifyFromName lambda of WKTParser::Private::buildGeodeticReferenceFrame
        if let Some(datum) = geodetic_datums_named(name, 1).into_iter().next() {
            let found = datum.has_equivalent_name(name);
            if found {
                properties.name = datum.name.to_string();
                properties.identifiers = vec![datum.identifier];
            }
            return found;
        }
        // createObjectsFromName found nothing, so PROJ takes the name of the AUTHORITY datum
        let Some(authority_node) = node.look_for_child(&["AUTHORITY"]) else {
            return false;
        };
        let Ok(Some(identifier)) = self.build_id(node, authority_node, false) else {
            return false;
        };
        let Some(datum) = registered_geodetic_datum(&identifier) else {
            return false;
        };
        properties.name = datum.name;
        true
    }

    fn build_geodetic_reference_frame(
        &mut self,
        node: &WktNode,
        given_prime_meridian: Option<&PrimeMeridian>,
        dynamic_node: Option<&WktNode>,
    ) -> Result<GeodeticReferenceFrame, Error> {
        let greenwich = PrimeMeridian::greenwich();
        let prime_meridian = given_prime_meridian.unwrap_or(&greenwich);
        let ellipsoid_node = node
            .look_for_child(&["ELLIPSOID", "SPHEROID"])
            .ok_or_else(|| parse_error("missing ELLIPSOID node"))?;
        let mut properties = self.build_properties(node, true)?;
        let mut name = node
            .children
            .first()
            .map(|first| strip_quotes(&first.value).to_string())
            .ok_or_else(|| not_enough_children(&node.value))?;

        // GDAL writes WGS_1984 for the EPSG v9 name, EPSG v10 names datum ensembles
        let mut name_set = false;
        if name == "WGS_1984" {
            name_set = true;
            properties.name = "World Geodetic System 1984".to_string();
        } else if name.ends_with(" ensemble") {
            if let Some(non_ensemble_name) = ensemble_name_to_non_ensemble_name(&name) {
                name_set = true;
                properties.name = non_ensemble_name.to_string();
            }
        }

        let mut official = None;
        if !name_set && self.maybe_esri_style && !(name.starts_with("D_") || self.esri_style) {
            official = official_name_from_esri_alias(&name, "geodetic_datum");
            if official.is_some() {
                self.maybe_esri_style = false;
                self.esri_style = true;
            }
        }

        if !name_set && (name.starts_with("D_") || self.esri_style) {
            self.esri_style = true;
            let mut identifier_from_alias = official.as_ref().map(|found| found.identifier.clone());
            let mut look_up_alias = false;
            match name.as_str() {
                "D_WGS_1984" => {
                    name = "World Geodetic System 1984".to_string();
                    identifier_from_alias = Some(epsg_identifier(6326));
                }
                "D_ETRS_1989" => {
                    name = "European Terrestrial Reference System 1989".to_string();
                    identifier_from_alias = Some(epsg_identifier(6258));
                }
                "D_unknown" => name = "unknown".to_string(),
                "D_Unknown_based_on_WGS_84_ellipsoid" => {
                    name = "Unknown based on WGS 84 ellipsoid".to_string();
                }
                _ => look_up_alias = true,
            }
            let mut set_name_and_identifier = true;
            if look_up_alias {
                if official.is_none() {
                    official = official_name_from_esri_alias(&name, "geodetic_datum");
                    identifier_from_alias = official.as_ref().map(|found| found.identifier.clone());
                }
                match &official {
                    None => {
                        // there is no D_GDA2020 ESRI alias, so PROJ tries the name without its prefix
                        if let Some(stem) = name.strip_prefix("D_") {
                            let stem = stem.to_string();
                            if self.identify_datum_from_name(node, &stem, &mut properties) {
                                set_name_and_identifier = false;
                            }
                        }
                    }
                    Some(found) => {
                        let mut official_name = found.name.to_string();
                        if prime_meridian.name != "Greenwich" {
                            let with_meridian =
                                format!("{official_name} ({})", prime_meridian.name);
                            if is_known_datum_name(&with_meridian) {
                                official_name = with_meridian;
                            }
                        }
                        name = official_name;
                    }
                }
            }
            if set_name_and_identifier {
                properties.name = name;
                if let Some(identifier) = identifier_from_alias {
                    properties.identifiers = vec![identifier];
                }
            }
        } else if !name_set && name.contains('_') {
            // likely WKT1
            self.identify_datum_from_name(node, &name, &mut properties);
        }

        let ellipsoid = self.build_ellipsoid(ellipsoid_node)?;
        let prime_meridian = match given_prime_meridian {
            Some(prime_meridian) => prime_meridian.clone(),
            None => PrimeMeridian::default_for(&ellipsoid),
        };

        if let Some(towgs84) = node.look_for_child(&["TOWGS84"]) {
            let count = towgs84.children.len();
            if count != 3 && count != 7 {
                return Err(parse_error("Invalid TOWGS84 node"));
            }
            let mut parameters = towgs84
                .children
                .iter()
                .map(|child| as_double(&child.value))
                .collect::<Result<Vec<_>, Error>>()
                .map_err(|_| parse_error("Invalid TOWGS84 node"))?;
            correct_towgs84_rotation_signs(&mut parameters);
            parameters.resize(7, 0.0);
            self.towgs84_parameters = parameters;
        }

        if let Some(grids) = extension_value(node, "PROJ4_GRIDS") {
            self.datum_proj4_grids = Some(grids.to_string());
        }

        let dynamic = match dynamic_node {
            Some(dynamic_node) => Some(parse_dynamic(dynamic_node)?),
            None => None,
        };
        let anchor = anchor_of(node);
        let anchor_epoch = match dynamic {
            None => anchor_epoch_of(node)?,
            Some(_) => None,
        };
        Ok(GeodeticReferenceFrame {
            name: properties.name,
            identifiers: properties.identifiers,
            remarks: properties.remarks,
            domains: properties.domains,
            anchor,
            anchor_epoch,
            ellipsoid,
            prime_meridian,
            dynamic,
        })
    }

    fn build_datum_ensemble(
        &mut self,
        node: &WktNode,
        prime_meridian: &PrimeMeridian,
    ) -> Result<DatumEnsemble, Error> {
        let ellipsoid_node = node
            .look_for_child(&["ELLIPSOID", "SPHEROID"])
            .ok_or_else(|| parse_error("missing ELLIPSOID node"))?;
        self.build_ensemble(
            node,
            |parser, properties| {
                Ok(GeodeticReferenceFrame {
                    name: properties.name,
                    identifiers: properties.identifiers,
                    remarks: properties.remarks,
                    domains: properties.domains,
                    anchor: None,
                    anchor_epoch: None,
                    ellipsoid: parser.build_ellipsoid(ellipsoid_node)?,
                    prime_meridian: prime_meridian.clone(),
                    dynamic: None,
                })
            },
            |code| {
                if registry::geodetic_datum(code).is_none() {
                    return Err(parse_error(
                        "Ensemble should contain GeodeticReferenceFrame",
                    ));
                }
                Ok(create_datum_ensemble(code)?.members)
            },
        )
    }

    fn build_meridian(&mut self, node: &WktNode) -> Result<Meridian, Error> {
        if node.children.len() < 2 {
            return Err(not_enough_children(&node.value));
        }
        let unit = self.build_unit_in_sub_node(node, UnitType::Angular)?;
        let angle = as_double(&node.children[0].value)?;
        Ok(Meridian {
            longitude: Measure::new(angle, unit),
        })
    }

    fn build_axis(
        &mut self,
        node: &WktNode,
        unit_in: &UnitOfMeasure,
        unit_type: UnitType,
        is_geocentric: bool,
        expected_order: usize,
    ) -> Result<CoordinateSystemAxis, Error> {
        let children = &node.children;
        if children.len() < 2 {
            return Err(not_enough_children(&node.value));
        }
        if let Some(order_node) = node.look_for_child(&["ORDER"]) {
            if order_node.children.len() != 1 {
                return Err(not_enough_children("ORDER"));
            }
            let order = &order_node.children[0].value;
            let order_number = leading_integer(order)
                .ok_or_else(|| parse_error(format!("buildAxis: invalid ORDER value: {order}")))?;
            if usize::try_from(order_number).ok() != Some(expected_order) {
                return Err(parse_error(format!(
                    "buildAxis: did not get expected ORDER value: {order}"
                )));
            }
        }

        // the WKT2 axis designation is "name", "(abbrev)" or "name (abbrev)"
        let designation = strip_quotes(&children[0].value);
        let (mut axis_name, mut abbreviation) =
            if let (Some(separator), true) = (designation.find(" ("), designation.ends_with(')')) {
                (
                    normalize_axis_name(&designation[..separator]),
                    designation[separator + 2..designation.len() - 1].to_string(),
                )
            } else if designation.len() >= 2
                && designation.starts_with('(')
                && designation.ends_with(')')
            {
                let abbreviation = designation[1..designation.len() - 1].to_string();
                let axis_name = match abbreviation.as_str() {
                    "E" => "Easting",
                    "N" => "Northing",
                    "lat" => "Latitude",
                    "lon" => "Longitude",
                    _ => "",
                }
                .to_string();
                (axis_name, abbreviation)
            } else {
                let axis_name = normalize_axis_name(designation);
                let abbreviation = match axis_name.as_str() {
                    "Latitude" => "lat",
                    "Longitude" => "lon",
                    "Ellipsoidal height" => "h",
                    _ => "",
                }
                .to_string();
                (axis_name, abbreviation)
            };
        let direction_text = children[1].value.as_str();
        let mut direction = AxisDirection::from_name(direction_text);

        // WKT2 omits the names of geocentric axes
        if axis_name.is_empty() {
            axis_name = match (direction, abbreviation.as_str()) {
                (Some(AxisDirection::GeocentricX), "X") => "Geocentric X",
                (Some(AxisDirection::GeocentricY), "Y") => "Geocentric Y",
                (Some(AxisDirection::GeocentricZ), "Z") => "Geocentric Z",
                _ => "",
            }
            .to_string();
        }

        if direction.is_none() && is_geocentric && axis_name == "Geocentric X" {
            abbreviation = "X".to_string();
            direction = Some(AxisDirection::GeocentricX);
        } else if direction.is_none() && is_geocentric && axis_name == "Geocentric Y" {
            abbreviation = "Y".to_string();
            direction = Some(AxisDirection::GeocentricY);
        } else if is_geocentric
            && axis_name == "Geocentric Z"
            && (direction_text == "NORTH" || direction_text == "OTHER")
        {
            abbreviation = "Z".to_string();
            direction = Some(AxisDirection::GeocentricZ);
        } else if direction_text == "OTHER" || direction_text == "UNKNOWN" {
            direction = Some(AxisDirection::Unspecified);
        }

        // proj 9.9.0's buildAxis sets the abbreviations E and N that WKT1 easting and northing axes lack
        if abbreviation.is_empty() {
            abbreviation = match axis_name.as_str() {
                "Easting" => "E",
                "Northing" => "N",
                _ => "",
            }
            .to_string();
        }

        let direction = direction
            .ok_or_else(|| parse_error(format!("unhandled axis direction: {direction_text}")))?;
        let mut unit = self.build_unit_in_sub_node(node, UnitType::Unknown)?;
        if unit.name.is_empty() {
            unit = unit_in.clone();
            if unit.name.is_empty() && unit_type != UnitType::None && unit_type != UnitType::Time {
                return Err(parse_error("buildCS: missing UNIT"));
            }
        }

        let meridian = match node.look_for_child(&["MERIDIAN"]) {
            Some(meridian_node) => Some(self.build_meridian(meridian_node)?),
            None => None,
        };
        let single_value = |keyword: &str| -> Result<Option<f64>, Error> {
            let Some(value_node) = node.look_for_child(&[keyword]) else {
                return Ok(None);
            };
            if value_node.children.len() != 1 {
                return Err(not_enough_children(keyword));
            }
            as_double(&value_node.children[0].value)
                .map(Some)
                .map_err(|_| {
                    parse_error(format!(
                        "buildAxis: invalid {keyword} value: {}",
                        value_node.children[0].value
                    ))
                })
        };
        let minimum_value = single_value("AXISMINVALUE")?;
        let maximum_value = single_value("AXISMAXVALUE")?;
        let range_meaning = match node.look_for_child(&["RANGEMEANING"]) {
            None => None,
            Some(range_node) => {
                if range_node.children.len() != 1 {
                    return Err(not_enough_children("RANGEMEANING"));
                }
                let value = &range_node.children[0].value;
                Some(RangeMeaning::from_name(value).ok_or_else(|| {
                    parse_error(format!("buildAxis: invalid RANGEMEANING value: {value}"))
                })?)
            }
        };
        let (_, identifiers) = self
            .build_properties(node, true)?
            .without_usage(&node.value)?;
        Ok(CoordinateSystemAxis {
            name: axis_name,
            identifiers,
            abbreviation,
            direction,
            unit,
            minimum_value,
            maximum_value,
            range_meaning,
            meridian,
        })
    }

    fn build_cs(
        &mut self,
        cs_node: Option<&WktNode>,
        parent: &WktNode,
        default_angular_unit: &UnitOfMeasure,
    ) -> Result<CoordinateSystem, Error> {
        let parent_name = parent.value.as_str();
        let number_of_axes = parent.count_children_of_name("AXIS");
        let mut axis_count = number_of_axes;
        let mut is_geocentric = false;
        let cs_type = if let Some(cs_node) = cs_node {
            if cs_node.children.len() < 2 {
                return Err(not_enough_children(&cs_node.value));
            }
            let count_text = &cs_node.children[1].value;
            axis_count = leading_integer(count_text)
                .and_then(|count| usize::try_from(count).ok())
                .ok_or_else(|| {
                    parse_error(format!("buildCS: invalid CS axis count: {count_text}"))
                })?;
            cs_node.children[0].value.clone()
        } else if parent_name.eq_ignore_ascii_case("GEOCCS") {
            is_geocentric = true;
            if axis_count == 0 {
                let mut unit = self.build_unit_in_sub_node(parent, UnitType::Linear)?;
                if unit.name.is_empty() {
                    unit = UnitOfMeasure::metre();
                }
                return Ok(CoordinateSystem::Cartesian(geocentric(&unit)));
            }
            "Cartesian".to_string()
        } else if parent_name.eq_ignore_ascii_case("GEOGCS") {
            if axis_count == 0 {
                // WKT1 without AXIS means longitude, latitude
                let mut unit = self.build_unit_in_sub_node(parent, UnitType::Angular)?;
                if unit.name.is_empty() {
                    unit = default_angular_unit.clone();
                }
                if let Some(linear_unit_node) = parent.look_for_child(&["LINUNIT"]) {
                    let linear_unit = self.build_unit(linear_unit_node, UnitType::Linear)?;
                    return Ok(CoordinateSystem::Ellipsoidal(
                        EllipsoidalCs::longitude_latitude_ellipsoidal_height(&unit, &linear_unit),
                    ));
                }
                return Ok(CoordinateSystem::Ellipsoidal(
                    EllipsoidalCs::longitude_latitude(&unit),
                ));
            }
            "ellipsoidal".to_string()
        } else if is_keyword(parent_name, &["BASEGEODCRS", "BASEGEOGCRS"]) {
            if axis_count == 0 {
                // a WKT2 base CRS without CS is presumably latitude, longitude
                let mut unit = self.build_unit_in_sub_node(parent, UnitType::Angular)?;
                if unit.name.is_empty() {
                    unit = default_angular_unit.clone();
                }
                return Ok(CoordinateSystem::Ellipsoidal(
                    EllipsoidalCs::latitude_longitude(&unit),
                ));
            }
            "ellipsoidal".to_string()
        } else if is_keyword(parent_name, &["PROJCS", "BASEPROJCRS", "BASEENGCRS"]) {
            if axis_count == 0 {
                let mut unit = self.build_unit_in_sub_node(parent, UnitType::Linear)?;
                if unit.name.is_empty() {
                    unit = UnitOfMeasure::metre();
                }
                return Ok(CoordinateSystem::Cartesian(easting_northing(&unit)));
            }
            "Cartesian".to_string()
        } else if is_keyword(parent_name, &["VERT_CS", "VERTCS", "BASEVERTCRS"]) {
            // an ESRI VERTCS gives the axis direction as a Direction parameter
            let mut down = false;
            if parent_name.eq_ignore_ascii_case("VERTCS") {
                for child in &parent.children {
                    let is_direction = child.children.len() == 2
                        && child.value.eq_ignore_ascii_case("PARAMETER")
                        && child.children[0].value == "\"Direction\"";
                    if !is_direction {
                        continue;
                    }
                    let value = &child.children[1].value;
                    let direction = as_double(value).map_err(|_| {
                        parse_error(format!("unhandled parameter value type : {value}"))
                    })?;
                    if direction == -1.0 {
                        down = true;
                    }
                }
            }
            if axis_count == 0 {
                let mut unit = self.build_unit_in_sub_node(parent, UnitType::Linear)?;
                if unit.has_same_name(&UnitOfMeasure::none()) {
                    unit = UnitOfMeasure::metre();
                }
                let coordinate_system = if down {
                    VerticalCs {
                        identifiers: Vec::new(),
                        axes: vec![axis("depth", "D", AxisDirection::Down, &unit)],
                    }
                } else {
                    VerticalCs::gravity_related_height(&unit)
                };
                return Ok(CoordinateSystem::Vertical(coordinate_system));
            }
            "vertical".to_string()
        } else if parent_name.eq_ignore_ascii_case(PARAMETRIC_CRS.base_keyword) {
            if axis_count == 0 {
                let mut unit = self.build_unit_in_sub_node(parent, UnitType::Linear)?;
                if unit.name.is_empty() {
                    unit = unknown_unit(UnitType::Parametric);
                }
                return Ok(CoordinateSystem::Parametric(ParametricCs {
                    identifiers: Vec::new(),
                    axes: vec![axis(
                        "unknown parametric",
                        "",
                        AxisDirection::Unspecified,
                        &unit,
                    )],
                }));
            }
            "parametric".to_string()
        } else if parent_name.eq_ignore_ascii_case(TEMPORAL_CRS.base_keyword) {
            if axis_count == 0 {
                let mut unit = self.build_unit_in_sub_node(parent, UnitType::Time)?;
                if unit.name.is_empty() {
                    unit = unknown_unit(UnitType::Time);
                }
                return Ok(CoordinateSystem::Temporal(TemporalCs {
                    identifiers: Vec::new(),
                    axes: vec![axis("unknown temporal", "", AxisDirection::Future, &unit)],
                    temporal_type: TemporalCsType::DateTime,
                }));
            }
            "temporal".to_string()
        } else if parent_name.eq_ignore_ascii_case("LOCAL_CS") {
            match axis_count {
                0 => {
                    let mut unit = self.build_unit_in_sub_node(parent, UnitType::Linear)?;
                    if unit.has_same_name(&UnitOfMeasure::none()) {
                        unit = UnitOfMeasure::metre();
                    }
                    return Ok(CoordinateSystem::Cartesian(easting_northing(&unit)));
                }
                1 => "vertical".to_string(),
                2 | 3 => "Cartesian".to_string(),
                _ => return Err(parse_error("buildCS: unexpected AXIS count for LOCAL_CS")),
            }
        } else {
            return Err(parse_error(format!(
                "buildCS: unexpected parent node: {parent_name}"
            )));
        };

        if !(1..=3).contains(&axis_count) {
            return Err(parse_error(format!(
                "buildCS: invalid CS axis count for {cs_type}"
            )));
        }
        if number_of_axes != axis_count {
            return Err(parse_error(
                "buildCS: declared number of axis by CS node and number of AXIS are inconsistent",
            ));
        }
        let unit_type = if cs_type.eq_ignore_ascii_case("ellipsoidal") {
            UnitType::Angular
        } else if cs_type.eq_ignore_ascii_case("ordinal") {
            UnitType::None
        } else if cs_type.eq_ignore_ascii_case("parametric") {
            UnitType::Parametric
        } else if is_keyword(&cs_type, &["Cartesian", "vertical", "affine"]) {
            UnitType::Linear
        } else if is_keyword(
            &cs_type,
            &[
                "temporal",
                "TemporalDateTime",
                "TemporalCount",
                "TemporalMeasure",
            ],
        ) {
            UnitType::Time
        } else {
            UnitType::Unknown
        };
        let mut unit = self.build_unit_in_sub_node(parent, unit_type)?;
        if unit.has_same_name(&UnitOfMeasure::none())
            && is_keyword(parent_name, &["VERT_CS", "VERTCS"])
        {
            unit = UnitOfMeasure::metre();
        }
        let axes = (0..axis_count)
            .map(|index| {
                let axis_node = parent
                    .look_for_child_occurrence("AXIS", index)
                    .ok_or_else(|| parse_error("missing AXIS node"))?;
                self.build_axis(axis_node, &unit, unit_type, is_geocentric, index + 1)
            })
            .collect::<Result<Vec<_>, Error>>()?;

        let has_two_or_three_axes = axis_count == 2 || axis_count == 3;
        if cs_type.eq_ignore_ascii_case("ellipsoidal") && has_two_or_three_axes {
            return Ok(CoordinateSystem::Ellipsoidal(EllipsoidalCs {
                identifiers: Vec::new(),
                axes,
            }));
        }
        if cs_type.eq_ignore_ascii_case("Cartesian") && has_two_or_three_axes {
            return Ok(CoordinateSystem::Cartesian(CartesianCs {
                identifiers: Vec::new(),
                axes,
            }));
        }
        if cs_type.eq_ignore_ascii_case("affine") && has_two_or_three_axes {
            return Ok(CoordinateSystem::Affine(AffineCs {
                identifiers: Vec::new(),
                axes,
            }));
        }
        if cs_type.eq_ignore_ascii_case("spherical") && has_two_or_three_axes {
            return Ok(CoordinateSystem::Spherical(SphericalCs {
                identifiers: Vec::new(),
                axes,
            }));
        }
        if cs_type.eq_ignore_ascii_case("vertical") && axis_count == 1 {
            return Ok(CoordinateSystem::Vertical(VerticalCs {
                identifiers: Vec::new(),
                axes,
            }));
        }
        if cs_type.eq_ignore_ascii_case("ordinal") {
            return Ok(CoordinateSystem::Ordinal(OrdinalCs {
                identifiers: Vec::new(),
                axes,
            }));
        }
        if cs_type.eq_ignore_ascii_case("parametric") && axis_count == 1 {
            return Ok(CoordinateSystem::Parametric(ParametricCs {
                identifiers: Vec::new(),
                axes,
            }));
        }
        let temporal_type = match cs_type.to_ascii_lowercase().as_str() {
            "temporal" if parent.look_for_child(&["TIMEUNIT", "UNIT"]).is_none() => {
                Some(TemporalCsType::DateTime)
            }
            "temporal" | "temporalmeasure" => Some(TemporalCsType::Measure),
            "temporaldatetime" => Some(TemporalCsType::DateTime),
            "temporalcount" => Some(TemporalCsType::Count),
            _ => None,
        };
        if let Some(temporal_type) = temporal_type.filter(|_| axis_count == 1) {
            return Ok(CoordinateSystem::Temporal(TemporalCs {
                identifiers: Vec::new(),
                axes,
                temporal_type,
            }));
        }
        if temporal_type.is_some()
            || is_keyword(
                &cs_type,
                &[
                    "ellipsoidal",
                    "Cartesian",
                    "affine",
                    "vertical",
                    "parametric",
                ],
            )
        {
            return Err(parse_error(format!(
                "buildCS: invalid CS axis count for {cs_type}"
            )));
        }
        Err(parse_error(format!("unhandled CS type: {cs_type}")))
    }

    fn registered_geodetic_coordinate_system(
        &mut self,
        node: &WktNode,
    ) -> Result<Option<GeodeticCs>, Error> {
        // buildGeodeticCRS takes the coordinate system of a BASEGEODCRS without CS node from the CRS of its identifiers, here a geocentric or spherical one and in the ellipsoidal branch a geographic one
        let mut registered = None;
        for child in &node.children {
            if !is_keyword(&child.value, &["ID", "AUTHORITY"]) {
                continue;
            }
            let Some(identifier) = self.build_id(node, child, true)? else {
                continue;
            };
            let built = crs_code(&identifier.code_space, &identifier.code)
                .and_then(create_coordinate_reference_system_of);
            match built {
                Ok(Crs::Geodetic(geodetic)) => registered = Some(geodetic.coordinate_system),
                Ok(_) => {}
                // buildGeodeticCRS ignores an identifier createGeodeticCRS cannot build
                Err(Error::NoSuchAuthorityCode { .. } | Error::Factory { .. }) => {}
                Err(error) => return Err(error),
            }
        }
        Ok(registered)
    }

    fn build_geodetic_crs(&mut self, node: &WktNode) -> Result<GeodeticBaseCrs, Error> {
        let node_name = node.value.as_str();
        let datum_node = node.look_for_child(&["DATUM", "GEODETICDATUM", "TRF"]);
        let ensemble_node = node.look_for_child(&["ENSEMBLE"]);
        if datum_node.is_some() && ensemble_node.is_some() {
            return Err(parse_error("Datum and DatumEnsemble should not be defined"));
        }
        // built first so that an ESRI name marks the WKT as ESRI before the prime meridian
        let mut properties = self.build_properties(node, true)?;
        let dynamic_node = node.look_for_child(&["DYNAMIC"]);
        let cs_node = node.look_for_child(&["CS"]);
        if cs_node.is_none()
            && !is_keyword(
                node_name,
                &["GEOGCS", "GEOCCS", "BASEGEODCRS", "BASEGEOGCRS"],
            )
        {
            return Err(parse_error("missing CS node"));
        }

        let unit_type = if node_name.eq_ignore_ascii_case("GEOGCS") {
            UnitType::Angular
        } else {
            UnitType::Unknown
        };
        let mut angular_unit = self.build_unit_in_sub_node(node, unit_type)?;
        if angular_unit.unit_type != UnitType::Angular {
            angular_unit = UnitOfMeasure::none();
        }
        let given_prime_meridian = match node.look_for_child(&["PRIMEM", "PRIMEMERIDIAN"]) {
            Some(prime_meridian_node) => {
                Some(self.build_prime_meridian(prime_meridian_node, &angular_unit)?)
            }
            None => None,
        };
        let prime_meridian = given_prime_meridian
            .clone()
            .unwrap_or_else(PrimeMeridian::greenwich);
        if angular_unit.name.is_empty() {
            angular_unit = prime_meridian.longitude.unit.clone();
        }
        if let Some(extension) = extension_proj4(node) {
            properties.remarks =
                remarks_with_proj_string_extension(&properties.remarks, &extension);
        }
        let coordinate_system_is_implicit = node.look_for_child(&["AXIS"]).is_none();

        let mut name = properties.name;
        if self.esri_style {
            let crs_name = node
                .children
                .first()
                .map(|first| strip_quotes(&first.value))
                .unwrap_or_default();
            if let Some(official) = official_name_from_esri_alias(crs_name, "geodetic_crs") {
                name = official.name.to_string();
            }
        }

        let datum = match (datum_node, ensemble_node) {
            (Some(datum_node), _) => {
                GeodeticDatum::ReferenceFrame(Arc::new(self.build_geodetic_reference_frame(
                    datum_node,
                    given_prime_meridian.as_ref(),
                    dynamic_node,
                )?))
            }
            (None, Some(ensemble_node)) => GeodeticDatum::Ensemble(Arc::new(
                self.build_datum_ensemble(ensemble_node, &prime_meridian)?,
            )),
            (None, None) => return Err(parse_error("Missing DATUM or ENSEMBLE node")),
        };
        let mut coordinate_system = self.build_cs(cs_node, node, &angular_unit)?;
        if cs_node.is_none() && node_name.eq_ignore_ascii_case("BASEGEODCRS") {
            if let Some(registered) = self.registered_geodetic_coordinate_system(node)? {
                coordinate_system = CoordinateSystem::from(registered);
            }
        }

        match coordinate_system {
            CoordinateSystem::Ellipsoidal(mut ellipsoidal) => {
                if node_name.eq_ignore_ascii_case("GEOCCS") {
                    return Err(parse_error("ellipsoidal CS not expected in GEOCCS"));
                }
                let mut identifiers = properties.identifiers;
                // with an identifier, PROJ checks or takes the coordinate system from its database
                let database_cs = identifiers
                    .first()
                    .and_then(geographic_crs_coordinate_system);
                if let Some(database_cs) = database_cs {
                    let has_axes = cs_node.is_some() || node.count_children_of_name("AXIS") != 0;
                    if has_axes && !ellipsoidal.is_equivalent_to(&database_cs) {
                        if self.unset_identifiers_if_incompatible_definition {
                            identifiers.clear();
                        }
                    } else {
                        let mut altered = database_cs.clone();
                        if node.look_for_child(&["UNIT"]).is_some() {
                            altered = alter_angular_unit(&database_cs, &angular_unit);
                            if self.unset_identifiers_if_incompatible_definition
                                && !altered.is_equivalent_to(&database_cs)
                            {
                                identifiers.clear();
                            }
                        }
                        ellipsoidal = altered;
                    }
                }
                Ok(GeodeticBaseCrs::Geographic(GeographicCrs {
                    name,
                    identifiers,
                    remarks: properties.remarks,
                    domains: properties.domains,
                    deprecated: properties.deprecated,
                    datum,
                    coordinate_system: ellipsoidal,
                    coordinate_system_is_implicit,
                    wkt1_compound_form: None,
                }))
            }
            other if is_keyword(node_name, &["GEOGCRS", "GEOGRAPHICCRS", "BASEGEOGCRS"]) => {
                Err(parse_error(format!(
                    "ellipsoidal CS expected, but found {}",
                    other.wkt2_type()
                )))
            }
            other @ (CoordinateSystem::Affine(_)
            | CoordinateSystem::Vertical(_)
            | CoordinateSystem::Ordinal(_)
            | CoordinateSystem::Temporal(_)
            | CoordinateSystem::Parametric(_)) => Err(parse_error(format!(
                "unhandled CS type: {}",
                other.wkt2_type()
            ))),
            CoordinateSystem::Cartesian(cartesian) if cartesian.axes.len() != 3 => Err(
                parse_error("Cartesian CS for a GeodeticCRS should have 3 axis"),
            ),
            CoordinateSystem::Cartesian(cartesian) => Ok(GeodeticBaseCrs::Geodetic(GeodeticCrs {
                name,
                identifiers: properties.identifiers,
                remarks: properties.remarks,
                domains: properties.domains,
                deprecated: properties.deprecated,
                datum,
                coordinate_system: GeodeticCs::Cartesian(cartesian),
            })),
            CoordinateSystem::Spherical(spherical) => Ok(GeodeticBaseCrs::Geodetic(GeodeticCrs {
                name,
                identifiers: properties.identifiers,
                remarks: properties.remarks,
                domains: properties.domains,
                deprecated: properties.deprecated,
                datum,
                coordinate_system: GeodeticCs::Spherical(spherical),
            })),
        }
    }

    fn consume_parameters(
        &mut self,
        node: &WktNode,
        is_abridged: bool,
        default_linear_unit: &UnitOfMeasure,
        default_angular_unit: &UnitOfMeasure,
    ) -> Result<Vec<OperationParameterValue>, Error> {
        let mut parameter_values = Vec::new();
        for child in &node.children {
            let is_parameter = child.value.eq_ignore_ascii_case("PARAMETER");
            let is_file = child.value.eq_ignore_ascii_case("PARAMETERFILE");
            if !is_parameter && !is_file {
                continue;
            }
            if child.children.len() < 2 {
                return Err(not_enough_children(&child.value));
            }
            let (name, mut identifiers) = self
                .build_properties(child, true)?
                .without_usage(&child.value)?;
            let value_text = &child.children[1].value;
            if is_file {
                parameter_values.push(OperationParameterValue {
                    parameter: OperationParameter { name, identifiers },
                    value: ParameterValue::Filename(strip_quotes(value_text).to_string()),
                });
                continue;
            }
            if value_text.starts_with('"') {
                parameter_values.push(OperationParameterValue {
                    parameter: OperationParameter { name, identifiers },
                    value: ParameterValue::Text(strip_quotes(value_text).to_string()),
                });
                continue;
            }
            let unhandled =
                || parse_error(format!("unhandled parameter value type : {value_text}"));
            let mut value = as_double(value_text).map_err(|_| unhandled())?;
            let mut unit = self.build_unit_in_sub_node(child, UnitType::Unknown)?;
            if unit.name.is_empty() {
                unit = guess_unit_for_parameter(
                    &child.children[0].value,
                    default_linear_unit,
                    default_angular_unit,
                );
            }
            if is_abridged {
                let epsg_code = match identifiers.as_slice() {
                    [identifier] if identifier.code_space.eq_ignore_ascii_case(EPSG) => {
                        leading_integer(&identifier.code).unwrap_or(0)
                    }
                    _ => 0,
                };
                if let Some((abridged_unit, abridged_code)) =
                    convert_from_abridged(&name, &mut value, epsg_code)
                {
                    unit = abridged_unit;
                    // PROJ rebuilds the parameter properties here, counting one more property map
                    self.build_properties(child, true)?;
                    if identifiers.is_empty() {
                        identifiers.push(epsg_identifier(abridged_code));
                    }
                }
            }
            let parameter = OperationParameter { name, identifiers };
            let value = if is_epsg_code_for_interpolation_parameter(&parameter) {
                ParameterValue::Integer(leading_integer(value_text).ok_or_else(unhandled)?)
            } else {
                ParameterValue::Measure(Measure::new(value, unit))
            };
            parameter_values.push(OperationParameterValue { parameter, value });
        }
        Ok(parameter_values)
    }

    fn build_conversion(
        &mut self,
        node: &WktNode,
        default_linear_unit: &UnitOfMeasure,
        default_angular_unit: &UnitOfMeasure,
    ) -> Result<Conversion, Error> {
        let method_node = node
            .look_for_child(&["METHOD", "PROJECTION"])
            .ok_or_else(|| parse_error("missing METHOD node"))?;
        if method_node.children.is_empty() {
            return Err(not_enough_children("METHOD"));
        }
        let mut parameter_values =
            self.consume_parameters(node, false, default_linear_unit, default_angular_unit)?;
        let interpolation_crs = interpolation_crs_from_epsg_code_parameter(&mut parameter_values)?;
        let (name, identifiers) = self
            .build_properties(node, true)?
            .without_usage(&node.value)?;
        let (method_name, method_identifiers) = self
            .build_properties(method_node, true)?
            .without_usage(&method_node.value)?;
        Conversion {
            name,
            identifiers,
            method: OperationMethod {
                name: method_name,
                approximate_transverse_mercator: false,
                identifiers: method_identifiers,
            },
            parameter_values,
            interpolation_crs,
        }
        .read_as_inverse_when_named_so()
    }

    fn build_projection(
        &mut self,
        base: &GeographicCrs,
        projected_node: &WktNode,
        projection_node: &WktNode,
        default_linear_unit: &UnitOfMeasure,
        default_angular_unit: &UnitOfMeasure,
    ) -> Result<Conversion, Error> {
        if projection_node.children.is_empty() {
            return Err(not_enough_children("PROJECTION"));
        }
        let units = DefaultUnits {
            linear: default_linear_unit,
            angular: default_angular_unit,
        };
        if self.esri_style || self.maybe_esri_style {
            let mut parameters = ParametersByName::default();
            if let Some(mapping) =
                self.esri_mapping(projected_node, projection_node, &mut parameters)?
            {
                return build_projection_from_esri(
                    base,
                    projected_node,
                    projection_node,
                    &units,
                    mapping,
                    &parameters,
                );
            }
        }
        self.build_projection_standard(base, projected_node, projection_node, &units)
    }

    fn esri_mapping(
        &self,
        projected_node: &WktNode,
        projection_node: &WktNode,
        parameters: &mut ParametersByName,
    ) -> Result<Option<&'static EsriMethodMapping>, Error> {
        // WKTParser::Private::getESRIMapping
        let esri_name = strip_quotes(&projection_node.children[0].value);
        let mappings = esri_mappings_from_esri_name(esri_name);
        if mappings.is_empty() {
            return Ok(None);
        }
        for child in &projected_node.children {
            if child.value.eq_ignore_ascii_case("PARAMETER") {
                if child.children.len() < 2 {
                    return Err(not_enough_children("PARAMETER"));
                }
                parameters.insert(
                    strip_quotes(&child.children[0].value),
                    &child.children[1].value,
                );
            }
        }
        let mut best = None;
        let mut best_match_count = -1;
        for mapping in mappings {
            let mut match_count = 0;
            let mut unmatch_count = 0;
            for param in mapping.params {
                match parameters.get(param.esri_name) {
                    Some(value) if param.wkt2_name.is_none() => {
                        let equal = matches!(
                            (as_double(param.fixed_value), as_double(value)),
                            (Ok(fixed), Ok(found)) if fixed == found
                        );
                        if !equal {
                            match_count = -1;
                            break;
                        }
                        match_count += 1;
                    }
                    Some(_) => match_count += 1,
                    None if param.is_fixed_value => {
                        parameters.insert(param.esri_name, param.fixed_value)
                    }
                    None => unmatch_count += 1,
                }
            }
            if match_count > best_match_count
                && !(self.maybe_esri_style && unmatch_count >= match_count)
            {
                best = Some(mapping);
                best_match_count = match_count;
            }
        }
        Ok(best)
    }

    fn build_projection_standard(
        &mut self,
        base: &GeographicCrs,
        projected_node: &WktNode,
        projection_node: &WktNode,
        units: &DefaultUnits,
    ) -> Result<Conversion, Error> {
        let mut projection_name = strip_quotes(&projection_node.children[0].value).to_string();
        let mut parameter_values = Vec::new();
        let mut try_to_identify_wkt1_method = true;
        let mut gdal_3026_hack = false;

        if is_equivalent_name(&projection_name, "Mercator_1SP")
            && projection_parameter(projected_node, "center_latitude").is_none()
        {
            // GDAL ticket 3026: Mercator_1SP with a latitude of origin is Mercator_2SP
            let latitude_of_origin = projection_parameter(projected_node, "latitude_of_origin");
            if latitude_of_origin.is_some_and(|value| value != "0" && value != "0.0") {
                projection_name = "Mercator_2SP".to_string();
                gdal_3026_hack = true;
            } else {
                // GDAL WKT1 leaves out the latitude of origin of Mercator_1SP, which EPSG has
                parameter_values.push(epsg_parameter(
                    PARAMETER_LATITUDE_OF_NATURAL_ORIGIN,
                    ParameterValue::Measure(Measure::new(0.0, UnitOfMeasure::degree())),
                ));
            }
        } else if is_equivalent_name(&projection_name, "Polar_Stereographic") {
            if let Some(conversion) = polar_stereographic(projected_node, units) {
                return Ok(conversion);
            }
            try_to_identify_wkt1_method = false;
        } else if let Some(proj_string) =
            extension_proj4(projected_node).filter(|text| text.starts_with("+proj="))
        {
            // io.cpp buildProjection takes the conversion of a projected CRS the extension defines, and reads the PROJECTION node when PROJ cannot build the extension
            if let Some(Crs::Projected(projected)) = crs_of_extension_proj4(&proj_string)? {
                return Ok(projected.conversion);
            }
        }

        let mut mapping = if try_to_identify_wkt1_method {
            mapping_from_wkt1(&projection_name)
        } else {
            None
        };
        if mapping.is_none() {
            // some WKT1 that does not look like ESRI uses ESRI projection names
            let mut parameters = ParametersByName::default();
            if let Some(esri) =
                self.esri_mapping(projected_node, projection_node, &mut parameters)?
            {
                return build_projection_from_esri(
                    base,
                    projected_node,
                    projection_node,
                    units,
                    esri,
                    &parameters,
                );
            }
        }

        if let Some(found) = mapping {
            mapping = Some(select_spherical_or_ellipsoidal(found, base));
        } else if is_equivalent_name(&projection_name, "Lambert Conformal Conic") {
            // Oracle and Trimble name both LCC variants this way, so the parameters decide
            let mut found_second_parallel = false;
            let mut found_scale_factor = false;
            for child in &projected_node.children {
                if !child.value.eq_ignore_ascii_case("PARAMETER") {
                    continue;
                }
                if child.children.len() < 2 {
                    return Err(not_enough_children("PARAMETER"));
                }
                let parameter_name = strip_quotes(&child.children[0].value);
                if is_equivalent_name(parameter_name, "standard_parallel_2") {
                    found_second_parallel = true;
                } else if is_equivalent_name(parameter_name, "scale_factor") {
                    found_scale_factor = true;
                }
            }
            mapping = match (found_second_parallel, found_scale_factor) {
                (true, false) => mapping_by_code(METHOD_LAMBERT_CONIC_CONFORMAL_2SP),
                (false, true) => mapping_by_code(METHOD_LAMBERT_CONIC_CONFORMAL_1SP),
                (true, true) => mapping_by_code(METHOD_LAMBERT_CONIC_CONFORMAL_2SP_MICHIGAN),
                (false, false) => None,
            };
        }

        // the axes tell the Krovak method from Krovak East-North Oriented
        if projection_name.eq_ignore_ascii_case("Krovak")
            && projected_node.count_children_of_name("AXIS") == 2
        {
            let first = projected_node.look_for_child_occurrence("AXIS", 0);
            let second = projected_node.look_for_child_occurrence("AXIS", 1);
            if let (Some(first), Some(second)) = (first, second) {
                let first = self.build_axis(first, units.linear, UnitType::Linear, false, 1)?;
                let second = self.build_axis(second, units.linear, UnitType::Linear, false, 2)?;
                if first.direction == AxisDirection::South
                    && second.direction == AxisDirection::West
                {
                    mapping = mapping_by_code(METHOD_KROVAK);
                }
            }
        }

        let method = match mapping {
            Some(found) => OperationMethod {
                name: found.wkt2_name.to_string(),
                approximate_transverse_mercator: false,
                identifiers: identifiers_of_code(found.epsg_code),
            },
            None => OperationMethod {
                name: projection_name.clone(),
                approximate_transverse_mercator: false,
                identifiers: Vec::new(),
            },
        };
        let mut found_parameters = vec![false; mapping.map_or(0, |found| found.params.len())];

        for child in &projected_node.children {
            if !child.value.eq_ignore_ascii_case("PARAMETER") {
                continue;
            }
            if child.children.len() < 2 {
                return Err(not_enough_children("PARAMETER"));
            }
            let value_text = &child.children[1].value;
            let wkt1_name = strip_quotes(&child.children[0].value);
            let mut parameter_name = wkt1_name.to_string();
            if gdal_3026_hack {
                if parameter_name.eq_ignore_ascii_case("latitude_of_origin") {
                    parameter_name = "standard_parallel_1".to_string();
                } else if parameter_name.eq_ignore_ascii_case("scale_factor") && value_text == "1" {
                    continue;
                }
            }
            let param =
                mapping.and_then(|found| parameter_mapping_from_wkt1(found, &parameter_name));
            let mut identifiers = Vec::new();
            let mercator_2sp_latitude = mapping
                .is_some_and(|found| found.epsg_code == METHOD_MERCATOR_VARIANT_B)
                && parameter_name.eq_ignore_ascii_case("latitude_of_origin");
            if mercator_2sp_latitude {
                // PROJ accepts the illegal latitude_of_origin of some Mercator_2SP
                parameter_name =
                    parameter_name_of_code(PARAMETER_LATITUDE_OF_NATURAL_ORIGIN).to_string();
                identifiers = vec![epsg_identifier(PARAMETER_LATITUDE_OF_NATURAL_ORIGIN)];
            } else if let (Some(found), Some(param)) = (mapping, param) {
                if let Some(index) = found
                    .params
                    .iter()
                    .position(|candidate| std::ptr::eq(*candidate, param))
                {
                    found_parameters[index] = true;
                }
                parameter_name = param.wkt2_name.to_string();
                identifiers = identifiers_of_code(param.epsg_code);
            }
            let value = as_double(value_text).map_err(|_| {
                parse_error(format!("unhandled parameter value type : {value_text}"))
            })?;
            let unit = guess_unit_for_parameter(wkt1_name, units.linear, units.angular);
            parameter_values.push(OperationParameterValue {
                parameter: OperationParameter {
                    name: parameter_name,
                    identifiers,
                },
                value: ParameterValue::Measure(Measure::new(value, unit)),
            });
        }

        if let Some(found) = mapping {
            // PROJ adds a missing scale factor at natural origin as 1, so that 0 does not slip in
            for (index, param) in found.params.iter().enumerate() {
                if !found_parameters[index]
                    && param.epsg_code == PARAMETER_SCALE_FACTOR_AT_NATURAL_ORIGIN
                {
                    parameter_values.push(epsg_parameter(
                        PARAMETER_SCALE_FACTOR_AT_NATURAL_ORIGIN,
                        ParameterValue::Measure(Measure::new(1.0, UnitOfMeasure::scale_unity())),
                    ));
                }
            }
            let hotine = found.epsg_code == METHOD_HOTINE_OBLIQUE_MERCATOR_VARIANT_A
                || found.epsg_code == METHOD_HOTINE_OBLIQUE_MERCATOR_VARIANT_B;
            if hotine {
                // GDAL WKT of Hotine Oblique Mercator can have the azimuth but not the rectified grid angle
                let found_code =
                    |code: i32| {
                        found.params.iter().enumerate().any(|(index, param)| {
                            found_parameters[index] && param.epsg_code == code
                        })
                    };
                if !found_code(PARAMETER_ANGLE_RECTIFIED_TO_SKEW_GRID)
                    && found_code(PARAMETER_AZIMUTH_PROJECTION_CENTRE)
                {
                    let azimuths: Vec<ParameterValue> = parameter_values
                        .iter()
                        .filter(|value| {
                            value.parameter.epsg_code() == PARAMETER_AZIMUTH_PROJECTION_CENTRE
                        })
                        .map(|value| value.value.clone())
                        .collect();
                    for azimuth in azimuths {
                        parameter_values.push(epsg_parameter(
                            PARAMETER_ANGLE_RECTIFIED_TO_SKEW_GRID,
                            azimuth,
                        ));
                    }
                }
            }
        }

        Ok(identified(Conversion {
            name: "unknown".to_string(),
            interpolation_crs: None,
            identifiers: Vec::new(),
            method,
            parameter_values,
        }))
    }

    fn build_base_projected_cs(
        &mut self,
        node: &WktNode,
        conversion_node: &WktNode,
        identifier: Option<&Identifier>,
        projected_name: &str,
    ) -> Result<CoordinateSystem, Error> {
        // the BASEPROJCRS branch of buildProjectedCRS: WKT2 18-010r11 gives a BASEPROJCRS no CS
        if let Some(registered) = identifier.and_then(registered_projected_crs) {
            return Ok(CoordinateSystem::Cartesian(registered.coordinate_system));
        }
        let named = objects_named(NameTable::ProjectedCrs, projected_name, EPSG_NAME_SEARCH);
        if let [row] = named.as_slice() {
            let identifier = Identifier::new(row.code_space, row.code);
            if let Some(registered) = registered_projected_crs(&identifier) {
                return Ok(CoordinateSystem::Cartesian(registered.coordinate_system));
            }
        }
        let conversion = self.build_conversion(
            conversion_node,
            &UnitOfMeasure::metre(),
            &UnitOfMeasure::degree(),
        )?;
        let mut linear_units = conversion
            .parameter_values
            .iter()
            .filter_map(|parameter_value| match &parameter_value.value {
                ParameterValue::Measure(measure) if measure.unit.unit_type == UnitType::Linear => {
                    Some(&measure.unit)
                }
                _ => None,
            });
        if let Some(first) = linear_units.next() {
            if linear_units.all(|unit| unit.has_same_name(first)) {
                return Ok(CoordinateSystem::Cartesian(easting_northing(first)));
            }
        }
        self.build_cs(None, node, &UnitOfMeasure::none())
    }

    fn build_deriving_conversion_and_cs(
        &mut self,
        node: &WktNode,
    ) -> Result<(Conversion, CoordinateSystem), Error> {
        let conversion_node = node
            .look_for_child(&["DERIVINGCONVERSION"])
            .ok_or_else(|| parse_error("Missing DERIVINGCONVERSION node"))?;
        let none = UnitOfMeasure::none();
        let deriving_conversion = self.build_conversion(conversion_node, &none, &none)?;
        let cs_node = node
            .look_for_child(&["CS"])
            .ok_or_else(|| parse_error("Missing CS node"))?;
        let coordinate_system = self.build_cs(Some(cs_node), node, &none)?;
        Ok((deriving_conversion, coordinate_system))
    }

    fn build_derived_geodetic_crs(
        &mut self,
        node: &WktNode,
        base_node: &WktNode,
    ) -> Result<Crs, Error> {
        // WKTParser::Private::buildDerivedGeodeticCRS
        let (deriving_conversion, coordinate_system) =
            self.build_deriving_conversion_and_cs(node)?;
        if let CoordinateSystem::Cartesian(cartesian) = &coordinate_system {
            if cartesian.axes.len() != 3 {
                return Err(parse_error(
                    "Cartesian CS for a GeodeticCRS should have 3 axis",
                ));
            }
        }
        let geocentric_method = matches!(
            method_epsg_code(&deriving_conversion.method),
            METHOD_COORDINATE_FRAME_GEOCENTRIC
                | METHOD_COORDINATE_FRAME_FULL_MATRIX_GEOCENTRIC
                | METHOD_POSITION_VECTOR_GEOCENTRIC
                | METHOD_GEOCENTRIC_TRANSLATION_GEOCENTRIC
                | METHOD_TIME_DEPENDENT_POSITION_VECTOR_GEOCENTRIC
                | METHOD_TIME_DEPENDENT_COORDINATE_FRAME_GEOCENTRIC
        );
        let base_is_geocentric = matches!(coordinate_system, CoordinateSystem::Cartesian(_))
            && geocentric_method
            && is_keyword(&base_node.value, &["BASEGEODCRS"])
            && base_node.look_for_child(&["CS"]).is_none();
        let base_crs = match self.build_geodetic_crs(base_node)? {
            // buildGeodeticCRS with forceGeocentricIfNoCs gives the base CRS a geocentric CS
            GeodeticBaseCrs::Geographic(geographic) if base_is_geocentric => {
                GeodeticBaseCrs::Geodetic(GeodeticCrs {
                    name: geographic.name,
                    identifiers: geographic.identifiers,
                    remarks: geographic.remarks,
                    domains: geographic.domains,
                    deprecated: geographic.deprecated,
                    datum: geographic.datum,
                    coordinate_system: GeodeticCs::Cartesian(geocentric(&UnitOfMeasure::metre())),
                })
            }
            base_crs => base_crs,
        };
        let properties = self.build_properties(node, true)?;
        match coordinate_system {
            CoordinateSystem::Ellipsoidal(ellipsoidal) => {
                let base_crs = match base_crs {
                    GeodeticBaseCrs::Geographic(geographic)
                        if ellipsoidal.axes.len() == 3
                            && geographic.coordinate_system.axes.len() == 2 =>
                    {
                        let name = geographic.name.clone();
                        GeodeticBaseCrs::Geographic(promoted_geographic_crs(
                            geographic,
                            name,
                            axis(
                                "Ellipsoidal height",
                                "h",
                                AxisDirection::Up,
                                &UnitOfMeasure::metre(),
                            ),
                        ))
                    }
                    base_crs => base_crs,
                };
                Ok(Crs::DerivedGeographic(DerivedGeographicCrs {
                    name: properties.name,
                    identifiers: properties.identifiers,
                    remarks: properties.remarks,
                    domains: properties.domains,
                    base_crs: Box::new(base_crs.into()),
                    deriving_conversion,
                    coordinate_system: ellipsoidal,
                }))
            }
            other if is_keyword(&node.value, &["GEOGCRS"]) => Err(parse_error(format!(
                "ellipsoidal CS expected, but found {}",
                other.wkt2_type()
            ))),
            CoordinateSystem::Cartesian(cartesian) => {
                Ok(Crs::DerivedGeodetic(DerivedGeodeticCrs {
                    name: properties.name,
                    identifiers: properties.identifiers,
                    remarks: properties.remarks,
                    domains: properties.domains,
                    base_crs: Box::new(base_crs.into()),
                    deriving_conversion,
                    coordinate_system: GeodeticCs::Cartesian(cartesian),
                }))
            }
            CoordinateSystem::Spherical(spherical) => {
                Ok(Crs::DerivedGeodetic(DerivedGeodeticCrs {
                    name: properties.name,
                    identifiers: properties.identifiers,
                    remarks: properties.remarks,
                    domains: properties.domains,
                    base_crs: Box::new(base_crs.into()),
                    deriving_conversion,
                    coordinate_system: GeodeticCs::Spherical(spherical),
                }))
            }
            other => Err(parse_error(format!(
                "unhandled CS type: {}",
                other.wkt2_type()
            ))),
        }
    }

    fn build_derived_vertical_crs(
        &mut self,
        node: &WktNode,
        base_node: &WktNode,
    ) -> Result<DerivedVerticalCrs, Error> {
        // WKTParser::Private::buildDerivedVerticalCRS
        let base_crs = self.build_vertical_crs(base_node)?;
        let (deriving_conversion, coordinate_system) =
            self.build_deriving_conversion_and_cs(node)?;
        let CoordinateSystem::Vertical(coordinate_system) = coordinate_system else {
            return Err(parse_error(format!(
                "vertical CS expected, but found {}",
                coordinate_system.wkt2_type()
            )));
        };
        let properties = self.build_properties(node, true)?;
        Ok(DerivedVerticalCrs {
            name: properties.name,
            identifiers: properties.identifiers,
            remarks: properties.remarks,
            domains: properties.domains,
            base_crs: Box::new(base_crs),
            deriving_conversion,
            coordinate_system,
        })
    }

    fn build_derived_projected_crs(
        &mut self,
        node: &WktNode,
    ) -> Result<DerivedProjectedCrs, Error> {
        // WKTParser::Private::buildDerivedProjectedCRS
        let base_node = node
            .look_for_child(&["BASEPROJCRS"])
            .ok_or_else(|| not_enough_children("BASEPROJCRS"))?;
        let mut base_crs = self.build_projected_crs(base_node)?;
        let conversion_node = node
            .look_for_child(&["DERIVINGCONVERSION"])
            .ok_or_else(|| not_enough_children("DERIVINGCONVERSION"))?;
        let linear_unit = self.build_unit_in_sub_node(node, UnitType::Unknown)?;
        let angular_unit = base_crs.base_crs.axes()[0].unit.clone();
        let deriving_conversion =
            self.build_conversion(conversion_node, &linear_unit, &angular_unit)?;
        let cs_node = node.look_for_child(&["CS"]);
        if cs_node.is_none() {
            return Err(parse_error("missing CS node"));
        }
        let coordinate_system = self.build_cs(cs_node, node, &UnitOfMeasure::none())?;
        if coordinate_system.axes().len() == 3 && base_crs.coordinate_system.axes.len() == 2 {
            // proj 9.9.0's CRS::promoteTo3D gives the ellipsoidal height the unit of the first axis
            let height_unit = base_crs.coordinate_system.axes[0].unit.clone();
            let name = base_crs.name.clone();
            base_crs = promoted_projected_crs(
                base_crs,
                name,
                axis("Ellipsoidal height", "h", AxisDirection::Up, &height_unit),
            )?;
        }
        let properties = self.build_properties(node, true)?;
        Ok(DerivedProjectedCrs {
            name: properties.name,
            identifiers: properties.identifiers,
            remarks: properties.remarks,
            domains: properties.domains,
            base_crs: Box::new(base_crs),
            deriving_conversion,
            coordinate_system,
        })
    }

    fn build_projected_crs(&mut self, node: &WktNode) -> Result<ProjectedCrs, Error> {
        let conversion_node = node.look_for_child(&["CONVERSION"]);
        let projection_node = node.look_for_child(&["PROJECTION"]);
        if conversion_node.is_none() && projection_node.is_none() {
            return Err(parse_error("missing CONVERSION node"));
        }
        let base_node = node
            .look_for_child(&["BASEGEODCRS", "BASEGEOGCRS", "GEOGCS"])
            .ok_or_else(|| parse_error("Missing BASEGEODCRS / BASEGEOGCRS / GEOGCS node"))?;
        let mut base = self.build_geodetic_crs(base_node)?;
        let mut properties = self.build_properties(node, true)?;
        let cs_node = node.look_for_child(&["CS"]);
        if cs_node.is_none() && !is_keyword(&node.value, &["PROJCS", "BASEPROJCRS"]) {
            return Err(parse_error("missing CS node"));
        }
        let projected_name = node
            .children
            .first()
            .map(|first| strip_quotes(&first.value).to_string())
            .unwrap_or_default();
        let coordinate_system = match (cs_node, conversion_node) {
            (None, Some(conversion_node)) if is_keyword(&node.value, &["BASEPROJCRS"]) => self
                .build_base_projected_cs(
                    node,
                    conversion_node,
                    properties.identifiers.first(),
                    &projected_name,
                )?,
            _ => self.build_cs(cs_node, node, &UnitOfMeasure::none())?,
        };
        let mut cartesian = match coordinate_system {
            CoordinateSystem::Cartesian(cartesian) => Some(cartesian),
            CoordinateSystem::Ellipsoidal(_)
            | CoordinateSystem::Affine(_)
            | CoordinateSystem::Spherical(_)
            | CoordinateSystem::Vertical(_)
            | CoordinateSystem::Ordinal(_)
            | CoordinateSystem::Temporal(_)
            | CoordinateSystem::Parametric(_) => None,
        };

        let etrf2000_pl_cs92 = if self.esri_style {
            projected_name == "ETRF2000-PL_CS92"
                && (base.name() == "GCS_ETRF2000-PL" || base.name() == "ETRF2000-PL")
        } else {
            projected_name == "ETRF2000-PL / CS92" && base.name() == "ETRF2000-PL"
        };
        let national_etrs89 = ((projected_name.starts_with("ETRS89 / ")
            || (self.esri_style && projected_name.starts_with("ETRS_1989_")))
            && base.name() == "ETRS89")
            || projected_name.starts_with("ETRF2000-PL /");
        if etrf2000_pl_cs92 {
            if let Some(epsg_2180) = registered_projected_crs(&epsg_identifier(2180)) {
                properties.name = epsg_2180.name;
                base = *epsg_2180.base_crs;
            }
        } else if national_etrs89
            && let GeodeticBaseCrs::Geographic(geographic) = &base
            && geographic.coordinate_system.axes.len() == 2
        {
            // EPSG v12.025 moved the Norway projected CRSs from ETRS89 to ETRS89-NOR [EUREF89], and later releases other national realizations
            let candidate =
                objects_named(NameTable::ProjectedCrs, &projected_name, EPSG_NAME_SEARCH)
                    .into_iter()
                    .filter(|row| row.name == projected_name)
                    .filter_map(|row| registered_projected_crs(&Identifier::new(EPSG, row.code)))
                    .filter_map(|candidate| match *candidate.base_crs {
                        GeodeticBaseCrs::Geographic(candidate_base) => {
                            Some((candidate.name, candidate_base))
                        }
                        GeodeticBaseCrs::Geodetic(_) => None,
                    })
                    .find(|(_, candidate_base)| {
                        candidate_base.name != geographic.name
                            && candidate_base.is_equivalent_to(
                                &with_datum_alias_resolved(geographic, candidate_base),
                                Criterion::EquivalentExceptAxisOrderGeogcrs,
                            )
                    });
            if let Some((candidate_name, candidate_base)) = candidate {
                properties.name = candidate_name;
                base = GeodeticBaseCrs::Geographic(candidate_base);
            }
        }
        let mut projected_name = projected_name;
        if let (true, Some(cartesian)) = (self.esri_style, &cartesian) {
            if let Some(official) = official_name_from_esri_alias(&projected_name, "projected_crs")
            {
                let mut official_name = official.name.to_string();
                // PROJ issue 2086: the _FIPS_ names of the US survey foot CRSs lack their _Feet suffix
                let us_foot = 12.0 / 39.37;
                if projected_name.contains("_FIPS_")
                    && !projected_name.contains("_Feet")
                    && (cartesian.axes[0].unit.conversion_to_si - us_foot).abs() < 1e-10 * us_foot
                {
                    if let Some(feet) = official_name_from_esri_alias(
                        &format!("{projected_name}_Feet"),
                        "projected_crs",
                    ) {
                        official_name = feet.name.to_string();
                    }
                }
                projected_name = official_name.clone();
                properties.name = official_name;
            }
        }

        let web_mercator_extension = conversion_node.is_none()
            && projection_node.is_some_and(|projection_node| {
                has_web_mercator_proj4_string(node, projection_node)
            });
        let web_mercator_name = is_equivalent_name(&projected_name, "WGS_84_Pseudo_Mercator")
            || is_equivalent_name(&projected_name, "WGS_1984_Web_Mercator");
        if let (true, Some(cartesian)) = (web_mercator_extension || web_mercator_name, &cartesian) {
            self.towgs84_parameters.clear();
            return Ok(pseudo_mercator(properties, cartesian.clone()));
        }

        let (linear_unit, angular_unit) = if conversion_node.is_some() {
            (UnitOfMeasure::metre(), UnitOfMeasure::degree())
        } else {
            (
                self.build_unit_in_sub_node(node, UnitType::Linear)?,
                base.axes()[0].unit.clone(),
            )
        };
        let conversion = match (conversion_node, projection_node) {
            (Some(conversion_node), _) => {
                self.build_conversion(conversion_node, &linear_unit, &angular_unit)?
            }
            (None, Some(projection_node)) => {
                let GeodeticBaseCrs::Geographic(geographic) = &base else {
                    return Err(unsupported(
                        "PROJECTION on a base CRS other than geographic",
                    ));
                };
                self.build_projection(
                    geographic,
                    node,
                    projection_node,
                    &linear_unit,
                    &angular_unit,
                )?
            }
            (None, None) => return Err(parse_error("missing CONVERSION node")),
        };
        let coordinate_system_is_implicit = node.look_for_child(&["AXIS"]).is_none();

        if cs_node.is_none() && node.count_children_of_name("AXIS") == 0 {
            let method_code = method_epsg_code(&conversion.method);
            let values = &conversion.parameter_values;
            let degree = UnitOfMeasure::degree();
            if method_code == METHOD_KROVAK {
                cartesian = Some(CartesianCs {
                    identifiers: Vec::new(),
                    axes: vec![
                        axis("Southing", "", AxisDirection::South, &linear_unit),
                        axis("Westing", "", AxisDirection::West, &linear_unit),
                    ],
                });
            } else if method_code == METHOD_POLAR_STEREOGRAPHIC_VARIANT_A
                || method_code == METHOD_LAMBERT_AZIMUTHAL_EQUAL_AREA
            {
                // ESRI and WKT1 of the UPS CRSs likely use easting, northing rather than EPSG's order
                let latitude_of_origin =
                    parameter_value_in_unit(values, PARAMETER_LATITUDE_OF_NATURAL_ORIGIN, &degree);
                if (latitude_of_origin - 90.0).abs() < 1e-10 {
                    cartesian = Some(north_pole_easting_south_northing_south(&linear_unit));
                } else if (latitude_of_origin + 90.0).abs() < 1e-10 {
                    cartesian = Some(south_pole_easting_north_northing_north(&linear_unit));
                }
            } else if method_code == METHOD_POLAR_STEREOGRAPHIC_VARIANT_B {
                let latitude_of_standard_parallel =
                    parameter_value_in_unit(values, PARAMETER_LATITUDE_STD_PARALLEL, &degree);
                if latitude_of_standard_parallel > 0.0 {
                    cartesian = Some(north_pole_easting_south_northing_south(&linear_unit));
                } else if latitude_of_standard_parallel < 0.0 {
                    cartesian = Some(south_pole_easting_north_northing_north(&linear_unit));
                }
            } else if method_code == METHOD_TRANSVERSE_MERCATOR_SOUTH_ORIENTATED {
                cartesian = Some(CartesianCs {
                    identifiers: Vec::new(),
                    axes: vec![
                        axis("Easting", "Y", AxisDirection::West, &linear_unit),
                        axis("Northing", "X", AxisDirection::South, &linear_unit),
                    ],
                });
            }
        }
        let cartesian = cartesian.ok_or_else(|| parse_error("CS node is not of type Cartesian"))?;

        if let GeodeticBaseCrs::Geographic(base) = &mut base
            && cartesian.axes.len() == 3
            && base.coordinate_system.axes.len() == 2
        {
            // TODO: take the same-named registered 3D CRS as promoteTo3D does with a database, through first_epsg_geographic_crs_named
            base.coordinate_system.axes.push(axis(
                "Ellipsoidal height",
                "h",
                AxisDirection::Up,
                &UnitOfMeasure::metre(),
            ));
            base.coordinate_system.identifiers.clear();
            base.identifiers.clear();
            base.deprecated = false;
        }
        let remarks = match extension_proj4(node) {
            Some(extension) => remarks_with_proj_string_extension(&properties.remarks, &extension),
            None => properties.remarks,
        };
        Ok(ProjectedCrs {
            name: properties.name,
            identifiers: properties.identifiers,
            remarks,
            domains: properties.domains,
            deprecated: properties.deprecated,
            base_crs: Box::new(base),
            conversion,
            coordinate_system: cartesian,
            coordinate_system_is_implicit,
            wkt1_compound_form: None,
        })
    }

    fn build_bound_crs(&mut self, node: &WktNode) -> Result<BoundCrs, Error> {
        let abridged_node = node
            .look_for_child(&["ABRIDGEDTRANSFORMATION"])
            .ok_or_else(|| not_enough_children("ABRIDGEDTRANSFORMATION"))?;
        let method_node = abridged_node
            .look_for_child(&["METHOD"])
            .ok_or_else(|| parse_error("missing METHOD node"))?;
        if method_node.children.is_empty() {
            return Err(not_enough_children("METHOD"));
        }
        let single_crs = |keyword: &str| {
            node.look_for_child(&[keyword])
                .filter(|wrapper| wrapper.children.len() == 1)
                .map(|wrapper| &wrapper.children[0])
                .ok_or_else(|| not_enough_children(keyword))
        };
        let source_crs = self.build_crs(single_crs("SOURCECRS")?)?;
        let target_crs = self.build_crs(single_crs("TARGETCRS")?)?;
        let parameter_values = self.consume_parameters(
            abridged_node,
            true,
            &UnitOfMeasure::none(),
            &UnitOfMeasure::none(),
        )?;
        let transformation_source = bound_crs_transformation_source(&source_crs, &target_crs)
            .map_err(|_| parse_error("Cannot find GeographicCRS or VerticalCRS in sourceCRS"))?;
        let abridged_properties = self.build_properties(abridged_node, true)?;
        let operation_version = abridged_properties.operation_version.clone();
        let (transformation_name, transformation_identifiers) =
            abridged_properties.without_usage(&abridged_node.value)?;
        let (method_name, method_identifiers) = self
            .build_properties(method_node, true)?
            .without_usage(&method_node.value)?;
        let properties = self.build_properties(node, false)?;
        let transformation = transformation_for_bound_crs(Transformation {
            name: transformation_name,
            operation_version,
            identifiers: transformation_identifiers,
            source_crs: Arc::new(transformation_source),
            target_crs: Arc::new(target_crs.clone()),
            method: OperationMethod {
                name: method_name,
                approximate_transverse_mercator: false,
                identifiers: method_identifiers,
            },
            parameter_values,
            remarks: String::new(),
            domains: Vec::new(),
            interpolation_crs: None,
            accuracies: Vec::new(),
            is_inverse_transformation: false,
        })?;
        Ok(BoundCrs {
            name: source_crs.name().to_string(),
            identifiers: properties.identifiers,
            remarks: properties.remarks,
            domains: properties.domains,
            transformation,
            source_crs: Arc::new(source_crs),
            target_crs: Arc::new(target_crs),
        })
    }
}

struct DefaultUnits<'a> {
    linear: &'a UnitOfMeasure,
    angular: &'a UnitOfMeasure,
}

// io.cpp keeps ESRI parameters in a map compared without case, sorted the same way
#[derive(Default)]
struct ParametersByName {
    by_lowercase_name: BTreeMap<String, (String, String)>,
}

impl ParametersByName {
    fn insert(&mut self, name: &str, value: &str) {
        let entry = self
            .by_lowercase_name
            .entry(name.to_ascii_lowercase())
            .or_insert_with(|| (name.to_string(), String::new()));
        entry.1 = value.to_string();
    }

    fn get(&self, name: &str) -> Option<&str> {
        self.by_lowercase_name
            .get(&name.to_ascii_lowercase())
            .map(|(_, value)| value.as_str())
    }

    fn find_equivalent(&self, name: &str) -> Option<&str> {
        self.get(name).or_else(|| {
            self.by_lowercase_name
                .values()
                .find(|(original, _)| are_equivalent_parameters(original, name))
                .map(|(_, value)| value.as_str())
        })
    }
}

fn identifiers_of_code(code: i32) -> Vec<Identifier> {
    if code == 0 {
        Vec::new()
    } else {
        vec![epsg_identifier(code)]
    }
}

fn with_datum_alias_resolved(crs: &GeographicCrs, reference: &GeographicCrs) -> GeographicCrs {
    // IdentifiedObject::hasEquivalentNameToUsingAlias: a datum named by an alias of the reference datum takes its name
    let (GeodeticDatum::ReferenceFrame(frame), GeodeticDatum::ReferenceFrame(reference_frame)) =
        (&crs.datum, &reference.datum)
    else {
        return crs.clone();
    };
    let Some(reference_identifier) = reference_frame.identifiers.first() else {
        return crs.clone();
    };
    let is_alias = geodetic_datum_aliases(reference_identifier)
        .iter()
        .any(|alias| is_equivalent_name(alias, &frame.name));
    if !is_alias {
        return crs.clone();
    }
    let mut resolved = crs.clone();
    if let GeodeticDatum::ReferenceFrame(resolved_frame) = &mut resolved.datum {
        Arc::make_mut(resolved_frame).name = reference_frame.name.clone();
    }
    resolved
}

fn anchor_of(node: &WktNode) -> Option<String> {
    // WKTParser::Private::getAnchor
    node.look_for_child(&["ANCHOR"])
        .filter(|anchor| anchor.children.len() == 1)
        .map(|anchor| strip_quotes(&anchor.children[0].value).to_string())
}

fn anchor_epoch_of(node: &WktNode) -> Result<Option<f64>, Error> {
    // WKTParser::Private::getAnchorEpoch
    match node
        .look_for_child(&["ANCHOREPOCH"])
        .filter(|epoch| epoch.children.len() == 1)
    {
        Some(epoch) => as_double(&epoch.children[0].value).map(Some),
        None => Ok(None),
    }
}

fn navd88_geoid_name(crs_name: &str, compound_geographic_crs_name: Option<&str>) -> Option<String> {
    // the Lidar branch of WKTParser::Private::buildVerticalCRS
    let prefixes = [
        "NAVD88 - ",
        "NAVD88 via ",
        "NAVD88 height - ",
        "NAVD88 height (ftUS) - ",
    ];
    if let Some(rest) = prefixes
        .iter()
        .find_map(|prefix| crs_name.strip_prefix(prefix))
    {
        let end = rest.find([' ', '(']).unwrap_or(rest.len());
        return Some(rest[..end].to_string()).filter(|name| !name.is_empty());
    }
    // vertical CRS names like "Geoid 2012A" under a NAD83 horizontal CRS
    let under_nad83 = compound_geographic_crs_name.is_some_and(|name| name.starts_with("NAD83"));
    if !under_nad83 || !starts_with_ignoring_case(crs_name, "Geoid") {
        return None;
    }
    let squeezed = crs_name.replace(' ', "");
    let bytes = squeezed.as_bytes();
    let year_digits = bytes.len() >= 9
        && starts_with_ignoring_case(&squeezed, "Geoid20")
        && bytes[7].is_ascii_digit()
        && bytes[8].is_ascii_digit();
    if year_digits {
        return Some(format!("Geoid{}", &squeezed[7..]));
    }
    Some(squeezed)
}

fn create_compound_crs(properties: Properties, components: Vec<Crs>) -> Result<CompoundCrs, Error> {
    // CompoundCRS::create
    CompoundCrs::check_components(&components)?;
    Ok(CompoundCrs {
        name: properties.name,
        identifiers: properties.identifiers,
        remarks: properties.remarks,
        domains: properties.domains,
        components,
    })
}

fn properties_named_by_components(components: &[Crs]) -> Properties {
    Properties {
        name: components
            .iter()
            .map(Crs::name)
            .collect::<Vec<_>>()
            .join(" + "),
        identifiers: Vec::new(),
        remarks: String::new(),
        domains: Vec::new(),
        deprecated: false,
        operation_version: None,
    }
}

pub(in crate::iso19111) fn create_compound_crs_named_by_components(
    components: Vec<Crs>,
) -> Result<Crs, Error> {
    create_compound_crs(properties_named_by_components(&components), components).map(Crs::Compound)
}

pub(in crate::iso19111) fn create_compound_crs_lax_named_by_components(
    components: Vec<Crs>,
) -> Result<Crs, Error> {
    create_compound_crs_lax(properties_named_by_components(&components), components)
}

fn promoted_with_wkt1_compound_form(
    horizontal: Crs,
    name: String,
    vertical_axis: CoordinateSystemAxis,
    wkt1_compound_form: Wkt1CompoundForm,
) -> Result<Crs, Error> {
    // CRS::promoteTo3D, then CRS::allowNonConformantWKT1Export or CRS::attachOriginalCompoundCRS
    match horizontal {
        Crs::Geographic(geographic) => Ok(Crs::Geographic(GeographicCrs {
            wkt1_compound_form: Some(wkt1_compound_form),
            ..promoted_geographic_crs(geographic, name, vertical_axis)
        })),
        Crs::Projected(projected) => Ok(Crs::Projected(ProjectedCrs {
            wkt1_compound_form: Some(wkt1_compound_form),
            ..promoted_projected_crs(projected, name, vertical_axis)?
        })),
        Crs::Bound(_) => Err(unsupported("BoundCRS promoted to 3D")),
        _ => Err(unsupported("CompoundCRS promoted to 3D")),
    }
}

fn create_compound_crs_lax(properties: Properties, components: Vec<Crs>) -> Result<Crs, Error> {
    // CompoundCRS::createLax, which turns a horizontal CRS followed by its geographic CRS or by ellipsoidal heights into a 3D CRS
    if let [horizontal, Crs::Geographic(geographic)] = components.as_slice() {
        let horizontal_base = match horizontal {
            Crs::Bound(bound) => &*bound.source_crs,
            other => other,
        };
        let horizontal_geographic = match horizontal_base {
            Crs::Geographic(crs) => Some(crs),
            Crs::Projected(crs) => crs.base_crs.as_geographic(),
            _ => None,
        };
        if let Some(horizontal_geographic) = horizontal_geographic {
            let equivalent = horizontal_geographic
                .is_equivalent_to(&demoted_geographic_crs(geographic), Criterion::Strict);
            if !equivalent {
                return Err(Error::InvalidCompoundCrs(
                    "The 'vertical' geographic CRS is not equivalent to the geographic CRS of the horizontal part".to_string(),
                ));
            }
            // proj 9.9.0's CRS::promoteTo3D gives a projected CRS an ellipsoidal height in the unit of its first axis
            let height_unit = match horizontal {
                Crs::Projected(projected) => projected.coordinate_system.axes[0].unit.clone(),
                _ => UnitOfMeasure::metre(),
            };
            let height = axis("Ellipsoidal height", "h", AxisDirection::Up, &height_unit);
            return promoted_with_wkt1_compound_form(
                horizontal.clone(),
                horizontal.name().to_string(),
                height,
                Wkt1CompoundForm::HorizontalPlusGeographic,
            );
        }
    }
    let ellipsoidal_vertical = match components.as_slice() {
        [_, Crs::Vertical(vertical)] => match &vertical.datum {
            VerticalDatum::ReferenceFrame(frame) if frame.wkt1_datum_type == WKT1_ELLIPSOIDAL => {
                Some(vertical)
            }
            _ => None,
        },
        _ => None,
    };
    let Some(vertical) = ellipsoidal_vertical else {
        return create_compound_crs(properties, components).map(Crs::Compound);
    };
    let height = &vertical.coordinate_system.axes[0];
    let in_metres_up = height.unit.is_equivalent_to(&UnitOfMeasure::metre())
        && height.direction == AxisDirection::Up;
    let mut name = components[0].name().to_string();
    if !in_metres_up {
        name = format!("{name} ({})", vertical.name);
    }
    let vertical_axis = axis("Ellipsoidal height", "h", height.direction, &height.unit);
    let horizontal = components[0].clone();
    let original = create_compound_crs(properties, components)?;
    promoted_with_wkt1_compound_form(
        horizontal,
        name,
        vertical_axis,
        Wkt1CompoundForm::Original(Box::new(original)),
    )
}

fn normalize_axis_name(name: &str) -> String {
    // CoordinateSystemAxis::normalizeAxisName turns the WKT2 "longitude" into EPSG's "Longitude"
    let mut chars = name.chars();
    match chars.next() {
        Some(first) => first.to_ascii_uppercase().to_string() + chars.as_str(),
        None => String::new(),
    }
}

fn alter_angular_unit(cs: &EllipsoidalCs, unit: &UnitOfMeasure) -> EllipsoidalCs {
    // EllipsoidalCS::alterAngularUnit changes the latitude and longitude axes
    let mut axes = cs.axes.clone();
    for axis in axes.iter_mut().take(2) {
        axis.unit = unit.clone();
    }
    EllipsoidalCs {
        identifiers: Vec::new(),
        axes,
    }
}

pub(in crate::iso19111) fn north_pole_easting_south_northing_south(
    unit: &UnitOfMeasure,
) -> CartesianCs {
    CartesianCs {
        identifiers: Vec::new(),
        axes: vec![
            with_meridian(axis("Easting", "E", AxisDirection::South, unit), 90.0),
            with_meridian(axis("Northing", "N", AxisDirection::South, unit), 180.0),
        ],
    }
}

pub(in crate::iso19111) fn south_pole_easting_north_northing_north(
    unit: &UnitOfMeasure,
) -> CartesianCs {
    CartesianCs {
        identifiers: Vec::new(),
        axes: vec![
            with_meridian(axis("Easting", "E", AxisDirection::North, unit), 90.0),
            with_meridian(axis("Northing", "N", AxisDirection::North, unit), 0.0),
        ],
    }
}

fn extension_value<'a>(node: &'a WktNode, extension_name: &str) -> Option<&'a str> {
    let extension = node.look_for_child(&["EXTENSION"])?;
    let [name, value] = extension.children.as_slice() else {
        return None;
    };
    strip_quotes(&name.value)
        .eq_ignore_ascii_case(extension_name)
        .then(|| strip_quotes(&value.value))
}

fn extension_proj4(node: &WktNode) -> Option<String> {
    // WKTParser::Private::getExtensionProj4
    extension_value(node, "PROJ4").map(str::to_string)
}

fn crs_of_extension_proj4(proj_string: &str) -> Result<Option<Crs>, Error> {
    let crs_proj_string = if proj_string.contains(" +type=crs") {
        proj_string.to_string()
    } else {
        format!("{proj_string} +type=crs")
    };
    match Crs::from_proj_string(&crs_proj_string) {
        Ok(crs) => Ok(Some(crs)),
        // io.cpp catches the io::ParsingException of createFromPROJString, which Crs::from_proj_string raises as these
        Err(Error::UnsupportedCrs(_) | Error::Proj { .. }) => Ok(None),
        Err(error) => Err(error),
    }
}

fn projection_parameter<'a>(projected_node: &'a WktNode, name: &str) -> Option<&'a str> {
    // WKTParser::Private::projectionGetParameter
    projected_node
        .children
        .iter()
        .filter(|child| child.value.eq_ignore_ascii_case("PARAMETER") && child.children.len() == 2)
        .find(|child| is_equivalent_name(strip_quotes(&child.children[0].value), name))
        .map(|child| child.children[1].value.as_str())
}

fn has_web_mercator_proj4_string(projected_node: &WktNode, projection_node: &WktNode) -> bool {
    // GDAL WKT1 encodes web mercator as Mercator_1SP with a PROJ4 extension
    let Some(projection_name) = projection_node.children.first() else {
        return false;
    };
    if !is_equivalent_name(strip_quotes(&projection_name.value), "Mercator_1SP")
        || projected_node.count_children_of_name("center_latitude") != 0
    {
        return false;
    }
    let Some(proj_string) = extension_proj4(projected_node) else {
        return false;
    };
    let has = |part: &str| proj_string.contains(part);
    has("+proj=merc")
        && has("+a=6378137")
        && has("+b=6378137")
        && has("+lon_0=0")
        && has("+x_0=0")
        && has("+y_0=0")
        && has("+nadgrids=@null")
        && (!has("+lat_ts=") || has("+lat_ts=0"))
        && (!has("+k=") || has("+k=1"))
        && (!has("+units=") || has("+units=m"))
}

fn pseudo_mercator(properties: Properties, coordinate_system: CartesianCs) -> ProjectedCrs {
    // createPseudoMercator
    let conversion = conversion_from_method_code(
        METHOD_POPULAR_VISUALISATION_PSEUDO_MERCATOR,
        vec![
            Measure::new(0.0, UnitOfMeasure::degree()),
            Measure::new(0.0, UnitOfMeasure::degree()),
            Measure::new(0.0, UnitOfMeasure::metre()),
            Measure::new(0.0, UnitOfMeasure::metre()),
        ],
    );
    ProjectedCrs {
        name: properties.name,
        identifiers: properties.identifiers,
        remarks: properties.remarks,
        domains: properties.domains,
        deprecated: properties.deprecated,
        base_crs: Box::new(GeodeticBaseCrs::Geographic(wgs84_geographic_crs())),
        conversion: Conversion {
            name: "unknown".to_string(),
            ..conversion
        },
        coordinate_system,
        coordinate_system_is_implicit: false,
        wkt1_compound_form: None,
    }
}

fn guess_unit_for_parameter(
    name: &str,
    default_linear_unit: &UnitOfMeasure,
    default_angular_unit: &UnitOfMeasure,
) -> UnitOfMeasure {
    // "scale" comes first because of "Scale factor on pseudo standard parallel"
    let has = |part: &str| contains_ignoring_case(name, part);
    if has("scale") || has("scaling factor") {
        return UnitOfMeasure::scale_unity();
    }
    let angular = [
        "latitude",
        "longitude",
        "meridian",
        "parallel",
        "azimuth",
        "angle",
        "heading",
        "rotation",
    ];
    if angular.iter().any(|part| has(part)) {
        return default_angular_unit.clone();
    }
    if has("easting") || has("northing") || has("height") {
        return default_linear_unit.clone();
    }
    UnitOfMeasure {
        name: String::new(),
        conversion_to_si: 1.0,
        unit_type: UnitType::Unknown,
        code_space: String::new(),
        code: String::new(),
    }
}

fn convert_from_abridged(
    name: &str,
    value: &mut f64,
    epsg_code: i32,
) -> Option<(UnitOfMeasure, i32)> {
    // OperationParameterValue::convertFromAbridged
    let matches =
        |code: i32| epsg_code == code || is_equivalent_name(name, parameter_name_of_code(code));
    for code in [
        PARAMETER_X_AXIS_TRANSLATION,
        PARAMETER_Y_AXIS_TRANSLATION,
        PARAMETER_Z_AXIS_TRANSLATION,
    ] {
        if matches(code) {
            return Some((UnitOfMeasure::metre(), code));
        }
    }
    for code in [
        PARAMETER_X_AXIS_ROTATION,
        PARAMETER_Y_AXIS_ROTATION,
        PARAMETER_Z_AXIS_ROTATION,
    ] {
        if matches(code) {
            return Some((UnitOfMeasure::arc_second(), code));
        }
    }
    if matches(PARAMETER_SCALE_DIFFERENCE) {
        *value = (*value - 1.0) * 1e6;
        return Some((
            UnitOfMeasure::parts_per_million(),
            PARAMETER_SCALE_DIFFERENCE,
        ));
    }
    None
}

fn select_spherical_or_ellipsoidal(
    mapping: &'static MethodMapping,
    base: &GeographicCrs,
) -> &'static MethodMapping {
    let sphere = base.datum.ellipsoid().is_sphere();
    let pick = |spherical: i32, ellipsoidal: i32| {
        mapping_by_code(if sphere { spherical } else { ellipsoidal }).unwrap_or(mapping)
    };
    match mapping.epsg_code {
        METHOD_LAMBERT_CYLINDRICAL_EQUAL_AREA_SPHERICAL | METHOD_LAMBERT_CYLINDRICAL_EQUAL_AREA => {
            pick(
                METHOD_LAMBERT_CYLINDRICAL_EQUAL_AREA_SPHERICAL,
                METHOD_LAMBERT_CYLINDRICAL_EQUAL_AREA,
            )
        }
        METHOD_LAMBERT_AZIMUTHAL_EQUAL_AREA_SPHERICAL | METHOD_LAMBERT_AZIMUTHAL_EQUAL_AREA => {
            pick(
                METHOD_LAMBERT_AZIMUTHAL_EQUAL_AREA_SPHERICAL,
                METHOD_LAMBERT_AZIMUTHAL_EQUAL_AREA,
            )
        }
        METHOD_EQUIDISTANT_CYLINDRICAL_SPHERICAL | METHOD_EQUIDISTANT_CYLINDRICAL => pick(
            METHOD_EQUIDISTANT_CYLINDRICAL_SPHERICAL,
            METHOD_EQUIDISTANT_CYLINDRICAL,
        ),
        _ => mapping,
    }
}

fn polar_stereographic(projected_node: &WktNode, units: &DefaultUnits) -> Option<Conversion> {
    // the Polar_Stereographic branch of buildProjectionStandard
    let mut parameters: BTreeMap<String, Measure> = BTreeMap::new();
    for child in &projected_node.children {
        if !child.value.eq_ignore_ascii_case("PARAMETER") || child.children.len() != 2 {
            continue;
        }
        let name = strip_quotes(&child.children[0].value);
        if let Ok(value) = as_double(&child.children[1].value) {
            let unit = guess_unit_for_parameter(name, units.linear, units.angular);
            parameters.insert(name.to_ascii_lowercase(), Measure::new(value, unit));
        }
    }
    let parameter = |name: &str| {
        parameters
            .get(name)
            .cloned()
            .unwrap_or_else(|| Measure::new(0.0, UnitOfMeasure::none()))
    };
    let latitude_of_origin = parameter("latitude_of_origin");
    let central_meridian = parameter("central_meridian");
    let scale_factor = match parameters.get("scale_factor") {
        Some(measure) if !measure.unit.name.is_empty() => measure.clone(),
        _ => Measure::new(1.0, UnitOfMeasure::scale_unity()),
    };
    let false_easting = parameter("false_easting");
    let false_northing = parameter("false_northing");
    let has_latitude = !latitude_of_origin.unit.name.is_empty();
    let named_unknown = |conversion: Conversion| Conversion {
        name: "unknown".to_string(),
        ..conversion
    };
    if has_latitude && scale_factor.si_value() == 1.0 {
        return Some(named_unknown(conversion_from_method_code(
            METHOD_POLAR_STEREOGRAPHIC_VARIANT_B,
            vec![
                latitude_of_origin,
                central_meridian,
                false_easting,
                false_northing,
            ],
        )));
    }
    let latitude_degrees = latitude_of_origin.convert_to_unit(&UnitOfMeasure::degree());
    if has_latitude && (latitude_degrees.abs() - 90.0).abs() < 1e-10 {
        return Some(named_unknown(conversion_from_method_code(
            METHOD_POLAR_STEREOGRAPHIC_VARIANT_A,
            vec![
                latitude_of_origin,
                central_meridian,
                scale_factor,
                false_easting,
                false_northing,
            ],
        )));
    }
    None
}

pub(crate) struct UtmZone {
    pub(crate) zone: i32,
    pub(crate) north: bool,
}

const PARAMETER_LONGITUDE_OF_ORIGIN: i32 = 8833;

pub(crate) fn utm_zone(conversion: &Conversion) -> Option<UtmZone> {
    // Conversion::isUTM
    if method_epsg_code(&conversion.method) != METHOD_TRANSVERSE_MERCATOR {
        return None;
    }
    let mut latitude_of_origin_is_utm = false;
    let mut scale_factor_is_utm = false;
    let mut false_easting_is_utm = false;
    let mut false_northing_is_utm = false;
    let mut zone = 0;
    let mut north = true;
    for value in &conversion.parameter_values {
        let ParameterValue::Measure(measure) = &value.value else {
            continue;
        };
        let code = value.parameter.epsg_code();
        if code == PARAMETER_LATITUDE_OF_NATURAL_ORIGIN && measure.value.abs() < 1e-10 {
            latitude_of_origin_is_utm = true;
        } else if (code == PARAMETER_LONGITUDE_OF_NATURAL_ORIGIN
            || code == PARAMETER_LONGITUDE_OF_ORIGIN)
            && measure.unit.is_equivalent_to(&UnitOfMeasure::degree())
        {
            let zone_number = (measure.value + 183.0) / 6.0;
            if zone_number > 0.9
                && zone_number < 60.1
                && (zone_number - zone_number.round()).abs() < 1e-10
            {
                zone = zone_number.round() as i32;
            }
        } else if code == PARAMETER_SCALE_FACTOR_AT_NATURAL_ORIGIN
            && measure.unit.is_equivalent_to(&UnitOfMeasure::scale_unity())
            && (measure.value - 0.9996).abs() < 1e-10
        {
            scale_factor_is_utm = true;
        } else if code == PARAMETER_FALSE_EASTING
            && measure.value == 500000.0
            && measure.unit.is_equivalent_to(&UnitOfMeasure::metre())
        {
            false_easting_is_utm = true;
        } else if code == PARAMETER_FALSE_NORTHING
            && measure.unit.is_equivalent_to(&UnitOfMeasure::metre())
        {
            if measure.value.abs() < 1e-10 {
                false_northing_is_utm = true;
                north = true;
            } else if (measure.value - 10000000.0).abs() < 1e-10 {
                false_northing_is_utm = true;
                north = false;
            }
        }
    }
    let is_utm = latitude_of_origin_is_utm
        && zone > 0
        && scale_factor_is_utm
        && false_easting_is_utm
        && false_northing_is_utm;
    is_utm.then_some(UtmZone { zone, north })
}

pub(in crate::iso19111) fn identified(conversion: Conversion) -> Conversion {
    // Conversion::identify names a UTM conversion as EPSG does, with its EPSG code
    let Some(UtmZone { zone, north }) = utm_zone(&conversion) else {
        return conversion;
    };
    let (hemisphere, first_code) = if north { ('N', 16000) } else { ('S', 16100) };
    Conversion {
        name: format!("UTM zone {zone}{hemisphere}"),
        identifiers: vec![epsg_identifier(first_code + zone)],
        ..conversion
    }
}

fn build_projection_from_esri(
    base: &GeographicCrs,
    projected_node: &WktNode,
    projection_node: &WktNode,
    units: &DefaultUnits,
    esri_mapping: &'static EsriMethodMapping,
    parameters: &ParametersByName,
) -> Result<Conversion, Error> {
    // WKTParser::Private::buildProjectionFromESRI
    let mut wkt2_to_esri: BTreeMap<&str, &str> = esri_mapping
        .params
        .iter()
        .filter_map(|param| {
            param
                .wkt2_name
                .map(|wkt2_name| (wkt2_name, param.esri_name))
        })
        .collect();
    let esri_name = strip_quotes(&projection_node.children[0].value);
    let mut method_name = esri_mapping.wkt2_name;
    if esri_name.eq_ignore_ascii_case("Krovak") {
        let projected_name = projected_node
            .children
            .first()
            .map(|first| strip_quotes(&first.value))
            .unwrap_or_default();
        if projected_name.contains("_East_North") {
            method_name = method_name_of_code(METHOD_KROVAK_NORTH_ORIENTED);
        }
    }
    let mut wkt2_mapping = mapping_by_wkt2_name(method_name);
    if esri_name.eq_ignore_ascii_case("Stereographic") {
        let polar = parameters
            .get("Latitude_Of_Origin")
            .and_then(|value| as_double(value).ok())
            .is_some_and(|latitude| latitude.abs() == 90.0);
        if polar {
            wkt2_mapping = mapping_by_code(METHOD_POLAR_STEREOGRAPHIC_VARIANT_A);
        }
    }
    let wkt2_mapping =
        wkt2_mapping.ok_or_else(|| unsupported(&format!("ESRI projection {esri_name}")))?;
    let wkt2_mapping = select_spherical_or_ellipsoidal(wkt2_mapping, base);

    let mut extra_parameters = ParametersByName::default();
    if wkt2_mapping.epsg_code == METHOD_EQUIDISTANT_CYLINDRICAL
        && esri_name.eq_ignore_ascii_case("Plate_Carree")
    {
        // Equidistant Cylindrical expects a latitude of 1st standard parallel, zero for Plate Carree
        wkt2_to_esri.insert(
            parameter_name_of_code(PARAMETER_LATITUDE_1ST_STD_PARALLEL),
            "Standard_Parallel_1",
        );
        extra_parameters.insert("Standard_Parallel_1", "0");
    } else if (wkt2_mapping.epsg_code == METHOD_HOTINE_OBLIQUE_MERCATOR_VARIANT_A
        || wkt2_mapping.epsg_code == METHOD_HOTINE_OBLIQUE_MERCATOR_VARIANT_B)
        && !esri_name.eq_ignore_ascii_case("Rectified_Skew_Orthomorphic_Natural_Origin")
        && !esri_name.eq_ignore_ascii_case("Rectified_Skew_Orthomorphic_Center")
    {
        // ESRI WKT lacks the angle to the skew grid, which takes the azimuth
        wkt2_to_esri.insert(
            parameter_name_of_code(PARAMETER_ANGLE_RECTIFIED_TO_SKEW_GRID),
            "Azimuth",
        );
    }

    let mut parameter_values = Vec::new();
    for param in wkt2_mapping.params {
        let Some(esri_parameter_name) = wkt2_to_esri.get(param.wkt2_name) else {
            continue;
        };
        let value_text = extra_parameters
            .find_equivalent(esri_parameter_name)
            .or_else(|| parameters.find_equivalent(esri_parameter_name));
        let Some(value_text) = value_text else {
            continue;
        };
        let value = as_double(value_text)
            .map_err(|_| parse_error(format!("unhandled parameter value type : {value_text}")))?;
        let unit = guess_unit_for_parameter(param.wkt2_name, units.linear, units.angular);
        parameter_values.push(OperationParameterValue {
            parameter: OperationParameter {
                name: param.wkt2_name.to_string(),
                identifiers: identifiers_of_code(param.epsg_code),
            },
            value: ParameterValue::Measure(Measure::new(value, unit)),
        });
    }
    let name = if esri_name == "Gauss_Kruger" {
        "unknown (Gauss Kruger)"
    } else {
        "unknown"
    };
    Ok(identified(Conversion {
        name: name.to_string(),
        interpolation_crs: None,
        identifiers: Vec::new(),
        method: OperationMethod {
            name: wkt2_mapping.wkt2_name.to_string(),
            approximate_transverse_mercator: false,
            identifiers: identifiers_of_code(wkt2_mapping.epsg_code),
        },
        parameter_values,
    }))
}

fn parse_dynamic(dynamic_node: &WktNode) -> Result<DynamicFrame, Error> {
    // WKTParser::Private::parseDynamic
    let frame_epoch = dynamic_node
        .look_for_child(&["FRAMEEPOCH"])
        .and_then(|epoch| epoch.children.first())
        .ok_or_else(|| parse_error("missing FRAMEEPOCH node"))?;
    let frame_reference_epoch =
        as_double(&frame_epoch.value).map_err(|_| parse_error("Invalid FRAMEEPOCH node"))?;
    let deformation_model_name = dynamic_node
        .look_for_child(&["MODEL", "VELOCITYGRID"])
        .filter(|model| model.children.len() == 1)
        .map(|model| strip_quotes(&model.children[0].value).to_string());
    Ok(DynamicFrame {
        frame_reference_epoch,
        deformation_model_name,
    })
}

fn geodetic_source_of(crs: &Crs) -> Result<Crs, Error> {
    // CRS::extractGeodeticCRS
    match crs {
        Crs::Geographic(geographic) => Ok(Crs::Geographic(geographic.clone())),
        Crs::Geodetic(geodetic) => Ok(Crs::Geodetic(geodetic.clone())),
        Crs::Projected(projected) => Ok(Crs::from((*projected.base_crs).clone())),
        Crs::DerivedProjected(derived) => Ok(Crs::from((*derived.base_crs.base_crs).clone())),
        Crs::DerivedGeographic(_) | Crs::DerivedGeodetic(_) => Ok(crs.clone()),
        Crs::Compound(compound) => compound
            .components
            .iter()
            .find_map(|component| geodetic_source_of(component).ok())
            .ok_or_else(|| {
                parse_error("Cannot find GeodeticCRS in sourceCRS of TOWGS84 transformation")
            }),
        Crs::Bound(_)
        | Crs::Vertical(_)
        | Crs::Engineering(_)
        | Crs::DerivedVertical(_)
        | Crs::Temporal(_)
        | Crs::Parametric(_)
        | Crs::DerivedEngineering(_)
        | Crs::DerivedTemporal(_)
        | Crs::DerivedParametric(_) => Err(parse_error(
            "Cannot find GeodeticCRS in sourceCRS of TOWGS84 transformation",
        )),
    }
}

pub(in crate::iso19111) fn correct_towgs84_rotation_signs(parameters: &mut [f64]) {
    // DatabaseContext::toWGS84AutocorrectWrongValues negates rotations copied from a coordinate frame operation, since TOWGS84 is position vector
    let &mut [
        x,
        y,
        z,
        rotation_x,
        rotation_y,
        rotation_z,
        scale_difference,
    ] = parameters
    else {
        return;
    };
    if [rotation_x, rotation_y, rotation_z] == [0.0; 3] {
        return;
    }
    let given = Towgs84Values {
        translation: [x, y, z],
        rotation: [rotation_x, rotation_y, rotation_z],
        scale_difference,
    };
    let negated = Towgs84Values {
        rotation: given.rotation.map(|angle| -angle),
        ..given
    };
    let copied_from_coordinate_frame = given
        .are_registered_with(METHOD_COORDINATE_FRAME_GEOGRAPHIC_2D)
        && !given.are_registered_with(METHOD_POSITION_VECTOR_GEOGRAPHIC_2D)
        && !negated.are_registered_with(METHOD_COORDINATE_FRAME_GEOGRAPHIC_2D)
        && !negated.are_registered_with(METHOD_POSITION_VECTOR_GEOGRAPHIC_2D);
    if copied_from_coordinate_frame {
        parameters[3..6].copy_from_slice(&negated.rotation);
    }
}

#[derive(Clone, Copy)]
struct Towgs84Values {
    translation: [f64; 3],
    rotation: [f64; 3],
    scale_difference: f64,
}

impl Towgs84Values {
    fn are_registered_with(&self, method_code: i32) -> bool {
        const EPSG_METRE: u32 = 9001;
        const EPSG_ARC_SECOND: u32 = 9104;
        const EPSG_PARTS_PER_MILLION: u32 = 9202;
        let close =
            |registered: f64, value: f64| (registered - value).abs() <= 1e-8 * registered.abs();
        let all_close = |registered: [f64; 3], values: [f64; 3]| {
            registered
                .into_iter()
                .zip(values)
                .all(|(registered, value)| close(registered, value))
        };
        registry::coordinate_operations().iter().any(|operation| {
            let OperationKind::HelmertTransformation(helmert) = &operation.kind else {
                return false;
            };
            let (Some(rotation), Some(scale_difference)) =
                (helmert.rotation, helmert.scale_difference)
            else {
                return false;
            };
            u32::try_from(method_code) == Ok(helmert.method.code)
                && helmert.translation.unit_code == EPSG_METRE
                && rotation.unit_code == EPSG_ARC_SECOND
                && scale_difference.unit_code == EPSG_PARTS_PER_MILLION
                && all_close(helmert.translation.values, self.translation)
                && all_close(rotation.values, self.rotation)
                && close(scale_difference.value, self.scale_difference)
        })
    }
}

pub(in crate::iso19111) fn bound_crs_from_towgs84(
    base: Crs,
    parameters: &[f64],
) -> Result<BoundCrs, Error> {
    // BoundCRS::createFromTOWGS84 and Transformation::createTOWGS84, three geocentric translations or seven position vector parameters
    let source = geodetic_source_of(&base)?;
    let translations_only = match parameters.len() {
        3 => true,
        7 => false,
        _ => {
            return Err(parse_error(
                "Invalid number of elements in TOWGS84Parameters",
            ));
        }
    };
    // getTransformationType takes a spherical planetocentric CRS as a geographic 2D one
    let geographic_2d = match &source {
        Crs::Geographic(geographic) => geographic.coordinate_system.axes.len() == 2,
        Crs::Geodetic(geodetic) => geodetic.is_spherical_planetocentric(),
        _ => false,
    };
    let (target, method_code) = match (&source, translations_only) {
        (_, false) if geographic_2d => (
            Crs::Geographic(wgs84_geographic_crs()),
            METHOD_POSITION_VECTOR_GEOGRAPHIC_2D,
        ),
        (_, true) if geographic_2d => (
            Crs::Geographic(wgs84_geographic_crs()),
            METHOD_GEOCENTRIC_TRANSLATION_GEOGRAPHIC_2D,
        ),
        (Crs::Geodetic(_), false) => (
            Crs::Geodetic(wgs84_geocentric_crs()),
            METHOD_POSITION_VECTOR_GEOCENTRIC,
        ),
        (Crs::Geodetic(_), true) => (
            Crs::Geodetic(wgs84_geocentric_crs()),
            METHOD_GEOCENTRIC_TRANSLATION_GEOCENTRIC,
        ),
        (_, false) => (
            Crs::Geographic(wgs84_geographic_crs()),
            METHOD_POSITION_VECTOR_GEOGRAPHIC_3D,
        ),
        (_, true) => (
            Crs::Geographic(wgs84_geographic_crs()),
            METHOD_GEOCENTRIC_TRANSLATION_GEOGRAPHIC_3D,
        ),
    };
    let units = [
        (PARAMETER_X_AXIS_TRANSLATION, UnitOfMeasure::metre()),
        (PARAMETER_Y_AXIS_TRANSLATION, UnitOfMeasure::metre()),
        (PARAMETER_Z_AXIS_TRANSLATION, UnitOfMeasure::metre()),
        (PARAMETER_X_AXIS_ROTATION, UnitOfMeasure::arc_second()),
        (PARAMETER_Y_AXIS_ROTATION, UnitOfMeasure::arc_second()),
        (PARAMETER_Z_AXIS_ROTATION, UnitOfMeasure::arc_second()),
        (
            PARAMETER_SCALE_DIFFERENCE,
            UnitOfMeasure::parts_per_million(),
        ),
    ];
    let parameter_values = units
        .into_iter()
        .zip(parameters)
        .map(|((code, unit), value)| {
            epsg_parameter(code, ParameterValue::Measure(Measure::new(*value, unit)))
        })
        .collect();
    let transformation = Transformation {
        name: format!("Transformation from {} to WGS84", source.name()),
        identifiers: Vec::new(),
        source_crs: Arc::new(source),
        target_crs: Arc::new(target.clone()),
        method: epsg_method(method_code),
        parameter_values,
        remarks: String::new(),
        domains: Vec::new(),
        interpolation_crs: None,
        accuracies: Vec::new(),
        is_inverse_transformation: false,
        operation_version: None,
    };
    Ok(BoundCrs {
        name: base.name().to_string(),
        identifiers: Vec::new(),
        remarks: String::new(),
        domains: Vec::new(),
        source_crs: Arc::new(base),
        target_crs: Arc::new(target),
        transformation,
    })
}

const GREENWICH_PRIME_MERIDIAN_SUFFIX: &str = " (with Greenwich prime meridian)";

pub(in crate::iso19111) fn datum_with_greenwich_prime_meridian(
    datum: &GeodeticDatum,
) -> GeodeticDatum {
    let frame = match datum {
        GeodeticDatum::ReferenceFrame(frame) => (**frame).clone(),
        GeodeticDatum::Ensemble(ensemble) => ensemble.as_datum(),
    };
    GeodeticDatum::ReferenceFrame(Arc::new(GeodeticReferenceFrame {
        name: format!("{}{GREENWICH_PRIME_MERIDIAN_SUFFIX}", frame.name),
        identifiers: Vec::new(),
        remarks: String::new(),
        domains: Vec::new(),
        anchor: None,
        anchor_epoch: None,
        ellipsoid: frame.ellipsoid,
        prime_meridian: PrimeMeridian::greenwich(),
        dynamic: None,
    }))
}

pub(in crate::iso19111) fn bound_crs_from_nadgrids(
    base: Crs,
    filename: String,
) -> Result<BoundCrs, Error> {
    // BoundCRS::createFromNadgrids
    let source = match base.extract_geographic_crs() {
        None => base.clone(),
        Some(geographic) => {
            let prime_meridian = match geographic.datum() {
                GeodeticDatum::ReferenceFrame(frame) => frame.prime_meridian.clone(),
                GeodeticDatum::Ensemble(ensemble) => ensemble.members[0].prime_meridian.clone(),
            };
            if prime_meridian.longitude.si_value() == 0.0 {
                geographic.to_crs()
            } else {
                Crs::Geographic(GeographicCrs {
                    name: format!("{}{GREENWICH_PRIME_MERIDIAN_SUFFIX}", geographic.name()),
                    identifiers: Vec::new(),
                    remarks: String::new(),
                    domains: Vec::new(),
                    deprecated: false,
                    datum: datum_with_greenwich_prime_meridian(geographic.datum()),
                    coordinate_system: EllipsoidalCs::latitude_longitude(&UnitOfMeasure::degree()),
                    coordinate_system_is_implicit: false,
                    wkt1_compound_form: None,
                })
            }
        }
    };
    let target = Crs::Geographic(wgs84_geographic_crs());
    let transformation = Transformation {
        name: format!("{} to WGS84", source.name()),
        identifiers: Vec::new(),
        source_crs: Arc::new(source),
        target_crs: Arc::new(target.clone()),
        method: epsg_method(METHOD_NTV2),
        parameter_values: vec![epsg_parameter(
            PARAMETER_LATITUDE_LONGITUDE_DIFFERENCE_FILE,
            ParameterValue::Filename(filename),
        )],
        remarks: String::new(),
        domains: Vec::new(),
        interpolation_crs: None,
        accuracies: Vec::new(),
        is_inverse_transformation: false,
        operation_version: None,
    };
    Ok(BoundCrs {
        name: base.name().to_string(),
        identifiers: Vec::new(),
        remarks: String::new(),
        domains: Vec::new(),
        source_crs: Arc::new(base),
        target_crs: Arc::new(target),
        transformation,
    })
}

pub(in crate::iso19111) fn bound_crs_from_geoid_grids(
    source: Crs,
    transformation_source: Crs,
    hub: Crs,
    geoid_grids: String,
) -> BoundCrs {
    // Transformation::createGravityRelatedHeightToGeographic3D in a BoundCRS
    let hub = Arc::new(hub);
    BoundCrs {
        name: source.name().to_string(),
        identifiers: Vec::new(),
        remarks: String::new(),
        domains: Vec::new(),
        source_crs: Arc::new(source),
        target_crs: hub.clone(),
        transformation: Transformation {
            name: format!(
                "{} to {} ellipsoidal height",
                transformation_source.name(),
                hub.name()
            ),
            identifiers: Vec::new(),
            source_crs: Arc::new(transformation_source),
            target_crs: hub,
            method: OperationMethod {
                name: HEIGHT_TO_GEOGRAPHIC_3D.to_string(),
                approximate_transverse_mercator: false,
                identifiers: Vec::new(),
            },
            parameter_values: vec![epsg_parameter(
                PARAMETER_GEOID_CORRECTION_FILENAME,
                ParameterValue::Filename(geoid_grids),
            )],
            remarks: String::new(),
            domains: Vec::new(),
            interpolation_crs: None,
            accuracies: Vec::new(),
            is_inverse_transformation: false,
            operation_version: None,
        },
    }
}

pub(in crate::iso19111) fn is_epsg_code_for_interpolation_parameter(
    parameter: &OperationParameter,
) -> bool {
    // isEPSGCodeForInterpolationParameter
    let code = parameter.epsg_code();
    parameter.name == "EPSG code for Interpolation CRS"
        || code == PARAMETER_EPSG_CODE_FOR_INTERPOLATION_CRS
        || parameter.name == "EPSG code for Horizontal CRS"
        || code == PARAMETER_EPSG_CODE_FOR_HORIZONTAL_CRS
}

pub(in crate::iso19111) fn interpolation_crs_from_epsg_code_parameter(
    parameter_values: &mut Vec<OperationParameterValue>,
) -> Result<Option<Arc<Crs>>, Error> {
    // dealWithEPSGCodeForInterpolationCRSParameter, which reads 0 from a value that is not an integer
    let mut resolved = None;
    for (index, parameter_value) in parameter_values.iter().enumerate() {
        if !is_epsg_code_for_interpolation_parameter(&parameter_value.parameter) {
            continue;
        }
        let code = match parameter_value.value {
            ParameterValue::Integer(code) => code,
            ParameterValue::Measure(_) | ParameterValue::Filename(_) | ParameterValue::Text(_) => 0,
        };
        // createGeographicCRS raises for a code that is not a geographic CRS, inside PROJ's try/catch
        match u32::try_from(code).map(create_coordinate_reference_system) {
            Ok(Ok(Crs::Geographic(crs))) => {
                resolved = Some((index, crs));
                break;
            }
            Ok(Ok(_) | Err(Error::NoSuchAuthorityCode { .. } | Error::Factory { .. })) | Err(_) => {
            }
            Ok(Err(error)) => return Err(error),
        }
    }
    let Some((index, crs)) = resolved else {
        return Ok(None);
    };
    parameter_values.remove(index);
    Ok(Some(Arc::new(Crs::Geographic(crs))))
}

// Transformation::isGeographic3DToGravityRelatedHeight's EPSG method codes
const GEOGRAPHIC_3D_TO_GRAVITY_RELATED_HEIGHT_METHODS: &[&str] = &[
    "1025", "1030", "1045", "1047", "1048", "1050", "1059", "1088", "1060", "1072", "1073", "1081",
    "1083", "1089", "1090", "1091", "1092", "1093", "1094", "1095", "1096", "1097", "1098", "1100",
    "1103", "1105", "1109", "1110", "1115", "1118", "1122", "1124", "1126", "1127", "1128", "1135",
    "9661", "9662", "9663", "9664", "9665", "9635",
];

fn is_geographic_3d_to_gravity_related_height(method: &OperationMethod) -> bool {
    // Transformation::isGeographic3DToGravityRelatedHeight with allowInverse
    let name = "Geographic3D to GravityRelatedHeight";
    let named = starts_with_ignoring_case(&method.name, name)
        || starts_with_ignoring_case(&method.name, &format!("Inverse of {name}"));
    named
        || method.identifiers.iter().any(|identifier| {
            let epsg = identifier.code_space.eq_ignore_ascii_case(EPSG)
                || identifier.code_space.eq_ignore_ascii_case("INVERSE(EPSG)");
            epsg && GEOGRAPHIC_3D_TO_GRAVITY_RELATED_HEIGHT_METHODS
                .contains(&identifier.code.as_str())
        })
}

const PARAMETER_GEOID_CORRECTION_FILENAME: i32 = 8666;

pub(in crate::iso19111) fn transformation_for_bound_crs(
    mut transformation: Transformation,
) -> Result<Transformation, Error> {
    // buildTransformationForBoundCRS, given the transformation read from the abridged node
    transformation.interpolation_crs =
        interpolation_crs_from_epsg_code_parameter(&mut transformation.parameter_values)?;
    // in a BoundCRS the geoid model runs from the vertical CRS to the geographic one, against EPSG's direction
    let reversed = is_geographic_3d_to_gravity_related_height(&transformation.method)
        && matches!(*transformation.source_crs, Crs::Vertical(_))
        && matches!(*transformation.target_crs, Crs::Geographic(_));
    let geoid_file = parameter_value_by_name_or_code(
        &transformation.parameter_values,
        parameter_name_of_code(PARAMETER_GEOID_CORRECTION_FILENAME),
        PARAMETER_GEOID_CORRECTION_FILENAME,
    );
    let file_name = match geoid_file {
        Some(ParameterValue::Filename(file_name)) if reversed => file_name.clone(),
        _ => return Ok(transformation),
    };
    Ok(Transformation {
        method: OperationMethod {
            name: HEIGHT_TO_GEOGRAPHIC_3D.to_string(),
            approximate_transverse_mercator: false,
            identifiers: Vec::new(),
        },
        parameter_values: vec![epsg_parameter(
            PARAMETER_GEOID_CORRECTION_FILENAME,
            ParameterValue::Filename(file_name),
        )],
        ..transformation
    })
}
