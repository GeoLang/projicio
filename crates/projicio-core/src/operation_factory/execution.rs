// adapted from PROJ src/iso19111/crs.cpp, operation/singleoperation.cpp, operation/conversion.cpp, operation/transformation.cpp, operation/concatenatedoperation.cpp, operation/coordinateoperationfactory.cpp, io.cpp and src/transformations/affine.cpp (MIT), see LICENSES/PROJ-MIT.txt

mod deformation;
mod proj_pipeline;
mod proj_string_steps;
mod vertical;
#[cfg(test)]
mod vertical_tests;

use std::borrow::Cow;
use std::sync::Arc;

use fearless_simd::{Simd, f64x4, mask64x4};

pub use proj_pipeline::{CoordinateUnits, ProjPipeline};
pub(crate) use proj_pipeline::{RotatedProjection, rotated_projection};
pub use proj_string_steps::proj_string_text;
pub(crate) use proj_string_steps::{
    keeps_proj_string_extension, legacy_crs_steps, operation_through_proj_string_extensions,
    proj_string_export,
};

use super::candidate::{CandidateOperation, INVERSE_OF, inverse_step, steps_of};
use crate::datum_transformation::{
    DatumTransformation, GeocentricConversion, GeodeticCoord, Helmert,
    geocentric_transformation_from_epsg_method, is_at_reference_epoch,
    transformation_from_epsg_method,
};
use crate::horizontal_shift_grid::{
    HeightOffset, InterpolationCrs, TinShift, VerticalGridMethod,
    general_shift_grid_transformation, grid_transformation_from_epsg_method,
    interpolation_crs_side, is_vertical_grid_method, tin_shift, vertical_method_and_grid_file,
};
use crate::iso19111::common::{Measure, UnitOfMeasure};
use crate::iso19111::coordinate_operation::{
    PARAMETER_TIN_OFFSET_FILE, PARAMETER_TRANSFORMATION_REFERENCE_EPOCH, inverse_method,
};
use crate::iso19111::coordinate_system::{AxisDirection, CoordinateSystem, CoordinateSystemAxis};
use crate::iso19111::datum::GeodeticDatum;
use crate::iso19111::metadata::is_equivalent_name;
use crate::iso19111::method_and_parameter_codes::{
    CTABLE2, GENERAL_SHIFT_GTIFF, GEOGRAPHIC_GEOCENTRIC_LATITUDE, HEIGHT_TO_GEOGRAPHIC_3D,
    HORIZONTAL_SHIFT_GTIFF, LATITUDE_LONGITUDE_ELLIPSOIDAL_HEIGHT_DIFFERENCE_FILE,
    METHOD_AXIS_ORDER_REVERSAL_2D, METHOD_AXIS_ORDER_REVERSAL_3D, METHOD_CARTESIAN_GRID_OFFSETS,
    METHOD_CARTESIAN_GRID_OFFSETS_BY_TIN_INTERPOLATION_JSON, METHOD_CHANGE_VERTICAL_UNIT,
    METHOD_CHANGE_VERTICAL_UNIT_WITHOUT_FACTOR, METHOD_GEOCENTRIC_TRANSLATION_GEOCENTRIC,
    METHOD_GEOCENTRIC_TRANSLATION_GEOGRAPHIC_2D, METHOD_GEOCENTRIC_TRANSLATION_GEOGRAPHIC_3D,
    METHOD_GEOCENTRIC_TRANSLATIONS_BY_GRID_IGN, METHOD_GEOGRAPHIC_2D_OFFSETS,
    METHOD_GEOGRAPHIC_2D_WITH_HEIGHT_OFFSETS, METHOD_GEOGRAPHIC_3D_OFFSETS,
    METHOD_GEOGRAPHIC_GEOCENTRIC, METHOD_GEOGRAPHIC2D_OFFSETS_BY_TIN_INTERPOLATION_JSON,
    METHOD_HEIGHT_DEPTH_REVERSAL, METHOD_LONGITUDE_ROTATION,
    METHOD_MOLODENSKY_BADEKAS_COORDINATE_FRAME_GEOCENTRIC,
    METHOD_MOLODENSKY_BADEKAS_COORDINATE_FRAME_GEOGRAPHIC_2D,
    METHOD_MOLODENSKY_BADEKAS_COORDINATE_FRAME_GEOGRAPHIC_3D,
    METHOD_MOLODENSKY_BADEKAS_POSITION_VECTOR_GEOCENTRIC,
    METHOD_MOLODENSKY_BADEKAS_POSITION_VECTOR_GEOGRAPHIC_2D,
    METHOD_MOLODENSKY_BADEKAS_POSITION_VECTOR_GEOGRAPHIC_3D, METHOD_NADCON, METHOD_NADCON5_2D,
    METHOD_NTV1, METHOD_NTV2, METHOD_VERTICAL_OFFSET, METHOD_VERTICAL_OFFSET_AND_SLOPE,
    METHOD_VERTICAL_OFFSET_BY_TIN_INTERPOLATION_JSON, PARAMETER_EASTING_OFFSET,
    PARAMETER_LATITUDE_LONGITUDE_DIFFERENCE_FILE, PARAMETER_NORTHING_OFFSET,
    PARAMETER_UNIT_CONVERSION_SCALAR,
};
use crate::iso19111::operation::{
    Conversion, OperationMethod, OperationParameterValue, ParameterValue, Transformation,
};
use crate::iso19111::proj_pipeline::{PipelineStep, is_inverse_step, parse_pipeline, written};
use crate::iso19111::{
    CoordinateOperation, Crs, DerivedGeodeticCrs, DerivedGeographicCrs, GeodeticBaseCrs,
    METHOD_POLE_ROTATION_GRIB, METHOD_POLE_ROTATION_NETCDF, ProjBasedOperation, ProjectedCrs,
    ProjectionByName, ROTATED_GEOGRAPHIC_METHOD_PREFIXES, UtmZone, VerticalHorizontalCrs,
    mapping_for_method, method_epsg_code, projection_by_name, utm_zone,
};
use crate::projection::epsg_method::math::adjlon;
use crate::projection::epsg_method::{
    EpsgMethodLanes, EpsgMethodProjection, LONGITUDE_OF_NATURAL_ORIGIN, LONGITUDE_OF_ORIGIN,
    LambdaPhi, epsg_method_projection,
};
use crate::{Coord, Ellipsoid, Error, GeocentricCoord, Geographic, ProjErrorCode, Projection};
use vertical::{GridPosition, VerticalStep};

