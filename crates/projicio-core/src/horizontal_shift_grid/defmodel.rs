// adapted from PROJ src/transformations/defmodel.cpp, defmodel.hpp and defmodel_impl.hpp (MIT), see LICENSES/PROJ-MIT.txt

use std::f64::consts::PI;
use std::sync::{Arc, Mutex};

use serde_json::{Map, Value};

use super::geotiff::GenericShiftGridSet;
use super::required_grid;
use super::tinshift::check_optional_strings;
use crate::datum_transformation::{GeocentricConversion, GeodeticCoord};
use crate::projection::epsg_method::LambdaPhi;
use crate::registry::{self, CrsDefinitionKind, GeodeticCrsType};
use crate::{Ellipsoid, Error, GeocentricCoord};

const DEGREE: &str = "degree";
const METRE: &str = "metre";
const ADDITION: &str = "addition";
const GEOCENTRIC: &str = "geocentric";
const BILINEAR: &str = "bilinear";
const GEOCENTRIC_BILINEAR: &str = "geocentric_bilinear";
const HORIZONTAL: &str = "horizontal";
const VERTICAL: &str = "vertical";
const THREE_D: &str = "3d";

fn scanned_integer(text: &mut &str, width: usize) -> Option<i64> {
    // scanf's %d skips leading whitespace and reads a sign and digits up to the field width, the sign included
    *text = text.trim_start();
    let sign_length = usize::from(text.starts_with(['+', '-']));
    let digit_count = text[sign_length..]
        .bytes()
        .take(width.saturating_sub(sign_length))
        .take_while(u8::is_ascii_digit)
        .count();
    if digit_count == 0 {
        return None;
    }
    let (field, rest) = text.split_at(sign_length + digit_count);
    *text = rest;
    field.parse().ok()
}

fn scanned_date_time(date_time: &str) -> Option<[i64; 6]> {
    // sscanf with "%04d-%02d-%02dT%02d:%02d:%02dZ" converts six fields, and the trailing Z does not change the count
    const WIDTHS: [usize; 6] = [4, 2, 2, 2, 2, 2];
    const SEPARATORS: [char; 5] = ['-', '-', 'T', ':', ':'];
    let mut rest = date_time;
    let mut fields = [0; 6];
    for (index, width) in WIDTHS.into_iter().enumerate() {
        if index > 0 {
            rest = rest.strip_prefix(SEPARATORS[index - 1])?;
        }
        fields[index] = scanned_integer(&mut rest, width)?;
    }
    Some(fields)
}

fn decimal_year(date_time: &str) -> Result<f64, String> {
    // defmodel_impl.hpp Epoch gives an empty date-time year 0, and ISO8601ToDecimalYear counts leap years and not leap seconds
    if date_time.is_empty() {
        return Ok(0.0);
    }
    let invalid = || format!("Wrong formatting / invalid date-time for {date_time}");
    let [year, month, day, hour, minute, second] =
        scanned_date_time(date_time).ok_or_else(invalid)?;
    let in_range = year >= 1582
        && (1..=12).contains(&month)
        && (1..=31).contains(&day)
        && (0..24).contains(&hour)
        && (0..60).contains(&minute)
        && (0..61).contains(&second);
    if !in_range {
        return Err(invalid());
    }
    let leap_year = (year % 4 == 0 && year % 100 != 0) || year % 400 == 0;
    let month_lengths: [i64; 12] = if leap_year {
        [31, 29, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31]
    } else {
        [31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31]
    };
    if day > month_lengths[(month - 1) as usize] {
        return Err(invalid());
    }
    let day_in_year = day - 1 + month_lengths[..(month - 1) as usize].iter().sum::<i64>();
    let seconds_in_year = if leap_year {
        86400.0 * 366.0
    } else {
        86400.0 * 365.0
    };
    Ok(year as f64
        + (day_in_year * 86400 + hour * 3600 + minute * 60 + second) as f64 / seconds_in_year)
}

fn required<'a>(object: &'a Map<String, Value>, key: &str) -> Result<&'a Value, String> {
    object
        .get(key)
        .ok_or_else(|| format!("Missing \"{key}\" key"))
}

fn required_string<'a>(object: &'a Map<String, Value>, key: &str) -> Result<&'a str, String> {
    required(object, key)?
        .as_str()
        .ok_or_else(|| format!("The value of \"{key}\" should be a string"))
}

fn optional_string<'a>(object: &'a Map<String, Value>, key: &str) -> Result<&'a str, String> {
    match object.get(key) {
        None => Ok(""),
        Some(value) => value
            .as_str()
            .ok_or_else(|| format!("The value of \"{key}\" should be a string")),
    }
}

fn required_number(object: &Map<String, Value>, key: &str) -> Result<f64, String> {
    required(object, key)?
        .as_f64()
        .ok_or_else(|| format!("The value of \"{key}\" should be a number"))
}

fn required_object<'a>(
    object: &'a Map<String, Value>,
    key: &str,
) -> Result<&'a Map<String, Value>, String> {
    required(object, key)?
        .as_object()
        .ok_or_else(|| format!("The value of \"{key}\" should be a object"))
}

fn required_array<'a>(object: &'a Map<String, Value>, key: &str) -> Result<&'a Vec<Value>, String> {
    required(object, key)?
        .as_array()
        .ok_or_else(|| format!("The value of \"{key}\" should be a array"))
}

#[derive(Debug, Clone, Copy)]
struct SpatialExtent {
    // degrees for a geographic definition CRS, the projected CRS's units otherwise
    minimum_x: f64,
    minimum_y: f64,
    maximum_x: f64,
    maximum_y: f64,
}

