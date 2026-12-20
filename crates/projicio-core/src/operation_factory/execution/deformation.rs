// adapted from PROJ src/iso19111/operation/singleoperation.cpp (Transformation::_exportToPROJString and PointMotionOperation::_exportToPROJString) (MIT), see LICENSES/PROJ-MIT.txt

use super::super::synthesized::geodetic_datum;
use super::{
    ExecutableStep, GeodeticEnd, GeographicAxes, MethodCode, NotExecutable, geographic_axes,
    grid_not_executable, method_code, si_parameters,
};
use crate::datum_transformation::{
    GeodeticCoord, Helmert, SECONDS_PER_YEAR, geocentric_transformation_from_epsg_method,
};
use crate::horizontal_shift_grid::{
    DeformationModel, DeformationTime, GeocentricTranslationGrids, VelocityGridShift,
    deformation_model, geocentric_translation_grid, velocity_grid_shift,
};
use crate::iso19111::coordinate_operation::{
    PARAMETER_GEOCENTRIC_TRANSLATION_FILE, PARAMETER_POINT_MOTION_VELOCITY_GRID_FILE,
    PARAMETER_POINT_MOTION_VELOCITY_NORTH_GRID_FILE,
};
use crate::iso19111::crs_dimensions::demote_to_2d;
use crate::iso19111::datum::{GeodeticDatum, VerticalDatum};
use crate::iso19111::method_and_parameter_codes::{
    METHOD_GEOCENTRIC_TRANSLATIONS_BY_GRID_GTG_AND_NEU_VELOCITIES_GTG,
    METHOD_GEOCENTRIC_TRANSLATIONS_USING_NEU_VELOCITY_GRID_GTG,
    METHOD_GEOGRAPHIC3D_OFFSET_BY_VELOCITY_GRID_NTV2_VEL, METHOD_NEW_ZEALAND_DEFORMATION_MODEL,
    METHOD_POINT_MOTION_BY_GRID_CANADA_NTV2_VEL,
    METHOD_POINT_MOTION_GEOCEN_DOMAIN_USING_NEU_VELOCITY_GRID_GRAVSOFT,
    METHOD_POINT_MOTION_GEOG3D_DOMAIN_USING_NEU_VELOCITY_GRID_NTV2_VEL,
    METHOD_POSITION_VECTOR_GEOCENTRIC, METHOD_POSITION_VECTOR_GEOCENTRIC_AND_NEU_VELOCITIES_GTG,
    METHOD_VERTICAL_OFFSET_USING_NEU_VELOCITY_GRID_NTV2_VEL, PARAMETER_SOURCE_EPOCH,
    PARAMETER_TARGET_EPOCH,
};
use crate::iso19111::operation::{OperationParameterValue, ParameterValue, Transformation};
use crate::iso19111::{
    Criterion, Crs, PointMotionOperation, VerticalCrs, rounded_epoch_in_decimal_year,
};
use crate::{Ellipsoid, Error, GeocentricCoord, ProjErrorCode};

pub(super) enum GeocentricShift {
    Helmert(Box<Helmert>),
    TranslationGrid(Box<GeocentricTranslationGrids>),
    Velocity(Box<VelocityGridShift>),
    // an inverted deformation step in the forward pipeline
    InverseVelocity(Box<VelocityGridShift>),
}

impl GeocentricShift {
    fn forward(
        &self,
        point: GeocentricCoord,
        epoch: Option<f64>,
    ) -> Result<GeocentricCoord, Error> {
        match self {
            GeocentricShift::Helmert(helmert) => helmert.forward(point, epoch),
            GeocentricShift::TranslationGrid(grids) => grids.forward_geocentric(point),
            GeocentricShift::Velocity(velocity) => velocity.forward(point, epoch),
            GeocentricShift::InverseVelocity(velocity) => velocity.inverse(point, epoch),
        }
    }

    fn inverse(
        &self,
        point: GeocentricCoord,
        epoch: Option<f64>,
    ) -> Result<GeocentricCoord, Error> {
        match self {
            GeocentricShift::Helmert(helmert) => helmert.inverse(point, epoch),
            GeocentricShift::TranslationGrid(grids) => grids.inverse_geocentric(point),
            GeocentricShift::Velocity(velocity) => velocity.inverse(point, epoch),
            GeocentricShift::InverseVelocity(velocity) => velocity.forward(point, epoch),
        }
    }
}

pub(super) struct GeocentricShifts {
    // singleoperation.cpp's steps from the source CRS to geocentric metres
    pub(super) source: GeodeticEnd,
    pub(super) target: GeodeticEnd,
    pub(super) shifts: Vec<GeocentricShift>,
    pub(super) inverse: bool,
    // proj's push and pop of v_3
    pub(super) keep_input_height: bool,
}

