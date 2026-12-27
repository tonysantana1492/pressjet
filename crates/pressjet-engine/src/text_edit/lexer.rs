//! Reads a content stream operator by operator with the bytes each one takes, so an edit can
//! replace the operators it changes and keep every other byte of the page.

use std::ops::Range;

/// The most operators read from one content stream.
const MAX_OPERATORS: usize = 2_000_000;
/// The most operands kept before an operator; readers ignore the rest.
const MAX_OPERANDS: usize = 64;
const MAX_ITEMS: usize = 1 << 20;
const MAX_DEPTH: usize = 32;

/// The stream cannot be read to its end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Unreadable;

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Operand {
    Number(f64),
    Name(Vec<u8>),
    Text(Vec<u8>),
    Array(Vec<Operand>),
    Dictionary(Vec<(Vec<u8>, Operand)>),
    Other,
}

impl Operand {
    pub fn number(&self) -> Option<f64> {
        if let Operand::Number(value) = self { Some(*value) } else { None }
    }

    pub fn name(&self) -> Option<&[u8]> {
        if let Operand::Name(name) = self { Some(name) } else { None }
    }

    /// The value of a dictionary's `key`.
    pub fn get(&self, key: &[u8]) -> Option<&Operand> {
        let Operand::Dictionary(entries) = self else { return None };
        entries.iter().find(|(name, _)| name == key).map(|(_, value)| value)
    }
}

/// An operator and the bytes it takes, from its first operand to its own last byte.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Operator<'a> {
    pub name: &'a [u8],
    pub range: Range<usize>,
}

pub(super) struct Lexer<'a> {
    data: &'a [u8],
    at: usize,
    count: usize,
    /// The operands of the operator last returned.
    pub operands: Vec<Operand>,
}

enum Token<'a> {
    Operand(Operand),
    Word(&'a [u8]),
    CloseArray,
    CloseDictionary,
    End,
}

fn is_space(byte: u8) -> bool {
    matches!(byte, 0 | 9 | 10 | 12 | 13 | 32)
}

fn is_delimiter(byte: u8) -> bool {
    matches!(byte, b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'{' | b'}' | b'/' | b'%')
}

fn hex(byte: u8) -> Option<u8> {
    char::from(byte).to_digit(16).map(|digit| digit as u8)
}

/// A number as readers accept it, including `--5`, `.5` and `4.`.
fn number(word: &[u8]) -> Option<f64> {
    if !matches!(word.first()?, b'0'..=b'9' | b'+' | b'-' | b'.') {
        return None;
    }
    let text = std::str::from_utf8(word).ok()?;
    let digits = text.trim_start_matches(['+', '-']);
    if !digits.bytes().all(|byte| byte.is_ascii_digit() || byte == b'.')
        || !digits.bytes().any(|byte| byte.is_ascii_digit())
    {
        return None;
    }
    let value: f64 = digits.parse().ok()?;
    Some(if text.starts_with('-') { -value } else { value })
}

