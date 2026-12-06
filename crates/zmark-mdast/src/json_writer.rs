//! A small JSON text writer whose output is byte for byte what
//! `serde_json` writes, compact or pretty, but which keeps its nesting
//! on the heap: the tree serializers (this crate's mdast export and the
//! `zmark-json` tree format) drive it from their own work stacks, so a
//! document nested as deep as its input allows serializes without
//! growing the call stack. It is public for `zmark-json` only and is not
//! part of the supported API.
//!
//! Only the shape the serializers need is here: objects whose keys the
//! caller writes in sorted order (the order `serde_json`'s default map
//! produces), arrays, and scalars. Small, shallow values (attributes,
//! a node's `data`) go through [`JsonWriter::value`], which recurses
//! over a [`Json`]; its depth is the value's, never the document's.

use crate::Json;

/// Writes JSON text into a string.
pub struct JsonWriter {
    out: String,
    pretty: bool,
    /// One entry per open container: whether it has a member yet.
    open: Vec<bool>,
}

impl JsonWriter {
    /// A writer producing compact or pretty (two-space) JSON.
    #[must_use]
    pub fn new(pretty: bool) -> Self {
        JsonWriter {
            out: String::new(),
            pretty,
            open: Vec::new(),
        }
    }

    /// The text written so far.
    #[must_use]
    pub fn finish(self) -> String {
        self.out
    }

    fn indent(&mut self) {
        for _ in 0..self.open.len() {
            self.out.push_str("  ");
        }
    }

    /// Starts a member of the innermost container: the separator from
    /// the previous member and, when pretty, the line break and indent.
    fn member(&mut self) {
        let Some(has) = self.open.last_mut() else {
            return;
        };
        let first = !*has;
        *has = true;
        if !first {
            self.out.push(',');
        }
        if self.pretty {
            self.out.push('\n');
            self.indent();
        }
    }

    /// Opens an object as the next value.
    pub fn begin_object(&mut self) {
        self.out.push('{');
        self.open.push(false);
    }

    /// Closes the innermost object.
    pub fn end_object(&mut self) {
        self.close('}');
    }

    /// Opens an array as the next value.
    pub fn begin_array(&mut self) {
        self.out.push('[');
        self.open.push(false);
    }

    /// Closes the innermost array.
    pub fn end_array(&mut self) {
        self.close(']');
    }

    fn close(&mut self, bracket: char) {
        let had = self.open.pop().expect("a container is open");
        if had && self.pretty {
            self.out.push('\n');
            self.indent();
        }
        self.out.push(bracket);
    }

    /// Writes an object key; its value comes next.
    pub fn key(&mut self, key: &str) {
        self.member();
        write_string(&mut self.out, key);
        self.out.push_str(if self.pretty { ": " } else { ":" });
    }

    /// Starts the next array element; its value comes next.
    pub fn element(&mut self) {
        self.member();
    }

    /// Writes a `key: value` member with a shallow value.
    pub fn field(&mut self, key: &str, value: &Json) {
        self.key(key);
        self.value(value);
    }

    /// Writes `null`.
    pub fn null(&mut self) {
        self.out.push_str("null");
    }

    /// Writes `true` or `false`.
    pub fn bool(&mut self, flag: bool) {
        self.out.push_str(if flag { "true" } else { "false" });
    }

    /// Writes a whole number.
    pub fn number(&mut self, number: i64) {
        use std::fmt::Write;
        let _ = write!(self.out, "{number}");
    }

    /// Writes a whole number that may not fit an `i64`.
    pub fn unsigned(&mut self, number: u64) {
        use std::fmt::Write;
        let _ = write!(self.out, "{number}");
    }

    /// Writes a string.
    pub fn string(&mut self, text: &str) {
        write_string(&mut self.out, text);
    }