impl GeocentricShifts {
    pub(super) fn run(&self, native: [f64; 3], epoch: Option<f64>) -> Result<[f64; 3], Error> {
        let mut point = self.source.native_to_geocentric(native)?;
        if self.inverse {
            for shift in self.shifts.iter().rev() {
                point = shift.inverse(point, epoch)?;
            }
        } else {
            for shift in &self.shifts {
                point = shift.forward(point, epoch)?;
            }
        }
        let mut output = self.target.native_from_geocentric(point);
        if self.keep_input_height {
            output[2] = native[2];
        }
        Ok(output)
    }
}

pub(super) struct DeformationModelStep {
    // singleoperation.cpp's unitconvert and axisswap steps around the defmodel step
    pub(super) source: GeographicAxes,
    pub(super) target: GeographicAxes,
    model: DeformationModel,
    // proj.db files the New Zealand Deformation Model operations in the inverse direction of defmodel
    runs_model_inverse: bool,
}

impl DeformationModelStep {
    pub(super) fn run(&self, native: [f64; 3], epoch: Option<f64>) -> Result<[f64; 3], Error> {
        // defmodel.cpp sets PROJ_ERR_COORD_TRANSFM_MISSING_TIME for a coordinate without a time
        let epoch = epoch.ok_or_else(|| Error::Proj {
            code: ProjErrorCode::CoordTransfmMissingTime,
            reason: "the New Zealand Deformation Model needs a coordinate epoch".to_string(),
        })?;
        let point = self.source.decode(native);
        let input = [point.longitude, point.latitude, point.height];
        let [longitude, latitude, height] = if self.runs_model_inverse {
            self.model.inverse(input, epoch)?
        } else {
            self.model.forward(input, epoch)?
        };
        Ok(self.target.encode(GeodeticCoord {
            longitude,
            latitude,
            height,
        }))
    }
}

pub(super) fn file_parameter<'a>(
    parameter_values: &'a [OperationParameterValue],
    code: i32,
    method_name: &str,
) -> Result<&'a str, NotExecutable> {
    parameter_values
        .iter()
        .filter(|parameter_value| parameter_value.parameter.epsg_code() == code)
        .find_map(|parameter_value| match &parameter_value.value {
            ParameterValue::Filename(file_name) => Some(file_name.as_str()),
            ParameterValue::Measure(_) | ParameterValue::Integer(_) | ParameterValue::Text(_) => {
                None
            }
        })
        .ok_or_else(|| {
            NotExecutable::without_proj(format!("{method_name} has no file parameter EPSG:{code}"))
        })
}

pub(super) fn parameter_years(
    parameter_values: &[OperationParameterValue],
    code: i32,
) -> Option<f64> {
    // proj's parameterValueNumeric(code, UnitOfMeasure::YEAR) on a measure
    parameter_values
        .iter()
        .filter(|parameter_value| parameter_value.parameter.epsg_code() == code)
        .find_map(|parameter_value| match &parameter_value.value {
            ParameterValue::Measure(measure) => Some(measure.si_value() / SECONDS_PER_YEAR),
            ParameterValue::Integer(_) | ParameterValue::Filename(_) | ParameterValue::Text(_) => {
                None
            }
        })
}

fn anchor_epoch(crs: &Crs) -> Option<f64> {
    // proj's datumNonNull()->anchorEpoch(), which the reference frame built for a datum ensemble does not have
    match geodetic_datum(crs)? {
        GeodeticDatum::ReferenceFrame(frame) => frame.anchor_epoch,
        GeodeticDatum::Ensemble(_) => None,
    }
}

pub(super) fn vertical_anchor_epoch(vertical: &VerticalCrs) -> Option<f64> {
    match &vertical.datum {
        VerticalDatum::ReferenceFrame(frame) => frame.anchor_epoch,
        VerticalDatum::Ensemble(_) => None,
    }
}

pub(super) fn crs_ellipsoid(crs: &Crs) -> Result<Ellipsoid, NotExecutable> {
    geodetic_datum(crs)
        .map(|datum| Ellipsoid::from(datum.ellipsoid()))
        .ok_or_else(|| NotExecutable::without_proj(format!("{} is not a geodetic CRS", crs.name())))
}

fn geocentric_shifts(
    source: &Crs,
    target: &Crs,
    shifts: Vec<GeocentricShift>,
    inverse: bool,
    keep_input_height: bool,
) -> Result<ExecutableStep, NotExecutable> {
    Ok(ExecutableStep::GeocentricShifts(GeocentricShifts {
        source: GeodeticEnd::new(source)?,
        target: GeodeticEnd::new(target)?,
        shifts,
        inverse,
        keep_input_height,
    }))
}

