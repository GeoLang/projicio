// adapted from PROJ src/iso19111/io.cpp (MIT), see LICENSES/PROJ-MIT.txt

use std::sync::Arc;

use serde_json::{Map, Value};

use super::streaming_writer::format_general;
use crate::Error;
use crate::iso19111::authority_factory::{
    create_datum_ensemble, create_geodetic_datum_of, create_vertical_datum_ensemble,
    create_vertical_datum_of, object_code,
};
use crate::iso19111::common::{Measure, ObjectDomain, UnitOfMeasure, UnitType, leading_integer};
use crate::iso19111::coordinate_operation::{
    ConcatenatedOperation, CoordinateOperation, PointMotionOperation,
};
use crate::iso19111::coordinate_system::{
    AffineCs, AxisDirection, CartesianCs, CoordinateSystem, CoordinateSystemAxis, EllipsoidalCs,
    GeodeticCs, Meridian, OrdinalCs, ParametricCs, RangeMeaning, SphericalCs, TemporalCs,
    TemporalCsType, VerticalCs,
};
use crate::iso19111::crs::{
    BoundCrs, CompoundCrs, Crs, DerivedGeodeticBaseCrs, DerivedGeodeticCrs, DerivedGeographicCrs,
    DerivedProjectedCrs, DerivedSingleBaseCrs, DerivedSingleCrs, DerivedVerticalCrs,
    GeodeticBaseCrs, GeodeticCrs, GeographicCrs, GeoidModel, ProjectedCrs, SingleCrs, VerticalCrs,
};
use crate::iso19111::datum::{
    DatumEnsemble, DynamicFrame, Ellipsoid, EllipsoidShape, EngineeringDatum, GeodeticDatum,
    GeodeticReferenceFrame, ParametricDatum, PrimeMeridian, TemporalDatum, VerticalDatum,
    VerticalReferenceFrame, WKT1_GEOID_MODEL_DERIVED, guess_body_name,
};
use crate::iso19111::identify::registered_ensemble_code_named;
use crate::iso19111::metadata::{
    EPSG, Extent, GeographicBoundingBox, Identifier, TemporalExtent, VerticalExtent,
    versioned_authority_name,
};
use crate::iso19111::operation::{
    Conversion, OperationMethod, OperationParameter, OperationParameterValue, ParameterValue,
    Transformation,
};
use crate::iso19111::wkt::{
    interpolation_crs_from_epsg_code_parameter, is_epsg_code_for_interpolation_parameter,
    transformation_for_bound_crs,
};
use crate::iso19111::{DatumKind, NameSearch, NameTable, objects_named};
use crate::operation_factory::OperationAuthority;
use crate::registry::{self, ObjectCode};

type Object = Map<String, Value>;

fn parse_error(message: impl Into<String>) -> Error {
    Error::InvalidProjJson(message.into())
}

impl Crs {
    pub fn from_projjson(text: &str) -> Result<Self, Error> {
        let value: Value = serde_json::from_str(text).map_err(|e| parse_error(e.to_string()))?;
        let Value::Object(object) = &value else {
            return Err(parse_error("JSON object expected"));
        };
        build_crs(object)
    }
}

fn get<'a>(j: &'a Object, key: &str) -> Result<&'a Value, Error> {
    j.get(key)
        .ok_or_else(|| parse_error(format!("Missing \"{key}\" key")))
}

fn get_string(j: &Object, key: &str) -> Result<String, Error> {
    get(j, key)?
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| parse_error(format!("The value of \"{key}\" should be a string")))
}

fn get_optional_string(j: &Object, key: &str) -> Result<Option<String>, Error> {
    if j.contains_key(key) {
        return get_string(j, key).map(Some);
    }
    Ok(None)
}

fn get_object<'a>(j: &'a Object, key: &str) -> Result<&'a Object, Error> {
    get(j, key)?
        .as_object()
        .ok_or_else(|| parse_error(format!("The value of \"{key}\" should be a object")))
}

fn get_array<'a>(j: &'a Object, key: &str) -> Result<&'a Vec<Value>, Error> {
    get(j, key)?
        .as_array()
        .ok_or_else(|| parse_error(format!("The value of \"{key}\" should be a array")))
}

fn get_number(j: &Object, key: &str) -> Result<f64, Error> {
    get(j, key)?
        .as_f64()
        .ok_or_else(|| parse_error(format!("The value of \"{key}\" should be a number")))
}

fn get_integer(j: &Object, key: &str) -> Result<i32, Error> {
    let not_an_integer = || parse_error(format!("The value of \"{key}\" should be an integer"));
    let value = get(j, key)?.as_f64().ok_or_else(not_an_integer)?;
    let in_range = (f64::from(i32::MIN)..=f64::from(i32::MAX)).contains(&value);
    if !in_range || f64::from(value as i32) != value {
        return Err(not_an_integer());
    }
    Ok(value as i32)
}

fn code_to_string(code: &Value) -> Result<String, Error> {
    if let Some(code) = code.as_str() {
        return Ok(code.to_string());
    }
    if code.is_i64() || code.is_u64() {
        return Ok(code.to_string());
    }
    Err(parse_error("Unexpected type for value of \"code\""))
}

fn get_unit(j: &Object, key: &str) -> Result<UnitOfMeasure, Error> {
    let value = get(j, key)?;
    if let Some(name) = value.as_str() {
        return [
            UnitOfMeasure::metre(),
            UnitOfMeasure::degree(),
            UnitOfMeasure::scale_unity(),
        ]
        .into_iter()
        .find(|unit| unit.name == name)
        .ok_or_else(|| parse_error(format!("Unknown unit name: {name}")));
    }
    let Some(unit) = value.as_object() else {
        return Err(parse_error(format!(
            "The value of \"{key}\" should be a string or an object"
        )));
    };
    let unit_type = match get_string(unit, "type")?.as_str() {
        "LinearUnit" => UnitType::Linear,
        "AngularUnit" => UnitType::Angular,
        "ScaleUnit" => UnitType::Scale,
        "TimeUnit" => UnitType::Time,
        "ParametricUnit" => UnitType::Parametric,
        "Unit" => UnitType::Unknown,
        _ => return Err(parse_error("Unsupported value of \"type\"")),
    };
    let name = get_string(unit, "name")?;
    let conversion_to_si = get_number(unit, "conversion_factor")?;
    // PROJ reads a unit's identifier from "authority" and "code" beside the name, not from "id"
    let (code_space, code) = if unit.contains_key("authority") && unit.contains_key("code") {
        (
            get_string(unit, "authority")?,
            code_to_string(&unit["code"])?,
        )
    } else {
        (String::new(), String::new())
    };
    Ok(UnitOfMeasure {
        name,
        conversion_to_si,
        unit_type,
        code_space,
        code,
    })
}

fn get_measure(j: &Object) -> Result<Measure, Error> {
    Ok(Measure::new(get_number(j, "value")?, get_unit(j, "unit")?))
}

fn get_value_in_unit(
    j: &Object,
    key: &str,
    implicit_unit: UnitOfMeasure,
) -> Result<Measure, Error> {
    let value = get(j, key)?;
    if let Some(number) = value.as_f64() {
        return Ok(Measure::new(number, implicit_unit));
    }
    if let Some(object) = value.as_object() {
        return get_measure(object);
    }
    Err(parse_error(format!(
        "Unexpected type for value of \"{key}\""
    )))
}

