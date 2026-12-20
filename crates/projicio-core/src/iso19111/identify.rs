// adapted from PROJ src/iso19111/crs.cpp and src/iso19111/factory.cpp (MIT), see LICENSES/PROJ-MIT.txt

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, OnceLock};

use super::authority_factory::{
    create_coordinate_reference_system_of, create_ellipsoid_of, crs_code, object_code,
};
use super::common::UnitOfMeasure;
use super::coordinate_operation::CoordinateOperation;
use super::coordinate_system::{AxisDirection, AxisOrder, CartesianCs, EllipsoidalCs, GeodeticCs};
use super::crs::{
    BoundCrs, CompoundCrs, Criterion, Crs, GeodeticBaseCrs, GeodeticCrs, GeographicCrs,
    ProjectedCrs, VerticalCrs,
};
use super::datum::{
    DatumKind, Ellipsoid, GeodeticDatum, GeodeticReferenceFrame, ensemble_name_to_non_ensemble_name,
};
use super::metadata::{
    EPSG, Identifier, is_equivalent_name, is_equivalent_name_without_bigger_differences,
};
use super::method_and_parameter_codes::METHOD_LONGITUDE_ROTATION;
use super::operation::{
    METHOD_LAMBERT_CONIC_CONFORMAL_2SP, PARAMETER_LATITUDE_1ST_STD_PARALLEL,
    PARAMETER_LATITUDE_2ND_STD_PARALLEL, ParameterValue, Transformation,
};
use super::proj_string::proj_well_known_ellipsoid;
use super::projjson::proj_to_string;
use super::wkt::{
    DatumSearchRow, METHOD_POPULAR_VISUALISATION_PSEUDO_MERCATOR, PARAMETER_EASTING_FALSE_ORIGIN,
    PARAMETER_FALSE_EASTING, UtmZone, canonicalize_name, ellipsoid_aliases,
    esri_method_name_and_params, geodetic_datum_rows, identified, mapping_for_method,
    method_epsg_code, parameter_measure, parameter_value_by_name_or_code, utm_zone,
};
use crate::Error;
use crate::operation_factory::{
    BALLPARK_GEOCENTRIC_TRANSLATION, CandidateOperation, NULL_GEOGRAPHIC_OFFSET,
    OperationAuthority, OperationContext, RegistryAuthority, SpatialCriterion, create_operations,
    geodetic_crs_codes_with_datum, geodetic_crs_datum, geodetic_crs_type,
    normalized_for_visualization, proj_string_text, sqlite_code_order,
};
use crate::registry::{
    self, Authority, AuthorityCode, AuthorityCrsKind, CrsCode, CrsDefinitionKind, GeodeticCrsType,
    ObjectCode, ObjectNameRecord, ObjectNameTable, OperationKind,
};

#[derive(Debug, Clone, PartialEq)]
pub struct IdentifiedCrs {
    pub crs: Crs,
    pub confidence: u8,
}

impl Crs {
    pub fn identify_in(&self, authority: OperationAuthority) -> Result<Vec<IdentifiedCrs>, Error> {
        // CRS::identify with an AuthorityFactory of this authority
        match self {
            Self::Geographic(crs) => Ok(identified_geodetic(identify_geodetic(
                GeodeticCrsView::Geographic(crs),
                authority,
            )?)),
            Self::Geodetic(crs) => Ok(identified_geodetic(identify_geodetic(
                GeodeticCrsView::Geodetic(crs),
                authority,
            )?)),
            Self::Projected(crs) => Ok(identify_projected(crs, authority)?
                .into_iter()
                .map(|(crs, confidence)| IdentifiedCrs {
                    crs: Crs::Projected(crs),
                    confidence,
                })
                .collect()),
            Self::Vertical(crs) => Ok(identify_vertical(crs, authority)?
                .into_iter()
                .map(|(crs, confidence)| IdentifiedCrs {
                    crs: Crs::Vertical(crs),
                    confidence,
                })
                .collect()),
            Self::Compound(crs) => Ok(identify_compound(crs, authority)?
                .into_iter()
                .map(|(crs, confidence)| IdentifiedCrs {
                    crs: Crs::Compound(crs),
                    confidence,
                })
                .collect()),
            Self::Bound(crs) => identify_bound(crs, authority),
            // PROJ's EngineeringCRS and DerivedProjectedCRS inherit CRS::_identify, and the other derived CRSs call it, which returns an empty list
            Self::Engineering(_)
            | Self::DerivedProjected(_)
            | Self::DerivedGeographic(_)
            | Self::DerivedGeodetic(_)
            | Self::DerivedVertical(_)
            | Self::Temporal(_)
            | Self::Parametric(_)
            | Self::DerivedEngineering(_)
            | Self::DerivedTemporal(_)
            | Self::DerivedParametric(_) => Ok(Vec::new()),
        }
    }
}

fn identify_bound(
    this: &BoundCrs,
    authority: OperationAuthority,
) -> Result<Vec<IdentifiedCrs>, Error> {
    // BoundCRS::_identify, which returns no candidate for a hub other than WGS 84
    let wgs84 = create_coordinate_reference_system_of(WGS_84)?;
    if !this
        .target_crs
        .is_equivalent_to(&wgs84, Criterion::Equivalent)
    {
        return Ok(Vec::new());
    }
    let base_candidates = this.source_crs.identify_in(authority)?;
    let normalized_transformation = normalized_for_visualization(
        &CoordinateOperation::Transformation(this.transformation.clone()),
    )?;
    let proj_string = comparable_proj_string(&normalized_transformation)?;
    // BoundCRS::isTOWGS84Compatible
    let hub_is_wgs84 = matches!(*this.target_crs, Crs::Geographic(_) | Crs::Geodetic(_))
        && this.target_crs.name().eq_ignore_ascii_case("WGS 84");
    let towgs84_is_null = hub_is_wgs84 && towgs84_of(&this.transformation)? == [0.0; 7];
    let reference = BoundTransformation {
        normalized: normalized_transformation,
        proj_string,
        towgs84_is_null,
    };
    let context = OperationContext {
        spatial_criterion: SpatialCriterion::PartialIntersection,
        ..OperationContext::new(authority)
    };
    let bound_to_hub = |base: &Crs, transformation: Transformation| {
        // BoundCRS::create names the BoundCRS after its base CRS
        Crs::Bound(BoundCrs {
            name: base.name().to_string(),
            identifiers: Vec::new(),
            remarks: String::new(),
            domains: Vec::new(),
            source_crs: Arc::new(base.clone()),
            target_crs: this.target_crs.clone(),
            transformation,
        })
    };
    let mut with_registered_transformation = Vec::new();
    let mut with_own_transformation = Vec::new();
    for candidate in &base_candidates {
        let geodetic = match &candidate.crs {
            Crs::Projected(projected) => Crs::from((*projected.base_crs).clone()),
            Crs::Geographic(_) | Crs::Geodetic(_) => candidate.crs.clone(),
            Crs::Bound(_)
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
            | Crs::DerivedParametric(_) => continue,
        };
        let operations = create_operations(&geodetic, &wgs84, &context)?;
        match operation_matching(&candidate.crs, &operations, &reference)? {
            Some(OperationMatch::Registered(transformation)) => {
                with_registered_transformation.push(IdentifiedCrs {
                    crs: bound_to_hub(&candidate.crs, transformation.clone()),
                    confidence: candidate.confidence,
                });
            }
            Some(OperationMatch::NullTowgs84) => with_own_transformation.push(IdentifiedCrs {
                crs: bound_to_hub(&candidate.crs, this.transformation.clone()),
                confidence: candidate.confidence,
            }),
            None => with_own_transformation.push(IdentifiedCrs {
                crs: bound_to_hub(&candidate.crs, this.transformation.clone()),
                confidence: candidate.confidence.min(70),
            }),
        }
    }
    if with_registered_transformation.is_empty() {
        return Ok(with_own_transformation);
    }
    Ok(with_registered_transformation)
}

fn towgs84_of(transformation: &Transformation) -> Result<[f64; 7], Error> {
    // Transformation::getTOWGS84Parameters, which throws for a transformation of another method
    transformation.towgs84_parameters().ok_or_else(|| {
        Error::UnsupportedCrs(
            "Transformation cannot be formatted as WKT1 TOWGS84 parameters".to_string(),
        )
    })
}

fn comparable_proj_string(operation: &CoordinateOperation) -> Result<Option<String>, Error> {
    // BoundCRS::_identify catches the exception exportToPROJString throws, and drops the zero rotations and scale of a position vector helmert
    match proj_string_text(operation) {
        Ok(text) => Ok(Some(
            text.replace(" +rx=0 +ry=0 +rz=0 +s=0 +convention=position_vector", ""),
        )),
        Err(Error::UnsupportedProjString(_)) => Ok(None),
        Err(error) => Err(error),
    }
}

struct BoundTransformation {
    normalized: CoordinateOperation,
    proj_string: Option<String>,
    towgs84_is_null: bool,
}

enum OperationMatch<'a> {
    Registered(&'a Transformation),
    NullTowgs84,
}

fn operation_matching<'a>(
    candidate: &Crs,
    operations: &'a [CandidateOperation],
    reference: &BoundTransformation,
) -> Result<Option<OperationMatch<'a>>, Error> {
    // the loop of BoundCRS::_identify over the operations from a base CRS candidate to WGS 84
    for operation in operations {
        let name = operation.name();
        if name.starts_with(BALLPARK_GEOCENTRIC_TRANSLATION)
            || name.starts_with(NULL_GEOGRAPHIC_OFFSET)
        {
            if reference.towgs84_is_null {
                return Ok(Some(OperationMatch::NullTowgs84));
            }
            continue;
        }
        let normalized = normalized_for_visualization(operation.operation())?;
        let proj_string = comparable_proj_string(&normalized)?;
        let same_proj_string =
            reference.proj_string.is_some() && proj_string == reference.proj_string;
        if !same_proj_string && !normalized.is_equivalent_to(&reference.normalized) {
            continue;
        }
        if let Some(transformation) = matched_transformation(operation.operation(), candidate) {
            return Ok(Some(OperationMatch::Registered(transformation)));
        }
    }
    Ok(None)
}

fn matched_transformation<'a>(
    operation: &'a CoordinateOperation,
    candidate: &Crs,
) -> Option<&'a Transformation> {
    // BoundCRS::_identify takes a transformation, or the second of two steps after a longitude rotation as for EPSG:4807 NTF (Paris), or after a conversion from a derived CRS
    match operation {
        CoordinateOperation::Transformation(transformation) => Some(transformation),
        CoordinateOperation::Concatenated(concatenated) => {
            let [first, CoordinateOperation::Transformation(second)] =
                concatenated.steps.as_slice()
            else {
                return None;
            };
            let longitude_rotation = matches!(
                first,
                CoordinateOperation::Transformation(rotation)
                    if method_epsg_code(&rotation.method) == METHOD_LONGITUDE_ROTATION
            );
            let conversion_from_derived = matches!(candidate, Crs::Projected(_))
                && matches!(first, CoordinateOperation::Conversion { .. });
            let usable = (longitude_rotation || conversion_from_derived)
                && !second.name.starts_with("Ballpark geo");
            usable.then_some(second)
        }
        CoordinateOperation::Conversion { .. }
        | CoordinateOperation::PointMotion(_)
        | CoordinateOperation::ProjBased(_)
        | CoordinateOperation::ProjString(_) => None,
    }
}

fn identified_geodetic(results: Vec<(RegisteredGeodeticCrs, u8)>) -> Vec<IdentifiedCrs> {
    results
        .into_iter()
        .map(|(crs, confidence)| IdentifiedCrs {
            crs: crs.into_crs(),
            confidence,
        })
        .collect()
}

// GeographicCRS::EPSG_4326, EPSG_4267 and EPSG_4269, built into PROJ's identify
const WGS_84: CrsCode<'static> = CrsCode::Epsg(4326);
const NAD27: CrsCode<'static> = CrsCode::Epsg(4267);
const NAD83: CrsCode<'static> = CrsCode::Epsg(4269);

impl<'a> From<&'a GeodeticBaseCrs> for GeodeticCrsView<'a> {
    fn from(crs: &'a GeodeticBaseCrs) -> Self {
        match crs {
            GeodeticBaseCrs::Geographic(crs) => Self::Geographic(crs),
            GeodeticBaseCrs::Geodetic(crs) => Self::Geodetic(crs),
        }
    }
}

