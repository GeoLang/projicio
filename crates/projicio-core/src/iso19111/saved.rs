use std::ops::RangeInclusive;
use std::sync::Arc;

use serde_json::{Map, Number, Value};

use super::common::{Measure, ObjectDomain, UnitOfMeasure, UnitType};
use super::coordinate_operation::{
    ConcatenatedOperation, CoordinateEpochs, CoordinateOperation, PointMotionOperation,
    ProjBasedOperation, ProjStringOperation, VerticalHorizontalCrs,
};
use super::coordinate_system::{
    AffineCs, AxisDirection, CartesianCs, CoordinateSystem, CoordinateSystemAxis, EllipsoidalCs,
    GeodeticCs, Meridian, OrdinalCs, ParametricCs, RangeMeaning, SphericalCs, TemporalCs,
    TemporalCsType, VerticalCs,
};
use super::crs::{
    BoundCrs, CompoundCrs, Crs, DerivedGeodeticBaseCrs, DerivedGeodeticCrs, DerivedGeographicCrs,
    DerivedProjectedCrs, DerivedSingleBaseCrs, DerivedSingleCrs, DerivedVerticalCrs,
    GeodeticBaseCrs, GeodeticCrs, GeographicCrs, GeoidModel, ProjectedCrs, SingleCrs, VerticalCrs,
    Wkt1CompoundForm,
};
use super::datum::{
    DatumEnsemble, DynamicFrame, Ellipsoid, EllipsoidShape, EngineeringDatum, GeodeticDatum,
    GeodeticReferenceFrame, ParametricDatum, PrimeMeridian, TemporalDatum, VerticalDatum,
    VerticalReferenceFrame,
};
use super::metadata::{Extent, GeographicBoundingBox, Identifier, TemporalExtent, VerticalExtent};
use super::operation::{
    Conversion, OperationMethod, OperationParameter, OperationParameterValue, ParameterValue,
    Transformation,
};

pub(crate) trait Saved: Sized {
    fn to_saved(&self) -> Value;

    fn from_saved(value: &Value) -> Result<Self, String>;
}

pub(crate) fn saved_object(value: &Value) -> Result<&Map<String, Value>, String> {
    value
        .as_object()
        .ok_or_else(|| format!("expected an object, got {value}"))
}

pub(crate) fn saved_field<T: Saved>(object: &Map<String, Value>, key: &str) -> Result<T, String> {
    let value = object.get(key).ok_or_else(|| format!("{key} is missing"))?;
    T::from_saved(value).map_err(|reason| format!("{key}: {reason}"))
}

macro_rules! saved_struct {
    ($type:ident $(<$($generic:ident),+>)? { $($field:ident),+ $(,)? } $(, $check:expr)?) => {
        impl$(<$($generic: $crate::iso19111::saved::Saved),+>)? $crate::iso19111::saved::Saved
            for $type$(<$($generic),+>)?
        {
            fn to_saved(&self) -> serde_json::Value {
                let mut object = serde_json::Map::new();
                $(object.insert(stringify!($field).to_string(), $crate::iso19111::saved::Saved::to_saved(&self.$field));)+
                serde_json::Value::Object(object)
            }

            fn from_saved(value: &serde_json::Value) -> Result<Self, String> {
                let object = $crate::iso19111::saved::saved_object(value)?;
                let read = Self {
                    $($field: $crate::iso19111::saved::saved_field(object, stringify!($field))?,)+
                };
                $($check(&read)?;)?
                Ok(read)
            }
        }
    };
}
pub(crate) use saved_struct;

fn tagged(tag: &str, inner: Value) -> Value {
    let mut object = match inner {
        Value::Object(object) => object,
        other => Map::from_iter([("value".to_string(), other)]),
    };
    object.insert("type".to_string(), Value::String(tag.to_string()));
    Value::Object(object)
}

fn tag_of(value: &Value) -> Result<&str, String> {
    saved_object(value)?
        .get("type")
        .and_then(Value::as_str)
        .ok_or_else(|| format!("{value} has no type"))
}

fn tagged_value(value: &Value) -> Result<&Value, String> {
    saved_object(value)?
        .get("value")
        .ok_or_else(|| format!("{value} has no value"))
}

macro_rules! saved_enum {
    ($type:ident $(<$($generic:ident),+>)? { $($variant:ident => $tag:literal),+ $(,)? }) => {
        impl$(<$($generic: Saved),+>)? Saved for $type$(<$($generic),+>)? {
            fn to_saved(&self) -> Value {
                match self {
                    $(Self::$variant(inner) => tagged($tag, inner.to_saved()),)+
                }
            }

            fn from_saved(value: &Value) -> Result<Self, String> {
                match tag_of(value)? {
                    $($tag => Ok(Self::$variant(Saved::from_saved(value)?)),)+
                    other => Err(format!("{other} is not a {}", stringify!($type))),
                }
            }
        }
    };
}

