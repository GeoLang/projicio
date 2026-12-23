use crate::written_value::{TextReader, shortest_decimals};
use crate::{Error, WrittenValue};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AngleNotation {
    AsWritten,
    DecimalDegrees,
    DegreesMinutesSeconds,
    PackedDegreesMinutesSeconds,
    Gons,
    Radians,
}

pub fn parse_angle(text: &str, notation: AngleNotation) -> Result<WrittenValue, Error> {
    let mut reader = TextReader::new(text);
    reader.skip_spaces();
    let angle = read_angle(&mut reader, notation)?;
    reader.skip_spaces();
    reader.expect_end()?;
    Ok(angle)
}

const MOST_SECONDS_DECIMALS: usize = 6;

pub fn angle_text(radians: f64) -> String {
    let seconds = radians.to_degrees() * 3600.0;
    let decimals = shortest_decimals(seconds, MOST_SECONDS_DECIMALS);
    degrees_minutes_seconds_text(radians, 1, decimals)
}

pub(crate) fn degrees_minutes_seconds_text(
    radians: f64,
    degrees_width: usize,
    seconds_decimals: usize,
) -> String {
    let parts_per_second = 10_u64.pow(seconds_decimals as u32);
    let parts = (radians.to_degrees() * 3600.0 * parts_per_second as f64).round() as u64;
    let total_seconds = parts / parts_per_second;
    let fraction = parts % parts_per_second;
    let decimals = if seconds_decimals == 0 {
        String::new()
    } else {
        format!(".{fraction:0seconds_decimals$}")
    };
    format!(
        "{:0degrees_width$}°{:02}'{:02}{decimals}\"",
        total_seconds / 3600,
        total_seconds / 60 % 60,
        total_seconds % 60,
    )
}

pub(crate) fn read_angle(
    reader: &mut TextReader,
    notation: AngleNotation,
) -> Result<WrittenValue, Error> {
    let start = reader.offset();
    match notation {
        AngleNotation::AsWritten => {
            let mut after_number = *reader;
            after_number.number()?;
            if after_number.take_word(&["g"]) {
                return read_gons(reader);
            }
            Ok(read_degrees_minutes_seconds(reader)?.angle)
        }
        AngleNotation::DecimalDegrees => {
            let degrees = reader.number()?;
            reader.take_word(&["°", "º"]);
            Ok(degrees.scaled(1.0_f64.to_radians()))
        }
        AngleNotation::DegreesMinutesSeconds => {
            let read = read_degrees_minutes_seconds(reader)?;
            if read.is_decimal_degrees {
                return Err(reader.error_at(start, "these are decimal degrees"));
            }
            Ok(read.angle)
        }
        AngleNotation::PackedDegreesMinutesSeconds => read_packed_degrees(reader),
        AngleNotation::Gons => read_gons(reader),
        AngleNotation::Radians => reader.number(),
    }
}

fn read_gons(reader: &mut TextReader) -> Result<WrittenValue, Error> {
    let gons = reader.number()?;
    reader.take_word(&["g"]);
    Ok(gons.scaled(0.9_f64.to_radians()))
}

struct DegreesMinutesSeconds {
    angle: WrittenValue,
    is_decimal_degrees: bool,
}

struct AnglePart {
    name: &'static str,
    per_degree: f64,
    marks: &'static [&'static str],
}

const SECONDS_MARKS: &[&str] = &[
    "\"", "″", "”", "''", "′′", "’’", "seconds", "second", "sec.", "sec",
];
pub(crate) const DEGREE_MARKS: &[&str] = &["°", "º", "degrees", "degree", "deg.", "deg"];
const ANGLE_PARTS: [AnglePart; 3] = [
    AnglePart {
        name: "degrees",
        per_degree: 1.0,
        marks: DEGREE_MARKS,
    },
    AnglePart {
        name: "minutes",
        per_degree: 60.0,
        marks: &["'", "′", "’", "minutes", "minute", "min.", "min"],
    },
    AnglePart {
        name: "seconds",
        per_degree: 3600.0,
        marks: SECONDS_MARKS,
    },
];

fn read_degrees_minutes_seconds(reader: &mut TextReader) -> Result<DegreesMinutesSeconds, Error> {
    let mut degrees = WrittenValue {
        value: 0.0,
        last_digit: 1.0,
    };
    let mut is_decimal_degrees = false;
    for (index, part) in ANGLE_PARTS.iter().enumerate() {
        let start = reader.offset();
        let number = reader.number()?;
        if index > 0 && number.value >= 60.0 {
            return Err(reader.error_at(start, &format!("{} must be below 60", part.name)));
        }
        degrees.value += number.value / part.per_degree;
        degrees.last_digit = number.last_digit / part.per_degree;
        let has_decimals = number.last_digit < 1.0;
        is_decimal_degrees = index == 0 && has_decimals;
        let is_last_part = index + 1 == ANGLE_PARTS.len();

        reader.skip_spaces();
        let mut after_mark = *reader;
        let seconds_mark_follows = after_mark.take_word(SECONDS_MARKS);
        let is_own_mark = is_last_part || !seconds_mark_follows;
        let has_mark = is_own_mark && reader.take_word(part.marks);
        let has_dash = !has_mark && !is_last_part && reader.take_word(&["-"]);
        reader.skip_spaces();
        if !has_dash && !reader.number_follows() {
            break;
        }
        if has_decimals {
            return Err(reader.error_here("nothing follows a number with a decimal point"));
        }
    }
    Ok(DegreesMinutesSeconds {
        angle: degrees.scaled(1.0_f64.to_radians()),
        is_decimal_degrees,
    })
}

fn read_packed_degrees(reader: &mut TextReader) -> Result<WrittenValue, Error> {
    let start = reader.offset();
    let number = reader.number()?;
    let decimals = reader.decimals_since(start);
    let digits = format!("{decimals:0<4}");
    let minutes: f64 = digits[..2].parse().expect("two digits");
    let seconds_digits: f64 = digits[2..].parse().expect("digits");
    let seconds = seconds_digits / 10_f64.powi(digits.len() as i32 - 4);
    for (name, value) in [("minutes", minutes), ("seconds", seconds)] {
        if value >= 60.0 {
            return Err(reader.error_at(start, &format!("{name} must be below 60")));
        }
    }
    let last_digit_degrees = match decimals.len() {
        0 => 1.0,
        1 => 10.0 / 60.0,
        2 => 1.0 / 60.0,
        count => 10_f64.powi(4 - count as i32) / 3600.0,
    };
    let degrees = WrittenValue {
        value: number.value.trunc() + minutes / 60.0 + seconds / 3600.0,
        last_digit: last_digit_degrees,
    };
    Ok(degrees.scaled(1.0_f64.to_radians()))
}