impl<'a> Lexer<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Lexer { data, at: 0, count: 0, operands: Vec::new() }
    }

    /// The next operator, `None` at the end of the stream.
    pub fn next(&mut self) -> Result<Option<Operator<'a>>, Unreadable> {
        self.operands.clear();
        self.skip_space();
        let start = self.at;
        loop {
            match self.token(0)? {
                Token::Operand(operand) => {
                    if self.operands.len() == MAX_OPERANDS {
                        return Err(Unreadable);
                    }
                    self.operands.push(operand);
                }
                Token::Word(name) => {
                    self.count += 1;
                    if self.count > MAX_OPERATORS {
                        return Err(Unreadable);
                    }
                    if name == b"BI" {
                        self.inline_image()?;
                    }
                    return Ok(Some(Operator { name, range: start..self.at }));
                }
                // Operands without an operator at the end of the stream draw nothing.
                Token::End => return Ok(None),
                Token::CloseArray | Token::CloseDictionary => return Err(Unreadable),
            }
        }
    }

    /// Byte ranges of the specified entries in a BDC operator's inline property dictionary.
    pub(super) fn dictionary_entry_ranges(
        &mut self,
        wanted: &[u8],
    ) -> Result<Vec<Range<usize>>, Unreadable> {
        if !matches!(self.token(0)?, Token::Operand(Operand::Name(_))) {
            return Err(Unreadable);
        }
        self.skip_space();
        if self.peek(0) != Some(b'<') || self.peek(1) != Some(b'<') {
            return Err(Unreadable);
        }
        self.at += 2;
        let mut ranges = Vec::new();
        loop {
            self.skip_space();
            let start = self.at;
            match self.token(1)? {
                Token::CloseDictionary => return Ok(ranges),
                Token::Operand(Operand::Name(key)) => {
                    if !matches!(self.token(1)?, Token::Operand(_)) {
                        return Err(Unreadable);
                    }
                    if key == wanted {
                        ranges.push(start..self.at);
                    }
                }
                _ => return Err(Unreadable),
            }
        }
    }

    fn peek(&self, ahead: usize) -> Option<u8> {
        self.data.get(self.at + ahead).copied()
    }

    fn skip_space(&mut self) {
        while let Some(byte) = self.peek(0) {
            if byte == b'%' {
                while self.peek(0).is_some_and(|byte| !matches!(byte, b'\r' | b'\n')) {
                    self.at += 1;
                }
            } else if is_space(byte) {
                self.at += 1;
            } else {
                break;
            }
        }
    }

    fn token(&mut self, depth: usize) -> Result<Token<'a>, Unreadable> {
        if depth > MAX_DEPTH {
            return Err(Unreadable);
        }
        self.skip_space();
        let Some(byte) = self.peek(0) else { return Ok(Token::End) };
        let operand = match byte {
            b'/' => {
                self.at += 1;
                Operand::Name(self.name())
            }
            b'(' => Operand::Text(self.literal()?),
            b'<' if self.peek(1) == Some(b'<') => {
                self.at += 2;
                let mut entries = Vec::new();
                loop {
                    match self.token(depth + 1)? {
                        Token::CloseDictionary => break,
                        Token::Operand(Operand::Name(key)) => match self.token(depth + 1)? {
                            Token::Operand(value) if entries.len() < 1024 => {
                                entries.push((key, value));
                            }
                            _ => return Err(Unreadable),
                        },
                        _ => return Err(Unreadable),
                    }
                }
                Operand::Dictionary(entries)
            }
            b'<' => Operand::Text(self.hexadecimal()?),
            b'[' => {
                self.at += 1;
                let mut items = Vec::new();
                loop {
                    match self.token(depth + 1)? {
                        Token::CloseArray => break,
                        Token::Operand(item) if items.len() < MAX_ITEMS => items.push(item),
                        _ => return Err(Unreadable),
                    }
                }
                Operand::Array(items)
            }
            b']' => {
                self.at += 1;
                return Ok(Token::CloseArray);
            }
            b'>' if self.peek(1) == Some(b'>') => {
                self.at += 2;
                return Ok(Token::CloseDictionary);
            }
            b')' | b'>' | b'{' | b'}' => return Err(Unreadable),
            _ => {
                let start = self.at;
                while self.peek(0).is_some_and(|byte| !is_space(byte) && !is_delimiter(byte)) {
                    self.at += 1;
                }
                let word = &self.data[start..self.at];
                match word {
                    b"true" | b"false" | b"null" => Operand::Other,
                    _ => match number(word) {
                        Some(value) => Operand::Number(value),
                        None if word[0].is_ascii_digit() || matches!(word[0], b'+' | b'-') => {
                            return Err(Unreadable);
                        }
                        None => return Ok(Token::Word(word)),
                    },
                }
            }
        };
        Ok(Token::Operand(operand))
    }

    fn name(&mut self) -> Vec<u8> {
        let mut name = Vec::new();
        while let Some(byte) = self.peek(0).filter(|byte| !is_space(*byte) && !is_delimiter(*byte))
        {
            self.at += 1;
            let escaped = (byte == b'#')
                .then(|| Some(hex(self.peek(0)?)? << 4 | hex(self.peek(1)?)?))
                .flatten();
            if let Some(value) = escaped {
                self.at += 2;
                name.push(value);
            } else {
                name.push(byte);
            }
        }
        name
    }

    fn literal(&mut self) -> Result<Vec<u8>, Unreadable> {
        self.at += 1;
        let mut text = Vec::new();
        let mut open = 1usize;
        loop {
            let byte = self.peek(0).ok_or(Unreadable)?;
            self.at += 1;
            match byte {
                b'(' => open += 1,
                b')' => {
                    open -= 1;
                    if open == 0 {
                        return Ok(text);
                    }
                }
                b'\r' => {
                    if self.peek(0) == Some(b'\n') {
                        self.at += 1;
                    }
                    text.push(b'\n');
                    continue;
                }
                b'\\' => {
                    let escape = self.peek(0).ok_or(Unreadable)?;
                    self.at += 1;
                    match escape {
                        b'n' => text.push(b'\n'),
                        b'r' => text.push(b'\r'),
                        b't' => text.push(b'\t'),
                        b'b' => text.push(8),
                        b'f' => text.push(12),
                        b'\r' => {
                            if self.peek(0) == Some(b'\n') {
                                self.at += 1;
                            }
                        }
                        b'\n' => {}
                        b'0'..=b'7' => {
                            let mut value = u32::from(escape - b'0');
                            for _ in 0..2 {
                                let Some(digit @ b'0'..=b'7') = self.peek(0) else { break };
                                value = value * 8 + u32::from(digit - b'0');
                                self.at += 1;
                            }
                            text.push(value as u8);
                        }
                        other => text.push(other),
                    }
                    continue;
                }
                _ => {}
            }
            text.push(byte);
        }
    }

    fn hexadecimal(&mut self) -> Result<Vec<u8>, Unreadable> {
        self.at += 1;
        let mut text = Vec::new();
        let mut high = None;
        loop {
            let byte = self.peek(0).ok_or(Unreadable)?;
            self.at += 1;
            if byte == b'>' {
                text.extend(high.map(|digit: u8| digit << 4));
                return Ok(text);
            }
            if is_space(byte) {
                continue;
            }
            let digit = hex(byte).ok_or(Unreadable)?;
            match high.take() {
                None => high = Some(digit),
                Some(first) => text.push(first << 4 | digit),
            }
        }
    }

    /// Moves past an inline image, whose `BI` was just read, to the end of its `EI`.
    fn inline_image(&mut self) -> Result<(), Unreadable> {
        let mut entries = Vec::new();
        loop {
            match self.token(1)? {
                Token::Word(b"ID") => break,
                Token::Operand(Operand::Name(key)) => match self.token(1)? {
                    Token::Operand(value) if entries.len() < 64 => entries.push((key, value)),
                    _ => return Err(Unreadable),
                },
                _ => return Err(Unreadable),
            }
        }
        // One whitespace character separates ID from the data.
        self.at += 1;
        let start = self.at;
        let ends_at = |at: usize| {
            self.data.get(at..at + 2) == Some(b"EI")
                && self.data.get(at + 2).is_none_or(|byte| is_space(*byte))
        };

        if let Some(length) = raw_length(&Operand::Dictionary(entries)) {
            let mut at = start.saturating_add(length);
            while self.data.get(at).is_some_and(|byte| is_space(*byte)) {
                at += 1;
            }
            if ends_at(at) {
                self.at = at + 2;
                return Ok(());
            }
        }

        // Compressed data may hold the letters EI: what follows the real one is text again.
        let found = (start..self.data.len().saturating_sub(1)).find(|&at| {
            (at == start || is_space(self.data[at - 1]))
                && ends_at(at)
                && self.data[at + 2..]
                    .iter()
                    .take(12)
                    .all(|byte| is_space(*byte) || (0x20..0x7f).contains(byte))
        });
        self.at = found.ok_or(Unreadable)? + 2;
        Ok(())
    }
}