#[derive(Clone, Copy)]
enum GeodeticCrsView<'a> {
    Geographic(&'a GeographicCrs),
    Geodetic(&'a GeodeticCrs),
}

impl<'a> GeodeticCrsView<'a> {
    fn name(self) -> &'a str {
        match self {
            Self::Geographic(crs) => &crs.name,
            Self::Geodetic(crs) => &crs.name,
        }
    }

    fn identifiers(self) -> &'a [Identifier] {
        match self {
            Self::Geographic(crs) => &crs.identifiers,
            Self::Geodetic(crs) => &crs.identifiers,
        }
    }

    fn datum(self) -> &'a GeodeticDatum {
        match self {
            Self::Geographic(crs) => &crs.datum,
            Self::Geodetic(crs) => &crs.datum,
        }
    }

    fn axis_count(self) -> usize {
        match self {
            Self::Geographic(crs) => crs.coordinate_system.axes.len(),
            Self::Geodetic(crs) => crs.coordinate_system.axes().len(),
        }
    }

    fn has_implicit_cs(self) -> bool {
        match self {
            Self::Geographic(crs) => crs.coordinate_system_is_implicit,
            Self::Geodetic(_) => false,
        }
    }

    fn geodetic_type(self) -> GeodeticCrsType {
        match self {
            Self::Geodetic(crs) => match crs.coordinate_system {
                GeodeticCs::Cartesian(_) => GeodeticCrsType::Geocentric,
                GeodeticCs::Spherical(_) => GeodeticCrsType::Other,
            },
            Self::Geographic(crs) if crs.coordinate_system.axes.len() == 2 => {
                GeodeticCrsType::Geographic2D
            }
            Self::Geographic(_) => GeodeticCrsType::Geographic3D,
        }
    }

    fn is_equivalent_to(self, other: GeodeticCrsView<'_>, criterion: Criterion) -> bool {
        match (self, other) {
            (Self::Geographic(crs), GeodeticCrsView::Geographic(other_crs)) => {
                crs.is_equivalent_to(other_crs, criterion)
            }
            // GeodeticCRS::_isEquivalentTo turns EQUIVALENT_EXCEPT_AXIS_ORDER_GEOGCRS into EQUIVALENT
            (Self::Geodetic(crs), GeodeticCrsView::Geodetic(other_crs)) => {
                crs.is_equivalent_to(other_crs)
            }
            _ => false,
        }
    }

    fn has_equivalent_coordinate_system(self, other: GeodeticCrsView<'_>) -> bool {
        match (self, other) {
            (Self::Geographic(crs), GeodeticCrsView::Geographic(other_crs)) => crs
                .coordinate_system
                .is_equivalent_to(&other_crs.coordinate_system),
            (Self::Geodetic(crs), GeodeticCrsView::Geodetic(other_crs)) => crs
                .coordinate_system
                .is_equivalent_to(&other_crs.coordinate_system),
            _ => false,
        }
    }
}

enum RegisteredGeodeticCrs {
    Geographic(GeographicCrs),
    Geodetic(GeodeticCrs),
}

impl RegisteredGeodeticCrs {
    fn view(&self) -> GeodeticCrsView<'_> {
        match self {
            Self::Geographic(crs) => GeodeticCrsView::Geographic(crs),
            Self::Geodetic(crs) => GeodeticCrsView::Geodetic(crs),
        }
    }

    fn into_crs(self) -> Crs {
        match self {
            Self::Geographic(crs) => Crs::Geographic(crs),
            Self::Geodetic(crs) => Crs::Geodetic(crs),
        }
    }
}

fn not_of_kind(kind: &'static str, code: CrsCode<'_>) -> Error {
    Error::Factory {
        kind,
        code: code.to_string(),
        reason: format!("it is not a {kind}"),
    }
}

fn create_geodetic_crs(code: CrsCode<'_>) -> Result<RegisteredGeodeticCrs, Error> {
    // AuthorityFactory::createGeodeticCRS
    match create_coordinate_reference_system_of(code)? {
        Crs::Geographic(crs) => Ok(RegisteredGeodeticCrs::Geographic(crs)),
        Crs::Geodetic(crs) => Ok(RegisteredGeodeticCrs::Geodetic(crs)),
        _ => Err(not_of_kind("geodetic CRS", code)),
    }
}

fn create_projected_crs(code: CrsCode<'_>) -> Result<ProjectedCrs, Error> {
    // AuthorityFactory::createProjectedCRS
    match create_coordinate_reference_system_of(code)? {
        Crs::Projected(crs) => Ok(crs),
        _ => Err(not_of_kind("projected CRS", code)),
    }
}

fn create_vertical_crs(code: CrsCode<'_>) -> Result<VerticalCrs, Error> {
    // AuthorityFactory::createVerticalCRS
    match create_coordinate_reference_system_of(code)? {
        Crs::Vertical(crs) => Ok(crs),
        _ => Err(not_of_kind("vertical CRS", code)),
    }
}

fn create_compound_crs(code: CrsCode<'_>) -> Result<CompoundCrs, Error> {
    // AuthorityFactory::createCompoundCRS
    match create_coordinate_reference_system_of(code)? {
        Crs::Compound(crs) => Ok(crs),
        _ => Err(not_of_kind("compound CRS", code)),
    }
}

fn skipping_unbuildable<T>(result: Result<T, Error>) -> Result<Option<T>, Error> {
    // identify in PROJ wraps these factory calls in try/catch
    match result {
        Ok(value) => Ok(Some(value)),
        Err(Error::NoSuchAuthorityCode { .. } | Error::Factory { .. }) => Ok(None),
        Err(error) => Err(error),
    }
}

fn is_code_of_authority(identifier: &Identifier, authority: OperationAuthority) -> bool {
    // hasCodeCompatibleOfAuthorityFactory for one identifier, where the empty authority takes every code
    match authority {
        OperationAuthority::Any => true,
        OperationAuthority::Epsg => identifier.code_space == EPSG,
    }
}

fn codes_of_authority(
    identifiers: &[Identifier],
    authority: OperationAuthority,
) -> impl Iterator<Item = &Identifier> {
    identifiers
        .iter()
        .filter(move |identifier| is_code_of_authority(identifier, authority))
}

fn first_identifier_key(identifiers: &[Identifier]) -> Option<(String, String)> {
    // the authority and code of identifiers()[0], as alreadyKnown and buildSqlLookForAuthNameCode take them
    identifiers
        .first()
        .map(|identifier| (identifier.code_space.clone(), identifier.code.clone()))
}

fn is_insignificant_name(name: &str) -> bool {
    name.is_empty() || name.eq_ignore_ascii_case("unknown") || name.eq_ignore_ascii_case("unnamed")
}

fn has_code_of_authority(identifiers: &[Identifier], authority: OperationAuthority) -> bool {
    // hasCodeCompatibleOfAuthorityFactory
    codes_of_authority(identifiers, authority).next().is_some()
}

fn geographic_crs_with_coordinate_system(
    crs: &GeographicCrs,
    coordinate_system: EllipsoidalCs,
) -> GeographicCrs {
    // GeographicCRS::create from the name and datum alone
    GeographicCrs {
        name: crs.name.clone(),
        identifiers: Vec::new(),
        remarks: String::new(),
        domains: Vec::new(),
        deprecated: false,
        datum: crs.datum.clone(),
        coordinate_system,
        coordinate_system_is_implicit: false,
        wkt1_compound_form: None,
    }
}

fn identify_geodetic(
    this: GeodeticCrsView<'_>,
    authority: OperationAuthority,
) -> Result<Vec<(RegisteredGeodeticCrs, u8)>, Error> {
    // GeodeticCRS::identify
    let this_name = this.name();
    let crs_criterion = if this.has_implicit_cs() {
        Criterion::EquivalentExceptAxisOrderGeogcrs
    } else {
        Criterion::Equivalent
    };

    // with a factory, a hard-coded CRS matches only when equivalent and of the same name
    for code in [WGS_84, NAD27, NAD83] {
        let candidate = create_geodetic_crs(code)?;
        if candidate.view().name() == this_name
            && this.is_equivalent_to(candidate.view(), crs_criterion)
        {
            return Ok(vec![(candidate, 100)]);
        }
    }

    let this_datum = this.datum().as_reference_frame();
    let mut results = Vec::new();
    if is_insignificant_name(this_name) {
        search_by_datum_or_ellipsoid(this, &this_datum, crs_criterion, authority, &mut results)?;
    } else if has_code_of_authority(this.identifiers(), authority) {
        for identifier in codes_of_authority(this.identifiers(), authority) {
            let found =
                crs_code(&identifier.code_space, &identifier.code).and_then(create_geodetic_crs);
            let Some(crs) = skipping_unbuildable(found)? else {
                continue;
            };
            let confidence = if this.is_equivalent_to(crs.view(), crs_criterion) {
                100
            } else {
                25
            };
            return Ok(vec![(crs, confidence)]);
        }
    } else {
        let mut got_above_25 = false;
        for approximate in [false, true] {
            let search = NameSearch {
                authority,
                approximate,
                limit: None,
            };
            for row in objects_named(NameTable::GeodeticCrs, this_name, search) {
                let crs = create_geodetic_crs(crs_code(row.code_space, row.code)?)?;
                if !this.is_equivalent_to(crs.view(), crs_criterion) {
                    results.push((crs, 25));
                    continue;
                }
                if crs.view().name() == this_name {
                    return Ok(vec![(crs, 100)]);
                }
                let confidence = if is_equivalent_name(this_name, crs.view().name()) {
                    90
                } else {
                    70
                };
                results.push((crs, confidence));
                got_above_25 = true;
            }
            if !results.is_empty() {
                break;
            }
        }
        if !got_above_25 {
            search_by_datum_or_ellipsoid(
                this,
                &this_datum,
                crs_criterion,
                authority,
                &mut results,
            )?;
        }
    }

    sort_geodetic_results(&mut results, this, &this_datum);
    if results.len() >= 2 && results[0].1 == 90 {
        let kept = results
            .iter()
            .take_while(|(_, confidence)| *confidence == 90)
            .count();
        results.truncate(kept);
    }
    Ok(results)
}

fn search_by_datum_or_ellipsoid(
    this: GeodeticCrsView<'_>,
    this_datum: &GeodeticReferenceFrame,
    crs_criterion: Criterion,
    authority: OperationAuthority,
    results: &mut Vec<(RegisteredGeodeticCrs, u8)>,
) -> Result<(), Error> {
    // the searchByDatumOrEllipsoid lambda of GeodeticCRS::identify
    if !this_datum.identifiers.is_empty() {
        search_by_datum_code(
            this,
            &this_datum.identifiers,
            crs_criterion,
            authority,
            results,
        )?;
        return Ok(());
    }
    let search = NameSearch {
        authority,
        approximate: false,
        limit: None,
    };
    let mut modified = false;
    for datum in objects_named(NameTable::GeodeticReferenceFrame, &this_datum.name, search) {
        let identifier = Identifier::new(datum.code_space, datum.code);
        if search_by_datum_code(this, &[identifier], crs_criterion, authority, results)? {
            modified = true;
        }
    }
    if !modified {
        search_by_ellipsoid(this, this_datum, authority, results)?;
    }
    Ok(())
}

fn search_by_datum_code(
    this: GeodeticCrsView<'_>,
    datum_identifiers: &[Identifier],
    crs_criterion: Criterion,
    authority: OperationAuthority,
    results: &mut Vec<(RegisteredGeodeticCrs, u8)>,
) -> Result<bool, Error> {
    // the searchByDatumCode lambda of GeodeticCRS::identify
    let mut modified = false;
    for identifier in datum_identifiers {
        let found = geodetic_crs_from_datum(identifier, this.geodetic_type(), authority);
        let Some(candidates) = skipping_unbuildable(found)? else {
            continue;
        };
        for crs in candidates {
            if this.is_equivalent_to(crs.view(), crs_criterion) {
                results.push((crs, 70));
                modified = true;
            }
        }
    }
    Ok(modified)
}