macro_rules! saved_names {
    ($type:ident { $($variant:ident => $name:literal),+ $(,)? }) => {
        impl Saved for $type {
            fn to_saved(&self) -> Value {
                Value::String(match self { $(Self::$variant => $name,)+ }.to_string())
            }

            fn from_saved(value: &Value) -> Result<Self, String> {
                match value.as_str() {
                    $(Some($name) => Ok(Self::$variant),)+
                    _ => Err(format!("{value} is not a {}", stringify!($type))),
                }
            }
        }
    };
}

impl Saved for f64 {
    fn to_saved(&self) -> Value {
        // json numbers have no infinity or NaN
        match Number::from_f64(*self) {
            Some(number) => Value::Number(number),
            None => Value::String(self.to_string()),
        }
    }

    fn from_saved(value: &Value) -> Result<Self, String> {
        let not_a_number = || format!("{value} is not a number");
        match value {
            Value::Number(number) => number.as_f64().ok_or_else(not_a_number),
            Value::String(text) => text
                .parse::<f64>()
                .ok()
                .filter(|number| !number.is_finite())
                .ok_or_else(not_a_number),
            _ => Err(not_a_number()),
        }
    }
}

impl Saved for i32 {
    fn to_saved(&self) -> Value {
        Value::from(*self)
    }

    fn from_saved(value: &Value) -> Result<Self, String> {
        value
            .as_i64()
            .and_then(|number| i32::try_from(number).ok())
            .ok_or_else(|| format!("{value} is not a 32 bit integer"))
    }
}

impl Saved for bool {
    fn to_saved(&self) -> Value {
        Value::Bool(*self)
    }

    fn from_saved(value: &Value) -> Result<Self, String> {
        value
            .as_bool()
            .ok_or_else(|| format!("{value} is not true or false"))
    }
}

impl Saved for String {
    fn to_saved(&self) -> Value {
        Value::String(self.clone())
    }

    fn from_saved(value: &Value) -> Result<Self, String> {
        value
            .as_str()
            .map(str::to_string)
            .ok_or_else(|| format!("{value} is not a string"))
    }
}

impl<T: Saved> Saved for Vec<T> {
    fn to_saved(&self) -> Value {
        Value::Array(self.iter().map(Saved::to_saved).collect())
    }

    fn from_saved(value: &Value) -> Result<Self, String> {
        value
            .as_array()
            .ok_or_else(|| format!("{value} is not an array"))?
            .iter()
            .enumerate()
            .map(|(index, item)| {
                T::from_saved(item).map_err(|reason| format!("[{index}]: {reason}"))
            })
            .collect()
    }
}

impl<T: Saved> Saved for Option<T> {
    fn to_saved(&self) -> Value {
        self.as_ref().map_or(Value::Null, Saved::to_saved)
    }

    fn from_saved(value: &Value) -> Result<Self, String> {
        match value {
            Value::Null => Ok(None),
            value => T::from_saved(value).map(Some),
        }
    }
}

impl<T: Saved> Saved for Arc<T> {
    fn to_saved(&self) -> Value {
        (**self).to_saved()
    }

    fn from_saved(value: &Value) -> Result<Self, String> {
        T::from_saved(value).map(Arc::new)
    }
}

impl<T: Saved> Saved for Box<T> {
    fn to_saved(&self) -> Value {
        (**self).to_saved()
    }

    fn from_saved(value: &Value) -> Result<Self, String> {
        T::from_saved(value).map(Box::new)
    }
}

saved_names!(UnitType {
    Unknown => "unknown",
    None => "none",
    Angular => "angular",
    Linear => "linear",
    Scale => "scale",
    Time => "time",
    Parametric => "parametric",
});
saved_struct!(UnitOfMeasure {
    name,
    conversion_to_si,
    unit_type,
    code_space,
    code
});
saved_struct!(Measure { value, unit });
saved_struct!(ObjectDomain {
    scope,
    domain_of_validity
});
saved_struct!(Identifier {
    code_space,
    code,
    version,
    authority_citation,
    uri
});
saved_struct!(GeographicBoundingBox {
    west_longitude,
    south_latitude,
    east_longitude,
    north_latitude
});
saved_struct!(VerticalExtent {
    minimum,
    maximum,
    unit
});
saved_struct!(TemporalExtent { start, end });
saved_struct!(Extent {
    description,
    geographic_bounding_box,
    vertical_extent,
    temporal_extent
});