/// The bytes of an inline image without a filter.
fn raw_length(image: &Operand) -> Option<usize> {
    let either = |short: &[u8], long: &[u8]| image.get(short).or_else(|| image.get(long));
    if either(b"F", b"Filter").is_some() {
        return None;
    }
    let size = |operand: Option<&Operand>| {
        operand?.number().filter(|value| (1.0..=65_535.0).contains(value)).map(|value| value as u64)
    };
    let width = size(either(b"W", b"Width"))?;
    let height = size(either(b"H", b"Height"))?;
    let (components, bits) = match either(b"CS", b"ColorSpace") {
        None => (1, 1),
        Some(space) => {
            let components = match space.name()? {
                b"G" | b"DeviceGray" => 1,
                b"RGB" | b"DeviceRGB" => 3,
                b"CMYK" | b"DeviceCMYK" => 4,
                _ => return None,
            };
            (components, size(either(b"BPC", b"BitsPerComponent")).unwrap_or(1))
        }
    };
    usize::try_from((width * components * bits).div_ceil(8) * height).ok()
}

#[cfg(test)]
mod tests {
    use super::{Lexer, Operand, Unreadable};

    fn read(data: &[u8]) -> Result<Vec<(String, String, Vec<Operand>)>, Unreadable> {
        let mut lexer = Lexer::new(data);
        let mut found = Vec::new();
        while let Some(operator) = lexer.next()? {
            found.push((
                String::from_utf8_lossy(operator.name).into_owned(),
                String::from_utf8_lossy(&data[operator.range]).into_owned(),
                std::mem::take(&mut lexer.operands),
            ));
        }
        Ok(found)
    }