fn search_by_ellipsoid(
    this: GeodeticCrsView<'_>,
    this_datum: &GeodeticReferenceFrame,
    authority: OperationAuthority,
    results: &mut Vec<(RegisteredGeodeticCrs, u8)>,
) -> Result<(), Error> {
    // the searchByEllipsoid lambda of GeodeticCRS::identify
    let this_ellipsoid = &this_datum.ellipsoid;
    let ellipsoids = if this_ellipsoid.identifiers.is_empty() {
        ellipsoids_from_existing(this_ellipsoid)?
    } else {
        vec![this_ellipsoid.clone()]
    };
    for ellipsoid in &ellipsoids {
        for identifier in &ellipsoid.identifiers {
            let found = geodetic_crs_from_ellipsoid(identifier, this.geodetic_type(), authority);
            let Some(candidates) = skipping_unbuildable(found)? else {
                continue;
            };
            for crs in candidates {
                let crs_datum = crs.view().datum().as_reference_frame();
                let matches = crs_datum.ellipsoid.is_equivalent_to(ellipsoid)
                    && crs_datum
                        .prime_meridian
                        .is_equivalent_to(&this_datum.prime_meridian)
                    && (this.has_implicit_cs()
                        || this.has_equivalent_coordinate_system(crs.view()));
                if matches {
                    results.push((crs, 60));
                }
            }
        }
    }
    Ok(())
}

fn sort_geodetic_results(
    results: &mut Vec<(RegisteredGeodeticCrs, u8)>,
    this: GeodeticCrsView<'_>,
    this_datum: &GeodeticReferenceFrame,
) {
    // the comparison GeodeticCRS::identify sorts its results with
    let this_name = this.name();
    let mut keyed: Vec<_> = results
        .drain(..)
        .map(|(crs, confidence)| {
            let view = crs.view();
            let datum = view.datum().as_reference_frame();
            let key = (
                std::cmp::Reverse(confidence),
                view.name() != this_name,
                !this_datum.is_equivalent_to(&datum),
                !this.has_equivalent_coordinate_system(view),
                view.axis_count() != this.axis_count(),
                !is_equivalent_name(&datum.ellipsoid.name, view.name()),
                view.name().to_string(),
            );
            (key, (crs, confidence))
        })
        .collect();
    keyed.sort_by(|(key, _), (other_key, _)| key.cmp(other_key));
    results.extend(keyed.into_iter().map(|(_, result)| result));
}

fn geodetic_crs_from_datum(
    datum: &Identifier,
    geodetic_type: GeodeticCrsType,
    authority: OperationAuthority,
) -> Result<Vec<RegisteredGeodeticCrs>, Error> {
    // AuthorityFactory::createGeodeticCRSFromDatum(auth_name, code, type)
    geodetic_crs_codes_with_datum(
        &datum.code_space,
        &datum.code,
        RegistryAuthority::from(authority),
    )
    .into_iter()
    .filter(|&code| geodetic_crs_type(code) == Some(geodetic_type))
    .map(create_geodetic_crs)
    .collect()
}

fn datum_ellipsoid_code(datum_code_space: &str, datum_code: &str) -> Option<ObjectCode<'static>> {
    // the ellipsoid_auth_name and ellipsoid_code of a proj.db geodetic_datum row
    match datum_code_space {
        "EPSG" => {
            let datum = registry::geodetic_datum(datum_code.parse().ok()?)?;
            Some(ObjectCode::Epsg(datum.ellipsoid_code))
        }
        "NKG" => {
            let crs_code = *registry::nkg_geodetic_crs_with_datum(datum_code).first()?;
            let crs = registry::nkg_geodetic_crs(crs_code)?;
            Some(ObjectCode::Epsg(crs.datum.ellipsoid_code))
        }
        code_space => {
            let code = AuthorityCode {
                authority: Authority::from_name(code_space)?,
                code: datum_code,
            };
            let datum = registry::authority_geodetic_datum(ObjectCode::Authority(code))?;
            Some(datum.ellipsoid_code)
        }
    }
}

struct GeodeticDatumRow {
    code_space: &'static str,
    code: &'static str,
    ellipsoid_code: ObjectCode<'static>,
}

fn current_geodetic_datum_rows() -> &'static [GeodeticDatumRow] {
    // proj.db's geodetic_datum rows with deprecated = 0, in primary key order
    static DATUMS: OnceLock<Vec<GeodeticDatumRow>> = OnceLock::new();
    DATUMS.get_or_init(|| {
        let mut seen = HashSet::new();
        let mut datums: Vec<GeodeticDatumRow> = geodetic_datum_rows()
            .iter()
            .filter(|row| !row.deprecated && seen.insert((row.code_space, row.code)))
            .map(|row| GeodeticDatumRow {
                code_space: row.code_space,
                code: row.code,
                ellipsoid_code: datum_ellipsoid_code(row.code_space, row.code).unwrap_or_else(
                    || {
                        panic!(
                            "the registry has no geodetic datum {}:{}",
                            row.code_space, row.code
                        )
                    },
                ),
            })
            .collect();
        datums.sort_by_key(|datum| sqlite_code_order(datum.code_space, datum.code.to_string()));
        datums
    })
}

fn geodetic_crs_from_ellipsoid(
    ellipsoid: &Identifier,
    geodetic_type: GeodeticCrsType,
    authority: OperationAuthority,
) -> Result<Vec<RegisteredGeodeticCrs>, Error> {
    // AuthorityFactory::createGeodeticCRSFromEllipsoid, whose join reads proj.db's geodetic_datum_ellipsoid_idx then geodetic_crs_datum_idx, so its rows come datum by datum
    current_geodetic_datum_rows()
        .iter()
        .filter(|datum| {
            datum.ellipsoid_code.authority() == ellipsoid.code_space
                && datum.ellipsoid_code.code_text() == ellipsoid.code
        })
        .flat_map(|datum| {
            geodetic_crs_codes_with_datum(
                datum.code_space,
                datum.code,
                RegistryAuthority::from(authority),
            )
        })
        .filter(|&code| geodetic_crs_type(code) == Some(geodetic_type))
        .map(create_geodetic_crs)
        .collect()
}

