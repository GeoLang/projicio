// adapted from PROJ src/iso19111/crs.cpp (MIT), see LICENSES/PROJ-MIT.txt

use std::sync::Arc;

use super::common::ObjectDomain;
use super::coordinate_system::{
    AxisDirection, AxisOrder, CartesianCs, CoordinateSystem, CoordinateSystemAxis, EllipsoidalCs,
    GeodeticCs, ParametricCs, TemporalCs, VerticalCs,
};
use super::datum::{
    EngineeringDatum, GeodeticDatum, ParametricDatum, SingleCrsDatum, TemporalDatum, VerticalDatum,
};
use super::metadata::Identifier;
use super::operation::{Conversion, Transformation, single_operations_are_equivalent};
use crate::Error;
use crate::operation_factory::axis_count;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Criterion {
    Strict,
    Equivalent,
    EquivalentExceptAxisOrderGeogcrs,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Wkt1CompoundForm {
    // CRS::attachOriginalCompoundCRS attaches the COMPD_CS read by CompoundCRS::createLax
    Original(Box<CompoundCrs>),
    // with CRS::allowNonConformantWKT1Export, WKT1 has the horizontal CRS followed by its geographic CRS
    HorizontalPlusGeographic,
}

#[derive(Debug, Clone, PartialEq)]
pub struct GeographicCrs {
    pub name: String,
    pub identifiers: Vec<Identifier>,
    pub remarks: String,
    pub domains: Vec<ObjectDomain>,
    pub deprecated: bool,
    pub datum: GeodeticDatum,
    pub coordinate_system: EllipsoidalCs,
    pub coordinate_system_is_implicit: bool,
    pub wkt1_compound_form: Option<Wkt1CompoundForm>,
}

impl GeographicCrs {
    pub fn is_equivalent_to(&self, other: &Self, criterion: Criterion) -> bool {
        // SingleCRS::baseIsEquivalentTo, which compares the CRS names only under STRICT
        let base_equivalent = if criterion == Criterion::Strict {
            self.name.eq_ignore_ascii_case(&other.name)
                && self.datum.is_strictly_equivalent_to(&other.datum)
                && self
                    .coordinate_system
                    .is_strictly_equivalent_to(&other.coordinate_system)
        } else {
            self.datum.is_equivalent_to(&other.datum)
                && self
                    .coordinate_system
                    .is_equivalent_to(&other.coordinate_system)
        };
        if base_equivalent {
            // PROJ: GeoPackage's "Undefined geographic SRS" must not match EPSG:4326
            let undefined = "Undefined geographic SRS";
            let either_undefined = self.name == undefined || other.name == undefined;
            return !either_undefined || self.name == other.name;
        }
        if criterion != Criterion::EquivalentExceptAxisOrderGeogcrs {
            return false;
        }
        let axes = &self.coordinate_system.axes;
        let swapped = match self.coordinate_system.axis_order() {
            AxisOrder::LongEastLatNorth => EllipsoidalCs::latitude_longitude(&axes[0].unit),
            AxisOrder::LatNorthLongEast => EllipsoidalCs::longitude_latitude(&axes[0].unit),
            AxisOrder::LongEastLatNorthHeightUp => {
                EllipsoidalCs::latitude_longitude_ellipsoidal_height(&axes[0].unit, &axes[2].unit)
            }
            AxisOrder::LatNorthLongEastHeightUp => {
                EllipsoidalCs::longitude_latitude_ellipsoidal_height(&axes[0].unit, &axes[2].unit)
            }
            AxisOrder::Other => return false,
        };
        self.datum.is_equivalent_to(&other.datum)
            && swapped.is_equivalent_to(&other.coordinate_system)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct GeodeticCrs {
    pub name: String,
    pub identifiers: Vec<Identifier>,
    pub remarks: String,
    pub domains: Vec<ObjectDomain>,
    pub deprecated: bool,
    pub datum: GeodeticDatum,
    pub coordinate_system: GeodeticCs,
}

fn is_spherical_planetocentric(coordinate_system: &GeodeticCs) -> bool {
    // GeodeticCRS::isSphericalPlanetocentric
    let GeodeticCs::Spherical(cs) = coordinate_system else {
        return false;
    };
    let named = |axis: &CoordinateSystemAxis, name: &str| axis.name.eq_ignore_ascii_case(name);
    match cs.axes.as_slice() {
        [first, second] => {
            (named(first, "planetocentric latitude") && named(second, "planetocentric longitude"))
                || (named(first, "planetocentric longitude")
                    && named(second, "planetocentric latitude"))
        }
        _ => false,
    }
}

impl GeodeticCrs {
    pub fn is_spherical_planetocentric(&self) -> bool {
        is_spherical_planetocentric(&self.coordinate_system)
    }

    pub fn is_equivalent_to(&self, other: &Self) -> bool {
        self.datum.is_equivalent_to(&other.datum)
            && self
                .coordinate_system
                .is_equivalent_to(&other.coordinate_system)
    }

    pub fn is_strictly_equivalent_to(&self, other: &Self) -> bool {
        self.name.eq_ignore_ascii_case(&other.name)
            && self.datum.is_strictly_equivalent_to(&other.datum)
            && self
                .coordinate_system
                .is_strictly_equivalent_to(&other.coordinate_system)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ProjectedCrs {
    pub name: String,
    pub identifiers: Vec<Identifier>,
    pub remarks: String,
    pub domains: Vec<ObjectDomain>,
    pub deprecated: bool,
    pub base_crs: Box<GeodeticBaseCrs>,
    pub conversion: Conversion,
    pub coordinate_system: CartesianCs,
    pub coordinate_system_is_implicit: bool,
    pub wkt1_compound_form: Option<Wkt1CompoundForm>,
}

impl ProjectedCrs {
    pub fn is_equivalent_to(&self, other: &Self, criterion: Criterion) -> bool {
        if criterion == Criterion::Strict {
            // DerivedCRS::_isEquivalentTo under STRICT
            return self.name.eq_ignore_ascii_case(&other.name)
                && self
                    .coordinate_system
                    .is_strictly_equivalent_to(&other.coordinate_system)
                && self
                    .base_crs
                    .is_equivalent_to(&other.base_crs, Criterion::Strict)
                && self.conversion.is_strictly_equivalent_to(&other.conversion);
        }
        // PROJ ignores the base axis order when either base CRS has an implicit coordinate system
        let base_criterion = if criterion == Criterion::Equivalent
            && (self.base_crs.coordinate_system_is_implicit()
                || other.base_crs.coordinate_system_is_implicit())
        {
            Criterion::EquivalentExceptAxisOrderGeogcrs
        } else {
            criterion
        };
        self.coordinate_system
            .is_equivalent_to(&other.coordinate_system)
            && self
                .base_crs
                .is_equivalent_to(&other.base_crs, base_criterion)
            && self.conversion.is_equivalent_to(
                &other.conversion,
                self.base_crs.datum().ellipsoid(),
                other.base_crs.datum().ellipsoid(),
            )
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct DerivedProjectedCrs {
    pub name: String,
    pub identifiers: Vec<Identifier>,
    pub remarks: String,
    pub domains: Vec<ObjectDomain>,
    pub base_crs: Box<ProjectedCrs>,
    pub deriving_conversion: Conversion,
    pub coordinate_system: CoordinateSystem,
}

impl DerivedProjectedCrs {
    pub fn is_equivalent_to(&self, other: &Self, criterion: Criterion) -> bool {
        // DerivedCRS::_isEquivalentTo, whose SingleCRS::baseIsEquivalentTo compares the datum of the base geographic CRS
        let datum = self.base_crs.base_crs.datum();
        let other_datum = other.base_crs.base_crs.datum();
        let base_equivalent = if criterion == Criterion::Strict {
            self.name.eq_ignore_ascii_case(&other.name)
                && datum.is_strictly_equivalent_to(other_datum)
                && self
                    .coordinate_system
                    .is_strictly_equivalent_to(&other.coordinate_system)
                && self
                    .deriving_conversion
                    .is_strictly_equivalent_to(&other.deriving_conversion)
        } else {
            datum.is_equivalent_to(other_datum)
                && self
                    .coordinate_system
                    .is_equivalent_to(&other.coordinate_system)
                && self.deriving_conversion.is_equivalent_to(
                    &other.deriving_conversion,
                    datum.ellipsoid(),
                    other_datum.ellipsoid(),
                )
        };
        base_equivalent && self.base_crs.is_equivalent_to(&other.base_crs, criterion)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum GeodeticBaseCrs {
    Geographic(GeographicCrs),
    Geodetic(GeodeticCrs),
}

impl GeodeticBaseCrs {
    pub fn from_crs(crs: Crs) -> Option<Self> {
        match crs {
            Crs::Geographic(crs) => Some(Self::Geographic(crs)),
            Crs::Geodetic(crs) => Some(Self::Geodetic(crs)),
            _ => None,
        }
    }

    pub fn name(&self) -> &str {
        match self {
            Self::Geographic(crs) => &crs.name,
            Self::Geodetic(crs) => &crs.name,
        }
    }

    pub fn identifiers(&self) -> &[Identifier] {
        match self {
            Self::Geographic(crs) => &crs.identifiers,
            Self::Geodetic(crs) => &crs.identifiers,
        }
    }

    pub fn datum(&self) -> &GeodeticDatum {
        match self {
            Self::Geographic(crs) => &crs.datum,
            Self::Geodetic(crs) => &crs.datum,
        }
    }

    pub fn axes(&self) -> &[CoordinateSystemAxis] {
        match self {
            Self::Geographic(crs) => &crs.coordinate_system.axes,
            Self::Geodetic(crs) => crs.coordinate_system.axes(),
        }
    }

    pub fn coordinate_system_is_implicit(&self) -> bool {
        matches!(self, Self::Geographic(crs) if crs.coordinate_system_is_implicit)
    }

    pub fn as_geographic(&self) -> Option<&GeographicCrs> {
        match self {
            Self::Geographic(crs) => Some(crs),
            Self::Geodetic(_) => None,
        }
    }

    pub fn is_equivalent_to(&self, other: &Self, criterion: Criterion) -> bool {
        match (self, other) {
            (Self::Geographic(crs), Self::Geographic(other_crs)) => {
                crs.is_equivalent_to(other_crs, criterion)
            }
            (Self::Geodetic(crs), Self::Geodetic(other_crs)) if criterion == Criterion::Strict => {
                crs.is_strictly_equivalent_to(other_crs)
            }
            (Self::Geodetic(crs), Self::Geodetic(other_crs)) => crs.is_equivalent_to(other_crs),
            _ => false,
        }
    }
}

impl From<GeodeticBaseCrs> for Crs {
    fn from(crs: GeodeticBaseCrs) -> Self {
        match crs {
            GeodeticBaseCrs::Geographic(crs) => Crs::Geographic(crs),
            GeodeticBaseCrs::Geodetic(crs) => Crs::Geodetic(crs),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum DerivedGeodeticBaseCrs {
    Geographic(GeographicCrs),
    Geodetic(GeodeticCrs),
    DerivedGeographic(DerivedGeographicCrs),
    DerivedGeodetic(DerivedGeodeticCrs),
}

impl DerivedGeodeticBaseCrs {
    pub fn from_crs(crs: Crs) -> Option<Self> {
        match crs {
            Crs::Geographic(crs) => Some(Self::Geographic(crs)),
            Crs::Geodetic(crs) => Some(Self::Geodetic(crs)),
            Crs::DerivedGeographic(crs) => Some(Self::DerivedGeographic(crs)),
            Crs::DerivedGeodetic(crs) => Some(Self::DerivedGeodetic(crs)),
            _ => None,
        }
    }

    pub fn name(&self) -> &str {
        match self {
            Self::Geographic(crs) => &crs.name,
            Self::Geodetic(crs) => &crs.name,
            Self::DerivedGeographic(crs) => &crs.name,
            Self::DerivedGeodetic(crs) => &crs.name,
        }
    }

    pub fn identifiers(&self) -> &[Identifier] {
        match self {
            Self::Geographic(crs) => &crs.identifiers,
            Self::Geodetic(crs) => &crs.identifiers,
            Self::DerivedGeographic(crs) => &crs.identifiers,
            Self::DerivedGeodetic(crs) => &crs.identifiers,
        }
    }

    pub fn datum(&self) -> &GeodeticDatum {
        // crs.cpp builds a derived CRS on its base CRS's datum
        match self {
            Self::Geographic(crs) => &crs.datum,
            Self::Geodetic(crs) => &crs.datum,
            Self::DerivedGeographic(crs) => crs.base_crs.datum(),
            Self::DerivedGeodetic(crs) => crs.base_crs.datum(),
        }
    }

    pub fn is_equivalent_to(&self, other: &Self, criterion: Criterion) -> bool {
        match (self, other) {
            (Self::Geographic(crs), Self::Geographic(other_crs)) => {
                crs.is_equivalent_to(other_crs, criterion)
            }
            (Self::Geodetic(crs), Self::Geodetic(other_crs)) if criterion == Criterion::Strict => {
                crs.is_strictly_equivalent_to(other_crs)
            }
            (Self::Geodetic(crs), Self::Geodetic(other_crs)) => crs.is_equivalent_to(other_crs),
            (Self::DerivedGeographic(crs), Self::DerivedGeographic(other_crs)) => {
                crs.is_equivalent_to(other_crs, criterion)
            }
            (Self::DerivedGeodetic(crs), Self::DerivedGeodetic(other_crs)) => {
                crs.is_equivalent_to(other_crs, criterion)
            }
            _ => false,
        }
    }
}

impl From<GeodeticBaseCrs> for DerivedGeodeticBaseCrs {
    fn from(crs: GeodeticBaseCrs) -> Self {
        match crs {
            GeodeticBaseCrs::Geographic(crs) => Self::Geographic(crs),
            GeodeticBaseCrs::Geodetic(crs) => Self::Geodetic(crs),
        }
    }
}

impl From<DerivedGeodeticBaseCrs> for Crs {
    fn from(crs: DerivedGeodeticBaseCrs) -> Self {
        match crs {
            DerivedGeodeticBaseCrs::Geographic(crs) => Crs::Geographic(crs),
            DerivedGeodeticBaseCrs::Geodetic(crs) => Crs::Geodetic(crs),
            DerivedGeodeticBaseCrs::DerivedGeographic(crs) => Crs::DerivedGeographic(crs),
            DerivedGeodeticBaseCrs::DerivedGeodetic(crs) => Crs::DerivedGeodetic(crs),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct DerivedGeographicCrs {
    pub name: String,
    pub identifiers: Vec<Identifier>,
    pub remarks: String,
    pub domains: Vec<ObjectDomain>,
    pub base_crs: Box<DerivedGeodeticBaseCrs>,
    pub deriving_conversion: Conversion,
    pub coordinate_system: EllipsoidalCs,
}

impl DerivedGeographicCrs {
    pub fn is_equivalent_to(&self, other: &Self, criterion: Criterion) -> bool {
        // DerivedCRS::_isEquivalentTo, whose datum comparison the base CRS comparison covers
        let cs_and_conversion_equivalent = if criterion == Criterion::Strict {
            self.name.eq_ignore_ascii_case(&other.name)
                && self
                    .coordinate_system
                    .is_strictly_equivalent_to(&other.coordinate_system)
                && self
                    .deriving_conversion
                    .is_strictly_equivalent_to(&other.deriving_conversion)
        } else {
            self.coordinate_system
                .is_equivalent_to(&other.coordinate_system)
                && self.deriving_conversion.is_equivalent_to(
                    &other.deriving_conversion,
                    self.base_crs.datum().ellipsoid(),
                    other.base_crs.datum().ellipsoid(),
                )
        };
        cs_and_conversion_equivalent && self.base_crs.is_equivalent_to(&other.base_crs, criterion)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct DerivedGeodeticCrs {
    pub name: String,
    pub identifiers: Vec<Identifier>,
    pub remarks: String,
    pub domains: Vec<ObjectDomain>,
    pub base_crs: Box<DerivedGeodeticBaseCrs>,
    pub deriving_conversion: Conversion,
    pub coordinate_system: GeodeticCs,
}

impl DerivedGeodeticCrs {
    pub fn is_spherical_planetocentric(&self) -> bool {
        // a DerivedGeodeticCRS is a GeodeticCRS
        is_spherical_planetocentric(&self.coordinate_system)
    }

    pub fn is_equivalent_to(&self, other: &Self, criterion: Criterion) -> bool {
        // DerivedCRS::_isEquivalentTo, whose datum comparison the base CRS comparison covers
        let cs_and_conversion_equivalent = if criterion == Criterion::Strict {
            self.name.eq_ignore_ascii_case(&other.name)
                && self
                    .coordinate_system
                    .is_strictly_equivalent_to(&other.coordinate_system)
                && self
                    .deriving_conversion
                    .is_strictly_equivalent_to(&other.deriving_conversion)
        } else {
            self.coordinate_system
                .is_equivalent_to(&other.coordinate_system)
                && self.deriving_conversion.is_equivalent_to(
                    &other.deriving_conversion,
                    self.base_crs.datum().ellipsoid(),
                    other.base_crs.datum().ellipsoid(),
                )
        };
        cs_and_conversion_equivalent && self.base_crs.is_equivalent_to(&other.base_crs, criterion)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct DerivedVerticalCrs {
    pub name: String,
    pub identifiers: Vec<Identifier>,
    pub remarks: String,
    pub domains: Vec<ObjectDomain>,
    pub base_crs: Box<VerticalCrs>,
    pub deriving_conversion: Conversion,
    pub coordinate_system: VerticalCs,
}

impl DerivedVerticalCrs {
    pub fn is_equivalent_to(&self, other: &Self, criterion: Criterion) -> bool {
        // DerivedCRS::_isEquivalentTo, whose datum comparison the base CRS comparison covers
        let conversion = &self.deriving_conversion;
        let other_conversion = &other.deriving_conversion;
        let cs_and_conversion_equivalent = if criterion == Criterion::Strict {
            self.name.eq_ignore_ascii_case(&other.name)
                && self
                    .coordinate_system
                    .is_strictly_equivalent_to(&other.coordinate_system)
                && conversion.is_strictly_equivalent_to(other_conversion)
        } else {
            self.coordinate_system
                .is_equivalent_to(&other.coordinate_system)
                && single_operations_are_equivalent(
                    &conversion.method,
                    &conversion.parameter_values,
                    &other_conversion.method,
                    &other_conversion.parameter_values,
                )
        };
        let bases_equivalent = if criterion == Criterion::Strict {
            self.base_crs.is_strictly_equivalent_to(&other.base_crs)
        } else {
            self.base_crs.is_equivalent_to(&other.base_crs)
        };
        cs_and_conversion_equivalent && bases_equivalent
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ExtractedGeographicCrs<'a> {
    Geographic(&'a GeographicCrs),
    DerivedGeographic(&'a DerivedGeographicCrs),
}

impl<'a> ExtractedGeographicCrs<'a> {
    pub fn name(&self) -> &'a str {
        match self {
            Self::Geographic(crs) => &crs.name,
            Self::DerivedGeographic(crs) => &crs.name,
        }
    }

    pub fn identifiers(&self) -> &'a [Identifier] {
        match self {
            Self::Geographic(crs) => &crs.identifiers,
            Self::DerivedGeographic(crs) => &crs.identifiers,
        }
    }

    pub fn datum(&self) -> &'a GeodeticDatum {
        // crs.cpp builds a DerivedGeographicCRS on its base CRS's datum
        match self {
            Self::Geographic(crs) => &crs.datum,
            Self::DerivedGeographic(crs) => crs.base_crs.datum(),
        }
    }

    pub fn coordinate_system(&self) -> &'a EllipsoidalCs {
        match self {
            Self::Geographic(crs) => &crs.coordinate_system,
            Self::DerivedGeographic(crs) => &crs.coordinate_system,
        }
    }

    pub fn to_crs(&self) -> Crs {
        match self {
            Self::Geographic(crs) => Crs::Geographic((*crs).clone()),
            Self::DerivedGeographic(crs) => Crs::DerivedGeographic((*crs).clone()),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ExtractedVerticalCrs<'a> {
    Vertical(&'a VerticalCrs),
    DerivedVertical(&'a DerivedVerticalCrs),
}

impl<'a> ExtractedVerticalCrs<'a> {
    pub fn name(&self) -> &'a str {
        match self {
            Self::Vertical(crs) => &crs.name,
            Self::DerivedVertical(crs) => &crs.name,
        }
    }

    pub fn datum(&self) -> &'a VerticalDatum {
        // crs.cpp builds a DerivedVerticalCRS on its base CRS's datum
        match self {
            Self::Vertical(crs) => &crs.datum,
            Self::DerivedVertical(crs) => &crs.base_crs.datum,
        }
    }

    pub fn coordinate_system(&self) -> &'a VerticalCs {
        match self {
            Self::Vertical(crs) => &crs.coordinate_system,
            Self::DerivedVertical(crs) => &crs.coordinate_system,
        }
    }

    pub fn geoid_models(&self) -> &'a [GeoidModel] {
        match self {
            Self::Vertical(crs) => &crs.geoid_models,
            Self::DerivedVertical(_) => &[],
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct BoundCrs {
    pub name: String,
    pub identifiers: Vec<Identifier>,
    pub remarks: String,
    pub domains: Vec<ObjectDomain>,
    pub source_crs: Arc<Crs>,
    pub target_crs: Arc<Crs>,
    pub transformation: Transformation,
}

impl BoundCrs {
    pub fn is_equivalent_to(&self, other: &Self, criterion: Criterion) -> bool {
        // BoundCRS::_isEquivalentTo
        let strict = criterion == Criterion::Strict;
        let transformations_equivalent = if strict {
            self.transformation
                .is_strictly_equivalent_to(&other.transformation)
        } else {
            self.transformation.is_equivalent_to(&other.transformation)
        };
        (!strict || self.name.eq_ignore_ascii_case(&other.name))
            && self
                .source_crs
                .is_equivalent_to(&other.source_crs, criterion)
            && self
                .target_crs
                .is_equivalent_to(&other.target_crs, criterion)
            && transformations_equivalent
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct GeoidModel {
    pub name: String,
    pub identifiers: Vec<Identifier>,
    pub interpolation_crs: Option<Arc<Crs>>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct VerticalCrs {
    pub name: String,
    pub identifiers: Vec<Identifier>,
    pub remarks: String,
    pub domains: Vec<ObjectDomain>,
    pub datum: VerticalDatum,
    pub coordinate_system: VerticalCs,
    pub geoid_models: Vec<GeoidModel>,
}

impl VerticalCrs {
    pub fn is_equivalent_to(&self, other: &Self) -> bool {
        // VerticalCRS::_isEquivalentTo, which leaves the geoid models out
        self.datum.is_equivalent_to(&other.datum)
            && self
                .coordinate_system
                .is_equivalent_to(&other.coordinate_system)
    }

    pub fn is_strictly_equivalent_to(&self, other: &Self) -> bool {
        self.name.eq_ignore_ascii_case(&other.name)
            && self.datum.is_strictly_equivalent_to(&other.datum)
            && self
                .coordinate_system
                .is_strictly_equivalent_to(&other.coordinate_system)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct CompoundCrs {
    pub name: String,
    pub identifiers: Vec<Identifier>,
    pub remarks: String,
    pub domains: Vec<ObjectDomain>,
    pub components: Vec<Crs>,
}

fn without_bound(crs: &Crs) -> &Crs {
    match crs {
        Crs::Bound(bound) => &bound.source_crs,
        other => other,
    }
}

impl CompoundCrs {
    pub fn check_components(components: &[Crs]) -> Result<(), Error> {
        // CompoundCRS::create, where a derived CRS is a CRS of the type it derives from
        let invalid = |reason: &str| Err(Error::InvalidCompoundCrs(reason.to_string()));
        let [first, second, ..] = components else {
            return invalid("compound CRS should have at least 2 components");
        };
        let first = without_bound(first);
        let second = without_bound(second);
        let second_is_vertical = matches!(second, Crs::Vertical(_) | Crs::DerivedVertical(_));
        let second_is_vertical_or_one_axis_engineering = second_is_vertical
            || (matches!(second, Crs::Engineering(_) | Crs::DerivedEngineering(_))
                && axis_count(second) == 1);
        let second_is_temporal_or_parametric = matches!(
            second,
            Crs::Temporal(_)
                | Crs::DerivedTemporal(_)
                | Crs::Parametric(_)
                | Crs::DerivedParametric(_)
        );
        let allowed = match first {
            Crs::Geographic(_)
            | Crs::Projected(_)
            | Crs::DerivedProjected(_)
            | Crs::DerivedGeographic(_) => {
                second_is_temporal_or_parametric
                    || (axis_count(first) == 2 && second_is_vertical_or_one_axis_engineering)
            }
            Crs::Engineering(_) | Crs::DerivedEngineering(_) => {
                second_is_temporal_or_parametric || (axis_count(first) <= 2 && second_is_vertical)
            }
            Crs::Geodetic(_)
            | Crs::DerivedGeodetic(_)
            | Crs::Vertical(_)
            | Crs::DerivedVertical(_) => second_is_temporal_or_parametric,
            Crs::Bound(_)
            | Crs::Compound(_)
            | Crs::Temporal(_)
            | Crs::DerivedTemporal(_)
            | Crs::Parametric(_)
            | Crs::DerivedParametric(_) => false,
        };
        if !allowed {
            return invalid(
                "components of the compound CRS do not belong to one of the allowed combinations of http://docs.opengeospatial.org/as/18-005r5/18-005r5.html#34",
            );
        }
        Ok(())
    }

    pub fn is_equivalent_to(&self, other: &Self, criterion: Criterion) -> bool {
        // CompoundCRS::_isEquivalentTo
        (criterion != Criterion::Strict || self.name.eq_ignore_ascii_case(&other.name))
            && self.components.len() == other.components.len()
            && self
                .components
                .iter()
                .zip(&other.components)
                .all(|(component, other_component)| {
                    component.is_equivalent_to(other_component, criterion)
                })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct SingleCrs<Datum, Cs> {
    pub name: String,
    pub identifiers: Vec<Identifier>,
    pub remarks: String,
    pub domains: Vec<ObjectDomain>,
    pub datum: Datum,
    pub coordinate_system: Cs,
}

pub type EngineeringCrs = SingleCrs<EngineeringDatum, CoordinateSystem>;
pub type TemporalCrs = SingleCrs<TemporalDatum, TemporalCs>;
pub type ParametricCrs = SingleCrs<ParametricDatum, ParametricCs>;

fn unspecified_xy_matches_easting_northing(
    axes: &[CoordinateSystemAxis],
    other_axes: &[CoordinateSystemAxis],
) -> bool {
    // sf issue 2049: GDAL writes a local CRS with unspecified X and Y axes
    let unspecified = |axes: &[CoordinateSystemAxis]| {
        axes.iter()
            .all(|axis| axis.direction == AxisDirection::Unspecified)
    };
    let named = |axes: &[CoordinateSystemAxis], first: &str, second: &str| {
        axes[0].name == first && axes[1].name == second
    };
    axes.len() == 2
        && other_axes.len() == 2
        && (unspecified(axes) || unspecified(other_axes))
        && ((named(axes, "X", "Y") && named(other_axes, "Easting", "Northing"))
            || (named(other_axes, "X", "Y") && named(axes, "Easting", "Northing")))
}

impl<Datum, Cs> SingleCrs<Datum, Cs>
where
    Datum: SingleCrsDatum,
    Cs: Clone + Into<CoordinateSystem>,
{
    pub fn is_equivalent_to(&self, other: &Self) -> bool {
        // EngineeringCRS::_isEquivalentTo, whose X and Y case never applies to the one axis of a TemporalCRS or ParametricCRS
        if !self
            .datum
            .is_equivalent_by(&other.datum, Criterion::Equivalent)
        {
            return false;
        }
        let coordinate_system: CoordinateSystem = self.coordinate_system.clone().into();
        let other_coordinate_system: CoordinateSystem = other.coordinate_system.clone().into();
        if coordinate_system.is_equivalent_to(&other_coordinate_system) {
            return true;
        }
        match (&coordinate_system, &other_coordinate_system) {
            (CoordinateSystem::Cartesian(cs), CoordinateSystem::Cartesian(other_cs)) => {
                unspecified_xy_matches_easting_northing(&cs.axes, &other_cs.axes)
            }
            _ => false,
        }
    }

    pub fn is_strictly_equivalent_to(&self, other: &Self) -> bool {
        self.name.eq_ignore_ascii_case(&other.name)
            && self.datum.is_equivalent_by(&other.datum, Criterion::Strict)
            && self
                .coordinate_system
                .clone()
                .into()
                .is_strictly_equivalent_to(&other.coordinate_system.clone().into())
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct DerivedSingleCrs<Datum, Cs> {
    pub name: String,
    pub identifiers: Vec<Identifier>,
    pub remarks: String,
    pub domains: Vec<ObjectDomain>,
    pub base_crs: Box<DerivedSingleBaseCrs<Datum, Cs>>,
    pub deriving_conversion: Conversion,
    pub coordinate_system: Cs,
}

#[derive(Debug, Clone, PartialEq)]
pub enum DerivedSingleBaseCrs<Datum, Cs> {
    Single(SingleCrs<Datum, Cs>),
    Derived(DerivedSingleCrs<Datum, Cs>),
}

pub type DerivedEngineeringCrs = DerivedSingleCrs<EngineeringDatum, CoordinateSystem>;
pub type DerivedTemporalCrs = DerivedSingleCrs<TemporalDatum, TemporalCs>;
pub type DerivedParametricCrs = DerivedSingleCrs<ParametricDatum, ParametricCs>;

impl<Datum, Cs> DerivedSingleBaseCrs<Datum, Cs> {
    pub fn name(&self) -> &str {
        match self {
            Self::Single(crs) => &crs.name,
            Self::Derived(crs) => &crs.name,
        }
    }

    pub fn identifiers(&self) -> &[Identifier] {
        match self {
            Self::Single(crs) => &crs.identifiers,
            Self::Derived(crs) => &crs.identifiers,
        }
    }

    pub fn datum(&self) -> &Datum {
        match self {
            Self::Single(crs) => &crs.datum,
            Self::Derived(crs) => crs.base_crs.datum(),
        }
    }
}

impl<Datum, Cs> DerivedSingleCrs<Datum, Cs>
where
    Datum: SingleCrsDatum + Clone,
    Cs: Clone + Into<CoordinateSystem>,
{
    fn as_single_crs(&self) -> SingleCrs<Datum, Cs> {
        // crs.cpp DerivedCRSTemplate builds the CRS type it derives from on its base CRS's datum
        SingleCrs {
            name: self.name.clone(),
            identifiers: self.identifiers.clone(),
            remarks: self.remarks.clone(),
            domains: self.domains.clone(),
            datum: self.base_crs.datum().clone(),
            coordinate_system: self.coordinate_system.clone(),
        }
    }

    pub fn is_equivalent_to(&self, other: &Self, criterion: Criterion) -> bool {
        // DerivedCRS::_isEquivalentTo, whose datum comparison the base CRS comparison covers
        let conversion = &self.deriving_conversion;
        let other_conversion = &other.deriving_conversion;
        let coordinate_system: CoordinateSystem = self.coordinate_system.clone().into();
        let other_coordinate_system: CoordinateSystem = other.coordinate_system.clone().into();
        let cs_and_conversion_equivalent = if criterion == Criterion::Strict {
            self.name.eq_ignore_ascii_case(&other.name)
                && coordinate_system.is_strictly_equivalent_to(&other_coordinate_system)
                && conversion.is_strictly_equivalent_to(other_conversion)
        } else {
            coordinate_system.is_equivalent_to(&other_coordinate_system)
                && single_operations_are_equivalent(
                    &conversion.method,
                    &conversion.parameter_values,
                    &other_conversion.method,
                    &other_conversion.parameter_values,
                )
        };
        cs_and_conversion_equivalent && self.base_crs.is_equivalent_to(&other.base_crs, criterion)
    }
}

fn single_crs_is_equivalent_to<Datum, Cs>(
    crs: &SingleCrs<Datum, Cs>,
    other: &SingleCrs<Datum, Cs>,
    criterion: Criterion,
) -> bool
where
    Datum: SingleCrsDatum,
    Cs: Clone + Into<CoordinateSystem>,
{
    match criterion {
        Criterion::Strict => crs.is_strictly_equivalent_to(other),
        Criterion::Equivalent | Criterion::EquivalentExceptAxisOrderGeogcrs => {
            crs.is_equivalent_to(other)
        }
    }
}

impl<Datum, Cs> DerivedSingleBaseCrs<Datum, Cs>
where
    Datum: SingleCrsDatum + Clone,
    Cs: Clone + Into<CoordinateSystem>,
{
    pub fn is_equivalent_to(&self, other: &Self, criterion: Criterion) -> bool {
        match (self, other) {
            (Self::Single(crs), Self::Single(other_crs)) => {
                single_crs_is_equivalent_to(crs, other_crs, criterion)
            }
            (Self::Single(crs), Self::Derived(other_crs)) => {
                single_crs_is_equivalent_to(crs, &other_crs.as_single_crs(), criterion)
            }
            (Self::Derived(crs), Self::Derived(other_crs)) => {
                crs.is_equivalent_to(other_crs, criterion)
            }
            (Self::Derived(_), Self::Single(_)) => false,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Crs {
    Geographic(GeographicCrs),
    Geodetic(GeodeticCrs),
    Projected(ProjectedCrs),
    Bound(BoundCrs),
    Vertical(VerticalCrs),
    Compound(CompoundCrs),
    Engineering(EngineeringCrs),
    DerivedProjected(DerivedProjectedCrs),
    DerivedGeographic(DerivedGeographicCrs),
    DerivedGeodetic(DerivedGeodeticCrs),
    DerivedVertical(DerivedVerticalCrs),
    Temporal(TemporalCrs),
    Parametric(ParametricCrs),
    DerivedEngineering(DerivedEngineeringCrs),
    DerivedTemporal(DerivedTemporalCrs),
    DerivedParametric(DerivedParametricCrs),
}

impl Crs {
    pub fn name(&self) -> &str {
        match self {
            Self::Geographic(crs) => &crs.name,
            Self::Geodetic(crs) => &crs.name,
            Self::Projected(crs) => &crs.name,
            Self::Bound(crs) => &crs.name,
            Self::Vertical(crs) => &crs.name,
            Self::Compound(crs) => &crs.name,
            Self::Engineering(crs) => &crs.name,
            Self::DerivedProjected(crs) => &crs.name,
            Self::DerivedGeographic(crs) => &crs.name,
            Self::DerivedGeodetic(crs) => &crs.name,
            Self::DerivedVertical(crs) => &crs.name,
            Self::Temporal(crs) => &crs.name,
            Self::Parametric(crs) => &crs.name,
            Self::DerivedEngineering(crs) => &crs.name,
            Self::DerivedTemporal(crs) => &crs.name,
            Self::DerivedParametric(crs) => &crs.name,
        }
    }

    #[cfg(feature = "registry")]
    pub(crate) fn is_engineering(&self) -> bool {
        matches!(self, Self::Engineering(_) | Self::DerivedEngineering(_))
    }

    pub fn identifiers(&self) -> &[Identifier] {
        match self {
            Self::Geographic(crs) => &crs.identifiers,
            Self::Geodetic(crs) => &crs.identifiers,
            Self::Projected(crs) => &crs.identifiers,
            Self::Bound(crs) => &crs.identifiers,
            Self::Vertical(crs) => &crs.identifiers,
            Self::Compound(crs) => &crs.identifiers,
            Self::Engineering(crs) => &crs.identifiers,
            Self::DerivedProjected(crs) => &crs.identifiers,
            Self::DerivedGeographic(crs) => &crs.identifiers,
            Self::DerivedGeodetic(crs) => &crs.identifiers,
            Self::DerivedVertical(crs) => &crs.identifiers,
            Self::Temporal(crs) => &crs.identifiers,
            Self::Parametric(crs) => &crs.identifiers,
            Self::DerivedEngineering(crs) => &crs.identifiers,
            Self::DerivedTemporal(crs) => &crs.identifiers,
            Self::DerivedParametric(crs) => &crs.identifiers,
        }
    }

    pub fn is_equivalent_to(&self, other: &Self, criterion: Criterion) -> bool {
        let strict = criterion == Criterion::Strict;
        match (self, other) {
            (Self::Geographic(crs), Self::Geographic(other_crs)) => {
                crs.is_equivalent_to(other_crs, criterion)
            }
            (Self::Geodetic(crs), Self::Geodetic(other_crs)) if strict => {
                crs.is_strictly_equivalent_to(other_crs)
            }
            (Self::Geodetic(crs), Self::Geodetic(other_crs)) => crs.is_equivalent_to(other_crs),
            (Self::Projected(crs), Self::Projected(other_crs)) => {
                crs.is_equivalent_to(other_crs, criterion)
            }
            (Self::Bound(crs), Self::Bound(other_crs)) => {
                crs.is_equivalent_to(other_crs, criterion)
            }
            (Self::Vertical(crs), Self::Vertical(other_crs)) if strict => {
                crs.is_strictly_equivalent_to(other_crs)
            }
            (Self::Vertical(crs), Self::Vertical(other_crs)) => crs.is_equivalent_to(other_crs),
            (Self::Compound(crs), Self::Compound(other_crs)) => {
                crs.is_equivalent_to(other_crs, criterion)
            }
            (Self::Engineering(crs), Self::Engineering(other_crs)) => {
                single_crs_is_equivalent_to(crs, other_crs, criterion)
            }
            (Self::Engineering(crs), Self::DerivedEngineering(other_crs)) => {
                single_crs_is_equivalent_to(crs, &other_crs.as_single_crs(), criterion)
            }
            (Self::DerivedEngineering(crs), Self::DerivedEngineering(other_crs)) => {
                crs.is_equivalent_to(other_crs, criterion)
            }
            (Self::Temporal(crs), Self::Temporal(other_crs)) => {
                single_crs_is_equivalent_to(crs, other_crs, criterion)
            }
            (Self::Temporal(crs), Self::DerivedTemporal(other_crs)) => {
                single_crs_is_equivalent_to(crs, &other_crs.as_single_crs(), criterion)
            }
            (Self::DerivedTemporal(crs), Self::DerivedTemporal(other_crs)) => {
                crs.is_equivalent_to(other_crs, criterion)
            }
            (Self::Parametric(crs), Self::Parametric(other_crs)) => {
                single_crs_is_equivalent_to(crs, other_crs, criterion)
            }
            (Self::Parametric(crs), Self::DerivedParametric(other_crs)) => {
                single_crs_is_equivalent_to(crs, &other_crs.as_single_crs(), criterion)
            }
            (Self::DerivedParametric(crs), Self::DerivedParametric(other_crs)) => {
                crs.is_equivalent_to(other_crs, criterion)
            }
            (Self::DerivedProjected(crs), Self::DerivedProjected(other_crs)) => {
                crs.is_equivalent_to(other_crs, criterion)
            }
            (Self::DerivedGeographic(crs), Self::DerivedGeographic(other_crs)) => {
                crs.is_equivalent_to(other_crs, criterion)
            }
            (Self::DerivedGeodetic(crs), Self::DerivedGeodetic(other_crs)) => {
                crs.is_equivalent_to(other_crs, criterion)
            }
            (Self::DerivedVertical(crs), Self::DerivedVertical(other_crs)) => {
                crs.is_equivalent_to(other_crs, criterion)
            }
            _ => false,
        }
    }

    fn geodetic_datums_are_equivalent_without_aliases(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Compound(crs), Self::Compound(other_crs)) => {
                crs.components.iter().zip(&other_crs.components).all(
                    |(component, other_component)| {
                        component.geodetic_datums_are_equivalent_without_aliases(other_component)
                    },
                )
            }
            (Self::Bound(crs), Self::Bound(other_crs)) => {
                crs.source_crs
                    .geodetic_datums_are_equivalent_without_aliases(&other_crs.source_crs)
                    && crs
                        .target_crs
                        .geodetic_datums_are_equivalent_without_aliases(&other_crs.target_crs)
            }
            _ => match (
                self.extract_geodetic_datum(),
                other.extract_geodetic_datum(),
            ) {
                (Some(datum), Some(other_datum)) => {
                    datum.reference_frame_is_equivalent_without_aliases_to(other_datum)
                }
                _ => true,
            },
        }
    }

    pub(crate) fn is_equivalent_without_aliases_to(
        &self,
        other: &Self,
        criterion: Criterion,
    ) -> bool {
        // CRS::_isEquivalentTo with no DatabaseContext, where datum names match without the aliases of proj.db
        self.is_equivalent_to(other, criterion)
            && self.geodetic_datums_are_equivalent_without_aliases(other)
    }

    pub(crate) fn extract_geodetic_datum(&self) -> Option<&GeodeticDatum> {
        // proj's CRS::extractGeodeticCRS
        match self {
            Self::Geographic(crs) => Some(&crs.datum),
            Self::Geodetic(crs) => Some(&crs.datum),
            Self::Projected(crs) => Some(crs.base_crs.datum()),
            Self::DerivedProjected(crs) => Some(crs.base_crs.base_crs.datum()),
            Self::DerivedGeographic(crs) => Some(crs.base_crs.datum()),
            Self::DerivedGeodetic(crs) => Some(crs.base_crs.datum()),
            Self::Bound(crs) => crs.source_crs.extract_geodetic_datum(),
            Self::Compound(crs) => crs.components.iter().find_map(Crs::extract_geodetic_datum),
            Self::Vertical(_)
            | Self::Engineering(_)
            | Self::DerivedVertical(_)
            | Self::Temporal(_)
            | Self::Parametric(_)
            | Self::DerivedEngineering(_)
            | Self::DerivedTemporal(_)
            | Self::DerivedParametric(_) => None,
        }
    }

    pub fn extract_geographic_crs(&self) -> Option<ExtractedGeographicCrs<'_>> {
        // proj's CRS::extractGeographicCRS through extractGeodeticCRSRaw, where a DerivedGeographicCRS is a GeographicCRS
        match self {
            Self::Geographic(crs) => Some(ExtractedGeographicCrs::Geographic(crs)),
            Self::DerivedGeographic(crs) => Some(ExtractedGeographicCrs::DerivedGeographic(crs)),
            Self::Geodetic(_)
            | Self::Vertical(_)
            | Self::Engineering(_)
            | Self::DerivedGeodetic(_)
            | Self::DerivedVertical(_)
            | Self::Temporal(_)
            | Self::Parametric(_)
            | Self::DerivedEngineering(_)
            | Self::DerivedTemporal(_)
            | Self::DerivedParametric(_) => None,
            Self::Projected(crs) => crs
                .base_crs
                .as_geographic()
                .map(ExtractedGeographicCrs::Geographic),
            Self::DerivedProjected(crs) => crs
                .base_crs
                .base_crs
                .as_geographic()
                .map(ExtractedGeographicCrs::Geographic),
            Self::Bound(crs) => crs.source_crs.extract_geographic_crs(),
            Self::Compound(crs) => crs.components.iter().find_map(Crs::extract_geographic_crs),
        }
    }

    pub fn extract_vertical_crs(&self) -> Option<ExtractedVerticalCrs<'_>> {
        // proj's CRS::extractVerticalCRS
        match self {
            Self::Vertical(crs) => Some(ExtractedVerticalCrs::Vertical(crs)),
            Self::DerivedVertical(crs) => Some(ExtractedVerticalCrs::DerivedVertical(crs)),
            Self::Bound(crs) => crs.source_crs.extract_vertical_crs(),
            Self::Compound(crs) => crs.components.iter().find_map(Crs::extract_vertical_crs),
            Self::Geographic(_)
            | Self::Geodetic(_)
            | Self::Projected(_)
            | Self::Engineering(_)
            | Self::DerivedProjected(_)
            | Self::DerivedGeographic(_)
            | Self::DerivedGeodetic(_)
            | Self::Temporal(_)
            | Self::Parametric(_)
            | Self::DerivedEngineering(_)
            | Self::DerivedTemporal(_)
            | Self::DerivedParametric(_) => None,
        }
    }
}