fn build_object_domain(j: &Object) -> Result<Option<ObjectDomain>, Error> {
    let scope = get_optional_string(j, "scope")?;
    let area = get_optional_string(j, "area")?.filter(|area| !area.is_empty());
    let geographic_bounding_box = if j.contains_key("bbox") {
        let bbox = get_object(j, "bbox")?;
        let south = get_number(bbox, "south_latitude")?;
        let west = get_number(bbox, "west_longitude")?;
        let north = get_number(bbox, "north_latitude")?;
        let east = get_number(bbox, "east_longitude")?;
        Some(GeographicBoundingBox::new(west, south, east, north)?)
    } else {
        None
    };
    let vertical_extent = if j.contains_key("vertical_extent") {
        let vertical = get_object(j, "vertical_extent")?;
        let unit = if vertical.contains_key("unit") {
            get_unit(vertical, "unit")?
        } else {
            UnitOfMeasure::metre()
        };
        Some(VerticalExtent {
            minimum: get_number(vertical, "minimum")?,
            maximum: get_number(vertical, "maximum")?,
            unit,
        })
    } else {
        None
    };
    let temporal_extent = if j.contains_key("temporal_extent") {
        let temporal = get_object(j, "temporal_extent")?;
        Some(TemporalExtent {
            start: get_string(temporal, "start")?,
            end: get_string(temporal, "end")?,
        })
    } else {
        None
    };

    let has_extent = area.is_some()
        || geographic_bounding_box.is_some()
        || vertical_extent.is_some()
        || temporal_extent.is_some();
    if scope.is_none() && !has_extent {
        return Ok(None);
    }
    let domain_of_validity = if has_extent {
        Some(Extent {
            description: area,
            geographic_bounding_box,
            vertical_extent,
            temporal_extent,
        })
    } else {
        None
    };
    Ok(Some(ObjectDomain {
        scope,
        domain_of_validity,
    }))
}

fn build_id(parent: &Object, j: &Object) -> Result<Identifier, Error> {
    let mut code_space = get_string(j, "authority")?;
    let mut version = match j.get("version") {
        None => None,
        Some(Value::String(version)) => Some(version.clone()),
        Some(version) => {
            let version = version
                .as_f64()
                .ok_or_else(|| parse_error("Unexpected type for value of \"version\""))?;
            let is_integer = (f64::from(i32::MIN)..=f64::from(i32::MAX)).contains(&version)
                && f64::from(version as i32) == version;
            Some(if is_integer {
                (version as i32).to_string()
            } else {
                format_general(version, 15)
            })
        }
    };
    // JSONParser::buildId reads IAU and 2015 as IAU_2015
    if let Some(versioned_name) = version
        .as_deref()
        .and_then(|version| versioned_authority_name(&code_space, version))
    {
        code_space = versioned_name.to_string();
        version = None;
    }
    let mut code = code_to_string(get(j, "code")?)?;

    // PROJ before 9.5 wrote the wrong code for a synthesized "UTM Zone <n>S" conversion
    let parent_is_conversion = parent.get("type").and_then(Value::as_str) == Some("Conversion");
    if parent_is_conversion && code_space == EPSG {
        if let Some(parent_name) = parent.get("name").and_then(Value::as_str) {
            let prefix = "UTM Zone ";
            let starts_with_prefix = parent_name
                .get(..prefix.len())
                .is_some_and(|start| start.eq_ignore_ascii_case(prefix));
            if starts_with_prefix && parent_name.contains('S') {
                let zone = leading_integer(&parent_name[prefix.len()..]).unwrap_or(0);
                if (1..=60).contains(&zone) {
                    code = (16100 + zone).to_string();
                }
            }
        }
    }

    Ok(Identifier {
        code_space,
        code,
        version: version.filter(|version| !version.is_empty()),
        authority_citation: get_optional_string(j, "authority_citation")?,
        uri: get_optional_string(j, "uri")?,
    })
}

fn build_identifiers(j: &Object) -> Result<Vec<Identifier>, Error> {
    if j.contains_key("ids") {
        return get_array(j, "ids")?
            .iter()
            .map(|id| {
                let id = id
                    .as_object()
                    .ok_or_else(|| parse_error("Unexpected type for value of \"ids\" child"))?;
                build_id(j, id)
            })
            .collect();
    }
    if j.contains_key("id") {
        return Ok(vec![build_id(j, get_object(j, "id")?)?]);
    }
    Ok(Vec::new())
}

fn build_domains(j: &Object) -> Result<Vec<ObjectDomain>, Error> {
    if !j.contains_key("usages") {
        return Ok(build_object_domain(j)?.into_iter().collect());
    }
    let usages = j["usages"]
        .as_array()
        .ok_or_else(|| parse_error("Unexpected type for value of \"usages\""))?;
    usages
        .iter()
        .map(|usage| {
            let usage = usage
                .as_object()
                .ok_or_else(|| parse_error("Unexpected type for value of \"usages\" child"))?;
            build_object_domain(usage)?
                .ok_or_else(|| parse_error("missing children in \"usages\" child"))
        })
        .collect()
}

struct Usage {
    name: String,
    identifiers: Vec<Identifier>,
    remarks: String,
    domains: Vec<ObjectDomain>,
}

fn build_usage(j: &Object) -> Result<Usage, Error> {
    Ok(Usage {
        name: get_string(j, "name")?,
        identifiers: build_identifiers(j)?,
        remarks: get_optional_string(j, "remarks")?.unwrap_or_default(),
        domains: build_domains(j)?,
    })
}

fn build_crs(j: &Object) -> Result<Crs, Error> {
    let object_type = get_string(j, "type")?;
    match object_type.as_str() {
        "GeographicCRS" => Ok(Crs::Geographic(build_geographic_crs(j)?)),
        "GeodeticCRS" => Ok(Crs::Geodetic(build_geodetic_crs(j)?)),
        "ProjectedCRS" => Ok(Crs::Projected(build_projected_crs(j)?)),
        "BoundCRS" => Ok(Crs::Bound(build_bound_crs(j)?)),
        "VerticalCRS" => Ok(Crs::Vertical(build_vertical_crs(j)?)),
        "CompoundCRS" => Ok(Crs::Compound(build_compound_crs(j)?)),
        "EngineeringCRS" => {
            build_single_crs(j, build_engineering_datum, Some).map(Crs::Engineering)
        }
        "TemporalCRS" => build_single_crs(j, build_temporal_datum, CoordinateSystem::into_temporal)
            .map(Crs::Temporal),
        "ParametricCRS" => {
            build_single_crs(j, build_parametric_datum, CoordinateSystem::into_parametric)
                .map(Crs::Parametric)
        }
        "DerivedProjectedCRS" => Ok(Crs::DerivedProjected(build_derived_projected_crs(j)?)),
        "DerivedGeographicCRS" => Ok(Crs::DerivedGeographic(build_derived_geographic_crs(j)?)),
        "DerivedGeodeticCRS" => Ok(Crs::DerivedGeodetic(build_derived_geodetic_crs(j)?)),
        "DerivedVerticalCRS" => Ok(Crs::DerivedVertical(build_derived_vertical_crs(j)?)),
        "DerivedEngineeringCRS" => build_derived_single_crs(
            j,
            |base| match base {
                Crs::Engineering(base) => Some(DerivedSingleBaseCrs::Single(base)),
                Crs::DerivedEngineering(base) => Some(DerivedSingleBaseCrs::Derived(base)),
                _ => None,
            },
            Some,
        )
        .map(Crs::DerivedEngineering),
        "DerivedTemporalCRS" => build_derived_single_crs(
            j,
            |base| match base {
                Crs::Temporal(base) => Some(DerivedSingleBaseCrs::Single(base)),
                Crs::DerivedTemporal(base) => Some(DerivedSingleBaseCrs::Derived(base)),
                _ => None,
            },
            CoordinateSystem::into_temporal,
        )
        .map(Crs::DerivedTemporal),
        "DerivedParametricCRS" => build_derived_single_crs(
            j,
            |base| match base {
                Crs::Parametric(base) => Some(DerivedSingleBaseCrs::Single(base)),
                Crs::DerivedParametric(base) => Some(DerivedSingleBaseCrs::Derived(base)),
                _ => None,
            },
            CoordinateSystem::into_parametric,
        )
        .map(Crs::DerivedParametric),
        _ => Err(parse_error("Object is not a CRS")),
    }
}

