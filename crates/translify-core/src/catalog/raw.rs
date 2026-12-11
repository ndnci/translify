//! A JSON parser that keeps the byte span of every node, so that edits can splice the original
//! text instead of serializing it again, and so that keys declared twice in one object can be
//! reported (a parsed map keeps only one of them).

use std::fmt;

/// Text that is not valid JSON.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyntaxError {
    /// 0-based byte offset of the problem.
    pub offset: usize,
    /// What is wrong.
    pub message: String,
}

impl fmt::Display for SyntaxError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} at byte {}", self.message, self.offset)
    }
}

impl std::error::Error for SyntaxError {}

/// A JSON value and its byte span in the text.
#[derive(Debug)]
pub(crate) struct Node {
    /// Offset of its first byte.
    pub start: usize,
    /// Offset just past its last byte.
    pub end: usize,
    /// What it is.
    pub kind: Kind,
}

/// The kind of a [`Node`].
#[derive(Debug)]
pub(crate) enum Kind {
    /// An object and its members, in document order, duplicates included.
    Object(Vec<Member>),
    /// An array and its elements.
    Array(Vec<Node>),
    /// A string, a number, `true`, `false` or `null`.
    Scalar,
}

/// A member of an object.
#[derive(Debug)]
pub(crate) struct Member {
    /// The decoded key.
    pub key: String,
    /// Offset of the key's opening quote.
    pub key_start: usize,
    /// Offset just past the key's closing quote.
    pub key_end: usize,
    /// The value.
    pub value: Node,
}

/// The byte order mark some editors put at the start of a file.
pub(crate) const BYTE_ORDER_MARK: char = '\u{feff}';

/// Nesting deeper than this is refused rather than risking the stack.
const MAX_DEPTH: usize = 512;

/// Parses `text`, which may start with a byte order mark.
pub(crate) fn parse(text: &str) -> Result<Node, SyntaxError> {
    let mut parser = Parser { bytes: text.as_bytes(), pos: 0, depth: 0 };
    if text.starts_with(BYTE_ORDER_MARK) {
        parser.pos = BYTE_ORDER_MARK.len_utf8();
    }
    parser.skip_whitespace();
    let node = parser.value()?;
    parser.skip_whitespace();
    if parser.pos != parser.bytes.len() {
        return Err(parser.error("unexpected content after the root value"));
    }
    Ok(node)
}

struct Parser<'a> {
    bytes: &'a [u8],
    pos: usize,
    depth: usize,
}