// these EPSG methods run in horizontal_shift_grid on a registered grid
const HORIZONTAL_GRID_METHODS: [i32; 5] = [
    METHOD_NADCON,
    METHOD_NTV1,
    METHOD_NTV2,
    METHOD_NADCON5_2D,
    METHOD_GEOCENTRIC_TRANSLATIONS_BY_GRID_IGN,
];
// PROJ 9.9 has no projection for these conversion methods
const CONVERSION_METHODS_WITHOUT_PROJ: [i32; 5] = [9816, 9817, 9826, 9828, 9830];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NotExecutableKind {
    NoProjImplementation,
    MissingGrid,
    Unported,
    // proj_create refuses the definition with this error code
    Refused(ProjErrorCode),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NotExecutable {
    pub(crate) kind: NotExecutableKind,
    pub(crate) reason: String,
}

impl NotExecutable {
    fn unported(reason: String) -> Self {
        Self {
            kind: NotExecutableKind::Unported,
            reason,
        }
    }

    fn without_proj(reason: String) -> Self {
        Self {
            kind: NotExecutableKind::NoProjImplementation,
            reason,
        }
    }

    fn from_projection_error(error: Error) -> Self {
        match error {
            Error::Proj { code, reason } => Self {
                kind: NotExecutableKind::Refused(code),
                reason,
            },
            other => Self::unported(other.to_string()),
        }
    }

    pub(crate) fn into_error(self, operation: &str) -> Error {
        Error::OperationNotExecutable {
            operation: operation.to_string(),
            reason: self.reason,
        }
    }
}

// crs.cpp GeodeticCRS::addAxisSwap's order: for each native axis, 1 for an east longitude and 2 for a north latitude, negated for a west or south one
type GeographicAxisOrder = [i8; 2];

const LONGITUDE_LATITUDE: GeographicAxisOrder = [1, 2];

fn longitude_latitude(axis_order: GeographicAxisOrder, native: [f64; 2]) -> [f64; 2] {
    let [first, second] = [0, 1].map(|axis| native[axis] * f64::from(axis_order[axis].signum()));
    if axis_order[0].unsigned_abs() == 1 {
        [first, second]
    } else {
        [second, first]
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct GeographicAxes {
    axis_order: GeographicAxisOrder,
    radians_per_unit: f64,
    // None for a 2D CRS, whose third coordinate passes through untouched
    metres_per_height_unit: Option<f64>,
    prime_meridian: f64,
    ellipsoid: Ellipsoid,
    // the axes of a spherical planetocentric CRS, whose latitude PROJ's geoc step converts
    geocentric_latitude: bool,
}

impl GeographicAxes {
    fn latitude_conversion(&self) -> proj_pipeline::GeocentricLatitude {
        proj_pipeline::GeocentricLatitude {
            es: self.ellipsoid.e2(),
        }
    }

    fn decode(&self, native: [f64; 3]) -> GeodeticCoord {
        let [longitude, latitude] = longitude_latitude(
            self.axis_order,
            [native[0], native[1]].map(|value| value * self.radians_per_unit),
        );
        let latitude = if self.geocentric_latitude {
            self.latitude_conversion().geographic_latitude_of(latitude)
        } else {
            latitude
        };
        GeodeticCoord {
            longitude,
            latitude,
            height: native[2] * self.metres_per_height_unit.unwrap_or(1.0),
        }
    }

    fn encode(&self, point: GeodeticCoord) -> [f64; 3] {
        let longitude = point.longitude / self.radians_per_unit;
        let latitude = if self.geocentric_latitude {
            self.latitude_conversion()
                .geocentric_latitude_of(point.latitude)
        } else {
            point.latitude
        } / self.radians_per_unit;
        let height = point.height / self.metres_per_height_unit.unwrap_or(1.0);
        let [first, second] = if self.axis_order[0].unsigned_abs() == 1 {
            [longitude, latitude]
        } else {
            [latitude, longitude]
        };
        [
            first * f64::from(self.axis_order[0].signum()),
            second * f64::from(self.axis_order[1].signum()),
            height,
        ]
    }

    fn relative_to_greenwich(&self, point: GeodeticCoord) -> GeodeticCoord {
        // proj leaves out the longlat step, and its longitude wrapping, on a Greenwich CRS
        if self.prime_meridian == 0.0 {
            return point;
        }
        GeodeticCoord {
            longitude: adjlon(point.longitude + self.prime_meridian),
            ..point
        }
    }

    fn relative_to_prime_meridian(&self, point: GeodeticCoord) -> GeodeticCoord {
        if self.prime_meridian == 0.0 {
            return point;
        }
        GeodeticCoord {
            longitude: adjlon(point.longitude - self.prime_meridian),
            ..point
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct PlanarAxes {
    // native axis i holds signs[i] times easting (index 0) or northing (index 1)
    indices: [usize; 2],
    signs: [f64; 2],
    metres_per_unit: f64,
    metres_per_height_unit: Option<f64>,
}

impl PlanarAxes {
    fn decode(&self, native: [f64; 3]) -> [f64; 3] {
        let [first, second] =
            [0, 1].map(|axis| native[axis] * self.metres_per_unit * self.signs[axis]);
        let [easting, northing] = if self.indices[0] == 0 {
            [first, second]
        } else {
            [second, first]
        };
        [
            easting,
            northing,
            native[2] * self.metres_per_height_unit.unwrap_or(1.0),
        ]
    }

    fn encode(&self, easting_northing_height: [f64; 3]) -> [f64; 3] {
        let [easting, northing, height] = easting_northing_height;
        let [first, second] = if self.indices[0] == 0 {
            [easting, northing]
        } else {
            [northing, easting]
        };
        [
            first * self.signs[0] / self.metres_per_unit,
            second * self.signs[1] / self.metres_per_unit,
            height / self.metres_per_height_unit.unwrap_or(1.0),
        ]
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum CrsCoordinates {
    Geographic(GeographicAxes),
    Planar(PlanarAxes),
    Geocentric { metres_per_unit: f64 },
}

fn geographic_axes(crs: &Crs) -> Result<GeographicAxes, NotExecutable> {
    let (axes, datum) = match crs {
        Crs::Geographic(geographic) => (&geographic.coordinate_system.axes[..], &geographic.datum),
        Crs::Geodetic(geodetic) if geodetic.is_spherical_planetocentric() => {
            (geodetic.coordinate_system.axes(), &geodetic.datum)
        }
        Crs::DerivedGeographic(derived) => (
            &derived.coordinate_system.axes[..],
            derived.base_crs.datum(),
        ),
        Crs::Bound(bound) => return geographic_axes(&bound.source_crs),
        // singleoperation.cpp extractGeographicCRSIfGeographicCRSOrEquivalent, where the vertical value passes untouched
        Crs::Compound(compound) => return geographic_axes(&compound.components[0]),
        Crs::Geodetic(_)
        | Crs::Projected(_)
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
            return Err(NotExecutable::unported(format!(
                "{} is not a geographic CRS",
                crs.name()
            )));
        }
    };
    let order = |direction: AxisDirection| -> Option<i8> {
        match direction {
            AxisDirection::East => Some(1),
            AxisDirection::West => Some(-1),
            AxisDirection::North => Some(2),
            AxisDirection::South => Some(-2),
            _ => None,
        }
    };
    let axis_order = match (order(axes[0].direction), order(axes[1].direction)) {
        (Some(first), Some(second)) if first.abs() != second.abs() => [first, second],
        _ => {
            return Err(NotExecutable::unported(format!(
                "{} has {} and {} axes",
                crs.name(),
                axes[0].direction.as_str(),
                axes[1].direction.as_str()
            )));
        }
    };
    Ok(GeographicAxes {
        axis_order,
        radians_per_unit: axes[0].unit.conversion_to_si,
        metres_per_height_unit: axes.get(2).map(|axis| axis.unit.conversion_to_si),
        prime_meridian: datum.prime_meridian().longitude.si_value(),
        ellipsoid: Ellipsoid::from(datum.ellipsoid()),
        geocentric_latitude: matches!(crs, Crs::Geodetic(_)),
    })
}

fn planar_axes(axes: &[CoordinateSystemAxis]) -> Result<PlanarAxes, NotExecutable> {
    // proj's ProjectedCRS::addUnitConvertAndAxisSwap
    let identity = ([0, 1], [1.0, 1.0]);
    let mapped = |direction: AxisDirection| match direction {
        AxisDirection::West => Some((0, -1.0)),
        AxisDirection::East => Some((0, 1.0)),
        AxisDirection::South => Some((1, -1.0)),
        AxisDirection::North => Some((1, 1.0)),
        _ => None,
    };
    let (first, second) = (axes[0].direction, axes[1].direction);
    let (indices, signs) = if first == AxisDirection::East && second == AxisDirection::North {
        identity
    } else if first != second {
        match (mapped(first), mapped(second)) {
            (Some((first_index, _)), Some((second_index, _))) if first_index == second_index => {
                // axisswap.cpp refuses an order with the same axis twice
                return Err(NotExecutable {
                    kind: NotExecutableKind::Refused(ProjErrorCode::InvalidOpIllegalArgValue),
                    reason: format!("axisswap: {first:?} and {second:?} axes are the same axis"),
                });
            }
            (Some((first_index, first_sign)), Some((second_index, second_sign))) => {
                ([first_index, second_index], [first_sign, second_sign])
            }
            _ => identity,
        }
    } else {
        // proj's case for EPSG:32661 and EPSG:32761, polar CRSs with two north or two south axes
        let northing_easting = axes[0].name.to_ascii_lowercase().starts_with("northing")
            && axes[1].name.to_ascii_lowercase().starts_with("easting");
        let polar = matches!(first, AxisDirection::North | AxisDirection::South);
        if polar && northing_easting {
            ([1, 0], [1.0, 1.0])
        } else {
            identity
        }
    };
    Ok(PlanarAxes {
        indices,
        signs,
        metres_per_unit: axes[0].unit.conversion_to_si,
        metres_per_height_unit: axes.get(2).map(|axis| axis.unit.conversion_to_si),
    })
}

fn crs_coordinates(crs: &Crs) -> Result<CrsCoordinates, NotExecutable> {
    match crs {
        Crs::Geographic(_) | Crs::DerivedGeographic(_) => {
            Ok(CrsCoordinates::Geographic(geographic_axes(crs)?))
        }
        Crs::Geodetic(geodetic) if geodetic.is_spherical_planetocentric() => {
            Ok(CrsCoordinates::Geographic(geographic_axes(crs)?))
        }
        Crs::Projected(projected) => Ok(CrsCoordinates::Planar(planar_axes(
            &projected.coordinate_system.axes,
        )?)),
        Crs::Geodetic(geodetic) => Ok(CrsCoordinates::Geocentric {
            metres_per_unit: geodetic.coordinate_system.axes()[0].unit.conversion_to_si,
        }),
        Crs::DerivedGeodetic(derived) => Ok(CrsCoordinates::Geocentric {
            metres_per_unit: derived.coordinate_system.axes()[0].unit.conversion_to_si,
        }),
        Crs::Bound(bound) => crs_coordinates(&bound.source_crs),
        // proj exports a step retagged with a compound CRS through its horizontal CRS
        Crs::Compound(compound) => crs_coordinates(&compound.components[0]),
        Crs::DerivedProjected(derived) => Ok(CrsCoordinates::Planar(planar_axes(
            derived.coordinate_system.axes(),
        )?)),
        Crs::Vertical(_)
        | Crs::Engineering(_)
        | Crs::DerivedVertical(_)
        | Crs::Temporal(_)
        | Crs::Parametric(_)
        | Crs::DerivedEngineering(_)
        | Crs::DerivedTemporal(_)
        | Crs::DerivedParametric(_) => Err(NotExecutable::unported(format!(
            "{} is not a geodetic or projected CRS",
            crs.name()
        ))),
    }
}

fn horizontal_component(crs: &Crs) -> &Crs {
    match crs {
        Crs::Compound(compound) => &compound.components[0],
        other => other,
    }
}

enum GeodeticEnd {
    Geographic {
        axes: GeographicAxes,
        conversion: GeocentricConversion,
    },
    Geocentric {
        metres_per_unit: f64,
    },
}

impl GeodeticEnd {
    fn new(crs: &Crs) -> Result<Self, NotExecutable> {
        match crs_coordinates(crs)? {
            CrsCoordinates::Geographic(axes) => Ok(GeodeticEnd::Geographic {
                axes,
                conversion: GeocentricConversion::new(&axes.ellipsoid)
                    .map_err(|error| NotExecutable::unported(error.to_string()))?,
            }),
            CrsCoordinates::Geocentric { metres_per_unit } => {
                Ok(GeodeticEnd::Geocentric { metres_per_unit })
            }
            CrsCoordinates::Planar(_) => Err(NotExecutable::unported(format!(
                "{} is a projected CRS",
                crs.name()
            ))),
        }
    }

    fn is_geographic_2d(&self) -> bool {
        matches!(self, GeodeticEnd::Geographic { axes, .. } if axes.metres_per_height_unit.is_none())
    }

    fn native_to_geocentric(&self, native: [f64; 3]) -> Result<GeocentricCoord, Error> {
        match self {
            GeodeticEnd::Geographic { axes, conversion } => {
                conversion.forward(axes.relative_to_greenwich(axes.decode(native)))
            }
            GeodeticEnd::Geocentric { metres_per_unit } => Ok(GeocentricCoord {
                x: native[0] * metres_per_unit,
                y: native[1] * metres_per_unit,
                z: native[2] * metres_per_unit,
            }),
        }
    }

    fn native_from_geocentric(&self, point: GeocentricCoord) -> [f64; 3] {
        match self {
            GeodeticEnd::Geographic { axes, conversion } => {
                axes.encode(axes.relative_to_prime_meridian(conversion.inverse(point)))
            }
            GeodeticEnd::Geocentric { metres_per_unit } => [
                point.x / metres_per_unit,
                point.y / metres_per_unit,
                point.z / metres_per_unit,
            ],
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum ConversionEnd {
    // a projected CRS's addUnitConvertAndAxisSwap, unchanged for a CRS without steps
    Planar(PlanarAxes),
    // a geographic source CRS's inverse export, or a derived geographic target CRS's addAngularUnitConvertAndAxisSwap
    Geographic(GeographicAxes),
}

impl ConversionEnd {
    fn decode(&self, native: [f64; 3]) -> [f64; 3] {
        match self {
            ConversionEnd::Planar(planar) => planar.decode(native),
            ConversionEnd::Geographic(axes) => {
                let point = axes.decode(native);
                [point.longitude, point.latitude, point.height]
            }
        }
    }

    fn encode(&self, point: [f64; 3]) -> [f64; 3] {
        match self {
            ConversionEnd::Planar(planar) => planar.encode(point),
            ConversionEnd::Geographic(axes) => axes.encode(geodetic_coord(point)),
        }
    }

    fn decode_relative_to_greenwich(&self, native: [f64; 3]) -> [f64; 3] {
        // the inverse longlat step of a geographic source CRS adds its prime meridian, which only a projection's +pm removes
        match self {
            ConversionEnd::Planar(planar) => planar.decode(native),
            ConversionEnd::Geographic(axes) => {
                let point = axes.relative_to_greenwich(axes.decode(native));
                [point.longitude, point.latitude, point.height]
            }
        }
    }

    fn encode_relative_to_greenwich(&self, point: [f64; 3]) -> [f64; 3] {
        match self {
            ConversionEnd::Planar(planar) => planar.encode(point),
            ConversionEnd::Geographic(axes) => {
                axes.encode(axes.relative_to_prime_meridian(geodetic_coord(point)))
            }
        }
    }
}

enum ProjectionMethod {
    Native(Box<EpsgMethodProjection>),
    // the conversion's PROJ string, for a method from_epsg_method does not run
    ProjPipeline(proj_pipeline::ProjPipeline),
}

enum ExecutableStep {
    AxisOrder {
        source: GeographicAxes,
        target: GeographicAxes,
    },
    // conversion.cpp's Geographic latitude / Geocentric latitude conversion between a geographic and a spherical planetocentric CRS
    GeocentricLatitude {
        source: GeographicAxes,
        target: GeographicAxes,
    },
    Projection {
        forward_source: ConversionEnd,
        forward_target: ConversionEnd,
        projection: ProjectionMethod,
        inverse: bool,
    },
    GeographicGeocentric {
        source: GeodeticEnd,
        target: GeodeticEnd,
    },
    GeographicDatumShift {
        source: GeographicAxes,
        target: GeographicAxes,
        transformation: Box<dyn DatumTransformation + Send + Sync>,
        inverse: bool,
        keep_input_height: bool,
    },
    // proj's unitconvert, axisswap and longlat steps between a geographic CRS's axes and radians from Greenwich
    GeodeticFromNative(GeographicAxes),
    GeodeticToNative(GeographicAxes),
    // proj's push v_3 and pop v_3
    PushHeight,
    PopHeight,
    Cart {
        ellipsoid: Ellipsoid,
        conversion: GeocentricConversion,
    },
    InverseCart {
        ellipsoid: Ellipsoid,
        conversion: GeocentricConversion,
    },
    Helmert {
        helmert: Box<Helmert>,
        inverse: bool,
    },
    GeocentricHelmert {
        source: GeodeticEnd,
        target: GeodeticEnd,
        helmert: Box<Helmert>,
        inverse: bool,
        keep_input_height: bool,
    },
    // proj's affine step with the offsets and matrix singleoperation.cpp writes for the native first two coordinates
    Affine {
        offsets: [f64; 2],
        matrix: [[f64; 2]; 2],
        affine: proj_pipeline::affine::Affine,
        // singleoperation.cpp converts a seismic bin grid's map grid to metres easting then northing ahead of the affine step
        forward_source_axes: PlanarAxes,
        inverse: bool,
    },
    // proj's affine step on all three coordinates, as singleoperation.cpp writes the 3D Affine parametric transformation
    Affine3d {
        offsets: [f64; 3],
        matrix: [[f64; 3]; 3],
        affine: proj_pipeline::affine::Affine,
        forward_source: ConversionEnd,
        forward_target: ConversionEnd,
        inverse: bool,
    },
    CartesianGridOffsets {
        source: PlanarAxes,
        target: PlanarAxes,
        offsets: [f64; 2],
    },
    TinShift {
        source: PlanarAxes,
        target: PlanarAxes,
        tin: Arc<TinShift>,
        inverse: bool,
    },
    Vertical(VerticalStep),
    GeocentricShifts(deformation::GeocentricShifts),
    DeformationModel(deformation::DeformationModelStep),
    ProjBased {
        steps: Vec<ExecutableStep>,
        restores_horizontal: bool,
    },
    // proj's set +v_4 step after the deformation step of a point motion operation
    SetEpoch(f64),
    // proj's PROJBasedOperation of proj.db's PROJ:PROJString method, which runs its own pipeline
    ProjPipeline(proj_pipeline::ProjPipeline),
}

fn run_steps(
    steps: &[ExecutableStep],
    point: [f64; 3],
    mut epoch: Option<f64>,
) -> Result<[f64; 3], Error> {
    let mut heights = Vec::new();
    let mut native = point;
    for step in steps {
        native = step.run(native, &mut epoch, &mut heights)?;
    }
    Ok(native)
}

fn geodetic_coord([longitude, latitude, height]: [f64; 3]) -> GeodeticCoord {
    GeodeticCoord {
        longitude,
        latitude,
        height,
    }
}

fn geocentric_coord([x, y, z]: [f64; 3]) -> GeocentricCoord {
    GeocentricCoord { x, y, z }
}

fn run_affine(
    affine: &proj_pipeline::affine::Affine,
    forward_source: &ConversionEnd,
    forward_target: &ConversionEnd,
    inverse: bool,
    native: [f64; 3],
) -> Result<[f64; 3], Error> {
    // singleoperation.cpp writes no toff or tscale, so affine.cpp leaves the time unchanged
    if inverse {
        let [x, y, z] = forward_target.decode(native);
        let [x, y, z, _] = affine.inverse([x, y, z, 0.0])?;
        return Ok(forward_source.encode_relative_to_greenwich([x, y, z]));
    }
    let [x, y, z] = forward_source.decode_relative_to_greenwich(native);
    let [x, y, z, _] = affine.forward([x, y, z, 0.0]);
    Ok(forward_target.encode([x, y, z]))
}

impl ExecutableStep {
    fn run(
        &self,
        native: [f64; 3],
        epoch: &mut Option<f64>,
        heights: &mut Vec<f64>,
    ) -> Result<[f64; 3], Error> {
        let current_epoch = *epoch;
        match self {
            ExecutableStep::AxisOrder { source, target } => {
                Ok(target.encode(source.decode(native)))
            }
            ExecutableStep::GeocentricLatitude { source, target } => {
                let point = source.relative_to_greenwich(source.decode(native));
                Ok(target.encode(target.relative_to_prime_meridian(point)))
            }
            ExecutableStep::Projection {
                projection: ProjectionMethod::ProjPipeline(pipeline),
                ..
            } => pipeline.run(native, current_epoch),
            ExecutableStep::Projection {
                forward_source,
                forward_target,
                projection: ProjectionMethod::Native(projection),
                inverse: false,
            } => {
                let [lambda, phi, height] = forward_source.decode(native);
                let projected = projection.forward_radians(LambdaPhi { lambda, phi })?;
                Ok(forward_target.encode([projected.x, projected.y, height]))
            }
            ExecutableStep::Projection {
                forward_source,
                forward_target,
                projection: ProjectionMethod::Native(projection),
                inverse: true,
            } => {
                let [easting, northing, height] = forward_target.decode(native);
                let point = projection.inverse_radians(Coord::new(easting, northing))?;
                Ok(forward_source.encode([point.lambda, point.phi, height]))
            }
            ExecutableStep::GeographicGeocentric { source, target } => {
                Ok(target.native_from_geocentric(source.native_to_geocentric(native)?))
            }
            ExecutableStep::GeographicDatumShift {
                source,
                target,
                transformation,
                inverse,
                keep_input_height,
            } => {
                let point = source.decode(native);
                let mut shifted = if *inverse {
                    transformation.inverse(point, current_epoch)?
                } else {
                    transformation.forward(point, current_epoch)?
                };
                if *keep_input_height {
                    shifted.height = point.height;
                }
                Ok(target.encode(shifted))
            }
            ExecutableStep::GeodeticFromNative(axes) => {
                let point = axes.relative_to_greenwich(axes.decode(native));
                Ok([point.longitude, point.latitude, point.height])
            }
            ExecutableStep::GeodeticToNative(axes) => {
                Ok(axes.encode(axes.relative_to_prime_meridian(geodetic_coord(native))))
            }
            ExecutableStep::PushHeight => {
                heights.push(native[2]);
                Ok(native)
            }
            ExecutableStep::PopHeight => {
                let height = heights
                    .pop()
                    .expect("proj_optimized removes push and pop steps only in adjacent pairs");
                Ok([native[0], native[1], height])
            }
            ExecutableStep::Cart { conversion, .. } => {
                let point = conversion.forward(geodetic_coord(native))?;
                Ok([point.x, point.y, point.z])
            }
            ExecutableStep::InverseCart { conversion, .. } => {
                let point = conversion.inverse(geocentric_coord(native));
                Ok([point.longitude, point.latitude, point.height])
            }
            ExecutableStep::Helmert { helmert, inverse } => {
                let point = geocentric_coord(native);
                let shifted = if *inverse {
                    helmert.inverse(point, current_epoch)?
                } else {
                    helmert.forward(point, current_epoch)?
                };
                Ok([shifted.x, shifted.y, shifted.z])
            }
            ExecutableStep::GeocentricHelmert {
                source,
                target,
                helmert,
                inverse,
                keep_input_height,
            } => {
                let geocentric = source.native_to_geocentric(native)?;
                let shifted = if *inverse {
                    helmert.inverse(geocentric, current_epoch)?
                } else {
                    helmert.forward(geocentric, current_epoch)?
                };
                let mut output = target.native_from_geocentric(shifted);
                if *keep_input_height {
                    output[2] = native[2];
                }
                Ok(output)
            }
            ExecutableStep::Affine {
                affine,
                forward_source_axes,
                inverse,
                ..
            } => run_affine(
                affine,
                &ConversionEnd::Planar(*forward_source_axes),
                &ConversionEnd::Planar(UNCHANGED_PLANAR_AXES),
                *inverse,
                native,
            ),
            ExecutableStep::Affine3d {
                affine,
                forward_source,
                forward_target,
                inverse,
                ..
            } => run_affine(affine, forward_source, forward_target, *inverse, native),
            ExecutableStep::CartesianGridOffsets {
                source,
                target,
                offsets,
            } => {
                let [easting, northing, height] = source.decode(native);
                Ok(target.encode([easting + offsets[0], northing + offsets[1], height]))
            }
            ExecutableStep::TinShift {
                source,
                target,
                tin,
                inverse,
            } => {
                let point = source.decode(native);
                let shifted = if *inverse {
                    tin.inverse(point)?
                } else {
                    tin.forward(point)?
                };
                Ok(target.encode(shifted))
            }
            ExecutableStep::Vertical(step) => step.run(native),
            ExecutableStep::GeocentricShifts(shifts) => shifts.run(native, current_epoch),
            ExecutableStep::DeformationModel(step) => step.run(native, current_epoch),
            ExecutableStep::ProjBased {
                steps,
                restores_horizontal,
            } => {
                let mut point = run_steps(steps, native, current_epoch)?;
                if *restores_horizontal {
                    point[0] = native[0];
                    point[1] = native[1];
                }
                Ok(point)
            }
            ExecutableStep::SetEpoch(set_epoch) => {
                *epoch = Some(*set_epoch);
                Ok(native)
            }
            ExecutableStep::ProjPipeline(pipeline) => pipeline.run(native, current_epoch),
        }
    }
}

pub(crate) struct ExecutionPlan {
    steps: Vec<ExecutableStep>,
}

pub(crate) enum ProjectionLanes<'a> {
    Forward {
        source: &'a GeographicAxes,
        target: &'a PlanarAxes,
        projection: EpsgMethodLanes<'a>,
    },
    Inverse {
        source: &'a PlanarAxes,
        target: &'a GeographicAxes,
        projection: EpsgMethodLanes<'a>,
    },
}

impl ExecutionPlan {
    pub(crate) fn projection_lanes(&self) -> Option<ProjectionLanes<'_>> {
        let [
            ExecutableStep::Projection {
                forward_source: ConversionEnd::Geographic(geographic),
                forward_target: ConversionEnd::Planar(planar),
                projection: ProjectionMethod::Native(projection),
                inverse,
            },
        ] = self.steps.as_slice()
        else {
            return None;
        };
        if geographic.geocentric_latitude {
            return None;
        }
        let projection = projection.lanes()?;
        Some(if *inverse {
            ProjectionLanes::Inverse {
                source: planar,
                target: geographic,
                projection,
            }
        } else {
            ProjectionLanes::Forward {
                source: geographic,
                target: planar,
                projection,
            }
        })
    }
}

pub(crate) struct ConvertedLanes<S: Simd> {
    pub(crate) native: [f64x4<S>; 3],
    pub(crate) valid: mask64x4<S>,
}

impl ProjectionLanes<'_> {
    #[inline(always)]
    pub(crate) fn run<S: Simd>(&self, simd: S, native: [f64x4<S>; 3]) -> ConvertedLanes<S> {
        match self {
            Self::Forward {
                source,
                target,
                projection,
            } => {
                let [first, second] = [0, 1].map(|axis| {
                    native[axis]
                        * source.radians_per_unit
                        * f64::from(source.axis_order[axis].signum())
                });
                let [longitude, latitude] = if source.axis_order[0].unsigned_abs() == 1 {
                    [first, second]
                } else {
                    [second, first]
                };
                let height = native[2] * source.metres_per_height_unit.unwrap_or(1.0);
                let projected = projection.forward_radians(simd, longitude, latitude);
                let [first, second] = if target.indices[0] == 0 {
                    [projected.x, projected.y]
                } else {
                    [projected.y, projected.x]
                };
                ConvertedLanes {
                    native: [
                        first * target.signs[0] / target.metres_per_unit,
                        second * target.signs[1] / target.metres_per_unit,
                        height / target.metres_per_height_unit.unwrap_or(1.0),
                    ],
                    valid: projected.valid,
                }
            }
            Self::Inverse {
                source,
                target,
                projection,
            } => {
                let [first, second] =
                    [0, 1].map(|axis| native[axis] * source.metres_per_unit * source.signs[axis]);
                let [easting, northing] = if source.indices[0] == 0 {
                    [first, second]
                } else {
                    [second, first]
                };
                let height = native[2] * source.metres_per_height_unit.unwrap_or(1.0);
                let geographic = projection.inverse_radians(simd, easting, northing);
                let longitude = geographic.lambda / target.radians_per_unit;
                let latitude = geographic.phi / target.radians_per_unit;
                let [first, second] = if target.axis_order[0].unsigned_abs() == 1 {
                    [longitude, latitude]
                } else {
                    [latitude, longitude]
                };
                ConvertedLanes {
                    native: [
                        first * f64::from(target.axis_order[0].signum()),
                        second * f64::from(target.axis_order[1].signum()),
                        height / target.metres_per_height_unit.unwrap_or(1.0),
                    ],
                    valid: geographic.valid,
                }
            }
        }
    }
}

fn proj_cart_pair_cancels(previous: &Ellipsoid, current: &Ellipsoid) -> bool {
    // io.cpp PROJStringFormatter::toString removes a cart step beside its inverse, and a cart pair between WGS84 and GRS80
    previous == current
        || (proj_writes_wgs84_or_grs80(previous) && proj_writes_wgs84_or_grs80(current))
}

fn proj_step_back(removed_at: usize) -> usize {
    // io.cpp deletePrevAndCurIter resumes one pair before the removed steps, and never before the second step
    removed_at.saturating_sub(1).max(1)
}

fn proj_writes_wgs84_or_grs80(ellipsoid: &Ellipsoid) -> bool {
    // datum.cpp lookForProjWellKnownEllps writes a named ellipsoid for a semi-major axis and inverse flattening within a relative 1e-10 of its own
    [Ellipsoid::WGS84, Ellipsoid::GRS80].iter().any(|known| {
        (ellipsoid.a - known.a).abs() < 1e-10 * known.a
            && (1.0 / ellipsoid.f - 1.0 / known.f).abs() < 1e-10 / known.f
    })
}

fn affine_parameter_texts(offsets: &[f64; 2], matrix: &[[f64; 2]; 2]) -> [String; 6] {
    // singleoperation.cpp exportToPROJStringGeneric writes xoff, s11, s12, yoff, s21 and s22, and io.cpp PROJStringFormatter::toString compares the printed values
    [
        offsets[0],
        matrix[0][0],
        matrix[0][1],
        offsets[1],
        matrix[1][0],
        matrix[1][1],
    ]
    .map(crate::iso19111::proj_string_number)
}

fn affine_3d_parameter_texts(offsets: &[f64; 3], matrix: &[[f64; 3]; 3]) -> [String; 12] {
    // singleoperation.cpp writes xoff, s11, s12 and s13, then the same for y and z
    std::array::from_fn(|index| {
        let (row, column) = (index / 4, index % 4);
        let value = if column == 0 {
            offsets[row]
        } else {
            matrix[row][column - 1]
        };
        crate::iso19111::proj_string_number(value)
    })
}

fn adjacent_steps_cancel(previous: &ExecutableStep, current: &ExecutableStep) -> bool {
    match (previous, current) {
        // io.cpp PROJStringFormatter::toString removes a step beside its inverse when every parameter prints alike
        (
            ExecutableStep::Affine {
                offsets: previous_offsets,
                matrix: previous_matrix,
                forward_source_axes: previous_forward_source_axes,
                inverse: previous_inverse,
                ..
            },
            ExecutableStep::Affine {
                offsets: current_offsets,
                matrix: current_matrix,
                forward_source_axes: current_forward_source_axes,
                inverse: current_inverse,
                ..
            },
        ) => {
            previous_inverse != current_inverse
                && previous_forward_source_axes == current_forward_source_axes
                && affine_parameter_texts(previous_offsets, previous_matrix)
                    == affine_parameter_texts(current_offsets, current_matrix)
        }
        (
            ExecutableStep::Affine3d {
                offsets: previous_offsets,
                matrix: previous_matrix,
                forward_source: previous_forward_source,
                forward_target: previous_forward_target,
                inverse: previous_inverse,
                ..
            },
            ExecutableStep::Affine3d {
                offsets: current_offsets,
                matrix: current_matrix,
                forward_source: current_forward_source,
                forward_target: current_forward_target,
                inverse: current_inverse,
                ..
            },
        ) => {
            previous_inverse != current_inverse
                && previous_forward_source == current_forward_source
                && previous_forward_target == current_forward_target
                && affine_3d_parameter_texts(previous_offsets, previous_matrix)
                    == affine_3d_parameter_texts(current_offsets, current_matrix)
        }
        (
            ExecutableStep::GeodeticToNative(previous_axes),
            ExecutableStep::GeodeticFromNative(current_axes),
        ) => previous_axes == current_axes,
        (ExecutableStep::PopHeight, ExecutableStep::PushHeight)
        | (ExecutableStep::PushHeight, ExecutableStep::PopHeight) => true,
        (
            ExecutableStep::Cart {
                ellipsoid: previous_ellipsoid,
                ..
            },
            ExecutableStep::InverseCart {
                ellipsoid: current_ellipsoid,
                ..
            },
        )
        | (
            ExecutableStep::InverseCart {
                ellipsoid: previous_ellipsoid,
                ..
            },
            ExecutableStep::Cart {
                ellipsoid: current_ellipsoid,
                ..
            },
        ) => proj_cart_pair_cancels(previous_ellipsoid, current_ellipsoid),
        _ => false,
    }
}

fn proj_optimized(mut steps: Vec<ExecutableStep>) -> Vec<ExecutableStep> {
    // io.cpp PROJStringFormatter::toString removes zero helmert steps first, then scans adjacent pairs from the left, stepping back one after each removal
    // a zero time-specific Helmert stays, as it still refuses a point at another coordinate epoch
    steps.retain(|step| {
        !matches!(step, ExecutableStep::Helmert { helmert, .. } if helmert.proj_removes_step() && !helmert.is_time_specific())
    });
    let mut current = 1;
    while current < steps.len() {
        if adjacent_steps_cancel(&steps[current - 1], &steps[current]) {
            steps.drain(current - 1..=current);
            current = proj_step_back(current - 1);
        } else {
            current += 1;
        }
    }
    steps
}

// conversion.cpp Conversion::_exportToPROJString writes no source CRS ahead of these methods
const CONVERSION_METHODS_WITHOUT_SOURCE_CRS: [i32; 13] = [
    METHOD_CHANGE_VERTICAL_UNIT,
    METHOD_CHANGE_VERTICAL_UNIT_WITHOUT_FACTOR,
    METHOD_AFFINE_PARAMETRIC,
    METHOD_SIMILARITY,
    METHOD_SEISMIC_BIN_GRID_I_EQUALS_J_PLUS_90,
    METHOD_SEISMIC_BIN_GRID_I_EQUALS_J_MINUS_90,
    METHOD_AXIS_ORDER_REVERSAL_2D,
    METHOD_AXIS_ORDER_REVERSAL_3D,
    METHOD_GEOGRAPHIC_GEOCENTRIC,
    METHOD_GEOGRAPHIC_2D_OFFSETS,
    METHOD_GEOGRAPHIC_3D_OFFSETS,
    METHOD_GEOGRAPHIC_2D_WITH_HEIGHT_OFFSETS,
    METHOD_HEIGHT_DEPTH_REVERSAL,
];

fn conversion_source_horizontal(crs: &Crs) -> &Crs {
    // conversion.cpp Conversion::_exportToPROJString takes the base of a compound CRS's bound first component, but not of a bound CRS
    match crs {
        Crs::Compound(compound) => match &compound.components[0] {
            Crs::Bound(bound) => &bound.source_crs,
            first => first,
        },
        other => other,
    }
}

fn exports_its_deriving_conversion(derived: &DerivedGeographicCrs) -> bool {
    // crs.cpp DerivedGeographicCRS::_exportToPROJString writes the deriving conversion of these methods and raises for any other
    let method = &derived.deriving_conversion.method.name;
    ROTATED_GEOGRAPHIC_METHOD_PREFIXES
        .iter()
        .any(|prefix| method.starts_with(prefix))
        || [METHOD_POLE_ROTATION_GRIB, METHOD_POLE_ROTATION_NETCDF]
            .iter()
            .any(|name| method.eq_ignore_ascii_case(name))
}

fn derived_geographic_source_deriving_conversion(
    step: &CoordinateOperation,
) -> Option<(CoordinateOperation, bool)> {
    let CoordinateOperation::Conversion {
        conversion,
        source_crs,
        target_crs,
    } = step
    else {
        return None;
    };
    let method = conversion_method_code(&conversion.method).ok()?;
    let writes_source_crs = conversion.method.name != GEOGRAPHIC_GEOCENTRIC_LATITUDE
        && !CONVERSION_METHODS_WITHOUT_SOURCE_CRS.contains(&method.code);
    let (forward_source, _) = method.forward(source_crs, target_crs);
    let Crs::DerivedGeographic(derived) = conversion_source_horizontal(forward_source) else {
        return None;
    };
    if !writes_source_crs || !exports_its_deriving_conversion(derived) {
        return None;
    }
    let deriving_conversion = CoordinateOperation::Conversion {
        conversion: derived.deriving_conversion.clone(),
        source_crs: Arc::new(Crs::from((*derived.base_crs).clone())),
        target_crs: Arc::new(Crs::DerivedGeographic(derived.clone())),
    };
    Some((deriving_conversion, method.inverse))
}

fn push_exported_step<'a>(
    exported: &mut Vec<Cow<'a, CoordinateOperation>>,
    step: Cow<'a, CoordinateOperation>,
) -> Result<(), Error> {
    let Some((deriving_conversion, inverse)) = derived_geographic_source_deriving_conversion(&step)
    else {
        exported.push(step);
        return Ok(());
    };
    // conversion.cpp Conversion::_exportToPROJString writes a geographic source CRS inverted ahead of the conversion, and InverseConversion::_exportToPROJString inverts both
    if inverse {
        exported.push(step);
        push_exported_step(exported, Cow::Owned(deriving_conversion))
    } else {
        push_exported_step(exported, Cow::Owned(inverse_step(&deriving_conversion)?))?;
        exported.push(step);
        Ok(())
    }
}

fn exported_steps(
    operation: &CoordinateOperation,
) -> Result<Vec<Cow<'_, CoordinateOperation>>, Error> {
    let mut exported = Vec::new();
    for step in flattened_steps(operation) {
        push_exported_step(&mut exported, Cow::Borrowed(step))?;
    }
    Ok(exported)
}

fn compiled_exported_steps(
    operation: &CoordinateOperation,
) -> Result<Vec<ExecutableStep>, NotExecutable> {
    let exported =
        exported_steps(operation).map_err(|error| NotExecutable::unported(error.to_string()))?;
    let operations: Vec<&CoordinateOperation> = exported.iter().map(|step| &**step).collect();
    let mut steps = Vec::new();
    for (index, step) in operations.iter().enumerate() {
        steps.extend(compile_step(
            step,
            concatenated_step_position(&operations, index),
        )?);
    }
    Ok(steps)
}

impl ExecutionPlan {
    pub(crate) fn new(candidate: &CandidateOperation) -> Result<Self, NotExecutable> {
        let steps = compiled_exported_steps(&candidate.operation)?;
        let projects_beside_other_units = steps.iter().any(|step| {
            matches!(
                step,
                ExecutableStep::Projection {
                    forward_source: ConversionEnd::Planar(_),
                    ..
                } | ExecutableStep::Projection {
                    forward_target: ConversionEnd::Geographic(_),
                    ..
                }
            )
        });
        // pipeline.cpp refuses a projection whose neighbour step has other units, as a projection from a geocentric CRS or to a derived geographic CRS has
        if projects_beside_other_units {
            let text = proj_string_text(&candidate.operation)
                .map_err(|error| NotExecutable::unported(error.to_string()))?;
            proj_pipeline::ProjPipeline::compile(&text)?;
        }
        Ok(Self {
            steps: proj_optimized(steps),
        })
    }

    pub(crate) fn run(&self, point: [f64; 3], epoch: Option<f64>) -> Result<[f64; 3], Error> {
        run_steps(&self.steps, point, epoch)
    }
}

const TIME_SPECIFIC_HELMERT_METHODS: [i32; 2] = [1065, 1066];

pub(crate) fn runs_at_coordinate_epoch(
    candidate: &CandidateOperation,
    coordinate_epoch: Option<f64>,
) -> bool {
    let Some(epoch) = coordinate_epoch else {
        return true;
    };
    flattened_steps(&candidate.operation).iter().all(|step| {
        let CoordinateOperation::Transformation(transformation) = step else {
            return true;
        };
        let time_specific = transformation_method_code(transformation)
            .is_ok_and(|method| TIME_SPECIFIC_HELMERT_METHODS.contains(&method.code));
        if !time_specific {
            return true;
        }
        parameter_measure(
            &transformation.parameter_values,
            PARAMETER_TRANSFORMATION_REFERENCE_EPOCH,
        )
        .is_ok_and(|reference| is_at_reference_epoch(reference.si_value(), epoch))
    })
}

fn concatenated_step_position<'a>(
    operations: &[&'a CoordinateOperation],
    index: usize,
) -> GridPosition<'a> {
    let operation = operations[index];
    let is_vertical = |crs: &Crs| matches!(crs, Crs::Vertical(_) | Crs::DerivedVertical(_));
    let vertical_grid_between_vertical_crss = is_vertical(operation.source_crs())
        && is_vertical(operation.target_crs())
        && vertical_grid_file(operation).is_some();
    if !vertical_grid_between_vertical_crss {
        return GridPosition::StepCrs;
    }
    // PROJ 9.9.0 writes such a step's vgridshift after the previous step's conversion back to degrees and stops on mismatched units, as for EPSG:11505
    let carried = operations[..index]
        .iter()
        .rev()
        .flat_map(|step| [step.target_crs(), step.source_crs()])
        .find(|crs| matches!(**crs, Crs::Geographic(_)));
    match carried {
        Some(crs) => GridPosition::CarriedGeographic(crs),
        None => GridPosition::StepCrs,
    }
}

fn flattened_steps(operation: &CoordinateOperation) -> Vec<&CoordinateOperation> {
    steps_of(operation)
        .iter()
        .flat_map(|step| match step {
            CoordinateOperation::Concatenated(_) => flattened_steps(step),
            single => vec![single],
        })
        .collect()
}

struct MethodCode {
    code: i32,
    inverse: bool,
}

impl MethodCode {
    fn unsigned_code(&self) -> Result<u32, NotExecutable> {
        // EPSG method codes are u32 in projection, datum_transformation and horizontal_shift_grid
        u32::try_from(self.code).map_err(|_| {
            NotExecutable::unported(format!("EPSG method code {} is negative", self.code))
        })
    }

    fn forward<'a>(&self, source: &'a Crs, target: &'a Crs) -> (&'a Crs, &'a Crs) {
        // an INVERSE(EPSG) method runs its EPSG forward method from the step's target to its source
        if self.inverse {
            (target, source)
        } else {
            (source, target)
        }
    }
}

fn method_code(method: &OperationMethod) -> Result<MethodCode, NotExecutable> {
    let method_name = &method.name;
    let Some(identifier) = method.identifiers.first() else {
        // OperationMethod::getEPSGCode looks a method without identifier up by name, and PROJ exports an inverse operation as its forward method inverted
        let (forward_method, inverse) = match method_name.strip_prefix(INVERSE_OF) {
            Some(_) => (inverse_method(method), true),
            None => (method.clone(), false),
        };
        // getMapping(const OperationMethod *) also matches names that getEPSGCode does not list
        let code = match method_epsg_code(&forward_method) {
            0 => mapping_for_method(&forward_method).map_or(0, |mapping| mapping.epsg_code),
            code => code,
        };
        return match code {
            0 => Err(NotExecutable::unported(format!(
                "method {method_name} has no EPSG code"
            ))),
            code => Ok(MethodCode { code, inverse }),
        };
    };
    let inverse = match identifier.code_space.as_str() {
        "EPSG" => false,
        "INVERSE(EPSG)" => true,
        other => {
            return Err(NotExecutable::unported(format!(
                "method {method_name} is coded by {other}"
            )));
        }
    };
    let code = identifier.code.parse().map_err(|_| {
        NotExecutable::unported(format!(
            "method {method_name} has the code {}",
            identifier.code
        ))
    })?;
    Ok(MethodCode { code, inverse })
}

// proj_constants.h names of the methods authority_factory substitutes for a grid file proj.db lists
const PROJ_HORIZONTAL_SHIFT_METHOD_NAMES: [&str; 2] = [HORIZONTAL_SHIFT_GTIFF, CTABLE2];
const METHOD_GEOGRAPHIC3D_TO_GRAVITY_RELATED_HEIGHT_GTX: i32 = 9665;

fn transformation_method_code(
    transformation: &Transformation,
) -> Result<MethodCode, NotExecutable> {
    let parameter_count = transformation.parameter_values.len();
    if transformation.is_inverse_transformation {
        // InverseCoordinateOperation::_exportToPROJString writes its forward between startInversion and stopInversion
        let forward =
            method_code_with_proj_names(&inverse_method(&transformation.method), parameter_count)?;
        return Ok(MethodCode {
            inverse: !forward.inverse,
            ..forward
        });
    }
    method_code_with_proj_names(&transformation.method, parameter_count)
}

fn proj_helmert_method_code(method: &OperationMethod, parameter_count: usize) -> Option<i32> {
    // singleoperation.cpp exportToPROJStringGeneric tests getEPSGCode or the parameter count and a case-blind name in this order, and "Inverse of" methods have no EPSG code
    let code = method_epsg_code(method);
    let name = method.name.to_ascii_lowercase();
    let time_dependent = name.contains("time dependent") || name.contains("time-dependent");
    let coordinate_frame = name.contains("coordinate frame") || name.contains("cf");
    let position_vector = name.contains("position vector") || name.contains("pv");
    let named = |count: usize, matched: bool| parameter_count == count && matched;
    // datum_transformation runs every code of a group with the same helmert terms as the code given here
    let helmert_code = if matches!(code, 1132 | 1133 | 1140) {
        1132
    } else if named(7, coordinate_frame && !time_dependent)
        || matches!(code, 1032 | 9607 | 1038 | 1149)
    {
        1032
    } else if named(15, coordinate_frame && time_dependent) || matches!(code, 1056..=1058) {
        1056
    } else if named(7, position_vector && !time_dependent) || matches!(code, 1033 | 9606 | 1037) {
        1033
    } else if named(15, position_vector && time_dependent) || matches!(code, 1053..=1055) {
        1053
    } else if named(3, name.contains("geocentric translations"))
        || matches!(code, 1031 | 9603 | 1035)
    {
        1031
    } else {
        return None;
    };
    Some(helmert_code)
}

fn conversion_method_code(method: &OperationMethod) -> Result<MethodCode, NotExecutable> {
    // conversion.cpp writes a method EPSG does not register by its PROJ name, and getEPSGCode gives it 0
    let (forward, inverse) = match method.name.strip_prefix(INVERSE_OF) {
        Some(_) => (inverse_method(method), true),
        None => (method.clone(), false),
    };
    let pole_rotation = [METHOD_POLE_ROTATION_GRIB, METHOD_POLE_ROTATION_NETCDF]
        .iter()
        .any(|name| forward.name.eq_ignore_ascii_case(name));
    let has_proj_name_only = forward.name.starts_with("PROJ ")
        || pole_rotation
        || mapping_for_method(&forward)
            .is_some_and(|mapping| mapping.epsg_code == 0 && mapping.proj_name_main.is_some());
    if method.identifiers.is_empty() && has_proj_name_only {
        return Ok(MethodCode { code: 0, inverse });
    }
    let unknown = method.identifiers.is_empty()
        && method_epsg_code(&forward) == 0
        && mapping_for_method(&forward).is_none();
    if unknown {
        // conversion.cpp Conversion::_exportToPROJString
        return Err(NotExecutable::without_proj(format!(
            "Unsupported conversion method: {}",
            forward.name
        )));
    }
    method_code(method)
}

fn method_code_with_proj_names(
    method: &OperationMethod,
    parameter_count: usize,
) -> Result<MethodCode, NotExecutable> {
    if let Some(code) = proj_helmert_method_code(method, parameter_count) {
        // singleoperation.cpp writes a parsed "Inverse of" Helmert forward, so PROJ runs it in the wrong direction
        return Ok(MethodCode {
            code,
            inverse: method.name.starts_with(INVERSE_OF),
        });
    }
    if method.identifiers.is_empty() {
        let (forward_name, inverse) = match method.name.strip_prefix("Inverse of ") {
            Some(forward_name) => (forward_name, true),
            None => (method.name.as_str(), false),
        };
        // singleoperation.cpp exports both as the hgridshift step horizontal_shift_grid runs for NTv2
        if PROJ_HORIZONTAL_SHIFT_METHOD_NAMES.contains(&forward_name) {
            return Ok(MethodCode {
                code: METHOD_NTV2,
                inverse,
            });
        }
        // singleoperation.cpp writes it as a forward vgridshift, which EPSG's geoid model methods run in reverse
        if forward_name.eq_ignore_ascii_case(HEIGHT_TO_GEOGRAPHIC_3D) {
            return Ok(MethodCode {
                code: METHOD_GEOGRAPHIC3D_TO_GRAVITY_RELATED_HEIGHT_GTX,
                inverse: !inverse,
            });
        }
    }
    method_code(method)
}

fn si_parameters(parameter_values: &[OperationParameterValue]) -> Vec<(u32, f64)> {
    parameter_values
        .iter()
        .filter_map(|parameter_value| match &parameter_value.value {
            ParameterValue::Measure(measure) => {
                let code = u32::try_from(parameter_value.parameter.epsg_code()).ok()?;
                Some((code, measure.si_value()))
            }
            ParameterValue::Integer(_) | ParameterValue::Filename(_) | ParameterValue::Text(_) => {
                None
            }
        })
        .collect()
}

fn parameter_measure(
    parameter_values: &[OperationParameterValue],
    code: i32,
) -> Result<&Measure, NotExecutable> {
    parameter_values
        .iter()
        .filter(|parameter_value| parameter_value.parameter.epsg_code() == code)
        .find_map(|parameter_value| match &parameter_value.value {
            ParameterValue::Measure(measure) => Some(measure),
            ParameterValue::Integer(_) | ParameterValue::Filename(_) | ParameterValue::Text(_) => {
                None
            }
        })
        .ok_or_else(|| NotExecutable::unported(format!("EPSG parameter {code} is missing")))
}

fn file_names(parameter_values: &[OperationParameterValue]) -> Vec<&str> {
    grid_files(parameter_values)
        .into_iter()
        .map(|(_, file_name)| file_name)
        .collect()
}

fn grid_files(parameter_values: &[OperationParameterValue]) -> Vec<(i32, &str)> {
    parameter_values
        .iter()
        .filter_map(|parameter_value| match &parameter_value.value {
            ParameterValue::Filename(file_name) => {
                Some((parameter_value.parameter.epsg_code(), file_name.as_str()))
            }
            ParameterValue::Measure(_) | ParameterValue::Integer(_) | ParameterValue::Text(_) => {
                None
            }
        })
        .collect()
}

fn missing_grid(grids: &[&str]) -> NotExecutable {
    NotExecutable {
        kind: NotExecutableKind::MissingGrid,
        reason: format!("grid {} is not readable", grids.join(", ")),
    }
}

fn grid_not_executable(error: Error) -> NotExecutable {
    match error {
        Error::GridError(reason) => NotExecutable {
            kind: NotExecutableKind::MissingGrid,
            reason,
        },
        // horizontal_shift_grid raises the other errors where singleoperation.cpp writes no PROJ string
        other => NotExecutable::without_proj(other.to_string()),
    }
}

fn compile_step(
    step: &CoordinateOperation,
    position: GridPosition<'_>,
) -> Result<Vec<ExecutableStep>, NotExecutable> {
    match step {
        CoordinateOperation::Conversion {
            conversion,
            source_crs,
            target_crs,
        } => {
            if conversion.method.name == GEOGRAPHIC_GEOCENTRIC_LATITUDE {
                let derived_geodetic = [source_crs, target_crs]
                    .iter()
                    .any(|crs| matches!(***crs, Crs::DerivedGeodetic(_)));
                if derived_geodetic {
                    // crs.cpp DerivedGeodeticCRS::_exportToPROJString
                    return Err(NotExecutable::without_proj(
                        "DerivedGeodeticCRS cannot be exported to PROJ string".to_string(),
                    ));
                }
                return Ok(vec![ExecutableStep::GeocentricLatitude {
                    source: geographic_axes(source_crs)?,
                    target: geographic_axes(target_crs)?,
                }]);
            }
            if let Some(inverse) = affine_3d_inverse(&conversion.method) {
                return affine_3d_conversion(conversion, source_crs, target_crs, inverse)
                    .map(|step| vec![step]);
            }
            let method = conversion_method_code(&conversion.method)?;
            let forward_method = if method.inverse {
                Cow::Owned(inverse_method(&conversion.method))
            } else {
                Cow::Borrowed(&conversion.method)
            };
            let parameter_count = conversion.parameter_values.len();
            // singleoperation.cpp exportToPROJStringGeneric writes a conversion by a Helmert method, as a DerivedGeodeticCRS derives, as it writes a transformation
            if let Some(code) = proj_helmert_method_code(&forward_method, parameter_count) {
                return compile_geodetic_transformation(
                    &MethodCode {
                        code,
                        inverse: method.inverse,
                    },
                    &conversion.parameter_values,
                    source_crs,
                    target_crs,
                );
            }
            compile_conversion(method, conversion, source_crs, target_crs, position)
                .map(|step| vec![step])
        }
        CoordinateOperation::Transformation(transformation) => {
            compile_transformation(transformation, position)
        }
        CoordinateOperation::PointMotion(point_motion) => deformation::point_motion(point_motion),
        CoordinateOperation::Concatenated(concatenated) => Err(NotExecutable::unported(format!(
            "{} is a concatenated operation inside a step",
            concatenated.name
        ))),
        CoordinateOperation::ProjBased(proj_based) => {
            compile_proj_based(proj_based).map(|step| vec![step])
        }
        CoordinateOperation::ProjString(operation) => {
            proj_pipeline::ProjPipeline::compile(&operation.proj_string)
                .map(|pipeline| vec![ExecutableStep::ProjPipeline(pipeline)])
        }
    }
}

fn proj_based_with_run_order_steps(
    proj_based: &ProjBasedOperation,
) -> Result<Cow<'_, ProjBasedOperation>, Error> {
    // projbasedoperation.cpp writes an inverted operation's forward steps between startInversion and stopInversion
    if !proj_based.inverse {
        return Ok(Cow::Borrowed(proj_based));
    }
    let steps = proj_based
        .steps
        .iter()
        .rev()
        .map(inverse_step)
        .collect::<Result<Vec<_>, Error>>()?;
    Ok(Cow::Owned(ProjBasedOperation {
        steps,
        inverse: false,
        ..proj_based.clone()
    }))
}

fn compile_proj_based(proj_based: &ProjBasedOperation) -> Result<ExecutableStep, NotExecutable> {
    // coordinateoperationfactory.cpp MyPROJStringExportableHorizVertical and MyPROJStringExportableHorizVerticalHorizPROJBased
    // pushOmitZUnitConversion leaves out only the height unit conversion, so the interpolation CRS to target step in 3D changes the height
    let run_order = proj_based_with_run_order_steps(proj_based)
        .map_err(|error| NotExecutable::unported(error.to_string()))?;
    let proj_based = &*run_order;
    let mut steps = Vec::new();
    for step in proj_based.steps.iter().flat_map(flattened_steps) {
        steps.extend(compile_step(step, GridPosition::ProjBased(proj_based))?);
    }
    Ok(ExecutableStep::ProjBased {
        steps: proj_optimized(steps),
        restores_horizontal: proj_based.restores_horizontal,
    })
}

const METHOD_AFFINE_PARAMETRIC: i32 = 9624;
const METHOD_SIMILARITY: i32 = 9621;
const PARAMETER_A0: i32 = 8623;
const PARAMETER_A1: i32 = 8624;
const PARAMETER_A2: i32 = 8625;
const PARAMETER_B0: i32 = 8639;
const PARAMETER_B1: i32 = 8640;
const PARAMETER_B2: i32 = 8641;
const PARAMETER_ORDINATE_1_EVAL_POINT_TARGET_CRS: i32 = 8621;
const PARAMETER_ORDINATE_2_EVAL_POINT_TARGET_CRS: i32 = 8622;
const PARAMETER_SCALE_FACTOR_FOR_SOURCE_CRS_AXES: i32 = 1061;
const PARAMETER_ROTATION_ANGLE_OF_SOURCE_CRS_AXES: i32 = 8614;
const METHOD_SEISMIC_BIN_GRID_I_EQUALS_J_PLUS_90: i32 = 9666;
const METHOD_SEISMIC_BIN_GRID_I_EQUALS_J_MINUS_90: i32 = 1049;
const PARAMETER_BIN_GRID_ORIGIN_I: i32 = 8733;
const PARAMETER_BIN_GRID_ORIGIN_J: i32 = 8734;
const PARAMETER_BIN_GRID_ORIGIN_EASTING: i32 = 8735;
const PARAMETER_BIN_GRID_ORIGIN_NORTHING: i32 = 8736;
const PARAMETER_SCALE_FACTOR_OF_BIN_GRID: i32 = 8737;
const PARAMETER_BIN_WIDTH_ON_I_AXIS: i32 = 8738;
const PARAMETER_BIN_WIDTH_ON_J_AXIS: i32 = 8739;
const PARAMETER_MAP_GRID_BEARING_OF_BIN_GRID_J_AXIS: i32 = 8740;
const PARAMETER_BIN_NODE_INCREMENT_ON_I_AXIS: i32 = 8741;
const PARAMETER_BIN_NODE_INCREMENT_ON_J_AXIS: i32 = 8742;

fn refuse_derived_crs_export(crs: &Crs) -> Result<(), NotExecutable> {
    // crs.cpp DerivedGeodeticCRS::_exportToPROJString raises, and DerivedGeographicCRS::_exportToPROJString raises for a method it does not write
    let class = match crs {
        Crs::DerivedGeodetic(_) => "DerivedGeodeticCRS",
        Crs::DerivedGeographic(derived) if !exports_its_deriving_conversion(derived) => {
            "DerivedGeographicCRS"
        }
        _ => return Ok(()),
    };
    Err(NotExecutable::without_proj(format!(
        "{class} cannot be exported to PROJ string"
    )))
}

fn compile_generic(
    method: &MethodCode,
    parameter_values: &[OperationParameterValue],
    source: &Crs,
    target: &Crs,
) -> Result<Option<ExecutableStep>, NotExecutable> {
    // singleoperation.cpp SingleOperation::exportToPROJStringGeneric, shared by conversions and transformations
    let raw = |code: i32| -> Result<f64, NotExecutable> {
        Ok(parameter_measure(parameter_values, code)?.value)
    };
    let step = match method.code {
        METHOD_AFFINE_PARAMETRIC => affine(
            [raw(PARAMETER_A0)?, raw(PARAMETER_B0)?],
            [
                [raw(PARAMETER_A1)?, raw(PARAMETER_A2)?],
                [raw(PARAMETER_B1)?, raw(PARAMETER_B2)?],
            ],
            UNCHANGED_PLANAR_AXES,
            method.inverse,
        )?,
        METHOD_SIMILARITY => {
            let scale = raw(PARAMETER_SCALE_FACTOR_FOR_SOURCE_CRS_AXES)?;
            let rotation = parameter_measure(
                parameter_values,
                PARAMETER_ROTATION_ANGLE_OF_SOURCE_CRS_AXES,
            )?
            .si_value();
            affine(
                [
                    raw(PARAMETER_ORDINATE_1_EVAL_POINT_TARGET_CRS)?,
                    raw(PARAMETER_ORDINATE_2_EVAL_POINT_TARGET_CRS)?,
                ],
                [
                    [scale * rotation.cos(), scale * rotation.sin()],
                    [-scale * rotation.sin(), scale * rotation.cos()],
                ],
                UNCHANGED_PLANAR_AXES,
                method.inverse,
            )?
        }
        METHOD_SEISMIC_BIN_GRID_I_EQUALS_J_PLUS_90
        | METHOD_SEISMIC_BIN_GRID_I_EQUALS_J_MINUS_90 => {
            seismic_bin_grid(method, parameter_values, source, target)?
        }
        METHOD_AXIS_ORDER_REVERSAL_2D | METHOD_AXIS_ORDER_REVERSAL_3D => {
            ExecutableStep::AxisOrder {
                source: geographic_axes(source)?,
                target: geographic_axes(target)?,
            }
        }
        METHOD_GEOGRAPHIC_GEOCENTRIC => {
            // singleoperation.cpp writes the source and target CRSs of this method through their own PROJ string export
            refuse_derived_crs_export(source)?;
            refuse_derived_crs_export(target)?;
            ExecutableStep::GeographicGeocentric {
                source: GeodeticEnd::new(source)?,
                target: GeodeticEnd::new(target)?,
            }
        }
        METHOD_CHANGE_VERTICAL_UNIT => ExecutableStep::Vertical(vertical::vertical_scale(
            parameter_measure(parameter_values, PARAMETER_UNIT_CONVERSION_SCALAR)?.si_value(),
            method.inverse,
        )?),
        METHOD_HEIGHT_DEPTH_REVERSAL => {
            ExecutableStep::Vertical(vertical::vertical_scale(-1.0, method.inverse)?)
        }
        _ => return Ok(None),
    };
    Ok(Some(step))
}

fn seismic_bin_grid(
    method: &MethodCode,
    parameter_values: &[OperationParameterValue],
    source: &Crs,
    target: &Crs,
) -> Result<ExecutableStep, NotExecutable> {
    // singleoperation.cpp writes the reverse of EPSG guidance note 7-2 section 2.4.3.3, from the map grid to the bin grid
    let si = |code: i32| -> Result<f64, NotExecutable> {
        Ok(parameter_measure(parameter_values, code)?.si_value())
    };
    let origin = [
        si(PARAMETER_BIN_GRID_ORIGIN_I)?,
        si(PARAMETER_BIN_GRID_ORIGIN_J)?,
    ];
    let origin_easting = si(PARAMETER_BIN_GRID_ORIGIN_EASTING)?;
    let origin_northing = si(PARAMETER_BIN_GRID_ORIGIN_NORTHING)?;
    let scale_factor = si(PARAMETER_SCALE_FACTOR_OF_BIN_GRID)?;
    let bin_width_i = si(PARAMETER_BIN_WIDTH_ON_I_AXIS)?;
    let bin_width_j = si(PARAMETER_BIN_WIDTH_ON_J_AXIS)?;
    let bearing = si(PARAMETER_MAP_GRID_BEARING_OF_BIN_GRID_J_AXIS)?;
    let increment_i = si(PARAMETER_BIN_NODE_INCREMENT_ON_I_AXIS)?;
    let increment_j = si(PARAMETER_BIN_NODE_INCREMENT_ON_J_AXIS)?;
    if scale_factor == 0.0 || bin_width_i == 0.0 || bin_width_j == 0.0 {
        return Err(NotExecutable::without_proj(
            "Invalid seismic bin grid operation: the scale factor of the bin grid and the bin widths must be non-zero"
                .to_string(),
        ));
    }
    let bins_per_metre_i = increment_i / (scale_factor * bin_width_i);
    let bins_per_metre_j = increment_j / (scale_factor * bin_width_j);
    let sign_i = if method.code == METHOD_SEISMIC_BIN_GRID_I_EQUALS_J_PLUS_90 {
        1.0
    } else {
        -1.0
    };
    let matrix = [
        [
            sign_i * bins_per_metre_i * bearing.cos(),
            -sign_i * bins_per_metre_i * bearing.sin(),
        ],
        [
            bins_per_metre_j * bearing.sin(),
            bins_per_metre_j * bearing.cos(),
        ],
    ];
    let offsets = std::array::from_fn(|row| {
        origin[row] - (matrix[row][0] * origin_easting + matrix[row][1] * origin_northing)
    });
    let forward_source_axes = match method.forward(source, target).0 {
        Crs::Projected(projected) => planar_axes(&projected.coordinate_system.axes)?,
        _ => UNCHANGED_PLANAR_AXES,
    };
    affine(offsets, matrix, forward_source_axes, method.inverse)
}

fn affine(
    offsets: [f64; 2],
    matrix: [[f64; 2]; 2],
    forward_source_axes: PlanarAxes,
    inverse: bool,
) -> Result<ExecutableStep, NotExecutable> {
    // affine.cpp reads the third row and column of the identity for the terms singleoperation.cpp leaves out
    let [[a, b], [d, e]] = matrix;
    let runnable = runnable_affine(
        [offsets[0], offsets[1], 0.0],
        [[a, b, 0.0], [d, e, 0.0], [0.0, 0.0, 1.0]],
        inverse,
    )?;
    Ok(ExecutableStep::Affine {
        offsets,
        matrix,
        affine: runnable,
        forward_source_axes,
        inverse,
    })
}

fn runnable_affine(
    offsets: [f64; 3],
    matrix: [[f64; 3]; 3],
    inverse: bool,
) -> Result<proj_pipeline::affine::Affine, NotExecutable> {
    let runnable = proj_pipeline::affine::Affine::new(offsets, matrix);
    if inverse && !runnable.has_inverse() {
        return Err(NotExecutable::unported(
            "the affine matrix is not invertible".to_string(),
        ));
    }
    Ok(runnable)
}

// proj_constants.h PROJ_WKT2_NAME_METHOD_3D_AFFINE_PARAMETRIC_TRANSFORMATION, a method with no EPSG code
const METHOD_3D_AFFINE_PARAMETRIC: &str = "3D Affine parametric transformation";

fn affine_3d_inverse(method: &OperationMethod) -> Option<bool> {
    // singleoperation.cpp exportToPROJStringGeneric matches the method by its exact name
    match method.name.strip_prefix(INVERSE_OF) {
        Some(forward_name) => (forward_name == METHOD_3D_AFFINE_PARAMETRIC).then_some(true),
        None => (method.name == METHOD_3D_AFFINE_PARAMETRIC).then_some(false),
    }
}

fn parameter_measure_named<'a>(
    parameter_values: &'a [OperationParameterValue],
    name: &str,
) -> Result<&'a Measure, NotExecutable> {
    // singleoperation.cpp parameterValue finds a parameter without an EPSG code by its name
    parameter_values
        .iter()
        .filter(|parameter_value| is_equivalent_name(&parameter_value.parameter.name, name))
        .find_map(|parameter_value| match &parameter_value.value {
            ParameterValue::Measure(measure) => Some(measure),
            ParameterValue::Integer(_) | ParameterValue::Filename(_) | ParameterValue::Text(_) => {
                None
            }
        })
        .ok_or_else(|| NotExecutable::unported(format!("parameter {name} is missing")))
}

