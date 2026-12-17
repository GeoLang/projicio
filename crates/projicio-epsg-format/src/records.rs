use crate::read::{self, Reader};
use crate::write::{self, StringTooLongError};
use std::collections::BTreeMap;

pub struct StringTable<'a> {
    strings: Vec<&'a str>,
}

impl<'a> StringTable<'a> {
    pub fn decode(payload: &'a [u8], record_count: usize) -> Option<Self> {
        let mut strings = Vec::new();
        let mut offset = 0;
        for _ in 0..record_count {
            let (text, len) = read::string_u16(payload, offset)?;
            strings.push(text);
            offset += len;
        }
        (offset == payload.len()).then_some(Self { strings })
    }

    pub fn get(&self, index: u32) -> Option<&'a str> {
        self.strings.get(index as usize).copied()
    }

    fn string(&self, reader: &mut Reader<'a>) -> Option<&'a str> {
        self.get(reader.code()?)
    }

    fn optional_string(&self, reader: &mut Reader<'a>) -> Option<Option<&'a str>> {
        match reader.code()? {
            0 => Some(None),
            reference => self.get(reference - 1).map(Some),
        }
    }
}

pub struct StringIndex<'a> {
    strings: Vec<&'a str>,
    indexes: BTreeMap<&'a str, u32>,
}

