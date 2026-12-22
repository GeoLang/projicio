// adapted from PROJ src/iso19111/operation/coordinateoperationfactory.cpp (createOperations and the functions it calls) and src/iso19111/factory.cpp (createFromCoordinateReferenceSystemCodes, createFromCRSCodesWithIntermediates, createBetweenGeodeticCRSWithDatumBasedIntermediates, createGeodeticCRSFromDatum, createObjectsFromNameEx, getPointMotionOperationsFor) (MIT), see LICENSES/PROJ-MIT.txt

mod vertical;

pub(crate) use vertical::records_named_ignoring_ascii_case;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use super::candidate::{
    CandidateOperation, concatenate, crs_equivalent, is_null_transformation, point_motion_name,
};
use super::context::{IntermediateCrsUse, OperationAuthority, OperationContext};
use super::execution::{
    keeps_proj_string_extension, operation_through_proj_string_extensions, proj_string_export,
    runs_at_coordinate_epoch,
};
use super::extent::{AreaOfUse, BoundingBox, crs_area_of_use, pseudo_area, registry_area};
use super::filter::{
    Extents, filter_and_sort, filter_results, has_perfect_accuracy_result,
    rejected_for_missing_grid,
};
use super::synthesized::{
    axis_count, axis_order_reversal, ballpark_geocentric_translation, ballpark_geographic_offset,
    datum_name, epsg_method, geodetic_datum, geographic_geocentric_conversion,
    geographic_geocentric_latitude_conversion, intermediate_geographic_crs, is_same_geodetic_datum,
    longitude_rotation, null_geocentric_translation, transformation_name, unnamed_datum,
};
use crate::Error;
use crate::iso19111::authority_factory::{
    create_coordinate_operation, create_coordinate_reference_system,
    create_coordinate_reference_system_of, create_geodetic_datum_of,
    shared_coordinate_reference_system_of,
};
use crate::iso19111::common::ObjectDomain;
use crate::iso19111::common::{Measure, UnitOfMeasure};
use crate::iso19111::coordinate_system::{AxisOrder, EllipsoidalCs};
use crate::iso19111::crs_dimensions::{is_2d_part_of_3d, promote_to_3d};
use crate::iso19111::datum::{
    DatumEnsemble, GeodeticDatum, NON_EARTH_BODY, SAME_CELESTIAL_BODY_RELATIVE_ERROR, VerticalDatum,
};
use crate::iso19111::metadata::Extent;
use crate::iso19111::method_and_parameter_codes::METHOD_CHANGE_VERTICAL_UNIT;
use crate::iso19111::operation::{Conversion, Transformation};
use crate::iso19111::{
    BoundCrs, CoordinateEpochs, CoordinateOperation, Criterion, Crs, DerivedGeodeticBaseCrs,
    DerivedSingleBaseCrs, ExtractedGeographicCrs, GeographicCrs, NameSearch, NameTable,
    PointMotionOperation, ProjBasedOperation, VerticalHorizontalCrs, objects_named,
};
use crate::registry::{
    self, Authority, AuthorityCode, AuthorityCrsKind, CrsCode, CrsDefinitionKind,
    DirectedOperation, GeodeticCrsType, ObjectCode, OperationCode, OperationKind, OperationRecord,
};

// proj's createOperations stops at this recursion depth
const MAX_RECURSION_DEPTH: usize = 10;
const UNKNOWN_BASED_ON: &str = "Unknown based on ";

struct ResolvedCrs {
    crs: Arc<Crs>,
    extent: Option<AreaOfUse>,
}

fn intersection_of(extents: impl IntoIterator<Item = Option<AreaOfUse>>) -> Option<AreaOfUse> {
    // proj takes the next extent alone after an empty intersection
    extents
        .into_iter()
        .flatten()
        .fold(None, |intersection, extent| match intersection {
            Some(intersection) => intersection.intersection(&extent),
            None => Some(extent),
        })
}

fn registered_crs_code(code_space: &str, code: &str) -> Option<CrsCode<'static>> {
    match code_space {
        "EPSG" => {
            let code = code.parse().ok()?;
            registry::crs_definition(code).map(|_| CrsCode::Epsg(code))
        }
        "PROJ" => {
            registry::proj_compound_crs(code).map(|definition| CrsCode::Proj(definition.code))
        }
        "NKG" => registry::nkg_geodetic_crs(code).map(|definition| CrsCode::Nkg(definition.code)),
        code_space => {
            let authority = Authority::from_name(code_space)?;
            registry::authority_crs(AuthorityCode { authority, code })
                .map(|definition| CrsCode::Authority(definition.code))
        }
    }
}

pub(super) fn exact_name_search_up_to_two(authority: OperationAuthority) -> NameSearch {
    // the createObjectsFromName(name, {type}, false, 2) calls of the search
    NameSearch {
        authority,
        approximate: false,
        limit: Some(2),
    }
}

fn registered_code_by_name(
    crs: &Crs,
    table: NameTable,
    authority: OperationAuthority,
) -> Option<CrsCode<'static>> {
    // the single match the tryToIdentifyByName lambda of getResolvedCRS and the lookup by name of buildCRSIds take
    let name = crs.name();
    if matches!(name, "unknown" | "unnamed") {
        return None;
    }
    let matches = objects_named(table, name, exact_name_search_up_to_two(authority));
    let [found] = matches.as_slice() else {
        return None;
    };
    let code = registered_crs_code(found.code_space, found.code)
        .expect("CRSs of the name table are registered");
    Some(code)
}

fn registered_by_first_identifier(crs: &Crs) -> Result<Option<Arc<Crs>>, Error> {
    // getResolvedCRS builds the CRS of the first identifier through createGeographicCRS, createProjectedCRS or createCompoundCRS
    let Some(identifier) = crs.identifiers().first() else {
        return Ok(None);
    };
    // a code the registry does not hold raises NoSuchAuthorityCodeException in getResolvedCRS's catch
    let Some(code) = registered_crs_code(&identifier.code_space, &identifier.code) else {
        return Ok(None);
    };
    let registered = shared_coordinate_reference_system_of(code)?;
    // createGeographicCRS, createProjectedCRS and createCompoundCRS raise for a code of another kind
    let same_kind = matches!(
        (crs, registered.as_ref()),
        (
            Crs::Geographic(_) | Crs::DerivedGeographic(_),
            Crs::Geographic(_)
        ) | (Crs::Projected(_), Crs::Projected(_))
            | (Crs::Compound(_), Crs::Compound(_))
    );
    Ok(same_kind.then_some(registered))
}

struct RegisteredMatch {
    extent: Option<AreaOfUse>,
    equivalent: Option<Arc<Crs>>,
}

fn matched_against(
    crs: &Crs,
    registered: Option<Arc<Crs>>,
    extent: Option<AreaOfUse>,
) -> RegisteredMatch {
    let Some(registered) = registered else {
        return RegisteredMatch {
            extent,
            equivalent: None,
        };
    };
    // getResolvedCRS takes the extent of a match, equivalent or not, for a CRS that has no usage
    let extent = if crs_area_of_use(crs).is_none() {
        crs_area_of_use(&registered)
    } else {
        extent
    };
    let equivalent = crs_equivalent(&registered, crs).then_some(registered);
    RegisteredMatch { extent, equivalent }
}

impl RegisteredMatch {
    fn into_resolved(self, crs: &Crs) -> ResolvedCrs {
        ResolvedCrs {
            crs: self.equivalent.unwrap_or_else(|| Arc::new(crs.clone())),
            extent: self.extent,
        }
    }
}

fn resolved_crs(crs: &Crs, authority: OperationAuthority) -> Result<ResolvedCrs, Error> {
    // proj's CRS::getResolvedCRS
    let own_extent = crs_area_of_use(crs);
    let has_usage = own_extent.is_some();
    // proj's getExtentPossiblySynthetized intersects the components' extents of a compound CRS without usage
    let extent = match (crs, own_extent) {
        (Crs::Compound(compound), None) => {
            intersection_of(compound.components.iter().map(crs_area_of_use))
        }
        (_, own_extent) => own_extent,
    };
    let name_table = match crs {
        Crs::Geographic(geographic) if geographic.coordinate_system.axes.len() == 2 => {
            NameTable::Geographic2dCrs
        }
        // proj's DerivedGeographicCRS is a GeographicCRS
        Crs::DerivedGeographic(derived) if derived.coordinate_system.axes.len() == 2 => {
            NameTable::Geographic2dCrs
        }
        Crs::Geographic(_) | Crs::DerivedGeographic(_) => NameTable::Geographic3dCrs,
        Crs::Projected(_) => NameTable::ProjectedCrs,
        Crs::Compound(_) => NameTable::CompoundCrs,
        Crs::Geodetic(_)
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
        | Crs::DerivedParametric(_) => {
            return Ok(ResolvedCrs {
                crs: Arc::new(crs.clone()),
                extent,
            });
        }
    };
    if !crs.identifiers().is_empty() {
        let registered = registered_by_first_identifier(crs)?;
        return Ok(matched_against(crs, registered, extent).into_resolved(crs));
    }
    let registered = registered_code_by_name(crs, name_table, authority)
        .map(shared_coordinate_reference_system_of)
        .transpose()?;
    let matched = matched_against(crs, registered, extent);
    let Crs::Compound(compound) = crs else {
        return Ok(matched.into_resolved(crs));
    };
    // getResolvedCRS keeps a compound CRS whose vertical CRS has a geoid model
    let has_geoid = matches!(
        compound.components.as_slice(),
        [_, Crs::Vertical(vertical)] if !vertical.geoid_models.is_empty()
    );
    if matched.equivalent.is_some() && !has_geoid {
        return Ok(matched.into_resolved(crs));
    }
    if has_usage {
        return Ok(ResolvedCrs {
            crs: Arc::new(crs.clone()),
            extent: matched.extent,
        });
    }
    // getResolvedCRS intersects the extents of the resolved components of a compound CRS without usage
    let mut component_extents = Vec::new();
    for component in &compound.components {
        component_extents.push(resolved_crs(component, authority)?.extent);
    }
    Ok(ResolvedCrs {
        crs: Arc::new(crs.clone()),
        extent: intersection_of(component_extents),
    })
}

pub fn create_operations(
    source: &Crs,
    target: &Crs,
    context: &OperationContext,
) -> Result<Vec<CandidateOperation>, Error> {
    // proj's CoordinateOperationFactory::createOperations
    let source = resolved_crs(source, context.authority)?;
    let target = resolved_crs(target, context.authority)?;
    let mut search = Search::new(source.extent, target.extent, context, true);
    let operations = search.operations(&source.crs, &target.crs)?;
    Ok(filter_and_sort(
        operations,
        context,
        &search.extents(),
        true,
    ))
}

pub(super) fn accepts_coordinate_epoch(crs: &Crs) -> Result<bool, Error> {
    // proj's CoordinateMetadata::create takes a CRS that isDynamic(considerWGS84AsDynamic = true) calls dynamic, or whose datum has point motion operations
    let geodetic = crs.extract_geodetic_datum();
    let dynamic_geodetic = geodetic.is_some_and(|datum| match datum {
        GeodeticDatum::ReferenceFrame(frame) => {
            frame.dynamic.is_some() || frame.name == "World Geodetic System 1984"
        }
        GeodeticDatum::Ensemble(ensemble) => ensemble.name == "World Geodetic System 1984 ensemble",
    });
    let dynamic_vertical = crs.extract_vertical_crs().is_some_and(|vertical| {
        matches!(vertical.datum(), VerticalDatum::ReferenceFrame(frame) if frame.dynamic.is_some())
    });
    if dynamic_geodetic || dynamic_vertical {
        return Ok(true);
    }
    let Some(datum) = geodetic else {
        return Ok(false);
    };
    let context = OperationContext::new(OperationAuthority::Any);
    let mut search = Search::new(crs_area_of_use(crs), crs_area_of_use(crs), &context, true);
    Ok(!search.point_motion_operations_for(datum)?.is_empty())
}

fn create_operation_without_database(
    source: &Crs,
    target: &Crs,
) -> Result<CandidateOperation, Error> {
    // proj's CoordinateOperationFactory::createOperation, which has no authority factory
    let context = OperationContext::new(OperationAuthority::Any);
    let mut search = Search::new(
        crs_area_of_use(source),
        crs_area_of_use(target),
        &context,
        false,
    );
    let operations = search.operations(source, target)?;
    filter_and_sort(operations, &context, &search.extents(), false)
        .into_iter()
        .next()
        .ok_or_else(|| Error::NoOperation {
            source_crs: source.name().to_string(),
            target_crs: target.name().to_string(),
        })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RegistryAuthority {
    // an authority name of proj.db, such as "PROJ" or "IGNF"
    Named(&'static str),
    // proj's empty authority, which searches every authority at once
    Any,
}

const PROJ_AUTHORITY: RegistryAuthority = RegistryAuthority::Named("PROJ");

impl From<OperationAuthority> for RegistryAuthority {
    fn from(authority: OperationAuthority) -> Self {
        // the authority of an AuthorityFactory, whose hasAuthorityRestriction is false for the empty authority
        match authority {
            OperationAuthority::Any => RegistryAuthority::Any,
            OperationAuthority::Epsg => RegistryAuthority::Named("EPSG"),
        }
    }
}

impl RegistryAuthority {
    pub(crate) fn issues(self, authority: &str) -> bool {
        match self {
            RegistryAuthority::Named(name) => name == authority,
            RegistryAuthority::Any => true,
        }
    }

    fn issued(self, code: OperationCode<'_>) -> bool {
        self.issues(code.authority())
    }
}

fn issued_by_any(authorities: &[RegistryAuthority], code: OperationCode<'_>) -> bool {
    // findsOpsInRegistryWithIntermediate searches several authorities with "auth_name IN (...)", where the empty authority matches none
    match authorities {
        [authority] => authority.issued(code),
        several => several
            .iter()
            .any(|authority| *authority != RegistryAuthority::Any && authority.issued(code)),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Situation {
    SourceIsTarget,
    SourceIsSource,
    TargetIsTarget,
    TargetIsSource,
}

#[derive(Debug, Clone)]
struct DatumPivotStep {
    situation: Situation,
    code: OperationCode<'static>,
    bounding_box: BoundingBox,
}

#[derive(Clone, Copy)]
struct PivotCandidates<'c> {
    source: &'c Crs,
    target: &'c Crs,
}

struct PivotEpochChange {
    at_source: bool,
    operations: Vec<CandidateOperation>,
}

struct Search<'a> {
    context: &'a OperationContext,
    database: bool,
    source_extent: Option<AreaOfUse>,
    target_extent: Option<AreaOfUse>,
    in_datum_pivot: bool,
    // proj's inCreateOperationsWithIntermediate
    in_with_intermediate: bool,
    // proj's anti-recursion flags of the same names in its Context
    in_geographic_to_vertical_with_intermediate_vertical: bool,
    in_vertical_to_vertical_with_intermediate_vertical: bool,
    in_geographic_to_vertical_with_alternative_geographic: bool,
    in_engineering_with_intermediate: bool,
    // proj's skipHorizontalTransformation, set while createOperationsCompoundToGeog looks for vertical transforms
    skip_horizontal_transformation: bool,
    // proj's geogCRSOfVertCRSStack
    geographic_datum_of_vertical_crs: Vec<GeodeticDatum>,
    // the epochs proj's createOperations passes down
    coordinate_epochs: Option<CoordinateEpochs>,
    depth: usize,
    crs_by_code: HashMap<u32, Crs>,
    operation_by_code: HashMap<OperationCode<'static>, CandidateOperation>,
    // proj's cacheNameToCRS
    crs_code_by_name: HashMap<(NameTable, String), Option<CrsCode<'static>>>,
}

fn inverses(operations: Vec<CandidateOperation>) -> Result<Vec<CandidateOperation>, Error> {
    // proj's applyInverse
    operations.iter().map(CandidateOperation::inverse).collect()
}

struct DerivedCrsParts<'a> {
    base: Crs,
    deriving_conversion: &'a Conversion,
}

fn derived_crs_parts(crs: &Crs) -> Option<DerivedCrsParts<'_>> {
    // proj's ProjectedCRS and DerivedProjectedCRS are both a DerivedCRS
    match crs {
        Crs::Projected(projected) => Some(DerivedCrsParts {
            base: Crs::from((*projected.base_crs).clone()),
            deriving_conversion: &projected.conversion,
        }),
        Crs::DerivedProjected(derived) => Some(DerivedCrsParts {
            base: Crs::Projected((*derived.base_crs).clone()),
            deriving_conversion: &derived.deriving_conversion,
        }),
        Crs::DerivedGeographic(derived) => Some(DerivedCrsParts {
            base: Crs::from((*derived.base_crs).clone()),
            deriving_conversion: &derived.deriving_conversion,
        }),
        Crs::DerivedGeodetic(derived) => Some(DerivedCrsParts {
            base: Crs::from((*derived.base_crs).clone()),
            deriving_conversion: &derived.deriving_conversion,
        }),
        Crs::DerivedVertical(derived) => Some(DerivedCrsParts {
            base: Crs::Vertical((*derived.base_crs).clone()),
            deriving_conversion: &derived.deriving_conversion,
        }),
        Crs::DerivedEngineering(derived) => Some(DerivedCrsParts {
            base: match &*derived.base_crs {
                DerivedSingleBaseCrs::Single(base) => Crs::Engineering(base.clone()),
                DerivedSingleBaseCrs::Derived(base) => Crs::DerivedEngineering(base.clone()),
            },
            deriving_conversion: &derived.deriving_conversion,
        }),
        Crs::DerivedTemporal(derived) => Some(DerivedCrsParts {
            base: match &*derived.base_crs {
                DerivedSingleBaseCrs::Single(base) => Crs::Temporal(base.clone()),
                DerivedSingleBaseCrs::Derived(base) => Crs::DerivedTemporal(base.clone()),
            },
            deriving_conversion: &derived.deriving_conversion,
        }),
        Crs::DerivedParametric(derived) => Some(DerivedCrsParts {
            base: match &*derived.base_crs {
                DerivedSingleBaseCrs::Single(base) => Crs::Parametric(base.clone()),
                DerivedSingleBaseCrs::Derived(base) => Crs::DerivedParametric(base.clone()),
            },
            deriving_conversion: &derived.deriving_conversion,
        }),
        Crs::Geographic(_)
        | Crs::Geodetic(_)
        | Crs::Bound(_)
        | Crs::Vertical(_)
        | Crs::Compound(_)
        | Crs::Engineering(_)
        | Crs::Temporal(_)
        | Crs::Parametric(_) => None,
    }
}