fn affine_3d(
    parameter_values: &[OperationParameterValue],
    forward_source: ConversionEnd,
    forward_target: ConversionEnd,
    inverse: bool,
) -> Result<ExecutableStep, NotExecutable> {
    let coded = |code: i32| -> Result<f64, NotExecutable> {
        Ok(parameter_measure(parameter_values, code)?.value)
    };
    let named = |name: &str| -> Result<f64, NotExecutable> {
        Ok(parameter_measure_named(parameter_values, name)?.value)
    };
    let offsets = [coded(PARAMETER_A0)?, coded(PARAMETER_B0)?, named("C0")?];
    let matrix = [
        [coded(PARAMETER_A1)?, coded(PARAMETER_A2)?, named("A3")?],
        [coded(PARAMETER_B1)?, coded(PARAMETER_B2)?, named("B3")?],
        [named("C1")?, named("C2")?, named("C3")?],
    ];
    Ok(ExecutableStep::Affine3d {
        offsets,
        matrix,
        affine: runnable_affine(offsets, matrix, inverse)?,
        forward_source,
        forward_target,
        inverse,
    })
}

fn conversion_source_end(crs: &Crs) -> Result<ConversionEnd, NotExecutable> {
    let horizontal = conversion_source_horizontal(crs);
    match horizontal {
        Crs::Geographic(_) => Ok(ConversionEnd::Geographic(geographic_axes(horizontal)?)),
        Crs::Geodetic(geodetic) if geodetic.is_spherical_planetocentric() => {
            Ok(ConversionEnd::Geographic(geographic_axes(horizontal)?))
        }
        Crs::Projected(projected) => Ok(ConversionEnd::Planar(planar_axes(
            &projected.coordinate_system.axes,
        )?)),
        Crs::DerivedGeographic(_) => {
            refuse_derived_crs_export(horizontal)?;
            Ok(ConversionEnd::Planar(UNCHANGED_PLANAR_AXES))
        }
        Crs::DerivedGeodetic(derived) if derived.is_spherical_planetocentric() => {
            refuse_derived_crs_export(horizontal)?;
            Ok(ConversionEnd::Planar(UNCHANGED_PLANAR_AXES))
        }
        Crs::Geodetic(_)
        | Crs::Bound(_)
        | Crs::Compound(_)
        | Crs::Vertical(_)
        | Crs::Engineering(_)
        | Crs::DerivedProjected(_)
        | Crs::DerivedGeodetic(_)
        | Crs::DerivedVertical(_)
        | Crs::Temporal(_)
        | Crs::Parametric(_)
        | Crs::DerivedEngineering(_)
        | Crs::DerivedTemporal(_)
        | Crs::DerivedParametric(_) => Ok(ConversionEnd::Planar(UNCHANGED_PLANAR_AXES)),
    }
}

