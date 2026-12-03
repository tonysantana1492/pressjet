//! A streaming reader of content streams that keeps only what the cost bound needs: each
//! operator in turn, and its operands summarised, without building the stream's operations.

/// Nesting of arrays and dictionaries followed at most; deeper values are skipped.
const MAX_DEPTH: u8 = 16;
/// Entries kept of an inline image's dictionary.
const MAX_ENTRIES: usize = 64;

/// An operand, summarised.
pub(super) enum Value {
    Number(f64),
    Name(Vec<u8>),
    /// A string, by the bytes it holds at most.
    Text(u64),
    /// An array: its items when they are kept, the bytes of its strings, and the sum and count
    /// of its numbers.
    Array {
        items: Vec<Value>,
        text: u64,
        sum: f64,
        numbers: usize,
    },
    /// A dictionary, with its entries when they are kept.
    Dictionary(Vec<(Vec<u8>, Value)>),
    Other,
}

pub(super) enum Token<'b> {
    Operator(&'b [u8]),
    Operand(Value),
    /// An inline image: its dictionary and its data.
    Image {
        entries: Vec<(Vec<u8>, Value)>,
        data: &'b [u8],
    },
}

pub(super) struct Lexer<'b> {
    bytes: &'b [u8],
    at: usize,
}

fn white(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\n' | b'\r' | b'\x0c' | b'\0')
}

fn delimiter(byte: u8) -> bool {
    matches!(byte, b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'{' | b'}' | b'/' | b'%')
}