    /// Writes a shallow [`Json`] value, recursing over it.
    pub fn value(&mut self, value: &Json) {
        match value {
            Json::Null => self.null(),
            Json::Bool(flag) => self.bool(*flag),
            // A number is an `i64` or a `u64`; neither needs `i128`
            // formatting, which would add its division routines to the
            // WebAssembly module.
            Json::Number(number) => match (i64::try_from(*number), u64::try_from(*number)) {
                (Ok(signed), _) => self.number(signed),
                (_, Ok(unsigned)) => self.unsigned(unsigned),
                // Out of both ranges: written as the nearest end.
                _ if *number < 0 => self.number(i64::MIN),
                _ => self.unsigned(u64::MAX),
            },
            Json::String(text) => self.string(text),
            Json::Array(items) => {
                self.begin_array();
                for item in items {
                    self.element();
                    self.value(item);
                }
                self.end_array();
            }
            Json::Object(map) => {
                self.begin_object();
                for (key, item) in map {
                    self.key(key);
                    self.value(item);
                }
                self.end_object();
            }
        }
    }
}

/// Writes `text` as a JSON string literal with `serde_json`'s escapes:
/// `\"`, `\\`, the short forms `\b \f \n \r \t`, and `\u00XX` with
/// lowercase hex for the other control characters.
pub fn write_string(out: &mut String, text: &str) {
    out.push('"');
    let mut start = 0;
    for (at, byte) in text.bytes().enumerate() {
        let escape: &str = match byte {
            b'"' => "\\\"",
            b'\\' => "\\\\",
            0x08 => "\\b",
            0x0c => "\\f",
            b'\n' => "\\n",
            b'\r' => "\\r",
            b'\t' => "\\t",
            0x00..=0x1f => "",
            _ => continue,
        };
        out.push_str(&text[start..at]);
        if escape.is_empty() {
            const HEX: &[u8; 16] = b"0123456789abcdef";
            out.push_str("\\u00");
            out.push(char::from(HEX[usize::from(byte >> 4)]));
            out.push(char::from(HEX[usize::from(byte & 0xf)]));
        } else {
            out.push_str(escape);
        }
        start = at + 1;
    }
    out.push_str(&text[start..]);
    out.push('"');
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    /// The same value as a [`Json`].
    fn convert(value: &Value) -> Json {
        match value {
            Value::Null => Json::Null,
            Value::Bool(flag) => Json::Bool(*flag),
            Value::Number(number) => Json::Number(
                number
                    .as_i64()
                    .map(i128::from)
                    .or_else(|| number.as_u64().map(i128::from))
                    .expect("a whole number"),
            ),
            Value::String(text) => Json::String(text.clone()),
            Value::Array(items) => Json::Array(items.iter().map(convert).collect()),
            Value::Object(map) => {
                Json::object(map.iter().map(|(key, item)| (key.clone(), convert(item))))
            }
        }
    }

    fn both(value: &Value) {
        for pretty in [false, true] {
            let mut writer = JsonWriter::new(pretty);
            writer.value(&convert(value));
            let expected = if pretty {
                serde_json::to_string_pretty(value).unwrap()
            } else {
                serde_json::to_string(value).unwrap()
            };
            assert_eq!(writer.finish(), expected, "pretty: {pretty}");
        }
    }

    #[test]
    fn matches_serde_json_byte_for_byte() {
        both(&json!(null));
        both(&json!([]));
        both(&json!({}));
        both(&json!({"a": [], "b": {}, "c": [1, [2, []], {"d": null}]}));
        both(&json!({"z": true, "a": false, "n": -12, "s": "x"}));
        both(&json!([[[]], [{}], [{"k": [{}]}]]));
    }

    #[test]
    fn escapes_strings_as_serde_json_does() {
        let all_controls: String = (0u8..0x20).map(char::from).collect();
        for text in [
            "plain",
            "quote \" and backslash \\",
            "slash / stays",
            "\u{7f} delete and é and 😀 stay",
            all_controls.as_str(),
        ] {
            both(&json!(text));
        }
    }
}