fn ellipsoids_from_existing(ellipsoid: &Ellipsoid) -> Result<Vec<Ellipsoid>, Error> {
    // AuthorityFactory::createEllipsoidFromExisting, which scans proj.db's ellipsoid table in primary key order
    let semi_major_axis = ellipsoid.semi_major_axis.si_value();
    let semi_minor_axis = ellipsoid.compute_semi_minor_axis().si_value();
    let inverse_flattening = ellipsoid.computed_inverse_flattening();
    let close = |stored: f64, value: f64| (stored - value).abs() < 1e-10 * stored.abs();
    let matches = |stored_semi_major_axis: f64, shape: registry::EllipsoidShape| {
        let shape_matches = match shape {
            registry::EllipsoidShape::SemiMinorAxis(stored) => close(stored, semi_minor_axis),
            registry::EllipsoidShape::InverseFlattening(stored) => {
                close(stored, inverse_flattening)
            }
        };
        close(stored_semi_major_axis, semi_major_axis) && shape_matches
    };
    // the registry holds the ellipsoids proj.db's geodetic datums use, the only ones createGeodeticCRSFromEllipsoid finds a CRS on
    let epsg_codes = registry::ellipsoids()
        .iter()
        .filter(|record| matches(record.semi_major_axis, record.shape))
        .map(|record| ObjectCode::Epsg(record.code));
    let other_codes = registry::authority_ellipsoids()
        .iter()
        .filter(|record| matches(record.semi_major_axis, record.shape))
        .map(|record| record.code);
    let mut codes: Vec<ObjectCode<'static>> = epsg_codes.chain(other_codes).collect();
    codes.sort_by_key(|code| sqlite_code_order(code.authority(), code.code_text()));
    codes.into_iter().map(create_ellipsoid_of).collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum NameTable {
    GeodeticCrs,
    Geographic2dCrs,
    Geographic3dCrs,
    ProjectedCrs,
    VerticalCrs,
    CompoundCrs,
    GeodeticReferenceFrame,
    VerticalReferenceFrame,
    // the tables createObjectsFromNameEx selects for ObjectType::DATUM
    Datum,
    DatumEnsemble,
    // the tables createObjectsFromNameEx selects for ObjectType::CRS
    Crs,
    // the tables createObjectsFromNameEx selects for ObjectType::ELLIPSOID, DATUM, DATUM_ENSEMBLE and COORDINATE_OPERATION
    EllipsoidsDatumsEnsemblesAndOperations,
    Ellipsoid,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ObjectType {
    GeographicCrs,
    GeodeticCrs,
    ProjectedCrs,
    VerticalCrs,
    CompoundCrs,
    Ellipsoid,
    GeodeticReferenceFrame,
    DynamicGeodeticReferenceFrame,
    VerticalReferenceFrame,
    DynamicVerticalReferenceFrame,
    EngineeringDatum,
    DatumEnsemble,
    Conversion,
    Transformation,
    ConcatenatedOperation,
}

pub(crate) struct NameRow {
    pub(crate) name: &'static str,
    pub(crate) official_name: &'static str,
    pub(crate) code_space: &'static str,
    pub(crate) code: &'static str,
    pub(crate) deprecated: bool,
    object_type: ObjectType,
}

impl NameRow {
    pub(in crate::iso19111) fn epsg_code(&self) -> u32 {
        assert_eq!(self.code_space, EPSG, "{} is not an EPSG object", self.name);
        self.code.parse().expect("EPSG codes are numbers")
    }

    pub(in crate::iso19111) fn datum_kind(&self) -> Option<DatumKind> {
        match self.object_type {
            ObjectType::GeodeticReferenceFrame | ObjectType::DynamicGeodeticReferenceFrame => {
                Some(DatumKind::Geodetic)
            }
            ObjectType::VerticalReferenceFrame | ObjectType::DynamicVerticalReferenceFrame => {
                Some(DatumKind::Vertical)
            }
            ObjectType::EngineeringDatum => Some(DatumKind::Engineering),
            _ => None,
        }
    }

    pub(in crate::iso19111) fn object_kind(&self) -> &'static str {
        match self.object_type {
            ObjectType::GeographicCrs => "geographic CRS",
            ObjectType::GeodeticCrs => "geodetic CRS",
            ObjectType::ProjectedCrs => "projected CRS",
            ObjectType::VerticalCrs => "vertical CRS",
            ObjectType::CompoundCrs => "compound CRS",
            ObjectType::Ellipsoid => "ellipsoid",
            ObjectType::GeodeticReferenceFrame => "geodetic reference frame",
            ObjectType::DynamicGeodeticReferenceFrame => "dynamic geodetic reference frame",
            ObjectType::VerticalReferenceFrame => "vertical reference frame",
            ObjectType::DynamicVerticalReferenceFrame => "dynamic vertical reference frame",
            ObjectType::EngineeringDatum => "engineering datum",
            ObjectType::DatumEnsemble => "datum ensemble",
            ObjectType::Conversion => "conversion",
            ObjectType::Transformation => "transformation",
            ObjectType::ConcatenatedOperation => "concatenated operation",
        }
    }
}

struct NameRows {
    // in the order of ORDER BY deprecated, is_alias, length(name), name, where length counts characters
    rows: Vec<NameRow>,
    row_indices_by_name_length: HashMap<usize, Vec<usize>>,
    canonical_names: OnceLock<Vec<String>>,
}

impl NameRows {
    fn new(rows: Vec<NameRow>) -> Self {
        let mut row_indices_by_name_length: HashMap<usize, Vec<usize>> = HashMap::new();
        for (index, row) in rows.iter().enumerate() {
            row_indices_by_name_length
                .entry(row.name.len())
                .or_default()
                .push(index);
        }
        Self {
            rows,
            row_indices_by_name_length,
            canonical_names: OnceLock::new(),
        }
    }

    fn rows_of_name_length(&self, length: usize) -> impl Iterator<Item = &NameRow> {
        self.row_indices_by_name_length
            .get(&length)
            .map_or(&[][..], Vec::as_slice)
            .iter()
            .map(|&index| &self.rows[index])
    }

    fn canonical_names(&self) -> &[String] {
        self.canonical_names.get_or_init(|| {
            self.rows
                .iter()
                .map(|row| canonicalize_name(row.name))
                .collect()
        })
    }
}

fn record_object_type(record: &ObjectNameRecord) -> ObjectType {
    match record.table {
        ObjectNameTable::Geographic2dCrs | ObjectNameTable::Geographic3dCrs => {
            ObjectType::GeographicCrs
        }
        ObjectNameTable::GeocentricCrs | ObjectNameTable::OtherGeodeticCrs => {
            ObjectType::GeodeticCrs
        }
        ObjectNameTable::ProjectedCrs => ObjectType::ProjectedCrs,
        ObjectNameTable::VerticalCrs => ObjectType::VerticalCrs,
        ObjectNameTable::CompoundCrs => ObjectType::CompoundCrs,
        ObjectNameTable::VerticalDatum => {
            // createVerticalDatum builds a DynamicVerticalReferenceFrame for a datum with a frame reference epoch, and proj.db 9.9.0 has frame reference epochs on EPSG vertical datums only
            let dynamic = record.auth_name == EPSG
                && record
                    .code
                    .parse()
                    .ok()
                    .and_then(registry::vertical_datum)
                    .is_some_and(|datum| datum.frame_reference_epoch.is_some());
            if dynamic {
                ObjectType::DynamicVerticalReferenceFrame
            } else {
                ObjectType::VerticalReferenceFrame
            }
        }
    }
}

fn record_name_rows(tables: &[ObjectNameTable]) -> NameRows {
    // the rows createObjectsFromNameEx selects from these tables and their aliases, of every authority
    sorted_name_rows(record_rows(tables))
}

fn record_rows(tables: &[ObjectNameTable]) -> Vec<(bool, NameRow)> {
    let records: Vec<&'static ObjectNameRecord> = registry::crs_and_vertical_datum_names()
        .iter()
        .filter(|record| tables.contains(&record.table))
        .collect();
    let official_names: HashMap<(&str, &str), &'static str> = records
        .iter()
        .filter(|record| !record.is_alias)
        .map(|record| ((record.auth_name, record.code), record.name))
        .collect();
    records
        .iter()
        .map(|record| {
            let row = NameRow {
                name: record.name,
                official_name: official_names[&(record.auth_name, record.code)],
                code_space: record.auth_name,
                code: record.code,
                deprecated: record.deprecated,
                object_type: record_object_type(record),
            };
            (record.is_alias, row)
        })
        .collect()
}

fn sorted_name_rows(mut rows: Vec<(bool, NameRow)>) -> NameRows {
    // ORDER BY deprecated, is_alias, length(name), name
    rows.sort_by(|(is_alias, row), (other_is_alias, other_row)| {
        (row.deprecated, *is_alias, row.name.chars().count())
            .cmp(&(
                other_row.deprecated,
                *other_is_alias,
                other_row.name.chars().count(),
            ))
            .then_with(|| row.name.cmp(other_row.name))
    });
    NameRows::new(rows.into_iter().map(|(_, row)| row).collect())
}

fn is_dynamic_geodetic_datum(row: &DatumSearchRow) -> bool {
    // createGeodeticDatum builds a DynamicGeodeticReferenceFrame for a datum with a frame reference epoch, and proj.db 9.9.0 has frame reference epochs on EPSG and NKG datums only
    match row.code_space {
        "EPSG" => {
            let code = row.code.parse().expect("EPSG datum codes are numbers");
            registry::geodetic_datum(code)
                .is_some_and(|datum| datum.frame_reference_epoch.is_some())
        }
        "NKG" => registry::nkg_geodetic_crs_with_datum(row.code)
            .into_iter()
            .filter_map(registry::nkg_geodetic_crs)
            .any(|definition| definition.datum.frame_reference_epoch.is_some()),
        _ => false,
    }
}

fn geodetic_datum_name_row(row: &DatumSearchRow) -> NameRow {
    // AuthorityFactory::createGeodeticDatum builds an ensemble under its datum's name
    let official_name =
        ensemble_name_to_non_ensemble_name(row.official_name).unwrap_or(row.official_name);
    let object_type = if is_dynamic_geodetic_datum(row) {
        ObjectType::DynamicGeodeticReferenceFrame
    } else {
        ObjectType::GeodeticReferenceFrame
    };
    NameRow {
        name: row.name,
        official_name,
        code_space: row.code_space,
        code: row.code,
        deprecated: row.deprecated,
        object_type,
    }
}

fn geodetic_datum_name_rows() -> NameRows {
    // the rows createObjectsFromNameEx selects from geodetic_datum and its aliases, of every authority, already in its order
    NameRows::new(
        geodetic_datum_rows()
            .iter()
            .map(geodetic_datum_name_row)
            .collect(),
    )
}

fn datum_name_rows() -> NameRows {
    // the rows createObjectsFromNameEx selects from geodetic_datum, vertical_datum and engineering_datum and their aliases, of every authority
    let geodetic = geodetic_datum_rows()
        .iter()
        .map(|row| (row.name != row.official_name, geodetic_datum_name_row(row)));
    let engineering = ellipsoid_datum_ensemble_and_operation_records()
        .iter()
        .filter(|record| record.object_type == ObjectType::EngineeringDatum)
        .map(|record| (record.is_alias, named_object_name_row(record)));
    let rows = geodetic
        .chain(record_rows(&[ObjectNameTable::VerticalDatum]))
        .chain(engineering)
        .collect();
    sorted_name_rows(rows)
}

struct NamedObjectRecord {
    name: &'static str,
    official_name: &'static str,
    code_space: &'static str,
    code: String,
    deprecated: bool,
    is_alias: bool,
    object_type: ObjectType,
}

fn named_object_record(
    name: &'static str,
    code_space: &'static str,
    code: String,
    object_type: ObjectType,
) -> NamedObjectRecord {
    // TODO: the registry has no deprecated flag for ellipsoids, engineering datums, conversions and operations, and no aliases of operations
    NamedObjectRecord {
        name,
        official_name: name,
        code_space,
        code,
        deprecated: false,
        is_alias: false,
        object_type,
    }
}

fn operation_object_type(kind: &OperationKind<'_>) -> ObjectType {
    match kind {
        OperationKind::ConcatenatedOperation(_) => ObjectType::ConcatenatedOperation,
        OperationKind::HelmertTransformation(_)
        | OperationKind::GridTransformation(_)
        | OperationKind::OtherTransformation(_)
        | OperationKind::ProjStringTransformation(_) => ObjectType::Transformation,
    }
}

fn geodetic_datum_object_type(row: &DatumSearchRow) -> ObjectType {
    let is_ensemble = row.code_space == EPSG
        && row
            .code
            .parse()
            .ok()
            .and_then(registry::geodetic_datum)
            .is_some_and(|datum| datum.ensemble.is_some());
    if is_ensemble {
        ObjectType::DatumEnsemble
    } else if is_dynamic_geodetic_datum(row) {
        ObjectType::DynamicGeodeticReferenceFrame
    } else {
        ObjectType::GeodeticReferenceFrame
    }
}

fn vertical_datum_object_type(record: &ObjectNameRecord) -> ObjectType {
    // proj.db 9.9.0 has vertical datum ensembles under EPSG only
    let is_ensemble = record.auth_name == EPSG
        && record
            .code
            .parse()
            .ok()
            .and_then(registry::vertical_datum)
            .is_some_and(|datum| datum.ensemble.is_some());
    if is_ensemble {
        ObjectType::DatumEnsemble
    } else {
        record_object_type(record)
    }
}

fn ellipsoid_datum_ensemble_and_operation_records() -> &'static [NamedObjectRecord] {
    // the rows createObjectsFromNameEx selects from ellipsoid, geodetic_datum, vertical_datum, engineering_datum and the operation tables, and their aliases, of every authority the registry holds
    static RECORDS: OnceLock<Vec<NamedObjectRecord>> = OnceLock::new();
    RECORDS.get_or_init(|| {
        let ellipsoids = registry::ellipsoids().iter().map(|record| {
            named_object_record(
                record.name,
                EPSG,
                record.code.to_string(),
                ObjectType::Ellipsoid,
            )
        });
        let authority_ellipsoids = registry::authority_ellipsoids().iter().map(|record| {
            named_object_record(
                record.name,
                record.code.authority(),
                record.code.code_text(),
                ObjectType::Ellipsoid,
            )
        });
        let ellipsoid_aliases = ellipsoid_aliases()
            .into_iter()
            .map(|alias| NamedObjectRecord {
                name: alias.alias,
                official_name: alias.official_name,
                code_space: alias.code_space,
                code: alias.code.to_string(),
                deprecated: false,
                is_alias: true,
                object_type: ObjectType::Ellipsoid,
            });
        let geodetic_datums = geodetic_datum_rows().iter().map(|row| NamedObjectRecord {
            name: row.name,
            official_name: row.official_name,
            code_space: row.code_space,
            code: row.code.to_string(),
            deprecated: row.deprecated,
            is_alias: row.name != row.official_name,
            object_type: geodetic_datum_object_type(row),
        });
        let vertical_datum_records: Vec<&'static ObjectNameRecord> =
            registry::crs_and_vertical_datum_names()
                .iter()
                .filter(|record| record.table == ObjectNameTable::VerticalDatum)
                .collect();
        let vertical_official_names: HashMap<(&str, &str), &'static str> = vertical_datum_records
            .iter()
            .filter(|record| !record.is_alias)
            .map(|record| ((record.auth_name, record.code), record.name))
            .collect();
        let vertical_datums = vertical_datum_records
            .iter()
            .map(|record| NamedObjectRecord {
                name: record.name,
                official_name: vertical_official_names[&(record.auth_name, record.code)],
                code_space: record.auth_name,
                code: record.code.to_string(),
                deprecated: record.deprecated,
                is_alias: record.is_alias,
                object_type: vertical_datum_object_type(record),
            });
        let engineering_datums = registry::engineering_datums().iter().map(|record| {
            named_object_record(
                record.name,
                EPSG,
                record.code.to_string(),
                ObjectType::EngineeringDatum,
            )
        });
        let conversions = registry::conversions().iter().map(|record| {
            named_object_record(
                record.name,
                EPSG,
                record.code.to_string(),
                ObjectType::Conversion,
            )
        });
        let authority_conversions = registry::authority_conversions().iter().map(|record| {
            named_object_record(
                record.name,
                record.code.authority(),
                record.code.code_text(),
                ObjectType::Conversion,
            )
        });
        let operations = registry::coordinate_operations()
            .iter()
            .chain(registry::non_geodetic_operations())
            .map(|record| {
                named_object_record(
                    record.name,
                    record.code.authority(),
                    record.code.code_text(),
                    operation_object_type(&record.kind),
                )
            });
        ellipsoids
            .chain(authority_ellipsoids)
            .chain(ellipsoid_aliases)
            .chain(geodetic_datums)
            .chain(vertical_datums)
            .chain(engineering_datums)
            .chain(conversions)
            .chain(authority_conversions)
            .chain(operations)
            .collect()
    })
}

fn named_object_name_row(record: &'static NamedObjectRecord) -> NameRow {
    NameRow {
        name: record.name,
        official_name: record.official_name,
        code_space: record.code_space,
        code: &record.code,
        deprecated: record.deprecated,
        object_type: record.object_type,
    }
}

fn named_object_name_rows(records: impl Iterator<Item = &'static NamedObjectRecord>) -> NameRows {
    let rows = records
        .map(|record| (record.is_alias, named_object_name_row(record)))
        .collect();
    sorted_name_rows(rows)
}

