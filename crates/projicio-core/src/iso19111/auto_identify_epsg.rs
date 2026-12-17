// adapted from GDAL ogr/ogr_fromepsg.cpp AutoIdentifyEPSG and ogr/ogrspatialreference.cpp GetEPSGGeogCS and GetUTMZone (MIT), see LICENSES/GDAL-MIT.txt

use std::sync::Arc;

use super::common::leading_integer;
use super::coordinate_system::AxisDirection;
use super::crs::{BoundCrs, Crs, GeodeticBaseCrs, GeographicCrs, ProjectedCrs};
use super::geokeys::DEGREE_IN_RADIANS;
use super::wkt::{
    UtmZone, WktDialect, WktNode, as_double, canonicalize_name, demoted_projected_crs,
    epsg_identifier, strip_quotes,
};
use crate::Error;
use crate::operation_factory::records_named_ignoring_ascii_case;
use crate::registry::ObjectNameTable;

struct GdalNodeTree {
    root: WktNode,
    nodes_are_wkt2: bool,
}

fn gdal_node_tree(crs: &Crs) -> Result<Option<GdalNodeTree>, Error> {
    // OGRSpatialReference::Private::refreshRootFromProjObj builds the tree from WKT2 when proj_as_wkt gives no WKT1, and has none when it gives neither
    let (wkt, nodes_are_wkt2) = match crs.to_non_strict_wkt_with_axes(WktDialect::Wkt1Gdal) {
        Ok(wkt) => (wkt, false),
        Err(Error::UnsupportedWkt(_)) => {
            match crs.to_non_strict_wkt_with_axes(WktDialect::Wkt2_2019) {
                Ok(wkt) => (wkt, true),
                Err(Error::UnsupportedWkt(_)) => return Ok(None),
                Err(error) => return Err(error),
            }
        }
        Err(error) => return Err(error),
    };
    Ok(Some(GdalNodeTree {
        root: WktNode::parse(&wkt)?,
        nodes_are_wkt2,
    }))
}

fn node_named<'a>(node: &'a WktNode, name: &str) -> Option<&'a WktNode> {
    // OGR_SRSNode::GetNode checks the node, then its children, then each child's subtree, and skips leaves
    let is_named = |candidate: &WktNode| {
        !candidate.children.is_empty() && candidate.value.eq_ignore_ascii_case(name)
    };
    if is_named(node) {
        return Some(node);
    }
    node.children
        .iter()
        .find(|child| is_named(child))
        .or_else(|| {
            node.children
                .iter()
                .find_map(|child| node_named(child, name))
        })
}

impl GdalNodeTree {
    fn node(&self, path: &str) -> Option<&WktNode> {
        // OGRSpatialReference::GetAttrNode searches for each part of the path below the node the previous part found
        path.split('|').try_fold(&self.root, node_named)
    }

    fn value(&self, path: &str) -> Option<&str> {
        // OGRSpatialReference::GetAttrValue reads PROJECTION from the METHOD node of a WKT2 tree
        let node = match self.node(path) {
            None if self.nodes_are_wkt2 && path == "PROJECTION" => self.node("METHOD")?,
            node => node?,
        };
        node.children
            .first()
            .map(|child| strip_quotes(&child.value))
    }

    fn authority(&self, path: &str) -> Option<(&str, &str)> {
        // OGRSpatialReference::GetAuthorityName and GetAuthorityCode for a key that is not the CRS's own type
        let authority = self.node(path)?.look_for_child(&["AUTHORITY"])?;
        let [name, code, ..] = authority.children.as_slice() else {
            return None;
        };
        Some((strip_quotes(&name.value), strip_quotes(&code.value)))
    }

    fn epsg_code(&self, path: &str) -> Option<i32> {
        // gdal takes an EPSG authority code through atoi
        let (name, code) = self.authority(path)?;
        name.eq_ignore_ascii_case("EPSG")
            .then(|| leading_integer(code).unwrap_or(0))
    }