impl Parser<'_> {
    fn error(&self, message: &str) -> SyntaxError {
        SyntaxError { offset: self.pos, message: message.to_owned() }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn skip_whitespace(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.pos += 1;
        }
    }

    fn expect(&mut self, byte: u8, message: &str) -> Result<(), SyntaxError> {
        if self.peek() == Some(byte) {
            self.pos += 1;
            Ok(())
        } else {
            Err(self.error(message))
        }
    }

    fn value(&mut self) -> Result<Node, SyntaxError> {
        match self.peek() {
            Some(b'{') => self.nested(Self::object),
            Some(b'[') => self.nested(Self::array),
            Some(b'"') => {
                let start = self.pos;
                self.string()?;
                Ok(Node { start, end: self.pos, kind: Kind::Scalar })
            }
            Some(_) => self.scalar(),
            None => Err(self.error("unexpected end of the text")),
        }
    }

    fn nested(&mut self, parse: fn(&mut Self) -> Result<Node, SyntaxError>) -> Result<Node, SyntaxError> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err(self.error("nesting is too deep"));
        }
        let node = parse(self);
        self.depth -= 1;
        node
    }

    fn object(&mut self) -> Result<Node, SyntaxError> {
        let start = self.pos;
        self.pos += 1;
        let mut members = Vec::new();
        self.skip_whitespace();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            return Ok(Node { start, end: self.pos, kind: Kind::Object(members) });
        }
        loop {
            if self.peek() != Some(b'"') {
                return Err(self.error("expected a key"));
            }
            let key_start = self.pos;
            let key = self.string()?;
            let key_end = self.pos;
            self.skip_whitespace();
            self.expect(b':', "expected `:`")?;
            self.skip_whitespace();
            let value = self.value()?;
            members.push(Member { key, key_start, key_end, value });
            self.skip_whitespace();
            match self.peek() {
                Some(b',') => {
                    self.pos += 1;
                    self.skip_whitespace();
                }
                Some(b'}') => {
                    self.pos += 1;
                    return Ok(Node { start, end: self.pos, kind: Kind::Object(members) });
                }
                _ => return Err(self.error("expected `,` or `}`")),
            }
        }
    }

    fn array(&mut self) -> Result<Node, SyntaxError> {
        let start = self.pos;
        self.pos += 1;
        let mut elements = Vec::new();
        self.skip_whitespace();
        if self.peek() == Some(b']') {
            self.pos += 1;
            return Ok(Node { start, end: self.pos, kind: Kind::Array(elements) });
        }
        loop {
            elements.push(self.value()?);
            self.skip_whitespace();
            match self.peek() {
                Some(b',') => {
                    self.pos += 1;
                    self.skip_whitespace();
                }
                Some(b']') => {
                    self.pos += 1;
                    return Ok(Node { start, end: self.pos, kind: Kind::Array(elements) });
                }
                _ => return Err(self.error("expected `,` or `]`")),
            }
        }
    }

    fn scalar(&mut self) -> Result<Node, SyntaxError> {
        let start = self.pos;
        while matches!(self.peek(), Some(byte) if byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'-' | b'.')) {
            self.pos += 1;
        }
        let token = &self.bytes[start..self.pos];
        let valid =
            matches!(token, b"true" | b"false" | b"null") || token.first().is_some_and(|byte| *byte == b'-' || byte.is_ascii_digit());
        if valid {
            Ok(Node { start, end: self.pos, kind: Kind::Scalar })
        } else {
            Err(SyntaxError { offset: start, message: "unexpected token".into() })
        }
    }

    /// Reads a string starting at its opening quote, and returns it decoded.
    fn string(&mut self) -> Result<String, SyntaxError> {
        let start = self.pos;
        self.pos += 1;
        let mut out = Vec::new();
        loop {
            let Some(byte) = self.peek() else {
                return Err(SyntaxError { offset: start, message: "unterminated string".into() });
            };
            self.pos += 1;
            match byte {
                b'"' => break,
                b'\\' => self.escape(&mut out)?,
                _ => out.push(byte),
            }
        }
        // Only ASCII bytes were split or replaced, so the bytes are still UTF-8.
        String::from_utf8(out).map_err(|_| SyntaxError { offset: start, message: "invalid UTF-8 in a string".into() })
    }

    fn escape(&mut self, out: &mut Vec<u8>) -> Result<(), SyntaxError> {
        let Some(byte) = self.peek() else {
            return Err(self.error("unterminated escape"));
        };
        self.pos += 1;
        let decoded = match byte {
            b'"' | b'\\' | b'/' => byte,
            b'b' => 0x08,
            b'f' => 0x0c,
            b'n' => b'\n',
            b'r' => b'\r',
            b't' => b'\t',
            b'u' => {
                let unit = self.hex4()?;
                let code = if (0xd800..0xdc00).contains(&unit) && self.bytes[self.pos..].starts_with(b"\\u") {
                    let saved = self.pos;
                    self.pos += 2;
                    let low = self.hex4()?;
                    if (0xdc00..0xe000).contains(&low) {
                        0x10000 + ((u32::from(unit) - 0xd800) << 10) + (u32::from(low) - 0xdc00)
                    } else {
                        self.pos = saved;
                        u32::from(char::REPLACEMENT_CHARACTER)
                    }
                } else {
                    u32::from(unit)
                };
                let character = char::from_u32(code).unwrap_or(char::REPLACEMENT_CHARACTER);
                let mut buffer = [0; 4];
                out.extend_from_slice(character.encode_utf8(&mut buffer).as_bytes());
                return Ok(());
            }
            _ => return Err(self.error("invalid escape")),
        };
        out.push(decoded);
        Ok(())
    }

    fn hex4(&mut self) -> Result<u16, SyntaxError> {
        let digits = self.bytes.get(self.pos..self.pos + 4).ok_or_else(|| self.error("truncated \\u escape"))?;
        let text = std::str::from_utf8(digits).map_err(|_| self.error("invalid \\u escape"))?;
        let unit = u16::from_str_radix(text, 16).map_err(|_| self.error("invalid \\u escape"))?;
        self.pos += 4;
        Ok(unit)
    }
}