fn conversion_target_end(crs: &Crs) -> Result<ConversionEnd, NotExecutable> {
    // conversion.cpp Conversion::_exportToPROJString converts to the units and axes of a projected, derived projected or derived geographic target CRS after the step
    if let Some(projected) = projected_component(crs) {
        return Ok(ConversionEnd::Planar(planar_axes(
            &projected.coordinate_system.axes,
        )?));
    }
    match horizontal_component(crs) {
        Crs::DerivedProjected(derived) => Ok(ConversionEnd::Planar(planar_axes(
            derived.coordinate_system.axes(),
        )?)),
        derived @ Crs::DerivedGeographic(_) => {
            Ok(ConversionEnd::Geographic(geographic_axes(derived)?))
        }
        Crs::Geographic(_)
        | Crs::Geodetic(_)
        | Crs::Projected(_)
        | Crs::Bound(_)
        | Crs::Compound(_)
        | Crs::Vertical(_)
        | Crs::Engineering(_)
        | Crs::DerivedGeodetic(_)
        | Crs::DerivedVertical(_)
        | Crs::Temporal(_)
        | Crs::Parametric(_)
        | Crs::DerivedEngineering(_)
        | Crs::DerivedTemporal(_)
        | Crs::DerivedParametric(_) => Ok(ConversionEnd::Planar(UNCHANGED_PLANAR_AXES)),
    }
}

struct ProjectionStepParts<'a> {
    conversion: &'a Conversion,
    method_code: i32,
    forward_target_crs: &'a Crs,
    forward_source: ConversionEnd,
    forward_target: ConversionEnd,
}

struct ConversionTargetDatum<'a> {
    datum: &'a GeodeticDatum,
    geographic: bool,
}

fn conversion_target_datum(crs: &Crs) -> Option<ConversionTargetDatum<'_>> {
    // conversion.cpp Conversion::_exportToPROJString appends the ellipsoid of the target CRS's extractGeodeticCRS to the step, and its prime meridian for a geographic CRS, except for a derived projected target
    let datum = |datum, geographic| Some(ConversionTargetDatum { datum, geographic });
    match horizontal_component(crs) {
        Crs::Geographic(geographic) => datum(&geographic.datum, true),
        Crs::Projected(projected) => datum(
            projected.base_crs.datum(),
            matches!(*projected.base_crs, GeodeticBaseCrs::Geographic(_)),
        ),
        Crs::DerivedGeographic(derived) => datum(derived.base_crs.datum(), true),
        Crs::Geodetic(geodetic) => datum(&geodetic.datum, false),
        Crs::DerivedGeodetic(derived) => datum(derived.base_crs.datum(), false),
        Crs::Bound(bound) => conversion_target_datum(&bound.source_crs),
        Crs::Compound(_)
        | Crs::Vertical(_)
        | Crs::Engineering(_)
        | Crs::DerivedProjected(_)
        | Crs::DerivedVertical(_)
        | Crs::Temporal(_)
        | Crs::Parametric(_)
        | Crs::DerivedEngineering(_)
        | Crs::DerivedTemporal(_)
        | Crs::DerivedParametric(_) => None,
    }
}

fn affine_3d_conversion(
    conversion: &Conversion,
    source: &Crs,
    target: &Crs,
    inverse: bool,
) -> Result<ExecutableStep, NotExecutable> {
    // InverseConversion::_exportToPROJString writes its forward conversion inverted, with the steps of the forward CRSs
    let (forward_source, forward_target) = if inverse {
        (target, source)
    } else {
        (source, target)
    };
    affine_3d(
        &conversion.parameter_values,
        conversion_source_end(forward_source)?,
        conversion_target_end(forward_target)?,
        inverse,
    )
}

const METHOD_POPULAR_VISUALISATION_PSEUDO_MERCATOR: u32 = 1024;
const METHOD_ORTHOGRAPHIC: u32 = 9840;

fn utm_central_meridian(zone_index: i64) -> f64 {
    // tmerc.cpp's utm setup, which differs from the zone's longitude in degrees by a few ulps
    (zone_index as f64 + 0.5) * std::f64::consts::PI / 30.0 - std::f64::consts::PI
}

fn conversion_projection(
    conversion: &Conversion,
    method: &MethodCode,
    ellipsoid: &Ellipsoid,
) -> Result<Option<EpsgMethodProjection>, NotExecutable> {
    // tmerc.cpp runs tmerc approx with the Evenden-Snyder series, which the pipeline runs from the conversion's PROJ string
    if conversion.method.approximate_transverse_mercator {
        return Ok(None);
    }
    let unsigned = |code: i32| {
        u32::try_from(code)
            .map_err(|_| NotExecutable::unported(format!("EPSG code {code} is negative")))
    };
    let projection = match projection_by_name(conversion) {
        Some(ProjectionByName::Mapped {
            method_code,
            parameters,
        }) => {
            let parameters = parameters
                .into_iter()
                .map(|(code, value)| Ok((unsigned(code)?, value)))
                .collect::<Result<Vec<_>, NotExecutable>>()?;
            epsg_method_projection(unsigned(method_code)?, &parameters, ellipsoid)
        }
        Some(ProjectionByName::OrthographicOnSphere { parameters }) => {
            let parameters = parameters
                .into_iter()
                .map(|(code, value)| Ok((unsigned(code)?, value)))
                .collect::<Result<Vec<_>, NotExecutable>>()?;
            epsg_method_projection(
                METHOD_ORTHOGRAPHIC,
                &parameters,
                &Ellipsoid::new(ellipsoid.a, 0.0),
            )
        }
        // conversion.cpp writes +proj=webmerc +ellps=WGS84
        Some(ProjectionByName::WebMercatorOnWgs84) => epsg_method_projection(
            METHOD_POPULAR_VISUALISATION_PSEUDO_MERCATOR,
            &si_parameters(&conversion.parameter_values),
            &Ellipsoid::WGS84,
        ),
        None => {
            let mut parameters = si_parameters(&conversion.parameter_values);
            // conversion.cpp writes a UTM conversion as +proj=utm +zone, which takes its central meridian from the zone
            if let Some(UtmZone { zone, .. }) = utm_zone(conversion) {
                for (code, value) in &mut parameters {
                    if matches!(*code, LONGITUDE_OF_NATURAL_ORIGIN | LONGITUDE_OF_ORIGIN) {
                        *value = utm_central_meridian(i64::from(zone) - 1);
                    }
                }
            }
            epsg_method_projection(method.unsigned_code()?, &parameters, ellipsoid)
        }
    };
    projection.map_err(NotExecutable::from_projection_error)
}