fn first_deformation_model_name(j: &Object) -> Result<Option<String>, Error> {
    // PROJ handles one deformation model
    if !j.contains_key("deformation_models") {
        return Ok(None);
    }
    match get_array(j, "deformation_models")?.first() {
        Some(model) => {
            let model = model.as_object().ok_or_else(|| {
                parse_error("The value of \"deformation_models\" should be a array of objects")
            })?;
            Ok(Some(get_string(model, "name")?))
        }
        None => Ok(None),
    }
}

fn build_dynamic_frame(
    datum: &Object,
    deformation_model_name: Option<String>,
) -> Result<DynamicFrame, Error> {
    // PROJJSON before v0.5 put the model name on the datum
    let deformation_model_name =
        get_optional_string(datum, "deformation_model")?.or(deformation_model_name);
    Ok(DynamicFrame {
        frame_reference_epoch: get_number(datum, "frame_reference_epoch")?,
        deformation_model_name,
    })
}

fn build_geodetic_datum(j: &Object) -> Result<GeodeticDatum, Error> {
    if !j.contains_key("datum") {
        return Ok(GeodeticDatum::Ensemble(Arc::new(build_datum_ensemble(
            get_object(j, "datum_ensemble")?,
        )?)));
    }
    let datum = get_object(j, "datum")?;
    let deformation_model_name = first_deformation_model_name(j)?;
    let dynamic = match get_string(datum, "type")?.as_str() {
        "GeodeticReferenceFrame" => None,
        "DynamicGeodeticReferenceFrame" => {
            Some(build_dynamic_frame(datum, deformation_model_name)?)
        }
        _ => return Err(parse_error("datum of wrong type")),
    };
    Ok(GeodeticDatum::ReferenceFrame(Arc::new(
        build_reference_frame(datum, dynamic)?,
    )))
}

fn build_reference_frame(
    j: &Object,
    dynamic: Option<DynamicFrame>,
) -> Result<GeodeticReferenceFrame, Error> {
    let ellipsoid = build_ellipsoid(get_object(j, "ellipsoid")?)?;
    let prime_meridian = if j.contains_key("prime_meridian") {
        build_prime_meridian(get_object(j, "prime_meridian")?)?
    } else {
        PrimeMeridian::greenwich()
    };
    let anchor_epoch = if j.contains_key("anchor_epoch") {
        Some(get_number(j, "anchor_epoch")?)
    } else {
        None
    };
    let usage = build_usage(j)?;
    Ok(GeodeticReferenceFrame {
        name: usage.name,
        identifiers: usage.identifiers,
        remarks: usage.remarks,
        domains: usage.domains,
        anchor: get_optional_string(j, "anchor")?,
        // PROJ ignores anchor_epoch on a dynamic frame
        anchor_epoch: if dynamic.is_some() {
            None
        } else {
            anchor_epoch
        },
        ellipsoid,
        prime_meridian,
        dynamic,
    })
}

enum EnsembleMember<Member> {
    Datum(Member),
    // a member whose name proj.db gives to a datum of another kind
    OtherKind(DatumKind),
}