impl Saved for EllipsoidShape {
    fn to_saved(&self) -> Value {
        match self {
            Self::Sphere => tagged("Sphere", Value::Null),
            Self::InverseFlattening(inverse_flattening) => {
                tagged("InverseFlattening", inverse_flattening.to_saved())
            }
            Self::SemiMinorAxis(semi_minor_axis) => {
                tagged("SemiMinorAxis", semi_minor_axis.to_saved())
            }
        }
    }

    fn from_saved(value: &Value) -> Result<Self, String> {
        match tag_of(value)? {
            "Sphere" => Ok(Self::Sphere),
            "InverseFlattening" => Ok(Self::InverseFlattening(f64::from_saved(tagged_value(
                value,
            )?)?)),
            "SemiMinorAxis" => Ok(Self::SemiMinorAxis(Measure::from_saved(value)?)),
            other => Err(format!("{other} is not an ellipsoid shape")),
        }
    }
}
saved_struct!(Ellipsoid {
    name,
    identifiers,
    semi_major_axis,
    shape,
    celestial_body
});
saved_struct!(PrimeMeridian {
    name,
    identifiers,
    longitude
});
saved_struct!(DynamicFrame {
    frame_reference_epoch,
    deformation_model_name
});
saved_struct!(GeodeticReferenceFrame {
    name,
    identifiers,
    remarks,
    domains,
    anchor,
    anchor_epoch,
    ellipsoid,
    prime_meridian,
    dynamic
});
saved_struct!(DatumEnsemble<Member> {
    name,
    identifiers,
    members,
    accuracy
});
saved_enum!(GeodeticDatum {
    ReferenceFrame => "GeodeticReferenceFrame",
    Ensemble => "DatumEnsemble",
});
saved_struct!(VerticalReferenceFrame {
    name,
    identifiers,
    remarks,
    domains,
    anchor,
    anchor_epoch,
    dynamic,
    wkt1_datum_type
});
saved_enum!(VerticalDatum {
    ReferenceFrame => "VerticalReferenceFrame",
    Ensemble => "DatumEnsemble",
});
saved_struct!(EngineeringDatum {
    name,
    identifiers,
    remarks,
    domains,
    anchor
});
saved_struct!(TemporalDatum {
    name,
    identifiers,
    remarks,
    domains,
    calendar,
    temporal_origin
});
saved_struct!(ParametricDatum {
    name,
    identifiers,
    remarks,
    domains,
    anchor
});

impl Saved for AxisDirection {
    fn to_saved(&self) -> Value {
        Value::String(self.as_str().to_string())
    }

    fn from_saved(value: &Value) -> Result<Self, String> {
        value
            .as_str()
            .and_then(AxisDirection::from_name)
            .ok_or_else(|| format!("{value} is not an axis direction"))
    }
}
saved_names!(RangeMeaning {
    Exact => "exact",
    Wraparound => "wraparound",
});
saved_struct!(Meridian { longitude });
saved_struct!(CoordinateSystemAxis {
    name,
    identifiers,
    abbreviation,
    direction,
    unit,
    minimum_value,
    maximum_value,
    range_meaning,
    meridian
});

fn check_axis_count(
    axes: &[CoordinateSystemAxis],
    allowed: RangeInclusive<usize>,
) -> Result<(), String> {
    if allowed.contains(&axes.len()) {
        return Ok(());
    }
    Err(format!("{} axes, not {allowed:?}", axes.len()))
}

saved_struct!(EllipsoidalCs { identifiers, axes }, |read: &Self| {
    check_axis_count(&read.axes, 2..=3)
});
saved_struct!(CartesianCs { identifiers, axes }, |read: &Self| {
    check_axis_count(&read.axes, 2..=3)
});
saved_struct!(SphericalCs { identifiers, axes }, |read: &Self| {
    check_axis_count(&read.axes, 2..=3)
});
saved_enum!(GeodeticCs {
    Cartesian => "Cartesian",
    Spherical => "spherical",
});
saved_struct!(VerticalCs { identifiers, axes }, |read: &Self| {
    check_axis_count(&read.axes, 1..=1)
});
saved_struct!(AffineCs { identifiers, axes }, |read: &Self| {
    check_axis_count(&read.axes, 2..=3)
});
saved_struct!(OrdinalCs { identifiers, axes });
saved_names!(TemporalCsType {
    DateTime => "TemporalDateTime",
    Count => "TemporalCount",
    Measure => "TemporalMeasure",
});
saved_struct!(
    TemporalCs {
        identifiers,
        axes,
        temporal_type
    },
    |read: &Self| check_axis_count(&read.axes, 1..=1)
);
saved_struct!(ParametricCs { identifiers, axes }, |read: &Self| {
    check_axis_count(&read.axes, 1..=1)
});
saved_enum!(CoordinateSystem {
    Ellipsoidal => "ellipsoidal",
    Cartesian => "Cartesian",
    Affine => "affine",
    Spherical => "spherical",
    Vertical => "vertical",
    Ordinal => "ordinal",
    Temporal => "temporal",
    Parametric => "parametric",
});