fn velocity(
    file_name: &str,
    ellipsoid: &Ellipsoid,
    time: DeformationTime,
) -> Result<Box<VelocityGridShift>, NotExecutable> {
    velocity_grid_shift(file_name, ellipsoid, time)
        .map(Box::new)
        .map_err(grid_not_executable)
}

pub(super) fn velocity_transformation(
    transformation: &Transformation,
    position: super::vertical::GridPosition<'_>,
) -> Result<Option<ExecutableStep>, NotExecutable> {
    // singleoperation.cpp Transformation::_exportToPROJString for the velocity grid and deformation model methods
    let Ok(method) = method_code(&transformation.method) else {
        return Ok(None);
    };
    let step = match method.code {
        METHOD_GEOGRAPHIC3D_OFFSET_BY_VELOCITY_GRID_NTV2_VEL => {
            geographic_offset_by_velocity_grid(&method, transformation)?
        }
        METHOD_VERTICAL_OFFSET_USING_NEU_VELOCITY_GRID_NTV2_VEL => ExecutableStep::Vertical(
            super::vertical::vertical_offset_by_velocity_grid(&method, transformation, position)?,
        ),
        METHOD_NEW_ZEALAND_DEFORMATION_MODEL => {
            new_zealand_deformation_model(&method, transformation)?
        }
        METHOD_POSITION_VECTOR_GEOCENTRIC_AND_NEU_VELOCITIES_GTG => {
            position_vector_and_velocities(&method, transformation)?
        }
        METHOD_GEOCENTRIC_TRANSLATIONS_USING_NEU_VELOCITY_GRID_GTG => {
            geocentric_translations_by_velocity_grid(&method, transformation)?
        }
        METHOD_GEOCENTRIC_TRANSLATIONS_BY_GRID_GTG_AND_NEU_VELOCITIES_GTG => {
            translation_grid_and_velocities(&method, transformation)?
        }
        _ => return Ok(None),
    };
    Ok(Some(step))
}

pub(super) struct VelocityGridOffset<'a> {
    pub(super) grid_crs: &'a Crs,
    pub(super) file_name: &'a str,
    pub(super) elapsed_years: f64,
}

pub(super) fn velocity_grid_offset<'a>(
    method: &MethodCode,
    transformation: &'a Transformation,
) -> Result<VelocityGridOffset<'a>, NotExecutable> {
    let method_name = &transformation.method.name;
    let (source, target) = (&*transformation.source_crs, &*transformation.target_crs);
    let (forward_source, forward_target) = method.forward(source, target);
    for crs in [forward_source, forward_target] {
        if !matches!(crs, Crs::Geographic(_)) {
            return Err(NotExecutable::without_proj(format!(
                "Can apply {method_name} only to GeographicCRS, not {}",
                crs.name()
            )));
        }
    }
    let missing_epoch = |side: &str| {
        NotExecutable::without_proj(format!("For {method_name}, missing epoch for {side} CRS"))
    };
    let source_year = anchor_epoch(forward_source).ok_or_else(|| missing_epoch("source"))?;
    let target_year = anchor_epoch(forward_target).ok_or_else(|| missing_epoch("target"))?;
    let interpolation = transformation.interpolation_crs.as_deref().ok_or_else(|| {
        NotExecutable::without_proj(format!("InterpolationCRS required for {method_name}"))
    })?;
    let is_interpolation_crs = |crs: &Crs| {
        interpolation.is_equivalent_without_aliases_to(&demote_to_2d(crs), Criterion::Equivalent)
    };
    let grid_crs = if is_interpolation_crs(forward_target) {
        forward_target
    } else if is_interpolation_crs(forward_source) {
        forward_source
    } else {
        return Err(NotExecutable::without_proj(format!(
            "For {method_name}, interpolation CRS should be the source or target CRS"
        )));
    };
    let file_name = file_parameter(
        &transformation.parameter_values,
        PARAMETER_POINT_MOTION_VELOCITY_GRID_FILE,
        method_name,
    )?;
    Ok(VelocityGridOffset {
        grid_crs,
        file_name,
        elapsed_years: target_year - source_year,
    })
}

pub(super) fn is_geographic_2d_crs(crs: &Crs) -> bool {
    matches!(crs, Crs::Geographic(geographic) if geographic.coordinate_system.axes.len() == 2)
}