struct SphericalPlanetocentric<'a> {
    name: &'a str,
    domains: &'a [ObjectDomain],
    datum: &'a GeodeticDatum,
}

impl SphericalPlanetocentric<'_> {
    fn intermediate_geographic_crs(&self) -> Crs {
        // proj's geographic CRS with the datum of a spherical planetocentric one
        intermediate_geographic_crs(
            format!("{} (geographic)", self.name),
            self.domains.to_vec(),
            self.datum.clone(),
            EllipsoidalCs::latitude_longitude(&UnitOfMeasure::degree()),
        )
    }
}

fn spherical_planetocentric(crs: &Crs) -> Option<SphericalPlanetocentric<'_>> {
    // proj's GeodeticCRS::isSphericalPlanetocentric, which a DerivedGeodeticCRS also is
    match crs {
        Crs::Geodetic(geodetic) if geodetic.is_spherical_planetocentric() => {
            Some(SphericalPlanetocentric {
                name: &geodetic.name,
                domains: &geodetic.domains,
                datum: &geodetic.datum,
            })
        }
        Crs::DerivedGeodetic(derived) if derived.is_spherical_planetocentric() => {
            Some(SphericalPlanetocentric {
                name: &derived.name,
                domains: &derived.domains,
                datum: derived.base_crs.datum(),
            })
        }
        _ => None,
    }
}

fn bound_of_spherical_planetocentric(
    crs: &Crs,
) -> Option<(&BoundCrs, SphericalPlanetocentric<'_>)> {
    let Crs::Bound(bound) = crs else {
        return None;
    };
    spherical_planetocentric(&bound.source_crs).map(|spherical| (bound, spherical))
}

fn base_is_equivalent(derived: &Crs, other: &Crs) -> bool {
    derived_crs_parts(derived).is_some_and(|parts| crs_equivalent(&parts.base, other))
}

fn datum_identifiers(datum: &GeodeticDatum) -> &[crate::iso19111::metadata::Identifier] {
    match datum {
        GeodeticDatum::ReferenceFrame(frame) => &frame.identifiers,
        GeodeticDatum::Ensemble(ensemble) => &ensemble.identifiers,
    }
}

fn datum_is_unknown(datum: &GeodeticDatum) -> bool {
    let name = match datum {
        GeodeticDatum::ReferenceFrame(frame) => frame.name.clone(),
        GeodeticDatum::Ensemble(ensemble) => ensemble.as_datum().name,
    };
    datum_identifiers(datum).is_empty()
        && (name.eq_ignore_ascii_case("unknown")
            || name
                .to_ascii_lowercase()
                .starts_with(&UNKNOWN_BASED_ON.to_ascii_lowercase()))
}

fn is_dynamic(datum: &GeodeticDatum) -> bool {
    matches!(datum, GeodeticDatum::ReferenceFrame(frame) if frame.dynamic.is_some())
}

fn geodetic_kind(crs: &Crs) -> Option<usize> {
    // proj's getType in createOperationsWithDatumPivot
    match crs {
        Crs::Geographic(geographic) if geographic.coordinate_system.axes.len() == 3 => Some(1),
        Crs::Geographic(_) => Some(0),
        Crs::Geodetic(_) => Some(2),
        Crs::Projected(_)
        | Crs::Bound(_)
        | Crs::Vertical(_)
        | Crs::Compound(_)
        | Crs::Engineering(_)
        | Crs::DerivedProjected(_)
        | Crs::DerivedGeographic(_)
        | Crs::DerivedGeodetic(_)
        | Crs::DerivedVertical(_)
        | Crs::Temporal(_)
        | Crs::Parametric(_)
        | Crs::DerivedEngineering(_)
        | Crs::DerivedTemporal(_)
        | Crs::DerivedParametric(_) => None,
    }
}

fn is_axis_order_reversal(operation: &CandidateOperation) -> bool {
    match &operation.operation {
        CoordinateOperation::Conversion { conversion, .. } => conversion
            .method
            .identifiers
            .iter()
            .any(|identifier| identifier.code == "9843" || identifier.code == "9844"),
        _ => false,
    }
}

fn has_only_proj_authority_steps(operations: &[CandidateOperation]) -> bool {
    // proj's hasResultSetOnlyResultsWithPROJStep
    operations.iter().all(|operation| {
        matches!(operation.operation, CoordinateOperation::Concatenated(_))
            && operation.steps().iter().any(|step| {
                step.identifiers().first().is_some_and(|identifier| {
                    matches!(
                        identifier.code_space.as_str(),
                        "PROJ" | "INVERSE(PROJ)" | "DERIVED_FROM(PROJ)"
                    )
                })
            })
    })
}

fn is_datum_in_ensemble(datum: &GeodeticDatum, ensemble: &GeodeticDatum) -> bool {
    let (GeodeticDatum::ReferenceFrame(frame), GeodeticDatum::Ensemble(ensemble)) =
        (datum, ensemble)
    else {
        return false;
    };
    ensemble
        .members
        .iter()
        .any(|member| frame.is_equivalent_without_aliases_to(member))
}

fn uses_only_ensemble_null_operations(operations: &[CandidateOperation]) -> bool {
    // proj's useOnlyIntermediateCRSThroughDatumEnsembleNullOp
    operations.iter().all(|operation| {
        let CoordinateOperation::Concatenated(concatenated) = &operation.operation else {
            return false;
        };
        let mut found = false;
        for step in &concatenated.steps {
            let identifiers = step.identifiers();
            if identifiers.len() != 1 || !identifiers[0].code_space.contains("PROJ") {
                continue;
            }
            let (Some(source), Some(target)) = (
                geodetic_datum(step.source_crs()),
                geodetic_datum(step.target_crs()),
            ) else {
                continue;
            };
            found = is_datum_in_ensemble(source, target) || is_datum_in_ensemble(target, source);
        }
        found
    })
}

fn irrelevant_pivot(
    operation: &CandidateOperation,
    source_code: CrsCode<'_>,
    target_code: CrsCode<'_>,
) -> bool {
    // proj's useIrrelevantPivot
    let CoordinateOperation::Concatenated(concatenated) = &operation.operation else {
        return false;
    };
    let steps = &concatenated.steps;
    let ends = [source_code.to_string(), target_code.to_string()];
    steps[..steps.len().saturating_sub(1)].iter().any(|step| {
        let identifiers = step.target_crs().identifiers();
        identifiers.len() == 1
            && ends.contains(&format!(
                "{}:{}",
                identifiers[0].code_space, identifiers[0].code
            ))
    })
}

fn leading_year(name: &str, prefix: &str) -> i32 {
    // atoi on the text after the prefix, with 80 to 99 read as 1980 to 1999
    let digits: String = name[prefix.len()..]
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    let value = digits.parse().unwrap_or(0);
    if (80..=99).contains(&value) {
        value + 1900
    } else {
        value
    }
}

struct PivotCheck {
    etrf_to_etrf: bool,
    nad83_csrs_to_nad83_csrs: bool,
    source_name: String,
    target_name: String,
}

impl PivotCheck {
    fn new(source: &Crs, target: &Crs) -> Self {
        Self {
            etrf_to_etrf: source.name().starts_with("ETRF") && target.name().starts_with("ETRF"),
            nad83_csrs_to_nad83_csrs: source.name().starts_with("NAD83(CSRS)")
                && target.name().starts_with("NAD83(CSRS)"),
            source_name: source.name().to_string(),
            target_name: target.name().to_string(),
        }
    }

    fn accepts(&self, intermediate: &Crs) -> bool {
        // proj's checkPivot in createFromCRSCodesWithIntermediates
        let name = intermediate.name();
        if self.etrf_to_etrf && name.starts_with("ITRF") {
            let source_year = leading_year(&self.source_name, "ETRF");
            let target_year = leading_year(&self.target_name, "ETRF");
            let intermediate_year = leading_year(name, "ITRF");
            if source_year > 0
                && target_year > 0
                && intermediate_year > 0
                && (intermediate_year < source_year.min(target_year)
                    || intermediate_year > source_year.max(target_year))
            {
                return false;
            }
        }
        !(self.nad83_csrs_to_nad83_csrs && (name == "NAD83" || name == "WGS 84"))
    }
}

fn replacement_uses_unknown_grid(replacement_code: u32) -> bool {
    let Some(replacement) =
        registry::operation_in_either_section(OperationCode::Epsg(replacement_code))
    else {
        return false;
    };
    let OperationKind::GridTransformation(parameters) = &replacement.kind else {
        return false;
    };
    parameters.grids.first().is_some_and(|grid| {
        registry::grid_alternative(grid.file_name)
            .is_none_or(|alternative| alternative.proj_grid_name.is_none())
    })
}

fn replacement_codes(superseded_code: u32) -> impl Iterator<Item = u32> {
    // proj's supersession joins require one source and target CRS and one proj.db table, which the registry keeps as the operation kind
    let superseded_kind =
        registry::operation_in_either_section(OperationCode::Epsg(superseded_code))
            .map(|operation| std::mem::discriminant(&operation.kind));
    registry::supersessions(superseded_code)
        .iter()
        .filter(move |supersession| {
            let replacement_kind = registry::operation_in_either_section(OperationCode::Epsg(
                supersession.replacement_code,
            ))
            .map(|operation| std::mem::discriminant(&operation.kind));
            supersession.same_source_target_crs
                && superseded_kind.is_some()
                && replacement_kind == superseded_kind
        })
        .map(|supersession| supersession.replacement_code)
}

fn superseded_by(code: OperationCode<'_>, kept: &HashSet<OperationCode<'static>>) -> bool {
    let OperationCode::Epsg(code) = code else {
        return false;
    };
    replacement_codes(code).any(|replacement| kept.contains(&OperationCode::Epsg(replacement)))
}

fn superseded_by_every_replacement(
    code: OperationCode<'_>,
    is_found: impl Fn(u32) -> bool,
) -> bool {
    // proj's supersession joins give a superseded operation one row per replacement, and drop each row for its replacement alone
    let OperationCode::Epsg(code) = code else {
        return false;
    };
    let mut replacements = replacement_codes(code).peekable();
    replacements.peek().is_some() && replacements.all(is_found)
}

fn accuracy_key(accuracy: Option<f64>) -> (usize, f64) {
    accuracy.map_or((1, f64::NEG_INFINITY), |accuracy| (0, accuracy))
}

#[derive(Clone, Copy)]
struct PivotPair {
    first: DirectedOperation,
    second: DirectedOperation,
    intermediate_code: CrsCode<'static>,
}

impl PivotPair {
    fn sort_key(&self) -> (usize, f64) {
        // sqlite orders a sum with a NULL in it first
        let (first_nulls, first) = accuracy_key(self.first.operation.accuracy);
        let (second_nulls, second) = accuracy_key(self.second.operation.accuracy);
        (first_nulls + second_nulls, first + second)
    }
}

pub(crate) struct GeodeticCrsDatum {
    crs_name: &'static str,
    pub(crate) datum_code_space: &'static str,
    pub(crate) datum_code: String,
}

pub(crate) fn geodetic_crs_datum(code: CrsCode<'_>) -> Option<GeodeticCrsDatum> {
    match code {
        CrsCode::Epsg(code) => {
            let Some(CrsDefinitionKind::Geodetic { datum_code, .. }) =
                registry::crs_definition(code).map(|definition| definition.kind)
            else {
                return None;
            };
            Some(GeodeticCrsDatum {
                crs_name: registry::metadata(code)?.name,
                datum_code_space: "EPSG",
                datum_code: datum_code.to_string(),
            })
        }
        CrsCode::Nkg(code) => registry::nkg_geodetic_crs(code).map(|definition| GeodeticCrsDatum {
            crs_name: definition.name,
            datum_code_space: "NKG",
            datum_code: definition.datum.code.to_string(),
        }),
        CrsCode::Authority(code) => {
            let definition = registry::authority_crs(code)?;
            let AuthorityCrsKind::Geodetic { datum_code, .. } = definition.kind else {
                return None;
            };
            Some(GeodeticCrsDatum {
                crs_name: definition.name,
                datum_code_space: datum_code.authority(),
                datum_code: datum_code.code_text(),
            })
        }
        CrsCode::Proj(_) => None,
    }
}

fn datum_publication_date(code_space: &str, code: &str) -> Option<&'static str> {
    match code_space {
        "EPSG" => registry::geodetic_datum(code.parse().ok()?)?.publication_date,
        "NKG" => {
            let crs_codes = registry::nkg_geodetic_crs_with_datum(code);
            registry::nkg_geodetic_crs(crs_codes.first()?)?
                .datum
                .publication_date
        }
        // proj.db has no publication date for a geodetic datum of another authority
        _ => None,
    }
}

fn crs_datum_publication_date(crs: &Crs) -> Option<&'static str> {
    let identifier = datum_identifiers(geodetic_datum(crs)?).first()?;
    datum_publication_date(&identifier.code_space, &identifier.code)
}

fn registry_authority_name(code_space: &str) -> Option<&'static str> {
    match code_space {
        "EPSG" => Some("EPSG"),
        "PROJ" => Some("PROJ"),
        "NKG" => Some("NKG"),
        code_space => Authority::from_name(code_space).map(Authority::name),
    }
}

fn registry_datum_code(code_space: &str, code: &str) -> Option<ObjectCode<'static>> {
    match code_space {
        "EPSG" => code.parse().ok().map(ObjectCode::Epsg),
        code_space => {
            let authority = Authority::from_name(code_space)?;
            let datum = registry::authority_geodetic_datum(ObjectCode::Authority(AuthorityCode {
                authority,
                code,
            }))?;
            Some(datum.code)
        }
    }
}

pub(crate) fn sqlite_code_order(
    authority: &'static str,
    code: String,
) -> (&'static str, bool, u64, String) {
    // sqlite's ORDER BY auth_name, code puts integer codes, which EPSG, ESRI and IAU_2015 have, before text codes and orders them by value
    let number = code.parse::<u64>().ok();
    (authority, number.is_none(), number.unwrap_or(0), code)
}

