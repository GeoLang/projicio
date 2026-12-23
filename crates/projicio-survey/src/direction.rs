use std::f64::consts::{FRAC_PI_2, PI, TAU};

use crate::angle::{angle_text, degrees_minutes_seconds_text, read_angle};
use crate::written_value::TextReader;
use crate::{AngleNotation, Error};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Direction {
    azimuth_radians: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AzimuthReference {
    North,
    South,
    PolarFromEast,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DirectionNotation {
    pub azimuth_reference: AzimuthReference,
    pub angle: AngleNotation,
}

impl Direction {
    pub fn from_azimuth_radians(azimuth_radians: f64) -> Self {
        let wrapped = azimuth_radians.rem_euclid(TAU);
        // rem_euclid of a tiny negative angle rounds up to TAU itself
        let azimuth_radians = if wrapped == TAU { 0.0 } else { wrapped };
        Self { azimuth_radians }
    }

    pub fn parse(text: &str, notation: DirectionNotation) -> Result<Self, Error> {
        let starts_with_letter = text.trim_start().starts_with(char::is_alphabetic);
        if starts_with_letter {
            Self::parse_quadrant_bearing(text, notation.angle)
        } else {
            Self::parse_azimuth(text, notation)
        }
    }

    pub fn parse_quadrant_bearing(text: &str, angle: AngleNotation) -> Result<Self, Error> {
        let mut reader = TextReader::new(text);
        let direction = Self::read_quadrant_bearing(&mut reader, angle)?;
        reader.expect_end()?;
        Ok(direction)
    }

    pub(crate) fn read_quadrant_bearing(
        reader: &mut TextReader,
        angle: AngleNotation,
    ) -> Result<Self, Error> {
        let from_south = take_side(reader, ["north", "n"], ["south", "s"])?;
        let start = reader.offset();
        let bearing = read_angle(reader, angle)?.value;
        if bearing > FRAC_PI_2 {
            return Err(reader.error_at(start, "a bearing is at most 90 degrees"));
        }
        let to_west = take_side(reader, ["east", "e"], ["west", "w"])?;
        Ok(Self::from_azimuth_radians(match (from_south, to_west) {
            (false, false) => bearing,
            (true, false) => PI - bearing,
            (true, true) => PI + bearing,
            (false, true) => TAU - bearing,
        }))
    }

    pub fn parse_azimuth(text: &str, notation: DirectionNotation) -> Result<Self, Error> {
        let mut reader = TextReader::new(text);
        reader.skip_spaces();
        let start = reader.offset();
        let angle = read_angle(&mut reader, notation.angle)?.value;
        if angle > TAU {
            return Err(reader.error_at(start, "an azimuth is at most 360 degrees"));
        }
        reader.skip_spaces();
        reader.expect_end()?;
        Ok(Self::from_azimuth_radians(
            match notation.azimuth_reference {
                AzimuthReference::North => angle,
                AzimuthReference::South => angle + PI,
                AzimuthReference::PolarFromEast => FRAC_PI_2 - angle,
            },
        ))
    }

    pub fn azimuth_radians(self) -> f64 {
        self.azimuth_radians
    }

    pub fn turned_right(self, radians: f64) -> Self {
        Self::from_azimuth_radians(self.azimuth_radians + radians)
    }

    pub(crate) fn quadrant(self) -> Quadrant {
        let azimuth = self.azimuth_radians;
        let (north_south, bearing_radians, east_west) = if azimuth <= FRAC_PI_2 {
            ('N', azimuth, 'E')
        } else if azimuth <= PI {
            ('S', PI - azimuth, 'E')
        } else if azimuth <= 1.5 * PI {
            ('S', azimuth - PI, 'W')
        } else {
            ('N', TAU - azimuth, 'W')
        };
        Quadrant {
            north_south,
            bearing_radians,
            east_west,
        }
    }

    pub fn quadrant_bearing(self) -> String {
        let quadrant = self.quadrant();
        format!(
            "{} {} {}",
            quadrant.north_south,
            degrees_minutes_seconds_text(quadrant.bearing_radians, 1, 0),
            quadrant.east_west
        )
    }

    pub fn quadrant_bearing_with_decimal_seconds(self) -> String {
        let quadrant = self.quadrant();
        format!(
            "{} {} {}",
            quadrant.north_south,
            angle_text(quadrant.bearing_radians),
            quadrant.east_west
        )
    }
}

pub(crate) struct Quadrant {
    pub north_south: char,
    pub bearing_radians: f64,
    pub east_west: char,
}

fn take_side(reader: &mut TextReader, first: [&str; 2], second: [&str; 2]) -> Result<bool, Error> {
    reader.skip_spaces();
    let is_second = reader.take_word(&second);
    if !is_second && !reader.take_word(&first) {
        return Err(reader.error_here(&format!("{} or {} belongs here", first[0], second[0])));
    }
    reader.take_word(&["."]);
    reader.skip_spaces();
    Ok(is_second)
}
