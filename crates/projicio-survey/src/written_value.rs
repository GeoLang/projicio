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

    pub(crate) fn scaled(self, factor: f64) -> Self {
        Self {
            value: self.value * factor,
            last_digit: self.last_digit * factor,
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct TextReader<'a> {
    text: &'a str,
    offset: usize,
}

impl<'a> TextReader<'a> {
    pub fn new(text: &'a str) -> Self {
        Self { text, offset: 0 }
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
