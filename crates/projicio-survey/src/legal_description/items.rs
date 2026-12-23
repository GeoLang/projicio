use crate::angle::{DEGREE_MARKS, read_angle};
use crate::written_value::TextReader;
use crate::{AngleNotation, Direction, Error, LengthUnit, WrittenValue};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnitWord {
    Foot,
    UsSurveyFoot,
    InternationalFoot,
    Metre,
    Chain,
    Rod,
    Vara,
}

impl UnitWord {
    pub fn is(self, unit: LengthUnit) -> bool {
        match self {
            Self::Foot => unit.is_foot(),
            Self::UsSurveyFoot => unit == LengthUnit::UsSurveyFoot,
            Self::InternationalFoot => unit == LengthUnit::InternationalFoot,
            Self::Metre => unit == LengthUnit::Metre,
            Self::Chain => unit == LengthUnit::UsSurveyChain,
            Self::Rod => unit == LengthUnit::UsSurveyRod,
            Self::Vara => matches!(unit, LengthUnit::Vara { .. }),
        }
    }
}

const UNIT_WORDS: &[(&[&str], UnitWord)] = &[
    (&["feet", "foot", "ft", "'", "’", "′"], UnitWord::Foot),
    (
        &["meters", "meter", "metres", "metre", "m"],
        UnitWord::Metre,
    ),
    (&["chains", "chain", "chs", "ch"], UnitWord::Chain),
    (
        &["rods", "rod", "poles", "pole", "perches", "perch"],
        UnitWord::Rod,
    ),
    (&["varas", "vara"], UnitWord::Vara),
];
const SMALLER_UNITS: &[&str] = &["inches", "inch", "in", "links", "link", "lks"];

#[derive(Debug, Clone, PartialEq)]
pub enum ItemKind {
    Direction(Direction),
    BadDirection(String),
    Angle(Result<WrittenValue, String>),
    Length { value: WrittenValue, unit: UnitWord },
    BadLength(String),
    Number(WrittenValue),
    Fraction,
    Word(String),
    Punctuation(char),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Item<'a> {
    pub kind: ItemKind,
    pub text: &'a str,
    pub start: usize,
    pub end: usize,
}

impl Item<'_> {
    pub fn is_word(&self, word: &str) -> bool {
        matches!(&self.kind, ItemKind::Word(own) if own == word)
    }

    pub fn is_punctuation(&self, character: char) -> bool {
        self.kind == ItemKind::Punctuation(character)
    }
}

pub struct Items<'a> {
    items: Vec<Item<'a>>,
}

impl<'a> Items<'a> {
    pub fn read(text: &'a str, start: usize) -> Self {
        let mut items = Vec::new();
        let mut reader = TextReader::starting_at(text, start);
        reader.skip_spaces();
        while let Some(character) = reader.peek() {
            let start = reader.offset();
            let kind = if character.is_alphabetic() {
                read_bearing(&mut reader).unwrap_or_else(|| read_word(&mut reader))
            } else if starts_with_digit(reader) {
                read_quantity(&mut reader)
            } else {
                reader.advance(character);
                if character == '∆' {
                    ItemKind::Word("delta".to_string())
                } else {
                    ItemKind::Punctuation(character)
                }
            };
            let end = reader.offset();
            items.push(Item {
                kind,
                text: &text[start..end],
                start,
                end,
            });
            reader.skip_spaces();
        }
        Self { items }
    }

    pub fn all(&self) -> &[Item<'a>] {
        &self.items
    }

    pub fn has_word(&self, word: &str) -> bool {
        self.items.iter().any(|item| item.is_word(word))
    }

    pub fn has_direction(&self) -> bool {
        self.items.iter().any(|item| {
            matches!(
                item.kind,
                ItemKind::Direction(_) | ItemKind::BadDirection(_)
            )
        })
    }

