// adapted from PROJ src/iso19111/datum.cpp (MIT), see LICENSES/PROJ-MIT.txt

use std::sync::Arc;

use crate::Error;
use crate::operation_factory::OperationAuthority;
use crate::registry;

use super::authority_factory::{create_ellipsoid_of, object_code};
use super::common::{
    DEFAULT_MAX_RELATIVE_ERROR, Measure, ObjectDomain, UnitOfMeasure, names_are_equivalent,
};
use super::crs::Criterion;
use super::identify::{NameSearch, NameTable, objects_named};
use super::metadata::{EPSG, Identifier, is_equivalent_name};
use super::wkt::{
    geodetic_datum_aliases_of_code, geodetic_datum_aliases_of_name, geodetic_datum_official_name,
    geodetic_datums_named,
};

pub fn datum_name_from_wkt1(name: &str) -> String {
    // c_api.cpp createGeodeticReferenceFrame, which proj_create_geographic_crs and gdal's OGRSpatialReference::SetGeogCS reach
    if name == "WGS_1984" {
        return "World Geodetic System 1984".to_string();
    }
    if !name.contains('_') {
        return name.to_string();
    }
    let Some(datum) = geodetic_datums_named(name, 1).into_iter().next() else {
        return name.to_string();
    };
    if is_equivalent_name(name, datum.name)
        || geodetic_datum_aliases_of_code(&datum.identifier)
            .iter()
            .any(|alias| is_equivalent_name(name, alias))
    {
        return datum.name.to_string();
    }
    name.to_string()
}

#[derive(Debug, Clone, PartialEq)]
pub enum EllipsoidShape {
    Sphere,
    InverseFlattening(f64),
    SemiMinorAxis(Measure),
}

// datum.cpp Ellipsoid::EARTH and datum_internal.hpp NON_EARTH_BODY, the body proj gives an ellipsoid whose body it cannot name
pub const EARTH: &str = "Earth";
pub const NON_EARTH_BODY: &str = "Non-Earth body";
// datum_internal.hpp REL_ERROR_FOR_SAME_CELESTIAL_BODY
pub(crate) const SAME_CELESTIAL_BODY_RELATIVE_ERROR: f64 = 0.007;

fn body_of_semi_major_axis(semi_major_axis: f64) -> Option<&'static str> {
    // AuthorityFactory::identifyBodyFromSemiMajorAxis, where sqlite gives a zero rel_error as the text 0.0, so its case of one exact match among several never applies
    let mut names = registry::celestial_bodies()
        .iter()
        .filter(|body| {
            (body.semi_major_axis - semi_major_axis).abs() / body.semi_major_axis
                <= SAME_CELESTIAL_BODY_RELATIVE_ERROR
        })
        .map(|body| body.name);
    let first = names.next()?;
    names.all(|name| name == first).then_some(first)
}

pub(crate) fn guess_body_name(semi_major_axis: f64, ellipsoid_name: &str) -> Result<String, Error> {
    // Ellipsoid::guessBodyName with a database context
    let earth_mean_radius = 6375000.0;
    if (semi_major_axis - earth_mean_radius).abs()
        < SAME_CELESTIAL_BODY_RELATIVE_ERROR * earth_mean_radius
    {
        return Ok(EARTH.to_string());
    }
    if !ellipsoid_name.is_empty() {
        let search = NameSearch {
            authority: OperationAuthority::Any,
            approximate: true,
            limit: Some(1),
        };
        if let Some(row) = objects_named(NameTable::Ellipsoid, ellipsoid_name, search).first() {
            let ellipsoid =
                create_ellipsoid_of(object_code("ellipsoid", row.code_space, row.code)?)?;
            if (semi_major_axis - ellipsoid.semi_major_axis.si_value()).abs()
                < SAME_CELESTIAL_BODY_RELATIVE_ERROR * semi_major_axis
            {
                return Ok(ellipsoid.celestial_body);
            }
        }
    }
    Ok(body_of_semi_major_axis(semi_major_axis)
        .unwrap_or(NON_EARTH_BODY)
        .to_string())
}

#[derive(Debug, Clone, PartialEq)]
pub struct Ellipsoid {
    pub name: String,
    pub identifiers: Vec<Identifier>,
    pub semi_major_axis: Measure,
    pub shape: EllipsoidShape,
    pub celestial_body: String,
}