saved_struct!(OperationMethod {
    name,
    identifiers,
    approximate_transverse_mercator
});
saved_struct!(OperationParameter { name, identifiers });

impl Saved for ParameterValue {
    fn to_saved(&self) -> Value {
        match self {
            Self::Measure(measure) => tagged("Measure", measure.to_saved()),
            Self::Integer(integer) => tagged("Integer", integer.to_saved()),
            Self::Filename(file_name) => tagged("Filename", file_name.to_saved()),
            Self::Text(text) => tagged("Text", text.to_saved()),
        }
    }

    fn from_saved(value: &Value) -> Result<Self, String> {
        match tag_of(value)? {
            "Measure" => Ok(Self::Measure(Measure::from_saved(value)?)),
            "Integer" => Ok(Self::Integer(i32::from_saved(tagged_value(value)?)?)),
            "Filename" => Ok(Self::Filename(String::from_saved(tagged_value(value)?)?)),
            "Text" => Ok(Self::Text(String::from_saved(tagged_value(value)?)?)),
            other => Err(format!("{other} is not a parameter value")),
        }
    }
}
saved_struct!(OperationParameterValue { parameter, value });
saved_struct!(Conversion {
    name,
    identifiers,
    method,
    parameter_values,
    interpolation_crs
});
saved_struct!(Transformation {
    name,
    identifiers,
    remarks,
    domains,
    source_crs,
    target_crs,
    interpolation_crs,
    method,
    parameter_values,
    accuracies,
    is_inverse_transformation,
    operation_version
});

impl Saved for Wkt1CompoundForm {
    fn to_saved(&self) -> Value {
        match self {
            Self::Original(compound) => tagged("Original", compound.to_saved()),
            Self::HorizontalPlusGeographic => tagged("HorizontalPlusGeographic", Value::Null),
        }
    }

    fn from_saved(value: &Value) -> Result<Self, String> {
        match tag_of(value)? {
            "Original" => Ok(Self::Original(Saved::from_saved(value)?)),
            "HorizontalPlusGeographic" => Ok(Self::HorizontalPlusGeographic),
            other => Err(format!("{other} is not a WKT1 compound form")),
        }
    }
}
saved_struct!(GeographicCrs {
    name,
    identifiers,
    remarks,
    domains,
    deprecated,
    datum,
    coordinate_system,
    coordinate_system_is_implicit,
    wkt1_compound_form
});
saved_struct!(GeodeticCrs {
    name,
    identifiers,
    remarks,
    domains,
    deprecated,
    datum,
    coordinate_system
});
saved_struct!(ProjectedCrs {
    name,
    identifiers,
    remarks,
    domains,
    deprecated,
    base_crs,
    conversion,
    coordinate_system,
    coordinate_system_is_implicit,
    wkt1_compound_form
});
saved_struct!(DerivedProjectedCrs {
    name,
    identifiers,
    remarks,
    domains,
    base_crs,
    deriving_conversion,
    coordinate_system
});
saved_enum!(GeodeticBaseCrs {
    Geographic => "GeographicCRS",
    Geodetic => "GeodeticCRS",
});
saved_enum!(DerivedGeodeticBaseCrs {
    Geographic => "GeographicCRS",
    Geodetic => "GeodeticCRS",
    DerivedGeographic => "DerivedGeographicCRS",
    DerivedGeodetic => "DerivedGeodeticCRS",
});
saved_struct!(DerivedGeographicCrs {
    name,
    identifiers,
    remarks,
    domains,
    base_crs,
    deriving_conversion,
    coordinate_system
});
saved_struct!(DerivedGeodeticCrs {
    name,
    identifiers,
    remarks,
    domains,
    base_crs,
    deriving_conversion,
    coordinate_system
});
saved_struct!(DerivedVerticalCrs {
    name,
    identifiers,
    remarks,
    domains,
    base_crs,
    deriving_conversion,
    coordinate_system
});
saved_struct!(BoundCrs {
    name,
    identifiers,
    remarks,
    domains,
    source_crs,
    target_crs,
    transformation
});
saved_struct!(GeoidModel {
    name,
    identifiers,
    interpolation_crs
});
saved_struct!(VerticalCrs {
    name,
    identifiers,
    remarks,
    domains,
    datum,
    coordinate_system,
    geoid_models
});
saved_struct!(
    CompoundCrs {
        name,
        identifiers,
        remarks,
        domains,
        components
    },
    |read: &Self| {
        CompoundCrs::check_components(&read.components).map_err(|error| error.to_string())
    }
);
saved_struct!(SingleCrs<Datum, Cs> {
    name,
    identifiers,
    remarks,
    domains,
    datum,
    coordinate_system
});
saved_struct!(DerivedSingleCrs<Datum, Cs> {
    name,
    identifiers,
    remarks,
    domains,
    base_crs,
    deriving_conversion,
    coordinate_system
});
saved_enum!(DerivedSingleBaseCrs<Datum, Cs> {
    Single => "SingleCRS",
    Derived => "DerivedCRS",
});
saved_enum!(Crs {
    Geographic => "GeographicCRS",
    Geodetic => "GeodeticCRS",
    Projected => "ProjectedCRS",
    Bound => "BoundCRS",
    Vertical => "VerticalCRS",
    Compound => "CompoundCRS",
    Engineering => "EngineeringCRS",
    DerivedProjected => "DerivedProjectedCRS",
    DerivedGeographic => "DerivedGeographicCRS",
    DerivedGeodetic => "DerivedGeodeticCRS",
    DerivedVertical => "DerivedVerticalCRS",
    Temporal => "TemporalCRS",
    Parametric => "ParametricCRS",
    DerivedEngineering => "DerivedEngineeringCRS",
    DerivedTemporal => "DerivedTemporalCRS",
    DerivedParametric => "DerivedParametricCRS",
});

