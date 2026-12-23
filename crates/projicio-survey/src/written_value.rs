use crate::Error;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WrittenValue {
    pub value: f64,
    pub last_digit: f64,
}

impl WrittenValue {
    pub fn parse_length(text: &str) -> Result<Self, Error> {
        let mut reader = TextReader::new(text);
        reader.skip_spaces();
        let length = reader.number()?;
        reader.skip_spaces();
        reader.expect_end()?;
        if length.value == 0.0 {
            return Err(reader.error_at(0, "a length must be above zero"));
        }
        Ok(length)
    }

    pub fn shortest(value: f64) -> Self {
        let decimals = shortest_decimals(value, MOST_LENGTH_DECIMALS);
        Self {
            value: format!("{value:.decimals$}")
                .parse()
                .expect("a formatted number"),
            last_digit: 0.1_f64.powi(decimals as i32),
        }
    }

    pub(crate) fn rounded_to_hundredths(value: f64) -> Self {
        Self {
            value: format!("{value:.2}").parse().expect("a formatted number"),
            last_digit: 0.01,
        }
    }

    pub fn to_text(self) -> String {
        let decimals = (-self.last_digit.log10()).round() as usize;
        format!("{:.decimals$}", self.value)
    }

    pub(crate) fn scaled(self, factor: f64) -> Self {
        Self {
            value: self.value * factor,
            last_digit: self.last_digit * factor,
        }
    }
}

const MOST_LENGTH_DECIMALS: usize = 9;

pub(crate) fn shortest_decimals(value: f64, most: usize) -> usize {
    let tolerance = 0.5 * 0.1_f64.powi(most as i32);
    (0..most)
        .find(|decimals| {
            let scale = 10_f64.powi(*decimals as i32);
            ((value * scale).round() / scale - value).abs() < tolerance
        })
        .unwrap_or(most)
}

#[derive(Clone, Copy)]
pub(crate) struct TextReader<'a> {
    text: &'a str,
    offset: usize,
}

impl<'a> TextReader<'a> {
    pub fn new(text: &'a str) -> Self {
        Self::starting_at(text, 0)
    }

    pub fn starting_at(text: &'a str, offset: usize) -> Self {
        Self { text, offset }
    }

    pub fn offset(&self) -> usize {
        self.offset
    }

    pub fn rest(&self) -> &'a str {
        &self.text[self.offset..]
    }

    pub fn peek(&self) -> Option<char> {
        self.rest().chars().next()
    }

    pub fn advance(&mut self, character: char) {
        self.offset += character.len_utf8();
    }

    pub fn skip_spaces(&mut self) {
        while let Some(character) = self.peek().filter(|character| character.is_whitespace()) {
            self.advance(character);
        }
    }

    pub fn take_word(&mut self, words: &[&str]) -> bool {
        let rest = self.rest();
        let Some(word) = words.iter().find(|word| {
            rest.get(..word.len())
                .is_some_and(|start| start.eq_ignore_ascii_case(word))
        }) else {
            return false;
        };
        self.offset += word.len();
        true
    }

    pub fn number_follows(&self) -> bool {
        self.peek()
            .is_some_and(|character| character.is_ascii_digit() || character == '.')
    }

    pub fn decimals_since(&self, start: usize) -> &'a str {
        self.text[start..self.offset]
            .split_once('.')
            .map_or("", |(_, decimals)| decimals)
    }

    fn digits(&mut self) -> &'a str {
        let rest = self.rest();
        let length = rest
            .find(|character: char| !character.is_ascii_digit())
            .unwrap_or(rest.len());
        self.offset += length;
        &rest[..length]
    }

    pub fn number(&mut self) -> Result<WrittenValue, Error> {
        let start = self.offset;
        let whole = self.digits();
        let decimals = if self.peek() == Some('.') {
            self.advance('.');
            self.digits()
        } else {
            ""
        };
        if whole.is_empty() && decimals.is_empty() {
            self.offset = start;
            return Err(self.error_here("a number belongs here"));
        }
        let value = format!("0{whole}.{decimals}0")
            .parse()
            .expect("digits around a decimal point");
        Ok(WrittenValue {
            value,
            last_digit: 0.1_f64.powi(decimals.len() as i32),
        })
    }

    pub fn expect_end(&self) -> Result<(), Error> {
        match self.peek() {
            None => Ok(()),
            Some(character) => Err(self.error_here(&format!("{character:?} does not belong here"))),
        }
    }

    pub fn error_here(&self, reason: &str) -> Error {
        self.error_at(self.offset, reason)
    }

    pub fn error_at(&self, offset: usize, reason: &str) -> Error {
        Error::Text {
            text: self.text.to_string(),
            position: self.text[..offset].chars().count() + 1,
            reason: reason.to_string(),
        }
    }
}