fn name_rows(table: NameTable) -> &'static NameRows {
    static GEODETIC_CRS: OnceLock<NameRows> = OnceLock::new();
    static GEOGRAPHIC_2D_CRS: OnceLock<NameRows> = OnceLock::new();
    static GEOGRAPHIC_3D_CRS: OnceLock<NameRows> = OnceLock::new();
    static PROJECTED_CRS: OnceLock<NameRows> = OnceLock::new();
    static VERTICAL_CRS: OnceLock<NameRows> = OnceLock::new();
    static COMPOUND_CRS: OnceLock<NameRows> = OnceLock::new();
    static GEODETIC_DATUM: OnceLock<NameRows> = OnceLock::new();
    static VERTICAL_DATUM: OnceLock<NameRows> = OnceLock::new();
    static DATUM: OnceLock<NameRows> = OnceLock::new();
    static DATUM_ENSEMBLE: OnceLock<NameRows> = OnceLock::new();
    static CRS: OnceLock<NameRows> = OnceLock::new();
    static ELLIPSOID_DATUM_ENSEMBLE_AND_OPERATION: OnceLock<NameRows> = OnceLock::new();
    static ELLIPSOID: OnceLock<NameRows> = OnceLock::new();
    match table {
        NameTable::GeodeticCrs => GEODETIC_CRS.get_or_init(|| {
            record_name_rows(&[
                ObjectNameTable::Geographic2dCrs,
                ObjectNameTable::Geographic3dCrs,
                ObjectNameTable::GeocentricCrs,
                ObjectNameTable::OtherGeodeticCrs,
            ])
        }),
        NameTable::Geographic2dCrs => {
            GEOGRAPHIC_2D_CRS.get_or_init(|| record_name_rows(&[ObjectNameTable::Geographic2dCrs]))
        }
        NameTable::Geographic3dCrs => {
            GEOGRAPHIC_3D_CRS.get_or_init(|| record_name_rows(&[ObjectNameTable::Geographic3dCrs]))
        }
        NameTable::ProjectedCrs => {
            PROJECTED_CRS.get_or_init(|| record_name_rows(&[ObjectNameTable::ProjectedCrs]))
        }
        NameTable::VerticalCrs => {
            VERTICAL_CRS.get_or_init(|| record_name_rows(&[ObjectNameTable::VerticalCrs]))
        }
        NameTable::CompoundCrs => {
            COMPOUND_CRS.get_or_init(|| record_name_rows(&[ObjectNameTable::CompoundCrs]))
        }
        NameTable::GeodeticReferenceFrame => GEODETIC_DATUM.get_or_init(geodetic_datum_name_rows),
        NameTable::VerticalReferenceFrame => {
            VERTICAL_DATUM.get_or_init(|| record_name_rows(&[ObjectNameTable::VerticalDatum]))
        }
        NameTable::Datum => DATUM.get_or_init(datum_name_rows),
        NameTable::DatumEnsemble => DATUM_ENSEMBLE.get_or_init(|| {
            named_object_name_rows(
                ellipsoid_datum_ensemble_and_operation_records()
                    .iter()
                    .filter(|record| record.object_type == ObjectType::DatumEnsemble),
            )
        }),
        // TODO: the registry has no names of proj.db's engineering CRSs
        NameTable::Crs => CRS.get_or_init(|| {
            record_name_rows(&[
                ObjectNameTable::Geographic2dCrs,
                ObjectNameTable::Geographic3dCrs,
                ObjectNameTable::GeocentricCrs,
                ObjectNameTable::OtherGeodeticCrs,
                ObjectNameTable::ProjectedCrs,
                ObjectNameTable::VerticalCrs,
                ObjectNameTable::CompoundCrs,
            ])
        }),
        NameTable::EllipsoidsDatumsEnsemblesAndOperations => ELLIPSOID_DATUM_ENSEMBLE_AND_OPERATION
            .get_or_init(|| {
                named_object_name_rows(ellipsoid_datum_ensemble_and_operation_records().iter())
            }),
        NameTable::Ellipsoid => ELLIPSOID.get_or_init(|| {
            named_object_name_rows(
                ellipsoid_datum_ensemble_and_operation_records()
                    .iter()
                    .filter(|record| record.object_type == ObjectType::Ellipsoid),
            )
        }),
    }
}

#[derive(Clone, Copy)]
pub(crate) struct NameSearch {
    // the authority of the AuthorityFactory, OperationAuthority::Any being proj's empty authority
    pub(crate) authority: OperationAuthority,
    pub(crate) approximate: bool,
    // createObjectsFromNameEx's limitResultCount, where proj's 0 is None
    pub(crate) limit: Option<usize>,
}

pub(in crate::iso19111) const EPSG_NAME_SEARCH: NameSearch = NameSearch {
    authority: OperationAuthority::Epsg,
    approximate: false,
    limit: None,
};

pub(crate) fn objects_named(
    table: NameTable,
    searched_name: &str,
    search: NameSearch,
) -> Vec<&'static NameRow> {
    // AuthorityFactory::createObjectsFromNameEx for one object type, aliases included
    let (searched, deprecated_only) = match searched_name.strip_suffix(" (deprecated)") {
        Some(searched) => (searched, true),
        None => (searched_name, false),
    };
    let canonical_searched = canonicalize_name(searched);
    if canonical_searched.len() <= 1 {
        return Vec::new();
    }
    let table_rows = name_rows(table);
    let epsg_only = search.authority == OperationAuthority::Epsg;
    // createObjectsFromNameEx leaves vertical_datum and engineering_datum out of a DATUM search for a name starting with "D_", where DATUM_ENSEMBLE still selects the vertical ensembles
    let leaves_out_vertical_and_engineering_datums = matches!(
        table,
        NameTable::EllipsoidsDatumsEnsemblesAndOperations | NameTable::Datum
    ) && searched_name.starts_with("D_");
    let in_where_clause = |row: &NameRow| {
        let left_out = leaves_out_vertical_and_engineering_datums
            && matches!(
                row.object_type,
                ObjectType::VerticalReferenceFrame
                    | ObjectType::DynamicVerticalReferenceFrame
                    | ObjectType::EngineeringDatum
            );
        (row.deprecated || !deprecated_only) && (row.code_space == EPSG || !epsg_only) && !left_out
    };
    let selected: Vec<&'static NameRow> = if search.approximate {
        let lowercase_searched = searched.to_ascii_lowercase();
        table_rows
            .rows
            .iter()
            .zip(table_rows.canonical_names())
            .filter(|&(row, canonical_name)| {
                in_where_clause(row)
                    && (row.name.to_ascii_lowercase().contains(&lowercase_searched)
                        || canonical_name.contains(&canonical_searched))
            })
            .map(|(row, _)| row)
            .collect()
    } else {
        // proj.db names are compared with COLLATE NOCASE, which folds ASCII letters only, and the SQL LIMIT applies before the rows of one object are merged
        table_rows
            .rows_of_name_length(searched.len())
            .filter(|&row| in_where_clause(row) && row.name.eq_ignore_ascii_case(searched))
            .take(search.limit.unwrap_or(usize::MAX))
            .collect()
    };
    let mut seen = HashSet::new();
    let mut first_is_deprecated = None;
    let mut found: Vec<&'static NameRow> = Vec::new();
    for row in selected {
        if !seen.insert((row.code_space, row.code)) {
            continue;
        }
        let first_deprecated = *first_is_deprecated.get_or_insert(row.deprecated);
        // a deprecated row after a current one ends the search
        if row.deprecated && !found.is_empty() && !first_deprecated {
            break;
        }
        found.push(row);
        if search.limit == Some(found.len()) {
            break;
        }
    }

    let same_type = found
        .windows(2)
        .all(|pair| pair[0].object_type == pair[1].object_type);
    if !search.approximate && same_type {
        let exact = |name: &str| is_equivalent_name_without_bigger_differences(name, searched_name);
        let count_exact = found.iter().filter(|row| exact(row.official_name)).count();
        let count_exact_on_alias = found
            .iter()
            .filter(|row| !exact(row.official_name) && exact(row.name))
            .count();
        if count_exact + count_exact_on_alias >= 1 {
            let bigger_differences_allowed = count_exact == 0;
            let equivalent = |name: &str| {
                if bigger_differences_allowed {
                    is_equivalent_name(name, searched_name)
                } else {
                    is_equivalent_name_without_bigger_differences(name, searched_name)
                }
            };
            found.retain(|row| {
                equivalent(row.official_name) || (count_exact == 0 && equivalent(row.name))
            });
        }
    }

    // sorted by name length in bytes, then by authority and code as text
    found.sort_by(|row, other| {
        row.official_name
            .len()
            .cmp(&other.official_name.len())
            .then_with(|| row.code_space.cmp(other.code_space))
            .then_with(|| row.code.cmp(other.code))
    });
    found
}

pub(in crate::iso19111) fn registered_ensemble_code_named(name: &str) -> Option<u32> {
    // buildDatumEnsemble looks an ensemble without members up by name
    let search = NameSearch {
        authority: OperationAuthority::Any,
        approximate: true,
        limit: Some(1),
    };
    objects_named(NameTable::DatumEnsemble, name, search)
        .first()
        .map(|found| found.epsg_code())
}

pub(crate) fn first_epsg_geographic_crs_named(
    crs: &GeographicCrs,
    geodetic_type: GeodeticCrsType,
) -> Option<GeographicCrs> {
    // the createObjectsFromName lookup of CRS::promoteTo3D and GeographicCRS::demoteTo2D, which keep only its first result
    let [identifier] = crs.identifiers.as_slice() else {
        return None;
    };
    if !identifier.code_space.eq_ignore_ascii_case(EPSG) {
        return None;
    }
    let table = match geodetic_type {
        GeodeticCrsType::Geographic2D => NameTable::Geographic2dCrs,
        GeodeticCrsType::Geographic3D => NameTable::Geographic3dCrs,
        GeodeticCrsType::Geocentric | GeodeticCrsType::Other => return None,
    };
    let first = objects_named(table, &crs.name, EPSG_NAME_SEARCH)
        .into_iter()
        .next()?;
    match create_coordinate_reference_system_of(CrsCode::Epsg(first.epsg_code())) {
        Ok(Crs::Geographic(geographic)) => Some(geographic),
        _ => None,
    }
}