impl<'b> Lexer<'b> {
    pub(super) fn new(bytes: &'b [u8]) -> Self {
        Self { bytes, at: 0 }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.at).copied()
    }

    fn skip_space(&mut self) {
        while let Some(byte) = self.peek() {
            if white(byte) {
                self.at += 1;
            } else if byte == b'%' {
                while self.peek().is_some_and(|byte| byte != b'\n' && byte != b'\r') {
                    self.at += 1;
                }
            } else {
                break;
            }
        }
    }

    /// A run of regular characters.
    fn word(&mut self) -> &'b [u8] {
        let start = self.at;
        while self.peek().is_some_and(|byte| !white(byte) && !delimiter(byte)) {
            self.at += 1;
        }
        &self.bytes[start..self.at]
    }

    /// The bytes of a literal string, the opening parenthesis read.
    fn literal(&mut self) -> u64 {
        let (mut depth, mut count) = (1u32, 0u64);
        while let Some(byte) = self.peek() {
            self.at += 1;
            match byte {
                b'\\' => self.at += 1,
                b'(' => depth += 1,
                b')' => {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
                _ => {}
            }
            count += 1;
        }
        count
    }

    /// The bytes of a hexadecimal string, the opening bracket read.
    fn hexadecimal(&mut self) -> u64 {
        let mut digits = 0u64;
        while let Some(byte) = self.peek() {
            self.at += 1;
            if byte == b'>' {
                break;
            }
            if byte.is_ascii_hexdigit() {
                digits += 1;
            }
        }
        digits.div_ceil(2)
    }

    /// The next value, or `None` at an operator, a closing delimiter or the end.
    fn value(&mut self, depth: u8, keep: bool) -> Option<Value> {
        self.skip_space();
        let byte = self.peek()?;
        match byte {
            b'/' => {
                self.at += 1;
                Some(Value::Name(self.word().to_vec()))
            }
            b'(' => {
                self.at += 1;
                Some(Value::Text(self.literal()))
            }
            b'<' if self.bytes.get(self.at + 1) == Some(&b'<') => {
                self.at += 2;
                let mut entries = Vec::new();
                loop {
                    self.skip_space();
                    match self.peek() {
                        None => break,
                        Some(b'>') => {
                            self.at += 2;
                            break;
                        }
                        _ => {}
                    }
                    let key = match self.value(depth + 1, false) {
                        Some(Value::Name(key)) => key,
                        Some(_) => continue,
                        None => {
                            // Anything else ends the dictionary where a key was expected.
                            self.at += 1;
                            continue;
                        }
                    };
                    let value = self.value(depth + 1, keep).unwrap_or(Value::Other);
                    if keep && depth < MAX_DEPTH && entries.len() < MAX_ENTRIES {
                        entries.push((key, value));
                    }
                }
                Some(Value::Dictionary(entries))
            }
            b'<' => {
                self.at += 1;
                Some(Value::Text(self.hexadecimal()))
            }
            b'[' => {
                self.at += 1;
                let (mut items, mut text, mut sum, mut numbers) = (Vec::new(), 0u64, 0f64, 0usize);
                loop {
                    self.skip_space();
                    match self.peek() {
                        None => break,
                        Some(b']') => {
                            self.at += 1;
                            break;
                        }
                        _ => {}
                    }
                    let start = self.at;
                    let Some(item) = self.value(depth + 1, keep) else {
                        // An operator inside an array is skipped.
                        if self.at == start {
                            self.word();
                            if self.at == start {
                                self.at += 1;
                            }
                        }
                        continue;
                    };
                    match &item {
                        Value::Number(number) => {
                            sum += number.abs();
                            numbers += 1;
                        }
                        Value::Text(bytes) => text = text.saturating_add(*bytes),
                        Value::Array { text: inner, .. } => text = text.saturating_add(*inner),
                        _ => {}
                    }
                    if keep && depth < MAX_DEPTH && items.len() < MAX_ENTRIES {
                        items.push(item);
                    }
                }
                Some(Value::Array { items, text, sum, numbers })
            }
            b')' | b'>' | b']' | b'{' | b'}' => {
                self.at += 1;
                Some(Value::Other)
            }
            _ => {
                let start = self.at;
                let word = self.word();
                if word.is_empty() {
                    self.at += 1;
                    return Some(Value::Other);
                }
                if let Some(number) = std::str::from_utf8(word)
                    .ok()
                    .filter(|text| {
                        text.starts_with(|c: char| c.is_ascii_digit() || "+-.".contains(c))
                    })
                    .and_then(|text| text.parse::<f64>().ok())
                {
                    return Some(Value::Number(number));
                }
                if matches!(word, b"true" | b"false" | b"null") {
                    return Some(Value::Other);
                }
                self.at = start;
                None
            }
        }
    }

    /// An inline image after its `BI`: the dictionary up to `ID`, and the data up to an `EI`
    /// standing on its own.
    fn image(&mut self) -> Token<'b> {
        let mut entries = Vec::new();
        loop {
            self.skip_space();
            if self.peek().is_none() {
                break;
            }
            let start = self.at;
            match self.value(0, true) {
                Some(Value::Name(key)) => {
                    let value = self.value(0, true).unwrap_or(Value::Other);
                    if entries.len() < MAX_ENTRIES {
                        entries.push((key, value));
                    }
                }
                Some(_) => {}
                None => {
                    let word = self.word();
                    if word == b"ID" {
                        break;
                    }
                    if self.at == start {
                        self.at += 1;
                    }
                }
            }
        }
        // One white-space byte separates `ID` from the data.
        self.at = (self.at + 1).min(self.bytes.len());
        let start = self.at;
        let mut end = self.bytes.len();
        let mut search = start;
        while let Some(offset) = self.bytes[search..].windows(2).position(|pair| pair == b"EI") {
            let at = search + offset;
            let before = at == start || white(self.bytes[at - 1]);
            let after = self.bytes.get(at + 2).is_none_or(|byte| white(*byte) || delimiter(*byte));
            if before && after {
                end = at;
                break;
            }
            search = at + 1;
        }
        let data = &self.bytes[start..end.max(start)];
        self.at = (end + 2).min(self.bytes.len());
        Token::Image { entries, data }
    }
}

impl<'b> Iterator for Lexer<'b> {
    type Item = Token<'b>;

    fn next(&mut self) -> Option<Token<'b>> {
        self.skip_space();
        self.peek()?;
        if let Some(value) = self.value(0, false) {
            return Some(Token::Operand(value));
        }
        let word = self.word();
        if word == b"BI" {
            return Some(self.image());
        }
        Some(Token::Operator(word))
    }
}