    pub fn has_length(&self) -> bool {
        self.items
            .iter()
            .any(|item| matches!(item.kind, ItemKind::Length { .. } | ItemKind::BadLength(_)))
    }
}

fn starts_with_digit(reader: TextReader) -> bool {
    reader
        .rest()
        .trim_start_matches('.')
        .starts_with(|character: char| character.is_ascii_digit())
        && reader.number_follows()
        && !reader.rest().starts_with("..")
}

fn read_word(reader: &mut TextReader) -> ItemKind {
    let rest = reader.rest();
    let length = rest
        .find(|character: char| !character.is_alphabetic())
        .unwrap_or(rest.len());
    let word = rest[..length].to_lowercase();
    *reader = after(*reader, length);
    ItemKind::Word(if word == "δ" {
        "delta".to_string()
    } else {
        word
    })
}

fn after(mut reader: TextReader, length: usize) -> TextReader {
    let rest = &reader.rest()[..length];
    for character in rest.chars() {
        reader.advance(character);
    }
    reader
}

fn reason_with_start_of_text(error: Error, reader: TextReader) -> String {
    let start: String = reader
        .rest()
        .split([',', ';', '\n'])
        .next()
        .unwrap_or_default()
        .chars()
        .take(24)
        .collect();
    match error {
        Error::Text { reason, .. } => format!("{:?}: {reason}", start.trim()),
        other => other.to_string(),
    }
}

fn degree_mark_follows(mut reader: TextReader) -> bool {
    reader.skip_spaces();
    reader.take_word(DEGREE_MARKS)
}

fn dashed_angle_follows(rest: &str) -> bool {
    let is_digits =
        |part: &str| !part.is_empty() && part.chars().all(|character| character.is_ascii_digit());
    let end = rest
        .find(|character: char| !(character.is_ascii_digit() || character == '-'))
        .unwrap_or(rest.len());
    let parts: Vec<&str> = rest[..end].split('-').collect();
    parts.len() == 3 && parts.into_iter().all(is_digits)
}

fn read_bearing(reader: &mut TextReader) -> Option<ItemKind> {
    let start = *reader;
    let mut angle_start = *reader;
    if !angle_start.take_word(&["north", "south", "n", "s"]) {
        return None;
    }
    angle_start.take_word(&["."]);
    angle_start.skip_spaces();
    if !angle_start.number_follows() {
        return None;
    }
    let mut end = start;
    match Direction::read_quadrant_bearing(&mut end, AngleNotation::AsWritten) {
        Ok(direction) => {
            let written = &start.rest()[..end.offset() - start.offset()];
            // "N 45° easterly"
            let ends_inside_a_word = written.ends_with(char::is_alphabetic)
                && end.peek().is_some_and(char::is_alphabetic);
            if ends_inside_a_word {
                return None;
            }
            *reader = end;
            Some(ItemKind::Direction(direction))
        }
        Err(error) => {
            let mut after_number = angle_start;
            after_number.number().ok()?;
            let is_angle =
                degree_mark_follows(after_number) || dashed_angle_follows(angle_start.rest());
            is_angle.then(|| {
                *reader = after_number;
                ItemKind::BadDirection(reason_with_start_of_text(error, start))
            })
        }
    }
}

fn read_number_with_thousands(reader: &mut TextReader) -> Option<WrittenValue> {
    let rest = reader.rest();
    let mut length = rest.find(|character: char| !character.is_ascii_digit())?;
    let is_group = |text: &str| {
        text.len() >= 4
            && text.starts_with(',')
            && text.as_bytes()[1..4].iter().all(u8::is_ascii_digit)
            && !text.as_bytes().get(4).is_some_and(u8::is_ascii_digit)
    };
    if length == 0 || length > 3 || !is_group(&rest[length..]) {
        return None;
    }
    while is_group(&rest[length..]) {
        length += 4;
    }
    let decimals = rest[length..].strip_prefix('.').map_or(0, |decimals| {
        1 + decimals
            .find(|character: char| !character.is_ascii_digit())
            .unwrap_or(decimals.len())
    });
    let digits = rest[..length + decimals].replace(',', "");
    let number = TextReader::new(&digits).number().ok()?;
    *reader = after(*reader, length + decimals);
    Some(number)
}