fn identify_projected(
    this: &ProjectedCrs,
    authority: OperationAuthority,
) -> Result<Vec<(ProjectedCrs, u8)>, Error> {
    // ProjectedCRS::identify
    let this_name = this.name.as_str();
    let base = &*this.base_crs;
    let this_datum = base.datum().as_reference_frame();
    let starts_with_unknown = this_datum
        .name
        .get(..7)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("unknown"));
    let significant_name_for_datum = !starts_with_unknown && this_datum.name != "unnamed";
    let ellipsoid = base.datum().ellipsoid();
    let base_results = match base {
        GeodeticBaseCrs::Geographic(base)
            if base.coordinate_system.axis_order() == AxisOrder::LongEastLatNorth =>
        {
            let unit = &base.coordinate_system.axes[0].unit;
            let latitude_first = geographic_crs_with_coordinate_system(
                base,
                EllipsoidalCs::latitude_longitude(unit),
            );
            identify_geodetic(GeodeticCrsView::Geographic(&latitude_first), authority)?
        }
        base => identify_geodetic(GeodeticCrsView::from(base), authority)?,
    };

    let confidence_for_name = |crs_name: &str| {
        if crs_name == this_name {
            100
        } else if is_equivalent_name(crs_name, this_name) {
            90
        } else {
            70
        }
    };
    if let [(base_found, base_confidence)] = base_results.as_slice() {
        let utm = utm_zone(&this.conversion).filter(|_| {
            *base_confidence >= 70 && is_easting_northing_in_metres(&this.coordinate_system)
        });
        if let Some(UtmZone { zone, north }) = utm {
            if let Some(found) = utm_crs(base_found.view(), zone, north)? {
                let confidence = confidence_for_name(&found.name);
                // ProjectedCRS::identify builds the UTM CRS on this conversion and coordinate system
                let crs = ProjectedCrs {
                    name: found.name,
                    identifiers: vec![Identifier::new(EPSG, &found.code.to_string())],
                    remarks: String::new(),
                    domains: Vec::new(),
                    deprecated: false,
                    base_crs: Box::new(GeodeticBaseCrs::Geographic(found.base_crs)),
                    conversion: identified(this.conversion.clone()),
                    coordinate_system: this.coordinate_system.clone(),
                    coordinate_system_is_implicit: false,
                    wkt1_compound_form: None,
                };
                return Ok(vec![(crs, confidence)]);
            }
        }
    }

    let datum_is_unknown =
        |crs: &ProjectedCrs| crs.base_crs.datum().as_reference_frame().name == "unknown";
    let add_crs = |results: &mut Vec<(ProjectedCrs, u8)>,
                   crs: ProjectedCrs,
                   equivalent_name: bool,
                   has_non_matching_id: bool| {
        // the addCRS lambda of ProjectedCRS::identify
        let conversions_equivalent = this.conversion.is_equivalent_to(
            &crs.conversion,
            ellipsoid,
            crs.base_crs.datum().ellipsoid(),
        );
        let implicit_unit_matches = this.coordinate_system_is_implicit
            && this.coordinate_system.axes[0]
                .unit
                .is_equivalent_to(&crs.coordinate_system.axes[0].unit);
        let equivalent = this.is_equivalent_to(&crs, Criterion::EquivalentExceptAxisOrderGeogcrs)
            || (implicit_unit_matches
                && this
                    .base_crs
                    .is_equivalent_to(&crs.base_crs, Criterion::EquivalentExceptAxisOrderGeogcrs)
                && conversions_equivalent);
        let confidence = if equivalent && datum_is_unknown(this) == datum_is_unknown(&crs) {
            if crs.name == this_name {
                results.clear();
                if has_non_matching_id { 70 } else { 100 }
            } else if equivalent_name {
                90
            } else {
                70
            }
        } else if ellipsoid.is_equivalent_to(crs.base_crs.datum().ellipsoid())
            && conversions_equivalent
        {
            if !implicit_unit_matches
                && !this
                    .coordinate_system
                    .is_equivalent_to(&crs.coordinate_system)
            {
                50
            } else if !significant_name_for_datum
                || this_datum.is_equivalent_to(&crs.base_crs.datum().as_reference_frame())
            {
                70
            } else {
                60
            }
        } else {
            25
        };
        results.push((crs, confidence));
        confidence
    };

    let insignificant_name = is_insignificant_name(this_name);
    let mut found_equivalent_name = false;
    let mut has_non_matching_id = false;
    let mut results = Vec::new();
    if has_code_of_authority(&this.identifiers, authority) {
        for identifier in codes_of_authority(&this.identifiers, authority) {
            let found =
                crs_code(&identifier.code_space, &identifier.code).and_then(create_projected_crs);
            let Some(crs) = skipping_unbuildable(found)? else {
                continue;
            };
            let matched = this.is_equivalent_to(&crs, Criterion::EquivalentExceptAxisOrderGeogcrs);
            results.push((crs, if matched { 100 } else { 25 }));
            if matched {
                return Ok(results);
            }
        }
        has_non_matching_id = true;
    } else if !insignificant_name {
        let semi_major_axis = ellipsoid.semi_major_axis.si_value();
        for approximate in [false, true] {
            let search = NameSearch {
                authority,
                approximate,
                limit: None,
            };
            for row in objects_named(NameTable::ProjectedCrs, this_name, search) {
                let crs = create_projected_crs(crs_code(row.code_space, row.code)?)?;
                let equivalent_name = is_equivalent_name(this_name, row.name);
                found_equivalent_name |= equivalent_name;
                let candidate_semi_major_axis =
                    crs.base_crs.datum().ellipsoid().semi_major_axis.si_value();
                let close_ellipsoid =
                    (semi_major_axis - candidate_semi_major_axis).abs() <= 1e-4 * semi_major_axis;
                if close_ellipsoid && add_crs(&mut results, crs, equivalent_name, false) == 100 {
                    return Ok(results);
                }
            }
            if !results.is_empty() {
                break;
            }
        }
    }

    sort_by_confidence_and_name(&mut results, this_name, |crs| &crs.name);
    let best_below_50 = results
        .first()
        .is_none_or(|(_, confidence)| *confidence < 50);
    if !found_equivalent_name && best_below_50 {
        let already_known: HashSet<(String, String)> = results
            .iter()
            .filter_map(|(crs, _)| first_identifier_key(&crs.identifiers))
            .collect();
        for crs in projected_crs_from_existing(this, authority)? {
            let known = first_identifier_key(&crs.identifiers)
                .is_some_and(|key| already_known.contains(&key));
            if known {
                continue;
            }
            add_crs(&mut results, crs, insignificant_name, has_non_matching_id);
        }
        sort_by_confidence_and_name(&mut results, this_name, |crs| &crs.name);
    }

    keep_highest_confidence(&mut results);
    Ok(results)
}

fn is_easting_northing_in_metres(coordinate_system: &CartesianCs) -> bool {
    // CartesianCS::createEastingNorthing(METRE) compared under EQUIVALENT
    let metre = UnitOfMeasure::metre();
    coordinate_system.axes.len() == 2
        && coordinate_system
            .axes
            .iter()
            .zip([AxisDirection::East, AxisDirection::North])
            .all(|(axis, direction)| {
                axis.direction == direction && axis.unit.is_equivalent_to(&metre)
            })
}

struct UtmCrs {
    code: u32,
    name: String,
    base_crs: GeographicCrs,
}

fn utm_crs(base: GeodeticCrsView<'_>, zone: i32, north: bool) -> Result<Option<UtmCrs>, Error> {
    // the UTM shortcut of ProjectedCRS::identify on WGS 84, NAD27 and NAD83
    let zone = u32::try_from(zone).expect("Conversion::isUTM finds zones 1 to 60");
    let hemisphere = if north { 'N' } else { 'S' };
    let equivalent_base = |code: CrsCode<'_>| -> Result<Option<GeographicCrs>, Error> {
        let RegisteredGeodeticCrs::Geographic(crs) = create_geodetic_crs(code)? else {
            return Err(not_of_kind("geographic CRS", code));
        };
        let equivalent =
            base.is_equivalent_to(GeodeticCrsView::Geographic(&crs), Criterion::Equivalent);
        Ok(equivalent.then_some(crs))
    };
    if let Some(base_crs) = equivalent_base(WGS_84)? {
        let first_code = if north { 32600 } else { 32700 };
        return Ok(Some(UtmCrs {
            code: first_code + zone,
            name: format!("WGS 84 / UTM zone {zone}{hemisphere}"),
            base_crs,
        }));
    }
    let nad27 = if matches!(zone, 1..=22 | 59 | 60) && north {
        equivalent_base(NAD27)?
    } else {
        None
    };
    if let Some(base_crs) = nad27 {
        let code = if zone >= 59 {
            3370 + zone - 59
        } else {
            26700 + zone
        };
        return Ok(Some(UtmCrs {
            code,
            name: format!("NAD27 / UTM zone {zone}{hemisphere}"),
            base_crs,
        }));
    }
    let nad83 = if matches!(zone, 1..=23 | 59 | 60) && north {
        equivalent_base(NAD83)?
    } else {
        None
    };
    if let Some(base_crs) = nad83 {
        let code = if zone >= 59 {
            3372 + zone - 59
        } else {
            26900 + zone
        };
        return Ok(Some(UtmCrs {
            code,
            name: format!("NAD83 / UTM zone {zone}{hemisphere}"),
            base_crs,
        }));
    }
    Ok(None)
}

fn sort_by_confidence_and_name<T>(
    results: &mut [(T, u8)],
    this_name: &str,
    name_of: impl Fn(&T) -> &str,
) {
    // the lambdaSort of ProjectedCRS::identify, VerticalCRS::identify and CompoundCRS::identify
    results.sort_by(|(crs, confidence), (other_crs, other_confidence)| {
        let (name, other_name) = (name_of(crs), name_of(other_crs));
        other_confidence
            .cmp(confidence)
            .then_with(|| (name != this_name).cmp(&(other_name != this_name)))
            .then_with(|| name.cmp(other_name))
    });
}

fn keep_highest_confidence<T>(results: &mut Vec<(T, u8)>) {
    if results.len() >= 2 {
        let highest_confidence = results[0].1;
        let kept = results
            .iter()
            .take_while(|(_, confidence)| *confidence == highest_confidence)
            .count();
        results.truncate(kept);
    }
}

struct ParameterCondition {
    index: usize,
    code: i32,
    value: f64,
}

fn registered_semi_major_axis(geodetic_crs_code: CrsCode<'_>) -> Option<f64> {
    // the ellipsoid joined through the geodetic CRS and its datum, in the ellipsoid's own unit
    let datum = geodetic_crs_datum(geodetic_crs_code)?;
    match datum_ellipsoid_code(datum.datum_code_space, &datum.datum_code)? {
        ObjectCode::Epsg(code) => Some(registry::ellipsoid(code)?.semi_major_axis),
        code => Some(registry::authority_ellipsoid(code)?.semi_major_axis),
    }
}

struct ProjectedCrsRow {
    code: CrsCode<'static>,
    name: &'static str,
    base_crs_code: CrsCode<'static>,
    method_code: ObjectCode<'static>,
    parameters: &'static [registry::ParameterValue<'static>],
}

fn current_projected_crs_rows() -> &'static [ProjectedCrsRow] {
    // proj.db's projected_crs rows with deprecated = 0 joined to conversion_table, in the primary key order of its scan
    static ROWS: OnceLock<Vec<ProjectedCrsRow>> = OnceLock::new();
    ROWS.get_or_init(|| {
        let epsg_rows = registry::crs_definitions().iter().filter_map(|definition| {
            let CrsDefinitionKind::Projected {
                base_crs_code,
                conversion_code,
                ..
            } = definition.kind
            else {
                return None;
            };
            let metadata = registry::metadata(definition.code)
                .expect("every registry CRS definition has a name");
            if metadata.deprecated {
                return None;
            }
            let conversion = registry::conversion(conversion_code)
                .expect("the registry holds the conversion of every projected CRS");
            Some(ProjectedCrsRow {
                code: CrsCode::Epsg(definition.code),
                name: metadata.name,
                base_crs_code: CrsCode::Epsg(base_crs_code),
                method_code: ObjectCode::Epsg(conversion.method.code),
                parameters: &conversion.parameters,
            })
        });
        let other_rows = registry::authority_crs_definitions()
            .iter()
            .filter_map(|definition| {
                let AuthorityCrsKind::Projected {
                    base_crs_code,
                    conversion_code,
                    ..
                } = definition.kind
                else {
                    return None;
                };
                if definition.deprecated {
                    return None;
                }
                let (method_code, parameters) = match conversion_code {
                    ObjectCode::Epsg(code) => {
                        let conversion = registry::conversion(code)
                            .expect("the registry holds the conversion of every projected CRS");
                        (
                            ObjectCode::Epsg(conversion.method.code),
                            &conversion.parameters,
                        )
                    }
                    code => {
                        let conversion = registry::authority_conversion(code)
                            .expect("the registry holds the conversion of every projected CRS");
                        (conversion.method.code, &conversion.parameters)
                    }
                };
                Some(ProjectedCrsRow {
                    code: CrsCode::Authority(definition.code),
                    name: definition.name,
                    base_crs_code,
                    method_code,
                    parameters,
                })
            });
        let mut rows: Vec<ProjectedCrsRow> = epsg_rows.chain(other_rows).collect();
        rows.sort_by_key(|row| sqlite_code_order(row.code.authority(), row.code.code_text()));
        rows
    })
}

// createProjectedCRSFromExisting builds every match only up to this many
const MAX_UNNAMED_MATCHES: usize = 200;