fn projected_component(crs: &Crs) -> Option<&ProjectedCrs> {
    // conversion.cpp takes the base of a BoundCRS horizontal component, as WKT1 TOWGS84 makes
    let horizontal = match horizontal_component(crs) {
        Crs::Bound(bound) => &*bound.source_crs,
        other => other,
    };
    match horizontal {
        Crs::Projected(projected) => Some(projected),
        _ => None,
    }
}

fn compile_conversion(
    method: MethodCode,
    conversion: &Conversion,
    source: &Crs,
    target: &Crs,
    position: GridPosition<'_>,
) -> Result<ExecutableStep, NotExecutable> {
    let parameter_values = &conversion.parameter_values;
    if let Some(step) = compile_generic(&method, parameter_values, source, target)? {
        return Ok(step);
    }
    match method.code {
        // singleoperation.cpp exportToPROJStringGeneric writes these vertical methods of a conversion, as a DerivedVerticalCRS derives, as it writes them for a transformation
        METHOD_VERTICAL_OFFSET => Ok(ExecutableStep::Vertical(vertical::vertical_offset(
            &method,
            parameter_values,
            source,
            target,
        )?)),
        METHOD_VERTICAL_OFFSET_AND_SLOPE => Ok(ExecutableStep::Vertical(
            vertical::vertical_offset_and_slope(
                &method,
                parameter_values,
                source,
                target,
                position,
            )?,
        )),
        METHOD_CHANGE_VERTICAL_UNIT_WITHOUT_FACTOR => Ok(ExecutableStep::Vertical(
            vertical::vertical_unit_change_from_crs(&method, source, target)?,
        )),
        code if CONVERSION_METHODS_WITHOUT_PROJ.contains(&code) => Err(
            NotExecutable::without_proj(format!("EPSG method {code} has no PROJ implementation")),
        ),
        _ => {
            let (forward_source, forward_target) = method.forward(source, target);
            let forward_source_end = conversion_source_end(forward_source)?;
            let forward_target_end = conversion_target_end(forward_target)?;
            let target_datum = conversion_target_datum(forward_target).ok_or_else(|| {
                NotExecutable::unported(format!(
                    "{} has no geodetic CRS for the projection",
                    forward_target.name()
                ))
            })?;
            let ellipsoid = Ellipsoid::from(target_datum.datum.ellipsoid());
            let projection = match conversion_projection(conversion, &method, &ellipsoid)? {
                Some(projection) => ProjectionMethod::Native(Box::new(projection)),
                // conversion.cpp writes the PROJ step of a method from_epsg_method does not run, which the pipeline runs by its PROJ name
                None => {
                    let parts = ProjectionStepParts {
                        conversion,
                        method_code: method.code,
                        forward_target_crs: forward_target,
                        forward_source: forward_source_end,
                        forward_target: forward_target_end,
                    };
                    let text = proj_string_steps::projection_pipeline_text(&parts, method.inverse)
                        .map_err(|error| match error {
                            Error::UnsupportedProjString(reason) => {
                                NotExecutable::without_proj(reason)
                            }
                            other => NotExecutable::unported(other.to_string()),
                        })?;
                    ProjectionMethod::ProjPipeline(proj_pipeline::ProjPipeline::compile(&text)?)
                }
            };
            Ok(ExecutableStep::Projection {
                forward_source: forward_source_end,
                forward_target: forward_target_end,
                projection,
                inverse: method.inverse,
            })
        }
    }
}

const METHOD_GEOGRAPHIC3D_TO_GRAVITY_RELATED_HEIGHT: i32 = 1136;
const METHOD_GEOGRAPHIC3D_TO_GEOGRAPHIC2D_GRAVITY_RELATED_HEIGHT: i32 = 1131;

fn compile_transformation(
    transformation: &Transformation,
    position: GridPosition<'_>,
) -> Result<Vec<ExecutableStep>, NotExecutable> {
    let parameter_values = &transformation.parameter_values;
    if let Some(step) = deformation::velocity_transformation(transformation, position)? {
        return Ok(vec![step]);
    }
    if let Some(inverse) = general_shift_direction(&transformation.method) {
        return general_shift_grid(inverse, transformation).map(|step| vec![step]);
    }
    if let Some(inverse) = affine_3d_inverse(&transformation.method) {
        // singleoperation.cpp writes no unit conversion or axis swap around the 3D Affine parametric transformation
        return affine_3d(
            parameter_values,
            ConversionEnd::Planar(UNCHANGED_PLANAR_AXES),
            ConversionEnd::Planar(UNCHANGED_PLANAR_AXES),
            inverse,
        )
        .map(|step| vec![step]);
    }
    let grids = file_names(parameter_values);
    let method = match transformation_method_code(transformation) {
        Ok(method) => method,
        Err(_) if !grids.is_empty() => return Err(missing_grid(&grids)),
        Err(error) => return Err(error),
    };
    let (source, target) = (&*transformation.source_crs, &*transformation.target_crs);
    if let Some(step) = compile_generic(&method, parameter_values, source, target)? {
        return Ok(vec![step]);
    }
    let method_name = transformation.method.name.as_str();
    let forward_method_name = method_name.strip_prefix(INVERSE_OF).unwrap_or(method_name);
    let step = match method.code {
        METHOD_CARTESIAN_GRID_OFFSETS => {
            cartesian_grid_offsets(&method, parameter_values, source, target)
        }
        METHOD_VERTICAL_OFFSET => {
            vertical::vertical_offset(&method, parameter_values, source, target)
                .map(ExecutableStep::Vertical)
        }
        METHOD_VERTICAL_OFFSET_AND_SLOPE => {
            vertical::vertical_offset_and_slope(&method, parameter_values, source, target, position)
                .map(ExecutableStep::Vertical)
        }
        METHOD_GEOGRAPHIC3D_TO_GRAVITY_RELATED_HEIGHT
        | METHOD_GEOGRAPHIC3D_TO_GEOGRAPHIC2D_GRAVITY_RELATED_HEIGHT => {
            vertical::constant_geoid_height(&method, parameter_values, source, target)
                .map(ExecutableStep::Vertical)
        }
        code if HORIZONTAL_GRID_METHODS.contains(&code) => horizontal_grid(&method, transformation),
        METHOD_CARTESIAN_GRID_OFFSETS_BY_TIN_INTERPOLATION_JSON
        | METHOD_GEOGRAPHIC2D_OFFSETS_BY_TIN_INTERPOLATION_JSON
        | METHOD_VERTICAL_OFFSET_BY_TIN_INTERPOLATION_JSON => {
            tin_shift_step(&method, parameter_values, source, target, position)
        }
        code if is_vertical_grid_method(code, forward_method_name) => vertical::vertical_grid(
            &method,
            forward_method_name,
            parameter_values,
            source,
            target,
            position,
        )
        .map(ExecutableStep::Vertical),
        _ if !grids.is_empty() => Err(missing_grid(&grids)),
        code => {
            return compile_geodetic_transformation(&method, parameter_values, source, target)
                .map_err(|error| NotExecutable {
                    reason: format!("EPSG method {code} ({method_name}): {}", error.reason),
                    ..error
                });
        }
    };
    step.map(|step| vec![step])
}

fn cartesian_grid_offsets(
    method: &MethodCode,
    parameter_values: &[OperationParameterValue],
    source: &Crs,
    target: &Crs,
) -> Result<ExecutableStep, NotExecutable> {
    // singleoperation.cpp converts the units and axes of a projected CRS, and of an engineering CRS with metre Cartesian axes
    let planar = |crs: &Crs| match crs {
        Crs::Projected(projected) => planar_axes(&projected.coordinate_system.axes),
        Crs::Engineering(engineering) => match &engineering.coordinate_system {
            CoordinateSystem::Cartesian(cartesian)
                if cartesian.axes[0]
                    .unit
                    .is_equivalent_to(&UnitOfMeasure::metre()) =>
            {
                planar_axes(&cartesian.axes)
            }
            _ => Err(NotExecutable::without_proj(format!(
                "singleoperation.cpp applies Cartesian grid offsets only to an engineering CRS with metre Cartesian axes, not {}",
                crs.name()
            ))),
        },
        _ => Err(NotExecutable::without_proj(format!(
            "singleoperation.cpp applies Cartesian grid offsets only to a projected or engineering CRS, not {}",
            crs.name()
        ))),
    };
    let metres = |code: i32| -> Result<f64, NotExecutable> {
        Ok(parameter_measure(parameter_values, code)?.si_value())
    };
    let sign = if method.inverse { -1.0 } else { 1.0 };
    Ok(ExecutableStep::CartesianGridOffsets {
        source: planar(source)?,
        target: planar(target)?,
        offsets: [
            sign * metres(PARAMETER_EASTING_OFFSET)?,
            sign * metres(PARAMETER_NORTHING_OFFSET)?,
        ],
    })
}

fn degree_geographic_axis_swap(crs: &Crs) -> Result<Option<PlanarAxes>, NotExecutable> {
    let Crs::Geographic(geographic) = crs else {
        return Ok(None);
    };
    let axes = &geographic.coordinate_system.axes;
    if !axes[0].unit.has_same_name(&UnitOfMeasure::degree()) {
        return Ok(None);
    }
    // GeodeticCRS::addAxisSwap converts neither the degrees nor the height
    Ok(Some(PlanarAxes {
        metres_per_unit: 1.0,
        metres_per_height_unit: None,
        ..planar_axes(axes)?
    }))
}

const UNCHANGED_PLANAR_AXES: PlanarAxes = PlanarAxes {
    indices: [0, 1],
    signs: [1.0, 1.0],
    metres_per_unit: 1.0,
    metres_per_height_unit: None,
};

fn vertical_tin_axes(position: GridPosition<'_>) -> Result<PlanarAxes, NotExecutable> {
    let GridPosition::ProjBased(proj_based) = position else {
        return Ok(UNCHANGED_PLANAR_AXES);
    };
    // coordinateoperationfactory.cpp MyPROJStringExportableHorizVerticalHorizPROJBased writes the vertical step between the inverse and the forward of the projected interpolation CRS's addUnitConvertAndAxisSwap, under pushOmitZUnitConversion
    match (
        proj_based.horizontal_crs,
        proj_based.interpolation_crs.as_deref(),
    ) {
        (VerticalHorizontalCrs::Interpolation, Some(Crs::Projected(projected))) => Ok(PlanarAxes {
            metres_per_height_unit: None,
            ..planar_axes(&projected.coordinate_system.axes)?
        }),
        _ => Err(NotExecutable::unported(format!(
            "{} runs a vertical TIN outside a projected interpolation CRS",
            proj_based.name
        ))),
    }
}

fn tin_shift_step(
    method: &MethodCode,
    parameter_values: &[OperationParameterValue],
    source: &Crs,
    target: &Crs,
    position: GridPosition<'_>,
) -> Result<ExecutableStep, NotExecutable> {
    let vertical_axes = match method.code {
        METHOD_VERTICAL_OFFSET_BY_TIN_INTERPOLATION_JSON => Some(vertical_tin_axes(position)?),
        _ => None,
    };
    // singleoperation.cpp writes tinshift between the unit conversions and axis swaps of two projected CRSs for method 1138, between the axis swaps of two degree geographic CRSs for method 1145, and alone between two vertical CRSs for method 1137
    let axes = |crs: &Crs| {
        let axes = match (method.code, crs) {
            (
                METHOD_CARTESIAN_GRID_OFFSETS_BY_TIN_INTERPOLATION_JSON,
                Crs::Projected(projected),
            ) => Some(planar_axes(&projected.coordinate_system.axes)?),
            (METHOD_GEOGRAPHIC2D_OFFSETS_BY_TIN_INTERPOLATION_JSON, _) => {
                degree_geographic_axis_swap(crs)?
            }
            (METHOD_VERTICAL_OFFSET_BY_TIN_INTERPOLATION_JSON, Crs::Vertical(_)) => vertical_axes,
            _ => None,
        };
        axes.ok_or_else(|| NotExecutable::without_proj(format!(
            "singleoperation.cpp applies EPSG method 1138 only to projected CRSs, 1145 only to geographic CRSs in degrees and 1137 only to vertical CRSs, not EPSG method {} to {}",
            method.code,
            crs.name()
        )))
    };
    let file_name = grid_files(parameter_values)
        .into_iter()
        .find(|(code, _)| *code == PARAMETER_TIN_OFFSET_FILE)
        .map(|(_, file_name)| file_name)
        .ok_or_else(|| {
            NotExecutable::without_proj(format!(
                "EPSG method {} names no TIN offset file",
                method.code
            ))
        })?;
    let registered = tin_shift(file_name).map_err(grid_not_executable)?;
    // singleoperation.cpp substitutePROJAlternativeGridNames inverts the operation for a file proj.db marks as reversed
    Ok(ExecutableStep::TinShift {
        source: axes(source)?,
        target: axes(target)?,
        tin: registered.tin,
        inverse: method.inverse != registered.file_applies_in_reverse,
    })
}

fn horizontal_grid(
    method: &MethodCode,
    transformation: &Transformation,
) -> Result<ExecutableStep, NotExecutable> {
    let (source, target) = (&*transformation.source_crs, &*transformation.target_crs);
    let (forward_source, forward_target) = method.forward(source, target);
    let geocentric_translation = method.code == METHOD_GEOCENTRIC_TRANSLATIONS_BY_GRID_IGN;
    // singleoperation.cpp writes xyzgridshift only between geographic CRSs
    let strictly_geographic = |crs: &Crs| {
        if geocentric_translation && !matches!(crs, Crs::Geographic(_)) {
            return Err(NotExecutable::without_proj(format!(
                "singleoperation.cpp applies a geocentric translation grid only to a geographic CRS, not {}",
                crs.name()
            )));
        }
        geographic_axes(crs)
    };
    let source_axes = strictly_geographic(source)?;
    let target_axes = strictly_geographic(target)?;
    let (forward_source_axes, forward_target_axes) = if method.inverse {
        (&target_axes, &source_axes)
    } else {
        (&source_axes, &target_axes)
    };
    let interpolation_crs: Option<InterpolationCrs> = match &transformation.interpolation_crs {
        Some(interpolation) if geocentric_translation => Some(
            interpolation_crs_side(interpolation, forward_source, forward_target)
                .map_err(|error| NotExecutable::without_proj(error.to_string()))?,
        ),
        _ => None,
    };
    let horizontal_grid_files = grid_files(&transformation.parameter_values)
        .into_iter()
        .map(|(parameter_code, file_name)| {
            let parameter_code = u32::try_from(parameter_code).map_err(|_| {
                NotExecutable::unported(format!(
                    "file parameter {file_name} has the negative EPSG code {parameter_code}"
                ))
            })?;
            Ok((parameter_code, file_name))
        })
        .collect::<Result<Vec<_>, NotExecutable>>()?;
    let grid_transformation = grid_transformation_from_epsg_method(
        method.unsigned_code()?,
        &horizontal_grid_files,
        &forward_source_axes.ellipsoid,
        &forward_target_axes.ellipsoid,
        interpolation_crs,
    )
    .map_err(grid_not_executable)?;
    // singleoperation.cpp wraps the grid steps in addAngularUnitConvertAndAxisSwap, and xyzgridshift in push and pop v_3
    Ok(ExecutableStep::GeographicDatumShift {
        source: source_axes,
        target: target_axes,
        transformation: grid_transformation,
        inverse: method.inverse,
        keep_input_height: true,
    })
}

fn general_shift_direction(method: &OperationMethod) -> Option<bool> {
    // singleoperation.cpp _getHorizontalShiftGTIFFFilename compares the names ignoring case
    let name = method.name.to_ascii_lowercase();
    let forward = GENERAL_SHIFT_GTIFF.to_ascii_lowercase();
    if name == forward {
        return Some(false);
    }
    (name == format!("inverse of {forward}")).then_some(true)
}

struct GeneralShiftFile<'a> {
    file_name: &'a str,
    has_height_difference_file: bool,
}

fn general_shift_file(transformation: &Transformation) -> Option<GeneralShiftFile<'_>> {
    // singleoperation.cpp Transformation::_exportToPROJString for GENERAL_SHIFT_GTIFF: a gridshift step
    let file_of = |matches: &dyn Fn(&OperationParameterValue) -> bool| {
        transformation
            .parameter_values
            .iter()
            .filter(|parameter_value| matches(parameter_value))
            .find_map(|parameter_value| match &parameter_value.value {
                ParameterValue::Filename(file_name) => Some(file_name.as_str()),
                ParameterValue::Measure(_)
                | ParameterValue::Integer(_)
                | ParameterValue::Text(_) => None,
            })
    };
    let height_difference_file = file_of(&|parameter_value| {
        parameter_value.parameter.name == LATITUDE_LONGITUDE_ELLIPSOIDAL_HEIGHT_DIFFERENCE_FILE
    });
    let file_name = file_of(&|parameter_value| {
        parameter_value.parameter.epsg_code() == PARAMETER_LATITUDE_LONGITUDE_DIFFERENCE_FILE
    })
    .or(height_difference_file)?;
    Some(GeneralShiftFile {
        file_name,
        has_height_difference_file: height_difference_file.is_some(),
    })
}

fn general_shift_grid(
    inverse: bool,
    transformation: &Transformation,
) -> Result<ExecutableStep, NotExecutable> {
    let GeneralShiftFile {
        file_name,
        has_height_difference_file,
    } = general_shift_file(transformation).ok_or_else(|| {
        NotExecutable::without_proj(format!("{} names no grid file", transformation.method.name))
    })?;
    let source_axes = geographic_axes(&transformation.source_crs)?;
    let target_axes = geographic_axes(&transformation.target_crs)?;
    let forward_source_axes = if inverse { &target_axes } else { &source_axes };
    // singleoperation.cpp adds no_z_transform for a 2D source CRS with the ellipsoidal height difference file
    let height_offset =
        if forward_source_axes.metres_per_height_unit.is_none() && has_height_difference_file {
            HeightOffset::Skipped
        } else {
            HeightOffset::Applied
        };
    let grid_transformation =
        general_shift_grid_transformation(file_name, height_offset).map_err(grid_not_executable)?;
    Ok(ExecutableStep::GeographicDatumShift {
        source: source_axes,
        target: target_axes,
        transformation: grid_transformation,
        inverse,
        keep_input_height: false,
    })
}

// singleoperation.cpp exportToPROJStringGeneric reads the Helmert parameters through parameterValueNumeric, which gives 0 for a missing one
const HELMERT_PARAMETER_CODES: [u32; 15] = [
    8605, 8606, 8607, 8608, 8609, 8610, 8611, 1040, 1041, 1042, 1043, 1044, 1045, 1046, 1047,
];

fn writes_height_push_and_pop(method_code: i32, source: &Crs, target: &Crs) -> bool {
    // singleoperation.cpp exportToPROJStringGeneric's addPushPopV3, where a BoundCRS is neither a GeographicCRS nor a CompoundCRS
    let geographic_axis_count = |crs: &Crs| match crs {
        Crs::Geographic(geographic) => Some(geographic.coordinate_system.axes.len()),
        Crs::DerivedGeographic(derived) => Some(derived.coordinate_system.axes.len()),
        _ => None,
    };
    let is_compound = |crs: &Crs| matches!(crs, Crs::Compound(_));
    match method_code {
        METHOD_MOLODENSKY_BADEKAS_COORDINATE_FRAME_GEOGRAPHIC_2D
        | METHOD_MOLODENSKY_BADEKAS_POSITION_VECTOR_GEOGRAPHIC_2D => true,
        METHOD_MOLODENSKY_BADEKAS_COORDINATE_FRAME_GEOCENTRIC
        | METHOD_MOLODENSKY_BADEKAS_POSITION_VECTOR_GEOCENTRIC
        | METHOD_MOLODENSKY_BADEKAS_COORDINATE_FRAME_GEOGRAPHIC_3D
        | METHOD_MOLODENSKY_BADEKAS_POSITION_VECTOR_GEOGRAPHIC_3D => false,
        _ => {
            let ends = [(source, target), (target, source)];
            let geographic_3d_and_compound = ends
                .iter()
                .any(|(crs, other)| geographic_axis_count(crs) == Some(3) && is_compound(other));
            let has_2d_or_compound_end = ends
                .iter()
                .any(|(crs, _)| geographic_axis_count(crs) == Some(2) || is_compound(crs));
            has_2d_or_compound_end && !geographic_3d_and_compound
        }
    }
}