    #[test]
    fn operators_keep_the_bytes_they_take() {
        let found =
            read(b"q\n1 0 0 1 10 .5 cm % note )\n/F1 12 Tf[(a\\)\\050)-20.5<4 1 4>]TJ T*\n")
                .unwrap();
        let bytes: Vec<&str> = found.iter().map(|(_, bytes, _)| bytes.as_str()).collect();
        assert_eq!(
            bytes,
            ["q", "1 0 0 1 10 .5 cm", "/F1 12 Tf", "[(a\\)\\050)-20.5<4 1 4>]TJ", "T*"]
        );
        assert_eq!(
            found[3].2,
            [Operand::Array(vec![
                Operand::Text(b"a)(".to_vec()),
                Operand::Number(-20.5),
                Operand::Text(vec![0x41, 0x40]),
            ])]
        );
    }

    #[test]
    fn inline_images_are_one_operator() {
        let raw = b"BI /W 4 /H 2 /BPC 8 /CS /G ID EI EI EI EI Q";
        let found = read(raw).unwrap();
        assert_eq!(found[0].1, "BI /W 4 /H 2 /BPC 8 /CS /G ID EI EI EI EI");
        assert_eq!(found[1].0, "Q");

        let mut packed = b"BI /W 4 /H 2 /F /Fl ID \x01 EI \xff\x00 EI\nBT ET".to_vec();
        let found = read(&packed).unwrap();
        assert_eq!(
            found.iter().map(|(name, ..)| name.as_str()).collect::<Vec<_>>(),
            ["BI", "BT", "ET"]
        );
        packed.truncate(20);
        assert_eq!(read(&packed), Err(Unreadable));
    }

    #[test]
    fn damaged_streams_are_refused() {
        for data in
            [&b"(open Tj"[..], b"<41 Tj", b"[(a) TJ", b"<</A 1 BDC", b"] TJ", b"1x2 Td", b"<4G> Tj"]
        {
            assert_eq!(read(data), Err(Unreadable), "{}", String::from_utf8_lossy(data));
        }
        let mut deep = vec![b'['; 40];
        deep.extend(vec![b']'; 40]);
        deep.extend(b" TJ");
        assert_eq!(read(&deep), Err(Unreadable));
        assert_eq!(read(b"1 2").unwrap(), []);
    }
}