    fn projection_parameter(&self, name: &str) -> Result<Option<f64>, Error> {
        // OGRSpatialReference::GetProjParm and FindProjParm, with FindProjParm's similar names
        let Some(projection) = self.node(if self.nodes_are_wkt2 {
            "CONVERSION"
        } else {
            "PROJCS"
        }) else {
            return Ok(None);
        };
        let find = |wanted: &str| {
            projection.children.iter().find_map(|child| {
                let [parameter_name, value, ..] = child.children.as_slice() else {
                    return None;
                };
                (child.value.eq_ignore_ascii_case("PARAMETER")
                    && strip_quotes(&parameter_name.value).eq_ignore_ascii_case(wanted))
                .then_some(value)
            })
        };
        // FindProjParm takes the tree as WKT2 when a METHOD node holds more than its name
        let has_wkt2_method = projection
            .children
            .iter()
            .any(|child| child.children.len() >= 2 && child.value.eq_ignore_ascii_case("METHOD"));
        let similar_names: &[&str] = match (name, has_wkt2_method) {
            ("latitude_of_origin", true) => &[
                "Latitude of natural origin",
                "Latitude of projection centre",
            ],
            ("latitude_of_origin", false) => &["latitude_of_center"],
            ("central_meridian", true) => &[
                "Longitude of natural origin",
                "Longitude of projection centre",
            ],
            ("central_meridian", false) => &["longitude_of_center", "longitude_of_origin"],
            _ => &[],
        };
        let value = find(name).or_else(|| similar_names.iter().find_map(|&similar| find(similar)));
        value
            .map(|value| as_double(strip_quotes(&value.value)))
            .transpose()
    }
}

fn first_geographic_2d_crs_epsg_code(name: &str) -> Option<i32> {
    // proj_create_from_name over every authority with approximateMatch false and a limit of one result, as GetEPSGGeogCS calls it
    let (searched, deprecated_only) = match name.strip_suffix(" (deprecated)") {
        Some(searched) => (searched, true),
        None => (name, false),
    };
    if canonicalize_name(searched).len() <= 1 {
        return None;
    }
    // ORDER BY deprecated, is_alias, length(name), name LIMIT 1
    let first = records_named_ignoring_ascii_case(ObjectNameTable::Geographic2dCrs, searched)
        .filter(|record| record.deprecated || !deprecated_only)
        .min_by_key(|record| {
            (
                record.deprecated,
                record.is_alias,
                record.name.chars().count(),
                record.name,
            )
        })?;
    first
        .auth_name
        .eq_ignore_ascii_case("EPSG")
        .then(|| leading_integer(first.code).unwrap_or(0))
}

fn epsg_geographic_crs_code(
    tree: Option<&GdalNodeTree>,
    geographic: &GeographicCrs,
) -> Result<Option<i32>, Error> {
    // OGRSpatialReference::GetEPSGGeogCS without its check for a GEOGCS code, which AutoIdentifyEPSG makes before calling it
    if geographic.coordinate_system.axes[0].direction != AxisDirection::North {
        return Ok(None);
    }
    let own_names = tree.and_then(|tree| Some((tree, tree.value("GEOGCS")?, tree.value("DATUM")?)));
    let geographic_tree;
    let (names_tree, crs_name, datum_name) = match own_names {
        Some(found) => found,
        None => {
            // GetEPSGGeogCS reads the names from the geographic CRS alone when the CRS's tree has no GEOGCS or DATUM
            geographic_tree = gdal_node_tree(&Crs::Geographic(geographic.clone()))?;
            let Some(tree) = &geographic_tree else {
                return Ok(None);
            };
            let (Some(crs_name), Some(datum_name)) = (tree.value("GEOGCS"), tree.value("DATUM"))
            else {
                return Ok(None);
            };
            (tree, crs_name, datum_name)
        }
    };

    if let Some(code) = first_geographic_2d_crs_epsg_code(crs_name) {
        return Ok(Some(code));
    }

    let mentions = |text: &str| crs_name.contains(text) || datum_name.contains(text);
    let is_wgs =
        mentions("WGS") || mentions("World Geodetic System") || mentions("World_Geodetic_System");
    let is_nad = mentions("NAD") || mentions("North American") || mentions("North_American");
    if is_wgs && mentions("84") {
        return Ok(Some(4326));
    }
    if is_wgs && mentions("72") {
        return Ok(Some(4322));
    }
    if is_nad && mentions("83") {
        return Ok(Some(4269));
    }
    if is_nad && mentions("27") {
        return Ok(Some(4267));
    }

    let on_greenwich = geographic
        .datum
        .as_reference_frame()
        .prime_meridian
        .longitude
        .si_value()
        == 0.0;
    let datum_code = names_tree
        .epsg_code("GEOGCS|DATUM")
        .filter(|code| on_greenwich && (6000..=6999).contains(code));
    Ok(datum_code.map(|code| code - 2000))
}