fn compile_geodetic_transformation(
    method: &MethodCode,
    parameter_values: &[OperationParameterValue],
    source: &Crs,
    target: &Crs,
) -> Result<Vec<ExecutableStep>, NotExecutable> {
    let mut parameters = si_parameters(parameter_values);
    for code in HELMERT_PARAMETER_CODES {
        if !parameters.iter().any(|(existing, _)| *existing == code) {
            parameters.push((code, 0.0));
        }
    }
    let unported = |error: Error| NotExecutable::unported(error.to_string());
    let geographic_pair = match method.code {
        METHOD_LONGITUDE_ROTATION
        | METHOD_GEOGRAPHIC_2D_OFFSETS
        | METHOD_GEOGRAPHIC_3D_OFFSETS
        | METHOD_GEOGRAPHIC_2D_WITH_HEIGHT_OFFSETS => {
            Some((geographic_axes(source)?, geographic_axes(target)?))
        }
        _ => match (crs_coordinates(source)?, crs_coordinates(target)?) {
            (CrsCoordinates::Geographic(source_axes), CrsCoordinates::Geographic(target_axes)) => {
                Some((source_axes, target_axes))
            }
            _ => None,
        },
    };
    if let Some((source_axes, target_axes)) = geographic_pair {
        // singleoperation.cpp exports these with unit conversion and axis swap only, so the prime meridian stays
        let geographic_method = matches!(
            method.code,
            METHOD_LONGITUDE_ROTATION
                | METHOD_GEOGRAPHIC_2D_OFFSETS
                | METHOD_GEOGRAPHIC_3D_OFFSETS
                | METHOD_GEOGRAPHIC_2D_WITH_HEIGHT_OFFSETS
        );
        // geogoffset adds its height offset to whatever height a 2D CRS passes through
        let adds_height_offset = matches!(
            method.code,
            METHOD_GEOGRAPHIC_3D_OFFSETS | METHOD_GEOGRAPHIC_2D_WITH_HEIGHT_OFFSETS
        );
        if geographic_method {
            let (forward_source_ellipsoid, forward_target_ellipsoid) = if method.inverse {
                (&target_axes.ellipsoid, &source_axes.ellipsoid)
            } else {
                (&source_axes.ellipsoid, &target_axes.ellipsoid)
            };
            let transformation = transformation_from_epsg_method(
                method.unsigned_code()?,
                &parameters,
                forward_source_ellipsoid,
                forward_target_ellipsoid,
            )
            .map_err(unported)?;
            return Ok(vec![ExecutableStep::GeographicDatumShift {
                source: source_axes,
                target: target_axes,
                transformation,
                inverse: method.inverse,
                keep_input_height: !adds_height_offset
                    && (source_axes.metres_per_height_unit.is_none()
                        || target_axes.metres_per_height_unit.is_none()),
            }]);
        }
        let keep_input_height = writes_height_push_and_pop(method.code, source, target);
        let helmert =
            geocentric_transformation_from_epsg_method(method.unsigned_code()?, &parameters)
                .map_err(unported)?;
        let cart = |axes: &GeographicAxes| {
            GeocentricConversion::new(&axes.ellipsoid)
                .map_err(|error| NotExecutable::unported(error.to_string()))
        };
        // singleoperation.cpp setupPROJGeodeticSourceCRS and setupPROJGeodeticTargetCRS around the helmert step
        let mut steps = vec![ExecutableStep::GeodeticFromNative(source_axes)];
        if keep_input_height {
            steps.push(ExecutableStep::PushHeight);
        }
        steps.push(ExecutableStep::Cart {
            ellipsoid: source_axes.ellipsoid,
            conversion: cart(&source_axes)?,
        });
        steps.push(ExecutableStep::Helmert {
            helmert: Box::new(helmert),
            inverse: method.inverse,
        });
        steps.push(ExecutableStep::InverseCart {
            ellipsoid: target_axes.ellipsoid,
            conversion: cart(&target_axes)?,
        });
        if keep_input_height {
            steps.push(ExecutableStep::PopHeight);
        }
        steps.push(ExecutableStep::GeodeticToNative(target_axes));
        return Ok(steps);
    }
    let helmert = geocentric_transformation_from_epsg_method(method.unsigned_code()?, &parameters)
        .map_err(unported)?;
    let source = GeodeticEnd::new(source)?;
    let target = GeodeticEnd::new(target)?;
    // singleoperation.cpp pushes and pops the height around a Helmert step that touches a 2D CRS
    let keep_input_height = source.is_geographic_2d() || target.is_geographic_2d();
    Ok(vec![ExecutableStep::GeocentricHelmert {
        source,
        target,
        helmert: Box::new(helmert),
        inverse: method.inverse,
        keep_input_height,
    }])
}

pub(crate) fn pipeline_key(operation: &CoordinateOperation) -> Option<String> {
    // stands in for proj's exportToPROJString when removeDuplicateOps compares operations
    let step_keys = operations_step_keys(&flattened_steps(operation))?;
    Some(steps_key(step_keys))
}

type AxisKey = (GeographicAxisOrder, f64, Option<f64>);

const LONGITUDE_LATITUDE_RADIANS: AxisKey = (LONGITUDE_LATITUDE, 1.0, None);

enum StepKey {
    Unchanged {
        source: AxisKey,
        target: AxisKey,
    },
    VerticalUnitChange {
        factor: f64,
    },
    Written(String),
    // io.cpp PROJStringFormatter::toString removes this affine step beside its inverse
    Affine {
        step: PipelineStep,
        written: String,
    },
    GeographicGeocentric {
        written: String,
        ellipsoid: Ellipsoid,
        to_geocentric: bool,
    },
}

#[derive(Clone, Copy)]
enum AxisAndUnitConversion {
    Geographic { source: AxisKey, target: AxisKey },
    VerticalUnit { factor: f64 },
}

fn steps_key(step_keys: Vec<StepKey>) -> String {
    // io.cpp PROJStringFormatter::toString merges or removes the axis swaps and unit conversions of adjacent unchanged steps and Change of Vertical Unit steps
    let mut key = String::new();
    let mut conversions: Vec<AxisAndUnitConversion> = Vec::new();
    let mut inverse_cart_to_cancel: Option<(usize, Ellipsoid)> = None;
    let mut previous_affine: Option<(usize, PipelineStep)> = None;
    for step_key in step_keys {
        let written = match step_key {
            StepKey::Unchanged { source, target } => {
                conversions.push(AxisAndUnitConversion::Geographic { source, target });
                continue;
            }
            StepKey::VerticalUnitChange { factor } => {
                let conversion = AxisAndUnitConversion::VerticalUnit { factor };
                // io.cpp removes a cart step beside its inverse only once every step between them is removed
                if !proj_string_steps::axis_and_unit_conversions_key(&[conversion]).is_empty() {
                    inverse_cart_to_cancel = None;
                }
                conversions.push(conversion);
                continue;
            }
            StepKey::Written(written) => {
                inverse_cart_to_cancel = None;
                written
            }
            StepKey::Affine { step, written } => {
                let between = proj_string_steps::axis_and_unit_conversions_key(&std::mem::take(
                    &mut conversions,
                ));
                let cancelled = previous_affine
                    .take()
                    .filter(|(_, previous)| between.is_empty() && is_inverse_step(previous, &step));
                if let Some((length_before_previous, _)) = cancelled {
                    key.truncate(length_before_previous);
                    continue;
                }
                inverse_cart_to_cancel = None;
                key.push_str(&between);
                previous_affine = Some((key.len(), step));
                key.push_str(&written);
                continue;
            }
            StepKey::GeographicGeocentric {
                written,
                ellipsoid,
                to_geocentric: false,
            } => {
                key.push_str(&proj_string_steps::axis_and_unit_conversions_key(
                    &std::mem::take(&mut conversions),
                ));
                inverse_cart_to_cancel = Some((key.len(), ellipsoid));
                written
            }
            StepKey::GeographicGeocentric {
                written,
                ellipsoid,
                to_geocentric: true,
            } => {
                // io.cpp cancels an inverse cart step and a later cart step when only unit conversions and axis swaps lie between them
                let cancelled = inverse_cart_to_cancel
                    .take()
                    .filter(|(_, inverse_ellipsoid)| {
                        proj_cart_pair_cancels(inverse_ellipsoid, &ellipsoid)
                    });
                if let Some((length_before_inverse_cart, _)) = cancelled {
                    key.truncate(length_before_inverse_cart);
                    conversions.clear();
                    continue;
                }
                written
            }
        };
        previous_affine = None;
        key.push_str(&proj_string_steps::axis_and_unit_conversions_key(
            &std::mem::take(&mut conversions),
        ));
        key.push_str(&written);
    }
    key.push_str(&proj_string_steps::axis_and_unit_conversions_key(
        &conversions,
    ));
    key
}

fn operations_step_keys(operations: &[&CoordinateOperation]) -> Option<Vec<StepKey>> {
    let mut step_keys = Vec::new();
    for operation in operations {
        step_keys.extend(operation_step_keys(operation)?);
    }
    Some(step_keys)
}

fn unchanged_coordinates_key(
    code: Option<i32>,
    parameter_values: &[OperationParameterValue],
    source: &Crs,
    target: &Crs,
) -> Option<StepKey> {
    // proj's PROJStringFormatter reduces these steps to the axis swaps and unit conversions of their two CRSs
    let all_zero = si_parameters(parameter_values)
        .iter()
        .all(|(_, value)| *value == 0.0);
    if !all_zero {
        return None;
    }
    let source_axes = geographic_axes(source).ok()?;
    let target_axes = geographic_axes(target).ok()?;
    let unchanged = match code? {
        // singleoperation.cpp writes no geogoffset step for zero offsets
        METHOD_GEOGRAPHIC_2D_OFFSETS
        | METHOD_GEOGRAPHIC_3D_OFFSETS
        | METHOD_GEOGRAPHIC_2D_WITH_HEIGHT_OFFSETS => true,
        // conversion.cpp writes an axis order reversal as one axisswap step
        METHOD_AXIS_ORDER_REVERSAL_2D | METHOD_AXIS_ORDER_REVERSAL_3D => true,
        // io.cpp drops a zero helmert step, then a cart step next to its inverse on the same ellipsoid, or on GRS80 and WGS84
        METHOD_GEOCENTRIC_TRANSLATION_GEOCENTRIC
        | METHOD_GEOCENTRIC_TRANSLATION_GEOGRAPHIC_2D
        | METHOD_GEOCENTRIC_TRANSLATION_GEOGRAPHIC_3D => {
            let ellipsoids = [source_axes.ellipsoid, target_axes.ellipsoid];
            let grs80_and_wgs84 = ellipsoids == [Ellipsoid::GRS80, Ellipsoid::WGS84]
                || ellipsoids == [Ellipsoid::WGS84, Ellipsoid::GRS80];
            source_axes.prime_meridian == target_axes.prime_meridian
                && (source_axes.ellipsoid == target_axes.ellipsoid
                    || (grs80_and_wgs84 && source_axes.prime_meridian == 0.0))
        }
        _ => false,
    };
    unchanged.then(|| StepKey::Unchanged {
        source: axis_key(&source_axes),
        target: axis_key(&target_axes),
    })
}

fn axis_key(axes: &GeographicAxes) -> AxisKey {
    (
        axes.axis_order,
        axes.radians_per_unit,
        axes.metres_per_height_unit,
    )
}

fn without_height_unit(axis_key: AxisKey) -> AxisKey {
    let (axis_order, radians_per_unit, _) = axis_key;
    (axis_order, radians_per_unit, None)
}

struct GeoidModelGrid<'a> {
    file_name: &'a str,
    inverted: bool,
    geographic_crs: &'a Crs,
    depth: bool,
}

enum VerticalGridFile<'a> {
    GeoidModel(GeoidModelGrid<'a>),
    Vertcon {
        file_name: &'a str,
        inverse: bool,
    },
    VerticalOffset {
        file_name: &'a str,
        inverse: bool,
        multiplier: f64,
    },
}

fn vertical_grid_file(operation: &CoordinateOperation) -> Option<VerticalGridFile<'_>> {
    let CoordinateOperation::Transformation(transformation) = operation else {
        return None;
    };
    let method = transformation_method_code(transformation).ok()?;
    let method_name = transformation.method.name.as_str();
    let forward_method_name = method_name.strip_prefix(INVERSE_OF).unwrap_or(method_name);
    let (grid_method, file_name) = vertical_method_and_grid_file(
        method.code,
        forward_method_name,
        &grid_files(&transformation.parameter_values),
    )
    .ok()?;
    let inverse = method.inverse;
    let grid_file = match grid_method {
        VerticalGridMethod::Vertcon => VerticalGridFile::Vertcon { file_name, inverse },
        VerticalGridMethod::VerticalOffset { multiplier } => VerticalGridFile::VerticalOffset {
            file_name,
            inverse,
            multiplier,
        },
        VerticalGridMethod::GeoidModel => {
            let (forward_source, forward_target) =
                method.forward(&transformation.source_crs, &transformation.target_crs);
            let target_vertical = forward_target.extract_vertical_crs()?;
            VerticalGridFile::GeoidModel(GeoidModelGrid {
                file_name,
                // singleoperation.cpp inverts a geoid model's vgridshift against EPSG's direction
                inverted: !inverse,
                geographic_crs: forward_source,
                depth: target_vertical.coordinate_system().axes[0].direction == AxisDirection::Down,
            })
        }
    };
    Some(grid_file)
}

fn vgridshift_step_key(grid_file: &VerticalGridFile<'_>) -> StepKey {
    // coordinateoperationfactory.cpp removeDuplicateOps exports with no database context, which keeps the operation's grid file name and the inverse_direction files
    let (file_name, multiplier, inverted, depth) = match grid_file {
        VerticalGridFile::GeoidModel(grid) => (grid.file_name, 1.0, grid.inverted, grid.depth),
        // singleoperation.cpp reads VERTCON's millimetres from a file other than a GeoTIFF
        VerticalGridFile::Vertcon { file_name, inverse } => {
            let multiplier = if file_name.contains(".tif") {
                1.0
            } else {
                0.001
            };
            (*file_name, multiplier, *inverse, false)
        }
        VerticalGridFile::VerticalOffset {
            file_name,
            inverse,
            multiplier,
        } => (*file_name, *multiplier, *inverse, false),
    };
    let vgridshift = format!(
        "+proj=vgridshift +grids={file_name} +multiplier={}",
        crate::iso19111::proj_string_number(multiplier)
    );
    // singleoperation.cpp writes an axisswap order=1,2,-3 before the vgridshift for a depth target, and the inversion reverses the two
    let depth_axis_swap = "+proj=axisswap +order=1,2,-3";
    let text = match (inverted, depth) {
        (false, false) => vgridshift,
        (true, false) => format!("+inv {vgridshift}"),
        (false, true) => format!("{depth_axis_swap} +step {vgridshift}"),
        (true, true) => format!("+inv {vgridshift} +step {depth_axis_swap}"),
    };
    StepKey::Written(format!("{text};"))
}

fn geographic_helmert_step_keys(transformation: &Transformation) -> Option<Vec<StepKey>> {
    // singleoperation.cpp writes a Helmert step between geographic CRSs inside the unitconvert and axisswap steps of both CRSs, which io.cpp then merges with the steps beside it
    let method = &transformation.method;
    let parameter_values = &transformation.parameter_values;
    let code = method_code(method).ok().map(|found| found.code);
    let (source_crs, target_crs) = (&*transformation.source_crs, &*transformation.target_crs);
    if !file_names(parameter_values).is_empty()
        || unchanged_coordinates_key(code, parameter_values, source_crs, target_crs).is_some()
    {
        return None;
    }
    let steps = compile_transformation(transformation, GridPosition::StepCrs).ok()?;
    let [
        ExecutableStep::GeodeticFromNative(source),
        between @ ..,
        ExecutableStep::GeodeticToNative(target),
    ] = steps.as_slice()
    else {
        return None;
    };
    let keeps_height = matches!(between.first(), Some(ExecutableStep::PushHeight));
    Some(vec![
        StepKey::Unchanged {
            source: axis_key(source),
            target: LONGITUDE_LATITUDE_RADIANS,
        },
        StepKey::Written(format!(
            "{:?}|{:?}|{:?}|{:?}|{}|{:?}|{}|{keeps_height};",
            method.identifiers,
            method.name,
            si_parameters(parameter_values),
            source.ellipsoid,
            source.prime_meridian,
            target.ellipsoid,
            target.prime_meridian,
        )),
        StepKey::Unchanged {
            source: LONGITUDE_LATITUDE_RADIANS,
            target: axis_key(target),
        },
    ])
}

fn operation_step_keys(operation: &CoordinateOperation) -> Option<Vec<StepKey>> {
    let (method, parameter_values) = match operation {
        CoordinateOperation::Conversion { conversion, .. } => {
            (&conversion.method, &conversion.parameter_values)
        }
        CoordinateOperation::Transformation(transformation) => {
            (&transformation.method, &transformation.parameter_values)
        }
        CoordinateOperation::PointMotion(point_motion) => {
            (&point_motion.method, &point_motion.parameter_values)
        }
        CoordinateOperation::Concatenated(_) => return None,
        CoordinateOperation::ProjBased(proj_based) => return proj_based_step_keys(proj_based),
        CoordinateOperation::ProjString(operation) => {
            return Some(vec![StepKey::Written(format!(
                "PROJ string {};",
                operation.proj_string
            ))]);
        }
    };
    match &vertical_grid_file(operation) {
        Some(grid_file @ VerticalGridFile::GeoidModel(grid)) => {
            // singleoperation.cpp converts the geoid model's geographic CRS around the vgridshift under pushOmitZUnitConversion
            let axes = without_height_unit(axis_key(&geographic_axes(grid.geographic_crs).ok()?));
            return Some(vec![
                StepKey::Unchanged {
                    source: axes,
                    target: LONGITUDE_LATITUDE_RADIANS,
                },
                vgridshift_step_key(grid_file),
                StepKey::Unchanged {
                    source: LONGITUDE_LATITUDE_RADIANS,
                    target: axes,
                },
            ]);
        }
        Some(grid_file) => return Some(vec![vgridshift_step_key(grid_file)]),
        None => {}
    }
    if let CoordinateOperation::Transformation(transformation) = operation
        && let Some(step_keys) = geographic_helmert_step_keys(transformation)
    {
        return Some(step_keys);
    }
    if let Some(step_keys) = geographic_geocentric_step_keys(operation, method) {
        return Some(step_keys);
    }
    single_operation_key(operation, method, parameter_values).map(|step_key| vec![step_key])
}