fn coordinate_operation_view_order(
    operation: &OperationRecord<'static>,
) -> (usize, (&'static str, bool, u64, String)) {
    // sqlite keeps rows with equal ORDER BY keys in the order of coordinate_operation_view, a UNION ALL of these tables
    let table = match operation.kind {
        OperationKind::GridTransformation(_) => 0,
        OperationKind::HelmertTransformation(_) => 1,
        OperationKind::OtherTransformation(_) | OperationKind::ProjStringTransformation(_) => 2,
        OperationKind::ConcatenatedOperation(_) => 3,
    };
    let code = operation.code;
    (table, sqlite_code_order(code.authority(), code.code_text()))
}

pub(crate) fn geodetic_crs_codes_with_datum(
    datum_code_space: &str,
    datum_code: &str,
    authority: RegistryAuthority,
) -> Vec<CrsCode<'static>> {
    // proj's "SELECT auth_name, code FROM geodetic_crs WHERE datum_auth_name = ? AND datum_code = ? AND deprecated = 0", with "AND auth_name = ?" for a named authority
    if datum_code_space == "NKG" {
        return registry::nkg_geodetic_crs_with_datum(datum_code)
            .into_iter()
            .map(CrsCode::Nkg)
            .filter(|code| authority.issues(code.authority()))
            .collect();
    }
    let Some(datum) = registry_datum_code(datum_code_space, datum_code) else {
        return Vec::new();
    };
    let epsg_codes = match datum {
        ObjectCode::Epsg(datum_code) => registry::geodetic_crs_with_datum(datum_code)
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
                    AuthorityCrsKind::Geodetic { datum_code, .. } if datum_code == datum
                )
        })
        .map(|definition| CrsCode::Authority(definition.code));
    let mut codes: Vec<CrsCode<'static>> = epsg_codes
        .into_iter()
        .chain(authority_codes)
        .filter(|code| authority.issues(code.authority()))
        .collect();
    codes.sort_by_key(|code| sqlite_code_order(code.authority(), code.code_text()));
    codes
}

pub(crate) fn geodetic_crs_type(code: CrsCode<'_>) -> Option<GeodeticCrsType> {
    match code {
        CrsCode::Epsg(code) => {
            match registry::crs_definition(code).map(|definition| definition.kind) {
                Some(CrsDefinitionKind::Geodetic { geodetic_type, .. }) => Some(geodetic_type),
                _ => None,
            }
        }
        CrsCode::Nkg(code) => {
            registry::nkg_geodetic_crs(code).map(|definition| definition.geodetic_type)
        }
        CrsCode::Authority(code) => match registry::authority_crs(code)?.kind {
            AuthorityCrsKind::Geodetic { geodetic_type, .. } => Some(geodetic_type),
            _ => None,
        },
        CrsCode::Proj(_) => None,
    }
}

fn geodetic_nature(crs: &Crs) -> GeodeticCrsType {
    // proj's getNatureOf in createOperationsEnsembleCRSToOtherGeodCRS, which counts every CRS that is not geographic as geocentric
    match crs {
        Crs::Geographic(geographic) if geographic.coordinate_system.axes.len() == 2 => {
            GeodeticCrsType::Geographic2D
        }
        Crs::Geographic(_) => GeodeticCrsType::Geographic3D,
        Crs::Geodetic(_)
        | Crs::Projected(_)
        | Crs::Bound(_)
        | Crs::Vertical(_)
        | Crs::Compound(_)
        | Crs::Engineering(_)
        | Crs::DerivedProjected(_)
        | Crs::DerivedGeographic(_)
        | Crs::DerivedGeodetic(_)
        | Crs::DerivedVertical(_)
        | Crs::Temporal(_)
        | Crs::Parametric(_)
        | Crs::DerivedEngineering(_)
        | Crs::DerivedTemporal(_)
        | Crs::DerivedParametric(_) => GeodeticCrsType::Geocentric,
    }
}

fn same_coordinate_system(crs: &Crs, other: &Crs) -> bool {
    match (crs, other) {
        (Crs::Geographic(geographic), Crs::Geographic(other)) => geographic
            .coordinate_system
            .is_equivalent_to(&other.coordinate_system),
        (Crs::Geodetic(geodetic), Crs::Geodetic(other)) => geodetic
            .coordinate_system
            .is_equivalent_to(&other.coordinate_system),
        _ => false,
    }
}

fn first_domain_extent(crs: &Crs) -> Option<&Extent> {
    // proj's domains()[0]->domainOfValidity() of a geodetic CRS
    let domains = match crs {
        Crs::Geographic(geographic) => &geographic.domains,
        Crs::Geodetic(geodetic) => &geodetic.domains,
        Crs::Projected(_)
        | Crs::Bound(_)
        | Crs::Vertical(_)
        | Crs::Compound(_)
        | Crs::Engineering(_)
        | Crs::DerivedProjected(_)
        | Crs::DerivedGeographic(_)
        | Crs::DerivedGeodetic(_)
        | Crs::DerivedVertical(_)
        | Crs::Temporal(_)
        | Crs::Parametric(_)
        | Crs::DerivedEngineering(_)
        | Crs::DerivedTemporal(_)
        | Crs::DerivedParametric(_) => return None,
    };
    domains.first()?.domain_of_validity.as_ref()
}

fn concatenated_or_raise(steps: Vec<CandidateOperation>) -> Result<CandidateOperation, Error> {
    // proj's createOperationsEnsembleCRSToOtherGeodCRS lets createComputeMetadata raise InvalidOperationEmptyIntersection
    let name = steps
        .iter()
        .map(CandidateOperation::name)
        .collect::<Vec<_>>()
        .join(" + ");
    concatenate(steps, true)?.ok_or_else(|| Error::Factory {
        kind: "coordinate operation",
        code: name,
        reason: "empty intersection of area of validity of concatenated operations".to_string(),
    })
}

#[derive(Clone, Copy)]
struct EnsembleEnds<'c> {
    ensemble_crs: &'c Crs,
    ensemble: &'c Arc<DatumEnsemble>,
    other_crs: &'c Crs,
    other_datum: &'c GeodeticDatum,
}

fn operations_between_any(
    source_code: CrsCode<'_>,
    target_code: CrsCode<'_>,
) -> Vec<DirectedOperation> {
    let mut operations = registry::operations_between(source_code, target_code);
    operations.extend(registry::non_geodetic_operations_between(
        source_code,
        target_code,
    ));
    operations
}

fn operations_from_any(crs_code: CrsCode<'_>) -> Vec<DirectedOperation> {
    let mut operations = registry::operations_from(crs_code);
    operations.extend(registry::non_geodetic_operations_from(crs_code));
    operations
}

fn promoted_to_3d(operation: CandidateOperation) -> Result<CandidateOperation, Error> {
    // the sourceAndTargetAre3D branch of proj's createTransformations, setCRSs on every step promoted to 3D
    if !matches!(operation.operation, CoordinateOperation::Concatenated(_)) {
        let source = promote_to_3d(operation.source_crs());
        let target = promote_to_3d(operation.target_crs());
        return Ok(operation.with_crs(&source, &target));
    }
    let steps = operation
        .step_candidates()
        .into_iter()
        .map(|step| {
            let source = promote_to_3d(step.source_crs());
            let target = promote_to_3d(step.target_crs());
            step.with_crs(&source, &target)
        })
        .collect();
    concatenate(steps, true)?.ok_or_else(|| Error::Factory {
        kind: "coordinate operation",
        code: operation.name().to_string(),
        reason: "empty intersection of area of validity of concatenated operations".to_string(),
    })
}

impl<'a> Search<'a> {
    fn new(
        source_extent: Option<AreaOfUse>,
        target_extent: Option<AreaOfUse>,
        context: &'a OperationContext,
        database: bool,
    ) -> Self {
        Self {
            context,
            database,
            source_extent,
            target_extent,
            in_datum_pivot: false,
            in_with_intermediate: false,
            in_geographic_to_vertical_with_intermediate_vertical: false,
            in_vertical_to_vertical_with_intermediate_vertical: false,
            in_geographic_to_vertical_with_alternative_geographic: false,
            in_engineering_with_intermediate: false,
            skip_horizontal_transformation: false,
            geographic_datum_of_vertical_crs: Vec::new(),
            coordinate_epochs: context.coordinate_epochs,
            depth: 0,
            crs_by_code: HashMap::new(),
            operation_by_code: HashMap::new(),
            crs_code_by_name: HashMap::new(),
        }
    }