saved_struct!(CoordinateEpochs { source, target });
saved_struct!(PointMotionOperation {
    name,
    identifiers,
    remarks,
    domains,
    crs,
    method,
    parameter_values,
    accuracies,
    coordinate_epochs
});
saved_struct!(ConcatenatedOperation {
    name,
    identifiers,
    remarks,
    domains,
    source_crs,
    target_crs,
    steps,
    accuracies
});
saved_names!(VerticalHorizontalCrs {
    Target => "target",
    Interpolation => "interpolation",
});
saved_struct!(ProjBasedOperation {
    name,
    remarks,
    domains,
    source_crs,
    target_crs,
    interpolation_crs,
    steps,
    inverse,
    horizontal_crs,
    restores_horizontal,
    accuracies
});
saved_struct!(ProjStringOperation {
    name,
    identifiers,
    remarks,
    domains,
    source_crs,
    target_crs,
    proj_string,
    accuracies
});

impl Saved for CoordinateOperation {
    fn to_saved(&self) -> Value {
        match self {
            Self::Conversion {
                conversion,
                source_crs,
                target_crs,
            } => {
                let mut object = Map::new();
                object.insert("conversion".to_string(), conversion.to_saved());
                object.insert("source_crs".to_string(), source_crs.to_saved());
                object.insert("target_crs".to_string(), target_crs.to_saved());
                tagged("Conversion", Value::Object(object))
            }
            Self::Transformation(transformation) => {
                tagged("Transformation", transformation.to_saved())
            }
            Self::PointMotion(operation) => tagged("PointMotionOperation", operation.to_saved()),
            Self::Concatenated(operation) => tagged("ConcatenatedOperation", operation.to_saved()),
            Self::ProjBased(operation) => tagged("ProjBasedOperation", operation.to_saved()),
            Self::ProjString(operation) => tagged("ProjStringOperation", operation.to_saved()),
        }
    }

    fn from_saved(value: &Value) -> Result<Self, String> {
        match tag_of(value)? {
            "Conversion" => {
                let object = saved_object(value)?;
                Ok(Self::Conversion {
                    conversion: saved_field(object, "conversion")?,
                    source_crs: saved_field(object, "source_crs")?,
                    target_crs: saved_field(object, "target_crs")?,
                })
            }
            "Transformation" => Ok(Self::Transformation(Saved::from_saved(value)?)),
            "PointMotionOperation" => Ok(Self::PointMotion(Saved::from_saved(value)?)),
            "ConcatenatedOperation" => Ok(Self::Concatenated(Saved::from_saved(value)?)),
            "ProjBasedOperation" => Ok(Self::ProjBased(Saved::from_saved(value)?)),
            "ProjStringOperation" => Ok(Self::ProjString(Saved::from_saved(value)?)),
            other => Err(format!("{other} is not a coordinate operation")),
        }
    }
}