fn single_operation_key(
    operation: &CoordinateOperation,
    method: &OperationMethod,
    parameter_values: &[OperationParameterValue],
) -> Option<StepKey> {
    let found = method_code(method).ok();
    let code = found.as_ref().map(|found| found.code);
    let writes_affine_step = matches!(
        code,
        Some(
            METHOD_AFFINE_PARAMETRIC
                | METHOD_SIMILARITY
                | METHOD_SEISMIC_BIN_GRID_I_EQUALS_J_PLUS_90
                | METHOD_SEISMIC_BIN_GRID_I_EQUALS_J_MINUS_90
        )
    ) || affine_3d_inverse(method).is_some();
    let matched_by_code_or_exact_name = writes_affine_step
        || matches!(
            code,
            Some(METHOD_CHANGE_VERTICAL_UNIT | METHOD_HEIGHT_DEPTH_REVERSAL)
        );
    let method_is_inverse = affine_3d_inverse(method)
        .unwrap_or_else(|| found.as_ref().is_some_and(|found| found.inverse));
    let parsed_inverse_method = method_is_inverse
        && matches!(operation, CoordinateOperation::Transformation(transformation) if !transformation.is_inverse_transformation);
    if parsed_inverse_method && matched_by_code_or_exact_name {
        // singleoperation.cpp matches these methods by getEPSGCode or by the exact name, which an "Inverse of" method lacks, so removeDuplicateOps catches the export's Unimplemented and keeps the operation
        return None;
    }
    if writes_affine_step {
        // singleoperation.cpp writes the affine step from the parameters alone, whatever the method
        let written = proj_string_text(operation).ok()?;
        let steps = parse_pipeline(&written).ok()?;
        let written = format!("{written};");
        return Some(match <[PipelineStep; 1]>::try_from(steps) {
            Ok([step]) => StepKey::Affine { step, written },
            Err(_) => StepKey::Written(written),
        });
    }
    if let Some(MethodCode {
        code: METHOD_CHANGE_VERTICAL_UNIT,
        inverse,
    }) = found
    {
        // singleoperation.cpp exportToPROJStringChangeVerticalUnit writes the step from the factor alone, whatever the CRSs, and nothing for a factor of one
        let factor = parameter_measure(parameter_values, PARAMETER_UNIT_CONVERSION_SCALAR)
            .ok()?
            .si_value();
        return Some(StepKey::VerticalUnitChange {
            factor: if inverse { 1.0 / factor } else { factor },
        });
    }
    if code == Some(METHOD_HEIGHT_DEPTH_REVERSAL) {
        // singleoperation.cpp exportToPROJStringGeneric writes this step whatever the CRSs
        return Some(StepKey::Written(format!(
            "{:?}|{:?}|{:?};",
            method.identifiers,
            method.name,
            si_parameters(parameter_values),
        )));
    }
    if let Some(key) = unchanged_coordinates_key(
        code,
        parameter_values,
        operation.source_crs(),
        operation.target_crs(),
    ) {
        return Some(key);
    }
    let source = crs_key(operation.source_crs())?;
    let target = crs_key(operation.target_crs())?;
    let written = format!(
        "{:?}|{:?}|{:?}|{:?}|{source}|{target};",
        method.identifiers,
        method.name,
        si_parameters(parameter_values),
        file_names(parameter_values),
    );
    Some(StepKey::Written(written))
}

fn geographic_geocentric_step_keys(
    operation: &CoordinateOperation,
    method: &OperationMethod,
) -> Option<Vec<StepKey>> {
    // conversion.cpp writes a geographic/geocentric conversion as a cart step inside the unitconvert and axisswap steps of the geographic CRS, which io.cpp merges with the steps beside it
    let code = method_code(method).ok().map(|found| found.code);
    if code != Some(METHOD_GEOGRAPHIC_GEOCENTRIC) {
        return None;
    }
    let cart = |axes: &GeographicAxes, metres_per_unit: f64, to_geocentric: bool| {
        StepKey::GeographicGeocentric {
            written: format!(
                "{:?}|{:?}|{:?}|{}|{metres_per_unit}|{to_geocentric};",
                method.identifiers, method.name, axes.ellipsoid, axes.prime_meridian,
            ),
            ellipsoid: axes.ellipsoid,
            to_geocentric,
        }
    };
    match (
        crs_coordinates(operation.source_crs()).ok()?,
        crs_coordinates(operation.target_crs()).ok()?,
    ) {
        (CrsCoordinates::Geographic(axes), CrsCoordinates::Geocentric { metres_per_unit }) => {
            Some(vec![
                StepKey::Unchanged {
                    source: axis_key(&axes),
                    target: LONGITUDE_LATITUDE_RADIANS,
                },
                cart(&axes, metres_per_unit, true),
            ])
        }
        (CrsCoordinates::Geocentric { metres_per_unit }, CrsCoordinates::Geographic(axes)) => {
            Some(vec![
                cart(&axes, metres_per_unit, false),
                StepKey::Unchanged {
                    source: LONGITUDE_LATITUDE_RADIANS,
                    target: axis_key(&axes),
                },
            ])
        }
        _ => None,
    }
}

fn proj_based_step_keys(proj_based: &ProjBasedOperation) -> Option<Vec<StepKey>> {
    let run_order = proj_based_with_run_order_steps(proj_based).ok()?;
    let proj_based = &*run_order;
    match (proj_based.horizontal_crs, proj_based.steps.as_slice()) {
        // coordinateoperationfactory.cpp MyPROJStringExportableHorizNullVertical writes the horizontal operation alone
        (_, [horizontal]) => operations_step_keys(&flattened_steps(horizontal)),
        (VerticalHorizontalCrs::Target, [first, second]) => {
            horizontal_vertical_step_keys(proj_based, first, second)
        }
        (
            VerticalHorizontalCrs::Interpolation,
            [to_interpolation, vertical, from_interpolation],
        ) => horizontal_vertical_horizontal_step_keys(
            proj_based,
            to_interpolation,
            vertical,
            from_interpolation,
        ),
        _ => None,
    }
}

fn vertical_step_keys(vertical: &CoordinateOperation) -> Option<Vec<StepKey>> {
    // singleoperation.cpp writes a geoid model's vgridshift without its geographic CRS's axis swaps and unit conversions under pushOmitHorizontalConversionInVertTransformation
    let mut step_keys = Vec::new();
    for operation in flattened_steps(vertical) {
        match vertical_grid_file(operation) {
            Some(grid_file) => step_keys.push(vgridshift_step_key(&grid_file)),
            None => step_keys.extend(operation_step_keys(operation)?),
        }
    }
    Some(step_keys)
}

fn horizontal_step_keys_without_height_unit(
    horizontal: &CoordinateOperation,
) -> Option<Vec<StepKey>> {
    // crs.cpp GeodeticCRS::addAngularUnitConvertAndAxisSwap writes no z_in or z_out under pushOmitZUnitConversion
    let step_keys = operations_step_keys(&flattened_steps(horizontal))?;
    let without_height = step_keys
        .into_iter()
        .map(|step_key| match step_key {
            StepKey::Unchanged { source, target } => StepKey::Unchanged {
                source: without_height_unit(source),
                target: without_height_unit(target),
            },
            step_key => step_key,
        })
        .collect();
    Some(without_height)
}

fn horizontal_vertical_horizontal_step_keys(
    proj_based: &ProjBasedOperation,
    to_interpolation: &CoordinateOperation,
    vertical: &CoordinateOperation,
    from_interpolation: &CoordinateOperation,
) -> Option<Vec<StepKey>> {
    // coordinateoperationfactory.cpp MyPROJStringExportableHorizVerticalHorizPROJBased::_exportToPROJString
    let interpolation = proj_based.interpolation_crs.as_deref()?;
    let (into_interpolation, out_of_interpolation) = match interpolation {
        Crs::Geographic(_) => {
            let axes = without_height_unit(axis_key(&geographic_axes(interpolation).ok()?));
            (
                StepKey::Unchanged {
                    source: axes,
                    target: LONGITUDE_LATITUDE_RADIANS,
                },
                StepKey::Unchanged {
                    source: LONGITUDE_LATITUDE_RADIANS,
                    target: axes,
                },
            )
        }
        Crs::Projected(_) => {
            let axes = crs_key(interpolation)?;
            (
                StepKey::Written(format!("into {axes};")),
                StepKey::Written(format!("out of {axes};")),
            )
        }
        _ => return None,
    };
    let mut step_keys = Vec::new();
    if proj_based.restores_horizontal {
        step_keys.push(StepKey::Written("push v_1 v_2;".to_string()));
    }
    step_keys.extend(horizontal_step_keys_without_height_unit(to_interpolation)?);
    step_keys.push(into_interpolation);
    step_keys.extend(vertical_step_keys(vertical)?);
    step_keys.push(out_of_interpolation);
    step_keys.extend(horizontal_step_keys_without_height_unit(
        from_interpolation,
    )?);
    if proj_based.restores_horizontal {
        step_keys.push(StepKey::Written("pop v_1 v_2;".to_string()));
    }
    Some(step_keys)
}

fn horizontal_vertical_step_keys(
    proj_based: &ProjBasedOperation,
    first: &CoordinateOperation,
    second: &CoordinateOperation,
) -> Option<Vec<StepKey>> {
    // coordinateoperationfactory.cpp MyPROJStringExportableHorizVertical::_exportToPROJString, which PROJBasedOperation::inverse writes backwards from a geographic source
    let (geographic, inverted) = match (&*proj_based.source_crs, &*proj_based.target_crs) {
        (_, target @ Crs::Geographic(_)) => (target, false),
        (source @ Crs::Geographic(_), _) => (source, true),
        _ => return None,
    };
    let axes = axis_key(&geographic_axes(geographic).ok()?);
    // GeodeticCRS::addAngularUnitConvertAndAxisSwap writes z_in and z_out outside pushOmitZUnitConversion
    let radians_with_height = (LONGITUDE_LATITUDE, 1.0, axes.2.map(|_| 1.0));
    let mut step_keys = Vec::new();
    if inverted {
        step_keys.push(StepKey::Unchanged {
            source: without_height_unit(axes),
            target: LONGITUDE_LATITUDE_RADIANS,
        });
        step_keys.extend(vertical_step_keys(first)?);
        step_keys.push(StepKey::Unchanged {
            source: radians_with_height,
            target: axes,
        });
        step_keys.extend(operations_step_keys(&flattened_steps(second))?);
    } else {
        step_keys.extend(operations_step_keys(&flattened_steps(first))?);
        step_keys.push(StepKey::Unchanged {
            source: axes,
            target: radians_with_height,
        });
        step_keys.extend(vertical_step_keys(second)?);
        step_keys.push(StepKey::Unchanged {
            source: LONGITUDE_LATITUDE_RADIANS,
            target: without_height_unit(axes),
        });
    }
    Some(step_keys)
}

fn crs_key(crs: &Crs) -> Option<String> {
    match crs {
        Crs::Vertical(vertical) => Some(format!(
            "{:?}",
            vertical::vertical_axis(&vertical.coordinate_system)
        )),
        Crs::DerivedVertical(derived) => Some(format!(
            "{:?}",
            vertical::vertical_axis(&derived.coordinate_system)
        )),
        Crs::Compound(compound) => {
            let components: Option<Vec<String>> = compound.components.iter().map(crs_key).collect();
            Some(components?.join("+"))
        }
        _ => Some(format!("{:?}", crs_coordinates(crs).ok()?)),
    }
}

// proj_create_crs_to_crs places an area of use in a CRS with an operation from
// longitude and latitude in degrees on the CRS's own ellipsoid, and a geocentric
// CRS the other way round
pub(crate) struct GeographicToCrs {
    kind: GeographicToCrsKind,
    // coord_operation.cpp tests the degree axes only of a geographic source CRS, never of a compound one
    is_compound: bool,
}

enum GeographicToCrsKind {
    Geographic(GeographicAxes),
    Projected {
        geographic: GeographicAxes,
        planar: PlanarAxes,
        projection: Box<dyn Projection + Send + Sync>,
    },
    Geocentric {
        metres_per_unit: f64,
        conversion: GeocentricConversion,
    },
    // crs_to_crs.cpp create_operation_to_geog_crs runs createOperationsFromProj4Ext for a CRS that keeps a PROJ string
    ProjString(ProjPipeline),
    // crs_to_crs.cpp create_operation_to_geog_crs runs createOperationsDerivedTo, through the base CRS and then the deriving conversion
    Derived {
        base: Box<GeographicToCrs>,
        deriving_conversion: Vec<ExecutableStep>,
    },
    // crs_to_crs.cpp create_operation_geocentric_crs_to_geog_crs runs the inverse deriving conversion and then the base CRS to longitude and latitude
    DerivedGeocentric {
        base: Box<GeographicToCrs>,
        inverse_deriving_conversion: Vec<ExecutableStep>,
    },
}

fn derived_kind(
    crs: &Crs,
    base: Crs,
    deriving_conversion: &Conversion,
) -> Result<GeographicToCrsKind, NotExecutable> {
    let deriving_conversion = compiled_exported_steps(&CoordinateOperation::Conversion {
        conversion: deriving_conversion.clone(),
        source_crs: Arc::new(base.clone()),
        target_crs: Arc::new(crs.clone()),
    })?;
    Ok(GeographicToCrsKind::Derived {
        base: Box::new(GeographicToCrs::new(&base)?),
        deriving_conversion,
    })
}

fn derived_geocentric_kind(
    crs: &Crs,
    derived: &DerivedGeodeticCrs,
) -> Result<GeographicToCrsKind, NotExecutable> {
    // proj_get_type gives PJ_TYPE_GEOCENTRIC_CRS for geocentric axes only, and crs_to_crs.cpp finds no geographic CRS for any other DerivedGeodeticCRS
    let geocentric = matches!(
        derived.coordinate_system.axes(),
        [x, y, z] if x.direction == AxisDirection::GeocentricX
            && y.direction == AxisDirection::GeocentricY
            && z.direction == AxisDirection::GeocentricZ
    );
    if !geocentric {
        return Err(NotExecutable::unported(format!(
            "{} has no geographic CRS to place an area of use with, as proj_create_crs_to_crs finds none",
            crs.name()
        )));
    }
    let base_crs = Crs::from((*derived.base_crs).clone());
    let base = GeographicToCrs::new(&base_crs)?;
    if !base.is_geocentric() {
        return Err(NotExecutable::unported(format!(
            "placing an area of use in {}, which derives from the non geocentric {}, is not ported",
            crs.name(),
            base_crs.name()
        )));
    }
    let inverse = inverse_step(&CoordinateOperation::Conversion {
        conversion: derived.deriving_conversion.clone(),
        source_crs: Arc::new(base_crs),
        target_crs: Arc::new(crs.clone()),
    })
    .map_err(|error| NotExecutable::unported(error.to_string()))?;
    Ok(GeographicToCrsKind::DerivedGeocentric {
        base: Box::new(base),
        inverse_deriving_conversion: compile_step(&inverse, GridPosition::StepCrs)?,
    })
}

impl GeographicToCrs {
    pub(crate) fn new(crs: &Crs) -> Result<Self, NotExecutable> {
        let kind = match crs {
            Crs::Geographic(_) => GeographicToCrsKind::Geographic(geographic_axes(crs)?),
            Crs::Projected(_) if keeps_proj_string_extension(crs) => {
                let text = parse_pipeline("+proj=unitconvert +xy_in=deg +xy_out=rad")
                    .and_then(|mut steps| {
                        steps.extend(legacy_crs_steps(crs)?);
                        Ok(written(steps))
                    })
                    .map_err(|error| NotExecutable::unported(error.to_string()))?;
                GeographicToCrsKind::ProjString(ProjPipeline::compile(&text)?)
            }
            Crs::Projected(projected) => {
                let base = Crs::from((*projected.base_crs).clone());
                let geographic = geographic_axes(&base)?;
                let conversion = &projected.conversion;
                let method = conversion_method_code(&conversion.method)?;
                let projection = conversion_projection(conversion, &method, &geographic.ellipsoid)?
                    .ok_or_else(|| {
                        NotExecutable::unported(format!(
                            "{} runs through its PROJ string, which the per-point selection does not port",
                            projected.name
                        ))
                    })?;
                GeographicToCrsKind::Projected {
                    geographic,
                    planar: planar_axes(&projected.coordinate_system.axes)?,
                    projection: Box::new(projection),
                }
            }
            Crs::Geodetic(geodetic) => GeographicToCrsKind::Geocentric {
                metres_per_unit: geodetic.coordinate_system.axes()[0].unit.conversion_to_si,
                conversion: GeocentricConversion::new(&Ellipsoid::from(geodetic.datum.ellipsoid()))
                    .map_err(|error| NotExecutable::unported(error.to_string()))?,
            },
            Crs::Bound(bound) => return GeographicToCrs::new(&bound.source_crs),
            // proj_crs_get_geodetic_crs and demoteTo2D place a compound CRS's areas through its horizontal CRS
            Crs::Compound(_) => {
                return Ok(GeographicToCrs {
                    is_compound: true,
                    ..GeographicToCrs::new(horizontal_component(crs))?
                });
            }
            // crs_to_crs.cpp create_operation_to_geog_crs finds no geodetic CRS in a vertical CRS
            Crs::Vertical(_) => {
                return Err(NotExecutable::unported(format!(
                    "{} is a vertical CRS, which has no geodetic CRS to place an area of use with",
                    crs.name()
                )));
            }
            Crs::Engineering(_)
            | Crs::Temporal(_)
            | Crs::Parametric(_)
            | Crs::DerivedEngineering(_)
            | Crs::DerivedTemporal(_)
            | Crs::DerivedParametric(_) => {
                return Err(NotExecutable::unported(format!(
                    "{} is not a geodetic or projected CRS",
                    crs.name()
                )));
            }
            Crs::DerivedProjected(derived) => derived_kind(
                crs,
                Crs::Projected((*derived.base_crs).clone()),
                &derived.deriving_conversion,
            )?,
            Crs::DerivedGeographic(derived) => derived_kind(
                crs,
                Crs::from((*derived.base_crs).clone()),
                &derived.deriving_conversion,
            )?,
            Crs::DerivedGeodetic(derived) => derived_geocentric_kind(crs, derived)?,
            Crs::DerivedVertical(_) => {
                return Err(NotExecutable::unported(format!(
                    "{} is a vertical CRS, which has no geodetic CRS to place an area of use with",
                    crs.name()
                )));
            }
        };
        Ok(GeographicToCrs {
            kind,
            is_compound: false,
        })
    }

    pub(crate) fn is_geocentric(&self) -> bool {
        matches!(
            self.kind,
            GeographicToCrsKind::Geocentric { .. } | GeographicToCrsKind::DerivedGeocentric { .. }
        )
    }

    pub(crate) fn is_longitude_first_degree(&self) -> bool {
        // coord_operation.cpp compares the unit factor with 1e-14 for an east first axis
        !self.is_compound
            && matches!(&self.kind, GeographicToCrsKind::Geographic(axes)
            if axes.axis_order[0] == 1 && (axes.radians_per_unit - std::f64::consts::PI / 180.0).abs() < 1e-14)
    }

    pub(crate) fn is_latitude_first_degree(&self) -> bool {
        // coord_operation.cpp tests the second axis only when the first is not east
        !self.is_compound
            && matches!(&self.kind, GeographicToCrsKind::Geographic(axes)
            if axes.axis_order[0] != 1 && axes.axis_order[1] == 1 && (axes.radians_per_unit - std::f64::consts::PI / 180.0).abs() < 1e-14)
    }

    pub(crate) fn convert(&self, longitude: f64, latitude: f64) -> Option<[f64; 2]> {
        let greenwich = GeodeticCoord {
            longitude: longitude.to_radians(),
            latitude: latitude.to_radians(),
            height: 0.0,
        };
        match &self.kind {
            GeographicToCrsKind::Geographic(axes) => {
                let [x, y, _] = axes.encode(axes.relative_to_prime_meridian(greenwich));
                Some([x, y])
            }
            GeographicToCrsKind::Projected {
                geographic,
                planar,
                projection,
            } => {
                let point = geographic.relative_to_prime_meridian(greenwich);
                let projected = projection
                    .forward(Geographic::new(
                        point.longitude.to_degrees(),
                        point.latitude.to_degrees(),
                    ))
                    .ok()?;
                let [x, y, _] = planar.encode([projected.x, projected.y, 0.0]);
                Some([x, y])
            }
            GeographicToCrsKind::ProjString(pipeline) => {
                let [x, y, _, _] = pipeline
                    .forward([longitude, latitude, 0.0, f64::INFINITY])
                    .ok()?;
                Some([x, y])
            }
            GeographicToCrsKind::Geocentric { .. }
            | GeographicToCrsKind::DerivedGeocentric { .. } => Some([longitude, latitude]),
            GeographicToCrsKind::Derived {
                base,
                deriving_conversion,
            } => {
                let [x, y] = base.convert(longitude, latitude)?;
                let [x, y, _] = run_steps(deriving_conversion, [x, y, 0.0], None).ok()?;
                Some([x, y])
            }
        }
    }

