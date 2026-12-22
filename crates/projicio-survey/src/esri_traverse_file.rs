use std::f64::consts::{FRAC_PI_2, PI, TAU};

use crate::{
    AngleNotation, AzimuthReference, Course, Curve, CurveElements, Direction, DirectionNotation,
    Error, Point, Turn, WrittenValue, parse_angle,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EsriDirectionType {
    QuadrantBearing,
    NorthAzimuth,
    SouthAzimuth,
    Polar,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EsriDirectionUnits {
    DecimalDegrees,
    DegreesMinutesSeconds,
    Radians,
    Gons,
}

const DIRECTION_TYPES: [(&str, EsriDirectionType); 4] = [
    ("QB", EsriDirectionType::QuadrantBearing),
    ("NA", EsriDirectionType::NorthAzimuth),
    ("SA", EsriDirectionType::SouthAzimuth),
    ("P", EsriDirectionType::Polar),
];

const DIRECTION_UNITS: [(&str, EsriDirectionUnits); 4] = [
    ("DD", EsriDirectionUnits::DecimalDegrees),
    ("DMS", EsriDirectionUnits::DegreesMinutesSeconds),
    ("R", EsriDirectionUnits::Radians),
    ("G", EsriDirectionUnits::Gons),
];

fn coded<T: Copy>(table: &[(&'static str, T)], code: &str) -> Result<T, String> {
    table
        .iter()
        .find(|(known, _)| *known == code)
        .map(|(_, value)| *value)
        .ok_or_else(|| {
            let codes: Vec<&str> = table.iter().map(|(known, _)| *known).collect();
            format!("{code:?} is not one of {}", codes.join(", "))
        })
}

fn code_of<T: PartialEq>(table: &[(&'static str, T)], value: T) -> &'static str {
    table
        .iter()
        .find(|(_, known)| *known == value)
        .map(|(code, _)| *code)
        .expect("every value is in its table")
}

#[derive(Debug, Clone, PartialEq)]
pub struct EsriTraverseFile {
    pub direction_type: EsriDirectionType,
    pub direction_units: EsriDirectionUnits,
    pub start: Point,
    pub end: Option<Point>,
    pub courses: Vec<Course>,
}

#[derive(Clone, Copy)]
struct FileDirections {
    direction_type: EsriDirectionType,
    units: EsriDirectionUnits,
}

impl FileDirections {
    fn angle_notation(self) -> AngleNotation {
        match self.units {
            EsriDirectionUnits::DecimalDegrees => AngleNotation::DecimalDegrees,
            EsriDirectionUnits::DegreesMinutesSeconds => AngleNotation::DegreesMinutesSeconds,
            EsriDirectionUnits::Radians => AngleNotation::Radians,
            EsriDirectionUnits::Gons => AngleNotation::Gons,
        }
    }

    fn parse(self, text: &str) -> Result<Direction, Error> {
        let angle = self.angle_notation();
        let azimuth_reference = match self.direction_type {
            EsriDirectionType::QuadrantBearing => {
                return Direction::parse_quadrant_bearing(text, angle);
            }
            EsriDirectionType::NorthAzimuth => AzimuthReference::North,
            EsriDirectionType::SouthAzimuth => AzimuthReference::South,
            EsriDirectionType::Polar => AzimuthReference::PolarFromEast,
        };
        Direction::parse_azimuth(
            text,
            DirectionNotation {
                azimuth_reference,
                angle,
            },
        )
    }

    fn angle_text(self, radians: f64) -> String {
        match self.units {
            EsriDirectionUnits::DecimalDegrees => without_zeros(radians.to_degrees(), 9),
            EsriDirectionUnits::Gons => without_zeros(radians.to_degrees() / 0.9, 9),
            EsriDirectionUnits::Radians => without_zeros(radians, 12),
            EsriDirectionUnits::DegreesMinutesSeconds => {
                let tenths_of_milliseconds =
                    (radians.to_degrees() * 3600.0 * 10_000.0).round() as u64;
                let seconds = (tenths_of_milliseconds % 600_000) as f64 / 10_000.0;
                let minutes = tenths_of_milliseconds / 600_000;
                format!(
                    "{}-{}-{}",
                    minutes / 60,
                    minutes % 60,
                    without_zeros(seconds, 4)
                )
            }
        }
    }

    fn direction_text(self, direction: Direction) -> String {
        let azimuth = direction.azimuth_radians();
        let angle = match self.direction_type {
            EsriDirectionType::QuadrantBearing => {
                let quadrant = direction.quadrant();
                return format!(
                    "{}{}{}",
                    quadrant.north_south,
                    self.angle_text(quadrant.bearing_radians),
                    quadrant.east_west
                );
            }
            EsriDirectionType::NorthAzimuth => azimuth,
            EsriDirectionType::SouthAzimuth => (azimuth + PI).rem_euclid(TAU),
            EsriDirectionType::Polar => (FRAC_PI_2 - azimuth).rem_euclid(TAU),
        };
        self.angle_text(angle)
    }
}

fn without_zeros(value: f64, decimals: usize) -> String {
    let text = format!("{value:.decimals$}");
    text.trim_end_matches('0').trim_end_matches('.').to_string()
}

fn read_point(fields: &[&str]) -> Result<Point, String> {
    let &[easting, northing] = fields else {
        return Err("a point is two numbers, x and y".to_string());
    };
    let coordinate = |text: &str| {
        text.parse::<f64>()
            .ok()
            .filter(|value| value.is_finite())
            .ok_or_else(|| format!("{text:?} is not a coordinate"))
    };
    Ok(Point {
        easting: coordinate(easting)?,
        northing: coordinate(northing)?,
    })
}

fn read_turn(text: &str) -> Result<Turn, String> {
    match text {
        "L" => Ok(Turn::Left),
        "R" => Ok(Turn::Right),
        _ => Err(format!("{text:?} is not L or R")),
    }
}

fn read_curve(pairs: [&str; 4], directions: FileDirections) -> Result<Curve, String> {
    let mut elements = CurveElements::default();
    for pair in pairs.chunks_exact(2) {
        let (code, text) = (pair[0], pair[1]);
        let element = match code {
            "D" => &mut elements.central_angle_radians,
            "A" => &mut elements.arc_length,
            "C" => &mut elements.chord_length,
            "R" => &mut elements.radius,
            _ => return Err(format!("{code:?} is not one of D, A, C, R")),
        };
        let value = if code == "D" {
            parse_angle(text, directions.angle_notation())
        } else {
            WrittenValue::parse_length(text)
        }
        .map_err(|error| error.to_string())?;
        if element.replace(value).is_some() {
            return Err(format!("{code} is given twice"));
        }
    }
    Curve::from_elements(elements).map_err(|error| error.to_string())
}

fn read_course(code: &str, fields: &[&str], directions: FileDirections) -> Result<Course, String> {
    let direction_from = |text| directions.parse(text).map_err(|error| error.to_string());
    match (code, fields) {
        ("DD", &[direction, distance]) => Ok(Course::Line {
            direction: direction_from(direction)?,
            distance: WrittenValue::parse_length(distance)
                .map_err(|error| error.to_string())?
                .value,
        }),
        ("DD", _) => Err("DD needs a direction and a distance".to_string()),
        ("AD", _) => Err(
            "AD courses are not read, since Esri does not document which line the angle is turned from"
                .to_string(),
        ),
        ("TC", &[first, first_value, second, second_value, turn]) => Ok(Course::TangentCurve {
            curve: read_curve([first, first_value, second, second_value], directions)?,
            turn: read_turn(turn)?,
        }),
        ("TC", _) => Err("TC needs two curve elements and L or R".to_string()),
        (
            "NC",
            &[
                first,
                first_value,
                second,
                second_value,
                direction_code,
                direction,
                turn,
            ],
        ) => {
            let curve = read_curve([first, first_value, second, second_value], directions)?;
            let turn = read_turn(turn)?;
            let direction = direction_from(direction)?;
            let side = match turn {
                Turn::Left => -1.0,
                Turn::Right => 1.0,
            };
            let half_angle = curve.central_angle_radians() / 2.0;
            let right_turn_to_chord = match direction_code {
                "C" => 0.0,
                "T" => side * half_angle,
                "R" => side * (half_angle - FRAC_PI_2),
                _ => return Err(format!("{direction_code:?} is not one of C, R, T")),
            };
            Ok(Course::Curve {
                curve,
                turn,
                chord_direction: direction.turned_right(right_turn_to_chord),
            })
        }
        ("NC", _) => {
            Err("NC needs two curve elements, a direction and L or R".to_string())
        }
        _ => Err(format!("{code:?} is not a traverse file code")),
    }
}

fn set_once<T>(slot: &mut Option<T>, value: T, code: &str) -> Result<(), String> {
    if slot.replace(value).is_some() {
        return Err(format!("a second {code} line"));
    }
    Ok(())
}

impl EsriTraverseFile {
    pub fn parse(text: &str) -> Result<Self, Error> {
        let mut direction_type = None;
        let mut direction_units = None;
        let mut start = None;
        let mut end = None;
        let mut courses = Vec::new();
        let missing = |code| Error::MissingTraverseFileLine { code };
        for (index, line) in text.lines().enumerate() {
            let fields: Vec<&str> = line.split_whitespace().collect();
            let Some((&code, fields)) = fields.split_first() else {
                continue;
            };
            let in_line = |reason: String| Error::TraverseFile {
                line: index + 1,
                reason,
            };
            match (code, fields) {
                ("DT", &[value]) => coded(&DIRECTION_TYPES, value)
                    .and_then(|value| set_once(&mut direction_type, value, code)),
                ("DU", &[value]) => coded(&DIRECTION_UNITS, value)
                    .and_then(|value| set_once(&mut direction_units, value, code)),
                ("DT" | "DU", _) => Err(format!("{code} needs one value")),
                ("SP", _) => read_point(fields).and_then(|point| set_once(&mut start, point, code)),
                ("EP", _) => read_point(fields).and_then(|point| set_once(&mut end, point, code)),
                _ => {
                    let directions = FileDirections {
                        direction_type: direction_type.ok_or_else(|| missing("DT"))?,
                        units: direction_units.ok_or_else(|| missing("DU"))?,
                    };
                    read_course(code, fields, directions).map(|course| courses.push(course))
                }
            }
            .map_err(in_line)?;
        }
        Ok(Self {
            direction_type: direction_type.ok_or_else(|| missing("DT"))?,
            direction_units: direction_units.ok_or_else(|| missing("DU"))?,
            start: start.ok_or_else(|| missing("SP"))?,
            end,
            courses,
        })
    }

    pub fn to_text(&self) -> String {
        let directions = FileDirections {
            direction_type: self.direction_type,
            units: self.direction_units,
        };
        let mut lines = vec![
            format!("DT {}", code_of(&DIRECTION_TYPES, self.direction_type)),
            format!("DU {}", code_of(&DIRECTION_UNITS, self.direction_units)),
            format!("SP {} {}", self.start.easting, self.start.northing),
        ];
        if let Some(end) = self.end {
            lines.push(format!("EP {} {}", end.easting, end.northing));
        }
        let curve_text = |curve: &Curve| {
            format!(
                "R {} D {}",
                curve.radius(),
                directions.angle_text(curve.central_angle_radians())
            )
        };
        let turn_text = |turn| match turn {
            Turn::Left => "L",
            Turn::Right => "R",
        };
        lines.extend(self.courses.iter().map(|course| match course {
            Course::Line {
                direction,
                distance,
            } => format!("DD {} {distance}", directions.direction_text(*direction)),
            Course::TangentCurve { curve, turn } => {
                format!("TC {} {}", curve_text(curve), turn_text(*turn))
            }
            Course::Curve {
                curve,
                turn,
                chord_direction,
            } => format!(
                "NC {} C {} {}",
                curve_text(curve),
                directions.direction_text(*chord_direction),
                turn_text(*turn)
            ),
        }));
        lines.join("\n") + "\n"
    }
}