    fn extents(&self) -> Extents<'_> {
        Extents {
            source: self.source_extent.as_ref(),
            target: self.target_extent.as_ref(),
        }
    }

    fn registry_crs(&mut self, code: u32) -> Result<Crs, Error> {
        if let Some(crs) = self.crs_by_code.get(&code) {
            return Ok(crs.clone());
        }
        let crs = create_coordinate_reference_system(code)?;
        self.crs_by_code.insert(code, crs.clone());
        Ok(crs)
    }

    fn registry_operation(
        &mut self,
        code: OperationCode<'static>,
    ) -> Result<CandidateOperation, Error> {
        if let Some(operation) = self.operation_by_code.get(&code) {
            return Ok(operation.clone());
        }
        let operation = CandidateOperation::new(create_coordinate_operation(code)?);
        self.operation_by_code.insert(code, operation.clone());
        Ok(operation)
    }

    fn directed_operation(
        &mut self,
        directed: &DirectedOperation,
    ) -> Result<CandidateOperation, Error> {
        let operation = self.registry_operation(directed.operation.code)?;
        if directed.inverse {
            return operation.inverse();
        }
        Ok(operation)
    }

    fn registry_crs_codes(&mut self, crs: &Crs) -> Result<Vec<CrsCode<'static>>, Error> {
        // proj's buildCRSIds
        let mut codes = Vec::new();
        for identifier in crs.identifiers() {
            let code_space = if identifier.code_space.eq_ignore_ascii_case("EPSG") {
                "EPSG"
            } else {
                identifier.code_space.as_str()
            };
            let Some(code) = registered_crs_code(code_space, &identifier.code) else {
                continue;
            };
            // proj's buildCRSIds skips an identifier its factory cannot build
            let consistent = self.registered_crs(code).is_ok_and(|registered| {
                registered.is_equivalent_without_aliases_to(
                    crs,
                    Criterion::EquivalentExceptAxisOrderGeogcrs,
                )
            });
            if consistent {
                codes.push(code);
            }
        }
        if !codes.is_empty() || crs.name().eq_ignore_ascii_case("unknown") {
            return Ok(codes);
        }
        Ok(self
            .equivalent_registry_code_by_name(crs)?
            .into_iter()
            .collect())
    }

    fn equivalent_registry_code_by_name(
        &mut self,
        crs: &Crs,
    ) -> Result<Option<CrsCode<'static>>, Error> {
        // the lookup by name of proj's buildCRSIds, for a CRS left without an identifier
        let table = match crs {
            Crs::Geographic(geographic) if datum_name(&geographic.datum) == "unknown" => {
                return Ok(None);
            }
            Crs::Geographic(geographic) if geographic.coordinate_system.axes.len() == 2 => {
                NameTable::Geographic2dCrs
            }
            Crs::Geographic(_) => NameTable::Geographic3dCrs,
            Crs::Projected(_) => NameTable::ProjectedCrs,
            Crs::Vertical(_) => NameTable::VerticalCrs,
            Crs::Geodetic(_)
            | Crs::Bound(_)
            | Crs::Compound(_)
            | Crs::Engineering(_)
            | Crs::DerivedProjected(_)
            | Crs::DerivedGeographic(_)
            | Crs::DerivedGeodetic(_)
            | Crs::DerivedVertical(_)
            | Crs::Temporal(_)
            | Crs::Parametric(_)
            | Crs::DerivedEngineering(_)
            | Crs::DerivedTemporal(_)
            | Crs::DerivedParametric(_) => {
                return Ok(None);
            }
        };
        // buildCRSIds caches the outcome by name, so a later CRS of that name skips the equivalence check
        let key = (table, crs.name().to_string());
        if let Some(cached) = self.crs_code_by_name.get(&key) {
            return Ok(*cached);
        }
        let code = match registered_code_by_name(crs, table, self.context.authority) {
            Some(code) => {
                crs_equivalent(crs, &create_coordinate_reference_system_of(code)?).then_some(code)
            }
            None => None,
        };
        self.crs_code_by_name.insert(key, code);
        Ok(code)
    }

    fn registry_authorities_between(
        &self,
        source_code: CrsCode<'_>,
        target_code: CrsCode<'_>,
    ) -> Vec<RegistryAuthority> {
        // proj's getCandidateAuthorities
        if self.context.authority == OperationAuthority::Epsg {
            return vec![RegistryAuthority::from(self.context.authority)];
        }
        let allowed =
            registry::allowed_authorities(source_code.authority(), target_code.authority());
        if allowed.is_empty() {
            return vec![RegistryAuthority::Any];
        }
        allowed
            .into_iter()
            .map(|name| match name {
                "any" => RegistryAuthority::Any,
                name => RegistryAuthority::Named(name),
            })
            .collect()
    }

    fn operations(&mut self, source: &Crs, target: &Crs) -> Result<Vec<CandidateOperation>, Error> {
        if self.depth == MAX_RECURSION_DEPTH {
            return Err(Error::Factory {
                kind: "coordinate operations",
                code: format!("{} to {}", source.name(), target.name()),
                reason: "Too deep recursion in createOperations()".to_string(),
            });
        }
        self.depth += 1;
        let operations = self.operations_at_depth(source, target);
        self.depth -= 1;
        operations
    }

    fn operations_at_depth(
        &mut self,
        source: &Crs,
        target: &Crs,
    ) -> Result<Vec<CandidateOperation>, Error> {
        // proj's createOperations runs createOperationsFromProj4Ext alone when either CRS keeps a PROJ string
        if keeps_proj_string_extension(source) || keeps_proj_string_extension(target) {
            let operation = operation_through_proj_string_extensions(source, target)?;
            return Ok(vec![CandidateOperation::new(operation)]);
        }
        let mut found = Vec::new();
        if self.database
            && !base_is_equivalent(source, target)
            && !base_is_equivalent(target, source)
            && self.create_operations_from_database(source, target, &mut found)?
        {
            return Ok(found);
        }
        if let Some(spherical) = spherical_planetocentric(source) {
            self.spherical_planetocentric_to(source, &spherical, target, &mut found)?;
            return Ok(found);
        }
        if spherical_planetocentric(target).is_some() {
            return inverses(self.operations(target, source)?);
        }
        if geodetic_datum(source).is_some() && geodetic_datum(target).is_some() {
            self.geodetic_to_geodetic(source, target, &mut found, false)?;
            return Ok(found);
        }
        if let Some((bound, spherical)) = bound_of_spherical_planetocentric(source) {
            self.bound_of_spherical_planetocentric_to(
                source, bound, &spherical, target, &mut found,
            )?;
            return Ok(found);
        }
        if !matches!(source, Crs::Bound(_)) && bound_of_spherical_planetocentric(target).is_some() {
            return inverses(self.operations(target, source)?);
        }
        if let Some(parts) = derived_crs_parts(source) {
            self.derived_to(parts, source, target, &mut found)?;
            return Ok(found);
        }
        if derived_crs_parts(target).is_some() {
            return inverses(self.operations(target, source)?);
        }
        match (source, target) {
            (Crs::Bound(bound), Crs::Geographic(target_geographic)) => {
                self.bound_to_geographic(source, bound, target, target_geographic, &mut found)?;
            }
            (Crs::Bound(_), Crs::Geodetic(_)) => {
                self.create_operations_to_geocentric(source, target, &mut found)?;
            }
            (Crs::Geographic(_) | Crs::Geodetic(_), Crs::Bound(_)) => {
                return inverses(self.operations(target, source)?);
            }
            (Crs::Bound(bound), Crs::Vertical(vertical)) => {
                self.bound_to_vertical(bound, target, vertical, &mut found)?;
            }
            (Crs::Vertical(_), Crs::Bound(_)) => {
                return inverses(self.operations(target, source)?);
            }
            (Crs::Vertical(source_vertical), Crs::Vertical(target_vertical)) => {
                found.push(vertical::vertical_to_vertical(
                    source,
                    source_vertical,
                    target,
                    target_vertical,
                )?);
            }
            (Crs::Vertical(vertical), Crs::Geographic(geographic)) => {
                found.extend(self.vertical_to_geographic(source, vertical, target, geographic)?);
            }
            (Crs::Geographic(_), Crs::Vertical(_)) => {
                return inverses(self.operations(target, source)?);
            }
            (Crs::Bound(bound), Crs::Bound(other)) => {
                self.bound_to_bound(bound, other, &mut found)?;
            }
            (Crs::Compound(compound), Crs::Geographic(geographic)) => {
                self.compound_to_geographic(source, compound, target, geographic, &mut found)?;
            }
            (Crs::Compound(_), Crs::Geodetic(_)) => {
                self.create_operations_to_geocentric(source, target, &mut found)?;
            }
            (Crs::Geographic(_) | Crs::Geodetic(_), Crs::Compound(_)) => {
                return inverses(self.operations(target, source)?);
            }
            (Crs::Compound(compound), Crs::Compound(other)) => {
                self.compound_to_compound(source, compound, target, other, &mut found)?;
            }
            (Crs::Engineering(_), _) if crs_equivalent(source, target) => {
                found.push(vertical::engineering_identity(source, target));
            }
            _ => {}
        }
        Ok(found)
    }

    fn has_too_small_areas(&self, operations: &[CandidateOperation]) -> bool {
        // proj's hasTooSmallAreas, whose limit of 10 keeps the search short between WGS 84 and NAD83(CSRS)v2
        if operations.is_empty() || operations.len() >= 10 {
            return false;
        }
        let area_of_interest = self.context.area_of_interest.as_ref();
        let target_area = match (area_of_interest, &self.source_extent, &self.target_extent) {
            (Some(area), _, _) => pseudo_area(Some(area)),
            (None, Some(source), Some(target)) => pseudo_area(source.intersection(target).as_ref()),
            (None, Some(source), None) => pseudo_area(Some(source)),
            (None, None, target) => pseudo_area(target.as_ref()),
        };
        if target_area <= 0.0 {
            return false;
        }
        !operations.iter().any(|operation| {
            let Some(extent) = operation.area_of_use() else {
                return false;
            };
            let area = match (area_of_interest, &self.source_extent, &self.target_extent) {
                (Some(area_of_interest), _, _) => {
                    pseudo_area(extent.intersection(area_of_interest).as_ref())
                }
                (None, Some(source), Some(target)) => {
                    let x = extent.intersection(source);
                    let y = extent.intersection(target);
                    let both = match (&x, &y) {
                        (Some(x), Some(y)) => pseudo_area(x.intersection(y).as_ref()),
                        _ => 0.0,
                    };
                    pseudo_area(x.as_ref()) + pseudo_area(y.as_ref()) - both
                }
                (None, Some(source), None) => pseudo_area(extent.intersection(source).as_ref()),
                (None, None, Some(target)) => pseudo_area(extent.intersection(target).as_ref()),
                (None, None, None) => pseudo_area(Some(&extent)),
            };
            area > 0.5 * target_area
        })
    }

    fn inverses_of_reversed_search(
        &mut self,
        reversed_search: impl FnOnce(&mut Self) -> Result<Vec<CandidateOperation>, Error>,
    ) -> Result<Vec<CandidateOperation>, Error> {
        let swapped = self.coordinate_epochs.map(|epochs| CoordinateEpochs {
            source: epochs.target,
            target: epochs.source,
        });
        let coordinate_epochs = std::mem::replace(&mut self.coordinate_epochs, swapped);
        let reversed = reversed_search(self);
        self.coordinate_epochs = coordinate_epochs;
        inverses(reversed?)
    }

    fn create_operations_from_database(
        &mut self,
        source: &Crs,
        target: &Crs,
        found: &mut Vec<CandidateOperation>,
    ) -> Result<bool, Error> {
        // proj's createOperationsFromDatabase
        match (source, target) {
            (Crs::Geographic(_), Crs::Vertical(_)) => {
                let mut reversed = Vec::new();
                self.create_operations_from_database(target, source, &mut reversed)?;
                *found = inverses(reversed)?;
            }
            (Crs::Vertical(vertical), Crs::Geographic(geographic)) => {
                *found =
                    inverses(self.geographic_to_vertical_from_geoid(target, source, vertical)?)?;
                if !found.is_empty() {
                    found.push(self.vertical_to_geographic_synthesized(
                        source, vertical, target, geographic,
                    )?);
                }
            }
            _ => {}
        }
        if !found.is_empty() {
            return Ok(true);
        }
        let epoch_change = self
            .coordinate_epochs
            .filter(|epochs| epochs.source != epochs.target);
        if let Some(epochs) = epoch_change {
            if self.point_motion_between_epochs(source, target, epochs, found)? {
                return Ok(true);
            }
        }

        let direct = self.find_ops_in_registry_direct(source, target)?;
        *found = direct.operations;
        let mut direct_non_empty_before_filtering = direct.non_empty_before_filtering;
        if has_perfect_accuracy_result(found, self.context, &self.extents()) {
            return Ok(true);
        }
        let mut filter_and_check_perfect = false;
        let geodetic = match (geodetic_datum(source), geodetic_datum(target)) {
            (Some(source_datum), Some(target_datum)) => Some((source_datum, target_datum)),
            _ => None,
        };
        let same_geodetic_datum = geodetic.is_some_and(|(source_datum, target_datum)| {
            is_same_geodetic_datum(source_datum, target_datum)
        });
        // proj's DerivedVerticalCRS is a VerticalCRS
        let is_vertical = |crs: &Crs| matches!(crs, Crs::Vertical(_) | Crs::DerivedVertical(_));
        let vertical_end = is_vertical(source) || is_vertical(target);
        if vertical_end {
            if found.is_empty() {
                let promoted = match (source, target) {
                    (Crs::Geographic(geographic), Crs::Vertical(_))
                        if geographic.coordinate_system.axes.len() == 2 =>
                    {
                        Some((promote_to_3d(source), target.clone()))
                    }
                    (Crs::Vertical(_), Crs::Geographic(geographic))
                        if geographic.coordinate_system.axes.len() == 2 =>
                    {
                        Some((source.clone(), promote_to_3d(target)))
                    }
                    _ => None,
                };
                if let Some((promoted_source, promoted_target)) = promoted {
                    let direct =
                        self.find_ops_in_registry_direct(&promoted_source, &promoted_target)?;
                    direct_non_empty_before_filtering = direct.non_empty_before_filtering;
                    found.extend(
                        direct
                            .operations
                            .into_iter()
                            .map(|operation| operation.with_crs(source, target)),
                    );
                }
            }
            if found.is_empty() {
                self.create_operations_from_database_with_vertical_crs(source, target, found)?;
            }
        } else if geodetic.is_some()
            && found.is_empty()
            && !same_geodetic_datum
            && !self.in_datum_pivot
        {
            self.with_datum_pivot(found, source, target)?;
            filter_and_check_perfect = !found.is_empty();
        } else if geodetic.is_none()
            && found.is_empty()
            && !self.in_engineering_with_intermediate
            && self.context.intermediate_crs_use != IntermediateCrsUse::Never
        {
            if source.is_engineering() {
                *found = self.engineering_with_intermediate(source, target)?;
            }
            if found.is_empty() && target.is_engineering() {
                *found = self.inverses_of_reversed_search(|search| {
                    search.engineering_with_intermediate(target, source)
                })?;
            }
        }

        let mut found_instantiable = false;
        if found.len() == 1 {
            found_instantiable = proj_string_export(&found[0]).exportable
                && runs_at_coordinate_epoch(&found[0], self.context.coordinate_epoch);
            if !found_instantiable {
                direct_non_empty_before_filtering = false;
            }
        } else if found.len() > 1 {
            found_instantiable = true;
        }

        let intermediate_allowed =
            self.context.intermediate_crs_use == IntermediateCrsUse::IfNoDirectTransformation;
        if !same_geodetic_datum
            && !self.in_with_intermediate
            && (found.is_empty() || !found_instantiable)
            && !direct_non_empty_before_filtering
            && intermediate_allowed
        {
            let with_intermediate = self.find_ops_with_intermediate(source, target, false)?;
            found.extend(with_intermediate);
            filter_and_check_perfect = !found.is_empty();
        }

        // proj's useOnlyReplacedOperations, which runs only when the direct search found operations before filtering
        let only_replaced_operations = direct_non_empty_before_filtering
            && found
                .iter()
                .all(|operation| operation.operation.remarks().contains("Replaced by"));
        let mut tried_through_intermediate = false;
        if !self.in_datum_pivot
            && !self.in_with_intermediate
            && !same_geodetic_datum
            && intermediate_allowed
            && (!direct_non_empty_before_filtering || only_replaced_operations)
        {
            if let Some((source_datum, target_datum)) = geodetic {
                let too_small_areas = self.has_too_small_areas(found);
                let all_need_epoch = found
                    .iter()
                    .all(CandidateOperation::requires_coordinate_epoch);
                if found.is_empty()
                    || only_replaced_operations
                    || too_small_areas
                    || (all_need_epoch && !is_dynamic(source_datum) && !is_dynamic(target_datum))
                    || uses_only_ensemble_null_operations(found)
                {
                    let names: HashSet<String> = if too_small_areas {
                        found
                            .iter()
                            .map(|operation| operation.name().to_string())
                            .collect()
                    } else {
                        HashSet::new()
                    };
                    tried_through_intermediate = true;
                    let with_intermediate =
                        self.find_ops_with_intermediate(source, target, true)?;
                    if too_small_areas && !found.is_empty() {
                        found.extend(
                            with_intermediate
                                .into_iter()
                                .filter(|operation| !names.contains(operation.name())),
                        );
                    } else {
                        found.extend(with_intermediate);
                    }
                    filter_and_check_perfect = !found.is_empty();
                }
            }
        }

        // proj leaves out ETRS89 to WGS 84, where both datums are ensembles, and its tuned results between GDA94 or GDA2020 and WGS 84
        let ensemble_at_source = match geodetic {
            Some((GeodeticDatum::Ensemble(ensemble), frame @ GeodeticDatum::ReferenceFrame(_))) => {
                Some((true, ensemble, frame))
            }
            Some((frame @ GeodeticDatum::ReferenceFrame(_), GeodeticDatum::Ensemble(ensemble))) => {
                Some((false, ensemble, frame))
            }
            _ => None,
        };
        let gda = |crs: &Crs| matches!(crs.name(), "GDA94" | "GDA2020");
        let gda_and_wgs84 = (gda(source) && target.name() == "WGS 84")
            || (source.name() == "WGS 84" && gda(target));
        if let Some((at_source, ensemble, frame)) = ensemble_at_source {
            let ensemble_datum = GeodeticDatum::Ensemble(ensemble.clone());
            let through_members = !tried_through_intermediate
                && !self.in_with_intermediate
                && !self.in_datum_pivot
                && !same_geodetic_datum
                && !is_datum_in_ensemble(frame, &ensemble_datum)
                && !gda_and_wgs84;
            if through_members {
                let (ensemble_crs, other_crs) = if at_source {
                    (source, target)
                } else {
                    (target, source)
                };
                let ends = EnsembleEnds {
                    ensemble_crs,
                    ensemble,
                    other_crs,
                    other_datum: frame,
                };
                let member_operations = if at_source {
                    self.ensemble_crs_to_other_geodetic_crs(ends)?
                } else {
                    // proj searches the symmetrical case with the target epoch at the source end
                    self.inverses_of_reversed_search(|search| {
                        search.ensemble_crs_to_other_geodetic_crs(ends)
                    })?
                };
                found.extend(member_operations);
                filter_and_check_perfect = !found.is_empty();
            }
        }

        Ok(filter_and_check_perfect
            && has_perfect_accuracy_result(found, self.context, &self.extents()))
    }

    fn engineering_with_intermediate(
        &mut self,
        engineering: &Crs,
        target: &Crs,
    ) -> Result<Vec<CandidateOperation>, Error> {
        // proj's createOperationsEngineeringWithIntermediate, as for EPSG:11378 to EPSG:4277 through EPSG:11388 and EPSG:27700
        self.in_engineering_with_intermediate = true;
        let result = (|| -> Result<Vec<CandidateOperation>, Error> {
            let mut found = Vec::new();
            for first in inverses(self.find_ops_in_registry_direct_to(engineering)?)? {
                let intermediate = first.target_crs().clone();
                if crs_equivalent(&intermediate, target) {
                    continue;
                }
                for second in self.operations(&intermediate, target)? {
                    found.extend(concatenate(vec![first.clone(), second], true)?);
                }
            }
            Ok(found)
        })();
        self.in_engineering_with_intermediate = false;
        result
    }

    fn ensemble_crs_to_other_geodetic_crs(
        &mut self,
        ends: EnsembleEnds,
    ) -> Result<Vec<CandidateOperation>, Error> {
        // proj's createOperationsEnsembleCRSToOtherGeodCRS, whose anti-recursion guard sets these two flags and clears them on return
        self.in_with_intermediate = true;
        self.in_datum_pivot = true;
        let operations = self.through_ensemble_members(ends);
        self.in_with_intermediate = false;
        self.in_datum_pivot = false;
        operations
    }

    fn through_ensemble_members(
        &mut self,
        ends: EnsembleEnds,
    ) -> Result<Vec<CandidateOperation>, Error> {
        let Some(other_extent) = first_domain_extent(ends.other_crs) else {
            return Ok(Vec::new());
        };
        let other_area = AreaOfUse::from_extent(other_extent);
        let three_dimensional =
            axis_count(ends.ensemble_crs) == 3 && axis_count(ends.other_crs) == 3;
        let intermediate_types: &[GeodeticCrsType] = if three_dimensional {
            &[GeodeticCrsType::Geographic3D, GeodeticCrsType::Geocentric]
        } else {
            &[GeodeticCrsType::Geographic2D]
        };
        let mut found = Vec::new();
        for intermediate_type in intermediate_types {
            for member in &ends.ensemble.members {
                let Some(member_extent) = member
                    .domains
                    .first()
                    .and_then(|domain| domain.domain_of_validity.as_ref())
                else {
                    continue;
                };
                // proj's Extent::intersects compares bounding boxes only where both extents have one
                let member_area = AreaOfUse::from_extent(member_extent);
                let intersects = |area: &AreaOfUse| {
                    member_area
                        .as_ref()
                        .is_none_or(|member_area| member_area.intersects(area))
                };
                let within_other = other_area.as_ref().is_none_or(intersects);
                let within_area_of_interest = self
                    .context
                    .area_of_interest
                    .as_ref()
                    .is_none_or(intersects);
                if !within_other || !within_area_of_interest {
                    continue;
                }
                let member_datum = GeodeticDatum::ReferenceFrame(Arc::new(member.clone()));
                for member_crs in self.geodetic_crss_of_type(&member_datum, *intermediate_type)? {
                    found.extend(self.through_ensemble_member(ends, &member_crs)?);
                }
            }
        }
        Ok(found)
    }

    fn through_ensemble_member(
        &mut self,
        ends: EnsembleEnds,
        member_crs: &Crs,
    ) -> Result<Vec<CandidateOperation>, Error> {
        // the loop body of proj's createOperationsEnsembleCRSToOtherGeodCRS for one CRS of an ensemble member
        let mut operations = Vec::new();
        let mut last_conversions = Vec::new();
        if geodetic_nature(member_crs) == GeodeticCrsType::Geocentric
            && geodetic_nature(ends.other_crs) == GeodeticCrsType::Geographic3D
        {
            let other_geocentric = self
                .geodetic_crss_of_type(ends.other_datum, GeodeticCrsType::Geocentric)?
                .into_iter()
                .next();
            if let Some(other_geocentric) = other_geocentric {
                operations = self.operations(member_crs, &other_geocentric)?;
                last_conversions =
                    self.operations_at_target_epoch(&other_geocentric, ends.other_crs)?;
            }
        }
        if operations.is_empty() {
            last_conversions.clear();
            operations = self.operations(member_crs, ends.other_crs)?;
        }
        let operations: Vec<CandidateOperation> = operations
            .into_iter()
            .filter(|operation| !operation.has_ballpark_transformation)
            .collect();
        let last_conversion = last_conversions.into_iter().next();

        let mut found = Vec::new();
        if same_coordinate_system(member_crs, ends.ensemble_crs) {
            for operation in operations {
                let interpolates_in_member = operation
                    .interpolation_crs()
                    .is_some_and(|interpolation| crs_equivalent(interpolation, member_crs));
                let operation = if interpolates_in_member {
                    operation.with_interpolation_crs(ends.ensemble_crs)
                } else {
                    operation
                };
                let chained = match &last_conversion {
                    Some(last_conversion) => {
                        let step_target = operation.target_crs().clone();
                        concatenated_or_raise(vec![
                            operation.with_crs(ends.ensemble_crs, &step_target),
                            last_conversion.clone(),
                        ])?
                    }
                    None => operation.with_crs(ends.ensemble_crs, ends.other_crs),
                };
                found.push(chained);
            }
            return Ok(found);
        }

        let mut first_conversions = Vec::new();
        let mut firsts = Vec::new();
        if geodetic_nature(member_crs) == GeodeticCrsType::Geocentric
            && geodetic_nature(ends.ensemble_crs) == GeodeticCrsType::Geographic3D
        {
            let ensemble_datum = GeodeticDatum::Ensemble(ends.ensemble.clone());
            let ensemble_geocentric = self
                .geodetic_crss_of_type(&ensemble_datum, GeodeticCrsType::Geocentric)?
                .into_iter()
                .next();
            if let Some(ensemble_geocentric) = ensemble_geocentric {
                first_conversions =
                    self.operations_at_source_epoch(ends.ensemble_crs, &ensemble_geocentric)?;
                // proj clears inCreateOperationsWithDatumPivotAntiRecursion for this one search
                self.in_datum_pivot = false;
                let searched = self.operations_at_source_epoch(&ensemble_geocentric, member_crs);
                self.in_datum_pivot = true;
                firsts = searched?;
            }
        }
        if firsts.is_empty() {
            first_conversions.clear();
            firsts = self.operations_at_source_epoch(ends.ensemble_crs, member_crs)?;
        }
        let Some(first) = firsts
            .into_iter()
            .next()
            .filter(|first| !first.has_ballpark_transformation)
        else {
            return Ok(found);
        };
        let first_conversion = first_conversions.into_iter().next();
        for operation in operations {
            let mut steps: Vec<CandidateOperation> = first_conversion.iter().cloned().collect();
            steps.push(first.clone());
            steps.push(operation);
            steps.extend(last_conversion.iter().cloned());
            found.push(concatenated_or_raise(steps)?);
        }
        Ok(found)
    }

    fn point_motion_operations_for(
        &mut self,
        datum: &GeodeticDatum,
    ) -> Result<Vec<PointMotionOperation>, Error> {
        // proj's AuthorityFactory::getPointMotionOperationsFor: operations from a CRS of the datum to the same CRS
        let mut seen = HashSet::new();
        let mut point_motions = Vec::new();
        for crs_code in self.geodetic_crs_codes_of_datum(datum, None)? {
            for directed in operations_between_any(crs_code, crs_code) {
                let code = directed.operation.code;
                if directed.inverse
                    || !RegistryAuthority::from(self.context.authority).issued(code)
                    || !seen.insert(code)
                {
                    continue;
                }
                if let CoordinateOperation::PointMotion(point_motion) =
                    self.registry_operation(code)?.operation
                {
                    point_motions.push(point_motion);
                }
            }
        }
        Ok(point_motions)
    }

    fn has_point_motion_operations(&mut self, crs: &Crs) -> Result<bool, Error> {
        let Some(datum) = geodetic_datum(crs) else {
            return Ok(false);
        };
        Ok(!self.point_motion_operations_for(datum)?.is_empty())
    }

    fn first_operation(&mut self, source: &Crs, target: &Crs) -> Result<CandidateOperation, Error> {
        self.operations(source, target)?
            .into_iter()
            .next()
            .ok_or_else(|| Error::NoOperation {
                source_crs: source.name().to_string(),
                target_crs: target.name().to_string(),
            })
    }

    fn point_motion_chains(
        &mut self,
        source: &Crs,
        target: &Crs,
        epochs: CoordinateEpochs,
        point_motions: Vec<PointMotionOperation>,
    ) -> Result<Vec<CandidateOperation>, Error> {
        let mut chains = Vec::new();
        for point_motion in point_motions {
            let motion_crs = (*point_motion.crs).clone();
            let mut steps = Vec::new();
            if !crs_equivalent(&motion_crs, source) {
                steps.push(self.first_operation(source, &motion_crs)?);
            }
            // proj's PointMotionOperation::cloneWithEpochs
            steps.push(CandidateOperation::new(CoordinateOperation::PointMotion(
                PointMotionOperation {
                    name: point_motion_name(&point_motion.name, epochs),
                    coordinate_epochs: Some(epochs),
                    ..point_motion
                },
            )));
            if !crs_equivalent(&motion_crs, target) {
                steps.push(self.first_operation(&motion_crs, target)?);
            }
            chains.extend(concatenate(steps, true)?);
        }
        Ok(chains)
    }

    fn point_motion_between_epochs(
        &mut self,
        source: &Crs,
        target: &Crs,
        epochs: CoordinateEpochs,
        found: &mut Vec<CandidateOperation>,
    ) -> Result<bool, Error> {
        // the point motion branch of proj's createOperationsFromDatabase, for geodetic CRSs at two different epochs
        let (Some(source_datum), Some(target_datum)) =
            (geodetic_datum(source), geodetic_datum(target))
        else {
            return Ok(false);
        };
        let source_motions = self.point_motion_operations_for(source_datum)?;
        if source_motions.is_empty() {
            return Ok(false);
        }
        let target_motions = self.point_motion_operations_for(target_datum)?;
        if source_motions != target_motions {
            return Ok(false);
        }
        // proj's createOperationsFromDatabase searches the steps to and from the point motion's CRS at one epoch
        self.coordinate_epochs = None;
        let chains = self.point_motion_chains(source, target, epochs, source_motions);
        self.coordinate_epochs = Some(epochs);
        found.extend(chains?);
        self.geodetic_to_geodetic(source, target, found, true)?;
        Ok(true)
    }

    fn find_ops_in_registry_direct(
        &mut self,
        source: &Crs,
        target: &Crs,
    ) -> Result<DirectOperations, Error> {
        // proj's findOpsInRegistryDirect
        let unknown =
            |crs: &Crs| crs.identifiers().is_empty() && crs.name().eq_ignore_ascii_case("unknown");
        if unknown(source) || unknown(target) {
            return Ok(DirectOperations::default());
        }
        let source_codes = self.registry_crs_codes(source)?;
        let target_codes = self.registry_crs_codes(target)?;
        for source_code in &source_codes {
            for target_code in &target_codes {
                let mut found = Vec::new();
                for authority in self.registry_authorities_between(*source_code, *target_code) {
                    found.extend(self.registry_operations_between(
                        *source_code,
                        *target_code,
                        authority,
                    )?);
                    if authority == PROJ_AUTHORITY {
                        continue;
                    }
                    if !found.is_empty() {
                        let filtered = filter_results(found, self.context, &self.extents(), false);
                        return Ok(DirectOperations {
                            operations: filtered.operations,
                            non_empty_before_filtering: true,
                        });
                    }
                }
            }
        }
        Ok(DirectOperations::default())
    }

    fn projected_conversion(
        &mut self,
        projected_code: CrsCode<'static>,
    ) -> Result<CandidateOperation, Error> {
        let projected = create_coordinate_reference_system_of(projected_code)?;
        let Crs::Projected(projected_crs) = &projected else {
            return Err(Error::Factory {
                kind: "CRS",
                code: projected_code.to_string(),
                reason: "it is not a projected CRS".to_string(),
            });
        };
        let base = Crs::from((*projected_crs.base_crs).clone());
        Ok(CandidateOperation::new(CoordinateOperation::Conversion {
            conversion: projected_crs.conversion.clone(),
            source_crs: Arc::new(base),
            target_crs: Arc::new(projected),
        }))
    }

    fn registry_operations_between(
        &mut self,
        source_code: CrsCode<'static>,
        target_code: CrsCode<'static>,
        authority: RegistryAuthority,
    ) -> Result<Vec<CandidateOperation>, Error> {
        // proj's createFromCoordinateReferenceSystemCodes with tryReverseOrder, restricted to one authority
        let report_only_intersecting = false;
        // the base CRS and the conversion's authority of a projected target, whose conversion a restricted factory takes only from its own authority
        let projected_target = match target_code {
            CrsCode::Epsg(code) => {
                match registry::crs_definition(code).map(|definition| definition.kind) {
                    Some(CrsDefinitionKind::Projected { base_crs_code, .. }) => {
                        Some((CrsCode::Epsg(base_crs_code), "EPSG"))
                    }
                    _ => None,
                }
            }
            CrsCode::Authority(code) => {
                match registry::authority_crs(code).map(|definition| definition.kind) {
                    Some(AuthorityCrsKind::Projected {
                        base_crs_code,
                        conversion_code,
                        ..
                    }) => Some((base_crs_code, conversion_code.authority())),
                    _ => None,
                }
            }
            CrsCode::Proj(_) | CrsCode::Nkg(_) => None,
        };
        if let Some((base_crs_code, conversion_authority)) = projected_target {
            if base_crs_code == source_code && authority.issues(conversion_authority) {
                return Ok(vec![self.projected_conversion(target_code)?]);
            }
        }

        self.registry_rows(
            operations_between_any(source_code, target_code),
            authority,
            report_only_intersecting,
        )
    }

    fn registry_rows(
        &mut self,
        directed_operations: Vec<DirectedOperation>,
        authority: RegistryAuthority,
        report_only_intersecting: bool,
    ) -> Result<Vec<CandidateOperation>, Error> {
        // the rows and filters of proj's createFromCoordinateReferenceSystemCodes
        struct Row {
            directed: DirectedOperation,
            area: AreaOfUse,
        }
        let mut rows = Vec::new();
        for directed in directed_operations {
            if !authority.issued(directed.operation.code) {
                continue;
            }
            for usage in &directed.operation.usages {
                rows.push(Row {
                    directed,
                    area: registry_area(usage.extent_code)?,
                });
            }
        }
        rows.sort_by(|a, b| {
            b.area
                .bounding_box
                .pseudo_area()
                .total_cmp(&a.area.bounding_box.pseudo_area())
                .then_with(|| {
                    let (a_nulls, a_accuracy) = accuracy_key(a.directed.operation.accuracy);
                    let (b_nulls, b_accuracy) = accuracy_key(b.directed.operation.accuracy);
                    a_nulls
                        .cmp(&b_nulls)
                        .then(a_accuracy.total_cmp(&b_accuracy))
                })
                .then_with(|| {
                    coordinate_operation_view_order(a.directed.operation)
                        .cmp(&coordinate_operation_view_order(b.directed.operation))
                })
        });
        let codes: HashSet<OperationCode<'static>> =
            rows.iter().map(|row| row.directed.operation.code).collect();
        rows.retain(|row| {
            !superseded_by_every_replacement(row.directed.operation.code, |replacement| {
                codes.contains(&OperationCode::Epsg(replacement))
                    && !replacement_uses_unknown_grid(replacement)
            })
        });
        let intersecting: Vec<bool> = rows
            .iter()
            .map(|row| {
                [&self.source_extent, &self.target_extent]
                    .into_iter()
                    .flatten()
                    .all(|extent| row.area.intersects(extent))
            })
            .collect();
        let any_intersecting = intersecting.iter().any(|&intersects| intersects);

        let mut seen = HashSet::new();
        let mut operations = Vec::new();
        for (row, intersects) in rows.iter().zip(intersecting) {
            if (any_intersecting || report_only_intersecting) && !intersects {
                continue;
            }
            if !seen.insert((row.directed.operation.code, row.directed.inverse)) {
                continue;
            }
            let operation = self.directed_operation(&row.directed)?;
            let rejected = self.context.discard_if_missing_grid()
                && rejected_for_missing_grid(
                    &operation,
                    self.context.consider_known_grids_as_available(),
                );
            if !rejected {
                operations.push(operation);
            }
        }
        Ok(operations)
    }

    fn datum_search_authority(
        &self,
        datum_code_space: &str,
        preferred_authority: Option<&str>,
    ) -> RegistryAuthority {
        // createGeodeticCRSFromDatum searches with a factory of the datum's authority when that is the preferred one, else with the context's
        match (
            preferred_authority,
            registry_authority_name(datum_code_space),
        ) {
            (Some(preferred), Some(name)) if preferred == name => RegistryAuthority::Named(name),
            _ => RegistryAuthority::from(self.context.authority),
        }
    }

    fn geodetic_crs_codes_of_datum(
        &self,
        datum: &GeodeticDatum,
        preferred_authority: Option<&str>,
    ) -> Result<Vec<CrsCode<'static>>, Error> {
        // proj's createGeodeticCRSFromDatum, ordered by authority and code
        let identifiers = datum_identifiers(datum);
        if !identifiers.is_empty() {
            return Ok(identifiers
                .iter()
                .flat_map(|identifier| {
                    geodetic_crs_codes_with_datum(
                        &identifier.code_space,
                        &identifier.code,
                        self.datum_search_authority(&identifier.code_space, preferred_authority),
                    )
                })
                .collect());
        }
        let frame = datum.as_reference_frame();
        if matches!(frame.name.as_str(), "unknown" | "unnamed") {
            return Ok(Vec::new());
        }
        let matches = objects_named(
            NameTable::GeodeticReferenceFrame,
            &frame.name,
            exact_name_search_up_to_two(self.context.authority),
        );
        let [found] = matches.as_slice() else {
            return Ok(Vec::new());
        };
        let registered = match found.code_space {
            "NKG" => {
                let Some(crs_code) = registry::nkg_geodetic_crs_with_datum(found.code)
                    .first()
                    .copied()
                else {
                    return Ok(Vec::new());
                };
                let crs = create_coordinate_reference_system_of(CrsCode::Nkg(crs_code))?;
                geodetic_datum(&crs)
                    .expect("NKG CRSs are geodetic")
                    .as_reference_frame()
            }
            code_space => {
                let datum_code = registry_datum_code(code_space, found.code)
                    .expect("geodetic datums of the name table are registered");
                create_geodetic_datum_of(datum_code)?
            }
        };
        if !frame.is_equivalent_to(&registered) {
            return Ok(Vec::new());
        }
        Ok(geodetic_crs_codes_with_datum(
            found.code_space,
            found.code,
            self.datum_search_authority(found.code_space, preferred_authority),
        ))
    }

    fn registered_crs(&mut self, code: CrsCode<'static>) -> Result<Crs, Error> {
        match code {
            CrsCode::Epsg(code) => self.registry_crs(code),
            code => create_coordinate_reference_system_of(code),
        }
    }

    fn candidates_for_datum(
        &mut self,
        crs: &Crs,
        datum: &GeodeticDatum,
    ) -> Result<Vec<Crs>, Error> {
        // proj's findCandidateGeodCRSForDatum, which prefers the authority of a CRS with a single identifier
        let preferred_authority = match crs.identifiers() {
            [identifier] => Some(identifier.code_space.as_str()),
            _ => None,
        };
        let codes = self.geodetic_crs_codes_of_datum(datum, preferred_authority)?;
        codes
            .into_iter()
            .map(|code| self.registered_crs(code))
            .collect()
    }

    fn geodetic_crss_of_type(
        &mut self,
        datum: &GeodeticDatum,
        geodetic_type: GeodeticCrsType,
    ) -> Result<Vec<Crs>, Error> {
        // proj's createGeodeticCRSFromDatum with a geodetic CRS type and no preferred authority
        let mut crss = Vec::new();
        for code in self.geodetic_crs_codes_of_datum(datum, None)? {
            if geodetic_crs_type(code) == Some(geodetic_type) {
                crss.push(self.registered_crs(code)?);
            }
        }
        Ok(crss)
    }

    fn find_ops_with_intermediate(
        &mut self,
        source: &Crs,
        target: &Crs,
        datum_based: bool,
    ) -> Result<Vec<CandidateOperation>, Error> {
        // proj's findsOpsInRegistryWithIntermediate
        let source_datum = geodetic_datum(source);
        if source_datum.is_some_and(datum_is_unknown) {
            return Ok(Vec::new());
        }
        if source_datum.is_none() && matches!(source, Crs::Bound(_)) {
            return Ok(Vec::new());
        }
        let target_datum = geodetic_datum(target);
        if target_datum.is_some_and(datum_is_unknown) {
            return Ok(Vec::new());
        }
        if target_datum.is_none() && matches!(target, Crs::Bound(_)) {
            return Ok(Vec::new());
        }

        let source_codes = self.registry_crs_codes(source)?;
        if source_codes.is_empty() {
            let Some(source_datum) = source_datum else {
                return Ok(Vec::new());
            };
            return self.intermediate_through_datum_candidates(
                source,
                source_datum,
                target,
                datum_based,
            );
        }
        let target_codes = self.registry_crs_codes(target)?;
        if target_codes.is_empty() {
            return inverses(self.find_ops_with_intermediate(target, source, datum_based)?);
        }

        for source_code in &source_codes {
            for target_code in &target_codes {
                let allowed = self.registry_authorities_between(*source_code, *target_code);
                let found = if datum_based {
                    self.between_geodetic_with_datum_based_intermediates(
                        source,
                        *source_code,
                        target,
                        *target_code,
                        &allowed,
                    )?
                } else {
                    let geographic_intermediate = matches!(source, Crs::Geographic(_))
                        && matches!(target, Crs::Geographic(_));
                    self.with_intermediates(
                        *source_code,
                        *target_code,
                        geographic_intermediate,
                        &allowed,
                    )?
                };
                if !found.is_empty() {
                    return Ok(
                        filter_results(found, self.context, &self.extents(), false).operations
                    );
                }
            }
        }
        Ok(Vec::new())
    }

    fn intermediate_through_datum_candidates(
        &mut self,
        source: &Crs,
        source_datum: &GeodeticDatum,
        target: &Crs,
        datum_based: bool,
    ) -> Result<Vec<CandidateOperation>, Error> {
        let originating_authority = source
            .identifiers()
            .first()
            .map(|identifier| identifier.code_space.clone());
        let mut found = Vec::new();
        for candidate in self.candidates_for_datum(source, source_datum)? {
            let candidate_identifiers = candidate.identifiers();
            let same_authority = originating_authority.is_none()
                || candidate_identifiers.len() > 1
                || (candidate_identifiers.len() == 1
                    && Some(&candidate_identifiers[0].code_space)
                        == originating_authority.as_ref());
            let same_shape = axis_count(&candidate) == axis_count(source)
                && matches!(candidate, Crs::Geographic(_)) == matches!(source, Crs::Geographic(_));
            if !same_authority || !same_shape {
                continue;
            }
            if let (Some(candidate_datum), Some(target_datum)) =
                (geodetic_datum(&candidate), geodetic_datum(target))
            {
                if is_same_geodetic_datum(candidate_datum, target_datum) {
                    continue;
                }
            }
            let with_intermediate =
                self.find_ops_with_intermediate(&candidate, target, datum_based)?;
            if with_intermediate.is_empty() {
                continue;
            }
            // the step to the candidate CRS is searched without epochs and under the AntiRecursionGuard of findsOpsInRegistryWithIntermediate
            self.in_with_intermediate = true;
            let firsts = self.operations_at_epochs(source, &candidate, None);
            self.in_with_intermediate = false;
            for first in firsts? {
                for second in &with_intermediate {
                    let concatenated = concatenate(vec![first.clone(), second.clone()], true)?;
                    found.extend(concatenated);
                }
            }
            if !found.is_empty() {
                return Ok(found);
            }
        }
        Ok(found)
    }

    fn pivot_pairs(
        &self,
        source_code: CrsCode<'static>,
        target_code: CrsCode<'static>,
    ) -> [Vec<PivotPair>; 4] {
        let from_source = operations_from_any(source_code);
        let forward = |directed: &&DirectedOperation| !directed.inverse;
        let pairs = |first_inverse: bool, second_from_target: bool| -> Vec<PivotPair> {
            let mut pairs = Vec::new();
            for first in from_source
                .iter()
                .filter(|directed| directed.inverse == first_inverse)
            {
                let intermediate_code = if first_inverse {
                    first.operation.source_crs_code
                } else {
                    first.operation.target_crs_code
                };
                let seconds = if second_from_target {
                    operations_between_any(target_code, intermediate_code)
                } else {
                    operations_between_any(intermediate_code, target_code)
                };
                for second in seconds.iter().filter(forward) {
                    pairs.push(PivotPair {
                        first: *first,
                        second: DirectedOperation {
                            operation: second.operation,
                            inverse: second_from_target,
                        },
                        intermediate_code,
                    });
                }
            }
            pairs
        };
        [
            pairs(false, false),
            pairs(false, true),
            pairs(true, false),
            pairs(true, true),
        ]
    }

    fn usages_intersect(&self, pair: &PivotPair) -> Result<bool, Error> {
        let extra: Vec<&AreaOfUse> = [&self.source_extent, &self.target_extent]
            .into_iter()
            .flatten()
            .filter(|extent| !extent.bounding_box.is_world())
            .collect();
        for first_usage in &pair.first.operation.usages {
            let first = registry_area(first_usage.extent_code)?;
            for second_usage in &pair.second.operation.usages {
                let second = registry_area(second_usage.extent_code)?;
                let intersects = first.intersects(&second)
                    && extra
                        .iter()
                        .all(|extent| first.intersects(extent) && second.intersects(extent));
                if intersects {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    fn with_intermediates(
        &mut self,
        source_code: CrsCode<'static>,
        target_code: CrsCode<'static>,
        geographic_intermediate: bool,
        allowed: &[RegistryAuthority],
    ) -> Result<Vec<CandidateOperation>, Error> {
        // proj's createFromCRSCodesWithIntermediates
        if source_code == target_code
            || operations_from_any(source_code).is_empty()
            || operations_from_any(target_code).is_empty()
        {
            return Ok(Vec::new());
        }
        let source = create_coordinate_reference_system_of(source_code)?;
        let target = create_coordinate_reference_system_of(target_code)?;
        let pivot_check = PivotCheck::new(&source, &target);
        let earlier_publication_date = crs_datum_publication_date(&source)
            .zip(crs_datum_publication_date(&target))
            .map(|(source_date, target_date)| source_date.min(target_date));
        let is_accepted_geographic_crs = |code: CrsCode<'static>| {
            let is_geographic = matches!(
                geodetic_crs_type(code),
                Some(GeodeticCrsType::Geographic2D | GeodeticCrsType::Geographic3D)
            );
            let publication_date = geodetic_crs_datum(code).and_then(|datum| {
                datum_publication_date(datum.datum_code_space, &datum.datum_code)
            });
            let is_older = earlier_publication_date
                .zip(publication_date)
                .is_some_and(|(earlier, date)| date < earlier);
            is_geographic && !is_older
        };
        let mut found = Vec::new();
        for mut pairs in self.pivot_pairs(source_code, target_code) {
            let mut kept = Vec::new();
            let mut seen = HashSet::new();
            for pair in pairs.drain(..) {
                let codes = (pair.first.operation.code, pair.second.operation.code);
                let acceptable = (!geographic_intermediate
                    || is_accepted_geographic_crs(pair.intermediate_code))
                    && issued_by_any(allowed, codes.0)
                    && issued_by_any(allowed, codes.1)
                    && seen.insert(codes)
                    && self.usages_intersect(&pair)?;
                if acceptable {
                    kept.push(pair);
                }
            }
            kept.sort_by(|a, b| {
                let (a_nulls, a_sum) = a.sort_key();
                let (b_nulls, b_sum) = b.sort_key();
                a_nulls.cmp(&b_nulls).then(a_sum.total_cmp(&b_sum))
            });
            let first_codes: HashSet<OperationCode<'static>> =
                kept.iter().map(|pair| pair.first.operation.code).collect();
            let second_codes: HashSet<OperationCode<'static>> =
                kept.iter().map(|pair| pair.second.operation.code).collect();
            kept.retain(|pair| {
                !superseded_by_every_replacement(pair.first.operation.code, |replacement| {
                    first_codes.contains(&OperationCode::Epsg(replacement))
                }) && !superseded_by_every_replacement(pair.second.operation.code, |replacement| {
                    second_codes.contains(&OperationCode::Epsg(replacement))
                })
            });
            for pair in kept {
                let first = self.registry_operation(pair.first.operation.code)?;
                if irrelevant_pivot(&first, source_code, target_code) {
                    continue;
                }
                let intermediate = if pair.first.inverse {
                    first.source_crs()
                } else {
                    first.target_crs()
                };
                if !pivot_check.accepts(intermediate) {
                    continue;
                }
                let second = self.registry_operation(pair.second.operation.code)?;
                if irrelevant_pivot(&second, source_code, target_code) {
                    continue;
                }
                let first = if pair.first.inverse {
                    first.inverse()?
                } else {
                    first
                };
                let second = if pair.second.inverse {
                    second.inverse()?
                } else {
                    second
                };
                found.extend(concatenate(vec![first, second], false)?);
            }
        }
        Ok(self.without_missing_grids(found))
    }

    fn without_missing_grids(
        &self,
        operations: Vec<CandidateOperation>,
    ) -> Vec<CandidateOperation> {
        if !self.context.discard_if_missing_grid() {
            return operations;
        }
        let consider_known = self.context.consider_known_grids_as_available();
        operations
            .into_iter()
            .filter(|operation| !rejected_for_missing_grid(operation, consider_known))
            .collect()
    }

    fn datum_pivot_steps(
        &self,
        crs_codes: &[CrsCode<'static>],
        source_side: bool,
        nad83_csrs_to_nad83_csrs: bool,
        allowed: &[RegistryAuthority],
    ) -> Result<BTreeMap<String, Vec<DatumPivotStep>>, Error> {
        let mut steps: BTreeMap<String, Vec<DatumPivotStep>> = BTreeMap::new();
        // proj's UNION ALL takes the operations ending in the list before those starting from it
        for select_on_target in [true, false] {
            let situation = match (source_side, select_on_target) {
                (true, true) => Situation::SourceIsTarget,
                (true, false) => Situation::SourceIsSource,
                (false, true) => Situation::TargetIsTarget,
                (false, false) => Situation::TargetIsSource,
            };
            for crs_code in crs_codes {
                for directed in registry::operations_from(*crs_code) {
                    if directed.inverse != select_on_target {
                        continue;
                    }
                    let operation = directed.operation;
                    if !issued_by_any(allowed, operation.code) {
                        continue;
                    }
                    let other_code = if select_on_target {
                        operation.source_crs_code
                    } else {
                        operation.target_crs_code
                    };
                    let Some(other) = geodetic_crs_datum(other_code) else {
                        continue;
                    };
                    if nad83_csrs_to_nad83_csrs && matches!(other.crs_name, "NAD83" | "WGS 84") {
                        continue;
                    }
                    let datum_key = format!("{}:{}", other.datum_code_space, other.datum_code);
                    for usage in &operation.usages {
                        steps
                            .entry(datum_key.clone())
                            .or_default()
                            .push(DatumPivotStep {
                                situation,
                                code: operation.code,
                                bounding_box: registry_area(usage.extent_code)?.bounding_box,
                            });
                    }
                }
            }
        }
        Ok(steps)
    }

    fn crs_codes_sharing_datum(
        &self,
        crs: &Crs,
        crs_code: CrsCode<'static>,
    ) -> Vec<CrsCode<'static>> {
        // proj's GetListCRSWithSameDatum
        let datum_identifier = geodetic_datum(crs)
            .and_then(|datum| datum_identifiers(datum).first())
            .map(|identifier| (identifier.code_space.clone(), identifier.code.clone()))
            .or_else(|| {
                geodetic_crs_datum(crs_code).map(|registered| {
                    (
                        registered.datum_code_space.to_string(),
                        registered.datum_code,
                    )
                })
            });
        let codes = datum_identifier
            .map(|(code_space, code)| {
                geodetic_crs_codes_with_datum(&code_space, &code, RegistryAuthority::Any)
            })
            .unwrap_or_default();
        if codes.is_empty() {
            return vec![crs_code];
        }
        codes
    }

    fn pivot_step_operation(
        &mut self,
        step: &DatumPivotStep,
        source_code: CrsCode<'static>,
        target_code: CrsCode<'static>,
        cache: &mut HashMap<OperationCode<'static>, Option<CandidateOperation>>,
    ) -> Result<Option<CandidateOperation>, Error> {
        if let Some(operation) = cache.get(&step.code) {
            return Ok(operation.clone());
        }
        let operation = self.registry_operation(step.code)?;
        let usable = (!irrelevant_pivot(&operation, source_code, target_code)).then_some(operation);
        cache.insert(step.code, usable.clone());
        Ok(usable)
    }

    fn between_geodetic_with_datum_based_intermediates(
        &mut self,
        source: &Crs,
        source_code: CrsCode<'static>,
        target: &Crs,
        target_code: CrsCode<'static>,
        allowed: &[RegistryAuthority],
    ) -> Result<Vec<CandidateOperation>, Error> {
        // proj's createBetweenGeodeticCRSWithDatumBasedIntermediates
        if source_code == target_code
            || geodetic_datum(source).is_none()
            || geodetic_datum(target).is_none()
        {
            return Ok(Vec::new());
        }
        let nad83_csrs_to_nad83_csrs =
            source.name().starts_with("NAD83(CSRS)") && target.name().starts_with("NAD83(CSRS)");
        let source_list = self.crs_codes_sharing_datum(source, source_code);
        let target_list = self.crs_codes_sharing_datum(target, target_code);
        let source_steps =
            self.datum_pivot_steps(&source_list, true, nad83_csrs_to_nad83_csrs, allowed)?;
        let target_steps =
            self.datum_pivot_steps(&target_list, false, nad83_csrs_to_nad83_csrs, allowed)?;
        let extra: Vec<BoundingBox> = [&self.source_extent, &self.target_extent]
            .into_iter()
            .flatten()
            .map(|extent| extent.bounding_box)
            .filter(|bounding_box| !bounding_box.is_world())
            .collect();

        let mut cache = HashMap::new();
        let mut candidates: Vec<(DatumPivotStep, DatumPivotStep)> = Vec::new();
        let mut seen = HashSet::new();
        let mut used_codes: HashSet<OperationCode<'static>> = HashSet::new();
        for (datum_key, source_side) in &source_steps {
            let Some(target_side) = target_steps.get(datum_key) else {
                continue;
            };
            for source_step in source_side {
                if !extra
                    .iter()
                    .all(|bounding_box| bounding_box.intersects(&source_step.bounding_box))
                {
                    continue;
                }
                for target_step in target_side {
                    let intersects = source_step
                        .bounding_box
                        .intersects(&target_step.bounding_box)
                        && extra
                            .iter()
                            .all(|bounding_box| bounding_box.intersects(&target_step.bounding_box));
                    if !intersects {
                        continue;
                    }
                    if self
                        .pivot_step_operation(source_step, source_code, target_code, &mut cache)?
                        .is_none()
                    {
                        continue;
                    }
                    if self
                        .pivot_step_operation(target_step, source_code, target_code, &mut cache)?
                        .is_none()
                    {
                        continue;
                    }
                    let key = (
                        source_step.code,
                        source_step.situation,
                        target_step.code,
                        target_step.situation,
                    );
                    if seen.insert(key) {
                        candidates.push((source_step.clone(), target_step.clone()));
                        used_codes.insert(source_step.code);
                        used_codes.insert(target_step.code);
                    }
                }
            }
        }

        let superseded: HashSet<OperationCode<'static>> = used_codes
            .iter()
            .filter(|code| superseded_by(**code, &used_codes))
            .copied()
            .collect();

        const ANCIENT_DATUM_CUT_OFF_DATE: &str = "1900-01-01";
        let skips_ancient_datums = [source, target]
            .into_iter()
            .filter_map(crs_datum_publication_date)
            .min()
            .is_some_and(|date| date > ANCIENT_DATUM_CUT_OFF_DATE);
        let has_ancient_datum = |crs: &Crs| {
            crs_datum_publication_date(crs).is_some_and(|date| date < ANCIENT_DATUM_CUT_OFF_DATE)
        };

        let mut found = Vec::new();
        for (source_step, target_step) in candidates {
            if superseded.contains(&source_step.code) || superseded.contains(&target_step.code) {
                continue;
            }
            let first = cache[&source_step.code]
                .clone()
                .expect("candidates keep usable operations only");
            let second = cache[&target_step.code]
                .clone()
                .expect("candidates keep usable operations only");
            let first = if source_step.situation == Situation::SourceIsTarget {
                first.inverse()?
            } else {
                first
            };
            let second = if target_step.situation == Situation::TargetIsSource {
                second.inverse()?
            } else {
                second
            };
            let end_crss = [
                first.source_crs(),
                first.target_crs(),
                second.source_crs(),
                second.target_crs(),
            ];
            if skips_ancient_datums && end_crss.into_iter().any(has_ancient_datum) {
                continue;
            }
            let mut steps = Vec::new();
            if !crs_equivalent(source, first.source_crs()) {
                steps.push(create_operation_without_database(
                    source,
                    first.source_crs(),
                )?);
            }
            let middle = (!crs_equivalent(first.target_crs(), second.source_crs()))
                .then(|| create_operation_without_database(first.target_crs(), second.source_crs()))
                .transpose()?;
            let last = (!crs_equivalent(second.target_crs(), target))
                .then(|| create_operation_without_database(second.target_crs(), target))
                .transpose()?;
            steps.push(first);
            steps.extend(middle);
            steps.push(second);
            steps.extend(last);
            found.extend(concatenate(steps, false)?);
        }
        Ok(self.without_missing_grids(found))
    }

    fn with_datum_pivot(
        &mut self,
        found: &mut Vec<CandidateOperation>,
        source: &Crs,
        target: &Crs,
    ) -> Result<(), Error> {
        // proj's createOperationsWithDatumPivot, without promotion to 3D
        let epoch_change = self
            .coordinate_epochs
            .filter(|epochs| epochs.source != epochs.target);
        // createOperationsWithDatumPivot searches each of its three legs at a single epoch
        let coordinate_epochs = self.coordinate_epochs.take();
        self.in_datum_pivot = true;
        let result = self.with_datum_pivot_guarded(found, source, target, epoch_change);
        self.in_datum_pivot = false;
        self.coordinate_epochs = coordinate_epochs;
        result
    }

    fn with_datum_pivot_guarded(
        &mut self,
        found: &mut Vec<CandidateOperation>,
        source: &Crs,
        target: &Crs,
        epoch_change: Option<CoordinateEpochs>,
    ) -> Result<(), Error> {
        let (Some(source_datum), Some(target_datum)) =
            (geodetic_datum(source), geodetic_datum(target))
        else {
            return Ok(());
        };
        if datum_is_unknown(source_datum) || datum_is_unknown(target_datum) {
            return Ok(());
        }
        let source_candidates = self.candidates_for_datum(source, source_datum)?;
        let target_candidates = self.candidates_for_datum(target, target_datum)?;
        // proj's sourceAndTargetAre3D, which makes the operations run between the candidates promoted to 3D
        let three_dimensional = axis_count(source) == 3 && axis_count(target) == 3;
        let dimensioned = |candidate: &Crs| {
            if three_dimensional {
                promote_to_3d(candidate)
            } else {
                candidate.clone()
            }
        };

        let first_identified_by_ignf = |crs: &Crs| {
            crs.identifiers()
                .first()
                .is_some_and(|identifier| identifier.code_space == "IGNF")
        };
        // createOperationsWithDatumPivot makes a single pass, with every transformation allowed, between two IGNF CRSs
        let iterations = if first_identified_by_ignf(source) && first_identified_by_ignf(target) {
            1
        } else {
            3
        };
        for iteration in 0..iterations {
            let only_direct = iteration == 0 && iterations == 3;
            for source_candidate in &source_candidates {
                if source_candidate.name() != source.name() {
                    continue;
                }
                let source_kind = if iteration >= 1 {
                    geodetic_kind(source_candidate)
                } else {
                    None
                };
                for target_candidate in &target_candidates {
                    if target_candidate.name() != target.name() {
                        continue;
                    }
                    if iteration == 1 && source_kind != geodetic_kind(target_candidate) {
                        continue;
                    }
                    if iteration == 2 && source_kind == geodetic_kind(target_candidate) {
                        continue;
                    }
                    let firsts = self.operations(source, &dimensioned(source_candidate))?;
                    let Some(first) = firsts.first() else {
                        continue;
                    };
                    let transformations = self.pivot_transformations(
                        source,
                        target,
                        PivotCandidates {
                            source: source_candidate,
                            target: target_candidate,
                        },
                        first,
                        only_direct,
                        epoch_change,
                    )?;
                    found.extend(transformations);
                    if !found.is_empty() {
                        if has_only_proj_authority_steps(found) {
                            continue;
                        }
                        return Ok(());
                    }
                }
            }

            for source_candidate in &source_candidates {
                let same_source_name = source_candidate.name() == source.name();
                let firsts = self.operations(source, &dimensioned(source_candidate))?;
                let Some(first) = firsts.first() else {
                    continue;
                };
                for target_candidate in &target_candidates {
                    if same_source_name && target_candidate.name() == target.name() {
                        continue;
                    }
                    let transformations = self.pivot_transformations(
                        source,
                        target,
                        PivotCandidates {
                            source: source_candidate,
                            target: target_candidate,
                        },
                        first,
                        only_direct,
                        epoch_change,
                    )?;
                    found.extend(transformations);
                    if !found.is_empty() && !has_only_proj_authority_steps(found) {
                        return Ok(());
                    }
                }
            }
        }
        Ok(())
    }

    fn pivot_epoch_change(
        &mut self,
        epoch_change: Option<CoordinateEpochs>,
        candidates: PivotCandidates,
    ) -> Result<Option<PivotEpochChange>, Error> {
        // the opsEpochChangeSrc and opsEpochChangeDst of proj's createTransformations
        let Some(epochs) = epoch_change else {
            return Ok(None);
        };
        let at_source = self.has_point_motion_operations(candidates.source)?;
        let operations = if at_source {
            self.operations_at_epochs(candidates.source, candidates.source, Some(epochs))?
        } else if self.has_point_motion_operations(candidates.target)? {
            self.operations_at_epochs(candidates.target, candidates.target, Some(epochs))?
        } else {
            Vec::new()
        };
        if operations.is_empty() {
            return Ok(None);
        }
        Ok(Some(PivotEpochChange {
            at_source,
            operations,
        }))
    }

    fn operations_at_epochs(
        &mut self,
        source: &Crs,
        target: &Crs,
        epochs: Option<CoordinateEpochs>,
    ) -> Result<Vec<CandidateOperation>, Error> {
        let coordinate_epochs = std::mem::replace(&mut self.coordinate_epochs, epochs);
        let operations = self.operations(source, target);
        self.coordinate_epochs = coordinate_epochs;
        operations
    }

    fn operations_at_source_epoch(
        &mut self,
        source: &Crs,
        target: &Crs,
    ) -> Result<Vec<CandidateOperation>, Error> {
        // proj runs the first half of a chain through an intermediate CRS with the source epoch at both ends
        let epochs = self.coordinate_epochs.map(|epochs| CoordinateEpochs {
            source: epochs.source,
            target: epochs.source,
        });
        self.operations_at_epochs(source, target, epochs)
    }

    fn operations_at_target_epoch(
        &mut self,
        source: &Crs,
        target: &Crs,
    ) -> Result<Vec<CandidateOperation>, Error> {
        // proj runs the second half of a chain through an intermediate CRS with the target epoch at both ends
        let epochs = self.coordinate_epochs.map(|epochs| CoordinateEpochs {
            source: epochs.target,
            target: epochs.target,
        });
        self.operations_at_epochs(source, target, epochs)
    }

    fn pivot_transformations(
        &mut self,
        source: &Crs,
        target: &Crs,
        candidates: PivotCandidates,
        first: &CandidateOperation,
        only_direct: bool,
        epoch_change: Option<CoordinateEpochs>,
    ) -> Result<Vec<CandidateOperation>, Error> {
        // proj's createTransformations lambda in createOperationsWithDatumPivot
        let mut found = Vec::new();
        let three_dimensional = axis_count(source) == 3 && axis_count(target) == 3;
        let epoch_change = self.pivot_epoch_change(epoch_change, candidates)?;
        let PivotCandidates {
            source: source_candidate,
            target: target_candidate,
        } = candidates;
        let seconds = if only_direct {
            self.find_ops_in_registry_direct(source_candidate, target_candidate)?
                .operations
        } else {
            self.operations(source_candidate, target_candidate)?
        };
        let third_source = if three_dimensional {
            promote_to_3d(target_candidate)
        } else {
            target_candidate.clone()
        };
        let thirds = self.operations(&third_source, target)?;
        let Some(third) = thirds.first() else {
            return Ok(found);
        };
        let first_is_null = is_null_transformation(first.name());
        let third_is_null = is_null_transformation(third.name());
        let epoch_change_steps: Vec<Option<&CandidateOperation>> = match &epoch_change {
            Some(epoch_change) => epoch_change.operations.iter().map(Some).collect(),
            None => vec![None],
        };
        let epoch_change_at_source = epoch_change
            .as_ref()
            .is_some_and(|epoch_change| epoch_change.at_source);
        for epoch_change_step in epoch_change_steps {
            for second in &seconds {
                if !second.has_identifiers() || is_axis_order_reversal(second) {
                    continue;
                }
                let derived = (first_is_null || third_is_null)
                    && second.operation.identifiers().len() == 1
                    && !second.operation.identifiers()[0]
                        .code_space
                        .contains("DERIVED_FROM");
                let second = if derived {
                    second.clone().with_derived_identifiers()
                } else {
                    second.clone()
                };
                // Helmert steps in proj's datum pivot run between the 3D CRSs even where EPSG gives them for 2D
                let second = if three_dimensional {
                    promoted_to_3d(second)?
                } else {
                    second
                };
                let mut steps = Vec::new();
                if !first_is_null {
                    steps.push(first.clone());
                }
                if let Some(step) = epoch_change_step.filter(|_| epoch_change_at_source) {
                    steps.push(step.clone());
                }
                steps.push(second);
                if let Some(step) = epoch_change_step.filter(|_| !epoch_change_at_source) {
                    steps.push(step.clone());
                }
                if !third_is_null {
                    steps.push(third.clone());
                }
                let head = steps.remove(0);
                let head_target = head.target_crs().clone();
                steps.insert(0, head.with_crs(source, &head_target));
                let tail = steps.pop().expect("a second operation is always present");
                let tail_source = tail.source_crs().clone();
                steps.push(tail.with_crs(&tail_source, target));
                found.extend(concatenate(steps, true)?);
            }
        }
        Ok(found)
    }

    fn geodetic_to_geodetic(
        &mut self,
        source: &Crs,
        target: &Crs,
        found: &mut Vec<CandidateOperation>,
        force_ballpark: bool,
    ) -> Result<(), Error> {
        // proj's createOperationsGeodToGeod, without its PROJ_IGNORE_CELESTIAL_BODY override
        if let (Some(source_datum), Some(target_datum)) =
            (geodetic_datum(source), geodetic_datum(target))
        {
            let (source_ellipsoid, target_ellipsoid) =
                (source_datum.ellipsoid(), target_datum.ellipsoid());
            let (source_body, target_body) = (
                source_ellipsoid.celestial_body.as_str(),
                target_ellipsoid.celestial_body.as_str(),
            );
            let target_semi_major_axis = target_ellipsoid.semi_major_axis.si_value();
            let same_named_body = source_body == target_body && source_body != NON_EARTH_BODY;
            let different_named_bodies = source_body != target_body
                && source_body != NON_EARTH_BODY
                && target_body != NON_EARTH_BODY;
            let different_sizes =
                (source_ellipsoid.semi_major_axis.si_value() - target_semi_major_axis).abs()
                    > SAME_CELESTIAL_BODY_RELATIVE_ERROR * target_semi_major_axis;
            if !same_named_body && (different_named_bodies || different_sizes) {
                return Err(Error::Factory {
                    kind: "coordinate operation",
                    code: format!("{} to {}", source.name(), target.name()),
                    reason: format!(
                        "Source and target ellipsoid do not belong to the same celestial body ({source_body} vs {target_body})."
                    ),
                });
            }
        }
        if let (Crs::Geographic(source_geographic), Crs::Geographic(target_geographic)) =
            (source, target)
        {
            found.push(geographic_to_geographic(
                source,
                source_geographic,
                target,
                target_geographic,
                force_ballpark,
            )?);
            return Ok(());
        }
        let (Some(source_datum), Some(target_datum)) =
            (geodetic_datum(source), geodetic_datum(target))
        else {
            return Ok(());
        };
        let same_datum =
            source_datum.reference_frame_is_equivalent_without_aliases_to(target_datum);
        match (source, target) {
            (Crs::Geodetic(_), Crs::Geographic(_)) | (Crs::Geographic(_), Crs::Geodetic(_)) => {
                if same_datum {
                    let conversion = geographic_geocentric_conversion(source, target);
                    found.push(if force_ballpark {
                        geodetic_proj_based(source, target, conversion).with_ballpark(true)
                    } else {
                        conversion
                    });
                } else if let Crs::Geodetic(geodetic) = source {
                    let intermediate = intermediate_geographic_crs(
                        format!("{} (geographic)", geodetic.name),
                        geodetic.domains.clone(),
                        geodetic.datum.clone(),
                        EllipsoidalCs::longitude_latitude_ellipsoidal_height(
                            &UnitOfMeasure::degree(),
                            &UnitOfMeasure::metre(),
                        ),
                    );
                    let first = geographic_geocentric_conversion(source, &intermediate);
                    for second in self.operations(&intermediate, target)? {
                        found.extend(concatenate(vec![first.clone(), second], true)?);
                    }
                } else {
                    let mut reversed = Vec::new();
                    self.geodetic_to_geodetic(target, source, &mut reversed, force_ballpark)?;
                    found.extend(inverses(reversed)?);
                }
            }
            (Crs::Geodetic(_), Crs::Geodetic(_)) => {
                if !force_ballpark && (crs_equivalent(source, target) || same_datum) {
                    found.push(null_geocentric_translation(source, target));
                } else {
                    found.push(ballpark_geocentric_translation(source, target));
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn spherical_planetocentric_to(
        &mut self,
        source: &Crs,
        spherical: &SphericalPlanetocentric<'_>,
        target: &Crs,
        found: &mut Vec<CandidateOperation>,
    ) -> Result<(), Error> {
        // proj's createOperationsFromSphericalPlanetocentric
        if let Crs::Geographic(geographic) = target
            && spherical
                .datum
                .reference_frame_is_equivalent_without_aliases_to(&geographic.datum)
        {
            found.push(geographic_geocentric_latitude_conversion(source, target));
            return Ok(());
        }
        let intermediate = spherical.intermediate_geographic_crs();
        let first = geographic_geocentric_latitude_conversion(source, &intermediate);
        for second in self.operations(&intermediate, target)? {
            found.extend(concatenate(vec![first.clone(), second], true)?);
        }
        Ok(())
    }

    fn bound_of_spherical_planetocentric_to(
        &mut self,
        source: &Crs,
        bound: &BoundCrs,
        spherical: &SphericalPlanetocentric<'_>,
        target: &Crs,
        found: &mut Vec<CandidateOperation>,
    ) -> Result<(), Error> {
        // proj's createOperationsFromBoundOfSphericalPlanetocentric
        let intermediate = spherical.intermediate_geographic_crs();
        let intermediate_bound = Crs::Bound(BoundCrs {
            name: intermediate.name().to_string(),
            identifiers: Vec::new(),
            remarks: String::new(),
            domains: Vec::new(),
            source_crs: Arc::new(intermediate.clone()),
            target_crs: bound.target_crs.clone(),
            transformation: Transformation {
                source_crs: Arc::new(intermediate.clone()),
                ..bound.transformation.clone()
            },
        });
        let first = geographic_geocentric_latitude_conversion(&bound.source_crs, &intermediate)
            .with_crs(source, &intermediate_bound);
        for second in self.operations(&intermediate_bound, target)? {
            let second = second.with_crs(&intermediate_bound, target);
            found.extend(concatenate(vec![first.clone(), second], true)?);
        }
        Ok(())
    }

    fn derived_to(
        &mut self,
        parts: DerivedCrsParts<'_>,
        source: &Crs,
        target: &Crs,
        found: &mut Vec<CandidateOperation>,
    ) -> Result<(), Error> {
        // proj's createOperationsDerivedTo, without its vertical CRS shortcut
        let base = Arc::new(parts.base);
        let first = CandidateOperation::new(CoordinateOperation::Conversion {
            conversion: parts.deriving_conversion.clone(),
            source_crs: base.clone(),
            target_crs: Arc::new(source.clone()),
        })
        .inverse()?;
        // an EngineeringCRS, TemporalCRS or ParametricCRS is equivalent to a CRS derived from it, and not the other way round
        if crs_equivalent(&base, target) && crs_equivalent(target, &base) {
            found.push(first);
            return Ok(());
        }
        for second in self.operations(&base, target)? {
            found.extend(concatenate(vec![first.clone(), second], true)?);
        }
        Ok(())
    }

    fn bound_to_geographic(
        &mut self,
        source: &Crs,
        bound: &BoundCrs,
        target: &Crs,
        target_geographic: &GeographicCrs,
        found: &mut Vec<CandidateOperation>,
    ) -> Result<(), Error> {
        // proj's createOperationsBoundToGeog, without its Clarke 1866 grid case, and with the transformation to a geocentric hub, which proj leaves out
        let hub = &*bound.target_crs;
        let hub_is_geographic = matches!(hub, Crs::Geographic(_));
        let hub_is_target_in_2d = matches!(hub, Crs::Geographic(hub) if is_2d_part_of_3d(ExtractedGeographicCrs::Geographic(hub), target_geographic));
        let base = &*bound.source_crs;
        if let (Crs::Vertical(_), Crs::Geographic(hub_geographic)) = (base, hub) {
            return self.vertical_bound_to_geographic(
                source,
                bound,
                hub_geographic,
                target,
                target_geographic,
                found,
            );
        }
        // proj uses the base of a DerivedGeographicCRS when that base is a GeographicCRS, a DerivedGeographicCRS included
        let base_geographic = base
            .extract_geographic_crs()
            .map(|geographic| match geographic {
                ExtractedGeographicCrs::DerivedGeographic(derived) => match &*derived.base_crs {
                    DerivedGeodeticBaseCrs::Geographic(base) => Crs::Geographic(base.clone()),
                    DerivedGeodeticBaseCrs::DerivedGeographic(base) => {
                        Crs::DerivedGeographic(base.clone())
                    }
                    DerivedGeodeticBaseCrs::Geodetic(_)
                    | DerivedGeodeticBaseCrs::DerivedGeodetic(_) => geographic.to_crs(),
                },
                ExtractedGeographicCrs::Geographic(_) => geographic.to_crs(),
            });
        let target_datum = &target_geographic.datum;
        let transformation = CandidateOperation::new(CoordinateOperation::Transformation(
            bound.transformation.clone(),
        ));

        if let (Crs::Geodetic(base_geodetic), Crs::Geodetic(_)) = (base, hub) {
            if base_geodetic
                .datum
                .reference_frame_is_equivalent_to(target_datum)
            {
                *found = self.operations(base, target)?;
                return Ok(());
            }
            for last in self.operations(hub, target)? {
                found.extend(concatenate(vec![transformation.clone(), last], true)?);
            }
            return Ok(());
        }

        if let Some(base_geographic) = &base_geographic {
            let base_datum = base_geographic
                .extract_geographic_crs()
                .expect("the base geographic CRS is geographic")
                .datum();
            if base_datum.reference_frame_is_equivalent_to(target_datum) {
                *found = self.operations(base, target)?;
                return Ok(());
            }
            if matches!(hub, Crs::Geodetic(_)) {
                let transformation = transformation.with_crs(base_geographic, hub);
                let lasts = self.operations(hub, target)?;
                for first in self.operations(base, base_geographic)? {
                    for last in &lasts {
                        let steps = vec![first.clone(), transformation.clone(), last.clone()];
                        found.extend(concatenate(steps, true)?);
                    }
                }
                return Ok(());
            }
        }

        let mut tried_hub_as_target = false;
        if let Some(base_geographic) = base_geographic.as_ref().filter(|_| hub_is_geographic) {
            if crs_equivalent(hub, target) || hub_is_target_in_2d {
                tried_hub_as_target = true;
                let intermediate = if crs_equivalent(base_geographic, transformation.source_crs()) {
                    None
                } else {
                    self.operations(base_geographic, transformation.source_crs())?
                        .into_iter()
                        .next()
                };
                if matches!(base, Crs::Geographic(_)) {
                    match intermediate {
                        Some(intermediate) => {
                            found.extend(concatenate(vec![intermediate, transformation], true)?)
                        }
                        None => found.push(transformation),
                    }
                    return Ok(());
                }
                for first in self.operations(base, base_geographic)? {
                    let mut steps = vec![first];
                    steps.extend(intermediate.clone());
                    steps.push(transformation.clone());
                    found.extend(concatenate(steps, true)?);
                }
                if !found.is_empty() {
                    return Ok(());
                }
            } else if geodetic_datum(hub).is_some_and(|hub_datum| {
                hub_datum.reference_frame_is_equivalent_without_aliases_to(target_datum)
            }) {
                let firsts = self.operations(base, base_geographic)?;
                let lasts = self.operations(hub, target)?;
                if !firsts.is_empty() && !lasts.is_empty() {
                    let intermediate =
                        if crs_equivalent(base_geographic, transformation.source_crs()) {
                            None
                        } else {
                            self.operations(base_geographic, transformation.source_crs())?
                                .into_iter()
                                .next()
                        };
                    for first in &firsts {
                        for last in &lasts {
                            let mut steps = vec![first.clone()];
                            steps.extend(intermediate.clone());
                            steps.push(transformation.clone());
                            steps.push(last.clone());
                            found.extend(concatenate(steps, true)?);
                        }
                    }
                    if !found.is_empty() {
                        return Ok(());
                    }
                }
            }
        }

        if !tried_hub_as_target && hub_is_geographic && base_geographic.is_some() {
            let firsts = self.operations(source, hub)?;
            let lasts = self.operations(hub, target)?;
            for first in &firsts {
                for last in &lasts {
                    if lasts.len() > 1 || !last.has_ballpark_transformation {
                        found.extend(concatenate(vec![first.clone(), last.clone()], true)?);
                    }
                }
            }
            if !found.is_empty() {
                return Ok(());
            }
        }

        *found = self.operations(base, target)?;
        Ok(())
    }

    fn create_operations_to_geocentric(
        &mut self,
        source: &Crs,
        target: &Crs,
        found: &mut Vec<CandidateOperation>,
    ) -> Result<(), Error> {
        // proj's createOperationsToGeod
        let Crs::Geodetic(geodetic) = target else {
            return Ok(());
        };
        let intermediate = intermediate_geographic_crs(
            geodetic.name.clone(),
            vec![AreaOfUse::world().to_domain()],
            geodetic.datum.clone(),
            EllipsoidalCs::latitude_longitude_ellipsoidal_height(
                &UnitOfMeasure::degree(),
                &UnitOfMeasure::metre(),
            ),
        );
        let to_intermediate = self.operations_at_source_epoch(source, &intermediate)?;
        let from_intermediate = self.operations_at_target_epoch(&intermediate, target)?;
        let Some(last) = from_intermediate.first() else {
            return Ok(());
        };
        for first in to_intermediate {
            let first = first.with_crs(source, &intermediate);
            found.extend(concatenate(vec![first, last.clone()], true)?);
        }
        Ok(())
    }

    fn bound_to_bound(
        &mut self,
        bound: &BoundCrs,
        other: &BoundCrs,
        found: &mut Vec<CandidateOperation>,
    ) -> Result<(), Error> {
        // proj's createOperationsBoundToBound, without its vertical CRS cases, and with a geocentric hub on the datum of the other hub, which proj leaves out
        let (hub, other_hub) = (&*bound.target_crs, &*other.target_crs);
        let source = Crs::Bound(bound.clone());
        let target = Crs::Bound(other.clone());
        let geographic_hubs_are_equivalent =
            matches!((hub, other_hub), (Crs::Geographic(_), Crs::Geographic(_)))
                && crs_equivalent(hub, other_hub);
        let geocentric_hub_shares_the_datum = matches!(
            (hub, other_hub),
            (Crs::Geodetic(_), _) | (_, Crs::Geodetic(_))
        ) && matches!(
            (geodetic_datum(hub), geodetic_datum(other_hub)),
            (Some(datum), Some(other_datum)) if datum.reference_frame_is_equivalent_to(other_datum)
        );
        if geographic_hubs_are_equivalent || geocentric_hub_shares_the_datum {
            let firsts = self.operations(&source, hub)?;
            let lasts = self.operations(hub, &target)?;
            for first in &firsts {
                for last in &lasts {
                    found.extend(concatenate(vec![first.clone(), last.clone()], true)?);
                }
            }
            if !found.is_empty() {
                return Ok(());
            }
        }
        *found = self.operations(&bound.source_crs, &other.source_crs)?;
        Ok(())
    }
}

#[derive(Default)]
struct DirectOperations {
    operations: Vec<CandidateOperation>,
    non_empty_before_filtering: bool,
}

fn geodetic_proj_based(
    source: &Crs,
    target: &Crs,
    exported: CandidateOperation,
) -> CandidateOperation {
    // proj's createGeodToGeodPROJBased, whose pipeline goes from the source CRS to longitude and latitude in radians and on to the target CRS
    CandidateOperation::new(CoordinateOperation::ProjBased(ProjBasedOperation {
        name: transformation_name(source, target),
        remarks: String::new(),
        domains: vec![AreaOfUse::world().to_domain()],
        source_crs: Arc::new(source.clone()),
        target_crs: Arc::new(target.clone()),
        interpolation_crs: None,
        steps: vec![exported.operation],
        inverse: false,
        horizontal_crs: VerticalHorizontalCrs::Target,
        restores_horizontal: false,
        accuracies: Vec::new(),
    }))
}

fn geographic_to_geographic(
    source: &Crs,
    source_geographic: &GeographicCrs,
    target: &Crs,
    target_geographic: &GeographicCrs,
    force_ballpark: bool,
) -> Result<CandidateOperation, Error> {
    // proj's createOperationsGeogToGeog
    let source_prime_meridian = source_geographic.datum.prime_meridian();
    let target_prime_meridian = target_geographic.datum.prime_meridian();
    let (source_meridian, target_meridian) = (
        &source_prime_meridian.longitude,
        &target_prime_meridian.longitude,
    );
    let meridian_offset = if source_meridian.unit.has_same_name(&target_meridian.unit) {
        Measure::new(
            source_meridian.value - target_meridian.value,
            source_meridian.unit.clone(),
        )
    } else {
        let degree = UnitOfMeasure::degree();
        Measure::new(
            source_meridian.convert_to_unit(&degree) - target_meridian.convert_to_unit(&degree),
            degree,
        )
    };
    let source_axes = &source_geographic.coordinate_system;
    let target_axes = &target_geographic.coordinate_system;
    let height_unit = |axes: &EllipsoidalCs| {
        axes.axes
            .get(2)
            .map_or(1.0, |axis| axis.unit.conversion_to_si)
    };
    let name = transformation_name(source, target);
    let same_datum = !force_ballpark
        && is_same_geodetic_datum(&source_geographic.datum, &target_geographic.datum);

    let mut axis_reversal_2d = false;
    let mut axis_reversal_3d = false;
    if !source_axes.is_equivalent_to(target_axes) {
        let latitude_first = |order: AxisOrder| {
            matches!(
                order,
                AxisOrder::LatNorthLongEast | AxisOrder::LatNorthLongEastHeightUp
            )
        };
        let longitude_first = |order: AxisOrder| {
            matches!(
                order,
                AxisOrder::LongEastLatNorth | AxisOrder::LongEastLatNorthHeightUp
            )
        };
        let (source_order, target_order) = (source_axes.axis_order(), target_axes.axis_order());
        let reversed = (latitude_first(source_order) && longitude_first(target_order))
            || (longitude_first(source_order) && latitude_first(target_order));
        if reversed {
            if source_axes.axes.len() == 3 || target_axes.axes.len() == 3 {
                axis_reversal_3d = true;
            } else {
                axis_reversal_2d = true;
            }
        }
    }

    let source_ellipsoid = source_geographic.datum.ellipsoid();
    let target_ellipsoid = target_geographic.datum.ellipsoid();
    let same_ellipsoid = source_ellipsoid.is_equivalent_to(target_ellipsoid);
    let (source_height_unit, target_height_unit) =
        (height_unit(source_axes), height_unit(target_axes));
    if source_height_unit != target_height_unit && same_ellipsoid {
        // proj compares the axis order alone, so it reads degrees as grads when the angular unit changes with the height unit
        let same_horizontal_axes = source_axes
            .axes
            .iter()
            .zip(&target_axes.axes)
            .take(2)
            .all(|(axis, other_axis)| axis.is_equivalent_to(other_axis));
        let operation = if meridian_offset.value != 0.0 {
            let rotation = longitude_rotation(name, source, target, meridian_offset);
            geodetic_proj_based(source, target, rotation)
        } else if same_horizontal_axes {
            vertical::vertical_conversion(
                name,
                source,
                target,
                epsg_method(METHOD_CHANGE_VERTICAL_UNIT, "Change of Vertical Unit"),
                vec![vertical::unit_conversion_scalar(
                    source_height_unit / target_height_unit,
                )],
            )
        } else {
            let offset = ballpark_geographic_offset(source, target, force_ballpark);
            geodetic_proj_based(source, target, offset)
        };
        return Ok(operation.with_ballpark(!same_datum));
    }
    if same_datum && (axis_reversal_2d || axis_reversal_3d) {
        return Ok(axis_order_reversal(axis_reversal_3d, source, target));
    }

    let source_si = source_meridian.si_value();
    let target_si = target_meridian.si_value();
    let mut steps = Vec::new();
    if same_ellipsoid && source_si != target_si {
        steps.push(longitude_rotation(name, source, target, meridian_offset));
    } else if source_si == 0.0 && target_si != 0.0 {
        let intermediate = intermediate_geographic_crs(
            format!(
                "{} altered to use prime meridian of {}",
                target.name(),
                source.name()
            ),
            vec![AreaOfUse::world().to_domain()],
            unnamed_datum(target_ellipsoid, source_prime_meridian),
            target_axes.clone(),
        );
        steps.push(ballpark_geographic_offset(
            source,
            &intermediate,
            force_ballpark,
        ));
        steps.push(longitude_rotation(
            transformation_name(source, &intermediate),
            &intermediate,
            target,
            meridian_offset,
        ));
    } else if source_si != target_si {
        let intermediate = intermediate_geographic_crs(
            format!(
                "{} altered to use prime meridian of {}",
                source.name(),
                target.name()
            ),
            Vec::new(),
            unnamed_datum(source_ellipsoid, target_prime_meridian),
            source_axes.clone(),
        );
        steps.push(longitude_rotation(
            transformation_name(source, &intermediate),
            source,
            &intermediate,
            meridian_offset,
        ));
        steps.push(ballpark_geographic_offset(
            &intermediate,
            target,
            force_ballpark,
        ));
    } else {
        steps.push(ballpark_geographic_offset(source, target, force_ballpark));
    }
    let operation = concatenate(steps, true)?.ok_or_else(|| Error::Factory {
        kind: "coordinate operation",
        code: format!("{} to {}", source.name(), target.name()),
        reason: "empty intersection of area of validity of concatenated operations".to_string(),
    })?;
    Ok(operation.with_ballpark(!same_datum))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::registry::ObjectNameTable;

    #[test]
    fn every_named_crs_is_registered() {
        for record in registry::crs_and_vertical_datum_names() {
            if record.table == ObjectNameTable::VerticalDatum {
                continue;
            }
            assert!(
                registered_crs_code(record.auth_name, record.code).is_some(),
                "{record:?}"
            );
        }
    }

    #[test]
    fn every_named_geodetic_datum_is_registered() {
        let codes: Vec<(&str, &str)> = include_str!("../../data/esri_names.tsv")
            .lines()
            .filter_map(|line| line.strip_prefix("datum_search\t"))
            .map(|fields| {
                let identifier = fields.split('\t').nth(1).unwrap();
                identifier.split_once(':').unwrap()
            })
            .collect();
        assert!(!codes.is_empty());
        for (code_space, code) in codes {
            if code_space == "NKG" {
                assert!(
                    !registry::nkg_geodetic_crs_with_datum(code).is_empty(),
                    "NKG:{code}"
                );
                continue;
            }
            let datum_code = registry_datum_code(code_space, code)
                .unwrap_or_else(|| panic!("{code_space}:{code}"));
            create_geodetic_datum_of(datum_code).unwrap();
        }
    }
}