    pub(crate) fn bounds_coordinates(&self, native: [f64; 3]) -> Option<[f64; 2]> {
        // proj_trans compares a geocentric point with an area of use in longitude and latitude
        match &self.kind {
            GeographicToCrsKind::Geocentric {
                metres_per_unit,
                conversion,
            } => {
                let point = conversion.inverse(GeocentricCoord {
                    x: native[0] * metres_per_unit,
                    y: native[1] * metres_per_unit,
                    z: native[2] * metres_per_unit,
                });
                Some([point.longitude.to_degrees(), point.latitude.to_degrees()])
            }
            GeographicToCrsKind::DerivedGeocentric {
                base,
                inverse_deriving_conversion,
            } => {
                base.bounds_coordinates(run_steps(inverse_deriving_conversion, native, None).ok()?)
            }
            GeographicToCrsKind::Geographic(_)
            | GeographicToCrsKind::Projected { .. }
            | GeographicToCrsKind::ProjString(_)
            | GeographicToCrsKind::Derived { .. } => Some([native[0], native[1]]),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::iso19111::authority_factory::create_coordinate_operation;
    use crate::registry::OperationCode;

    fn plan_error(code: u32) -> NotExecutable {
        let operation = create_coordinate_operation(OperationCode::Epsg(code)).unwrap();
        match ExecutionPlan::new(&CandidateOperation::new(operation)) {
            Ok(_) => panic!("EPSG:{code} runs"),
            Err(error) => error,
        }
    }

    fn step_keys_fixture(file_name: &str) -> CoordinateOperation {
        let path = format!(
            "{}/tests/data/step_keys/{file_name}",
            env!("CARGO_MANIFEST_DIR")
        );
        CoordinateOperation::from_projjson(&std::fs::read_to_string(path).unwrap()).unwrap()
    }

    fn step_keys_fixture_key(file_name: &str) -> Option<String> {
        pipeline_key(&step_keys_fixture(file_name))
    }

    #[test]
    fn unchanged_step_keys_hold_the_unit_conversions_proj_keeps() {
        // from crates/projicio-core, projinfo @tests/data/step_keys/zero_offsets_2d_to_2d.json -o PROJ --single-line -q writes +proj=noop, and so does zero_offsets_3d_to_2d.json, from a source with a height in metres to a target without one
        let two_dimensional = step_keys_fixture_key("zero_offsets_2d_to_2d.json");
        assert!(two_dimensional.is_some());
        assert_eq!(
            step_keys_fixture_key("zero_offsets_3d_to_2d.json"),
            two_dimensional
        );
        // the same command on zero_offsets_degree_to_grad.json writes +proj=pipeline +step +proj=axisswap +order=2,1 +step +proj=unitconvert +xy_in=deg +xy_out=rad +step +proj=unitconvert +xy_in=rad +xy_out=grad +step +proj=axisswap +order=2,1
        assert_ne!(
            step_keys_fixture_key("zero_offsets_degree_to_grad.json"),
            two_dimensional
        );
    }

    #[test]
    fn change_of_vertical_unit_by_one_has_no_step_key() {
        // from crates/projicio-core, projinfo @tests/data/step_keys/vertcon.json -o PROJ --single-line -q writes +proj=vgridshift +grids=us_noaa_vertconc.tif +multiplier=1, and so does vertcon_unit_one.json
        let vertcon = step_keys_fixture_key("vertcon.json");
        assert!(vertcon.is_some());
        assert_eq!(step_keys_fixture_key("vertcon_unit_one.json"), vertcon);
        // the same command on vertcon_unit_foot.json writes +proj=pipeline +step +proj=vgridshift +grids=us_noaa_vertconc.tif +multiplier=1 +step +proj=unitconvert +z_in=ft +z_out=m
        assert_ne!(step_keys_fixture_key("vertcon_unit_foot.json"), vertcon);
    }

    #[test]
    fn vertical_offset_grid_step_key_is_the_vgridshift_proj_writes() {
        // from crates/projicio-core, projinfo @tests/data/step_keys/vertcon.json -o PROJ --single-line -q writes +proj=vgridshift +grids=us_noaa_vertconc.tif +multiplier=1, and so does vertcon_grid_by_gtx_method.json
        let vertcon = step_keys_fixture_key("vertcon.json");
        assert!(vertcon.is_some());
        assert_eq!(
            step_keys_fixture_key("vertcon_grid_by_gtx_method.json"),
            vertcon
        );
        // the same command on vertcon_other_grid.json writes +proj=vgridshift +grids=us_noaa_vertcone.tif +multiplier=1
        assert_ne!(step_keys_fixture_key("vertcon_other_grid.json"), vertcon);
    }

    #[test]
    fn geoid_model_and_vertcon_step_keys_match_where_proj_writes_the_same_vgridshift() {
        // from crates/projicio-core, projinfo @tests/data/step_keys/height_to_radians_on_the_vertcon_grid.json -o PROJ --single-line -q writes +proj=vgridshift +grids=us_noaa_vertconc.tif +multiplier=1, as for vertcon.json
        let vertcon = step_keys_fixture_key("vertcon.json");
        assert!(vertcon.is_some());
        assert_eq!(
            step_keys_fixture_key("height_to_radians_on_the_vertcon_grid.json"),
            vertcon
        );
    }

    #[test]
    fn affine_step_key_is_the_affine_step_proj_writes_whatever_the_method_identifier() {
        // projinfo -k operation EPSG:15857 -o PROJ --single-line -q and, from crates/projicio-core, projinfo @tests/data/step_keys/affine_method_without_id.json -o PROJ --single-line -q both write +proj=affine +xoff=-532.876 +s11=1.00017216658401 +s12=9.029305555e-05 +yoff=-34.015 +s21=-9.029305555e-05 +s22=1.00017216658401
        let registered =
            pipeline_key(&create_coordinate_operation(OperationCode::Epsg(15857)).unwrap());
        assert!(registered.is_some());
        assert_eq!(
            step_keys_fixture_key("affine_method_without_id.json"),
            registered
        );
    }

    #[test]
    fn parsed_inverse_change_of_vertical_unit_has_no_step_key() {
        // from crates/projicio-core, projinfo @tests/data/step_keys/parsed_inverse_change_of_vertical_unit.json -o PROJ fails with "Unimplemented Inverse of Poolbeg height (ft(Br36)) to Poolbeg height (m)"
        assert_eq!(
            step_keys_fixture_key("parsed_inverse_change_of_vertical_unit.json"),
            None
        );
    }

    #[test]
    fn affine_beside_its_inverse_printed_alike_runs_no_step() {
        // from crates/projicio-core, projinfo @tests/data/step_keys/affine_pair_printed_alike.json -o PROJ --single-line -q writes +proj=noop, the inverse step's xoff of 82357.45700000004 printing as 82357.457
        let alike = CandidateOperation::new(step_keys_fixture("affine_pair_printed_alike.json"));
        assert!(ExecutionPlan::new(&alike).unwrap().steps.is_empty());
        assert_eq!(proj_string_export(&alike).step_count, 1);
        // the same command on affine_pair_printed_apart.json writes +proj=pipeline +step +proj=affine +xoff=82357.457 +s11=0.304794369 +s12=1.5417425e-05 +yoff=28091.324 +s21=-1.5417425e-05 +s22=0.304794369 +step +inv +proj=affine +xoff=82357.4571 +s11=0.304794369 +s12=1.5417425e-05 +yoff=28091.324 +s21=-1.5417425e-05 +s22=0.304794369
        let apart = CandidateOperation::new(step_keys_fixture("affine_pair_printed_apart.json"));
        assert_eq!(ExecutionPlan::new(&apart).unwrap().steps.len(), 2);
        assert_eq!(proj_string_export(&apart).step_count, 2);
    }

    #[test]
    fn affine_beside_its_inverse_printed_alike_has_the_noop_step_key() {
        // from crates/projicio-core, projinfo @tests/data/step_keys/affine_pair_printed_alike.json -o PROJ --single-line -q writes +proj=noop as for zero_offsets_2d_to_2d.json, and affine_pair_printed_apart.json keeps both affine steps
        let noop = step_keys_fixture_key("zero_offsets_2d_to_2d.json");
        assert!(noop.is_some());
        assert_eq!(
            step_keys_fixture_key("affine_pair_printed_alike.json"),
            noop
        );
        assert_ne!(
            step_keys_fixture_key("affine_pair_printed_apart.json"),
            noop
        );
    }

    #[test]
    fn grid_operation_names_the_grid_it_cannot_read() {
        let error = plan_error(1313);
        assert_eq!(error.kind, NotExecutableKind::MissingGrid);
        assert!(
            error.reason.contains("ca_nrc_ntv2_0.tif"),
            "{}",
            error.reason
        );
        let message = error.into_error("NAD27 to NAD83 (4)").to_string();
        assert!(message.contains("NAD27 to NAD83 (4)"), "{message}");
    }

    #[test]
    fn tin_file_proj_db_marks_as_reversed_runs_tinshift_backwards() {
        // proj.db's grid_alternatives row for EPSG's rgf93_ntf.gsb names PROJ's older ntf_r93.gsb with inverse_direction set
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/data/tinshift/tinshift_constant_offset.json"
        );
        crate::horizontal_shift_grid::register_file("ntf_r93.gsb", path).unwrap();
        let operation_on = |file_name: &str| {
            let CoordinateOperation::Transformation(mut transformation) =
                create_coordinate_operation(OperationCode::Epsg(10854)).unwrap()
            else {
                panic!("EPSG:10854 is a transformation");
            };
            for parameter_value in &mut transformation.parameter_values {
                if let ParameterValue::Filename(name) = &mut parameter_value.value {
                    *name = file_name.to_string();
                }
            }
            CandidateOperation::new(CoordinateOperation::Transformation(transformation))
        };
        let assert_converts = |file_name: &str, expected: [f64; 3]| {
            let converted = operation_on(file_name).convert([60.0, 10.0, 0.0]).unwrap();
            assert!(
                converted
                    .iter()
                    .zip(expected)
                    .all(|(got, want)| (got - want).abs() < 1e-9),
                "{file_name}: {converted:?} is not {expected:?}"
            );
        };
        // cct -d 9 +proj=tinshift +file=$PWD/tinshift_constant_offset.json prints 10.5 60.25 at 10 60 0, and with -I 9.5 59.75
        assert_converts("ntf_r93.gsb", [60.25, 10.5, 0.0]);
        assert_converts("rgf93_ntf.gsb", [59.75, 9.5, 0.0]);
    }

    #[test]
    fn time_specific_helmert_runs_as_the_seven_parameter_helmert_at_its_reference_epoch() {
        let registered = || CandidateOperation::from_registry(OperationCode::Epsg(7702)).unwrap();
        let operation = registered();
        // projinfo -k operation EPSG:7702 -o PROJ fails with "Unimplemented", and projinfo -o PROJ -q --single-line on its PROJJSON under the method Coordinate Frame rotation (geocen), EPSG:1032, without the reference epoch writes this
        let helmert = "+proj=helmert +x=-1.07 +y=-0.03 +z=0.02 +rx=0 +ry=0 +rz=-0.13 +s=-0.22 +convention=coordinate_frame";
        assert_eq!(proj_string_text(operation.operation()).unwrap(), helmert);
        // cct -d 6 on that string at -4646854 2553300 -3534542, and with -I for the inverse
        let point = [-4_646_854.0, 2_553_300.0, -3_534_542.0];
        let forward = [-4_646_855.656_929, 2_553_296.479_559, -3_534_541.202_401];
        assert_converts_3d(&operation, point, forward);
        assert_converts_3d(
            &operation.inverse().unwrap(),
            point,
            [-4_646_852.343_070, 2_553_303.520_442, -3_534_542.797_599],
        );
        // proj.db gives EPSG:7702 the transformation reference epoch 2002.0
        assert_converts_3d(&registered().at_epoch(2002.0), point, forward);
        assert!(registered().at_epoch(2025.0).convert(point).is_err());
    }

    fn seismic_bin_grid_fixture(file_name: &str) -> CandidateOperation {
        let path = format!(
            "{}/tests/data/seismic_bin_grid/{file_name}",
            env!("CARGO_MANIFEST_DIR")
        );
        let operation =
            CoordinateOperation::from_projjson(&std::fs::read_to_string(path).unwrap()).unwrap();
        CandidateOperation::new(operation)
    }

    fn assert_converts(operation: &CandidateOperation, point: [f64; 2], expected: [f64; 2]) {
        let converted = operation.convert([point[0], point[1], 0.0]).unwrap();
        assert!(
            converted
                .iter()
                .zip(expected)
                .all(|(got, want)| (got - want).abs() < 1e-6),
            "{point:?}: {converted:?} is not {expected:?}"
        );
    }

    #[test]
    fn seismic_bin_grid_i_equals_j_plus_90_runs_as_proj() {
        // EPSG:6918 with a Cartesian bin grid, as projinfo 9.9.0 writes its PROJJSON
        let operation = seismic_bin_grid_fixture("i_equals_j_plus_90.json");
        // projinfo 9.9.0 @i_equals_j_plus_90.json -o PROJ --single-line -q
        assert_eq!(
            proj_string_text(operation.operation()).unwrap(),
            "+proj=affine +xoff=62692.7547606425 +s11=0.0375937198266086 +s12=-0.0136829950122287 +yoff=-451347.522624406 +s21=0.0273659900244574 +s22=0.0751874396532172"
        );
        // cct 9.9.0 -d 9 on that string, and with -I for the inverse
        assert_converts(&operation, [456_781.0, 5_836_723.0], [1.0, 1.0]);
        assert_converts(
            &operation,
            [464_855.62, 5_837_055.90],
            [299.999_932_947, 246.999_869_032],
        );
        assert_converts(
            &operation.inverse().unwrap(),
            [300.0, 247.0],
            [464_855.622_134_812, 5_837_055.900_964_87],
        );
    }

    #[test]
    fn seismic_bin_grid_i_equals_j_minus_90_converts_the_map_grid_unit_as_proj() {
        // EPSG:6919 with a Cartesian bin grid, its map grid in US survey feet
        let operation = seismic_bin_grid_fixture("i_equals_j_minus_90.json");
        // projinfo 9.9.0 @i_equals_j_minus_90.json -o PROJ --single-line -q
        assert_eq!(
            proj_string_text(operation.operation()).unwrap(),
            "+proj=pipeline +step +proj=unitconvert +xy_in=us-ft +xy_out=m +step +proj=affine +xoff=57541.6000950241 +s11=-0.0373693924043851 +s12=-0.0136013465078097 +yoff=-226962.970754743 +s21=-0.0272026930156194 +s22=0.0747387848087702"
        );
        // cct 9.9.0 -d 9 on that string, and with -I for the inverse
        assert_converts(&operation, [871_200.0, 10_280_160.0], [5000.0, 0.0]);
        assert_converts(
            &operation,
            [890_972.63, 10_298_199.29],
            [4_700.000_059_929, 246.999_998_804],
        );
        assert_converts(
            &operation.inverse().unwrap(),
            [4700.0, 247.0],
            [890_972.634_629_129, 10_298_199.291_737_4],
        );
    }

    #[test]
    fn seismic_bin_grid_to_an_ordinal_bin_grid_reads_and_writes_as_proj() {
        // i_equals_j_plus_90.json with EPSG:32760's ordinal bin grid axes, as projinfo 9.9.0 -o PROJJSON writes it
        let path = format!(
            "{}/tests/data/seismic_bin_grid/i_equals_j_plus_90_ordinal.json",
            env!("CARGO_MANIFEST_DIR")
        );
        let text = std::fs::read_to_string(path).unwrap();
        let operation = CoordinateOperation::from_projjson(&text).unwrap();
        let json = |text: &str| serde_json::from_str::<serde_json::Value>(text).unwrap();
        assert_eq!(json(&operation.to_projjson().unwrap()), json(&text));
        // projinfo 9.9.0 @i_equals_j_plus_90_ordinal.json -o PROJ --single-line -q
        assert_eq!(
            proj_string_text(&operation).unwrap(),
            "+proj=affine +xoff=62692.7547606425 +s11=0.0375937198266086 +s12=-0.0136829950122287 +yoff=-451347.522624406 +s21=0.0273659900244574 +s22=0.0751874396532172"
        );
        assert_converts(
            &CandidateOperation::new(operation),
            [456_781.0, 5_836_723.0],
            [1.0, 1.0],
        );
    }

    fn assert_converts_3d(operation: &CandidateOperation, point: [f64; 3], expected: [f64; 3]) {
        let converted = operation.convert(point).unwrap();
        assert!(
            converted
                .iter()
                .zip(expected)
                .all(|(got, want)| (got - want).abs() < 1e-6),
            "{point:?}: {converted:?} is not {expected:?}"
        );
    }

    #[test]
    fn affine_3d_parametric_transformation_runs_as_proj() {
        // a 3D Affine parametric transformation between two engineering CRSs, as projinfo 9.9.0 -o PROJJSON writes it
        let path = format!(
            "{}/tests/data/affine_3d/engineering_to_engineering.json",
            env!("CARGO_MANIFEST_DIR")
        );
        let operation =
            CoordinateOperation::from_projjson(&std::fs::read_to_string(path).unwrap()).unwrap();
        // projinfo 9.9.0 @engineering_to_engineering.json -o PROJ --single-line -q
        assert_eq!(
            proj_string_text(&operation).unwrap(),
            "+proj=affine +xoff=1000 +s11=0.999 +s12=-0.02 +s13=0.001 +yoff=2000 +s21=0.02 +s22=0.999 +s23=-0.002 +zoff=30 +s31=0.0005 +s32=0.0007 +s33=1.0001"
        );
        let operation = CandidateOperation::new(operation);
        // cct 9.9.0 -d 9 on that string, and with -I for the inverse
        assert_converts_3d(&operation, [100.0, 200.0, 10.0], [1095.91, 2201.78, 40.191]);
        assert_converts_3d(
            &operation,
            [-5000.0, 3000.0, -40.0],
            [-4055.04, 4897.08, -10.404],
        );
        assert_converts_3d(
            &operation.inverse().unwrap(),
            [1095.91, 2201.78, 40.19],
            [100.000_000_960, 199.999_997_979, 9.999_000_101],
        );
    }

    fn parsed_inverse_fixture(file_name: &str) -> CandidateOperation {
        let path = format!("{}/tests/data/{file_name}", env!("CARGO_MANIFEST_DIR"));
        let text = std::fs::read_to_string(path).unwrap();
        CandidateOperation::new(CoordinateOperation::from_projjson(&text).unwrap())
    }

    #[test]
    fn parsed_inverse_of_runs_as_cct_inverts_the_forward_operation_where_projinfo_refuses_it() {
        // from crates/projicio-core, projinfo @tests/data/<file> -o PROJ fails with "Unimplemented" for each file
        let cases = [
            // cct -I -d 9 $(projinfo -k operation EPSG:15857 -o PROJ -q --single-line) at 400000 2000000 0
            (
                "parsed_inverse_operations/affine_epsg_15857.json",
                [400_000.0, 2_000_000.0, 0.0],
                [400_283.399_215_290, 1_999_725.871_838_89, 0.0],
            ),
            // cct -I -d 9 $(projinfo -k operation EPSG:3929 -o PROJ -q --single-line) at 450000 100000 0
            (
                "parsed_inverse_operations/similarity_epsg_3929.json",
                [450_000.0, 100_000.0, 0.0],
                [450_371.332_248_243, 99_513.083_536_718, 0.0],
            ),
            // cct -I -d 9 $(projinfo -o PROJ -q --single-line @tests/data/seismic_bin_grid/i_equals_j_plus_90.json) at 1 1 0
            (
                "parsed_inverse_operations/seismic_bin_grid_i_equals_j_plus_90.json",
                [1.0, 1.0, 0.0],
                [456_780.999_999_996, 5_836_722.999_999_993, 0.0],
            ),
            // cct -I -d 9 $(projinfo -o PROJ -q --single-line @tests/data/affine_3d/engineering_to_engineering.json) at 1095.91 2201.78 40.191
            (
                "parsed_inverse_operations/affine_3d_engineering_to_engineering.json",
                [1095.91, 2201.78, 40.191],
                [100.0, 200.0, 10.0],
            ),
            // cct -I -d 9 $(projinfo -k operation EPSG:7963 -o PROJ -q --single-line) at 0 0 10
            (
                "step_keys/parsed_inverse_change_of_vertical_unit.json",
                [0.0, 0.0, 10.0],
                [0.0, 0.0, 32.808_318_318],
            ),
            // cct -I -d 9 +proj=axisswap +order=1,2,-3, which projinfo writes for the forward operation, at 0 0 12
            (
                "parsed_inverse_operations/height_depth_reversal_navd88.json",
                [0.0, 0.0, 12.0],
                [0.0, 0.0, -12.0],
            ),
        ];
        for (file_name, point, expected) in cases {
            assert_converts_3d(&parsed_inverse_fixture(file_name), point, expected);
        }
    }

    #[test]
    fn parsed_inverse_of_vertcon_runs_as_cct_inverts_the_forward_operation() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/data/vertical_shift_grid/projicio-test-offsets.gtx"
        );
        crate::horizontal_shift_grid::register_file("projicio-test-offsets.gtx", path).unwrap();
        // projinfo -o PROJ -q --single-line on the forward operation writes +proj=vgridshift +grids=projicio-test-offsets.gtx +multiplier=0.001, and cct -I -d 9 on it at 10.25 50.5 100 prints 99.989
        assert_converts_3d(
            &parsed_inverse_fixture(
                "parsed_inverse_operations/vertcon_epsg_7970_on_the_test_grid.json",
            ),
            [10.25, 50.5, 100.0],
            [10.25, 50.5, 99.989],
        );
    }
}