impl Ellipsoid {
    pub fn is_sphere(&self) -> bool {
        match &self.shape {
            EllipsoidShape::Sphere => true,
            EllipsoidShape::InverseFlattening(inverse_flattening) => *inverse_flattening == 0.0,
            EllipsoidShape::SemiMinorAxis(semi_minor_axis) => {
                self.semi_major_axis.is_identical_to(semi_minor_axis)
            }
        }
    }

    pub fn computed_inverse_flattening(&self) -> f64 {
        match &self.shape {
            EllipsoidShape::Sphere => 0.0,
            EllipsoidShape::InverseFlattening(inverse_flattening) => *inverse_flattening,
            EllipsoidShape::SemiMinorAxis(semi_minor_axis) => {
                let a = self.semi_major_axis.si_value();
                let b = semi_minor_axis.si_value();
                if a == b { 0.0 } else { a / (a - b) }
            }
        }
    }

    pub fn compute_semi_minor_axis(&self) -> Measure {
        match &self.shape {
            EllipsoidShape::Sphere => self.semi_major_axis.clone(),
            EllipsoidShape::InverseFlattening(inverse_flattening) => Measure::new(
                (1.0 - 1.0 / inverse_flattening) * self.semi_major_axis.value,
                self.semi_major_axis.unit.clone(),
            ),
            EllipsoidShape::SemiMinorAxis(semi_minor_axis) => semi_minor_axis.clone(),
        }
    }

    pub fn is_equivalent_to(&self, other: &Self) -> bool {
        // PROJ: "clrk80" is named "Clarke 1880 mod." and GDAL exports several Clarke 1880 variants to it
        if self.name == "Clarke 1880 mod." || other.name == "Clarke 1880 mod." {
            let a = self.semi_major_axis.si_value();
            let inverse_flattening = self.computed_inverse_flattening();
            return (a - other.semi_major_axis.si_value()).abs() < 1e-8 * a
                && (inverse_flattening - other.computed_inverse_flattening()).abs()
                    < 1e-5 * inverse_flattening;
        }
        if !self
            .semi_major_axis
            .is_equivalent_to(&other.semi_major_axis, DEFAULT_MAX_RELATIVE_ERROR)
        {
            return false;
        }
        match (&self.shape, &other.shape) {
            (EllipsoidShape::SemiMinorAxis(b), EllipsoidShape::SemiMinorAxis(other_b))
                if !b.is_equivalent_to(other_b, DEFAULT_MAX_RELATIVE_ERROR) =>
            {
                return false;
            }
            (
                EllipsoidShape::InverseFlattening(inverse_flattening),
                EllipsoidShape::InverseFlattening(other_inverse_flattening),
            ) if (inverse_flattening - other_inverse_flattening).abs()
                > DEFAULT_MAX_RELATIVE_ERROR * inverse_flattening.abs() =>
            {
                return false;
            }
            _ => {}
        }
        self.compute_semi_minor_axis()
            .is_equivalent_to(&other.compute_semi_minor_axis(), DEFAULT_MAX_RELATIVE_ERROR)
    }

    pub fn is_strictly_equivalent_to(&self, other: &Self) -> bool {
        // Ellipsoid::_isEquivalentTo under STRICT, where a sphere has neither inverse flattening nor semi-minor axis
        let same_shape = match (&self.shape, &other.shape) {
            (EllipsoidShape::Sphere, EllipsoidShape::Sphere) => true,
            (
                EllipsoidShape::InverseFlattening(inverse_flattening),
                EllipsoidShape::InverseFlattening(other_inverse_flattening),
            ) => inverse_flattening == other_inverse_flattening,
            (EllipsoidShape::SemiMinorAxis(b), EllipsoidShape::SemiMinorAxis(other_b)) => {
                b.is_identical_to(other_b)
            }
            _ => false,
        };
        self.name.eq_ignore_ascii_case(&other.name)
            && self.semi_major_axis.is_identical_to(&other.semi_major_axis)
            && same_shape
    }
}

