use std::collections::HashMap;
use std::f64::consts::{PI, TAU};

use crate::{
    AngleNotation, AzimuthReference, CentringErrors, CoordinateConstraint, Direction,
    DirectionNotation, Error, LengthUnit, Measurement, Network, Observation, Station,
    StationCoordinate, StationPosition, Weight, parse_angle,
};

mod adjustment;
mod zenith_reduction;

pub use adjustment::{DescribedObservation, SideshotPoint, StarNetAdjustment};
use zenith_reduction::reduced_sight;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StarNetDimensions {
    Two,
    Three,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DistanceError {
    pub constant: f64,
    pub parts_per_million: f64,
}

impl DistanceError {
    pub(crate) fn standard_error(&self, length: f64) -> f64 {
        self.constant.hypot(self.parts_per_million * 1e-6 * length)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct InstrumentErrors {
    pub angle_radians: Option<f64>,
    pub direction_radians: Option<f64>,
    pub azimuth_radians: Option<f64>,
    pub zenith_radians: Option<f64>,
    pub distance: Option<DistanceError>,
    pub levelling_per_root_section: Option<f64>,
    pub centring: CentringErrors,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StarNetProject {
    pub unit: LengthUnit,
    pub dimensions: StarNetDimensions,
    pub instrument: InstrumentErrors,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Sideshot {
    pub line: usize,
    pub name: String,
    pub at: usize,
    pub backsight: usize,
    pub clockwise_radians: f64,
    pub distance: f64,
    pub rise: Option<f64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct StarNetFile {
    pub network: Network,
    pub observation_lines: Vec<usize>,
    pub sideshots: Vec<Sideshot>,
}

#[derive(Clone, Copy, PartialEq)]
enum AngleUnits {
    DegreesMinutesSeconds,
    Gons,
}

const FEET_PER_MILE: f64 = 5280.0;
const METRES_PER_KILOMETRE: f64 = 1000.0;

fn level_section_metres(unit: LengthUnit) -> f64 {
    if unit.is_foot() {
        FEET_PER_MILE * unit.metres()
    } else {
        METRES_PER_KILOMETRE
    }
}

#[derive(Clone, Copy)]
enum LevelError {
    PerRootLength { error: f64, section_length: f64 },
    PerRootTurn { error: f64 },
}

#[derive(Clone, Copy)]
enum MeasuredField {
    Angle,
    Direction,
    Azimuth,
    Zenith,
    Distance { length: f64 },
}

#[derive(Clone, Copy)]
struct FieldWeight {
    weight: Weight,
    centring: CentringErrors,
}

struct Shot {
    turned: FieldWeight,
    distance: f64,
    distance_weight: FieldWeight,
    rise: Option<(f64, Weight)>,
}

#[derive(Clone, Copy)]
enum SightLine {
    Station(usize),
    Bearing(Direction),
}

struct TraverseCourse {
    line: usize,
    at: usize,
    clockwise_radians: f64,
    shot: Shot,
}

struct OpenTraverse {
    line: usize,
    backsight: SightLine,
    course: Option<TraverseCourse>,
}

struct OpenDirectionSet {
    line: usize,
    set: usize,
}

struct Reader {
    project: StarNetProject,
    line: usize,
    line_dimensions: StarNetDimensions,
    unit: LengthUnit,
    angle_units: AngleUnits,
    gon_error_radians: f64,
    easting_first: bool,
    backsight_first: bool,
    level_error: Option<LevelError>,
    network: Network,
    station_indexes: HashMap<String, usize>,
    observation_lines: Vec<usize>,
    sideshots: Vec<Sideshot>,
    traverse: Option<OpenTraverse>,
    direction_set: Option<OpenDirectionSet>,
}

const GON_RADIANS: f64 = PI / 200.0;
const MILLIGON_RADIANS: f64 = GON_RADIANS / 1000.0;
const CENTESIMAL_SECOND_RADIANS: f64 = GON_RADIANS / 10_000.0;
const SECOND_RADIANS: f64 = PI / 648_000.0;

fn number(text: &str) -> Result<f64, String> {
    text.parse::<f64>()
        .ok()
        .filter(|value| value.is_finite())
        .ok_or_else(|| format!("{text:?} is not a number"))
}

fn text_error(error: Error) -> String {
    error.to_string()
}

fn station_names<const COUNT: usize>(text: &str) -> Result<[&str; COUNT], String> {
    let names: Vec<&str> = text.split('-').collect();
    <[&str; COUNT]>::try_from(names)
        .ok()
        .filter(|names| names.iter().all(|name| !name.is_empty()))
        .ok_or_else(|| format!("{text:?} is not {COUNT} station names with dashes between them"))
}

fn exactly<'a, const COUNT: usize>(
    fields: &[&'a str],
    wanted: &str,
) -> Result<[&'a str; COUNT], String> {
    <[&str; COUNT]>::try_from(fields).map_err(|_| format!("this line needs {wanted}"))
}

fn split_fields<'a, 'b, const COUNT: usize>(
    fields: &'b [&'a str],
    wanted: &str,
) -> Result<([&'a str; COUNT], &'b [&'a str]), String> {
    let (values, rest) = fields
        .split_at_checked(COUNT)
        .ok_or_else(|| format!("this line needs {wanted}"))?;
    Ok((exactly(values, wanted)?, rest))
}

fn error_codes(fields: &[&str], count: usize) -> Result<Option<Vec<String>>, String> {
    if fields.is_empty() {
        return Ok(None);
    }
    let codes: Vec<String> = fields
        .iter()
        .flat_map(|field| {
            if field.chars().all(|code| "!*&".contains(code)) {
                field.chars().map(String::from).collect()
            } else {
                vec![field.to_string()]
            }
        })
        .collect();
    if codes.len() != count {
        return Err(format!(
            "{} standard errors are given for {count} values",
            codes.len()
        ));
    }
    Ok(Some(codes))
}

fn standard_error(text: &str) -> Result<f64, String> {
    number(text)
        .ok()
        .filter(|error| *error > 0.0)
        .ok_or_else(|| format!("{text:?} is not a standard error above zero, !, * or &"))
}

impl Reader {
    fn new(project: StarNetProject) -> Self {
        let mut reader = Self {
            project,
            line: 0,
            line_dimensions: project.dimensions,
            unit: project.unit,
            angle_units: AngleUnits::DegreesMinutesSeconds,
            gon_error_radians: MILLIGON_RADIANS,
            easting_first: false,
            backsight_first: false,
            level_error: None,
            network: Network {
                metres_per_unit: project.unit.metres(),
                stations: Vec::new(),
                direction_set_stations: Vec::new(),
                observations: Vec::new(),
            },
            station_indexes: HashMap::new(),
            observation_lines: Vec::new(),
            sideshots: Vec::new(),
            traverse: None,
            direction_set: None,
        };
        reader.level_error = reader.project_level_error();
        reader
    }

    fn project_level_error(&self) -> Option<LevelError> {
        let unit = self.project.unit;
        self.project
            .instrument
            .levelling_per_root_section
            .map(|error| LevelError::PerRootLength {
                error,
                section_length: level_section_metres(unit) / unit.metres(),
            })
    }

    fn length_factor(&self) -> f64 {
        if self.unit == self.project.unit {
            1.0
        } else {
            self.unit.metres() / self.project.unit.metres()
        }
    }

    fn length(&self, text: &str) -> Result<f64, String> {
        Ok(number(text)? * self.length_factor())
    }

    fn distance(&self, text: &str) -> Result<f64, String> {
        let distance = self.length(text)?;
        if distance <= 0.0 {
            return Err(format!("the distance is {text}"));
        }
        Ok(distance)
    }

    fn angle_notation(&self, text: &str) -> AngleNotation {
        match self.angle_units {
            AngleUnits::Gons => AngleNotation::Gons,
            AngleUnits::DegreesMinutesSeconds if text.matches('-').count() == 2 => {
                AngleNotation::DegreesMinutesSeconds
            }
            AngleUnits::DegreesMinutesSeconds => AngleNotation::PackedDegreesMinutesSeconds,
        }
    }

    fn turned_angle(&self, text: &str) -> Result<f64, String> {
        let (is_counterclockwise, size) = match text.strip_prefix('-') {
            Some(size) => (true, size),
            None => (false, text),
        };
        let angle = parse_angle(size, self.angle_notation(size))
            .map_err(text_error)?
            .value;
        if angle > TAU {
            return Err(format!("{text:?} is more than a full turn"));
        }
        Ok(if is_counterclockwise {
            TAU - angle
        } else {
            angle
        })
    }

    fn azimuth(&self, text: &str) -> Result<Direction, String> {
        let is_bearing = text.starts_with(char::is_alphabetic);
        if is_bearing && self.angle_units == AngleUnits::Gons {
            return Err(format!("{text:?} is a bearing, and gons need an azimuth"));
        }
        let notation = DirectionNotation {
            azimuth_reference: AzimuthReference::North,
            angle: self.angle_notation(text),
        };
        Direction::parse(text, notation).map_err(text_error)
    }

    fn sight_line(&mut self, text: &str) -> Result<SightLine, String> {
        if let Some(bearing) = text.strip_prefix("B=").or_else(|| text.strip_prefix("b=")) {
            return Ok(SightLine::Bearing(self.azimuth(bearing)?));
        }
        if text.contains('-') {
            return Ok(SightLine::Bearing(self.azimuth(text)?));
        }
        Ok(SightLine::Station(self.station(text)))
    }

    fn station(&mut self, name: &str) -> usize {
        if let Some(index) = self.station_indexes.get(name) {
            return *index;
        }
        let index = self.network.stations.len();
        self.network.stations.push(Station {
            name: name.to_string(),
            position: None,
            height: None,
        });
        self.station_indexes.insert(name.to_string(), index);
        index
    }

    fn at_backsight_foresight<'a>(&self, text: &'a str) -> Result<[&'a str; 3], String> {
        let [first, second, foresight] = station_names(text)?;
        Ok(if self.backsight_first {
            [second, first, foresight]
        } else {
            [first, second, foresight]
        })
    }

    fn coordinate(&self, text: &str, code: Option<&String>) -> Result<StationCoordinate, String> {
        let constraint = match code.map(String::as_str) {
            None | Some("*") => CoordinateConstraint::Free,
            Some("!") => CoordinateConstraint::Fixed,
            Some("&") => return Err("coordinates have no default standard error for &".to_string()),
            Some(error) => CoordinateConstraint::Weighted {
                standard_error: standard_error(error)? * self.length_factor(),
            },
        };
        Ok(StationCoordinate {
            value: self.length(text)?,
            constraint,
        })
    }

    fn set_height(&mut self, station: usize, height: StationCoordinate) -> Result<(), String> {
        let station = &mut self.network.stations[station];
        if station.height.replace(height).is_some() {
            return Err(format!("a second elevation for station {}", station.name));
        }
        Ok(())
    }

    fn read_coordinates(&mut self, fields: &[&str]) -> Result<(), String> {
        let ([name, first, second], rest) =
            split_fields(fields, "a station, a northing and an easting")?;
        let (elevation, codes) = match self.line_dimensions {
            StarNetDimensions::Two => (None, error_codes(rest, 2)?),
            StarNetDimensions::Three => {
                let ([elevation], rest) = split_fields(rest, "an elevation after the coordinates")?;
                (Some(elevation), error_codes(rest, 3)?)
            }
        };
        let code = |index: usize| codes.as_ref().map(|codes| &codes[index]);
        let first = self.coordinate(first, code(0))?;
        let second = self.coordinate(second, code(1))?;
        let height = elevation
            .map(|elevation| self.coordinate(elevation, code(2)))
            .transpose()?;
        let (easting, northing) = if self.easting_first {
            (first, second)
        } else {
            (second, first)
        };
        let index = self.station(name);
        let station = &mut self.network.stations[index];
        let position = StationPosition { easting, northing };
        if station.position.replace(position).is_some() {
            return Err(format!("a second C line for station {name}"));
        }
        match height {
            Some(height) if self.project.dimensions == StarNetDimensions::Three => {
                self.set_height(index, height)
            }
            _ => Ok(()),
        }
    }

    fn needs_heights(&self) -> Result<(), String> {
        if self.project.dimensions == StarNetDimensions::Two {
            return Err("this line has a height, and the project is 2D".to_string());
        }
        Ok(())
    }

    fn read_elevation(&mut self, fields: &[&str]) -> Result<(), String> {
        self.needs_heights()?;
        let ([name, elevation], rest) = split_fields(fields, "a station and an elevation")?;
        let codes = error_codes(rest, 1)?;
        let height = self.coordinate(elevation, codes.as_ref().map(|codes| &codes[0]))?;
        let index = self.station(name);
        self.set_height(index, height)
    }

    fn default_error(&self, field: MeasuredField) -> Option<f64> {
        let instrument = &self.project.instrument;
        match field {
            MeasuredField::Angle => instrument.angle_radians,
            MeasuredField::Direction => instrument.direction_radians,
            MeasuredField::Azimuth => instrument.azimuth_radians,
            MeasuredField::Zenith => instrument.zenith_radians,
            MeasuredField::Distance { length } => instrument
                .distance
                .map(|error| error.standard_error(length)),
        }
    }

    fn field_weight(
        &self,
        field: MeasuredField,
        code: Option<&String>,
    ) -> Result<FieldWeight, String> {
        let stated = |weight| FieldWeight {
            weight,
            centring: CentringErrors::default(),
        };
        Ok(match code.map(String::as_str) {
            Some("!") => stated(Weight::Fixed),
            Some("*") => stated(Weight::Unweighted),
            None | Some("&") => {
                let name = match field {
                    MeasuredField::Angle => "an angle",
                    MeasuredField::Direction => "a direction",
                    MeasuredField::Azimuth => "an azimuth",
                    MeasuredField::Zenith => "a zenith angle",
                    MeasuredField::Distance { .. } => "a distance",
                };
                let error = self.default_error(field).ok_or_else(|| {
                    format!("{name} has no standard error here, and no default one is set")
                })?;
                FieldWeight {
                    weight: Weight::StandardError(error),
                    centring: self.project.instrument.centring,
                }
            }
            Some(error) => {
                let unit = match (field, self.angle_units) {
                    (MeasuredField::Distance { .. }, _) => self.length_factor(),
                    (_, AngleUnits::DegreesMinutesSeconds) => SECOND_RADIANS,
                    (_, AngleUnits::Gons) => self.gon_error_radians,
                };
                stated(Weight::StandardError(standard_error(error)? * unit))
            }
        })
    }

    fn single_weight(&self, field: MeasuredField, rest: &[&str]) -> Result<FieldWeight, String> {
        let codes = error_codes(rest, 1)?;
        self.field_weight(field, codes.as_ref().map(|codes| &codes[0]))
    }

    fn instrument_above_target(&self, text: &str) -> Result<f64, String> {
        let (instrument, target) = text
            .split_once('/')
            .ok_or_else(|| format!("{text:?} is not an instrument height/target height"))?;
        Ok(self.length(instrument)? - self.length(target)?)
    }

    fn zenith(&self, text: &str) -> Result<f64, String> {
        let zenith = self.turned_angle(text)?;
        // instruments read zeniths above 180 degrees in the inverted position
        Ok(if zenith > PI { TAU - zenith } else { zenith })
    }

    fn read_shot(&self, turned: MeasuredField, fields: &[&str]) -> Result<Shot, String> {
        let ([distance], rest) = split_fields(fields, "an angle and a distance")?;
        let length = self.distance(distance)?;
        let distance_field = MeasuredField::Distance { length };
        if self.line_dimensions == StarNetDimensions::Two {
            let codes = error_codes(rest, 2)?;
            let code = |index: usize| codes.as_ref().map(|codes| &codes[index]);
            return Ok(Shot {
                turned: self.field_weight(turned, code(0))?,
                distance: length,
                distance_weight: self.field_weight(distance_field, code(1))?,
                rise: None,
            });
        }
        let ([zenith], rest) = split_fields(rest, "a zenith angle after the slope distance")?;
        let (heights, rest) = match rest.split_last() {
            Some((heights, rest)) if heights.contains('/') => {
                (self.instrument_above_target(heights)?, rest)
            }
            _ => (0.0, rest),
        };
        let codes = error_codes(rest, 3)?;
        let code = |index: usize| codes.as_ref().map(|codes| &codes[index]);
        let turned = self.field_weight(turned, code(0))?;
        let slope_weight = self.field_weight(distance_field, code(1))?;
        let zenith_weight = self.field_weight(MeasuredField::Zenith, code(2))?;
        let zenith_radians = self.zenith(zenith)?;
        let metres = self.project.unit.metres();
        let reduced = reduced_sight(length * metres, zenith_radians);
        let (distance_weight, rise_weight) = match (slope_weight.weight, zenith_weight.weight) {
            (Weight::Unweighted, _) | (_, Weight::Unweighted) => {
                (Weight::Unweighted, Weight::Unweighted)
            }
            (Weight::Fixed, Weight::Fixed) => (Weight::Fixed, Weight::Fixed),
            (Weight::StandardError(slope), Weight::StandardError(zenith)) => {
                let (sine, cosine) = zenith_radians.sin_cos();
                (
                    Weight::StandardError((sine * slope).hypot(length * cosine * zenith)),
                    Weight::StandardError((cosine * slope).hypot(length * sine * zenith)),
                )
            }
            (Weight::Fixed, Weight::StandardError(_))
            | (Weight::StandardError(_), Weight::Fixed) => {
                return Err(
                    "a slope distance and its zenith angle must both be fixed or neither"
                        .to_string(),
                );
            }
        };
        Ok(Shot {
            turned,
            distance: reduced.horizontal_metres / metres,
            distance_weight: FieldWeight {
                weight: distance_weight,
                centring: slope_weight.centring,
            },
            rise: (self.project.dimensions == StarNetDimensions::Three)
                .then_some((reduced.rise_metres / metres + heights, rise_weight)),
        })
    }

    fn add_observation(&mut self, line: usize, measurement: Measurement, weight: FieldWeight) {
        self.network.observations.push(Observation {
            measurement,
            weight: weight.weight,
            centring: weight.centring,
        });
        self.observation_lines.push(line);
    }

    fn add_shot_lengths(&mut self, line: usize, from: usize, to: usize, shot: &Shot) {
        let length = Measurement::Distance {
            from,
            to,
            length: shot.distance,
        };
        self.add_observation(line, length, shot.distance_weight);
        if let Some((rise, weight)) = shot.rise {
            let rise = Measurement::HeightDifference { from, to, rise };
            let weight = FieldWeight {
                weight,
                centring: CentringErrors::default(),
            };
            self.add_observation(line, rise, weight);
        }
    }

    fn read_angle(&mut self, fields: &[&str]) -> Result<(), String> {
        let ([names, angle], rest) = split_fields(fields, "three stations and an angle")?;
        let [at, backsight, foresight] = self.at_backsight_foresight(names)?;
        let weight = self.single_weight(MeasuredField::Angle, rest)?;
        let measurement = Measurement::Angle {
            clockwise_radians: self.turned_angle(angle)?,
            at: self.station(at),
            backsight: self.station(backsight),
            foresight: self.station(foresight),
        };
        self.add_observation(self.line, measurement, weight);
        Ok(())
    }

    fn read_distance(&mut self, fields: &[&str]) -> Result<(), String> {
        if self.line_dimensions == StarNetDimensions::Three {
            return Err(
                "a 3D D line has a slope distance and no zenith angle, so it has no horizontal distance: use M, BM or .2D"
                    .to_string(),
            );
        }
        let ([names, distance], rest) = split_fields(fields, "two stations and a distance")?;
        let [from, to] = station_names(names)?;
        let length = self.distance(distance)?;
        let weight = self.single_weight(MeasuredField::Distance { length }, rest)?;
        let measurement = Measurement::Distance {
            from: self.station(from),
            to: self.station(to),
            length,
        };
        self.add_observation(self.line, measurement, weight);
        Ok(())
    }

    fn read_azimuth(&mut self, fields: &[&str]) -> Result<(), String> {
        let ([names, azimuth], rest) =
            split_fields(fields, "two stations and a bearing or azimuth")?;
        let [from, to] = station_names(names)?;
        let weight = self.single_weight(MeasuredField::Azimuth, rest)?;
        let measurement = Measurement::Azimuth {
            azimuth: self.azimuth(azimuth)?,
            from: self.station(from),
            to: self.station(to),
        };
        self.add_observation(self.line, measurement, weight);
        Ok(())
    }

    fn read_measure(&mut self, fields: &[&str]) -> Result<(), String> {
        let ([names, angle], rest) = split_fields(fields, "three stations and an angle")?;
        let [at, backsight, foresight] = self.at_backsight_foresight(names)?;
        let clockwise_radians = self.turned_angle(angle)?;
        let shot = self.read_shot(MeasuredField::Angle, rest)?;
        let measurement = Measurement::Angle {
            at: self.station(at),
            backsight: self.station(backsight),
            foresight: self.station(foresight),
            clockwise_radians,
        };
        self.add_observation(self.line, measurement, shot.turned);
        let (at, foresight) = (self.station(at), self.station(foresight));
        self.add_shot_lengths(self.line, at, foresight, &shot);
        Ok(())
    }

    fn read_bearing_measure(&mut self, fields: &[&str]) -> Result<(), String> {
        let ([names, azimuth], rest) =
            split_fields(fields, "two stations and a bearing or azimuth")?;
        let [from, to] = station_names(names)?;
        let azimuth = self.azimuth(azimuth)?;
        let shot = self.read_shot(MeasuredField::Azimuth, rest)?;
        let (from, to) = (self.station(from), self.station(to));
        let measurement = Measurement::Azimuth { from, to, azimuth };
        self.add_observation(self.line, measurement, shot.turned);
        self.add_shot_lengths(self.line, from, to, &shot);
        Ok(())
    }

    fn read_sideshot(&mut self, fields: &[&str]) -> Result<(), String> {
        let ([names, angle, distance], rest) =
            split_fields(fields, "three stations, an angle and a distance")?;
        let [at, backsight, foresight] = self.at_backsight_foresight(names)?;
        let length = self.distance(distance)?;
        let (distance, rise) = match self.line_dimensions {
            StarNetDimensions::Two => {
                exactly::<0>(
                    rest,
                    "nothing after the distance, since sideshots are not adjusted",
                )?;
                (length, None)
            }
            StarNetDimensions::Three => {
                let ([zenith], rest) =
                    split_fields(rest, "a zenith angle after the slope distance")?;
                let heights = match rest {
                    [] => 0.0,
                    [heights] => self.instrument_above_target(heights)?,
                    _ => {
                        return Err(
                            "a sideshot is not adjusted, so it has no standard errors".to_string()
                        );
                    }
                };
                let metres = self.project.unit.metres();
                let reduced = reduced_sight(length * metres, self.zenith(zenith)?);
                (
                    reduced.horizontal_metres / metres,
                    (self.project.dimensions == StarNetDimensions::Three)
                        .then_some(reduced.rise_metres / metres + heights),
                )
            }
        };
        let sideshot = Sideshot {
            line: self.line,
            name: foresight.to_string(),
            at: self.station(at),
            backsight: self.station(backsight),
            clockwise_radians: self.turned_angle(angle)?,
            distance,
            rise,
        };
        self.sideshots.push(sideshot);
        Ok(())
    }

    fn read_level(&mut self, fields: &[&str]) -> Result<(), String> {
        self.needs_heights()?;
        let ([names, rise, section], rest) = split_fields(
            fields,
            "two stations, an elevation difference and a distance or number of turns",
        )?;
        let [from, to] = station_names(names)?;
        let codes = error_codes(rest, 1)?;
        let default_error = || -> Result<f64, String> {
            let missing = "a level line has no standard error here, and no default one is set";
            let error = match self.level_error.ok_or(missing)? {
                LevelError::PerRootLength {
                    error,
                    section_length,
                } => error * (self.length(section)? / section_length).sqrt(),
                LevelError::PerRootTurn { error } => error * number(section)?.sqrt(),
            };
            if error.is_nan() || error <= 0.0 {
                return Err(format!("{section:?} is not a section length or turn count"));
            }
            Ok(error)
        };
        let weight = match codes.as_ref().map(|codes| codes[0].as_str()) {
            None | Some("&") => Weight::StandardError(default_error()?),
            Some("!") => Weight::Fixed,
            Some("*") => Weight::Unweighted,
            Some(error) => Weight::StandardError(standard_error(error)? * self.length_factor()),
        };
        let measurement = Measurement::HeightDifference {
            rise: self.length(rise)?,
            from: self.station(from),
            to: self.station(to),
        };
        let weight = FieldWeight {
            weight,
            centring: CentringErrors::default(),
        };
        self.add_observation(self.line, measurement, weight);
        Ok(())
    }

    fn begin_direction_set(&mut self, fields: &[&str]) -> Result<(), String> {
        if self.direction_set.is_some() {
            return Err("a DB line inside another direction set".to_string());
        }
        let [name] = exactly(fields, "the station the directions are read at")?;
        let station = self.station(name);
        self.direction_set = Some(OpenDirectionSet {
            line: self.line,
            set: self.network.direction_set_stations.len(),
        });
        self.network.direction_set_stations.push(station);
        Ok(())
    }

    fn read_direction(&mut self, fields: &[&str]) -> Result<(), String> {
        let Some(OpenDirectionSet { set, .. }) = self.direction_set else {
            return Err("a DN line outside a direction set".to_string());
        };
        let ([name, direction], rest) = split_fields(fields, "a station and a direction")?;
        let weight = self.single_weight(MeasuredField::Direction, rest)?;
        let measurement = Measurement::Direction {
            set,
            reading_radians: self.turned_angle(direction)?,
            to: self.station(name),
        };
        self.add_observation(self.line, measurement, weight);
        Ok(())
    }

    fn end_direction_set(&mut self, fields: &[&str]) -> Result<(), String> {
        exactly::<0>(fields, "nothing after DE")?;
        if self.direction_set.take().is_none() {
            return Err("a DE line outside a direction set".to_string());
        }
        Ok(())
    }

    fn begin_traverse(&mut self, fields: &[&str]) -> Result<(), String> {
        if self.traverse.is_some() {
            return Err("a TB line inside another traverse".to_string());
        }
        let [backsight] = exactly(fields, "a backsight station, bearing or azimuth")?;
        self.traverse = Some(OpenTraverse {
            line: self.line,
            backsight: self.sight_line(backsight)?,
            course: None,
        });
        Ok(())
    }

    fn end_course(
        &mut self,
        backsight: SightLine,
        course: Option<TraverseCourse>,
        foresight: usize,
    ) -> SightLine {
        let Some(course) = course else {
            return backsight;
        };
        let measurement = match backsight {
            SightLine::Station(backsight) => Measurement::Angle {
                at: course.at,
                backsight,
                foresight,
                clockwise_radians: course.clockwise_radians,
            },
            SightLine::Bearing(bearing) => Measurement::Azimuth {
                from: course.at,
                to: foresight,
                azimuth: bearing.turned_right(course.clockwise_radians),
            },
        };
        self.add_observation(course.line, measurement, course.shot.turned);
        self.add_shot_lengths(course.line, course.at, foresight, &course.shot);
        SightLine::Station(course.at)
    }

    fn read_traverse_course(&mut self, fields: &[&str]) -> Result<(), String> {
        let ([at, angle], rest) = split_fields(fields, "a station and an angle")?;
        let course = TraverseCourse {
            line: self.line,
            clockwise_radians: self.turned_angle(angle)?,
            shot: self.read_shot(MeasuredField::Angle, rest)?,
            at: self.station(at),
        };
        let open = self
            .traverse
            .take()
            .ok_or("a T line outside a traverse, which begins with TB")?;
        let backsight = self.end_course(open.backsight, open.course, course.at);
        self.traverse = Some(OpenTraverse {
            line: open.line,
            backsight,
            course: Some(course),
        });
        Ok(())
    }

    fn end_traverse(&mut self, fields: &[&str]) -> Result<(), String> {
        let ([name], closing) = split_fields(fields, "the station the traverse ends at")?;
        let open = self
            .traverse
            .take()
            .ok_or("a TE line outside a traverse, which begins with TB")?;
        if open.course.is_none() {
            return Err("the traverse has no T line".to_string());
        }
        let end = self.station(name);
        let backsight = self.end_course(open.backsight, open.course, end);
        if closing.is_empty() {
            return Ok(());
        }
        let ([angle, target], rest) =
            split_fields(closing, "a closing angle and a station or bearing")?;
        let clockwise_radians = self.turned_angle(angle)?;
        let weight = self.single_weight(MeasuredField::Angle, rest)?;
        let SightLine::Station(backsight) = backsight else {
            unreachable!("a traverse with a T line ends with its station as the backsight");
        };
        let measurement = match self.sight_line(target)? {
            SightLine::Station(foresight) => Measurement::Angle {
                at: end,
                backsight,
                foresight,
                clockwise_radians,
            },
            SightLine::Bearing(bearing) => Measurement::Azimuth {
                from: end,
                to: backsight,
                azimuth: bearing.turned_right(-clockwise_radians),
            },
        };
        self.add_observation(self.line, measurement, weight);
        Ok(())
    }

    fn read_units(&mut self, words: &[String]) -> Result<(), String> {
        if words.is_empty() {
            self.unit = self.project.unit;
            self.angle_units = AngleUnits::DegreesMinutesSeconds;
            self.gon_error_radians = MILLIGON_RADIANS;
        }
        for word in words {
            match word.as_str() {
                "METERS" => self.unit = LengthUnit::Metre,
                "FEETINT" => self.unit = LengthUnit::InternationalFoot,
                "FEETUS" => self.unit = LengthUnit::UsSurveyFoot,
                "DMS" => self.angle_units = AngleUnits::DegreesMinutesSeconds,
                "GONS" => self.angle_units = AngleUnits::Gons,
                "MGONS" => self.gon_error_radians = MILLIGON_RADIANS,
                "CSECONDS" => self.gon_error_radians = CENTESIMAL_SECOND_RADIANS,
                _ => return Err(format!("{word:?} is not a unit of .UNITS")),
            }
        }
        Ok(())
    }

    fn read_order(&mut self, words: &[String]) -> Result<(), String> {
        if words.is_empty() {
            return Err(".ORDER needs NE, EN, ATFROMTO or FROMATTO".to_string());
        }
        for word in words {
            match word.as_str() {
                "NE" => self.easting_first = false,
                "EN" => self.easting_first = true,
                "ATFROMTO" => self.backsight_first = false,
                "FROMATTO" => self.backsight_first = true,
                _ => return Err(format!("{word:?} is not an order of .ORDER")),
            }
        }
        Ok(())
    }

    fn read_level_weight(&mut self, words: &[String]) -> Result<(), String> {
        let words: Vec<&str> = words.iter().map(String::as_str).collect();
        self.level_error = match words[..] {
            [] => self.project_level_error(),
            [error] => Some(LevelError::PerRootLength {
                error: standard_error(error)? * self.length_factor(),
                section_length: level_section_metres(self.unit) / self.project.unit.metres(),
            }),
            [error, "TURNS"] => Some(LevelError::PerRootTurn {
                error: standard_error(error)? * self.length_factor(),
            }),
            _ => return Err(".LWEIGHT takes a standard error and TURNS".to_string()),
        };
        Ok(())
    }

    fn read_line(&mut self, text: &str) -> Result<(), String> {
        let content = text.split(['#', '\'', '"']).next().unwrap_or_default();
        let fields: Vec<&str> = content.split_whitespace().collect();
        let Some((code, fields)) = fields.split_first() else {
            return Ok(());
        };
        let words = || -> Vec<String> {
            fields
                .iter()
                .map(|field| field.to_ascii_uppercase())
                .collect()
        };
        let code = code.to_ascii_uppercase();
        if self.direction_set.is_some() && !matches!(code.as_str(), "DN" | "DE") {
            return Err(format!("{code} inside a direction set, which ends with DE"));
        }
        match code.as_str() {
            "C" => self.read_coordinates(fields),
            "E" => self.read_elevation(fields),
            "A" => self.read_angle(fields),
            "D" => self.read_distance(fields),
            "B" => self.read_azimuth(fields),
            "M" => self.read_measure(fields),
            "BM" => self.read_bearing_measure(fields),
            "SS" => self.read_sideshot(fields),
            "L" => self.read_level(fields),
            "DB" => self.begin_direction_set(fields),
            "DN" => self.read_direction(fields),
            "DE" => self.end_direction_set(fields),
            "TB" => self.begin_traverse(fields),
            "T" => self.read_traverse_course(fields),
            "TE" => self.end_traverse(fields),
            ".2D" => {
                self.line_dimensions = StarNetDimensions::Two;
                exactly::<0>(fields, "nothing after .2D").map(|_| ())
            }
            ".3D" => {
                self.line_dimensions = StarNetDimensions::Three;
                exactly::<0>(fields, "nothing after .3D").map(|_| ())
            }
            ".UNITS" => self.read_units(&words()),
            ".ORDER" => self.read_order(&words()),
            ".LWEIGHT" => self.read_level_weight(&words()),
            _ => Err(format!("{code} is not a STAR*NET code projicio reads")),
        }
    }

    fn finished(mut self) -> Result<StarNetFile, Error> {
        let unended = |line: usize, reason: &str| Error::StarNetFile {
            line,
            reason: reason.to_string(),
        };
        if let Some(open) = &self.traverse {
            return Err(unended(open.line, "the traverse has no TE line"));
        }
        if let Some(open) = &self.direction_set {
            return Err(unended(open.line, "the direction set has no DE line"));
        }
        for sideshot in &self.sideshots {
            if self.station_indexes.contains_key(&sideshot.name) {
                return Err(unended(
                    sideshot.line,
                    &format!("sideshot {} is also a network station", sideshot.name),
                ));
            }
        }
        // height differences are linear, so any approximate height gives the same result
        for observation in &self.network.observations {
            if observation.weight != Weight::Unweighted
                && let Measurement::HeightDifference { from, to, .. } = observation.measurement
            {
                for station in [from, to] {
                    self.network.stations[station]
                        .height
                        .get_or_insert(StationCoordinate {
                            value: 0.0,
                            constraint: CoordinateConstraint::Free,
                        });
                }
            }
        }
        Ok(StarNetFile {
            network: self.network,
            observation_lines: self.observation_lines,
            sideshots: self.sideshots,
        })
    }
}

impl StarNetFile {
    pub fn parse(text: &str, project: StarNetProject) -> Result<Self, Error> {
        let mut reader = Reader::new(project);
        for (index, line) in text.lines().enumerate() {
            reader.line = index + 1;
            reader
                .read_line(line)
                .map_err(|reason| Error::StarNetFile {
                    line: index + 1,
                    reason,
                })?;
        }
        reader.finished()
    }
}