impl SpatialExtent {
    fn parse(object: &Map<String, Value>) -> Result<Self, String> {
        // defmodel_impl.hpp SpatialExtent::parse
        if required_string(object, "type")? != "bbox" {
            return Err("unsupported type of extent".into());
        }
        let bounding_box = required_array(required_object(object, "parameters")?, "bbox")?;
        let numbers: Option<Vec<f64>> = bounding_box.iter().map(Value::as_f64).collect();
        let Some([minimum_x, minimum_y, maximum_x, maximum_y]) =
            numbers.and_then(|numbers| <[f64; 4]>::try_from(numbers).ok())
        else {
            return Err("bbox is not an array of 4 numeric elements".into());
        };
        Ok(Self {
            minimum_x,
            minimum_y,
            maximum_x,
            maximum_y,
        })
    }

    fn normalized(&self, is_geographic: bool) -> [f64; 4] {
        // defmodel.hpp SpatialExtent's minxNormalized and the others, radians for a geographic definition CRS
        let bounds = [
            self.minimum_x,
            self.minimum_y,
            self.maximum_x,
            self.maximum_y,
        ];
        if is_geographic {
            bounds.map(f64::to_radians)
        } else {
            bounds
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Fallback {
    Zero,
    Constant,
    Linear,
}

impl Fallback {
    fn parse(text: &str, key: &str) -> Result<Self, String> {
        match text {
            "zero" => Ok(Fallback::Zero),
            "constant" => Ok(Fallback::Constant),
            "linear" => Ok(Fallback::Linear),
            _ => Err(format!("Unsupported value for {key}")),
        }
    }
}

#[derive(Debug, Clone)]
enum TimeFunction {
    Constant,
    Velocity {
        reference_epoch: f64,
    },
    Step {
        step_epoch: f64,
    },
    ReverseStep {
        step_epoch: f64,
    },
    Piecewise {
        before_first: Fallback,
        after_last: Fallback,
        // epoch and scale factor
        model: Vec<(f64, f64)>,
    },
    Exponential {
        reference_epoch: f64,
        end_epoch: Option<f64>,
        relaxation_constant: f64,
        before_scale_factor: f64,
        initial_scale_factor: f64,
        final_scale_factor: f64,
    },
}

fn interpolated(first: (f64, f64), second: (f64, f64), epoch: f64) -> f64 {
    let ((first_epoch, first_factor), (second_epoch, second_factor)) = (first, second);
    (first_factor * (second_epoch - epoch) + second_factor * (epoch - first_epoch))
        / (second_epoch - first_epoch)
}

impl TimeFunction {
    fn parse(object: &Map<String, Value>) -> Result<Self, String> {
        // defmodel_impl.hpp Component::parse
        let function_type = required_string(object, "type")?;
        if function_type == "constant" {
            return Ok(TimeFunction::Constant);
        }
        let parameters = required_object(object, "parameters")?;
        let epoch = |key: &str| decimal_year(required_string(parameters, key)?);
        match function_type {
            "velocity" => Ok(TimeFunction::Velocity {
                reference_epoch: epoch("reference_epoch")?,
            }),
            "step" => Ok(TimeFunction::Step {
                step_epoch: epoch("step_epoch")?,
            }),
            "reverse_step" => Ok(TimeFunction::ReverseStep {
                step_epoch: epoch("step_epoch")?,
            }),
            "piecewise" => {
                let before_first =
                    Fallback::parse(required_string(parameters, "before_first")?, "before_first")?;
                let after_last =
                    Fallback::parse(required_string(parameters, "after_last")?, "afterLast")?;
                let model = required_array(parameters, "model")?
                    .iter()
                    .map(|element| {
                        let element = element
                            .as_object()
                            .ok_or("model[] element is not an object")?;
                        Ok((
                            decimal_year(required_string(element, "epoch")?)?,
                            required_number(element, "scale_factor")?,
                        ))
                    })
                    .collect::<Result<Vec<_>, String>>()?;
                Ok(TimeFunction::Piecewise {
                    before_first,
                    after_last,
                    model,
                })
            }
            "exponential" => {
                let relaxation_constant = required_number(parameters, "relaxation_constant")?;
                if relaxation_constant <= 0.0 {
                    return Err("Invalid value for relaxation_constant".into());
                }
                let end_epoch = match optional_string(parameters, "end_epoch")? {
                    "" => None,
                    text => Some(decimal_year(text)?),
                };
                Ok(TimeFunction::Exponential {
                    reference_epoch: epoch("reference_epoch")?,
                    end_epoch,
                    relaxation_constant,
                    before_scale_factor: required_number(parameters, "before_scale_factor")?,
                    initial_scale_factor: required_number(parameters, "initial_scale_factor")?,
                    final_scale_factor: required_number(parameters, "final_scale_factor")?,
                })
            }
            other => Err(format!("Unsupported type of time function: {other}")),
        }
    }

    fn evaluate_at(&self, epoch: f64) -> f64 {
        // the evaluateAt of defmodel_impl.hpp's time functions
        match self {
            TimeFunction::Constant => 1.0,
            TimeFunction::Velocity { reference_epoch } => epoch - reference_epoch,
            TimeFunction::Step { step_epoch } => {
                if epoch < *step_epoch {
                    0.0
                } else {
                    1.0
                }
            }
            TimeFunction::ReverseStep { step_epoch } => {
                if epoch < *step_epoch {
                    -1.0
                } else {
                    0.0
                }
            }
            TimeFunction::Piecewise {
                before_first,
                after_last,
                model,
            } => {
                let Some(&first) = model.first() else {
                    return 0.0;
                };
                if epoch < first.0 {
                    return match before_first {
                        Fallback::Zero => 0.0,
                        _ if *before_first == Fallback::Constant || model.len() == 1 => first.1,
                        _ if first.0 == model[1].0 => first.1,
                        _ => interpolated(first, model[1], epoch),
                    };
                }
                for pair in model.windows(2) {
                    if epoch < pair[1].0 {
                        return interpolated(pair[0], pair[1], epoch);
                    }
                }
                let last = model[model.len() - 1];
                match after_last {
                    Fallback::Zero => 0.0,
                    _ if *after_last == Fallback::Constant || model.len() == 1 => last.1,
                    _ if model[model.len() - 2].0 == last.0 => last.1,
                    _ => interpolated(model[model.len() - 2], last, epoch),
                }
            }
            TimeFunction::Exponential {
                reference_epoch,
                end_epoch,
                relaxation_constant,
                before_scale_factor,
                initial_scale_factor,
                final_scale_factor,
            } => {
                if epoch < *reference_epoch {
                    return *before_scale_factor;
                }
                let epoch = end_epoch.map_or(epoch, |end_epoch| epoch.min(end_epoch));
                initial_scale_factor
                    + (final_scale_factor - initial_scale_factor)
                        * (1.0 - (-(epoch - reference_epoch) / relaxation_constant).exp())
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum DisplacementType {
    None,
    Horizontal,
    Vertical,
    ThreeD,
}

struct Component {
    extent: SpatialExtent,
    displacement_type: DisplacementType,
    bilinear: bool,
    file_name: String,
    time_function: TimeFunction,
    // defmodel_impl.hpp ComponentEx's gridSet, opened the first time a point needs it
    grids: Mutex<Option<Arc<GenericShiftGridSet>>>,
}

impl Component {
    fn parse(value: &Value) -> Result<Self, String> {
        let object = value.as_object().ok_or("component is not an object")?;
        check_optional_strings(object, &["description"])?;
        let extent = SpatialExtent::parse(required_object(object, "extent")?)?;
        let displacement_type = match required_string(object, "displacement_type")? {
            "none" => DisplacementType::None,
            HORIZONTAL => DisplacementType::Horizontal,
            VERTICAL => DisplacementType::Vertical,
            THREE_D => DisplacementType::ThreeD,
            _ => return Err("Unsupported value for displacement_type".into()),
        };
        required_string(object, "uncertainty_type")?;
        for key in ["horizontal_uncertainty", "vertical_uncertainty"] {
            if object.get(key).is_some_and(|value| !value.is_number()) {
                return Err(format!("The value of \"{key}\" should be a number"));
            }
        }
        let spatial_model = required_object(object, "spatial_model")?;
        required_string(spatial_model, "type")?;
        check_optional_strings(spatial_model, &["md5_checksum"])?;
        let interpolation_method = required_string(spatial_model, "interpolation_method")?;
        if interpolation_method != BILINEAR && interpolation_method != GEOCENTRIC_BILINEAR {
            return Err("Unsupported value for interpolation_method".into());
        }
        Ok(Self {
            extent,
            displacement_type,
            bilinear: interpolation_method == BILINEAR,
            file_name: required_string(spatial_model, "filename")?.to_string(),
            time_function: TimeFunction::parse(required_object(object, "time_function")?)?,
            grids: Mutex::new(None),
        })
    }

    fn grids(&self) -> Result<Arc<GenericShiftGridSet>, Error> {
        let mut opened = self.grids.lock().unwrap();
        if let Some(grids) = opened.as_ref() {
            return Ok(Arc::clone(grids));
        }
        let grid = required_grid(&self.file_name)?;
        let grids = Arc::new(
            grid.file
                .generic_shift_grids(&grid.name)
                .map_err(|reason| {
                    Error::GridError(format!(
                        "grid {} cannot serve a deformation model: {reason}",
                        grid.name
                    ))
                })?,
        );
        *opened = Some(Arc::clone(&grids));
        Ok(grids)
    }
}

pub(super) struct MasterFile {
    definition_crs: String,
    horizontal_unit_is_degree: bool,
    is_addition: bool,
    extent: SpatialExtent,
    first_epoch: f64,
    last_epoch: f64,
    components: Vec<Component>,
}

impl MasterFile {
    pub(super) fn parse(value: &Value) -> Result<Self, String> {
        // defmodel_impl.hpp MasterFile::parse
        let object = value.as_object().ok_or("Not an object")?;
        required_string(object, "file_type")?;
        required_string(object, "format_version")?;
        check_optional_strings(
            object,
            &[
                "name",
                "version",
                "license",
                "description",
                "publication_date",
            ],
        )?;
        if let Some(authority) = object.get("authority") {
            let authority = authority.as_object().ok_or("authority is not a object")?;
            check_optional_strings(authority, &["name", "url", "address", "email"])?;
        }
        if let Some(links) = object.get("links") {
            let links = links.as_array().ok_or("links is not an array")?;
            for link in links {
                let link = link.as_object().ok_or("links[] item is not an object")?;
                check_optional_strings(link, &["href", "rel", "type", "title"])?;
            }
        }
        let source_crs = required_string(object, "source_crs")?;
        required_string(object, "target_crs")?;
        let definition_crs = required_string(object, "definition_crs")?;
        if source_crs != definition_crs {
            return Err("source_crs != definition_crs not currently supported".into());
        }
        check_optional_strings(object, &["reference_epoch", "uncertainty_reference_epoch"])?;
        let horizontal_offset_unit = optional_string(object, "horizontal_offset_unit")?;
        if !matches!(horizontal_offset_unit, "" | METRE | DEGREE) {
            return Err("Unsupported value for horizontal_offset_unit".into());
        }
        let vertical_offset_unit = optional_string(object, "vertical_offset_unit")?;
        if !matches!(vertical_offset_unit, "" | METRE) {
            return Err("Unsupported value for vertical_offset_unit".into());
        }
        check_optional_strings(
            object,
            &[
                "horizontal_uncertainty_type",
                "horizontal_uncertainty_unit",
                "vertical_uncertainty_type",
                "vertical_uncertainty_unit",
            ],
        )?;
        let horizontal_offset_method = optional_string(object, "horizontal_offset_method")?;
        if !matches!(horizontal_offset_method, "" | ADDITION | GEOCENTRIC) {
            return Err("Unsupported value for horizontal_offset_method".into());
        }
        let extent = SpatialExtent::parse(required_object(object, "extent")?)?;
        let time_extent = required_object(object, "time_extent")?;
        let first_epoch = decimal_year(required_string(time_extent, "first")?)?;
        let last_epoch = decimal_year(required_string(time_extent, "last")?)?;
        let mut components = Vec::new();
        for component_value in required_array(object, "components")? {
            let component = Component::parse(component_value)?;
            let horizontal = matches!(
                component.displacement_type,
                DisplacementType::Horizontal | DisplacementType::ThreeD
            );
            let vertical = matches!(
                component.displacement_type,
                DisplacementType::Vertical | DisplacementType::ThreeD
            );
            if horizontal && horizontal_offset_unit.is_empty() {
                return Err("horizontal_offset_unit should be defined as there is a component with displacement_type = horizontal/3d".into());
            }
            if horizontal && horizontal_offset_method.is_empty() {
                return Err("horizontal_offset_method should be defined as there is a component with displacement_type = horizontal/3d".into());
            }
            if vertical && vertical_offset_unit.is_empty() {
                return Err("vertical_offset_unit should be defined as there is a component with displacement_type = vertical/3d".into());
            }
            if horizontal_offset_unit == DEGREE && !component.bilinear {
                return Err("horizontal_offset_unit = degree can only be used with interpolation_method = bilinear".into());
            }
            components.push(component);
        }
        if horizontal_offset_unit == DEGREE && horizontal_offset_method != ADDITION {
            return Err(
                "horizontal_offset_unit = degree can only be used with horizontal_offset_method = addition"
                    .into(),
            );
        }
        Ok(Self {
            definition_crs: definition_crs.to_string(),
            horizontal_unit_is_degree: horizontal_offset_unit == DEGREE,
            is_addition: horizontal_offset_method == ADDITION,
            extent,
            first_epoch,
            last_epoch,
            components,
        })
    }

    #[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
    pub(super) fn component_file_names(&self) -> impl Iterator<Item = &str> {
        self.components
            .iter()
            .map(|component| component.file_name.as_str())
    }
}

fn is_geographic_crs(definition: &str) -> bool {
    // defmodel.cpp EvaluatorIface::isGeographicCRS, where a definition proj cannot build counts as geographic
    let code = definition
        .strip_prefix("EPSG:")
        .and_then(|code| code.parse::<u32>().ok());
    // TODO: without the registry crs_definition is None for every code, so a projected definition_crs is evaluated as geographic
    let Some(definition) = code.and_then(registry::crs_definition) else {
        return true;
    };
    matches!(
        definition.kind,
        CrsDefinitionKind::Geodetic {
            geodetic_type: GeodeticCrsType::Geographic2D | GeodeticCrsType::Geographic3D,
            ..
        }
    )
}

fn bounding_box_check(
    x: &mut f64,
    y: &mut f64,
    for_inverse: bool,
    [minimum_x, minimum_y, maximum_x, maximum_y]: [f64; 4],
    epsilon: f64,
    inverse_margin: f64,
) -> bool {
    // defmodel_impl.hpp bboxCheck, which clamps a point slightly outside to the edge during the inverse iterations
    let inside = *x >= minimum_x - epsilon
        && *x <= maximum_x + epsilon
        && *y >= minimum_y - epsilon
        && *y <= maximum_y + epsilon;
    if inside {
        return true;
    }
    if !for_inverse {
        return false;
    }
    let clamp = |value: &mut f64, minimum: f64, maximum: f64| {
        if *value >= minimum - epsilon && *value <= maximum + epsilon {
            return true;
        }
        if *value > minimum - inverse_margin && *value < minimum {
            *value = minimum;
            return true;
        }
        if *value < maximum + inverse_margin && *value > maximum {
            *value = maximum;
            return true;
        }
        false
    };
    let x_ok = clamp(x, minimum_x, maximum_x);
    let y_ok = clamp(y, minimum_y, maximum_y);
    x_ok && y_ok
}

fn horizontal_bands(
    grids: &GenericShiftGridSet,
    index: usize,
    expected_unit: &str,
) -> Result<[usize; 2], String> {
    // defmodel.cpp Grid::checkHorizontal
    let grid = &grids.grids[index];
    let band_count = grid.raster.band_count();
    if band_count < 2 {
        return Err(format!("grid {} has not enough samples", grids.name));
    }
    let mut bands = [0, 1];
    let (mut found_east, mut found_north, mut described) = (false, false, false);
    for band in 0..band_count {
        let description = grid.metadata_item("DESCRIPTION", Some(band));
        match description {
            Some("east_offset") => {
                bands[0] = band;
                found_east = true;
            }
            Some("north_offset") => {
                bands[1] = band;
                found_north = true;
            }
            _ => {}
        }
        described |= description.is_some_and(|description| !description.is_empty());
    }
    if described && !(found_east && found_north) {
        return Err(format!(
            "grid {} : Found band description, but not the ones expected",
            grids.name
        ));
    }
    let unit = grid.metadata_item("UNITTYPE", Some(bands[0]));
    if unit.is_some_and(|unit| !unit.is_empty() && unit != expected_unit) {
        return Err(format!(
            "grid {} : Only unit={expected_unit} currently handled for this mode",
            grids.name
        ));
    }
    Ok(bands)
}

fn vertical_band(grids: &GenericShiftGridSet, index: usize) -> Result<usize, String> {
    // defmodel.cpp Grid::getZOffset
    let grid = &grids.grids[index];
    let band_count = grid.raster.band_count();
    let mut band = 2;
    if band_count == 1 {
        band = 0;
    } else if band_count < 3 {
        return Err(format!("grid {} has not enough samples", grids.name));
    }
    let (mut found, mut described) = (false, false);
    for candidate in 0..band_count {
        let description = grid.metadata_item("DESCRIPTION", Some(candidate));
        if description == Some("vertical_offset") {
            band = candidate;
            found = true;
        }
        described |= description.is_some_and(|description| !description.is_empty());
    }
    if described && !found {
        return Err(format!(
            "grid {} : Found band description, but not the ones expected",
            grids.name
        ));
    }
    let unit = grid.metadata_item("UNITTYPE", Some(band));
    if unit.is_some_and(|unit| !unit.is_empty() && unit != METRE) {
        return Err(format!(
            "grid {} : Only unit=metre currently handled for this mode",
            grids.name
        ));
    }
    Ok(band)
}

struct Cell {
    // node indices of the lower left corner, grid row 0 at the south edge
    column: usize,
    row: usize,
    fraction_x: f64,
    // bilinear weights of the four corners: lower left, upper left, lower right, upper right
    weights: [f64; 4],
}

impl Cell {
    fn corners(&self) -> [(usize, usize); 4] {
        [
            (self.column, self.row),
            (self.column, self.row + 1),
            (self.column + 1, self.row),
            (self.column + 1, self.row + 1),
        ]
    }

    fn interpolate(&self, values: [f64; 4]) -> f64 {
        // defmodel_impl.hpp sums the corners in the order 00, 01, 10, 11
        values[0] * self.weights[0]
            + values[1] * self.weights[1]
            + values[2] * self.weights[2]
            + values[3] * self.weights[3]
    }
}

fn corner_values(
    grids: &GenericShiftGridSet,
    index: usize,
    cell: &Cell,
    band: usize,
) -> Result<[f64; 4], Error> {
    let mut reader = grids.grids[index].raster.block_reader();
    let mut values = [0.0; 4];
    for (value, (column, row)) in values.iter_mut().zip(cell.corners()) {
        let [stored] = reader.values([band], column, row)?;
        *value = f64::from(stored);
    }
    Ok(values)
}

fn geocentric_bilinear(
    grids: &GenericShiftGridSet,
    index: usize,
    cell: &Cell,
    east: [f64; 4],
    north: [f64; 4],
) -> [f64; 3] {
    // defmodel_impl.hpp GridEx::getBilinearGeocentric, the corner offsets as geocentric ones relative to the cell's middle meridian
    let extent = &grids.grids[index].raster.extent;
    let half_resolution_x = extent.resolution_x / 2.0;
    let (sin_half_resolution_x, cos_half_resolution_x) = half_resolution_x.sin_cos();
    let (sin_resolution_y, cos_resolution_y) = extent.resolution_y.sin_cos();
    let y0 = extent.south + cell.row as f64 * extent.resolution_y;
    let (sin_phi0, cos_phi0) = y0.sin_cos();
    let sin_phi1 = sin_phi0 * cos_resolution_y + cos_phi0 * sin_resolution_y;
    let cos_phi1 = cos_phi0 * cos_resolution_y - sin_phi0 * sin_resolution_y;
    let corner_frames = [
        (-sin_half_resolution_x, sin_phi0, cos_phi0),
        (-sin_half_resolution_x, sin_phi1, cos_phi1),
        (sin_half_resolution_x, sin_phi0, cos_phi0),
        (sin_half_resolution_x, sin_phi1, cos_phi1),
    ];
    let mut geocentric = [[0.0; 3]; 4];
    for (corner, (sin_lambda, sin_phi, cos_phi)) in corner_frames.into_iter().enumerate() {
        let cos_lambda = cos_half_resolution_x;
        let north_sin_phi = north[corner] * sin_phi;
        geocentric[corner] = [
            -east[corner] * sin_lambda - north_sin_phi * cos_lambda,
            east[corner] * cos_lambda - north_sin_phi * sin_lambda,
            north[corner] * cos_phi,
        ];
    }
    [0, 1, 2].map(|axis| {
        cell.weights[0] * geocentric[0][axis]
            + cell.weights[1] * geocentric[1][axis]
            + cell.weights[2] * geocentric[2][axis]
            + cell.weights[3] * geocentric[3][axis]
    })
}

pub struct DeformationModel {
    file_name: String,
    master: Arc<MasterFile>,
    a: f64,
    b: f64,
    eccentricity_squared: f64,
    // defmodel.cpp's cart step, on the step's ellipsoid
    cart: GeocentricConversion,
    is_geographic: bool,
}

fn projected_incompatibility(master: &MasterFile) -> Option<&'static str> {
    // defmodel_impl.hpp's Evaluator constructor raises for these with a projected definition CRS, in this order
    if master.horizontal_unit_is_degree {
        return Some("horizontal_offset_unit = degree");
    }
    if !master.is_addition {
        return Some("horizontal_offset_method = geocentric");
    }
    if master
        .components
        .iter()
        .any(|component| !component.bilinear)
    {
        return Some("interpolation_method = geocentric_bilinear");
    }
    None
}

impl DeformationModel {
    pub(super) fn new(
        file_name: &str,
        master: Arc<MasterFile>,
        ellipsoid: &Ellipsoid,
    ) -> Result<Self, Error> {
        // defmodel_impl.hpp's Evaluator constructor
        let is_geographic = is_geographic_crs(&master.definition_crs);
        let incompatibility = projected_incompatibility(&master).filter(|_| !is_geographic);
        if let Some(incompatibility) = incompatibility {
            return Err(Error::GridError(format!(
                "deformation model {file_name}: definition_crs = projected CRS and {incompatibility} are incompatible"
            )));
        }
        let b = ellipsoid.b();
        Ok(Self {
            file_name: file_name.to_string(),
            master,
            a: ellipsoid.a,
            b,
            eccentricity_squared: 1.0 - (b * b) / (ellipsoid.a * ellipsoid.a),
            cart: GeocentricConversion::new(ellipsoid)?,
            is_geographic,
        })
    }

    pub fn is_geographic(&self) -> bool {
        self.is_geographic
    }

    fn outside(&self, x: f64, y: f64, epoch: f64) -> Error {
        Error::GridError(format!(
            "deformation model {} does not cover {x} {y} at epoch {epoch}",
            self.file_name
        ))
    }

    fn forward_at(
        &self,
        input: [f64; 3],
        epoch: f64,
        for_inverse: bool,
    ) -> Result<[f64; 3], Error> {
        // defmodel_impl.hpp Evaluator::forward
        let [mut x, mut y, z] = input;
        let mut output = input;
        let is_geographic = self.is_geographic;
        let epsilon = if is_geographic { 1e-10 } else { 1e-5 };
        let master = &*self.master;
        let model_extent = master.extent.normalized(is_geographic);
        while is_geographic && x < model_extent[0] - epsilon {
            x += 2.0 * PI;
        }
        while is_geographic && x > model_extent[2] + epsilon {
            x -= 2.0 * PI;
        }
        let model_margin = if is_geographic {
            0.1_f64.to_radians()
        } else {
            10000.0
        };
        if !bounding_box_check(
            &mut x,
            &mut y,
            for_inverse,
            model_extent,
            epsilon,
            model_margin,
        ) {
            return Err(self.outside(input[0], input[1], epoch));
        }
        if epoch < master.first_epoch || epoch > master.last_epoch {
            return Err(self.outside(input[0], input[1], epoch));
        }

        let (mut delta_lambda, mut delta_phi) = (0.0, 0.0);
        let (mut delta_east, mut delta_north) = (0.0, 0.0);
        let mut delta_z = 0.0;
        let mut sin_cos_phi: Option<(f64, f64)> = None;
        for component in &master.components {
            if component.displacement_type == DisplacementType::None {
                continue;
            }
            let extent = component.extent.normalized(is_geographic);
            let (mut grid_x, mut grid_y) = (x, y);
            if !bounding_box_check(&mut grid_x, &mut grid_y, for_inverse, extent, epsilon, 0.0) {
                continue;
            }
            grid_x = grid_x.max(extent[0]).min(extent[2]);
            grid_y = grid_y.max(extent[1]).min(extent[3]);
            let time_factor = component.time_function.evaluate_at(epoch);
            if time_factor == 0.0 {
                continue;
            }
            let grids = component.grids()?;
            let Some(index) = grids.grid_at(
                None,
                LambdaPhi {
                    lambda: grid_x,
                    phi: grid_y,
                },
            ) else {
                continue;
            };
            let raster = &grids.grids[index].raster;
            if raster.width < 2 || raster.height < 2 {
                return Err(Error::GridError(format!(
                    "grid {} of deformation model {} has fewer than 2 nodes along an axis",
                    component.file_name, self.file_name
                )));
            }
            let extent = &raster.extent;
            let position_x = (grid_x - extent.west) / extent.resolution_x;
            let position_y = (grid_y - extent.south) / extent.resolution_y;
            let outside_grid = position_x < -epsilon
                || position_y < -epsilon
                || position_x + 1.0 >= raster.width as f64 + epsilon
                || position_y + 1.0 >= raster.height as f64 + epsilon;
            if outside_grid {
                continue;
            }
            // defmodel_impl.hpp truncates the position toward zero
            let column = (position_x.trunc() as usize).min(raster.width - 2);
            let row = (position_y.trunc() as usize).min(raster.height - 2);
            let fraction_x = position_x - column as f64;
            let fraction_y = position_y - row as f64;
            let cell = Cell {
                column,
                row,
                fraction_x,
                weights: [
                    (1.0 - fraction_x) * (1.0 - fraction_y),
                    (1.0 - fraction_x) * fraction_y,
                    fraction_x * (1.0 - fraction_y),
                    fraction_x * fraction_y,
                ],
            };
            let vertical_offset = || -> Result<f64, Error> {
                let band = vertical_band(&grids, index).map_err(Error::GridError)?;
                Ok(cell.interpolate(corner_values(&grids, index, &cell, band)?))
            };
            if component.displacement_type == DisplacementType::Vertical {
                delta_z += time_factor * vertical_offset()?;
                continue;
            }
            let expected_unit = if master.horizontal_unit_is_degree {
                DEGREE
            } else {
                METRE
            };
            let [east_band, north_band] =
                horizontal_bands(&grids, index, expected_unit).map_err(Error::GridError)?;
            let east = corner_values(&grids, index, &cell, east_band)?;
            let north = corner_values(&grids, index, &cell, north_band)?;
            if component.displacement_type == DisplacementType::ThreeD {
                delta_z += time_factor * vertical_offset()?;
            }
            if master.horizontal_unit_is_degree {
                // defmodel.cpp Grid::getLongLatOffset turns the grid's degrees into radians
                delta_lambda += time_factor * cell.interpolate(east.map(f64::to_radians));
                delta_phi += time_factor * cell.interpolate(north.map(f64::to_radians));
            } else if component.bilinear {
                delta_east += time_factor * cell.interpolate(east);
                delta_north += time_factor * cell.interpolate(north);
            } else {
                let [geocentric_x, geocentric_y, geocentric_z] =
                    geocentric_bilinear(&grids, index, &cell, east, north);
                let (sin_phi, cos_phi) = *sin_cos_phi.get_or_insert_with(|| y.sin_cos());
                let lambda_from_cell_middle = (cell.fraction_x - 0.5) * extent.resolution_x;
                // defmodel_impl.hpp uses small angle sines and cosines for cells under one degree wide
                let small_resolution_x = extent.resolution_x < 1.0_f64.to_radians();
                let (sin_lambda, cos_lambda) = if small_resolution_x {
                    let squared = lambda_from_cell_middle * lambda_from_cell_middle;
                    (
                        lambda_from_cell_middle * (1.0 - (1.0 / 6.0) * squared),
                        1.0 - 0.5 * squared,
                    )
                } else {
                    lambda_from_cell_middle.sin_cos()
                };
                delta_east +=
                    time_factor * (-geocentric_x * sin_lambda + geocentric_y * cos_lambda);
                delta_north += time_factor
                    * ((-geocentric_x * cos_lambda - geocentric_y * sin_lambda) * sin_phi
                        + geocentric_z * cos_phi);
            }
        }

        if master.horizontal_unit_is_degree {
            output[0] += delta_lambda;
            output[1] += delta_phi;
        } else if master.is_addition && !is_geographic {
            output[0] += delta_east;
            output[1] += delta_north;
        } else if master.is_addition {
            // defmodel_impl.hpp DeltaEastingNorthingToLongLat
            let cos_phi = sin_cos_phi.map_or_else(|| y.cos(), |(_, cos_phi)| cos_phi);
            let one_minus_x = self.eccentricity_squared * (1.0 - cos_phi * cos_phi);
            let x_factor = 1.0 - one_minus_x;
            let square_root = x_factor.sqrt();
            output[0] += delta_east * square_root / (self.a * cos_phi);
            output[1] += delta_north * self.a * square_root * x_factor / (self.b * self.b);
        } else {
            let (sin_phi, cos_phi) = sin_cos_phi.unwrap_or_else(|| y.sin_cos());
            let (sin_lambda, cos_lambda) = x.sin_cos();
            let north_sin_phi = delta_north * sin_phi;
            let geocentric = self.cart.forward(GeodeticCoord {
                longitude: x,
                latitude: y,
                height: 0.0,
            })?;
            let shifted = self.cart.inverse(GeocentricCoord {
                x: geocentric.x - delta_east * sin_lambda - north_sin_phi * cos_lambda,
                y: geocentric.y + delta_east * cos_lambda - north_sin_phi * sin_lambda,
                z: geocentric.z + delta_north * cos_phi,
            });
            output[0] = shifted.longitude;
            output[1] = shifted.latitude;
        }
        output[2] = z + delta_z;
        Ok(output)
    }

    pub fn forward(&self, point: [f64; 3], epoch: f64) -> Result<[f64; 3], Error> {
        self.forward_at(point, epoch, false)
    }

    pub fn inverse(&self, point: [f64; 3], epoch: f64) -> Result<[f64; 3], Error> {
        // defmodel_impl.hpp Evaluator::inverse, ten forward passes at most
        let mut output = point;
        for _ in 0..10 {
            let shifted = self.forward_at(output, epoch, true)?;
            let differences = [0, 1, 2].map(|axis| shifted[axis] - point[axis]);
            for (value, difference) in output.iter_mut().zip(differences) {
                *value -= difference;
            }
            if differences[0].abs().max(differences[1].abs()) < 1e-12 && differences[2].abs() < 1e-3
            {
                return Ok(output);
            }
        }
        Err(Error::GridError(format!(
            "inverse of deformation model {} did not converge at {} {} at epoch {epoch}",
            self.file_name, point[0], point[1]
        )))
    }
}

#[cfg(test)]
mod tests {
    // the models are PROJ 9.9.0's data/tests/simple_model_*.json, and the cases its test/gie/defmodel.gie and test/unit/test_defmodel.cpp
    use std::path::Path;

    use serde_json::json;

    use super::*;
    use crate::horizontal_shift_grid::{deformation_model, register_from_directory};

    const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/proj-gie");
    // cct -d 12 prints twelve decimals of a degree
    const DEGREE_TOLERANCE: f64 = 1e-10;

    fn model(file_name: &str) -> DeformationModel {
        register_from_directory(Path::new(FIXTURES), file_name).unwrap();
        deformation_model(file_name, &Ellipsoid::GRS80).unwrap()
    }

    fn radians([longitude, latitude, height]: [f64; 3]) -> [f64; 3] {
        [longitude.to_radians(), latitude.to_radians(), height]
    }

    fn assert_degrees_close(actual: [f64; 3], expected: [f64; 3], tolerance: f64) {
        // cct wraps the output longitude into -180 to 180 degrees
        let longitude_difference =
            (actual[0].to_degrees() - expected[0] + 180.0).rem_euclid(360.0) - 180.0;
        assert!(
            longitude_difference.abs() < tolerance
                && (actual[1].to_degrees() - expected[1]).abs() < tolerance
                && (actual[2] - expected[2]).abs() < 1e-4,
            "{:?} is not {expected:?}",
            [actual[0].to_degrees(), actual[1].to_degrees(), actual[2]]
        );
    }

    fn assert_runs_as_cct(file_name: &str, input: [f64; 3], expected: [f64; 3], tolerance: f64) {
        let model = model(file_name);
        let forward = model.forward(radians(input), 2020.0).unwrap();
        assert_degrees_close(forward, expected, tolerance);
        assert_degrees_close(model.inverse(forward, 2020.0).unwrap(), input, tolerance);
    }

    #[test]
    fn degree_offsets_run_as_cct() {
        // printf '2 49 30 2020\n' | PROJ_DATA=/usr/share/proj:<PROJ 9.9.0>/data cct -d 12 +proj=defmodel +model=tests/simple_model_degree_horizontal.json, and the same with simple_model_degree_3d.json
        assert_runs_as_cct(
            "tests/simple_model_degree_horizontal.json",
            [2.0, 49.0, 30.0],
            [3.0, 51.0, 30.0],
            DEGREE_TOLERANCE,
        );
        assert_runs_as_cct(
            "tests/simple_model_degree_3d.json",
            [2.0, 49.0, 30.0],
            [3.0, 51.0, 33.0],
            DEGREE_TOLERANCE,
        );
    }

    #[test]
    fn metre_offsets_add_and_add_geocentrically_as_cct() {
        // printf '2 49 30 2020\n10 20 30 2020\n' | PROJ_DATA=/usr/share/proj:<PROJ 9.9.0>/data cct -d 12 +proj=defmodel +model=tests/simple_model_metre_3d.json, and the same with simple_model_metre_3d_geocentric.json
        let cases = [
            (
                "tests/simple_model_metre_3d.json",
                [
                    [2.000013666468, 49.000017984037, 33.0],
                    [10.000009555928, 20.000018066148, 33.0],
                ],
            ),
            (
                "tests/simple_model_metre_3d_geocentric.json",
                [
                    [2.000013666473, 49.000017984036, 33.0],
                    [10.000009555929, 20.000018066147, 33.0],
                ],
            ),
        ];
        for (file_name, expected) in cases {
            for (input, expected) in [[2.0, 49.0, 30.0], [10.0, 20.0, 30.0]]
                .into_iter()
                .zip(expected)
            {
                assert_runs_as_cct(file_name, input, expected, DEGREE_TOLERANCE);
            }
        }
    }

    #[test]
    fn vertical_offsets_wrap_the_longitude_into_the_model_extent_as_cct() {
        // printf '2 49 30 2020\n362 49 30 2020\n' | PROJ_DATA=/usr/share/proj:<PROJ 9.9.0>/data cct -d 12 +proj=defmodel +model=tests/simple_model_metre_vertical.json
        assert_runs_as_cct(
            "tests/simple_model_metre_vertical.json",
            [2.0, 49.0, 30.0],
            [2.0, 49.0, 33.0],
            DEGREE_TOLERANCE,
        );
        let wrapped = model("tests/simple_model_metre_vertical.json")
            .forward(radians([362.0, 49.0, 30.0]), 2020.0)
            .unwrap();
        assert_degrees_close(wrapped, [2.0, 49.0, 33.0], DEGREE_TOLERANCE);
        // printf '165.9 -37.3 10 2020\n' | PROJ_DATA=/usr/share/proj:<PROJ 9.9.0>/data cct -d 12 +proj=defmodel +model=tests/simple_model_wrap_east.json, and the same with simple_model_wrap_west.json
        for file_name in [
            "tests/simple_model_wrap_east.json",
            "tests/simple_model_wrap_west.json",
        ] {
            let shifted = model(file_name)
                .forward(radians([165.9, -37.3, 10.0]), 2020.0)
                .unwrap();
            assert_degrees_close(shifted, [165.9, -37.3, 10.452500000596], DEGREE_TOLERANCE);
        }
    }

    #[test]
    fn geocentric_bilinear_interpolation_runs_as_cct_at_the_pole() {
        // printf '20 -90 15 2020\n120 -90 15 2020\n235 -89.5 15 2020\n45 -89.5 15 2020\n' | PROJ_DATA=/usr/share/proj:<PROJ 9.9.0>/data cct -d 10 +proj=defmodel +model=tests/simple_model_polar.json
        let model = model("tests/simple_model_polar.json");
        let cases = [
            ([20.0, -90.0, 15.0], [27.4743245365, -89.9999747721, 18.0]),
            ([120.0, -90.0, 15.0], [27.4737934098, -89.9999747718, 18.0]),
            (
                [235.0, -89.5, 15.0],
                [-124.9986638529, -89.5000223709, 17.375],
            ),
            (
                [45.0, -89.5, 15.0],
                [44.9991295641, -89.4999759436, 18.546875],
            ),
        ];
        for (input, expected) in cases {
            let forward = model.forward(radians(input), 2020.0).unwrap();
            assert_degrees_close(forward, expected, 1e-9);
        }
        let forward = model.forward(radians([45.0, -89.5, 15.0]), 2020.0).unwrap();
        assert_degrees_close(
            model.inverse(forward, 2020.0).unwrap(),
            [45.0, -89.5, 15.0],
            1e-9,
        );
    }

    #[test]
    fn exponential_time_function_evaluates_as_proj() {
        // test_defmodel.cpp evaluate_exponential
        let parameters = json!({
            "type": "exponential",
            "parameters": {
                "reference_epoch": "2000-01-01T00:00:00Z",
                "end_epoch": "2001-01-01T00:00:00Z",
                "relaxation_constant": 2.0,
                "before_scale_factor": 0.0,
                "initial_scale_factor": 1.0,
                "final_scale_factor": 3.0,
            },
        });
        let function = TimeFunction::parse(parameters.as_object().unwrap()).unwrap();
        let after = |years: f64| 1.0 + (3.0 - 1.0) * (1.0 - (-years / 2.0).exp());
        assert_eq!(function.evaluate_at(1999.99), 0.0);
        assert_eq!(function.evaluate_at(2000.00), 1.0);
        assert_eq!(function.evaluate_at(2000.50), after(2000.50 - 2000.00));
        assert_eq!(function.evaluate_at(2001.00), after(2001.00 - 2000.00));
        assert_eq!(function.evaluate_at(2002.00), after(2001.00 - 2000.00));
    }

    #[test]
    fn date_times_parse_with_sscanf_leniency() {
        // ISO8601ToDecimalYear reads six fields with sscanf, which takes one-digit fields and ignores the trailing Z, and Epoch gives an empty date-time year 0
        assert_eq!(decimal_year("2000-1-1T0:0:0").unwrap(), 2000.0);
        assert_eq!(decimal_year("2000-01-01T00:00:00").unwrap(), 2000.0);
        assert_eq!(decimal_year("").unwrap(), 0.0);
        assert_eq!(decimal_year("2001-07-02T12:00:00Z").unwrap(), 2001.5);
        for invalid in [
            "2000/01/01T00:00:00Z",
            "1581-01-01T00:00:00Z",
            "2001-02-29T00:00:00Z",
        ] {
            assert!(decimal_year(invalid).is_err(), "{invalid}");
        }
    }

    #[test]
    fn descriptive_members_of_the_wrong_type_are_refused() {
        // MasterFile::parse checks the types of authority, links and a component's horizontal_uncertainty
        let content: Value = serde_json::from_slice(
            &std::fs::read(Path::new(FIXTURES).join("tests/simple_model_degree_3d.json")).unwrap(),
        )
        .unwrap();
        assert!(MasterFile::parse(&content).is_ok());
        let changes = [
            ("/authority", json!("EPSG")),
            ("/links", json!({})),
            ("/components/0/horizontal_uncertainty", json!("1 m")),
        ];
        for (pointer, value) in changes {
            let mut changed = content.clone();
            if let Some(member) = changed.pointer_mut(pointer) {
                *member = value;
            } else {
                let (parent, key) = pointer.rsplit_once('/').unwrap();
                changed
                    .pointer_mut(parent)
                    .and_then(Value::as_object_mut)
                    .unwrap()
                    .insert(key.to_string(), value);
            }
            assert!(MasterFile::parse(&changed).is_err(), "{pointer}");
        }
    }
}