impl From<&Ellipsoid> for crate::Ellipsoid {
    fn from(ellipsoid: &Ellipsoid) -> Self {
        let inverse_flattening = ellipsoid.computed_inverse_flattening();
        let flattening = if inverse_flattening == 0.0 {
            0.0
        } else {
            1.0 / inverse_flattening
        };
        crate::Ellipsoid::new(ellipsoid.semi_major_axis.si_value(), flattening)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct PrimeMeridian {
    pub name: String,
    pub identifiers: Vec<Identifier>,
    pub longitude: Measure,
}

impl PrimeMeridian {
    pub fn greenwich() -> Self {
        Self {
            name: "Greenwich".to_string(),
            identifiers: vec![Identifier::new(EPSG, "8901")],
            longitude: Measure::new(0.0, UnitOfMeasure::degree()),
        }
    }

    pub(crate) fn default_for(ellipsoid: &Ellipsoid) -> Self {
        // io.cpp fixupPrimeMeridan gives a non-Earth ellipsoid PrimeMeridian::REFERENCE_MERIDIAN where no prime meridian is given
        if ellipsoid.celestial_body == EARTH {
            return Self::greenwich();
        }
        Self {
            name: "Reference meridian".to_string(),
            identifiers: Vec::new(),
            longitude: Measure::new(0.0, UnitOfMeasure::degree()),
        }
    }

    pub fn is_equivalent_to(&self, other: &Self) -> bool {
        // PROJ: MapInfo writes the Paris meridian as 2.3372291666667 degrees, a relative error near 1e-9
        names_are_equivalent(&self.name, &other.name)
            && self.longitude.is_equivalent_to(&other.longitude, 1e-8)
    }

    pub fn is_strictly_equivalent_to(&self, other: &Self) -> bool {
        self.name.eq_ignore_ascii_case(&other.name)
            && self.longitude.is_identical_to(&other.longitude)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct DynamicFrame {
    pub frame_reference_epoch: f64,
    pub deformation_model_name: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct GeodeticReferenceFrame {
    pub name: String,
    pub identifiers: Vec<Identifier>,
    pub remarks: String,
    pub domains: Vec<ObjectDomain>,
    pub anchor: Option<String>,
    pub anchor_epoch: Option<f64>,
    pub ellipsoid: Ellipsoid,
    pub prime_meridian: PrimeMeridian,
    pub dynamic: Option<DynamicFrame>,
}

fn starts_with_ignoring_case(text: &str, prefix: &str) -> bool {
    text.len() >= prefix.len()
        && text.as_bytes()[..prefix.len()].eq_ignore_ascii_case(prefix.as_bytes())
}

struct ComparedFrame<'a> {
    name: &'a str,
    first_identifier: Option<&'a Identifier>,
    ellipsoid: &'a Ellipsoid,
    prime_meridian: &'a PrimeMeridian,
    dynamic: Option<&'a DynamicFrame>,
}

fn names_match_through_aliases(
    frame: &ComparedFrame,
    other: &ComparedFrame,
    frame_name: &str,
    other_name: &str,
) -> bool {
    // compareFromThisId and compareFromThisName of GeodeticReferenceFrame::hasEquivalentNameToUsingAlias
    let compare_from_id = |datum: &ComparedFrame, datum_name: &str, compared_name: &str| {
        let Some(identifier) = datum.first_identifier else {
            return false;
        };
        let official_name = geodetic_datum_official_name(identifier);
        let aliases = geodetic_datum_aliases_of_code(identifier);
        let name_matches = |name: &str| {
            official_name.is_some_and(|official_name| is_equivalent_name(name, official_name))
                || aliases.iter().any(|alias| is_equivalent_name(name, alias))
        };
        name_matches(datum_name) && name_matches(compared_name)
    };
    let compare_from_name = |datum_name: &str, compared_name: &str| {
        geodetic_datum_aliases_of_name(datum_name)
            .iter()
            .any(|alias| is_equivalent_name(compared_name, alias))
    };
    compare_from_id(frame, frame_name, other_name)
        || compare_from_id(other, other_name, frame_name)
        || compare_from_name(frame_name, other_name)
        || compare_from_name(other_name, frame_name)
}

fn without_lone_esri_prefix<'a>(name: &'a str, other_name: &'a str) -> (&'a str, &'a str) {
    // PROJ: Esri prefixes datum names with "D_", PROJ issue 4514
    let this_has_prefix = starts_with_ignoring_case(name, "D_");
    let other_has_prefix = starts_with_ignoring_case(other_name, "D_");
    match (this_has_prefix, other_has_prefix) {
        (true, false) => (&name[2..], other_name),
        (false, true) => (name, &other_name[2..]),
        _ => (name, other_name),
    }
}

fn has_equivalent_name(frame: &ComparedFrame, other: &ComparedFrame) -> bool {
    // IdentifiedObject::_isEquivalentTo and the part of GeodeticReferenceFrame::hasEquivalentNameToUsingAlias that needs no DatabaseContext
    let (name, other_name) = without_lone_esri_prefix(frame.name, other.name);
    names_are_equivalent(frame.name, other.name)
        || is_equivalent_name(name, other_name)
        || name == "unknown"
        || other_name == "unknown"
}

fn has_equivalent_name_using_alias(frame: &ComparedFrame, other: &ComparedFrame) -> bool {
    // the part of GeodeticReferenceFrame::hasEquivalentNameToUsingAlias that needs a DatabaseContext
    let (name, other_name) = without_lone_esri_prefix(frame.name, other.name);
    let unknown_based_on = "Unknown based on ";
    !starts_with_ignoring_case(name, unknown_based_on)
        && !starts_with_ignoring_case(other_name, unknown_based_on)
        && names_match_through_aliases(frame, other, name, other_name)
}

impl ComparedFrame<'_> {
    fn is_equivalent_to(&self, other: &ComparedFrame) -> bool {
        let names_equivalent =
            has_equivalent_name(self, other) || has_equivalent_name_using_alias(self, other);
        if !names_equivalent
            || !self.prime_meridian.is_equivalent_to(other.prime_meridian)
            || !self.ellipsoid.is_equivalent_to(other.ellipsoid)
        {
            return false;
        }
        dynamic_frames_are_equivalent(self.dynamic, other.dynamic)
    }
}

impl GeodeticReferenceFrame {
    fn compared(&self) -> ComparedFrame<'_> {
        ComparedFrame {
            name: &self.name,
            first_identifier: self.identifiers.first(),
            ellipsoid: &self.ellipsoid,
            prime_meridian: &self.prime_meridian,
            dynamic: self.dynamic.as_ref(),
        }
    }

    pub fn is_equivalent_to(&self, other: &Self) -> bool {
        self.compared().is_equivalent_to(&other.compared())
    }

    pub(crate) fn is_equivalent_without_aliases_to(&self, other: &Self) -> bool {
        // GeodeticReferenceFrame::_isEquivalentTo under EQUIVALENT with no DatabaseContext
        has_equivalent_name(&self.compared(), &other.compared()) && self.is_equivalent_to(other)
    }

    pub fn is_strictly_equivalent_to(&self, other: &Self) -> bool {
        // GeodeticReferenceFrame::_isEquivalentTo under STRICT, where Datum::_isEquivalentTo compares names and anchors
        self.name.eq_ignore_ascii_case(&other.name)
            && self.anchor == other.anchor
            && self
                .prime_meridian
                .is_strictly_equivalent_to(&other.prime_meridian)
            && self.ellipsoid.is_strictly_equivalent_to(&other.ellipsoid)
            && dynamic_frames_are_strictly_equivalent(self.dynamic.as_ref(), other.dynamic.as_ref())
    }
}

fn dynamic_frames_are_strictly_equivalent(
    dynamic: Option<&DynamicFrame>,
    other: Option<&DynamicFrame>,
) -> bool {
    // under PROJ's STRICT criterion a dynamic frame never equals a static one
    match (dynamic, other) {
        (None, None) => true,
        (Some(dynamic), Some(other)) => {
            dynamic.frame_reference_epoch == other.frame_reference_epoch
                && is_equivalent_name(
                    dynamic.deformation_model_name.as_deref().unwrap_or(""),
                    other.deformation_model_name.as_deref().unwrap_or(""),
                )
        }
        _ => false,
    }
}

fn dynamic_frames_are_equivalent(
    dynamic: Option<&DynamicFrame>,
    other: Option<&DynamicFrame>,
) -> bool {
    // a frame that is not dynamic matches a dynamic one outside PROJ's STRICT criterion
    let (Some(dynamic), Some(other)) = (dynamic, other) else {
        return true;
    };
    let epoch = dynamic.frame_reference_epoch;
    (epoch - other.frame_reference_epoch).abs() <= DEFAULT_MAX_RELATIVE_ERROR * epoch.abs()
        && is_equivalent_name(
            dynamic.deformation_model_name.as_deref().unwrap_or(""),
            other.deformation_model_name.as_deref().unwrap_or(""),
        )
}

pub(crate) fn ensemble_name_to_non_ensemble_name(name: &str) -> Option<&'static str> {
    match name {
        "World Geodetic System 1984 ensemble" => Some("World Geodetic System 1984"),
        "European Terrestrial Reference System 1989 ensemble" => {
            Some("European Terrestrial Reference System 1989")
        }
        "Greenland Reference 1996 ensemble" => Some("Greenland 1996"),
        _ => None,
    }
}