fn registered_member<Member>(
    member: &Object,
    kind: DatumKind,
    create_datum: impl Fn(ObjectCode<'_>) -> Result<Member, Error>,
) -> Result<Option<EnsembleMember<Member>>, Error> {
    // JSONParser::buildDatumEnsemble takes the database datum of a member's id, then the first datum of its exact name in every datum table
    if member.contains_key("id") {
        let identifiers = build_identifiers(member)?;
        let created = object_code("datum", &identifiers[0].code_space, &identifiers[0].code)
            .and_then(&create_datum);
        match created {
            Ok(datum) => return Ok(Some(EnsembleMember::Datum(datum))),
            // buildDatumEnsemble ignores a code proj.db does not hold, which a newer ensemble member can have
            Err(Error::NoSuchAuthorityCode { .. } | Error::Factory { .. }) => {}
            Err(error) => return Err(error),
        }
    }
    let name = get_string(member, "name")?;
    let search = NameSearch {
        authority: OperationAuthority::Any,
        approximate: false,
        limit: None,
    };
    let Some(found) = objects_named(NameTable::Datum, &name, search)
        .into_iter()
        .next()
    else {
        return Ok(None);
    };
    let found_kind = found
        .datum_kind()
        .expect("the datum name table holds datums only");
    if found_kind != kind {
        return Ok(Some(EnsembleMember::OtherKind(found_kind)));
    }
    create_datum(object_code("datum", found.code_space, found.code)?)
        .map(|datum| Some(EnsembleMember::Datum(datum)))
}

fn should_contain(kind: DatumKind) -> Error {
    // GeodeticCRS and VerticalCRS creation checks the datums of an ensemble
    parse_error(match kind {
        DatumKind::Geodetic => "Ensemble should contain GeodeticReferenceFrame",
        DatumKind::Vertical | DatumKind::Engineering => {
            "Ensemble should contain VerticalReferenceFrame"
        }
    })
}

fn build_ensemble<Member>(
    j: &Object,
    kind: DatumKind,
    build_member: impl Fn(&Object) -> Result<EnsembleMember<Member>, Error>,
    registered_members: impl Fn(u32) -> Result<Vec<Member>, Error>,
) -> Result<DatumEnsemble<Member>, Error> {
    let name = get_string(j, "name")?;
    let members = if j.contains_key("members") {
        get_array(j, "members")?
            .iter()
            .map(|member| {
                let member = member.as_object().ok_or_else(|| {
                    parse_error("Unexpected type for value of a \"members\" member")
                })?;
                build_member(member)
            })
            .collect::<Result<Vec<_>, Error>>()?
    } else {
        let code = registered_ensemble_code_named(&name).ok_or_else(|| {
            parse_error(format!(
                "No entry for datum ensemble '{name}' in database, and no explicit member specified"
            ))
        })?;
        registered_members(code)?
            .into_iter()
            .map(EnsembleMember::Datum)
            .collect()
    };
    if members.len() < 2 {
        return Err(parse_error("ensemble should have at least 2 datums"));
    }
    let kinds: Vec<DatumKind> = members
        .iter()
        .map(|member| match member {
            EnsembleMember::Datum(_) => kind,
            EnsembleMember::OtherKind(other) => *other,
        })
        .collect();
    // DatumEnsemble::create checks the kinds of an ensemble whose first datum is geodetic or vertical
    let first_checked = kinds[0] != DatumKind::Engineering;
    if first_checked && kinds.iter().any(|other| *other != kinds[0]) {
        return Err(parse_error("ensemble should have consistent datum types"));
    }
    let members = members
        .into_iter()
        .map(|member| match member {
            EnsembleMember::Datum(datum) => Ok(datum),
            EnsembleMember::OtherKind(_) => Err(should_contain(kind)),
        })
        .collect::<Result<Vec<_>, Error>>()?;
    Ok(DatumEnsemble {
        name,
        identifiers: build_identifiers(j)?,
        members,
        accuracy: get_string(j, "accuracy")?,
    })
}

fn build_datum_ensemble(j: &Object) -> Result<DatumEnsemble, Error> {
    if !j.contains_key("ellipsoid") {
        return Err(should_contain(DatumKind::Geodetic));
    }
    let ellipsoid = build_ellipsoid(get_object(j, "ellipsoid")?)?;
    let registered_members = |code| {
        if registry::vertical_datum(code).is_some() {
            return Err(should_contain(DatumKind::Geodetic));
        }
        Ok(create_datum_ensemble(code)?.members)
    };
    build_ensemble(
        j,
        DatumKind::Geodetic,
        |member| {
            if let Some(registered) =
                registered_member(member, DatumKind::Geodetic, create_geodetic_datum_of)?
            {
                return Ok(registered);
            }
            let usage = build_usage(member)?;
            Ok(EnsembleMember::Datum(GeodeticReferenceFrame {
                name: usage.name,
                identifiers: usage.identifiers,
                remarks: usage.remarks,
                domains: usage.domains,
                anchor: None,
                anchor_epoch: None,
                ellipsoid: ellipsoid.clone(),
                prime_meridian: PrimeMeridian::greenwich(),
                dynamic: None,
            }))
        },
        registered_members,
    )
}

fn build_vertical_datum_ensemble(
    j: &Object,
) -> Result<DatumEnsemble<VerticalReferenceFrame>, Error> {
    if j.contains_key("ellipsoid") {
        return Err(should_contain(DatumKind::Vertical));
    }
    let registered_members = |code| {
        if registry::geodetic_datum(code).is_some() {
            return Err(should_contain(DatumKind::Vertical));
        }
        Ok(create_vertical_datum_ensemble(code)?.members)
    };
    build_ensemble(
        j,
        DatumKind::Vertical,
        |member| {
            if let Some(registered) =
                registered_member(member, DatumKind::Vertical, create_vertical_datum_of)?
            {
                return Ok(registered);
            }
            let usage = build_usage(member)?;
            Ok(EnsembleMember::Datum(VerticalReferenceFrame {
                name: usage.name,
                identifiers: usage.identifiers,
                remarks: usage.remarks,
                domains: usage.domains,
                anchor: None,
                anchor_epoch: None,
                dynamic: None,
                wkt1_datum_type: WKT1_GEOID_MODEL_DERIVED.to_string(),
            }))
        },
        registered_members,
    )
}

fn build_ellipsoid(j: &Object) -> Result<Ellipsoid, Error> {
    let name = get_string(j, "name")?;
    let identifiers = build_identifiers(j)?;
    if j.contains_key("semi_major_axis") {
        let semi_major_axis = get_value_in_unit(j, "semi_major_axis", UnitOfMeasure::metre())?;
        let shape = if j.contains_key("semi_minor_axis") {
            EllipsoidShape::SemiMinorAxis(get_value_in_unit(
                j,
                "semi_minor_axis",
                UnitOfMeasure::metre(),
            )?)
        } else if j.contains_key("inverse_flattening") {
            let inverse_flattening = get_number(j, "inverse_flattening")?;
            if inverse_flattening == 0.0 {
                EllipsoidShape::Sphere
            } else {
                EllipsoidShape::InverseFlattening(inverse_flattening)
            }
        } else {
            return Err(parse_error("Missing semi_minor_axis or inverse_flattening"));
        };
        let celestial_body = guess_body_name(semi_major_axis.si_value(), &name)?;
        return Ok(Ellipsoid {
            name,
            identifiers,
            semi_major_axis,
            shape,
            celestial_body,
        });
    }
    if j.contains_key("radius") {
        let radius = get_value_in_unit(j, "radius", UnitOfMeasure::metre())?;
        // io.cpp JSONParser::buildEllipsoid guesses the body of a sphere without its name
        let celestial_body = guess_body_name(radius.si_value(), "")?;
        return Ok(Ellipsoid {
            name,
            identifiers,
            semi_major_axis: radius,
            shape: EllipsoidShape::Sphere,
            celestial_body,
        });
    }
    Err(parse_error("Missing semi_major_axis or radius"))
}

fn build_prime_meridian(j: &Object) -> Result<PrimeMeridian, Error> {
    Ok(PrimeMeridian {
        name: get_string(j, "name")?,
        identifiers: build_identifiers(j)?,
        longitude: get_value_in_unit(j, "longitude", UnitOfMeasure::degree())?,
    })
}

fn build_axis(j: &Object) -> Result<CoordinateSystemAxis, Error> {
    let direction_name = get_string(j, "direction")?;
    let direction = AxisDirection::from_name(&direction_name)
        .ok_or_else(|| parse_error(format!("unhandled axis direction: {direction_name}")))?;
    let unit = if j.contains_key("unit") {
        get_unit(j, "unit")?
    } else {
        UnitOfMeasure::none()
    };
    let meridian = if j.contains_key("meridian") {
        let meridian = get_object(j, "meridian")?;
        Some(Meridian {
            longitude: get_value_in_unit(meridian, "longitude", UnitOfMeasure::degree())?,
        })
    } else {
        None
    };
    let range_meaning = match get_optional_string(j, "range_meaning")? {
        Some(name) => Some(RangeMeaning::from_name(&name).ok_or_else(|| {
            parse_error(format!("buildAxis: invalid range_meaning value: {name}"))
        })?),
        None => None,
    };
    let minimum_value = if j.contains_key("minimum_value") {
        Some(get_number(j, "minimum_value")?)
    } else {
        None
    };
    let maximum_value = if j.contains_key("maximum_value") {
        Some(get_number(j, "maximum_value")?)
    } else {
        None
    };
    Ok(CoordinateSystemAxis {
        name: get_string(j, "name")?,
        identifiers: build_identifiers(j)?,
        abbreviation: get_string(j, "abbreviation")?,
        direction,
        unit,
        minimum_value,
        maximum_value,
        range_meaning,
        meridian,
    })
}

fn build_coordinate_system(j: &Object) -> Result<CoordinateSystem, Error> {
    let subtype = get_string(j, "subtype")?;
    let axes = get(j, "axis")?
        .as_array()
        .ok_or_else(|| parse_error("Unexpected type for value of \"axis\""))?
        .iter()
        .map(|axis| {
            let axis = axis
                .as_object()
                .ok_or_else(|| parse_error("Unexpected type for value of a \"axis\" member"))?;
            build_axis(axis)
        })
        .collect::<Result<Vec<_>, Error>>()?;
    let axis_count_is_valid = axes.len() == 2 || axes.len() == 3;
    let temporal_cs = |temporal_type, axes| {
        Ok(CoordinateSystem::Temporal(TemporalCs {
            identifiers: Vec::new(),
            axes,
            temporal_type,
        }))
    };
    match subtype.as_str() {
        "ellipsoidal" if axis_count_is_valid => Ok(CoordinateSystem::Ellipsoidal(EllipsoidalCs {
            identifiers: Vec::new(),
            axes,
        })),
        "Cartesian" if axis_count_is_valid => Ok(CoordinateSystem::Cartesian(CartesianCs {
            identifiers: Vec::new(),
            axes,
        })),
        "affine" if axis_count_is_valid => Ok(CoordinateSystem::Affine(AffineCs {
            identifiers: Vec::new(),
            axes,
        })),
        "spherical" if axis_count_is_valid => Ok(CoordinateSystem::Spherical(SphericalCs {
            identifiers: Vec::new(),
            axes,
        })),
        "ellipsoidal" | "Cartesian" | "affine" | "spherical" => {
            Err(parse_error("Expected 2 or 3 axis"))
        }
        "vertical" if axes.len() == 1 => Ok(CoordinateSystem::Vertical(VerticalCs {
            identifiers: Vec::new(),
            axes,
        })),
        "ordinal" => Ok(CoordinateSystem::Ordinal(OrdinalCs {
            identifiers: Vec::new(),
            axes,
        })),
        "parametric" if axes.len() == 1 => Ok(CoordinateSystem::Parametric(ParametricCs {
            identifiers: Vec::new(),
            axes,
        })),
        "TemporalDateTime" if axes.len() == 1 => temporal_cs(TemporalCsType::DateTime, axes),
        "TemporalCount" if axes.len() == 1 => temporal_cs(TemporalCsType::Count, axes),
        "TemporalMeasure" if axes.len() == 1 => temporal_cs(TemporalCsType::Measure, axes),
        "vertical" | "parametric" | "TemporalDateTime" | "TemporalCount" | "TemporalMeasure" => {
            Err(parse_error("Expected 1 axis"))
        }
        _ => Err(parse_error("Unhandled value for subtype")),
    }
}

fn build_geographic_crs(j: &Object) -> Result<GeographicCrs, Error> {
    let datum = build_geodetic_datum(j)?;
    let CoordinateSystem::Ellipsoidal(coordinate_system) =
        build_coordinate_system(get_object(j, "coordinate_system")?)?
    else {
        return Err(parse_error("expected an ellipsoidal CS"));
    };
    let usage = build_usage(j)?;
    Ok(GeographicCrs {
        name: usage.name,
        identifiers: usage.identifiers,
        remarks: usage.remarks,
        domains: usage.domains,
        deprecated: false,
        datum,
        coordinate_system,
        coordinate_system_is_implicit: false,
        wkt1_compound_form: None,
    })
}

fn build_geodetic_crs(j: &Object) -> Result<GeodeticCrs, Error> {
    // JSONParser::buildGeodeticCRS
    let datum = build_geodetic_datum(j)?;
    let coordinate_system = match build_coordinate_system(get_object(j, "coordinate_system")?)? {
        CoordinateSystem::Cartesian(cs) if cs.axes.len() == 3 => GeodeticCs::Cartesian(cs),
        CoordinateSystem::Cartesian(_) => {
            return Err(parse_error(
                "Cartesian CS for a GeodeticCRS should have 3 axis",
            ));
        }
        CoordinateSystem::Spherical(cs) => GeodeticCs::Spherical(cs),
        _ => return Err(parse_error("expected a Cartesian or spherical CS")),
    };
    let usage = build_usage(j)?;
    Ok(GeodeticCrs {
        name: usage.name,
        identifiers: usage.identifiers,
        remarks: usage.remarks,
        domains: usage.domains,
        deprecated: false,
        datum,
        coordinate_system,
    })
}

fn build_projected_crs(j: &Object) -> Result<ProjectedCrs, Error> {
    let base = get_object(j, "base_crs")?;
    // JSONParser::buildProjectedCRS builds a geodetic base CRS for a coordinate system other than ellipsoidal
    let base_crs = match build_coordinate_system(get_object(base, "coordinate_system")?)? {
        CoordinateSystem::Ellipsoidal(_) => {
            GeodeticBaseCrs::Geographic(build_geographic_crs(base)?)
        }
        _ => GeodeticBaseCrs::Geodetic(build_geodetic_crs(base)?),
    };
    let CoordinateSystem::Cartesian(coordinate_system) =
        build_coordinate_system(get_object(j, "coordinate_system")?)?
    else {
        return Err(parse_error("expected a Cartesian CS"));
    };
    let conversion = build_conversion(get_object(j, "conversion")?)?;
    let usage = build_usage(j)?;
    Ok(ProjectedCrs {
        name: usage.name,
        identifiers: usage.identifiers,
        remarks: usage.remarks,
        domains: usage.domains,
        deprecated: false,
        base_crs: Box::new(base_crs),
        conversion,
        coordinate_system,
        coordinate_system_is_implicit: false,
        wkt1_compound_form: None,
    })
}

fn build_vertical_datum(j: &Object) -> Result<VerticalDatum, Error> {
    if !j.contains_key("datum") {
        return Ok(VerticalDatum::Ensemble(build_vertical_datum_ensemble(
            get_object(j, "datum_ensemble")?,
        )?));
    }
    let datum = get_object(j, "datum")?;
    let deformation_model_name = first_deformation_model_name(j)?;
    let (dynamic, anchor_epoch) = match get_string(datum, "type")?.as_str() {
        "VerticalReferenceFrame" => {
            let anchor_epoch = if datum.contains_key("anchor_epoch") {
                Some(get_number(datum, "anchor_epoch")?)
            } else {
                None
            };
            (None, anchor_epoch)
        }
        // JSONParser::buildDynamicVerticalReferenceFrame reads no anchor epoch
        "DynamicVerticalReferenceFrame" => (
            Some(build_dynamic_frame(datum, deformation_model_name)?),
            None,
        ),
        _ => return Err(parse_error("datum of wrong type")),
    };
    let usage = build_usage(datum)?;
    Ok(VerticalDatum::ReferenceFrame(VerticalReferenceFrame {
        name: usage.name,
        identifiers: usage.identifiers,
        remarks: usage.remarks,
        domains: usage.domains,
        anchor: get_optional_string(datum, "anchor")?,
        anchor_epoch,
        dynamic,
        wkt1_datum_type: WKT1_GEOID_MODEL_DERIVED.to_string(),
    }))
}

fn build_geoid_model(j: &Value) -> Result<GeoidModel, Error> {
    // the buildGeoidModel lambda of JSONParser::buildVerticalCRS
    let j = j
        .as_object()
        .ok_or_else(|| parse_error("Unexpected type for a geoid model"))?;
    let interpolation_crs = if j.contains_key("interpolation_crs") {
        Some(Arc::new(build_crs(get_object(j, "interpolation_crs")?)?))
    } else {
        None
    };
    let usage = build_usage(j)?;
    Ok(GeoidModel {
        name: usage.name,
        identifiers: usage.identifiers,
        interpolation_crs,
    })
}

fn build_vertical_crs(j: &Object) -> Result<VerticalCrs, Error> {
    // JSONParser::buildVerticalCRS
    let datum = build_vertical_datum(j)?;
    let CoordinateSystem::Vertical(coordinate_system) =
        build_coordinate_system(get_object(j, "coordinate_system")?)?
    else {
        return Err(parse_error("expected a vertical CS"));
    };
    let geoid_models = if j.contains_key("geoid_model") {
        vec![build_geoid_model(get(j, "geoid_model")?)?]
    } else if j.contains_key("geoid_models") {
        get_array(j, "geoid_models")?
            .iter()
            .map(build_geoid_model)
            .collect::<Result<Vec<_>, Error>>()?
    } else {
        Vec::new()
    };
    let usage = build_usage(j)?;
    Ok(VerticalCrs {
        name: usage.name,
        identifiers: usage.identifiers,
        remarks: usage.remarks,
        domains: usage.domains,
        datum,
        coordinate_system,
        geoid_models,
    })
}

fn build_compound_crs(j: &Object) -> Result<CompoundCrs, Error> {
    // JSONParser::buildCompoundCRS
    let components = get_array(j, "components")?
        .iter()
        .map(|component| {
            let component = component
                .as_object()
                .ok_or_else(|| parse_error("Unexpected type for a \"components\" child"))?;
            build_crs(component)
        })
        .collect::<Result<Vec<_>, Error>>()?;
    CompoundCrs::check_components(&components)?;
    let usage = build_usage(j)?;
    Ok(CompoundCrs {
        name: usage.name,
        identifiers: usage.identifiers,
        remarks: usage.remarks,
        domains: usage.domains,
        components,
    })
}

fn build_engineering_datum(j: &Object) -> Result<EngineeringDatum, Error> {
    let usage = build_usage(j)?;
    Ok(EngineeringDatum {
        name: usage.name,
        identifiers: usage.identifiers,
        remarks: usage.remarks,
        domains: usage.domains,
        anchor: get_optional_string(j, "anchor")?,
    })
}

fn build_temporal_datum(j: &Object) -> Result<TemporalDatum, Error> {
    // JSONParser::buildTemporalDatum
    let calendar = get_string(j, "calendar")?;
    let usage = build_usage(j)?;
    Ok(TemporalDatum {
        name: usage.name,
        identifiers: usage.identifiers,
        remarks: usage.remarks,
        domains: usage.domains,
        calendar,
        temporal_origin: get_optional_string(j, "time_origin")?.filter(|origin| !origin.is_empty()),
    })
}

fn build_parametric_datum(j: &Object) -> Result<ParametricDatum, Error> {
    let usage = build_usage(j)?;
    Ok(ParametricDatum {
        name: usage.name,
        identifiers: usage.identifiers,
        remarks: usage.remarks,
        domains: usage.domains,
        anchor: get_optional_string(j, "anchor")?,
    })
}

fn build_single_crs<Datum, Cs>(
    j: &Object,
    build_datum: fn(&Object) -> Result<Datum, Error>,
    narrow_coordinate_system: fn(CoordinateSystem) -> Option<Cs>,
) -> Result<SingleCrs<Datum, Cs>, Error> {
    // JSONParser::buildCRS
    let datum = build_datum(get_object(j, "datum")?)?;
    let coordinate_system = narrow_coordinate_system(build_coordinate_system(get_object(
        j,
        "coordinate_system",
    )?)?)
    .ok_or_else(coordinate_system_not_of_expected_type)?;
    let usage = build_usage(j)?;
    Ok(SingleCrs {
        name: usage.name,
        identifiers: usage.identifiers,
        remarks: usage.remarks,
        domains: usage.domains,
        datum,
        coordinate_system,
    })
}

fn build_derived_single_crs<Datum, Cs>(
    j: &Object,
    narrow_base_crs: fn(Crs) -> Option<DerivedSingleBaseCrs<Datum, Cs>>,
    narrow_coordinate_system: fn(CoordinateSystem) -> Option<Cs>,
) -> Result<DerivedSingleCrs<Datum, Cs>, Error> {
    // JSONParser::buildDerivedCRS, whose base CRS may itself be derived
    let base_crs = narrow_base_crs(build_crs(get_object(j, "base_crs")?)?)
        .ok_or_else(|| parse_error("base_crs not of expected type"))?;
    let coordinate_system = narrow_coordinate_system(build_coordinate_system(get_object(
        j,
        "coordinate_system",
    )?)?)
    .ok_or_else(coordinate_system_not_of_expected_type)?;
    let deriving_conversion = build_conversion(get_object(j, "conversion")?)?;
    let usage = build_usage(j)?;
    Ok(DerivedSingleCrs {
        name: usage.name,
        identifiers: usage.identifiers,
        remarks: usage.remarks,
        domains: usage.domains,
        base_crs: Box::new(base_crs),
        deriving_conversion,
        coordinate_system,
    })
}

fn build_derived_projected_crs(j: &Object) -> Result<DerivedProjectedCrs, Error> {
    // JSONParser::buildDerivedCRS<DerivedProjectedCRS, ProjectedCRS>
    let Crs::Projected(base_crs) = build_crs(get_object(j, "base_crs")?)? else {
        return Err(parse_error("base_crs not of expected type"));
    };
    let coordinate_system = build_coordinate_system(get_object(j, "coordinate_system")?)?;
    let deriving_conversion = build_conversion(get_object(j, "conversion")?)?;
    let usage = build_usage(j)?;
    Ok(DerivedProjectedCrs {
        name: usage.name,
        identifiers: usage.identifiers,
        remarks: usage.remarks,
        domains: usage.domains,
        base_crs: Box::new(base_crs),
        deriving_conversion,
        coordinate_system,
    })
}

fn build_derived_geodetic_base_crs(j: &Object) -> Result<DerivedGeodeticBaseCrs, Error> {
    DerivedGeodeticBaseCrs::from_crs(build_crs(get_object(j, "base_crs")?)?)
        .ok_or_else(|| parse_error("base_crs not of expected type"))
}

fn coordinate_system_not_of_expected_type() -> Error {
    parse_error("coordinate_system not of expected type")
}

fn build_derived_geographic_crs(j: &Object) -> Result<DerivedGeographicCrs, Error> {
    // JSONParser::buildDerivedCRS<DerivedGeographicCRS, GeodeticCRS, EllipsoidalCS>
    let base_crs = build_derived_geodetic_base_crs(j)?;
    let CoordinateSystem::Ellipsoidal(coordinate_system) =
        build_coordinate_system(get_object(j, "coordinate_system")?)?
    else {
        return Err(coordinate_system_not_of_expected_type());
    };
    let deriving_conversion = build_conversion(get_object(j, "conversion")?)?;
    let usage = build_usage(j)?;
    Ok(DerivedGeographicCrs {
        name: usage.name,
        identifiers: usage.identifiers,
        remarks: usage.remarks,
        domains: usage.domains,
        base_crs: Box::new(base_crs),
        deriving_conversion,
        coordinate_system,
    })
}

fn build_derived_geodetic_crs(j: &Object) -> Result<DerivedGeodeticCrs, Error> {
    // the DerivedGeodeticCRS branch of JSONParser::create
    let base_crs = build_derived_geodetic_base_crs(j)?;
    let coordinate_system = match build_coordinate_system(get_object(j, "coordinate_system")?)? {
        CoordinateSystem::Cartesian(cartesian) => GeodeticCs::Cartesian(cartesian),
        CoordinateSystem::Spherical(spherical) => GeodeticCs::Spherical(spherical),
        _ => return Err(coordinate_system_not_of_expected_type()),
    };
    let deriving_conversion = build_conversion(get_object(j, "conversion")?)?;
    let usage = build_usage(j)?;
    Ok(DerivedGeodeticCrs {
        name: usage.name,
        identifiers: usage.identifiers,
        remarks: usage.remarks,
        domains: usage.domains,
        base_crs: Box::new(base_crs),
        deriving_conversion,
        coordinate_system,
    })
}

fn build_derived_vertical_crs(j: &Object) -> Result<DerivedVerticalCrs, Error> {
    // JSONParser::buildDerivedCRS<DerivedVerticalCRS, VerticalCRS, VerticalCS>
    let Crs::Vertical(base_crs) = build_crs(get_object(j, "base_crs")?)? else {
        return Err(parse_error("base_crs not of expected type"));
    };
    let CoordinateSystem::Vertical(coordinate_system) =
        build_coordinate_system(get_object(j, "coordinate_system")?)?
    else {
        return Err(coordinate_system_not_of_expected_type());
    };
    let deriving_conversion = build_conversion(get_object(j, "conversion")?)?;
    let usage = build_usage(j)?;
    Ok(DerivedVerticalCrs {
        name: usage.name,
        identifiers: usage.identifiers,
        remarks: usage.remarks,
        domains: usage.domains,
        base_crs: Box::new(base_crs),
        deriving_conversion,
        coordinate_system,
    })
}

fn build_method(j: &Object) -> Result<OperationMethod, Error> {
    Ok(OperationMethod {
        name: get_string(j, "name")?,
        approximate_transverse_mercator: false,
        identifiers: build_identifiers(j)?,
    })
}

fn build_parameter(j: &Value) -> Result<(&Object, OperationParameter), Error> {
    let j = j
        .as_object()
        .ok_or_else(|| parse_error("Unexpected type for a \"parameters\" child"))?;
    let parameter = OperationParameter {
        name: get_string(j, "name")?,
        identifiers: build_identifiers(j)?,
    };
    Ok((j, parameter))
}

fn build_conversion(j: &Object) -> Result<Conversion, Error> {
    let method = build_method(get_object(j, "method")?)?;
    let mut parameter_values = if j.contains_key("parameters") {
        get_array(j, "parameters")?
            .iter()
            .map(|parameter| {
                let (parameter_object, parameter) = build_parameter(parameter)?;
                let value = if is_epsg_code_for_interpolation_parameter(&parameter) {
                    ParameterValue::Integer(get_integer(parameter_object, "value")?)
                } else {
                    ParameterValue::Measure(get_measure(parameter_object)?)
                };
                Ok(OperationParameterValue { parameter, value })
            })
            .collect::<Result<Vec<_>, Error>>()?
    } else {
        Vec::new()
    };
    let interpolation_crs = interpolation_crs_from_epsg_code_parameter(&mut parameter_values)?;
    Conversion {
        name: get_string(j, "name")?,
        interpolation_crs,
        identifiers: build_identifiers(j)?,
        method,
        parameter_values,
    }
    .read_as_inverse_when_named_so()
}

pub(crate) fn bound_crs_transformation_source(
    source_crs: &Crs,
    target_crs: &Crs,
) -> Result<Crs, Error> {
    // createBoundCRSSourceTransformationCRS
    if !matches!(target_crs, Crs::Geographic(_) | Crs::DerivedGeographic(_)) {
        return Ok(source_crs.clone());
    }
    let Some(source_geographic) = source_crs.extract_geographic_crs() else {
        let Crs::Vertical(vertical) = source_crs else {
            return Err(parse_error(
                "Cannot find GeographicCRS or VerticalCRS in sourceCRS",
            ));
        };
        let height = &vertical.coordinate_system.axes[0];
        if height.unit.has_same_name(&UnitOfMeasure::metre())
            && height.direction == AxisDirection::Up
        {
            return Ok(source_crs.clone());
        }
        let name = vertical.name.as_str();
        let name = name.strip_suffix(" (ftUS)").unwrap_or(name);
        let name = name.strip_suffix(" depth").unwrap_or(name);
        let name = if name.ends_with(" height") {
            name.to_string()
        } else {
            format!("{name} height")
        };
        return Ok(Crs::Vertical(VerticalCrs {
            name,
            identifiers: Vec::new(),
            remarks: String::new(),
            domains: Vec::new(),
            datum: vertical.datum.clone(),
            coordinate_system: VerticalCs::gravity_related_height(&UnitOfMeasure::metre()),
            geoid_models: Vec::new(),
        }));
    };
    let GeodeticDatum::ReferenceFrame(frame) = source_geographic.datum() else {
        return Ok(source_geographic.to_crs());
    };
    if frame.prime_meridian.longitude.si_value() == 0.0 {
        return Ok(source_geographic.to_crs());
    }
    let suffix = " (with Greenwich prime meridian)";
    Ok(Crs::Geographic(GeographicCrs {
        name: format!("{}{suffix}", source_geographic.name()),
        identifiers: Vec::new(),
        remarks: String::new(),
        domains: Vec::new(),
        deprecated: false,
        datum: GeodeticDatum::ReferenceFrame(Arc::new(GeodeticReferenceFrame {
            name: format!("{}{suffix}", frame.name),
            identifiers: Vec::new(),
            remarks: String::new(),
            domains: Vec::new(),
            anchor: None,
            anchor_epoch: None,
            ellipsoid: frame.ellipsoid.clone(),
            prime_meridian: PrimeMeridian::greenwich(),
            dynamic: None,
        })),
        coordinate_system: source_geographic.coordinate_system().clone(),
        coordinate_system_is_implicit: false,
        wkt1_compound_form: None,
    }))
}

fn build_transformation_parameter_values(
    j: &Object,
) -> Result<Vec<OperationParameterValue>, Error> {
    get_array(j, "parameters")?
        .iter()
        .map(|parameter| {
            let (parameter_object, parameter) = build_parameter(parameter)?;
            let value = match parameter_object.get("value") {
                Some(Value::String(filename)) => ParameterValue::Filename(filename.clone()),
                _ => ParameterValue::Measure(get_measure(parameter_object)?),
            };
            Ok(OperationParameterValue { parameter, value })
        })
        .collect()
}

fn build_bound_crs(j: &Object) -> Result<BoundCrs, Error> {
    let source_crs = build_crs(get_object(j, "source_crs")?)?;
    let target_crs = build_crs(get_object(j, "target_crs")?)?;
    let transformation_object = get_object(j, "transformation")?;
    let method = build_method(get_object(transformation_object, "method")?)?;
    let parameter_values = build_transformation_parameter_values(transformation_object)?;
    // PROJ accepts an explicit source_crs on the transformation, PROJ issue 3428, and then leaves the method as given
    let explicit_source = transformation_object.contains_key("source_crs");
    let transformation_source = if explicit_source {
        build_crs(get_object(transformation_object, "source_crs")?)?
    } else {
        bound_crs_transformation_source(&source_crs, &target_crs)?
    };
    let mut transformation = Transformation {
        name: get_string(transformation_object, "name")?,
        identifiers: build_identifiers(transformation_object)?,
        remarks: String::new(),
        domains: Vec::new(),
        source_crs: Arc::new(transformation_source),
        target_crs: Arc::new(target_crs.clone()),
        interpolation_crs: None,
        method,
        parameter_values,
        accuracies: Vec::new(),
        is_inverse_transformation: false,
        operation_version: None,
    };
    if explicit_source {
        transformation.interpolation_crs =
            interpolation_crs_from_epsg_code_parameter(&mut transformation.parameter_values)?;
    } else {
        transformation = transformation_for_bound_crs(transformation)?;
    }
    let name = get_optional_string(j, "name")?.unwrap_or_else(|| source_crs.name().to_string());
    Ok(BoundCrs {
        name,
        identifiers: build_identifiers(j)?,
        remarks: get_optional_string(j, "remarks")?.unwrap_or_default(),
        domains: build_domains(j)?,
        source_crs: Arc::new(source_crs),
        target_crs: Arc::new(target_crs),
        transformation,
    })
}

impl CoordinateOperation {
    pub fn from_projjson(text: &str) -> Result<Self, Error> {
        let value: Value = serde_json::from_str(text).map_err(|e| parse_error(e.to_string()))?;
        let Value::Object(object) = &value else {
            return Err(parse_error("JSON object expected"));
        };
        build_coordinate_operation(object)
    }
}

fn build_accuracies(j: &Object) -> Result<Vec<String>, Error> {
    Ok(get_optional_string(j, "accuracy")?.into_iter().collect())
}

fn build_coordinate_operation(j: &Object) -> Result<CoordinateOperation, Error> {
    match get_string(j, "type")?.as_str() {
        "Transformation" => Ok(CoordinateOperation::Transformation(build_transformation(
            j,
        )?)),
        "PointMotionOperation" => Ok(CoordinateOperation::PointMotion(
            build_point_motion_operation(j)?,
        )),
        "ConcatenatedOperation" => Ok(CoordinateOperation::Concatenated(
            build_concatenated_operation(j)?,
        )),
        "Conversion" => Err(parse_error(
            "a Conversion is read only as a step, which gives it its source and target CRS",
        )),
        other => Err(parse_error(format!(
            "{other} is not a supported coordinate operation"
        ))),
    }
}

fn build_transformation(j: &Object) -> Result<Transformation, Error> {
    let source_crs = build_crs(get_object(j, "source_crs")?)?;
    let target_crs = build_crs(get_object(j, "target_crs")?)?;
    let interpolation_crs = if j.contains_key("interpolation_crs") {
        Some(Arc::new(build_crs(get_object(j, "interpolation_crs")?)?))
    } else {
        None
    };
    let method = build_method(get_object(j, "method")?)?;
    let parameter_values = build_transformation_parameter_values(j)?;
    let usage = build_usage(j)?;
    Ok(Transformation {
        name: usage.name,
        identifiers: usage.identifiers,
        remarks: usage.remarks,
        domains: usage.domains,
        source_crs: Arc::new(source_crs),
        target_crs: Arc::new(target_crs),
        interpolation_crs,
        method,
        parameter_values,
        accuracies: build_accuracies(j)?,
        is_inverse_transformation: false,
        operation_version: None,
    })
}

fn build_point_motion_operation(j: &Object) -> Result<PointMotionOperation, Error> {
    let crs = build_crs(get_object(j, "source_crs")?)?;
    let method = build_method(get_object(j, "method")?)?;
    let parameter_values = build_transformation_parameter_values(j)?;
    let usage = build_usage(j)?;
    Ok(PointMotionOperation {
        name: usage.name,
        identifiers: usage.identifiers,
        remarks: usage.remarks,
        domains: usage.domains,
        crs: Arc::new(crs),
        method,
        parameter_values,
        accuracies: build_accuracies(j)?,
        coordinate_epochs: None,
    })
}

enum ReadStep {
    Conversion(Conversion),
    Operation(CoordinateOperation),
}

fn build_concatenated_operation(j: &Object) -> Result<ConcatenatedOperation, Error> {
    let source_crs = build_crs(get_object(j, "source_crs")?)?;
    let target_crs = build_crs(get_object(j, "target_crs")?)?;
    let read_steps = get_array(j, "steps")?
        .iter()
        .map(|step| {
            let step = step
                .as_object()
                .ok_or_else(|| parse_error("Unexpected type for a \"steps\" child"))?;
            if get_string(step, "type")? == "Conversion" {
                return Ok(ReadStep::Conversion(build_conversion(step)?));
            }
            Ok(ReadStep::Operation(build_coordinate_operation(step)?))
        })
        .collect::<Result<Vec<_>, Error>>()?;
    let neighbour_crs = |index: Option<usize>, end: bool| -> Result<Arc<Crs>, Error> {
        match index.map(|index| &read_steps[index]) {
            None if end => Ok(Arc::new(target_crs.clone())),
            None => Ok(Arc::new(source_crs.clone())),
            Some(ReadStep::Operation(operation)) if end => {
                Ok(Arc::new(operation.source_crs().clone()))
            }
            Some(ReadStep::Operation(operation)) => Ok(Arc::new(operation.target_crs().clone())),
            Some(ReadStep::Conversion(_)) => Err(parse_error(
                "two Conversion steps in a row leave the CRS between them unknown",
            )),
        }
    };
    let last_index = read_steps.len().saturating_sub(1);
    let mut steps = Vec::with_capacity(read_steps.len());
    for (index, read_step) in read_steps.iter().enumerate() {
        match read_step {
            ReadStep::Operation(operation) => steps.push(operation.clone()),
            // proj's fixSteps runs a conversion step between the crs of its neighbours
            ReadStep::Conversion(conversion) => {
                let previous = index.checked_sub(1);
                let next = (index < last_index).then_some(index + 1);
                steps.push(CoordinateOperation::Conversion {
                    conversion: conversion.clone(),
                    source_crs: neighbour_crs(previous, false)?,
                    target_crs: neighbour_crs(next, true)?,
                });
            }
        }
    }
    if steps.len() < 2 {
        return Err(parse_error(
            "ConcatenatedOperation must have at least 2 operations",
        ));
    }
    let usage = build_usage(j)?;
    Ok(ConcatenatedOperation {
        name: usage.name,
        identifiers: usage.identifiers,
        remarks: usage.remarks,
        domains: usage.domains,
        source_crs: Arc::new(source_crs),
        target_crs: Arc::new(target_crs),
        steps,
        accuracies: build_accuracies(j)?,
    })
}