/// Maps byte offsets to 1-based lines and 0-based columns counted in UTF-16 code units, as
/// editors and Translify 1 reports count them. `\r\n`, `\r` and `\n` each end a line.
#[derive(Debug)]
pub(crate) struct Lines<'a> {
    text: &'a str,
    starts: Vec<usize>,
}

impl<'a> Lines<'a> {
    pub fn new(text: &'a str) -> Self {
        let bytes = text.as_bytes();
        let mut starts = vec![0];
        let mut index = 0;
        while index < bytes.len() {
            match bytes[index] {
                b'\r' if bytes.get(index + 1) == Some(&b'\n') => {
                    index += 2;
                    starts.push(index);
                }
                b'\r' | b'\n' => {
                    index += 1;
                    starts.push(index);
                }
                _ => index += 1,
            }
        }
        Self { text, starts }
    }

    /// The line and column of a byte offset.
    pub fn position(&self, offset: usize) -> (u32, u32) {
        let line = self.starts.partition_point(|start| *start <= offset).saturating_sub(1);
        let start = self.starts[line];
        let column = self.text.get(start..offset).map_or(0, |prefix| prefix.encode_utf16().count());
        (to_u32(line + 1), to_u32(column))
    }
}

fn to_u32(value: usize) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_spans_and_duplicate_members() {
        let text = r#"{"a": {"b": 1, "b": "x\"y"}, "c": [true, null]}"#;
        let root = parse(text).unwrap();
        let Kind::Object(members) = &root.kind else { panic!("not an object") };
        assert_eq!(members.len(), 2);
        assert_eq!(&text[members[0].key_start..members[0].key_end], r#""a""#);
        let Kind::Object(inner) = &members[0].value.kind else { panic!("not an object") };
        assert_eq!(inner.iter().map(|member| member.key.as_str()).collect::<Vec<_>>(), ["b", "b"]);
        assert_eq!(&text[inner[1].value.start..inner[1].value.end], r#""x\"y""#);
        assert!(matches!(members[1].value.kind, Kind::Array(ref elements) if elements.len() == 2));
    }

    #[test]
    fn decodes_escapes() {
        let root = parse(r#"{"é😀\n\/": 0}"#).unwrap();
        let Kind::Object(members) = &root.kind else { panic!("not an object") };
        assert_eq!(members[0].key, "\u{e9}\u{1f600}\n/");
    }

    #[test]
    fn rejects_invalid_text() {
        assert!(parse("{").is_err());
        assert!(parse(r#"{"a" 1}"#).is_err());
        assert!(parse(r#"{"a": 1,}"#).is_err());
        assert!(parse("{} x").is_err());
        assert!(parse(&"[".repeat(MAX_DEPTH + 1)).is_err());
    }

    #[test]
    fn counts_lines_and_utf16_columns() {
        let text = "a\r\nb\rc\n\u{1f600}x";
        let lines = Lines::new(text);
        assert_eq!(lines.position(0), (1, 0));
        assert_eq!(lines.position(3), (2, 0));
        assert_eq!(lines.position(5), (3, 0));
        assert_eq!(lines.position(text.len() - 1), (4, 2));
    }
}