fn projected_crs_from_existing(
    crs: &ProjectedCrs,
    authority: OperationAuthority,
) -> Result<Vec<ProjectedCrs>, Error> {
    // AuthorityFactory::createProjectedCRSFromExisting
    let conversion = &crs.conversion;
    let method_code = method_epsg_code(&conversion.method);
    if method_code == 0 {
        return Ok(Vec::new());
    }
    let base = &*crs.base_crs;
    let mut candidate_bases: HashSet<(String, String)> =
        identify_geodetic(GeodeticCrsView::from(base), authority)?
            .iter()
            .filter_map(|(candidate, _)| first_identifier_key(candidate.view().identifiers()))
            .collect();
    let axes = base.axes();
    let other_order = match base {
        GeodeticBaseCrs::Geographic(geographic) => {
            match geographic.coordinate_system.axis_order() {
                AxisOrder::LongEastLatNorth => {
                    Some(EllipsoidalCs::latitude_longitude(&axes[0].unit))
                }
                AxisOrder::LatNorthLongEast => {
                    Some(EllipsoidalCs::longitude_latitude(&axes[0].unit))
                }
                _ => None,
            }
            .map(|coordinate_system| (geographic, coordinate_system))
        }
        GeodeticBaseCrs::Geodetic(_) => None,
    };
    if let Some((geographic, coordinate_system)) = other_order {
        let other_order_crs = geographic_crs_with_coordinate_system(geographic, coordinate_system);
        candidate_bases.extend(
            identify_geodetic(GeodeticCrsView::Geographic(&other_order_crs), authority)?
                .iter()
                .filter_map(|(candidate, _)| first_identifier_key(candidate.view().identifiers())),
        );
    }

    let semi_major_axis = base.datum().ellipsoid().semi_major_axis.value;
    let base_unit = &axes[0].unit;
    let degree = UnitOfMeasure::degree();
    let mut conditions = Vec::new();
    let mut first_parallel = None;
    let mut second_parallel = None;
    for (index, parameter_value) in conversion.parameter_values.iter().enumerate() {
        let code = parameter_value.parameter.epsg_code();
        let ParameterValue::Measure(measure) = &parameter_value.value else {
            break;
        };
        if code <= 0 {
            break;
        }
        // UnitOfMeasure::operator== compares names
        if !(measure.unit.has_same_name(&degree) && base_unit.has_same_name(&measure.unit)) {
            continue;
        }
        let parallel = Some((index, measure.value));
        match code {
            PARAMETER_LATITUDE_1ST_STD_PARALLEL
                if method_code == METHOD_LAMBERT_CONIC_CONFORMAL_2SP =>
            {
                first_parallel = parallel;
            }
            PARAMETER_LATITUDE_2ND_STD_PARALLEL
                if method_code == METHOD_LAMBERT_CONIC_CONFORMAL_2SP =>
            {
                second_parallel = parallel;
            }
            _ => conditions.push(ParameterCondition {
                index,
                code,
                value: measure.value,
            }),
        }
    }

    let registry_authority = RegistryAuthority::from(authority);
    let mut rows = Vec::new();
    for row in current_projected_crs_rows() {
        let base_key = (
            row.base_crs_code.authority().to_string(),
            row.base_crs_code.code_text(),
        );
        let same_method = matches!(
            row.method_code,
            ObjectCode::Epsg(code) if i64::from(code) == i64::from(method_code)
        );
        if !registry_authority.issues(row.code.authority())
            || (!candidate_bases.is_empty() && !candidate_bases.contains(&base_key))
            || !same_method
        {
            continue;
        }
        let close_ellipsoid = registered_semi_major_axis(row.base_crs_code)
            .is_some_and(|stored| (stored - semi_major_axis).abs() <= 1e-4 * stored);
        if !close_ellipsoid {
            continue;
        }
        let parameter_matches = |index: usize, code: i32, value: f64| {
            row.parameters.get(index).is_some_and(|parameter| {
                // SQL BETWEEN value - 1 AND value + 1, wide since some EPSG angles are in sexagesimal DMS
                let within_one = parameter.value >= value - 1.0 && parameter.value <= value + 1.0;
                i64::from(parameter.code) == i64::from(code) && within_one
            })
        };
        let conditions_match = conditions
            .iter()
            .all(|condition| parameter_matches(condition.index, condition.code, condition.value));
        // LCC 2SP's standard parallels may come in either order
        let parallels_match = match (first_parallel, second_parallel) {
            (Some((first_index, first_value)), Some((second_index, second_value))) => {
                let as_given = parameter_matches(
                    first_index,
                    PARAMETER_LATITUDE_1ST_STD_PARALLEL,
                    first_value,
                ) && parameter_matches(
                    second_index,
                    PARAMETER_LATITUDE_2ND_STD_PARALLEL,
                    second_value,
                );
                let swapped = parameter_matches(
                    first_index,
                    PARAMETER_LATITUDE_1ST_STD_PARALLEL,
                    second_value,
                ) && parameter_matches(
                    second_index,
                    PARAMETER_LATITUDE_2ND_STD_PARALLEL,
                    first_value,
                );
                as_given || swapped
            }
            _ => true,
        };
        if conditions_match && parallels_match {
            rows.push(row);
        }
    }

    let named: Vec<CrsCode<'static>> = rows
        .iter()
        .filter(|row| is_equivalent_name(&crs.name, row.name))
        .map(|row| row.code)
        .collect();
    if !named.is_empty() {
        return named.into_iter().map(create_projected_crs).collect();
    }

    let patterns = TextDefinitionPatterns::new(crs);
    let text_defined: Vec<CrsCode<'static>> = current_text_defined_projected_crs_rows()
        .iter()
        .filter(|row| {
            let base_key = (
                row.base_crs_code.authority().to_string(),
                row.base_crs_code.code_text(),
            );
            registry_authority.issues(row.code.authority())
                && (candidate_bases.is_empty() || candidate_bases.contains(&base_key))
                && patterns.match_text(row.text)
        })
        .map(|row| row.code)
        .collect();
    let mut codes = Vec::new();
    if rows.len() <= MAX_UNNAMED_MATCHES {
        codes.extend(rows.iter().map(|row| row.code));
    }
    if text_defined.len() <= MAX_UNNAMED_MATCHES {
        codes.extend(text_defined);
    }
    codes.into_iter().map(create_projected_crs).collect()
}

struct TextDefinedProjectedCrsRow {
    code: CrsCode<'static>,
    base_crs_code: CrsCode<'static>,
    text: &'static str,
}

fn current_text_defined_projected_crs_rows() -> &'static [TextDefinedProjectedCrsRow] {
    // proj.db's projected_crs rows with deprecated = 0 and a text_definition, which have no conversion_auth_name, in the primary key order of its scan
    static ROWS: OnceLock<Vec<TextDefinedProjectedCrsRow>> = OnceLock::new();
    ROWS.get_or_init(|| {
        let mut rows: Vec<TextDefinedProjectedCrsRow> = registry::authority_crs_definitions()
            .iter()
            .filter_map(|definition| {
                let AuthorityCrsKind::ProjectedWkt {
                    text,
                    base_crs_code,
                } = definition.kind
                else {
                    return None;
                };
                (!definition.deprecated).then_some(TextDefinedProjectedCrsRow {
                    code: CrsCode::Authority(definition.code),
                    base_crs_code,
                    text,
                })
            })
            .collect();
        rows.sort_by_key(|row| sqlite_code_order(row.code.authority(), row.code.code_text()));
        rows
    })
}

fn escaped_for_like(text: &str) -> String {
    // the escapeLikeStr lambda of createProjectedCRSFromExisting
    text.replace('\\', "\\\\")
        .replace('_', "\\_")
        .replace('%', "\\%")
}

struct LikePattern {
    pattern: String,
    backslash_escapes: bool,
}

impl LikePattern {
    fn escaped(pattern: String) -> Self {
        Self {
            pattern,
            backslash_escapes: true,
        }
    }

    fn unescaped(pattern: String) -> Self {
        Self {
            pattern,
            backslash_escapes: false,
        }
    }

    fn matches(&self, text: &str) -> bool {
        // sqlite's LIKE: % matches any run of characters, _ any one, and ASCII letters match either case
        enum Token {
            AnyRun,
            AnyOne,
            Literal(char),
        }
        let mut tokens = Vec::new();
        let mut characters = self.pattern.chars();
        while let Some(character) = characters.next() {
            tokens.push(match character {
                '\\' if self.backslash_escapes => Token::Literal(
                    characters
                        .next()
                        .expect("escaped_for_like follows every backslash with a character"),
                ),
                '%' => Token::AnyRun,
                '_' => Token::AnyOne,
                literal => Token::Literal(literal),
            });
        }
        let text: Vec<char> = text.chars().collect();
        let (mut text_index, mut token_index) = (0, 0);
        let mut last_run: Option<(usize, usize)> = None;
        while text_index < text.len() {
            match tokens.get(token_index) {
                Some(Token::AnyRun) => {
                    last_run = Some((token_index, text_index));
                    token_index += 1;
                    continue;
                }
                Some(Token::AnyOne) => {
                    text_index += 1;
                    token_index += 1;
                    continue;
                }
                Some(Token::Literal(literal))
                    if literal.eq_ignore_ascii_case(&text[text_index]) =>
                {
                    text_index += 1;
                    token_index += 1;
                    continue;
                }
                _ => {}
            }
            let Some((run_token_index, run_text_index)) = last_run else {
                return false;
            };
            token_index = run_token_index + 1;
            text_index = run_text_index + 1;
            last_run = Some((run_token_index, text_index));
        }
        tokens[token_index..]
            .iter()
            .all(|token| matches!(token, Token::AnyRun))
    }
}

struct TextDefinitionPatterns {
    wkt2: LikePattern,
    // text_definition LIKE '%proj=<name>%' AND one of the ellipsoid patterns
    proj_string: Option<(LikePattern, Vec<LikePattern>)>,
    wkt1_gdal: Option<LikePattern>,
    wkt1_esri: Option<LikePattern>,
}

impl TextDefinitionPatterns {
    fn new(crs: &ProjectedCrs) -> Self {
        // the text_definition LIKE patterns of the second query of createProjectedCRSFromExisting
        let conversion = &crs.conversion;
        let method = &conversion.method;
        let ellipsoid = crs.base_crs.datum().ellipsoid();
        let semi_major_axis = proj_to_string(ellipsoid.semi_major_axis.si_value(), 10);
        let after_semi_major_axis = |method_name: &str| {
            LikePattern::escaped(format!(
                "%,{semi_major_axis}%{}%",
                escaped_for_like(method_name)
            ))
        };
        let proj_string = mapping_for_method(method)
            .and_then(|mapping| mapping.proj_name_main)
            .map(|proj_name| {
                let mut ellipsoid_patterns =
                    vec![LikePattern::unescaped(format!("%={semi_major_axis}%"))];
                // Ellipsoid::lookForProjWellKnownEllps
                let known = proj_well_known_ellipsoid(
                    ellipsoid.semi_major_axis.si_value(),
                    ellipsoid.compute_semi_minor_axis().si_value(),
                    ellipsoid.computed_inverse_flattening(),
                );
                if let Some(known) = known {
                    ellipsoid_patterns
                        .push(LikePattern::unescaped(format!("%={}%", known.proj_name)));
                }
                (
                    LikePattern::unescaped(format!("%proj={proj_name}%")),
                    ellipsoid_patterns,
                )
            });
        // Conversion::getWKT1GDALMethodName
        let wkt1_gdal_name =
            if method_epsg_code(method) == METHOD_POPULAR_VISUALISATION_PSEUDO_MERCATOR {
                Some("Mercator_1SP")
            } else {
                mapping_for_method(method).and_then(|mapping| mapping.wkt1_name)
            };
        let esri_name = esri_method_name_and_params(
            conversion,
            &method.name,
            method_epsg_code(method),
            &crs.name,
        )
        .map(|(esri_name, _)| esri_name);
        let wkt1_esri = esri_name.map(|esri_name| {
            let mut pattern = format!("%,{semi_major_axis}%{}%", escaped_for_like(esri_name));
            let measure_by_code = |code: i32| parameter_measure(&conversion.parameter_values, code);
            let measure_by_name = |name: &str| match parameter_value_by_name_or_code(
                &conversion.parameter_values,
                name,
                0,
            ) {
                Some(ParameterValue::Measure(measure)) => Some(measure),
                _ => None,
            };
            let false_easting = measure_by_code(PARAMETER_FALSE_EASTING)
                .or_else(|| measure_by_code(PARAMETER_EASTING_FALSE_ORIGIN));
            if let Some(false_easting) = false_easting {
                let linear_unit = &crs.coordinate_system.axes[0].unit;
                pattern += &format!(
                    "PARAMETER[\"False\\_Easting\",{}%",
                    proj_to_string(false_easting.convert_to_unit(linear_unit), 10)
                );
            }
            let latitude = measure_by_name("Latitude of natural origin")
                .or_else(|| measure_by_name("Latitude of false origin"));
            if let Some(latitude) = latitude {
                let angular_unit = &crs.base_crs.axes()[0].unit;
                pattern += &format!(
                    "PARAMETER[\"Latitude\\_Of\\_Origin\",{}%",
                    proj_to_string(latitude.convert_to_unit(angular_unit), 10)
                );
            }
            LikePattern::escaped(pattern)
        });
        Self {
            wkt2: after_semi_major_axis(&method.name),
            proj_string,
            wkt1_gdal: wkt1_gdal_name.map(after_semi_major_axis),
            wkt1_esri,
        }
    }

    fn match_text(&self, text: &str) -> bool {
        let proj_string_matches =
            self.proj_string
                .as_ref()
                .is_some_and(|(proj_name, ellipsoid_patterns)| {
                    proj_name.matches(text)
                        && ellipsoid_patterns
                            .iter()
                            .any(|pattern| pattern.matches(text))
                });
        self.wkt2.matches(text)
            || proj_string_matches
            || self
                .wkt1_gdal
                .as_ref()
                .is_some_and(|pattern| pattern.matches(text))
            || self
                .wkt1_esri
                .as_ref()
                .is_some_and(|pattern| pattern.matches(text))
    }
}