fn read_unit(reader: &mut TextReader) -> Option<UnitWord> {
    let mut end = *reader;
    end.take_word(&["-"]);
    end.skip_spaces();
    let is_us = end.take_word(&["u.s.", "us "]);
    end.skip_spaces();
    let is_survey = end.take_word(&["survey"]) || is_us;
    let is_international = end.take_word(&["international"]);
    end.skip_spaces();
    let unit = UNIT_WORDS.iter().find_map(|(words, unit)| {
        words.iter().find_map(|word| {
            let mut after_word = end;
            let is_whole_word = after_word.take_word(&[word])
                && !after_word.peek().is_some_and(char::is_alphanumeric);
            is_whole_word.then_some((after_word, *unit))
        })
    });
    let (after_word, unit) = unit?;
    *reader = after_word;
    Some(match unit {
        UnitWord::Foot if is_survey => UnitWord::UsSurveyFoot,
        UnitWord::Foot if is_international => UnitWord::InternationalFoot,
        unit => unit,
    })
}

fn take_fraction(reader: &mut TextReader) -> bool {
    let mut end = *reader;
    end.take_word(&["-"]);
    end.skip_spaces();
    let is_fraction = end.number().is_ok() && end.take_word(&["/"]) && end.number().is_ok();
    if is_fraction {
        *reader = end;
    }
    is_fraction
}

fn take_smaller_length(reader: &mut TextReader) -> bool {
    let mut end = *reader;
    end.take_word(&[","]);
    end.skip_spaces();
    end.take_word(&["and"]);
    end.skip_spaces();
    let has_number = take_fraction(&mut end) || end.number().is_ok();
    end.skip_spaces();
    let is_smaller_length = has_number
        && end.take_word(SMALLER_UNITS)
        && !end.peek().is_some_and(char::is_alphanumeric);
    if is_smaller_length {
        *reader = end;
    }
    is_smaller_length
}

fn read_quantity(reader: &mut TextReader) -> ItemKind {
    let start = *reader;
    let written_since_start = |end: &TextReader| {
        let length = end.offset() - start.offset();
        start.rest()[..length].trim().to_string()
    };
    if take_fraction(reader) {
        return match read_unit(reader) {
            Some(_) => ItemKind::BadLength(format!(
                "{:?} is a fraction, and distances are read as decimals",
                written_since_start(reader)
            )),
            None => ItemKind::Fraction,
        };
    }
    let mut after_number = *reader;
    let number = match read_number_with_thousands(&mut after_number) {
        Some(number) => number,
        None => after_number.number().expect("a digit starts this item"),
    };
    if degree_mark_follows(after_number) || dashed_angle_follows(start.rest()) {
        let mut end = start;
        return match read_angle(&mut end, AngleNotation::AsWritten) {
            Ok(angle) => {
                *reader = end;
                ItemKind::Angle(Ok(angle))
            }
            Err(error) => {
                *reader = after_number;
                ItemKind::Angle(Err(reason_with_start_of_text(error, start)))
            }
        };
    }
    *reader = after_number;
    let mut after_fraction = after_number;
    if take_fraction(&mut after_fraction) && read_unit(&mut after_fraction).is_some() {
        *reader = after_fraction;
        return ItemKind::BadLength(format!(
            "{:?} has a fraction, and distances are read as decimals",
            written_since_start(reader)
        ));
    }
    let Some(unit) = read_unit(reader) else {
        return ItemKind::Number(number);
    };
    if take_smaller_length(reader) {
        return ItemKind::BadLength(format!("{:?} has two units", written_since_start(reader)));
    }
    ItemKind::Length {
        value: number,
        unit,
    }
}