struct ProjectionParameters<'a> {
    tree: &'a GdalNodeTree,
    degrees_per_angular_unit: f64,
    metres_per_linear_unit: f64,
}

fn projection_parameters<'a>(
    tree: &'a GdalNodeTree,
    crs: &ProjectedCrs,
) -> ProjectionParameters<'a> {
    // OGRSpatialReference::GetNormInfo
    let degrees = crs.base_crs.axes()[0].unit.conversion_to_si / DEGREE_IN_RADIANS;
    ProjectionParameters {
        tree,
        degrees_per_angular_unit: if (degrees - 1.0).abs() < 1e-9 {
            1.0
        } else {
            degrees
        },
        metres_per_linear_unit: crs.coordinate_system.axes[0].unit.conversion_to_si,
    }
}

impl ProjectionParameters<'_> {
    fn scale_factor(&self) -> Result<f64, Error> {
        // OGRSpatialReference::GetProjParm with the default of 1 AutoIdentifyEPSG and GetUTMZone pass
        Ok(self
            .tree
            .projection_parameter("scale_factor")?
            .unwrap_or(1.0))
    }

    fn in_degrees(&self, name: &str) -> Result<f64, Error> {
        // OGRSpatialReference::GetNormProjParm with the default of 0 AutoIdentifyEPSG and GetUTMZone pass
        Ok(self
            .tree
            .projection_parameter(name)?
            .map_or(0.0, |value| value * self.degrees_per_angular_unit))
    }

    fn in_metres(&self, name: &str) -> Result<f64, Error> {
        Ok(self
            .tree
            .projection_parameter(name)?
            .map_or(0.0, |value| value * self.metres_per_linear_unit))
    }
}

fn utm_zone(crs: &ProjectedCrs, tree: Option<&GdalNodeTree>) -> Result<Option<UtmZone>, Error> {
    // OGRSpatialReference::GetUTMZone, which reads a projected 3D CRS through DemoteTo2D
    if crs.coordinate_system.axes.len() == 3 {
        let demoted = demoted_projected_crs(crs);
        let demoted_tree = gdal_node_tree(&Crs::Projected(demoted.clone()))?;
        return utm_zone(&demoted, demoted_tree.as_ref());
    }
    let Some(tree) = tree else {
        return Ok(None);
    };
    let is_transverse_mercator = tree
        .value("PROJECTION")
        .is_some_and(|name| name.eq_ignore_ascii_case("Transverse_Mercator"));
    if !is_transverse_mercator {
        return Ok(None);
    }
    let parameters = projection_parameters(tree, crs);
    if parameters.in_degrees("latitude_of_origin")? != 0.0
        || parameters.scale_factor()? != 0.9996
        || (parameters.in_metres("false_easting")? - 500000.0).abs() > 0.001
    {
        return Ok(None);
    }
    let false_northing = parameters.in_metres("false_northing")?;
    if false_northing != 0.0 && (false_northing - 10000000.0).abs() > 0.001 {
        return Ok(None);
    }
    let central_meridian = parameters.in_degrees("central_meridian")?;
    let zone = (central_meridian + 186.0) / 6.0;
    if !(-177.00001..=177.000001).contains(&central_meridian)
        || zone.is_nan()
        || (zone - zone.trunc() - 0.5).abs() > 0.00001
    {
        return Ok(None);
    }
    Ok(Some(UtmZone {
        zone: zone as i32,
        north: false_northing == 0.0,
    }))
}