fn identify_vertical(
    this: &VerticalCrs,
    authority: OperationAuthority,
) -> Result<Vec<(VerticalCrs, u8)>, Error> {
    // VerticalCRS::identify
    let this_name = this.name.as_str();
    let mut results = Vec::new();
    if has_code_of_authority(&this.identifiers, authority) {
        for identifier in codes_of_authority(&this.identifiers, authority) {
            let found =
                crs_code(&identifier.code_space, &identifier.code).and_then(create_vertical_crs);
            let Some(crs) = skipping_unbuildable(found)? else {
                continue;
            };
            let confidence = if this.is_equivalent_to(&crs) { 100 } else { 25 };
            return Ok(vec![(crs, confidence)]);
        }
    } else if !is_insignificant_name(this_name) {
        for approximate in [false, true] {
            let search = NameSearch {
                authority,
                approximate,
                limit: None,
            };
            for row in objects_named(NameTable::VerticalCrs, this_name, search) {
                let crs = create_vertical_crs(crs_code(row.code_space, row.code)?)?;
                if !this.is_equivalent_to(&crs) {
                    results.push((crs, 25));
                    continue;
                }
                if crs.name == this_name {
                    return Ok(vec![(crs, 100)]);
                }
                results.push((crs, 90));
            }
            if !results.is_empty() {
                break;
            }
        }
    }
    sort_by_confidence_and_name(&mut results, this_name, |crs| &crs.name);
    keep_highest_confidence(&mut results);
    Ok(results)
}

fn identify_compound(
    this: &CompoundCrs,
    authority: OperationAuthority,
) -> Result<Vec<(CompoundCrs, u8)>, Error> {
    // CompoundCRS::identify
    let this_name = this.name.as_str();
    let implicit_coordinate_system = match &this.components[0] {
        Crs::Geographic(crs) => crs.coordinate_system_is_implicit,
        Crs::Projected(crs) => {
            crs.coordinate_system_is_implicit || crs.base_crs.coordinate_system_is_implicit()
        }
        _ => false,
    };
    let crs_criterion = if implicit_coordinate_system {
        Criterion::EquivalentExceptAxisOrderGeogcrs
    } else {
        Criterion::Equivalent
    };
    let insignificant_name = is_insignificant_name(this_name);
    let mut found_equivalent_name = false;
    let mut results = Vec::new();
    if has_code_of_authority(&this.identifiers, authority) {
        for identifier in codes_of_authority(&this.identifiers, authority) {
            let found =
                crs_code(&identifier.code_space, &identifier.code).and_then(create_compound_crs);
            let Some(crs) = skipping_unbuildable(found)? else {
                continue;
            };
            let confidence = if this.is_equivalent_to(&crs, crs_criterion) {
                100
            } else {
                25
            };
            return Ok(vec![(crs, confidence)]);
        }
    } else if !insignificant_name {
        for approximate in [false, true] {
            let search = NameSearch {
                authority,
                approximate,
                limit: None,
            };
            for row in objects_named(NameTable::CompoundCrs, this_name, search) {
                let crs = create_compound_crs(crs_code(row.code_space, row.code)?)?;
                let equivalent_name = is_equivalent_name(this_name, &crs.name);
                found_equivalent_name |= equivalent_name;
                if !this.is_equivalent_to(&crs, crs_criterion) {
                    results.push((crs, 25));
                    continue;
                }
                if crs.name == this_name {
                    return Ok(vec![(crs, 100)]);
                }
                results.push((crs, if equivalent_name { 90 } else { 70 }));
            }
            if !results.is_empty() {
                break;
            }
        }
    }
    sort_by_confidence_and_name(&mut results, this_name, |crs| &crs.name);

    let best_below_50 = results
        .first()
        .is_none_or(|(_, confidence)| *confidence < 50);
    let components_searched =
        this.identifiers.is_empty() && !found_equivalent_name && best_below_50;
    // createCompoundCRSFromExisting and the search by components below need exactly two components
    let ([horizontal, vertical], true) = (this.components.as_slice(), components_searched) else {
        keep_highest_confidence(&mut results);
        return Ok(results);
    };
    let horizontal_candidates = horizontal.identify_in(authority)?;
    let vertical_candidates = vertical.identify_in(authority)?;
    let already_known: HashSet<(String, String)> = results
        .iter()
        .filter_map(|(crs, _)| first_identifier_key(&crs.identifiers))
        .collect();
    let candidates =
        compound_crs_from_existing(&horizontal_candidates, &vertical_candidates, authority)?;
    for crs in candidates {
        let known =
            first_identifier_key(&crs.identifiers).is_some_and(|key| already_known.contains(&key));
        if known {
            continue;
        }
        let confidence = match (
            this.is_equivalent_to(&crs, crs_criterion),
            insignificant_name,
        ) {
            (true, true) => 90,
            (true, false) => 70,
            (false, _) => 25,
        };
        results.push((crs, confidence));
    }
    sort_by_confidence_and_name(&mut results, this_name, |crs| &crs.name);
    if let [(crs, confidence)] = results.as_mut_slice() {
        if *confidence == 90 && crs.name == this_name {
            *confidence = 100;
        }
    }

    // CompoundCRS::identify identifies the components again here, with the same results
    if results.is_empty() {
        results.extend(compound_of_identified_components(
            this_name,
            &horizontal_candidates,
            &vertical_candidates,
        )?);
    }
    keep_highest_confidence(&mut results);
    Ok(results)
}

struct CompoundCrsRow {
    code: CrsCode<'static>,
    horizontal_crs_code: CrsCode<'static>,
    vertical_crs_code: CrsCode<'static>,
}

fn current_compound_crs_rows() -> &'static [CompoundCrsRow] {
    // proj.db's compound_crs rows with deprecated = 0, in primary key order
    static ROWS: OnceLock<Vec<CompoundCrsRow>> = OnceLock::new();
    ROWS.get_or_init(|| {
        let epsg_rows = registry::crs_definitions().iter().filter_map(|definition| {
            let CrsDefinitionKind::Compound {
                horizontal_crs_code,
                vertical_crs_code,
            } = definition.kind
            else {
                return None;
            };
            registry::is_current_crs(definition.code).then_some(CompoundCrsRow {
                code: CrsCode::Epsg(definition.code),
                horizontal_crs_code: CrsCode::Epsg(horizontal_crs_code),
                vertical_crs_code: CrsCode::Epsg(vertical_crs_code),
            })
        });
        let other_rows = registry::authority_crs_definitions()
            .iter()
            .filter_map(|definition| {
                let AuthorityCrsKind::Compound {
                    horizontal_crs_code,
                    vertical_crs_code,
                } = definition.kind
                else {
                    return None;
                };
                (!definition.deprecated).then_some(CompoundCrsRow {
                    code: CrsCode::Authority(definition.code),
                    horizontal_crs_code,
                    vertical_crs_code,
                })
            });
        // proj.db 9.9.0 has no deprecated PROJ compound CRS
        let proj_rows = registry::proj_compound_crs_definitions()
            .iter()
            .map(|definition| CompoundCrsRow {
                code: CrsCode::Proj(definition.code),
                horizontal_crs_code: CrsCode::Epsg(definition.horizontal_crs_code),
                vertical_crs_code: CrsCode::Epsg(definition.vertical_crs_code),
            });
        let mut rows: Vec<CompoundCrsRow> = epsg_rows.chain(other_rows).chain(proj_rows).collect();
        rows.sort_by_key(|row| sqlite_code_order(row.code.authority(), row.code.code_text()));
        rows
    })
}

fn compound_crs_from_existing(
    horizontal_candidates: &[IdentifiedCrs],
    vertical_candidates: &[IdentifiedCrs],
    authority: OperationAuthority,
) -> Result<Vec<CompoundCrs>, Error> {
    // AuthorityFactory::createCompoundCRSFromExisting, whose query scans proj.db's compound_crs table in primary key order
    if horizontal_candidates.is_empty() && vertical_candidates.is_empty() {
        return Ok(Vec::new());
    }
    let candidate_keys = |candidates: &[IdentifiedCrs]| -> HashSet<(String, String)> {
        candidates
            .iter()
            .filter_map(|candidate| {
                // buildSqlLookForAuthNameCode looks a BoundCRS up by its base CRS
                let identifiers = match &candidate.crs {
                    Crs::Bound(bound) => bound.source_crs.identifiers(),
                    other => other.identifiers(),
                };
                first_identifier_key(identifiers)
            })
            .collect()
    };
    let horizontal_keys = candidate_keys(horizontal_candidates);
    let vertical_keys = candidate_keys(vertical_candidates);
    let held_by = |keys: &HashSet<(String, String)>, code: CrsCode<'_>| {
        keys.contains(&(code.authority().to_string(), code.code_text()))
    };
    let registry_authority = RegistryAuthority::from(authority);
    current_compound_crs_rows()
        .iter()
        .filter(|row| {
            registry_authority.issues(row.code.authority())
                && (horizontal_candidates.is_empty()
                    || held_by(&horizontal_keys, row.horizontal_crs_code))
                && (vertical_candidates.is_empty()
                    || held_by(&vertical_keys, row.vertical_crs_code))
        })
        .map(|row| create_compound_crs(row.code))
        .collect()
}

fn compound_of_identified_components(
    this_name: &str,
    horizontal_candidates: &[IdentifiedCrs],
    vertical_candidates: &[IdentifiedCrs],
) -> Result<Option<(CompoundCrs, u8)>, Error> {
    // the search of CompoundCRS::identify for a horizontal and a vertical part that are each well known
    let ([horizontal], [vertical]) = (horizontal_candidates, vertical_candidates) else {
        return Ok(None);
    };
    if horizontal.confidence < 70 || vertical.confidence < 70 {
        return Ok(None);
    }
    let name = format!("{} + {}", horizontal.crs.name(), vertical.crs.name());
    let components = vec![horizontal.crs.clone(), vertical.crs.clone()];
    // CompoundCRS::create checks the components
    CompoundCrs::check_components(&components)?;
    let name_confidence = if name == this_name {
        100
    } else if is_equivalent_name(this_name, &name) {
        90
    } else {
        70
    };
    let confidence = name_confidence
        .min(horizontal.confidence)
        .min(vertical.confidence);
    let crs = CompoundCrs {
        name,
        identifiers: Vec::new(),
        remarks: String::new(),
        domains: Vec::new(),
        components,
    };
    Ok(Some((crs, confidence)))
}
pub(crate) fn epsg_projected_crs_codes_named(name: &str) -> Vec<(&'static str, &'static str)> {
    objects_named(NameTable::ProjectedCrs, name, EPSG_NAME_SEARCH)
        .into_iter()
        .map(|row| (row.name, row.code))
        .collect()
}

pub(crate) fn first_datum_named(
    name: &str,
) -> Result<Option<(DatumKind, ObjectCode<'static>)>, Error> {
    let search = NameSearch {
        authority: OperationAuthority::Any,
        approximate: false,
        limit: None,
    };
    let Some(found) = objects_named(NameTable::Datum, name, search)
        .into_iter()
        .next()
    else {
        return Ok(None);
    };
    let kind = found
        .datum_kind()
        .expect("the datum name table holds datums only");
    Ok(Some((
        kind,
        object_code("datum", found.code_space, found.code)?,
    )))
}

pub(crate) fn first_ellipsoid_named(name: &str) -> Result<Option<Ellipsoid>, Error> {
    let search = NameSearch {
        authority: OperationAuthority::Any,
        approximate: true,
        limit: Some(1),
    };
    let Some(row) = objects_named(NameTable::Ellipsoid, name, search)
        .into_iter()
        .next()
    else {
        return Ok(None);
    };
    create_ellipsoid_of(object_code("ellipsoid", row.code_space, row.code)?).map(Some)
}

pub(crate) fn only_full_epsg_match(crs: &Crs) -> Result<Option<Crs>, Error> {
    let mut matches = crs.identify_in(OperationAuthority::Epsg)?;
    if matches.len() == 1 && matches[0].confidence == 100 {
        return Ok(Some(matches.remove(0).crs));
    }
    Ok(None)
}