fn geographic_offset_by_velocity_grid(
    method: &MethodCode,
    transformation: &Transformation,
) -> Result<ExecutableStep, NotExecutable> {
    let offset = velocity_grid_offset(method, transformation)?;
    let shift = velocity(
        offset.file_name,
        &crs_ellipsoid(offset.grid_crs)?,
        DeformationTime::Elapsed(offset.elapsed_years),
    )?;
    let (source, target) = (&*transformation.source_crs, &*transformation.target_crs);
    geocentric_shifts(
        source,
        target,
        vec![GeocentricShift::Velocity(shift)],
        method.inverse,
        is_geographic_2d_crs(source) || is_geographic_2d_crs(target),
    )
}

fn geocentric_pair<'a>(
    method: &MethodCode,
    transformation: &'a Transformation,
) -> Result<(&'a Crs, &'a Crs), NotExecutable> {
    let (forward_source, forward_target) =
        method.forward(&transformation.source_crs, &transformation.target_crs);
    for crs in [forward_source, forward_target] {
        if !matches!(crs, Crs::Geodetic(_)) {
            return Err(NotExecutable::without_proj(format!(
                "Can apply {} only to a geocentric CRS, not {}",
                transformation.method.name,
                crs.name()
            )));
        }
    }
    Ok((forward_source, forward_target))
}

fn target_epoch(transformation: &Transformation) -> Result<f64, NotExecutable> {
    parameter_years(&transformation.parameter_values, PARAMETER_TARGET_EPOCH)
        .ok_or_else(|| NotExecutable::without_proj("Missing parameter target epoch".to_string()))
}

fn position_vector_and_velocities(
    method: &MethodCode,
    transformation: &Transformation,
) -> Result<ExecutableStep, NotExecutable> {
    let (forward_source, _) = geocentric_pair(method, transformation)?;
    let parameter_values = &transformation.parameter_values;
    let file_name = file_parameter(
        parameter_values,
        PARAMETER_POINT_MOTION_VELOCITY_GRID_FILE,
        &transformation.method.name,
    )?;
    let target_year = target_epoch(transformation)?;
    // singleoperation.cpp writes +dt with a source epoch and +t_epoch without one
    let time = match parameter_years(parameter_values, PARAMETER_SOURCE_EPOCH) {
        Some(source_year) => DeformationTime::Elapsed(target_year - source_year),
        None => DeformationTime::SinceEpoch(target_year),
    };
    // singleoperation.cpp writes the Position Vector part of method 1143 as a Position Vector helmert step
    let helmert = geocentric_transformation_from_epsg_method(
        METHOD_POSITION_VECTOR_GEOCENTRIC.unsigned_abs(),
        &si_parameters(parameter_values),
    )
    .map_err(|error| NotExecutable::unported(error.to_string()))?;
    let shift = velocity(file_name, &crs_ellipsoid(forward_source)?, time)?;
    geocentric_shifts(
        &transformation.source_crs,
        &transformation.target_crs,
        vec![
            GeocentricShift::Helmert(Box::new(helmert)),
            GeocentricShift::Velocity(shift),
        ],
        method.inverse,
        false,
    )
}

fn geocentric_translations_by_velocity_grid(
    method: &MethodCode,
    transformation: &Transformation,
) -> Result<ExecutableStep, NotExecutable> {
    let (forward_source, _) = geocentric_pair(method, transformation)?;
    let parameter_values = &transformation.parameter_values;
    let file_name = file_parameter(
        parameter_values,
        PARAMETER_POINT_MOTION_VELOCITY_GRID_FILE,
        &transformation.method.name,
    )?;
    if parameter_years(parameter_values, PARAMETER_SOURCE_EPOCH).is_some() {
        return Err(NotExecutable::without_proj(
            "Unsupported parameter source epoch".to_string(),
        ));
    }
    let target_year = target_epoch(transformation)?;
    // singleoperation.cpp writes an inverted deformation step counting years from the target epoch
    let shift = velocity(
        file_name,
        &crs_ellipsoid(forward_source)?,
        DeformationTime::SinceEpoch(target_year),
    )?;
    geocentric_shifts(
        &transformation.source_crs,
        &transformation.target_crs,
        vec![GeocentricShift::InverseVelocity(shift)],
        method.inverse,
        false,
    )
}