pub(crate) trait EnsembleMember {
    fn name(&self) -> &str;
    fn identifiers(&self) -> &[Identifier];
}

impl EnsembleMember for GeodeticReferenceFrame {
    fn name(&self) -> &str {
        &self.name
    }

    fn identifiers(&self) -> &[Identifier] {
        &self.identifiers
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct DatumEnsemble<Member = GeodeticReferenceFrame> {
    pub name: String,
    pub identifiers: Vec<Identifier>,
    pub members: Vec<Member>,
    pub accuracy: String,
}

impl DatumEnsemble {
    fn compared_datum(&self) -> ComparedFrame<'_> {
        // TODO: PROJ builds the datum from the registry when the ensemble has an identifier
        let first_member = &self.members[0];
        ComparedFrame {
            name: ensemble_name_to_non_ensemble_name(&self.name).unwrap_or(self.name.as_str()),
            first_identifier: self.identifiers.first(),
            ellipsoid: &first_member.ellipsoid,
            prime_meridian: &first_member.prime_meridian,
            dynamic: None,
        }
    }

    pub fn as_datum(&self) -> GeodeticReferenceFrame {
        let datum = self.compared_datum();
        GeodeticReferenceFrame {
            name: datum.name.to_string(),
            identifiers: datum.first_identifier.into_iter().cloned().collect(),
            remarks: String::new(),
            domains: Vec::new(),
            anchor: None,
            anchor_epoch: None,
            ellipsoid: datum.ellipsoid.clone(),
            prime_meridian: datum.prime_meridian.clone(),
            dynamic: datum.dynamic.cloned(),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum GeodeticDatum {
    ReferenceFrame(Arc<GeodeticReferenceFrame>),
    Ensemble(Arc<DatumEnsemble>),
}

impl GeodeticDatum {
    pub fn ellipsoid(&self) -> &Ellipsoid {
        match self {
            Self::ReferenceFrame(frame) => &frame.ellipsoid,
            Self::Ensemble(ensemble) => &ensemble.members[0].ellipsoid,
        }
    }

    pub fn prime_meridian(&self) -> &PrimeMeridian {
        match self {
            Self::ReferenceFrame(frame) => &frame.prime_meridian,
            Self::Ensemble(ensemble) => &ensemble.members[0].prime_meridian,
        }
    }

    pub fn as_reference_frame(&self) -> GeodeticReferenceFrame {
        // SingleCRS::datumNonNull
        match self {
            Self::ReferenceFrame(frame) => (**frame).clone(),
            Self::Ensemble(ensemble) => ensemble.as_datum(),
        }
    }

    pub fn is_strictly_equivalent_to(&self, other: &Self) -> bool {
        // SingleCRS::baseIsEquivalentTo under STRICT compares two ensembles by name only, and a frame never equals an ensemble
        match (self, other) {
            (Self::ReferenceFrame(frame), Self::ReferenceFrame(other_frame)) => {
                frame.is_strictly_equivalent_to(other_frame)
            }
            (Self::Ensemble(ensemble), Self::Ensemble(other_ensemble)) => {
                ensemble.name.eq_ignore_ascii_case(&other_ensemble.name)
            }
            _ => false,
        }
    }

    pub fn is_equivalent_to(&self, other: &Self) -> bool {
        // PROJ compares a datum ensemble through the datum it stands for
        match (self, other) {
            (Self::ReferenceFrame(frame), Self::ReferenceFrame(other_frame)) => {
                frame.is_equivalent_to(other_frame)
            }
            (Self::Ensemble(ensemble), Self::Ensemble(other_ensemble)) => {
                names_are_equivalent(&ensemble.name, &other_ensemble.name)
                    && ensemble
                        .compared_datum()
                        .is_equivalent_to(&other_ensemble.compared_datum())
            }
            (Self::ReferenceFrame(frame), Self::Ensemble(ensemble))
            | (Self::Ensemble(ensemble), Self::ReferenceFrame(frame)) => frame
                .compared()
                .is_equivalent_to(&ensemble.compared_datum()),
        }
    }

    fn compared(&self) -> ComparedFrame<'_> {
        match self {
            Self::ReferenceFrame(frame) => frame.compared(),
            Self::Ensemble(ensemble) => ensemble.compared_datum(),
        }
    }

    pub(crate) fn reference_frame_is_equivalent_to(&self, other: &Self) -> bool {
        // SingleCRS::datumNonNull()->_isEquivalentTo under EQUIVALENT, which compares no ensemble names
        self.compared().is_equivalent_to(&other.compared())
    }

    pub(crate) fn reference_frame_is_equivalent_without_aliases_to(&self, other: &Self) -> bool {
        // SingleCRS::datumNonNull()->_isEquivalentTo under EQUIVALENT with no DatabaseContext
        has_equivalent_name(&self.compared(), &other.compared())
            && self.reference_frame_is_equivalent_to(other)
    }
}

// OGC 01-009 CS_VD_GeoidModelDerived, the vertical datum type PROJ gives a datum that WKT1 did not type
pub const WKT1_GEOID_MODEL_DERIVED: &str = "2005";

#[derive(Debug, Clone, PartialEq)]
pub struct VerticalReferenceFrame {
    pub name: String,
    pub identifiers: Vec<Identifier>,
    pub remarks: String,
    pub domains: Vec<ObjectDomain>,
    pub anchor: Option<String>,
    pub anchor_epoch: Option<f64>,
    pub dynamic: Option<DynamicFrame>,
    pub wkt1_datum_type: String,
}

impl VerticalReferenceFrame {
    pub fn is_equivalent_to(&self, other: &Self) -> bool {
        // VerticalReferenceFrame::isEquivalentToNoExactTypeCheck and DynamicVerticalReferenceFrame::_isEquivalentTo
        is_equivalent_name(&self.name, &other.name)
            && dynamic_frames_are_equivalent(self.dynamic.as_ref(), other.dynamic.as_ref())
    }

    pub fn is_strictly_equivalent_to(&self, other: &Self) -> bool {
        self.name.eq_ignore_ascii_case(&other.name)
            && self.anchor == other.anchor
            && dynamic_frames_are_strictly_equivalent(self.dynamic.as_ref(), other.dynamic.as_ref())
    }
}

impl EnsembleMember for VerticalReferenceFrame {
    fn name(&self) -> &str {
        &self.name
    }

    fn identifiers(&self) -> &[Identifier] {
        &self.identifiers
    }
}

impl DatumEnsemble<VerticalReferenceFrame> {
    pub fn as_datum(&self) -> VerticalReferenceFrame {
        // DatumEnsemble::asDatum, which keeps the ensemble name of a vertical ensemble
        VerticalReferenceFrame {
            name: self.name.clone(),
            identifiers: self.identifiers.iter().take(1).cloned().collect(),
            remarks: String::new(),
            domains: Vec::new(),
            anchor: None,
            anchor_epoch: None,
            dynamic: None,
            wkt1_datum_type: WKT1_GEOID_MODEL_DERIVED.to_string(),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum VerticalDatum {
    ReferenceFrame(VerticalReferenceFrame),
    Ensemble(DatumEnsemble<VerticalReferenceFrame>),
}

impl VerticalDatum {
    pub fn as_reference_frame(&self) -> VerticalReferenceFrame {
        // SingleCRS::datumNonNull
        match self {
            Self::ReferenceFrame(frame) => frame.clone(),
            Self::Ensemble(ensemble) => ensemble.as_datum(),
        }
    }

    pub fn is_equivalent_to(&self, other: &Self) -> bool {
        // SingleCRS::baseIsEquivalentTo, which also compares the datum an ensemble stands for
        let ensemble_names_match = match (self, other) {
            (Self::Ensemble(ensemble), Self::Ensemble(other_ensemble)) => {
                is_equivalent_name(&ensemble.name, &other_ensemble.name)
            }
            _ => true,
        };
        ensemble_names_match
            && self
                .as_reference_frame()
                .is_equivalent_to(&other.as_reference_frame())
    }

    pub fn is_strictly_equivalent_to(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::ReferenceFrame(frame), Self::ReferenceFrame(other_frame)) => {
                frame.is_strictly_equivalent_to(other_frame)
            }
            (Self::Ensemble(ensemble), Self::Ensemble(other_ensemble)) => {
                ensemble.name.eq_ignore_ascii_case(&other_ensemble.name)
            }
            _ => false,
        }
    }
}

// datum.cpp UNKNOWN_ENGINEERING_DATUM
pub(crate) const UNKNOWN_ENGINEERING_DATUM: &str = "Unknown engineering datum";

#[derive(Debug, Clone, PartialEq)]
pub struct EngineeringDatum {
    pub name: String,
    pub identifiers: Vec<Identifier>,
    pub remarks: String,
    pub domains: Vec<ObjectDomain>,
    pub anchor: Option<String>,
}

impl EngineeringDatum {
    pub fn is_unknown(&self) -> bool {
        self.name.is_empty() || self.name == UNKNOWN_ENGINEERING_DATUM
    }

    pub fn is_equivalent_to(&self, other: &Self) -> bool {
        // EngineeringDatum::_isEquivalentTo
        (self.is_unknown() && other.is_unknown()) || names_are_equivalent(&self.name, &other.name)
    }

    pub fn is_strictly_equivalent_to(&self, other: &Self) -> bool {
        self.name.eq_ignore_ascii_case(&other.name) && self.anchor == other.anchor
    }
}

pub trait SingleCrsDatum {
    fn is_equivalent_by(&self, other: &Self, criterion: Criterion) -> bool;
}

impl SingleCrsDatum for EngineeringDatum {
    fn is_equivalent_by(&self, other: &Self, criterion: Criterion) -> bool {
        match criterion {
            Criterion::Strict => self.is_strictly_equivalent_to(other),
            Criterion::Equivalent | Criterion::EquivalentExceptAxisOrderGeogcrs => {
                self.is_equivalent_to(other)
            }
        }
    }
}

// datum.cpp TemporalDatum::CALENDAR_PROLEPTIC_GREGORIAN
pub(crate) const PROLEPTIC_GREGORIAN_CALENDAR: &str = "proleptic Gregorian";

#[derive(Debug, Clone, PartialEq)]
pub struct TemporalDatum {
    pub name: String,
    pub identifiers: Vec<Identifier>,
    pub remarks: String,
    pub domains: Vec<ObjectDomain>,
    pub calendar: String,
    pub temporal_origin: Option<String>,
}

fn names_are_equivalent_by(name: &str, other_name: &str, criterion: Criterion) -> bool {
    // IdentifiedObject::_isEquivalentTo
    match criterion {
        Criterion::Strict => name.eq_ignore_ascii_case(other_name),
        Criterion::Equivalent | Criterion::EquivalentExceptAxisOrderGeogcrs => {
            names_are_equivalent(name, other_name)
        }
    }
}

impl SingleCrsDatum for TemporalDatum {
    fn is_equivalent_by(&self, other: &Self, criterion: Criterion) -> bool {
        // TemporalDatum::_isEquivalentTo
        names_are_equivalent_by(&self.name, &other.name, criterion)
            && self.temporal_origin == other.temporal_origin
            && self.calendar == other.calendar
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ParametricDatum {
    pub name: String,
    pub identifiers: Vec<Identifier>,
    pub remarks: String,
    pub domains: Vec<ObjectDomain>,
    pub anchor: Option<String>,
}

impl SingleCrsDatum for ParametricDatum {
    fn is_equivalent_by(&self, other: &Self, criterion: Criterion) -> bool {
        // ParametricDatum::_isEquivalentTo, where Datum::_isEquivalentTo compares anchors under STRICT
        names_are_equivalent_by(&self.name, &other.name, criterion)
            && (criterion != Criterion::Strict || self.anchor == other.anchor)
    }
}