fn projected_crs_epsg_code(
    crs: &ProjectedCrs,
    tree: Option<&GdalNodeTree>,
) -> Result<Option<i32>, Error> {
    // the PROJCS half of AutoIdentifyEPSG, which reads the GEOGCS code the GEOGCS half sets
    let geographic_code = tree.and_then(|tree| tree.epsg_code("PROJCS|GEOGCS"));
    if let Some(UtmZone { zone, north }) = utm_zone(crs, tree)? {
        return Ok(match geographic_code {
            Some(4326) => Some(zone + if north { 32600 } else { 32700 }),
            Some(4267) if (3..=22).contains(&zone) && north => Some(26700 + zone),
            Some(4269) if (3..=23).contains(&zone) && north => Some(26900 + zone),
            Some(4322) => Some(zone + if north { 32200 } else { 32300 }),
            _ => None,
        });
    }
    let Some(tree) = tree else {
        return Ok(None);
    };
    let is_polar_stereographic = tree
        .value("PROJECTION")
        .is_some_and(|name| name.eq_ignore_ascii_case("Polar_Stereographic"));
    if !is_polar_stereographic || geographic_code != Some(4326) {
        return Ok(None);
    }
    let parameters = projection_parameters(tree, crs);
    let latitude_of_origin = parameters.in_degrees("latitude_of_origin")?;
    let is_epsg_polar_stereographic = (latitude_of_origin.abs() - 71.0).abs() < 1e-15
        && parameters.in_degrees("central_meridian")?.abs() < 1e-15
        && (parameters.scale_factor()? - 1.0).abs() < 1e-15
        && parameters.in_metres("false_easting")?.abs() < 1e-15
        && parameters.in_metres("false_northing")?.abs() < 1e-15
        && (parameters.metres_per_linear_unit - 1.0).abs() < 1e-15;
    if !is_epsg_polar_stereographic {
        return Ok(None);
    }
    Ok(Some(if latitude_of_origin > 0.0 { 3995 } else { 3031 }))
}

fn identified_geographic(crs: &GeographicCrs) -> Result<GeographicCrs, Error> {
    let mut identified = crs.clone();
    // GetAuthorityCode("GEOGCS") of a geographic CRS reads its first identifier
    if !crs.identifiers.is_empty() {
        return Ok(identified);
    }
    let tree = gdal_node_tree(&Crs::Geographic(crs.clone()))?;
    if let Some(code) = epsg_geographic_crs_code(tree.as_ref(), crs)? {
        identified.identifiers = vec![epsg_identifier(code)];
    }
    Ok(identified)
}

fn identified_projected(crs: &ProjectedCrs) -> Result<ProjectedCrs, Error> {
    let mut identified = crs.clone();
    let mut tree = gdal_node_tree(&Crs::Projected(crs.clone()))?;
    let has_geographic_code = tree.as_ref().is_some_and(|tree| {
        tree.authority("GEOGCS").is_some() || tree.node("PROJCRS|BASEGEOGCRS|ID").is_some()
    });
    if !has_geographic_code
        && let GeodeticBaseCrs::Geographic(base) = &mut *identified.base_crs
        && let Some(code) = epsg_geographic_crs_code(tree.as_ref(), base)?
    {
        base.identifiers = vec![epsg_identifier(code)];
        tree = gdal_node_tree(&Crs::Projected(identified.clone()))?;
    }
    // GetAuthorityCode("PROJCS") of a projected CRS reads its first identifier, and the tree's PROJCS node too for a 3D CRS without one
    let has_projected_code = !identified.identifiers.is_empty()
        || (identified.coordinate_system.axes.len() == 3
            && tree
                .as_ref()
                .is_some_and(|tree| tree.authority("PROJCS").is_some()));
    if !has_projected_code && let Some(code) = projected_crs_epsg_code(&identified, tree.as_ref())?
    {
        identified.identifiers = vec![epsg_identifier(code)];
    }
    Ok(identified)
}

impl Crs {
    pub fn auto_identify_epsg(&self) -> Result<Crs, Error> {
        // OGRSpatialReference::AutoIdentifyEPSG looks through a bound CRS to its source CRS and through a compound CRS to its first component
        Ok(match self {
            Crs::Geographic(crs) => Crs::Geographic(identified_geographic(crs)?),
            Crs::Projected(crs) => Crs::Projected(identified_projected(crs)?),
            Crs::Bound(crs) => Crs::Bound(BoundCrs {
                source_crs: Arc::new(crs.source_crs.auto_identify_epsg()?),
                ..crs.clone()
            }),
            Crs::Compound(crs) => {
                let mut identified = crs.clone();
                identified.components[0] = crs.components[0].auto_identify_epsg()?;
                Crs::Compound(identified)
            }
            Crs::Geodetic(_)
            | Crs::Vertical(_)
            | Crs::Engineering(_)
            | Crs::DerivedProjected(_)
            | Crs::DerivedGeographic(_)
            | Crs::DerivedGeodetic(_)
            | Crs::DerivedVertical(_)
            | Crs::Temporal(_)
            | Crs::Parametric(_)
            | Crs::DerivedEngineering(_)
            | Crs::DerivedTemporal(_)
            | Crs::DerivedParametric(_) => self.clone(),
        })
    }
}