fn translation_grid_and_velocities(
    method: &MethodCode,
    transformation: &Transformation,
) -> Result<ExecutableStep, NotExecutable> {
    let (forward_source, _) = geocentric_pair(method, transformation)?;
    let parameter_values = &transformation.parameter_values;
    let method_name = &transformation.method.name;
    let translation_file = file_parameter(
        parameter_values,
        PARAMETER_GEOCENTRIC_TRANSLATION_FILE,
        method_name,
    )?;
    let velocity_file = file_parameter(
        parameter_values,
        PARAMETER_POINT_MOTION_VELOCITY_GRID_FILE,
        method_name,
    )?;
    let source_year = parameter_years(parameter_values, PARAMETER_SOURCE_EPOCH)
        .ok_or_else(|| NotExecutable::without_proj("Missing parameter source epoch".to_string()))?;
    let target_year = target_epoch(transformation)?;
    let translation = geocentric_translation_grid(translation_file).map_err(grid_not_executable)?;
    let shift = velocity(
        velocity_file,
        &crs_ellipsoid(forward_source)?,
        DeformationTime::Elapsed(target_year - source_year),
    )?;
    geocentric_shifts(
        &transformation.source_crs,
        &transformation.target_crs,
        vec![
            GeocentricShift::TranslationGrid(Box::new(translation)),
            GeocentricShift::Velocity(shift),
        ],
        method.inverse,
        false,
    )
}

fn new_zealand_deformation_model(
    method: &MethodCode,
    transformation: &Transformation,
) -> Result<ExecutableStep, NotExecutable> {
    let method_name = &transformation.method.name;
    let (source, target) = (&*transformation.source_crs, &*transformation.target_crs);
    for crs in [source, target] {
        if !matches!(crs, Crs::Geographic(_)) {
            return Err(NotExecutable::without_proj(format!(
                "Can apply {method_name} only to GeographicCRS, not {}",
                crs.name()
            )));
        }
    }
    let file_name = file_parameter(
        &transformation.parameter_values,
        PARAMETER_POINT_MOTION_VELOCITY_GRID_FILE,
        method_name,
    )?;
    // pj_init gives GRS80 to singleoperation.cpp's defmodel step, which names no ellipsoid
    let model = deformation_model(file_name, &Ellipsoid::GRS80).map_err(grid_not_executable)?;
    // pipeline.cpp raises for the radian unitconvert step singleoperation.cpp writes before a defmodel step in projected units
    if !model.is_geographic() {
        return Err(NotExecutable::without_proj(format!(
            "Pipeline: Mismatched units between the unitconvert step and the defmodel step of {file_name}"
        )));
    }
    Ok(ExecutableStep::DeformationModel(DeformationModelStep {
        source: geographic_axes(source)?,
        target: geographic_axes(target)?,
        model,
        runs_model_inverse: !method.inverse,
    }))
}

pub(super) fn point_motion(
    point_motion: &PointMotionOperation,
) -> Result<Vec<ExecutableStep>, NotExecutable> {
    // singleoperation.cpp PointMotionOperation::_exportToPROJString
    let method = method_code(&point_motion.method)?;
    let parameter_code = match method.code {
        METHOD_POINT_MOTION_GEOCEN_DOMAIN_USING_NEU_VELOCITY_GRID_GRAVSOFT => {
            PARAMETER_POINT_MOTION_VELOCITY_NORTH_GRID_FILE
        }
        METHOD_POINT_MOTION_BY_GRID_CANADA_NTV2_VEL
        | METHOD_POINT_MOTION_GEOG3D_DOMAIN_USING_NEU_VELOCITY_GRID_NTV2_VEL => {
            PARAMETER_POINT_MOTION_VELOCITY_GRID_FILE
        }
        _ => {
            return Err(NotExecutable::without_proj(
                "_exportToPROJString() unimplemented for this method".to_string(),
            ));
        }
    };
    let epochs = point_motion.coordinate_epochs.ok_or_else(|| {
        NotExecutable::without_proj(format!(
            "{} has no source and target coordinate epochs, without which proj writes no PROJ string",
            point_motion.name
        ))
    })?;
    let crs = &*point_motion.crs;
    if !matches!(crs, Crs::Geographic(_) | Crs::Geodetic(_)) {
        return Err(NotExecutable::without_proj(format!(
            "Can apply PointMotionOperation VelocityGrid only to GeodeticCRS, not {}",
            crs.name()
        )));
    }
    let file_name = file_parameter(
        &point_motion.parameter_values,
        parameter_code,
        &point_motion.method.name,
    )?;
    let shift = velocity(
        file_name,
        &crs_ellipsoid(crs)?,
        DeformationTime::Elapsed(
            rounded_epoch_in_decimal_year(epochs.target)
                - rounded_epoch_in_decimal_year(epochs.source),
        ),
    )?;
    let shifts = geocentric_shifts(
        crs,
        crs,
        vec![GeocentricShift::Velocity(shift)],
        false,
        false,
    )?;
    Ok(vec![shifts, ExecutableStep::SetEpoch(epochs.target)])
}