impl<'a> StringIndex<'a> {
    pub fn from_use_counts(use_counts: &BTreeMap<&'a str, usize>) -> Self {
        let mut counted: Vec<(&'a str, usize)> = use_counts
            .iter()
            .map(|(text, count)| (*text, *count))
            .collect();
        // the most used strings get the shortest varint indexes
        counted.sort_by(|left, right| right.1.cmp(&left.1).then(left.0.cmp(right.0)));
        let strings: Vec<&'a str> = counted.into_iter().map(|(text, _)| text).collect();
        let indexes = strings
            .iter()
            .zip(0u32..)
            .map(|(text, index)| (*text, index))
            .collect();
        Self { strings, indexes }
    }

    pub fn string_count(&self) -> usize {
        self.strings.len()
    }

    pub fn index(&self, text: &str) -> u32 {
        self.indexes[text]
    }

    pub fn encode(&self) -> Result<Vec<u8>, StringTooLongError> {
        let mut payload = Vec::new();
        for text in &self.strings {
            write::string_u16(&mut payload, text)?;
        }
        Ok(payload)
    }
}

pub fn decode_records<'a, T>(
    payload: &'a [u8],
    record_count: usize,
    mut decode: impl FnMut(&mut Reader<'a>) -> Option<T>,
) -> Option<Vec<T>> {
    let mut reader = Reader::new(payload);
    let records = (0..record_count)
        .map(|_| decode(&mut reader))
        .collect::<Option<Vec<T>>>()?;
    reader.is_exhausted().then_some(records)
}

fn write_code(out: &mut Vec<u8>, code: u32) {
    write::varint(out, u64::from(code));
}

fn write_string<'a>(out: &mut Vec<u8>, text: &'a str, strings: &mut impl FnMut(&'a str) -> u32) {
    write_code(out, strings(text));
}

fn write_optional_string<'a>(
    out: &mut Vec<u8>,
    text: Option<&'a str>,
    strings: &mut impl FnMut(&'a str) -> u32,
) {
    write::varint(out, text.map_or(0, |text| u64::from(strings(text)) + 1));
}

fn write_codes(out: &mut Vec<u8>, codes: &[u32]) {
    write::varint(out, codes.len() as u64);
    for code in codes {
        write_code(out, *code);
    }
}

fn read_codes(reader: &mut Reader<'_>) -> Option<Vec<u32>> {
    let count = reader.varint()?;
    (0..count).map(|_| reader.code()).collect()
}

fn read_if<T>(present: bool, decode: impl FnOnce() -> Option<T>) -> Option<Option<T>> {
    if present {
        decode().map(Some)
    } else {
        Some(None)
    }
}

fn find_tagged<T: Copy>(values: &[T], tag: u8, tag_of: impl Fn(T) -> u8) -> Option<T> {
    values.iter().copied().find(|value| tag_of(*value) == tag)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum UnitKind {
    Length = 1,
    Angle = 2,
    Scale = 3,
    Time = 4,
}

const UNIT_KINDS: [UnitKind; 4] = [
    UnitKind::Length,
    UnitKind::Angle,
    UnitKind::Scale,
    UnitKind::Time,
];

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UnitRecord<'a> {
    pub code: u32,
    pub name: &'a str,
    pub kind: UnitKind,
    // epsg gives sexagesimal angle units such as 9110 no factor
    pub to_si_factor: Option<f64>,
}

impl<'a> UnitRecord<'a> {
    pub fn encode(&self, out: &mut Vec<u8>, strings: &mut impl FnMut(&'a str) -> u32) {
        write_code(out, self.code);
        write_string(out, self.name, strings);
        write::u8(out, self.kind as u8);
        write::optional_decimal(out, self.to_si_factor);
    }

    pub fn decode(reader: &mut Reader<'a>, strings: &StringTable<'a>) -> Option<Self> {
        Some(Self {
            code: reader.code()?,
            name: strings.string(reader)?,
            kind: find_tagged(&UNIT_KINDS, reader.u8()?, |kind| kind as u8)?,
            to_si_factor: reader.optional_decimal()?,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum EllipsoidShape {
    InverseFlattening(f64),
    SemiMinorAxis(f64),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EllipsoidRecord<'a> {
    pub code: u32,
    pub name: &'a str,
    pub semi_major_axis: f64,
    pub unit_code: u32,
    pub shape: EllipsoidShape,
    // the name of the celestial_body row the ellipsoid references
    pub celestial_body: &'a str,
}

impl<'a> EllipsoidRecord<'a> {
    pub fn encode(&self, out: &mut Vec<u8>, strings: &mut impl FnMut(&'a str) -> u32) {
        write_code(out, self.code);
        write_string(out, self.name, strings);
        write::decimal(out, self.semi_major_axis);
        write_code(out, self.unit_code);
        write_ellipsoid_shape(out, self.shape);
        write_string(out, self.celestial_body, strings);
    }

    pub fn decode(reader: &mut Reader<'a>, strings: &StringTable<'a>) -> Option<Self> {
        Some(Self {
            code: reader.code()?,
            name: strings.string(reader)?,
            semi_major_axis: reader.decimal()?,
            unit_code: reader.code()?,
            shape: read_ellipsoid_shape(reader)?,
            celestial_body: strings.string(reader)?,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CelestialBodyRecord<'a> {
    pub name: &'a str,
    // in metres
    pub semi_major_axis: f64,
}

impl<'a> CelestialBodyRecord<'a> {
    pub fn encode(&self, out: &mut Vec<u8>, strings: &mut impl FnMut(&'a str) -> u32) {
        write_string(out, self.name, strings);
        write::decimal(out, self.semi_major_axis);
    }

    pub fn decode(reader: &mut Reader<'a>, strings: &StringTable<'a>) -> Option<Self> {
        Some(Self {
            name: strings.string(reader)?,
            semi_major_axis: reader.decimal()?,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PrimeMeridianRecord<'a> {
    pub code: u32,
    pub name: &'a str,
    pub longitude: f64,
    pub unit_code: u32,
}

impl<'a> PrimeMeridianRecord<'a> {
    pub fn encode(&self, out: &mut Vec<u8>, strings: &mut impl FnMut(&'a str) -> u32) {
        write_code(out, self.code);
        write_string(out, self.name, strings);
        write::decimal(out, self.longitude);
        write_code(out, self.unit_code);
    }

    pub fn decode(reader: &mut Reader<'a>, strings: &StringTable<'a>) -> Option<Self> {
        Some(Self {
            code: reader.code()?,
            name: strings.string(reader)?,
            longitude: reader.decimal()?,
            unit_code: reader.code()?,
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct DatumEnsemble {
    pub accuracy: f64,
    pub member_codes: Vec<u32>,
}

fn write_ensemble(out: &mut Vec<u8>, ensemble: Option<&DatumEnsemble>) {
    write::optional_decimal(out, ensemble.map(|ensemble| ensemble.accuracy));
    let member_codes = ensemble.map_or(&[][..], |ensemble| ensemble.member_codes.as_slice());
    write_codes(out, member_codes);
}

fn read_ensemble(reader: &mut Reader<'_>) -> Option<Option<DatumEnsemble>> {
    let accuracy = reader.optional_decimal()?;
    let member_codes = read_codes(reader)?;
    match accuracy {
        Some(accuracy) if !member_codes.is_empty() => Some(Some(DatumEnsemble {
            accuracy,
            member_codes,
        })),
        None if member_codes.is_empty() => Some(None),
        _ => None,
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct DatumRecord<'a> {
    pub code: u32,
    pub name: &'a str,
    pub ellipsoid_code: u32,
    pub prime_meridian_code: u32,
    // proj.db has "March 2011" for EPSG:1401
    pub publication_date: Option<&'a str>,
    // set only for dynamic datums
    pub frame_reference_epoch: Option<f64>,
    pub anchor_epoch: Option<f64>,
    pub ensemble: Option<DatumEnsemble>,
    pub usages: Vec<Usage<'a>>,
}

impl<'a> DatumRecord<'a> {
    pub fn encode(&self, out: &mut Vec<u8>, strings: &mut impl FnMut(&'a str) -> u32) {
        write_code(out, self.code);
        write_string(out, self.name, strings);
        write_code(out, self.ellipsoid_code);
        write_code(out, self.prime_meridian_code);
        write_optional_string(out, self.publication_date, strings);
        write::optional_decimal(out, self.frame_reference_epoch);
        write::optional_decimal(out, self.anchor_epoch);
        write_ensemble(out, self.ensemble.as_ref());
        write_usages(out, &self.usages, strings);
    }

    pub fn decode(reader: &mut Reader<'a>, strings: &StringTable<'a>) -> Option<Self> {
        Some(Self {
            code: reader.code()?,
            name: strings.string(reader)?,
            ellipsoid_code: reader.code()?,
            prime_meridian_code: reader.code()?,
            publication_date: strings.optional_string(reader)?,
            frame_reference_epoch: reader.optional_decimal()?,
            anchor_epoch: reader.optional_decimal()?,
            ensemble: read_ensemble(reader)?,
            usages: read_usages(reader, strings)?,
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct VerticalDatumRecord<'a> {
    pub code: u32,
    pub name: &'a str,
    // set only for dynamic datums
    pub frame_reference_epoch: Option<f64>,
    pub anchor_epoch: Option<f64>,
    pub ensemble: Option<DatumEnsemble>,
    pub usages: Vec<Usage<'a>>,
}

impl<'a> VerticalDatumRecord<'a> {
    pub fn encode(&self, out: &mut Vec<u8>, strings: &mut impl FnMut(&'a str) -> u32) {
        write_code(out, self.code);
        write_string(out, self.name, strings);
        write::optional_decimal(out, self.frame_reference_epoch);
        write::optional_decimal(out, self.anchor_epoch);
        write_ensemble(out, self.ensemble.as_ref());
        write_usages(out, &self.usages, strings);
    }

    pub fn decode(reader: &mut Reader<'a>, strings: &StringTable<'a>) -> Option<Self> {
        Some(Self {
            code: reader.code()?,
            name: strings.string(reader)?,
            frame_reference_epoch: reader.optional_decimal()?,
            anchor_epoch: reader.optional_decimal()?,
            ensemble: read_ensemble(reader)?,
            usages: read_usages(reader, strings)?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EngineeringDatumRecord<'a> {
    pub code: u32,
    pub name: &'a str,
    pub usages: Vec<Usage<'a>>,
}

impl<'a> EngineeringDatumRecord<'a> {
    pub fn encode(&self, out: &mut Vec<u8>, strings: &mut impl FnMut(&'a str) -> u32) {
        write_code(out, self.code);
        write_string(out, self.name, strings);
        write_usages(out, &self.usages, strings);
    }

    pub fn decode(reader: &mut Reader<'a>, strings: &StringTable<'a>) -> Option<Self> {
        Some(Self {
            code: reader.code()?,
            name: strings.string(reader)?,
            usages: read_usages(reader, strings)?,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum CoordinateSystemKind {
    Cartesian = 1,
    Ellipsoidal = 2,
    Vertical = 3,
    Spherical = 4,
}

const COORDINATE_SYSTEM_KINDS: [CoordinateSystemKind; 4] = [
    CoordinateSystemKind::Cartesian,
    CoordinateSystemKind::Ellipsoidal,
    CoordinateSystemKind::Vertical,
    CoordinateSystemKind::Spherical,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Axis<'a> {
    pub name: &'a str,
    pub abbreviation: &'a str,
    // epsg orientation text, such as "east" or "North along 90°E"
    pub orientation: &'a str,
    pub unit_code: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoordinateSystemRecord<'a> {
    pub code: u32,
    pub kind: CoordinateSystemKind,
    pub axes: Vec<Axis<'a>>,
}

impl<'a> CoordinateSystemRecord<'a> {
    pub fn encode(&self, out: &mut Vec<u8>, strings: &mut impl FnMut(&'a str) -> u32) {
        write_code(out, self.code);
        write::u8(out, self.kind as u8);
        write::varint(out, self.axes.len() as u64);
        for axis in &self.axes {
            write_string(out, axis.name, strings);
            write_string(out, axis.abbreviation, strings);
            write_string(out, axis.orientation, strings);
            write_code(out, axis.unit_code);
        }
    }

    pub fn decode(reader: &mut Reader<'a>, strings: &StringTable<'a>) -> Option<Self> {
        let code = reader.code()?;
        let kind = find_tagged(&COORDINATE_SYSTEM_KINDS, reader.u8()?, |kind| kind as u8)?;
        let axis_count = reader.varint()?;
        let axes = (0..axis_count)
            .map(|_| {
                Some(Axis {
                    name: strings.string(reader)?,
                    abbreviation: strings.string(reader)?,
                    orientation: strings.string(reader)?,
                    unit_code: reader.code()?,
                })
            })
            .collect::<Option<Vec<_>>>()?;
        Some(Self { code, kind, axes })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum GeodeticCrsType {
    Geographic2D = 1,
    Geographic3D = 2,
    Geocentric = 3,
    // proj.db's type "other", tagged after the CRS kind tags 4 to 8 it shares a byte with
    Other = 9,
}

const GEODETIC_CRS_TYPES: [GeodeticCrsType; 4] = [
    GeodeticCrsType::Geographic2D,
    GeodeticCrsType::Geographic3D,
    GeodeticCrsType::Geocentric,
    GeodeticCrsType::Other,
];

const PROJECTED_CRS_TAG: u8 = 4;
const VERTICAL_CRS_TAG: u8 = 5;
const ENGINEERING_CRS_TAG: u8 = 6;
const COMPOUND_CRS_TAG: u8 = 7;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CrsDefinitionKind {
    Geodetic {
        geodetic_type: GeodeticCrsType,
        datum_code: u32,
        coordinate_system_code: u32,
    },
    Projected {
        base_crs_code: u32,
        conversion_code: u32,
        coordinate_system_code: u32,
    },
    Vertical {
        datum_code: u32,
        coordinate_system_code: u32,
    },
    Engineering {
        datum_code: u32,
        coordinate_system_code: u32,
    },
    Compound {
        horizontal_crs_code: u32,
        vertical_crs_code: u32,
    },
}

impl CrsDefinitionKind {
    pub fn coordinate_system_code(&self) -> Option<u32> {
        match *self {
            Self::Geodetic {
                coordinate_system_code,
                ..
            }
            | Self::Projected {
                coordinate_system_code,
                ..
            }
            | Self::Vertical {
                coordinate_system_code,
                ..
            }
            | Self::Engineering {
                coordinate_system_code,
                ..
            } => Some(coordinate_system_code),
            Self::Compound { .. } => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CrsDefinitionRecord<'a> {
    pub code: u32,
    pub kind: CrsDefinitionKind,
    // proj.db's description column, which proj reads as the crs remarks
    pub remarks: Option<&'a str>,
    // in the order proj gives the crs domains
    pub usages: Vec<Usage<'a>>,
}

impl<'a> CrsDefinitionRecord<'a> {
    pub fn encode(&self, out: &mut Vec<u8>, strings: &mut impl FnMut(&'a str) -> u32) {
        write_code(out, self.code);
        write_optional_string(out, self.remarks, strings);
        let (tag, codes) = match self.kind {
            CrsDefinitionKind::Geodetic {
                geodetic_type,
                datum_code,
                coordinate_system_code,
            } => (
                geodetic_type as u8,
                vec![datum_code, coordinate_system_code],
            ),
            CrsDefinitionKind::Projected {
                base_crs_code,
                conversion_code,
                coordinate_system_code,
            } => (
                PROJECTED_CRS_TAG,
                vec![base_crs_code, conversion_code, coordinate_system_code],
            ),
            CrsDefinitionKind::Vertical {
                datum_code,
                coordinate_system_code,
            } => (VERTICAL_CRS_TAG, vec![datum_code, coordinate_system_code]),
            CrsDefinitionKind::Engineering {
                datum_code,
                coordinate_system_code,
            } => (
                ENGINEERING_CRS_TAG,
                vec![datum_code, coordinate_system_code],
            ),
            CrsDefinitionKind::Compound {
                horizontal_crs_code,
                vertical_crs_code,
            } => (
                COMPOUND_CRS_TAG,
                vec![horizontal_crs_code, vertical_crs_code],
            ),
        };
        write::u8(out, tag);
        for code in codes {
            write_code(out, code);
        }
        write_usages(out, &self.usages, strings);
    }

    pub fn decode(reader: &mut Reader<'a>, strings: &StringTable<'a>) -> Option<Self> {
        let code = reader.code()?;
        let remarks = strings.optional_string(reader)?;
        let tag = reader.u8()?;
        let kind = match tag {
            PROJECTED_CRS_TAG => CrsDefinitionKind::Projected {
                base_crs_code: reader.code()?,
                conversion_code: reader.code()?,
                coordinate_system_code: reader.code()?,
            },
            VERTICAL_CRS_TAG => CrsDefinitionKind::Vertical {
                datum_code: reader.code()?,
                coordinate_system_code: reader.code()?,
            },
            ENGINEERING_CRS_TAG => CrsDefinitionKind::Engineering {
                datum_code: reader.code()?,
                coordinate_system_code: reader.code()?,
            },
            COMPOUND_CRS_TAG => CrsDefinitionKind::Compound {
                horizontal_crs_code: reader.code()?,
                vertical_crs_code: reader.code()?,
            },
            _ => CrsDefinitionKind::Geodetic {
                geodetic_type: find_tagged(&GEODETIC_CRS_TYPES, tag, |kind| kind as u8)?,
                datum_code: reader.code()?,
                coordinate_system_code: reader.code()?,
            },
        };
        Some(Self {
            code,
            kind,
            remarks,
            usages: read_usages(reader, strings)?,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OperationMethod<'a> {
    pub code: u32,
    pub name: &'a str,
}

impl<'a> OperationMethod<'a> {
    fn encode(&self, out: &mut Vec<u8>, strings: &mut impl FnMut(&'a str) -> u32) {
        write_code(out, self.code);
        write_string(out, self.name, strings);
    }

    fn decode(reader: &mut Reader<'a>, strings: &StringTable<'a>) -> Option<Self> {
        Some(Self {
            code: reader.code()?,
            name: strings.string(reader)?,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ParameterValue<'a> {
    pub code: u32,
    pub name: &'a str,
    pub value: f64,
    pub unit_code: u32,
}

fn write_parameters<'a>(
    out: &mut Vec<u8>,
    parameters: &[ParameterValue<'a>],
    strings: &mut impl FnMut(&'a str) -> u32,
) {
    write::varint(out, parameters.len() as u64);
    for parameter in parameters {
        write_code(out, parameter.code);
        write_string(out, parameter.name, strings);
        write::decimal(out, parameter.value);
        write_code(out, parameter.unit_code);
    }
}

fn read_parameters<'a>(
    reader: &mut Reader<'a>,
    strings: &StringTable<'a>,
) -> Option<Vec<ParameterValue<'a>>> {
    let count = reader.varint()?;
    (0..count)
        .map(|_| {
            Some(ParameterValue {
                code: reader.code()?,
                name: strings.string(reader)?,
                value: reader.decimal()?,
                unit_code: reader.code()?,
            })
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq)]
pub struct ConversionRecord<'a> {
    pub code: u32,
    pub name: &'a str,
    pub method: OperationMethod<'a>,
    pub parameters: Vec<ParameterValue<'a>>,
}

impl<'a> ConversionRecord<'a> {
    pub fn encode(&self, out: &mut Vec<u8>, strings: &mut impl FnMut(&'a str) -> u32) {
        write_code(out, self.code);
        write_string(out, self.name, strings);
        self.method.encode(out, strings);
        write_parameters(out, &self.parameters, strings);
    }

    pub fn decode(reader: &mut Reader<'a>, strings: &StringTable<'a>) -> Option<Self> {
        Some(Self {
            code: reader.code()?,
            name: strings.string(reader)?,
            method: OperationMethod::decode(reader, strings)?,
            parameters: read_parameters(reader, strings)?,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Measure {
    pub value: f64,
    pub unit_code: u32,
}

impl Measure {
    fn encode(&self, out: &mut Vec<u8>) {
        write::decimal(out, self.value);
        write_code(out, self.unit_code);
    }

    fn decode(reader: &mut Reader<'_>) -> Option<Self> {
        Some(Self {
            value: reader.decimal()?,
            unit_code: reader.code()?,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MeasuredVector {
    pub values: [f64; 3],
    pub unit_code: u32,
}

impl MeasuredVector {
    fn encode(&self, out: &mut Vec<u8>) {
        for value in self.values {
            write::decimal(out, value);
        }
        write_code(out, self.unit_code);
    }

    fn decode(reader: &mut Reader<'_>) -> Option<Self> {
        Some(Self {
            values: [reader.decimal()?, reader.decimal()?, reader.decimal()?],
            unit_code: reader.code()?,
        })
    }
}

const HELMERT_ROTATION: u8 = 1 << 0;
const HELMERT_SCALE_DIFFERENCE: u8 = 1 << 1;
const HELMERT_RATE_TRANSLATION: u8 = 1 << 2;
const HELMERT_RATE_ROTATION: u8 = 1 << 3;
const HELMERT_RATE_SCALE_DIFFERENCE: u8 = 1 << 4;
const HELMERT_EPOCH: u8 = 1 << 5;
const HELMERT_PIVOT: u8 = 1 << 6;
const HELMERT_KNOWN_GROUPS: u8 = (1 << 7) - 1;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HelmertParameters<'a> {
    pub method: OperationMethod<'a>,
    pub translation: MeasuredVector,
    pub rotation: Option<MeasuredVector>,
    pub scale_difference: Option<Measure>,
    pub rate_translation: Option<MeasuredVector>,
    pub rate_rotation: Option<MeasuredVector>,
    pub rate_scale_difference: Option<Measure>,
    pub epoch: Option<Measure>,
    // the evaluation point of molodensky-badekas methods
    pub pivot: Option<MeasuredVector>,
}

impl<'a> HelmertParameters<'a> {
    fn encode(&self, out: &mut Vec<u8>, strings: &mut impl FnMut(&'a str) -> u32) {
        self.method.encode(out, strings);
        let groups = [
            (HELMERT_ROTATION, self.rotation.is_some()),
            (HELMERT_SCALE_DIFFERENCE, self.scale_difference.is_some()),
            (HELMERT_RATE_TRANSLATION, self.rate_translation.is_some()),
            (HELMERT_RATE_ROTATION, self.rate_rotation.is_some()),
            (
                HELMERT_RATE_SCALE_DIFFERENCE,
                self.rate_scale_difference.is_some(),
            ),
            (HELMERT_EPOCH, self.epoch.is_some()),
            (HELMERT_PIVOT, self.pivot.is_some()),
        ];
        let present = groups
            .iter()
            .filter(|(_, is_present)| *is_present)
            .fold(0, |mask, (bit, _)| mask | bit);
        write::u8(out, present);
        self.translation.encode(out);
        if let Some(rotation) = self.rotation {
            rotation.encode(out);
        }
        if let Some(scale_difference) = self.scale_difference {
            scale_difference.encode(out);
        }
        if let Some(rate_translation) = self.rate_translation {
            rate_translation.encode(out);
        }
        if let Some(rate_rotation) = self.rate_rotation {
            rate_rotation.encode(out);
        }
        if let Some(rate_scale_difference) = self.rate_scale_difference {
            rate_scale_difference.encode(out);
        }
        if let Some(epoch) = self.epoch {
            epoch.encode(out);
        }
        if let Some(pivot) = self.pivot {
            pivot.encode(out);
        }
    }

    fn decode(reader: &mut Reader<'a>, strings: &StringTable<'a>) -> Option<Self> {
        let method = OperationMethod::decode(reader, strings)?;
        let present = reader.u8()?;
        if present & !HELMERT_KNOWN_GROUPS != 0 {
            return None;
        }
        let has = |bit: u8| present & bit != 0;
        Some(Self {
            method,
            translation: MeasuredVector::decode(reader)?,
            rotation: read_if(has(HELMERT_ROTATION), || MeasuredVector::decode(reader))?,
            scale_difference: read_if(has(HELMERT_SCALE_DIFFERENCE), || Measure::decode(reader))?,
            rate_translation: read_if(has(HELMERT_RATE_TRANSLATION), || {
                MeasuredVector::decode(reader)
            })?,
            rate_rotation: read_if(has(HELMERT_RATE_ROTATION), || {
                MeasuredVector::decode(reader)
            })?,
            rate_scale_difference: read_if(has(HELMERT_RATE_SCALE_DIFFERENCE), || {
                Measure::decode(reader)
            })?,
            epoch: read_if(has(HELMERT_EPOCH), || Measure::decode(reader))?,
            pivot: read_if(has(HELMERT_PIVOT), || MeasuredVector::decode(reader))?,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GridFileReference<'a> {
    pub parameter_code: u32,
    pub parameter_name: &'a str,
    // epsg's file name, which GridAlternativeRecord maps to proj's file
    pub file_name: &'a str,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TransformationParameters<'a> {
    pub method: OperationMethod<'a>,
    pub parameters: Vec<ParameterValue<'a>>,
    pub grids: Vec<GridFileReference<'a>>,
    pub interpolation_crs_code: Option<u32>,
}

impl<'a> TransformationParameters<'a> {
    fn encode(&self, out: &mut Vec<u8>, strings: &mut impl FnMut(&'a str) -> u32) {
        self.method.encode(out, strings);
        write_parameters(out, &self.parameters, strings);
        write::varint(out, self.grids.len() as u64);
        for grid in &self.grids {
            write_code(out, grid.parameter_code);
            write_string(out, grid.parameter_name, strings);
            write_string(out, grid.file_name, strings);
        }
        write_code(out, self.interpolation_crs_code.unwrap_or(crate::NO_CODE));
    }

    fn decode(reader: &mut Reader<'a>, strings: &StringTable<'a>) -> Option<Self> {
        let method = OperationMethod::decode(reader, strings)?;
        let parameters = read_parameters(reader, strings)?;
        let grid_count = reader.varint()?;
        let grids = (0..grid_count)
            .map(|_| {
                Some(GridFileReference {
                    parameter_code: reader.code()?,
                    parameter_name: strings.string(reader)?,
                    file_name: strings.string(reader)?,
                })
            })
            .collect::<Option<Vec<_>>>()?;
        let interpolation_crs_code = reader.code()?;
        Some(Self {
            method,
            parameters,
            grids,
            interpolation_crs_code: (interpolation_crs_code != crate::NO_CODE)
                .then_some(interpolation_crs_code),
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(u8)]
pub enum Authority {
    Esri = 0,
    Ignf = 1,
    Iau2015 = 2,
    Ogc = 3,
    Nrcan = 4,
}

const AUTHORITIES: [Authority; 5] = [
    Authority::Esri,
    Authority::Ignf,
    Authority::Iau2015,
    Authority::Ogc,
    Authority::Nrcan,
];
const AUTHORITY_BITS: u32 = 3;

impl Authority {
    pub fn name(self) -> &'static str {
        match self {
            Authority::Esri => "ESRI",
            Authority::Ignf => "IGNF",
            Authority::Iau2015 => "IAU_2015",
            Authority::Ogc => "OGC",
            Authority::Nrcan => "NRCAN",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        AUTHORITIES
            .into_iter()
            .find(|authority| authority.name() == name)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct AuthorityCode<'a> {
    pub authority: Authority,
    // text, since proj.db's IGNF and OGC codes are not numbers
    pub code: &'a str,
}

impl std::fmt::Display for AuthorityCode<'_> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{}:{}", self.authority.name(), self.code)
    }
}

impl<'a> AuthorityCode<'a> {
    fn payload(&self, strings: &mut impl FnMut(&'a str) -> u32) -> u64 {
        (u64::from(strings(self.code)) << AUTHORITY_BITS) | self.authority as u64
    }

    fn from_payload(payload: u64, strings: &StringTable<'a>) -> Option<Self> {
        let tag = u8::try_from(payload & ((1 << AUTHORITY_BITS) - 1)).ok()?;
        Some(Self {
            authority: find_tagged(&AUTHORITIES, tag, |authority| authority as u8)?,
            code: strings.get(u32::try_from(payload >> AUTHORITY_BITS).ok()?)?,
        })
    }

    fn encode(&self, out: &mut Vec<u8>, strings: &mut impl FnMut(&'a str) -> u32) {
        write::varint(out, self.payload(strings));
    }

    fn decode(reader: &mut Reader<'a>, strings: &StringTable<'a>) -> Option<Self> {
        Self::from_payload(reader.varint()?, strings)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum OperationCode<'a> {
    Epsg(u32),
    // proj.db's own operations between epsg crs, coded by text such as "WGS84_TO_WGS84_G1762"
    Proj(&'a str),
    // proj.db's Nordic Geodetic Commission operations between epsg crs, such as "NO_2020_INTRAPLATE"
    Nkg(&'a str),
    // proj.db's ESRI and IGNF operations, such as "IGNF:TSG1004_TAHAAG_TO_RGPFG"
    Authority(AuthorityCode<'a>),
}

impl std::fmt::Display for OperationCode<'_> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            OperationCode::Epsg(code) => write!(formatter, "EPSG:{code}"),
            OperationCode::Proj(code) => write!(formatter, "PROJ:{code}"),
            OperationCode::Nkg(code) => write!(formatter, "NKG:{code}"),
            OperationCode::Authority(code) => write!(formatter, "{code}"),
        }
    }
}

const OPERATION_CODE_PROJ: u64 = 1;
const OPERATION_CODE_NKG: u64 = 2;
const OPERATION_CODE_AUTHORITY: u64 = 3;
const OPERATION_CODE_KIND_BITS: u32 = 2;
const OPERATION_CODE_KIND_MASK: u64 = (1 << OPERATION_CODE_KIND_BITS) - 1;

fn string_payload<'a>(payload: u64, strings: &StringTable<'a>) -> Option<&'a str> {
    strings.get(u32::try_from(payload).ok()?)
}

impl<'a> OperationCode<'a> {
    pub fn parse(text: &'a str) -> Result<Self, std::num::ParseIntError> {
        if let Some(code) = text.strip_prefix("PROJ:") {
            return Ok(OperationCode::Proj(code));
        }
        if let Some(code) = text.strip_prefix("NKG:") {
            return Ok(OperationCode::Nkg(code));
        }
        let authority_code = text.split_once(':').and_then(|(authority, code)| {
            Some(AuthorityCode {
                authority: Authority::from_name(authority)?,
                code,
            })
        });
        match authority_code {
            Some(code) => Ok(OperationCode::Authority(code)),
            None => text.parse().map(OperationCode::Epsg),
        }
    }

    pub fn authority(&self) -> &'static str {
        match self {
            OperationCode::Epsg(_) => "EPSG",
            OperationCode::Proj(_) => "PROJ",
            OperationCode::Nkg(_) => "NKG",
            OperationCode::Authority(code) => code.authority.name(),
        }
    }

    pub fn code_text(&self) -> String {
        match self {
            OperationCode::Epsg(code) => code.to_string(),
            OperationCode::Proj(code) | OperationCode::Nkg(code) => (*code).to_string(),
            OperationCode::Authority(code) => code.code.to_string(),
        }
    }

    fn encode(&self, out: &mut Vec<u8>, strings: &mut impl FnMut(&'a str) -> u32) {
        let (payload, kind) = match *self {
            OperationCode::Epsg(code) => (u64::from(code), 0),
            OperationCode::Proj(code) => (u64::from(strings(code)), OPERATION_CODE_PROJ),
            OperationCode::Nkg(code) => (u64::from(strings(code)), OPERATION_CODE_NKG),
            OperationCode::Authority(code) => (code.payload(strings), OPERATION_CODE_AUTHORITY),
        };
        write::varint(out, (payload << OPERATION_CODE_KIND_BITS) | kind);
    }

    fn decode(reader: &mut Reader<'a>, strings: &StringTable<'a>) -> Option<Self> {
        let value = reader.varint()?;
        let payload = value >> OPERATION_CODE_KIND_BITS;
        match value & OPERATION_CODE_KIND_MASK {
            0 => Some(OperationCode::Epsg(u32::try_from(payload).ok()?)),
            OPERATION_CODE_PROJ => Some(OperationCode::Proj(string_payload(payload, strings)?)),
            OPERATION_CODE_NKG => Some(OperationCode::Nkg(string_payload(payload, strings)?)),
            _ => Some(OperationCode::Authority(AuthorityCode::from_payload(
                payload, strings,
            )?)),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum CrsCode<'a> {
    Epsg(u32),
    // proj.db's own compound crs, such as "S_JTSK_BALTIC_HEIGHT", which only proj's PROJ string operations reach
    Proj(&'a str),
    // proj.db's Nordic Geodetic Commission geodetic crs, such as "ETRF14", which only NKG operations reach
    Nkg(&'a str),
    // proj.db's ESRI, IGNF, IAU_2015 and OGC crs, such as "IGNF:LAMB93"
    Authority(AuthorityCode<'a>),
}

impl std::fmt::Display for CrsCode<'_> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CrsCode::Epsg(code) => write!(formatter, "EPSG:{code}"),
            CrsCode::Proj(code) => write!(formatter, "PROJ:{code}"),
            CrsCode::Nkg(code) => write!(formatter, "NKG:{code}"),
            CrsCode::Authority(code) => write!(formatter, "{code}"),
        }
    }
}

impl<'a> CrsCode<'a> {
    pub fn authority(&self) -> &'static str {
        match self {
            CrsCode::Epsg(_) => "EPSG",
            CrsCode::Proj(_) => "PROJ",
            CrsCode::Nkg(_) => "NKG",
            CrsCode::Authority(code) => code.authority.name(),
        }
    }

    pub fn code_text(&self) -> String {
        match self {
            CrsCode::Epsg(code) => code.to_string(),
            CrsCode::Proj(code) | CrsCode::Nkg(code) => (*code).to_string(),
            CrsCode::Authority(code) => code.code.to_string(),
        }
    }

    fn encode(&self, out: &mut Vec<u8>, strings: &mut impl FnMut(&'a str) -> u32) {
        let (payload, kind) = match *self {
            CrsCode::Epsg(code) => (u64::from(code), 0),
            CrsCode::Proj(code) => (u64::from(strings(code)), OPERATION_CODE_PROJ),
            CrsCode::Nkg(code) => (u64::from(strings(code)), OPERATION_CODE_NKG),
            CrsCode::Authority(code) => (code.payload(strings), OPERATION_CODE_AUTHORITY),
        };
        write::varint(out, (payload << OPERATION_CODE_KIND_BITS) | kind);
    }

    fn decode(reader: &mut Reader<'a>, strings: &StringTable<'a>) -> Option<Self> {
        let value = reader.varint()?;
        let payload = value >> OPERATION_CODE_KIND_BITS;
        match value & OPERATION_CODE_KIND_MASK {
            0 => Some(CrsCode::Epsg(u32::try_from(payload).ok()?)),
            OPERATION_CODE_PROJ => Some(CrsCode::Proj(string_payload(payload, strings)?)),
            OPERATION_CODE_NKG => Some(CrsCode::Nkg(string_payload(payload, strings)?)),
            _ => Some(CrsCode::Authority(AuthorityCode::from_payload(
                payload, strings,
            )?)),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ObjectCode<'a> {
    Epsg(u32),
    // proj.db's own objects, such as the coordinate system "OGRAPHIC_NORTH_WEST" or the method "SINUSOIDAL"
    Proj(&'a str),
    Authority(AuthorityCode<'a>),
}

impl std::fmt::Display for ObjectCode<'_> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ObjectCode::Epsg(code) => write!(formatter, "EPSG:{code}"),
            ObjectCode::Proj(code) => write!(formatter, "PROJ:{code}"),
            ObjectCode::Authority(code) => write!(formatter, "{code}"),
        }
    }
}

const OBJECT_CODE_PROJ: u64 = 1;
const OBJECT_CODE_AUTHORITY: u64 = 2;

impl<'a> ObjectCode<'a> {
    pub fn authority(&self) -> &'static str {
        match self {
            ObjectCode::Epsg(_) => "EPSG",
            ObjectCode::Proj(_) => "PROJ",
            ObjectCode::Authority(code) => code.authority.name(),
        }
    }

    pub fn code_text(&self) -> String {
        match self {
            ObjectCode::Epsg(code) => code.to_string(),
            ObjectCode::Proj(code) => (*code).to_string(),
            ObjectCode::Authority(code) => code.code.to_string(),
        }
    }

    fn encode(&self, out: &mut Vec<u8>, strings: &mut impl FnMut(&'a str) -> u32) {
        let (payload, kind) = match *self {
            ObjectCode::Epsg(code) => (u64::from(code), 0),
            ObjectCode::Proj(code) => (u64::from(strings(code)), OBJECT_CODE_PROJ),
            ObjectCode::Authority(code) => (code.payload(strings), OBJECT_CODE_AUTHORITY),
        };
        write::varint(out, (payload << OPERATION_CODE_KIND_BITS) | kind);
    }

    fn decode(reader: &mut Reader<'a>, strings: &StringTable<'a>) -> Option<Self> {
        let value = reader.varint()?;
        let payload = value >> OPERATION_CODE_KIND_BITS;
        match value & OPERATION_CODE_KIND_MASK {
            0 => Some(ObjectCode::Epsg(u32::try_from(payload).ok()?)),
            OBJECT_CODE_PROJ => Some(ObjectCode::Proj(string_payload(payload, strings)?)),
            OBJECT_CODE_AUTHORITY => Some(ObjectCode::Authority(AuthorityCode::from_payload(
                payload, strings,
            )?)),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ExtentCode<'a> {
    Epsg(u32),
    // proj.db's Nordic Geodetic Commission areas of use, such as "EXTENT_2020"
    Nkg(&'a str),
    // proj.db's ESRI and IGNF areas of use
    Authority(AuthorityCode<'a>),
}

impl std::fmt::Display for ExtentCode<'_> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ExtentCode::Epsg(code) => write!(formatter, "EPSG:{code}"),
            ExtentCode::Nkg(code) => write!(formatter, "NKG:{code}"),
            ExtentCode::Authority(code) => write!(formatter, "{code}"),
        }
    }
}

const EXTENT_CODE_NKG: u64 = 1;
const EXTENT_CODE_AUTHORITY: u64 = 2;
const EXTENT_CODE_KIND_BITS: u32 = 2;
const EXTENT_CODE_KIND_MASK: u64 = (1 << EXTENT_CODE_KIND_BITS) - 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Usage<'a> {
    pub extent_code: ExtentCode<'a>,
    // proj.db's scope text, which proj writes as the domain's scope
    pub scope: &'a str,
}

fn write_usages<'a>(
    out: &mut Vec<u8>,
    usages: &[Usage<'a>],
    strings: &mut impl FnMut(&'a str) -> u32,
) {
    write::varint(out, usages.len() as u64);
    for usage in usages {
        let (payload, kind) = match usage.extent_code {
            ExtentCode::Epsg(code) => (u64::from(code), 0),
            ExtentCode::Nkg(code) => (u64::from(strings(code)), EXTENT_CODE_NKG),
            ExtentCode::Authority(code) => (code.payload(strings), EXTENT_CODE_AUTHORITY),
        };
        write::varint(out, (payload << EXTENT_CODE_KIND_BITS) | kind);
        write_string(out, usage.scope, strings);
    }
}

fn read_usages<'a>(reader: &mut Reader<'a>, strings: &StringTable<'a>) -> Option<Vec<Usage<'a>>> {
    let count = reader.varint()?;
    (0..count)
        .map(|_| {
            let value = reader.varint()?;
            let payload = value >> EXTENT_CODE_KIND_BITS;
            let extent_code = match value & EXTENT_CODE_KIND_MASK {
                0 => ExtentCode::Epsg(u32::try_from(payload).ok()?),
                EXTENT_CODE_NKG => ExtentCode::Nkg(string_payload(payload, strings)?),
                EXTENT_CODE_AUTHORITY => {
                    ExtentCode::Authority(AuthorityCode::from_payload(payload, strings)?)
                }
                _ => return None,
            };
            Some(Usage {
                extent_code,
                scope: strings.string(reader)?,
            })
        })
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NkgExtentRecord<'a> {
    pub code: &'a str,
    pub description: &'a str,
    pub west: f64,
    pub south: f64,
    pub east: f64,
    pub north: f64,
}

impl<'a> NkgExtentRecord<'a> {
    pub fn encode(&self, out: &mut Vec<u8>, strings: &mut impl FnMut(&'a str) -> u32) {
        write_string(out, self.code, strings);
        write_string(out, self.description, strings);
        for bound in [self.west, self.south, self.east, self.north] {
            write::decimal(out, bound);
        }
    }

    pub fn decode(reader: &mut Reader<'a>, strings: &StringTable<'a>) -> Option<Self> {
        Some(Self {
            code: strings.string(reader)?,
            description: strings.string(reader)?,
            west: reader.decimal()?,
            south: reader.decimal()?,
            east: reader.decimal()?,
            north: reader.decimal()?,
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct NkgDatum<'a> {
    pub code: &'a str,
    pub name: &'a str,
    pub ellipsoid_code: u32,
    pub prime_meridian_code: u32,
    pub publication_date: Option<&'a str>,
    // set only for dynamic datums
    pub frame_reference_epoch: Option<f64>,
    pub anchor_epoch: Option<f64>,
    pub usages: Vec<Usage<'a>>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct NkgGeodeticCrsRecord<'a> {
    pub code: &'a str,
    pub name: &'a str,
    // proj.db's description column, which proj reads as the crs remarks
    pub remarks: Option<&'a str>,
    pub geodetic_type: GeodeticCrsType,
    pub coordinate_system_code: u32,
    pub datum: NkgDatum<'a>,
    // in the order proj gives the crs domains
    pub usages: Vec<Usage<'a>>,
}

impl<'a> NkgGeodeticCrsRecord<'a> {
    pub fn encode(&self, out: &mut Vec<u8>, strings: &mut impl FnMut(&'a str) -> u32) {
        write_string(out, self.code, strings);
        write_string(out, self.name, strings);
        write_optional_string(out, self.remarks, strings);
        write::u8(out, self.geodetic_type as u8);
        write_code(out, self.coordinate_system_code);
        write_string(out, self.datum.code, strings);
        write_string(out, self.datum.name, strings);
        write_code(out, self.datum.ellipsoid_code);
        write_code(out, self.datum.prime_meridian_code);
        write_optional_string(out, self.datum.publication_date, strings);
        write::optional_decimal(out, self.datum.frame_reference_epoch);
        write::optional_decimal(out, self.datum.anchor_epoch);
        write_usages(out, &self.datum.usages, strings);
        write_usages(out, &self.usages, strings);
    }

    pub fn decode(reader: &mut Reader<'a>, strings: &StringTable<'a>) -> Option<Self> {
        Some(Self {
            code: strings.string(reader)?,
            name: strings.string(reader)?,
            remarks: strings.optional_string(reader)?,
            geodetic_type: find_tagged(&GEODETIC_CRS_TYPES, reader.u8()?, |kind| kind as u8)?,
            coordinate_system_code: reader.code()?,
            datum: NkgDatum {
                code: strings.string(reader)?,
                name: strings.string(reader)?,
                ellipsoid_code: reader.code()?,
                prime_meridian_code: reader.code()?,
                publication_date: strings.optional_string(reader)?,
                frame_reference_epoch: reader.optional_decimal()?,
                anchor_epoch: reader.optional_decimal()?,
                usages: read_usages(reader, strings)?,
            },
            usages: read_usages(reader, strings)?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjCompoundCrsRecord<'a> {
    pub code: &'a str,
    pub name: &'a str,
    pub horizontal_crs_code: u32,
    pub vertical_crs_code: u32,
    // in the order proj gives the crs domains
    pub usages: Vec<Usage<'a>>,
}

impl<'a> ProjCompoundCrsRecord<'a> {
    pub fn encode(&self, out: &mut Vec<u8>, strings: &mut impl FnMut(&'a str) -> u32) {
        write_string(out, self.code, strings);
        write_string(out, self.name, strings);
        write_code(out, self.horizontal_crs_code);
        write_code(out, self.vertical_crs_code);
        write_usages(out, &self.usages, strings);
    }

    pub fn decode(reader: &mut Reader<'a>, strings: &StringTable<'a>) -> Option<Self> {
        Some(Self {
            code: strings.string(reader)?,
            name: strings.string(reader)?,
            horizontal_crs_code: reader.code()?,
            vertical_crs_code: reader.code()?,
            usages: read_usages(reader, strings)?,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepReference<'a> {
    Operation(OperationCode<'a>),
    Conversion(u32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepDirection {
    Forward,
    Reverse,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OperationStep<'a> {
    pub reference: StepReference<'a>,
    // proj.db gives a direction to every step of a proj operation and to no step of an epsg one
    pub direction: Option<StepDirection>,
}

const STEP_EPSG_OPERATION: u64 = 0;
const STEP_EPSG_CONVERSION: u64 = 1;
const STEP_PROJ_OPERATION: u64 = 2;
const STEP_NKG_OPERATION: u64 = 3;
const STEP_AUTHORITY_OPERATION: u64 = 4;
const STEP_KIND_BITS: u32 = 3;
const STEP_KIND_MASK: u64 = (1 << STEP_KIND_BITS) - 1;
const STEP_DIRECTION_BITS: u32 = 2;
const STEP_DIRECTION_MASK: u64 = (1 << STEP_DIRECTION_BITS) - 1;
const STEP_NO_DIRECTION: u64 = 0;
const STEP_FORWARD: u64 = 1;
const STEP_REVERSE: u64 = 2;

impl<'a> OperationStep<'a> {
    fn encode(&self, out: &mut Vec<u8>, strings: &mut impl FnMut(&'a str) -> u32) {
        let (kind, payload) = match self.reference {
            StepReference::Operation(OperationCode::Epsg(code)) => {
                (STEP_EPSG_OPERATION, u64::from(code))
            }
            StepReference::Conversion(code) => (STEP_EPSG_CONVERSION, u64::from(code)),
            StepReference::Operation(OperationCode::Proj(code)) => {
                (STEP_PROJ_OPERATION, u64::from(strings(code)))
            }
            StepReference::Operation(OperationCode::Nkg(code)) => {
                (STEP_NKG_OPERATION, u64::from(strings(code)))
            }
            StepReference::Operation(OperationCode::Authority(code)) => {
                (STEP_AUTHORITY_OPERATION, code.payload(strings))
            }
        };
        let direction = match self.direction {
            None => STEP_NO_DIRECTION,
            Some(StepDirection::Forward) => STEP_FORWARD,
            Some(StepDirection::Reverse) => STEP_REVERSE,
        };
        let header = (payload << (STEP_KIND_BITS + STEP_DIRECTION_BITS))
            | (direction << STEP_KIND_BITS)
            | kind;
        write::varint(out, header);
    }

    fn decode(reader: &mut Reader<'a>, strings: &StringTable<'a>) -> Option<Self> {
        let header = reader.varint()?;
        let payload = header >> (STEP_KIND_BITS + STEP_DIRECTION_BITS);
        let direction = match (header >> STEP_KIND_BITS) & STEP_DIRECTION_MASK {
            STEP_NO_DIRECTION => None,
            STEP_FORWARD => Some(StepDirection::Forward),
            STEP_REVERSE => Some(StepDirection::Reverse),
            _ => return None,
        };
        let reference = match header & STEP_KIND_MASK {
            STEP_EPSG_OPERATION => {
                StepReference::Operation(OperationCode::Epsg(u32::try_from(payload).ok()?))
            }
            STEP_EPSG_CONVERSION => StepReference::Conversion(u32::try_from(payload).ok()?),
            STEP_PROJ_OPERATION => {
                StepReference::Operation(OperationCode::Proj(string_payload(payload, strings)?))
            }
            STEP_NKG_OPERATION => {
                StepReference::Operation(OperationCode::Nkg(string_payload(payload, strings)?))
            }
            STEP_AUTHORITY_OPERATION => StepReference::Operation(OperationCode::Authority(
                AuthorityCode::from_payload(payload, strings)?,
            )),
            _ => return None,
        };
        Some(Self {
            reference,
            direction,
        })
    }
}

const OPERATION_HELMERT: u8 = 1;
const OPERATION_GRID: u8 = 2;
const OPERATION_OTHER: u8 = 3;
const OPERATION_CONCATENATED: u8 = 4;
const OPERATION_PROJ_STRING: u8 = 5;

#[derive(Debug, Clone, PartialEq)]
pub enum OperationKind<'a> {
    HelmertTransformation(Box<HelmertParameters<'a>>),
    GridTransformation(TransformationParameters<'a>),
    OtherTransformation(TransformationParameters<'a>),
    ConcatenatedOperation(Vec<OperationStep<'a>>),
    // proj.db's PROJ:PROJString method, whose method name is the PROJ string the operation runs
    ProjStringTransformation(&'a str),
}

#[derive(Debug, Clone, PartialEq)]
pub struct OperationRecord<'a> {
    pub code: OperationCode<'a>,
    pub name: &'a str,
    // proj.db's description column, which proj reads as the operation's remarks
    pub remarks: Option<&'a str>,
    pub source_crs_code: CrsCode<'a>,
    pub target_crs_code: CrsCode<'a>,
    pub accuracy: Option<f64>,
    // in the order proj gives the operation domains
    pub usages: Vec<Usage<'a>>,
    pub kind: OperationKind<'a>,
}

impl<'a> OperationRecord<'a> {
    pub fn encode(&self, out: &mut Vec<u8>, strings: &mut impl FnMut(&'a str) -> u32) {
        self.code.encode(out, strings);
        write_string(out, self.name, strings);
        write_optional_string(out, self.remarks, strings);
        self.source_crs_code.encode(out, strings);
        self.target_crs_code.encode(out, strings);
        write::optional_decimal(out, self.accuracy);
        write_usages(out, &self.usages, strings);
        match &self.kind {
            OperationKind::HelmertTransformation(parameters) => {
                write::u8(out, OPERATION_HELMERT);
                parameters.encode(out, strings);
            }
            OperationKind::GridTransformation(parameters) => {
                write::u8(out, OPERATION_GRID);
                parameters.encode(out, strings);
            }
            OperationKind::OtherTransformation(parameters) => {
                write::u8(out, OPERATION_OTHER);
                parameters.encode(out, strings);
            }
            OperationKind::ConcatenatedOperation(steps) => {
                write::u8(out, OPERATION_CONCATENATED);
                write::varint(out, steps.len() as u64);
                for step in steps {
                    step.encode(out, strings);
                }
            }
            OperationKind::ProjStringTransformation(proj_string) => {
                write::u8(out, OPERATION_PROJ_STRING);
                write_string(out, proj_string, strings);
            }
        }
    }

    pub fn decode(reader: &mut Reader<'a>, strings: &StringTable<'a>) -> Option<Self> {
        let code = OperationCode::decode(reader, strings)?;
        let name = strings.string(reader)?;
        let remarks = strings.optional_string(reader)?;
        let source_crs_code = CrsCode::decode(reader, strings)?;
        let target_crs_code = CrsCode::decode(reader, strings)?;
        let accuracy = reader.optional_decimal()?;
        let usages = read_usages(reader, strings)?;
        let kind = match reader.u8()? {
            OPERATION_HELMERT => OperationKind::HelmertTransformation(Box::new(
                HelmertParameters::decode(reader, strings)?,
            )),
            OPERATION_GRID => OperationKind::GridTransformation(TransformationParameters::decode(
                reader, strings,
            )?),
            OPERATION_OTHER => OperationKind::OtherTransformation(
                TransformationParameters::decode(reader, strings)?,
            ),
            OPERATION_CONCATENATED => {
                let step_count = reader.varint()?;
                let steps = (0..step_count)
                    .map(|_| OperationStep::decode(reader, strings))
                    .collect::<Option<Vec<_>>>()?;
                OperationKind::ConcatenatedOperation(steps)
            }
            OPERATION_PROJ_STRING => {
                OperationKind::ProjStringTransformation(strings.string(reader)?)
            }
            _ => return None,
        };
        Some(Self {
            code,
            name,
            remarks,
            source_crs_code,
            target_crs_code,
            accuracy,
            usages,
            kind,
        })
    }
}

const GRID_INVERSE_DIRECTION: u8 = 1 << 0;
const GRID_OPEN_LICENSE: u8 = 1 << 1;
const GRID_DIRECT_DOWNLOAD: u8 = 1 << 2;
const GRID_KNOWN_FLAGS: u8 = (1 << 3) - 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GridAlternativeRecord<'a> {
    pub original_name: &'a str,
    // file name on cdn.proj.org, absent when the cdn does not carry the grid
    pub proj_grid_name: Option<&'a str>,
    pub old_proj_grid_name: Option<&'a str>,
    // "GTiff", "GTX", "NTv2" or "JSON"
    pub format: &'a str,
    // proj's operation for the file, such as "hgridshift" or "geocentricoffset"
    pub proj_method: &'a str,
    // proj's file applies the shift in the opposite direction to the epsg operation
    pub inverse_direction: bool,
    pub url: Option<&'a str>,
    pub open_license: bool,
    pub direct_download: bool,
}

impl<'a> GridAlternativeRecord<'a> {
    pub fn encode(&self, out: &mut Vec<u8>, strings: &mut impl FnMut(&'a str) -> u32) {
        write_string(out, self.original_name, strings);
        write_optional_string(out, self.proj_grid_name, strings);
        write_optional_string(out, self.old_proj_grid_name, strings);
        write_string(out, self.format, strings);
        write_string(out, self.proj_method, strings);
        write_optional_string(out, self.url, strings);
        let flags = [
            (GRID_INVERSE_DIRECTION, self.inverse_direction),
            (GRID_OPEN_LICENSE, self.open_license),
            (GRID_DIRECT_DOWNLOAD, self.direct_download),
        ];
        let flags = flags
            .iter()
            .filter(|(_, is_set)| *is_set)
            .fold(0, |mask, (bit, _)| mask | bit);
        write::u8(out, flags);
    }

    pub fn decode(reader: &mut Reader<'a>, strings: &StringTable<'a>) -> Option<Self> {
        let original_name = strings.string(reader)?;
        let proj_grid_name = strings.optional_string(reader)?;
        let old_proj_grid_name = strings.optional_string(reader)?;
        let format = strings.string(reader)?;
        let proj_method = strings.string(reader)?;
        let url = strings.optional_string(reader)?;
        let flags = reader.u8()?;
        if flags & !GRID_KNOWN_FLAGS != 0 {
            return None;
        }
        Some(Self {
            original_name,
            proj_grid_name,
            old_proj_grid_name,
            format,
            proj_method,
            inverse_direction: flags & GRID_INVERSE_DIRECTION != 0,
            url,
            open_license: flags & GRID_OPEN_LICENSE != 0,
            direct_download: flags & GRID_DIRECT_DOWNLOAD != 0,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SupersessionRecord {
    pub superseded_code: u32,
    pub replacement_code: u32,
    // proj hides a superseded operation only through rows with this set
    pub same_source_target_crs: bool,
}

impl SupersessionRecord {
    pub fn encode(&self, out: &mut Vec<u8>) {
        write_code(out, self.superseded_code);
        write_code(out, self.replacement_code);
        write::u8(out, u8::from(self.same_source_target_crs));
    }

    pub fn decode(reader: &mut Reader<'_>) -> Option<Self> {
        Some(Self {
            superseded_code: reader.code()?,
            replacement_code: reader.code()?,
            same_source_target_crs: read_flag(reader)?,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CrsDeprecationRecord<'a> {
    pub deprecated: CrsCode<'a>,
    pub replacement: CrsCode<'a>,
    // proj's DatabaseContext::getNonDeprecated keeps only the rows proj itself is the source of when a crs has any
    pub proj_source: bool,
}

impl<'a> CrsDeprecationRecord<'a> {
    pub fn encode(&self, out: &mut Vec<u8>, strings: &mut impl FnMut(&'a str) -> u32) {
        self.deprecated.encode(out, strings);
        self.replacement.encode(out, strings);
        write::u8(out, u8::from(self.proj_source));
    }

    pub fn decode(reader: &mut Reader<'a>, strings: &StringTable<'a>) -> Option<Self> {
        Some(Self {
            deprecated: CrsCode::decode(reader, strings)?,
            replacement: CrsCode::decode(reader, strings)?,
            proj_source: read_flag(reader)?,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GeoidModelRecord<'a> {
    pub name: &'a str,
    pub operation: OperationCode<'a>,
}

impl<'a> GeoidModelRecord<'a> {
    pub fn encode(&self, out: &mut Vec<u8>, strings: &mut impl FnMut(&'a str) -> u32) {
        write_string(out, self.name, strings);
        self.operation.encode(out, strings);
    }

    pub fn decode(reader: &mut Reader<'a>, strings: &StringTable<'a>) -> Option<Self> {
        Some(Self {
            name: strings.string(reader)?,
            operation: OperationCode::decode(reader, strings)?,
        })
    }
}

fn read_flag(reader: &mut Reader<'_>) -> Option<bool> {
    match reader.u8()? {
        0 => Some(false),
        1 => Some(true),
        _ => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AuthorityPreferenceRecord<'a> {
    pub source_authority: &'a str,
    pub target_authority: &'a str,
    // proj.db's comma-separated list in order of preference, where "any" stands for every authority
    pub allowed_authorities: &'a str,
}

impl<'a> AuthorityPreferenceRecord<'a> {
    pub fn encode(&self, out: &mut Vec<u8>, strings: &mut impl FnMut(&'a str) -> u32) {
        write_string(out, self.source_authority, strings);
        write_string(out, self.target_authority, strings);
        write_string(out, self.allowed_authorities, strings);
    }

    pub fn decode(reader: &mut Reader<'a>, strings: &StringTable<'a>) -> Option<Self> {
        Some(Self {
            source_authority: strings.string(reader)?,
            target_authority: strings.string(reader)?,
            allowed_authorities: strings.string(reader)?,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AuthorityExtentRecord<'a> {
    pub code: AuthorityCode<'a>,
    pub description: &'a str,
    pub west: f64,
    pub south: f64,
    pub east: f64,
    pub north: f64,
}

impl<'a> AuthorityExtentRecord<'a> {
    pub fn encode(&self, out: &mut Vec<u8>, strings: &mut impl FnMut(&'a str) -> u32) {
        self.code.encode(out, strings);
        write_string(out, self.description, strings);
        for bound in [self.west, self.south, self.east, self.north] {
            write::decimal(out, bound);
        }
    }

    pub fn decode(reader: &mut Reader<'a>, strings: &StringTable<'a>) -> Option<Self> {
        Some(Self {
            code: AuthorityCode::decode(reader, strings)?,
            description: strings.string(reader)?,
            west: reader.decimal()?,
            south: reader.decimal()?,
            east: reader.decimal()?,
            north: reader.decimal()?,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AuthorityUnitRecord<'a> {
    pub code: ObjectCode<'a>,
    pub name: &'a str,
    pub kind: UnitKind,
    pub to_si_factor: Option<f64>,
}

impl<'a> AuthorityUnitRecord<'a> {
    pub fn encode(&self, out: &mut Vec<u8>, strings: &mut impl FnMut(&'a str) -> u32) {
        self.code.encode(out, strings);
        write_string(out, self.name, strings);
        write::u8(out, self.kind as u8);
        write::optional_decimal(out, self.to_si_factor);
    }

    pub fn decode(reader: &mut Reader<'a>, strings: &StringTable<'a>) -> Option<Self> {
        Some(Self {
            code: ObjectCode::decode(reader, strings)?,
            name: strings.string(reader)?,
            kind: find_tagged(&UNIT_KINDS, reader.u8()?, |kind| kind as u8)?,
            to_si_factor: reader.optional_decimal()?,
        })
    }
}

fn write_ellipsoid_shape(out: &mut Vec<u8>, shape: EllipsoidShape) {
    let (inverse_flattening, semi_minor_axis) = match shape {
        EllipsoidShape::InverseFlattening(value) => (Some(value), None),
        EllipsoidShape::SemiMinorAxis(value) => (None, Some(value)),
    };
    write::optional_decimal(out, inverse_flattening);
    write::optional_decimal(out, semi_minor_axis);
}

fn read_ellipsoid_shape(reader: &mut Reader<'_>) -> Option<EllipsoidShape> {
    match (reader.optional_decimal()?, reader.optional_decimal()?) {
        (Some(inverse_flattening), None) => {
            Some(EllipsoidShape::InverseFlattening(inverse_flattening))
        }
        (None, Some(semi_minor_axis)) => Some(EllipsoidShape::SemiMinorAxis(semi_minor_axis)),
        _ => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AuthorityEllipsoidRecord<'a> {
    pub code: ObjectCode<'a>,
    pub name: &'a str,
    pub semi_major_axis: f64,
    pub unit_code: ObjectCode<'a>,
    pub shape: EllipsoidShape,
    // the name of the celestial_body row the ellipsoid references
    pub celestial_body: &'a str,
}

impl<'a> AuthorityEllipsoidRecord<'a> {
    pub fn encode(&self, out: &mut Vec<u8>, strings: &mut impl FnMut(&'a str) -> u32) {
        self.code.encode(out, strings);
        write_string(out, self.name, strings);
        write::decimal(out, self.semi_major_axis);
        self.unit_code.encode(out, strings);
        write_ellipsoid_shape(out, self.shape);
        write_string(out, self.celestial_body, strings);
    }

    pub fn decode(reader: &mut Reader<'a>, strings: &StringTable<'a>) -> Option<Self> {
        Some(Self {
            code: ObjectCode::decode(reader, strings)?,
            name: strings.string(reader)?,
            semi_major_axis: reader.decimal()?,
            unit_code: ObjectCode::decode(reader, strings)?,
            shape: read_ellipsoid_shape(reader)?,
            celestial_body: strings.string(reader)?,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AuthorityPrimeMeridianRecord<'a> {
    pub code: ObjectCode<'a>,
    pub name: &'a str,
    pub longitude: f64,
    pub unit_code: ObjectCode<'a>,
}

impl<'a> AuthorityPrimeMeridianRecord<'a> {
    pub fn encode(&self, out: &mut Vec<u8>, strings: &mut impl FnMut(&'a str) -> u32) {
        self.code.encode(out, strings);
        write_string(out, self.name, strings);
        write::decimal(out, self.longitude);
        self.unit_code.encode(out, strings);
    }

    pub fn decode(reader: &mut Reader<'a>, strings: &StringTable<'a>) -> Option<Self> {
        Some(Self {
            code: ObjectCode::decode(reader, strings)?,
            name: strings.string(reader)?,
            longitude: reader.decimal()?,
            unit_code: ObjectCode::decode(reader, strings)?,
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct AuthorityGeodeticDatumRecord<'a> {
    pub code: ObjectCode<'a>,
    pub name: &'a str,
    pub ellipsoid_code: ObjectCode<'a>,
    pub prime_meridian_code: ObjectCode<'a>,
    // set only for dynamic datums
    pub frame_reference_epoch: Option<f64>,
    // proj.db's anchor text, which only IAU_2015 datums have, such as "Viking 1 lander: 47.95137 W"
    pub anchor: Option<&'a str>,
    pub anchor_epoch: Option<f64>,
    pub usages: Vec<Usage<'a>>,
}

impl<'a> AuthorityGeodeticDatumRecord<'a> {
    pub fn encode(&self, out: &mut Vec<u8>, strings: &mut impl FnMut(&'a str) -> u32) {
        self.code.encode(out, strings);
        write_string(out, self.name, strings);
        self.ellipsoid_code.encode(out, strings);
        self.prime_meridian_code.encode(out, strings);
        write::optional_decimal(out, self.frame_reference_epoch);
        write_optional_string(out, self.anchor, strings);
        write::optional_decimal(out, self.anchor_epoch);
        write_usages(out, &self.usages, strings);
    }

    pub fn decode(reader: &mut Reader<'a>, strings: &StringTable<'a>) -> Option<Self> {
        Some(Self {
            code: ObjectCode::decode(reader, strings)?,
            name: strings.string(reader)?,
            ellipsoid_code: ObjectCode::decode(reader, strings)?,
            prime_meridian_code: ObjectCode::decode(reader, strings)?,
            frame_reference_epoch: reader.optional_decimal()?,
            anchor: strings.optional_string(reader)?,
            anchor_epoch: reader.optional_decimal()?,
            usages: read_usages(reader, strings)?,
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct AuthorityVerticalDatumRecord<'a> {
    pub code: ObjectCode<'a>,
    pub name: &'a str,
    // set only for dynamic datums
    pub frame_reference_epoch: Option<f64>,
    pub anchor_epoch: Option<f64>,
    pub usages: Vec<Usage<'a>>,
}

impl<'a> AuthorityVerticalDatumRecord<'a> {
    pub fn encode(&self, out: &mut Vec<u8>, strings: &mut impl FnMut(&'a str) -> u32) {
        self.code.encode(out, strings);
        write_string(out, self.name, strings);
        write::optional_decimal(out, self.frame_reference_epoch);
        write::optional_decimal(out, self.anchor_epoch);
        write_usages(out, &self.usages, strings);
    }

    pub fn decode(reader: &mut Reader<'a>, strings: &StringTable<'a>) -> Option<Self> {
        Some(Self {
            code: ObjectCode::decode(reader, strings)?,
            name: strings.string(reader)?,
            frame_reference_epoch: reader.optional_decimal()?,
            anchor_epoch: reader.optional_decimal()?,
            usages: read_usages(reader, strings)?,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AuthorityAxis<'a> {
    pub name: &'a str,
    pub abbreviation: &'a str,
    pub orientation: &'a str,
    pub unit_code: ObjectCode<'a>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthorityCoordinateSystemRecord<'a> {
    pub code: ObjectCode<'a>,
    pub kind: CoordinateSystemKind,
    pub axes: Vec<AuthorityAxis<'a>>,
}

impl<'a> AuthorityCoordinateSystemRecord<'a> {
    pub fn encode(&self, out: &mut Vec<u8>, strings: &mut impl FnMut(&'a str) -> u32) {
        self.code.encode(out, strings);
        write::u8(out, self.kind as u8);
        write::varint(out, self.axes.len() as u64);
        for axis in &self.axes {
            write_string(out, axis.name, strings);
            write_string(out, axis.abbreviation, strings);
            write_string(out, axis.orientation, strings);
            axis.unit_code.encode(out, strings);
        }
    }

    pub fn decode(reader: &mut Reader<'a>, strings: &StringTable<'a>) -> Option<Self> {
        let code = ObjectCode::decode(reader, strings)?;
        let kind = find_tagged(&COORDINATE_SYSTEM_KINDS, reader.u8()?, |kind| kind as u8)?;
        let axis_count = reader.varint()?;
        let axes = (0..axis_count)
            .map(|_| {
                Some(AuthorityAxis {
                    name: strings.string(reader)?,
                    abbreviation: strings.string(reader)?,
                    orientation: strings.string(reader)?,
                    unit_code: ObjectCode::decode(reader, strings)?,
                })
            })
            .collect::<Option<Vec<_>>>()?;
        Some(Self { code, kind, axes })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AuthorityMethod<'a> {
    // an EPSG method, or a PROJ one such as "SINUSOIDAL"
    pub code: ObjectCode<'a>,
    pub name: &'a str,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AuthorityConversionRecord<'a> {
    pub code: ObjectCode<'a>,
    // "unnamed" for ESRI conversions, which proj names after the projected crs
    pub name: &'a str,
    pub method: AuthorityMethod<'a>,
    pub parameters: Vec<ParameterValue<'a>>,
}

impl<'a> AuthorityConversionRecord<'a> {
    pub fn encode(&self, out: &mut Vec<u8>, strings: &mut impl FnMut(&'a str) -> u32) {
        self.code.encode(out, strings);
        write_string(out, self.name, strings);
        self.method.code.encode(out, strings);
        write_string(out, self.method.name, strings);
        write_parameters(out, &self.parameters, strings);
    }

    pub fn decode(reader: &mut Reader<'a>, strings: &StringTable<'a>) -> Option<Self> {
        Some(Self {
            code: ObjectCode::decode(reader, strings)?,
            name: strings.string(reader)?,
            method: AuthorityMethod {
                code: ObjectCode::decode(reader, strings)?,
                name: strings.string(reader)?,
            },
            parameters: read_parameters(reader, strings)?,
        })
    }
}

const PROJECTED_WKT_CRS_TAG: u8 = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthorityCrsKind<'a> {
    Geodetic {
        geodetic_type: GeodeticCrsType,
        datum_code: ObjectCode<'a>,
        coordinate_system_code: ObjectCode<'a>,
    },
    Projected {
        base_crs_code: CrsCode<'a>,
        conversion_code: ObjectCode<'a>,
        coordinate_system_code: ObjectCode<'a>,
    },
    // proj.db's text_definition, the ESRI WKT proj parses, and the geodetic CRS createProjectedCRSFromExisting searches it by
    ProjectedWkt {
        text: &'a str,
        base_crs_code: CrsCode<'a>,
    },
    Vertical {
        datum_code: ObjectCode<'a>,
        coordinate_system_code: ObjectCode<'a>,
    },
    Compound {
        horizontal_crs_code: CrsCode<'a>,
        vertical_crs_code: CrsCode<'a>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthorityCrsRecord<'a> {
    pub code: AuthorityCode<'a>,
    pub name: &'a str,
    // proj.db's description column, which proj reads as the remarks of a geodetic crs only
    pub remarks: Option<&'a str>,
    pub deprecated: bool,
    pub kind: AuthorityCrsKind<'a>,
    // in the order proj gives the crs domains
    pub usages: Vec<Usage<'a>>,
}

impl<'a> AuthorityCrsRecord<'a> {
    pub fn encode(&self, out: &mut Vec<u8>, strings: &mut impl FnMut(&'a str) -> u32) {
        self.code.encode(out, strings);
        write_string(out, self.name, strings);
        write_optional_string(out, self.remarks, strings);
        write::u8(out, u8::from(self.deprecated));
        match self.kind {
            AuthorityCrsKind::Geodetic {
                geodetic_type,
                datum_code,
                coordinate_system_code,
            } => {
                write::u8(out, geodetic_type as u8);
                datum_code.encode(out, strings);
                coordinate_system_code.encode(out, strings);
            }
            AuthorityCrsKind::Projected {
                base_crs_code,
                conversion_code,
                coordinate_system_code,
            } => {
                write::u8(out, PROJECTED_CRS_TAG);
                base_crs_code.encode(out, strings);
                conversion_code.encode(out, strings);
                coordinate_system_code.encode(out, strings);
            }
            AuthorityCrsKind::ProjectedWkt {
                text,
                base_crs_code,
            } => {
                write::u8(out, PROJECTED_WKT_CRS_TAG);
                write_string(out, text, strings);
                base_crs_code.encode(out, strings);
            }
            AuthorityCrsKind::Vertical {
                datum_code,
                coordinate_system_code,
            } => {
                write::u8(out, VERTICAL_CRS_TAG);
                datum_code.encode(out, strings);
                coordinate_system_code.encode(out, strings);
            }
            AuthorityCrsKind::Compound {
                horizontal_crs_code,
                vertical_crs_code,
            } => {
                write::u8(out, COMPOUND_CRS_TAG);
                horizontal_crs_code.encode(out, strings);
                vertical_crs_code.encode(out, strings);
            }
        }
        write_usages(out, &self.usages, strings);
    }

    pub fn decode(reader: &mut Reader<'a>, strings: &StringTable<'a>) -> Option<Self> {
        let code = AuthorityCode::decode(reader, strings)?;
        let name = strings.string(reader)?;
        let remarks = strings.optional_string(reader)?;
        let deprecated = read_flag(reader)?;
        let kind = match reader.u8()? {
            PROJECTED_CRS_TAG => AuthorityCrsKind::Projected {
                base_crs_code: CrsCode::decode(reader, strings)?,
                conversion_code: ObjectCode::decode(reader, strings)?,
                coordinate_system_code: ObjectCode::decode(reader, strings)?,
            },
            PROJECTED_WKT_CRS_TAG => AuthorityCrsKind::ProjectedWkt {
                text: strings.string(reader)?,
                base_crs_code: CrsCode::decode(reader, strings)?,
            },
            VERTICAL_CRS_TAG => AuthorityCrsKind::Vertical {
                datum_code: ObjectCode::decode(reader, strings)?,
                coordinate_system_code: ObjectCode::decode(reader, strings)?,
            },
            COMPOUND_CRS_TAG => AuthorityCrsKind::Compound {
                horizontal_crs_code: CrsCode::decode(reader, strings)?,
                vertical_crs_code: CrsCode::decode(reader, strings)?,
            },
            tag => AuthorityCrsKind::Geodetic {
                geodetic_type: find_tagged(&GEODETIC_CRS_TYPES, tag, |kind| kind as u8)?,
                datum_code: ObjectCode::decode(reader, strings)?,
                coordinate_system_code: ObjectCode::decode(reader, strings)?,
            },
        };
        Some(Self {
            code,
            name,
            remarks,
            deprecated,
            kind,
            usages: read_usages(reader, strings)?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Encoded {
        strings: Vec<u8>,
        string_count: usize,
        payload: Vec<u8>,
    }

    fn encode(
        encode_record: impl Fn(&mut Vec<u8>, &mut dyn FnMut(&'static str) -> u32),
    ) -> Encoded {
        let mut use_counts = BTreeMap::new();
        encode_record(&mut Vec::new(), &mut |text| {
            *use_counts.entry(text).or_insert(0) += 1;
            0
        });
        let index = StringIndex::from_use_counts(&use_counts);
        let mut payload = Vec::new();
        encode_record(&mut payload, &mut |text| index.index(text));
        Encoded {
            strings: index.encode().unwrap(),
            string_count: index.string_count(),
            payload,
        }
    }

    fn epsg_usage(code: u32) -> Usage<'static> {
        Usage {
            extent_code: ExtentCode::Epsg(code),
            scope: "Geodesy.",
        }
    }

    fn method(code: u32, name: &'static str) -> OperationMethod<'static> {
        OperationMethod { code, name }
    }

    #[test]
    fn time_dependent_helmert_roundtrips() {
        let record = OperationRecord {
            code: OperationCode::Epsg(8366),
            name: "ITRF2014 to ETRF2014 (1)",
            remarks: Some("Scale difference in ppb and scale difference rate in ppb/yr."),
            source_crs_code: CrsCode::Epsg(7789),
            target_crs_code: CrsCode::Epsg(8401),
            accuracy: Some(0.0),
            usages: vec![epsg_usage(1298)],
            kind: OperationKind::HelmertTransformation(Box::new(HelmertParameters {
                method: method(1053, "Time-dependent Position Vector tfm (geocentric)"),
                translation: MeasuredVector {
                    values: [0.0, 0.0, 0.0],
                    unit_code: 1025,
                },
                rotation: Some(MeasuredVector {
                    values: [0.0, 0.0, 0.0],
                    unit_code: 1031,
                }),
                scale_difference: Some(Measure {
                    value: 0.0,
                    unit_code: 1028,
                }),
                rate_translation: Some(MeasuredVector {
                    values: [0.0, 0.0, 0.0],
                    unit_code: 1027,
                }),
                rate_rotation: Some(MeasuredVector {
                    values: [0.085, 0.531, -0.77],
                    unit_code: 1032,
                }),
                rate_scale_difference: Some(Measure {
                    value: 0.0,
                    unit_code: 1030,
                }),
                epoch: Some(Measure {
                    value: 1989.0,
                    unit_code: 1029,
                }),
                pivot: None,
            })),
        };

        let encoded = encode(|out, strings| record.encode(out, &mut |text| strings(text)));
        let strings = StringTable::decode(&encoded.strings, encoded.string_count).unwrap();
        let decoded = decode_records(&encoded.payload, 1, |reader| {
            OperationRecord::decode(reader, &strings)
        })
        .unwrap();

        assert_eq!(decoded, [record]);
    }

    #[test]
    fn grid_and_concatenated_operations_roundtrip() {
        let grid = OperationRecord {
            code: OperationCode::Epsg(10811),
            name: "NKG_ETRF14 to ETRS89-NOR [EUREF89] (1)",
            remarks: None,
            source_crs_code: CrsCode::Epsg(10805),
            target_crs_code: CrsCode::Epsg(10873),
            accuracy: Some(0.005),
            usages: vec![epsg_usage(1352)],
            kind: OperationKind::GridTransformation(TransformationParameters {
                method: method(
                    1142,
                    "Geocen translations by grid (gtg) & Geocen translations NEU velocities (gtg)",
                ),
                parameters: vec![
                    ParameterValue {
                        code: 1068,
                        name: "Source epoch",
                        value: 2000.0,
                        unit_code: 1029,
                    },
                    ParameterValue {
                        code: 1069,
                        name: "Target epoch",
                        value: 1995.0,
                        unit_code: 1029,
                    },
                ],
                grids: vec![
                    GridFileReference {
                        parameter_code: 8727,
                        parameter_name: "Geocentric translation file",
                        file_name: "no_kv_NKGETRF14_EPSG7922_2000.tif",
                    },
                    GridFileReference {
                        parameter_code: 1050,
                        parameter_name: "Point motion velocity grid file",
                        file_name: "NKG_RF17vel.tif",
                    },
                ],
                interpolation_crs_code: Some(10807),
            }),
        };
        let concatenated = OperationRecord {
            code: OperationCode::Epsg(10778),
            name: "KKJ to EUREF-FIN (3)",
            remarks: Some("Recommended transformation between KKJ and EUREF-FIN."),
            source_crs_code: CrsCode::Epsg(4123),
            target_crs_code: CrsCode::Epsg(10690),
            accuracy: Some(0.03),
            usages: vec![epsg_usage(3333)],
            kind: OperationKind::ConcatenatedOperation(vec![
                step(StepReference::Conversion(18193), None),
                step(StepReference::Operation(OperationCode::Epsg(10703)), None),
                step(StepReference::Conversion(16065), None),
            ]),
        };
        let proj_concatenated = OperationRecord {
            code: OperationCode::Proj("ETRS89_TO_S_JTSK_E_N"),
            name: "ETRS89 to S-JTSK / Krovak East North (EPSG:5514)",
            remarks: None,
            source_crs_code: CrsCode::Epsg(4258),
            target_crs_code: CrsCode::Epsg(5514),
            accuracy: None,
            usages: vec![epsg_usage(1079)],
            kind: OperationKind::ConcatenatedOperation(vec![
                step(
                    StepReference::Operation(OperationCode::Epsg(5226)),
                    Some(StepDirection::Reverse),
                ),
                step(
                    StepReference::Conversion(5512),
                    Some(StepDirection::Forward),
                ),
                step(
                    StepReference::Operation(OperationCode::Proj("S_JTSK_E_N_TO_S_JTSK05_E_N")),
                    Some(StepDirection::Reverse),
                ),
            ]),
        };

        let encoded = encode(|out, strings| {
            grid.encode(out, &mut |text| strings(text));
            concatenated.encode(out, &mut |text| strings(text));
            proj_concatenated.encode(out, &mut |text| strings(text));
        });
        let strings = StringTable::decode(&encoded.strings, encoded.string_count).unwrap();
        let decoded = decode_records(&encoded.payload, 3, |reader| {
            OperationRecord::decode(reader, &strings)
        })
        .unwrap();

        assert_eq!(decoded, [grid, concatenated, proj_concatenated]);
    }

    fn step(
        reference: StepReference<'static>,
        direction: Option<StepDirection>,
    ) -> OperationStep<'static> {
        OperationStep {
            reference,
            direction,
        }
    }

    #[test]
    fn proj_string_operations_and_a_proj_compound_crs_roundtrip() {
        let operation = OperationRecord {
            code: OperationCode::Proj("ETRS89_3D_TO_S_JTSK_BALTIC_HEIGHT"),
            name: "ETRS89 to S-JTSK / Krovak + Baltic 1957 height",
            remarks: None,
            source_crs_code: CrsCode::Epsg(4937),
            target_crs_code: CrsCode::Proj("S_JTSK_BALTIC_HEIGHT"),
            accuracy: Some(0.05),
            usages: vec![epsg_usage(1079)],
            kind: OperationKind::ProjStringTransformation(
                "+proj=pipeline +step +proj=axisswap +order=2,1 +step +proj=pop +v_3 +omit_fwd ",
            ),
        };
        let nkg_operation = OperationRecord {
            code: OperationCode::Nkg("NO_2020_INTRAPLATE"),
            name: "ETRF93@2000.0 to ETRF93@1995.0 using nkgrf17vel",
            remarks: None,
            source_crs_code: CrsCode::Epsg(7922),
            target_crs_code: CrsCode::Epsg(4936),
            accuracy: Some(0.005),
            usages: vec![epsg_usage(1352)],
            kind: OperationKind::ProjStringTransformation(
                "+proj=deformation +dt=-5 +grids=eur_nkg_nkgrf17vel.tif",
            ),
        };
        let compound = ProjCompoundCrsRecord {
            code: "S_JTSK_BALTIC_HEIGHT",
            name: "S-JTSK / Krovak + Baltic 1957 height",
            horizontal_crs_code: 5513,
            vertical_crs_code: 8357,
            usages: vec![epsg_usage(1079)],
        };

        let encoded = encode(|out, strings| {
            operation.encode(out, &mut |text| strings(text));
            nkg_operation.encode(out, &mut |text| strings(text));
            compound.encode(out, &mut |text| strings(text));
        });
        let strings = StringTable::decode(&encoded.strings, encoded.string_count).unwrap();
        let mut reader = Reader::new(&encoded.payload);
        assert_eq!(
            OperationRecord::decode(&mut reader, &strings).unwrap(),
            operation
        );
        assert_eq!(
            OperationRecord::decode(&mut reader, &strings).unwrap(),
            nkg_operation
        );
        assert_eq!(
            ProjCompoundCrsRecord::decode(&mut reader, &strings).unwrap(),
            compound
        );
        assert!(reader.is_exhausted());
    }

    #[test]
    fn nkg_crs_extent_and_an_operation_between_them_roundtrip() {
        // sqlite3 proj.db "SELECT * FROM geodetic_crs WHERE auth_name = 'NKG'", and the datum, extent and operation it names
        let extent = NkgExtentRecord {
            code: "EXTENT_2020",
            description: "Denmark; Estonia; Finland; Latvia; Lithuania; Norway; Sweden",
            west: 0.0,
            south: 50.0,
            east: 49.0,
            north: 75.0,
        };
        let crs = NkgGeodeticCrsRecord {
            code: "ETRF14",
            name: "NKG_ETRF14",
            remarks: Some("NKG Common reference frame 2014"),
            geodetic_type: GeodeticCrsType::Geocentric,
            coordinate_system_code: 6500,
            datum: NkgDatum {
                code: "DATUM_NKG_ETRF14",
                name: "NKG_ETRF14",
                ellipsoid_code: 7019,
                prime_meridian_code: 8901,
                publication_date: Some("2021-03-01"),
                frame_reference_epoch: Some(2000.0),
                anchor_epoch: None,
                usages: vec![Usage {
                    extent_code: ExtentCode::Nkg("EXTENT_2020"),
                    scope: "Geodesy.",
                }],
            },
            usages: vec![Usage {
                extent_code: ExtentCode::Nkg("EXTENT_2020"),
                scope: "Geodesy.",
            }],
        };
        let operation = OperationRecord {
            code: OperationCode::Nkg("NKG_ETRF14_TO_ETRF2014"),
            name: "NKG_ETRF14 to ETRF2014",
            remarks: None,
            source_crs_code: CrsCode::Nkg("ETRF14"),
            target_crs_code: CrsCode::Epsg(8401),
            accuracy: Some(0.01),
            usages: vec![Usage {
                extent_code: ExtentCode::Nkg("EXTENT_2020"),
                scope: "Geodesy.",
            }],
            kind: OperationKind::ProjStringTransformation(
                "+proj=deformation +t_epoch=2000.0 +grids=eur_nkg_nkgrf17vel.tif",
            ),
        };

        let encoded = encode(|out, strings| {
            extent.encode(out, &mut |text| strings(text));
            crs.encode(out, &mut |text| strings(text));
            operation.encode(out, &mut |text| strings(text));
        });
        let strings = StringTable::decode(&encoded.strings, encoded.string_count).unwrap();
        let mut reader = Reader::new(&encoded.payload);
        assert_eq!(
            NkgExtentRecord::decode(&mut reader, &strings).unwrap(),
            extent
        );
        assert_eq!(
            NkgGeodeticCrsRecord::decode(&mut reader, &strings).unwrap(),
            crs
        );
        assert_eq!(
            OperationRecord::decode(&mut reader, &strings).unwrap(),
            operation
        );
        assert!(reader.is_exhausted());
        assert_eq!(operation.source_crs_code.to_string(), "NKG:ETRF14");
    }

    #[test]
    fn epsg_codes_sort_before_proj_codes() {
        let mut codes = [
            OperationCode::Proj("WGS84_TO_WGS84_G1150"),
            OperationCode::Epsg(10778),
            OperationCode::Proj("ETRS89_TO_ETRF2000"),
            OperationCode::Epsg(1188),
        ];
        codes.sort();

        assert_eq!(
            codes,
            [
                OperationCode::Epsg(1188),
                OperationCode::Epsg(10778),
                OperationCode::Proj("ETRS89_TO_ETRF2000"),
                OperationCode::Proj("WGS84_TO_WGS84_G1150"),
            ]
        );
        assert_eq!(codes[2].to_string(), "PROJ:ETRS89_TO_ETRF2000");
    }

    #[test]
    fn operation_code_parses_proj_prefix_or_epsg_number() {
        assert_eq!(
            OperationCode::parse("PROJ:BI_HEIGHT_TO_ODN_HEIGHT"),
            Ok(OperationCode::Proj("BI_HEIGHT_TO_ODN_HEIGHT"))
        );
        assert_eq!(OperationCode::parse("4442"), Ok(OperationCode::Epsg(4442)));
        assert_eq!(
            OperationCode::parse("NKG:NO_2020_INTRAPLATE"),
            Ok(OperationCode::Nkg("NO_2020_INTRAPLATE"))
        );
        assert!(OperationCode::parse("EPSG:4442").is_err());
    }

    #[test]
    fn datum_ensemble_and_coordinate_system_roundtrip() {
        let ensemble = DatumRecord {
            code: 6326,
            name: "World Geodetic System 1984 ensemble",
            ellipsoid_code: 7030,
            prime_meridian_code: 8901,
            publication_date: None,
            frame_reference_epoch: None,
            anchor_epoch: None,
            ensemble: Some(DatumEnsemble {
                accuracy: 2.0,
                member_codes: vec![1166, 1152, 1153],
            }),
            usages: vec![epsg_usage(1262)],
        };
        let coordinate_system = CoordinateSystemRecord {
            code: 4499,
            kind: CoordinateSystemKind::Cartesian,
            axes: vec![
                Axis {
                    name: "Easting",
                    abbreviation: "X",
                    orientation: "east",
                    unit_code: 9001,
                },
                Axis {
                    name: "Northing",
                    abbreviation: "Y",
                    orientation: "north",
                    unit_code: 9001,
                },
            ],
        };

        let encoded = encode(|out, strings| {
            ensemble.encode(out, &mut |text| strings(text));
            coordinate_system.encode(out, &mut |text| strings(text));
        });
        let strings = StringTable::decode(&encoded.strings, encoded.string_count).unwrap();
        let mut reader = Reader::new(&encoded.payload);

        assert_eq!(DatumRecord::decode(&mut reader, &strings), Some(ensemble));
        assert_eq!(
            CoordinateSystemRecord::decode(&mut reader, &strings),
            Some(coordinate_system)
        );
        assert!(reader.is_exhausted());
    }

    #[test]
    fn crs_definitions_and_grid_alternatives_roundtrip() {
        let projected = CrsDefinitionRecord {
            code: 2154,
            kind: CrsDefinitionKind::Projected {
                base_crs_code: 4171,
                conversion_code: 18085,
                coordinate_system_code: 4499,
            },
            remarks: None,
            usages: vec![epsg_usage(1096)],
        };
        let geocentric = CrsDefinitionRecord {
            code: 4978,
            kind: CrsDefinitionKind::Geodetic {
                geodetic_type: GeodeticCrsType::Geocentric,
                datum_code: 6326,
                coordinate_system_code: 6500,
            },
            remarks: Some("Earth-centred, Earth-fixed."),
            usages: vec![epsg_usage(1262)],
        };
        let alternative = GridAlternativeRecord {
            original_name: "rdtrans2008",
            proj_grid_name: None,
            old_proj_grid_name: Some("rdtrans2008.gsb"),
            format: "NTv2",
            proj_method: "hgridshift",
            inverse_direction: false,
            url: Some(
                "https://salsa.debian.org/debian-gis-team/proj-rdnap/raw/upstream/2008/rdtrans2008.gsb",
            ),
            open_license: false,
            direct_download: true,
        };

        let definitions = encode(|out, strings| {
            projected.encode(out, &mut |text| strings(text));
            geocentric.encode(out, &mut |text| strings(text));
        });
        let definition_strings =
            StringTable::decode(&definitions.strings, definitions.string_count).unwrap();
        let encoded = encode(|out, strings| alternative.encode(out, &mut |text| strings(text)));
        let strings = StringTable::decode(&encoded.strings, encoded.string_count).unwrap();

        assert_eq!(
            decode_records(&definitions.payload, 2, |reader| {
                CrsDefinitionRecord::decode(reader, &definition_strings)
            }),
            Some(vec![projected, geocentric])
        );
        assert_eq!(
            decode_records(&encoded.payload, 1, |reader| {
                GridAlternativeRecord::decode(reader, &strings)
            }),
            Some(vec![alternative])
        );
    }

    #[test]
    fn vertical_compound_and_engineering_crs_definitions_roundtrip() {
        let definitions = vec![
            CrsDefinitionRecord {
                code: 5703,
                kind: CrsDefinitionKind::Vertical {
                    datum_code: 5103,
                    coordinate_system_code: 6499,
                },
                remarks: None,
                usages: vec![epsg_usage(4161)],
            },
            CrsDefinitionRecord {
                code: 5498,
                kind: CrsDefinitionKind::Compound {
                    horizontal_crs_code: 4269,
                    vertical_crs_code: 5703,
                },
                remarks: None,
                usages: vec![epsg_usage(1323)],
            },
            CrsDefinitionRecord {
                code: 5800,
                kind: CrsDefinitionKind::Engineering {
                    datum_code: 9300,
                    coordinate_system_code: 6507,
                },
                remarks: None,
                usages: vec![epsg_usage(1265)],
            },
        ];
        let encoded = encode(|out, strings| {
            for definition in &definitions {
                definition.encode(out, &mut |text| strings(text));
            }
        });
        let strings = StringTable::decode(&encoded.strings, encoded.string_count).unwrap();

        let decoded = decode_records(&encoded.payload, 3, |reader| {
            CrsDefinitionRecord::decode(reader, &strings)
        })
        .unwrap();

        assert_eq!(decoded, definitions);
        assert_eq!(decoded[0].kind.coordinate_system_code(), Some(6499));
        assert_eq!(decoded[1].kind.coordinate_system_code(), None);
    }

    #[test]
    fn vertical_and_engineering_datums_roundtrip() {
        let ensemble = VerticalDatumRecord {
            code: 1288,
            name: "British Isles height ensemble",
            frame_reference_epoch: None,
            anchor_epoch: None,
            ensemble: Some(DatumEnsemble {
                accuracy: 0.4,
                member_codes: vec![5130, 5131, 5101],
            }),
            usages: vec![epsg_usage(4606)],
        };
        let dynamic = VerticalDatumRecord {
            code: 5208,
            name: "Rikets hojdsystem 2000",
            frame_reference_epoch: Some(2000.0),
            anchor_epoch: None,
            ensemble: None,
            usages: vec![epsg_usage(3313)],
        };
        let engineering = EngineeringDatumRecord {
            code: 9300,
            name: "Astra Minas",
            usages: vec![epsg_usage(1265)],
        };
        let vertical_system = CoordinateSystemRecord {
            code: 6499,
            kind: CoordinateSystemKind::Vertical,
            axes: vec![Axis {
                name: "Gravity-related height",
                abbreviation: "H",
                orientation: "up",
                unit_code: 9001,
            }],
        };

        let encoded = encode(|out, strings| {
            ensemble.encode(out, &mut |text| strings(text));
            dynamic.encode(out, &mut |text| strings(text));
            engineering.encode(out, &mut |text| strings(text));
            vertical_system.encode(out, &mut |text| strings(text));
        });
        let strings = StringTable::decode(&encoded.strings, encoded.string_count).unwrap();
        let mut reader = Reader::new(&encoded.payload);

        assert_eq!(
            VerticalDatumRecord::decode(&mut reader, &strings),
            Some(ensemble)
        );
        assert_eq!(
            VerticalDatumRecord::decode(&mut reader, &strings),
            Some(dynamic)
        );
        assert_eq!(
            EngineeringDatumRecord::decode(&mut reader, &strings),
            Some(engineering)
        );
        assert_eq!(
            CoordinateSystemRecord::decode(&mut reader, &strings),
            Some(vertical_system)
        );
        assert!(reader.is_exhausted());
    }

    #[test]
    fn record_count_must_fill_the_payload() {
        let mut payload = Vec::new();
        let supersession = SupersessionRecord {
            superseded_code: 1112,
            replacement_code: 1672,
            same_source_target_crs: true,
        };
        supersession.encode(&mut payload);
        supersession.encode(&mut payload);

        assert_eq!(
            decode_records(&payload, 2, SupersessionRecord::decode),
            Some(vec![supersession, supersession])
        );
        assert_eq!(
            decode_records(&payload, 1, SupersessionRecord::decode),
            None
        );
        assert_eq!(
            decode_records(&payload, 3, SupersessionRecord::decode),
            None
        );
    }

    #[test]
    fn authority_crs_objects_and_an_operation_between_them_roundtrip() {
        // sqlite3 proj.db "SELECT * FROM projected_crs WHERE auth_name = 'IGNF' AND code = 'LAMB93'", the IAU_2015 datum and ellipsoid 49900 and the IGNF concatenated operation TSG399_NTFPGRAD_TO_4326
        let ignf = |code| AuthorityCode {
            authority: Authority::Ignf,
            code,
        };
        let iau = |code| {
            ObjectCode::Authority(AuthorityCode {
                authority: Authority::Iau2015,
                code,
            })
        };
        let extent = AuthorityExtentRecord {
            code: ignf("4"),
            description: "FRANCE METROPOLITAINE (CORSE COMPRISE)",
            west: -5.5,
            south: 41.0,
            east: 10.0,
            north: 52.0,
        };
        let lambert_93 = AuthorityCrsRecord {
            code: ignf("LAMB93"),
            name: "RGF93 Lambert 93",
            remarks: None,
            deprecated: false,
            kind: AuthorityCrsKind::Projected {
                base_crs_code: CrsCode::Authority(ignf("RGF93G")),
                conversion_code: ObjectCode::Authority(ignf("PRC014052")),
                coordinate_system_code: ObjectCode::Epsg(4499),
            },
            usages: vec![Usage {
                extent_code: ExtentCode::Authority(ignf("4")),
                scope: "Geodesy.",
            }],
        };
        let ellipsoid = AuthorityEllipsoidRecord {
            code: iau("49900"),
            name: "Mars (2015) - Sphere",
            semi_major_axis: 3_396_190.0,
            unit_code: ObjectCode::Epsg(9001),
            shape: EllipsoidShape::SemiMinorAxis(3_396_190.0),
            celestial_body: "Mars",
        };
        let datum = AuthorityGeodeticDatumRecord {
            code: iau("49900"),
            name: "Mars (2015) - Sphere",
            ellipsoid_code: iau("49900"),
            prime_meridian_code: iau("49900"),
            frame_reference_epoch: None,
            anchor: Some("Viking 1 lander: 47.95137 W"),
            anchor_epoch: None,
            usages: Vec::new(),
        };
        let coordinate_system = AuthorityCoordinateSystemRecord {
            code: ObjectCode::Proj("OGRAPHIC_NORTH_WEST"),
            kind: CoordinateSystemKind::Ellipsoidal,
            axes: vec![
                AuthorityAxis {
                    name: "Geodetic latitude",
                    abbreviation: "Lat",
                    orientation: "north",
                    unit_code: ObjectCode::Epsg(9122),
                },
                AuthorityAxis {
                    name: "Geodetic longitude",
                    abbreviation: "Lon",
                    orientation: "west",
                    unit_code: ObjectCode::Epsg(9122),
                },
            ],
        };
        let operation = OperationRecord {
            code: OperationCode::Authority(ignf("TSG399_NTFPGRAD_TO_4326")),
            name: "Nouvelle Triangulation Francaise Paris grades to 4326",
            remarks: None,
            source_crs_code: CrsCode::Authority(ignf("NTFPGRAD")),
            target_crs_code: CrsCode::Epsg(4326),
            accuracy: Some(1.0),
            usages: vec![Usage {
                extent_code: ExtentCode::Authority(ignf("4")),
                scope: "Geodesy.",
            }],
            kind: OperationKind::ConcatenatedOperation(vec![
                OperationStep {
                    reference: StepReference::Operation(OperationCode::Authority(ignf("TSG1240"))),
                    direction: None,
                },
                OperationStep {
                    reference: StepReference::Operation(OperationCode::Authority(ignf(
                        "TSG399_NTFG_TO_4326",
                    ))),
                    direction: None,
                },
            ]),
        };

        let encoded = encode(|out, strings| {
            extent.encode(out, &mut |text| strings(text));
            lambert_93.encode(out, &mut |text| strings(text));
            ellipsoid.encode(out, &mut |text| strings(text));
            datum.encode(out, &mut |text| strings(text));
            coordinate_system.encode(out, &mut |text| strings(text));
            operation.encode(out, &mut |text| strings(text));
        });
        let strings = StringTable::decode(&encoded.strings, encoded.string_count).unwrap();
        let mut reader = Reader::new(&encoded.payload);
        assert_eq!(
            AuthorityExtentRecord::decode(&mut reader, &strings).unwrap(),
            extent
        );
        assert_eq!(
            AuthorityCrsRecord::decode(&mut reader, &strings).unwrap(),
            lambert_93
        );
        assert_eq!(
            AuthorityEllipsoidRecord::decode(&mut reader, &strings).unwrap(),
            ellipsoid
        );
        assert_eq!(
            AuthorityGeodeticDatumRecord::decode(&mut reader, &strings).unwrap(),
            datum
        );
        assert_eq!(
            AuthorityCoordinateSystemRecord::decode(&mut reader, &strings).unwrap(),
            coordinate_system
        );
        assert_eq!(
            OperationRecord::decode(&mut reader, &strings).unwrap(),
            operation
        );
        assert!(reader.is_exhausted());
        assert_eq!(operation.code.to_string(), "IGNF:TSG399_NTFPGRAD_TO_4326");
        assert_eq!(
            OperationCode::parse("IGNF:TSG1240"),
            Ok(OperationCode::Authority(ignf("TSG1240")))
        );
    }

    #[test]
    fn frequent_strings_get_the_smallest_indexes() {
        let use_counts = BTreeMap::from([("metre", 9), ("Easting", 4), ("Afgooye", 1)]);
        let index = StringIndex::from_use_counts(&use_counts);

        assert_eq!(index.index("metre"), 0);
        assert_eq!(index.index("Easting"), 1);
        assert_eq!(index.index("Afgooye"), 2);
        let encoded = index.encode().unwrap();
        let table = StringTable::decode(&encoded, index.string_count()).unwrap();
        assert_eq!(table.get(1), Some("Easting"));
        assert_eq!(table.get(3), None);
    }
}
