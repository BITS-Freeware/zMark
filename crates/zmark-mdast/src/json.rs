//! A small JSON value for the shallow parts of an export: a node's
//! `data`, an unknown extension node's `attributes`, the JSON tree
//! format's per-node fields.
//!
//! The exports write their trees with [`JsonWriter`](crate::json_writer::JsonWriter)
//! from work stacks; only values this small are built as values. They
//! were `serde_json::Value`s before decision 0068, which pulled `serde`
//! and `serde_json` into every binding, the WebAssembly module included.
//! Objects keep their keys sorted, the order `serde_json`'s default map
//! writes, so the output is unchanged byte for byte. With the `serde`
//! feature a value serializes through `serde` too.

use std::collections::BTreeMap;

/// A JSON value.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Json {
    /// `null`.
    #[default]
    Null,
    /// `true` or `false`.
    Bool(bool),
    /// A whole number.
    Number(Number),
    /// A string.
    String(String),
    /// An array.
    Array(Vec<Json>),
    /// An object, its keys in sorted order.
    Object(BTreeMap<String, Json>),
}

/// A whole JSON number: any `i64` or `u64`, and nothing else, so every
/// value written is the value held.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Number(Repr);

/// A number above `i64::MAX` is the only one held unsigned, so each
/// value has one representation and equality is the derived one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Repr {
    Signed(i64),
    Unsigned(u64),
}

impl Number {
    /// The number as an `i64`, or `None` above `i64::MAX`.
    #[must_use]
    pub fn as_i64(self) -> Option<i64> {
        match self.0 {
            Repr::Signed(number) => Some(number),
            Repr::Unsigned(_) => None,
        }
    }

    /// The number as a `u64`, or `None` below zero.
    #[must_use]
    pub fn as_u64(self) -> Option<u64> {
        match self.0 {
            Repr::Signed(number) => u64::try_from(number).ok(),
            Repr::Unsigned(number) => Some(number),
        }
    }
}

impl std::fmt::Display for Number {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.0 {
            Repr::Signed(number) => number.fmt(f),
            Repr::Unsigned(number) => number.fmt(f),
        }
    }
}

impl From<i64> for Number {
    fn from(number: i64) -> Number {
        Number(Repr::Signed(number))
    }
}

impl From<u64> for Number {
    fn from(number: u64) -> Number {
        Number(i64::try_from(number).map_or(Repr::Unsigned(number), Repr::Signed))
    }
}

impl Json {
    /// An object of `members`; a later member replaces an earlier one
    /// with the same key.
    #[must_use]
    pub fn object<K: Into<String>>(members: impl IntoIterator<Item = (K, Json)>) -> Json {
        Json::Object(
            members
                .into_iter()
                .map(|(key, value)| (key.into(), value))
                .collect(),
        )
    }

    /// The members of an object, or `None` for any other value.
    #[must_use]
    pub fn as_object(&self) -> Option<&BTreeMap<String, Json>> {
        match self {
            Json::Object(members) => Some(members),
            _ => None,
        }
    }

    /// The text of a string, or `None` for any other value.
    #[must_use]
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Json::String(text) => Some(text),
            _ => None,
        }
    }

    /// Looks a key up in an object; `None` for a missing key or a value
    /// that is not an object.
    #[must_use]
    pub fn get(&self, key: &str) -> Option<&Json> {
        self.as_object()?.get(key)
    }
}

impl From<&str> for Json {
    fn from(text: &str) -> Json {
        Json::String(text.to_owned())
    }
}

impl From<String> for Json {
    fn from(text: String) -> Json {
        Json::String(text)
    }
}

impl From<bool> for Json {
    fn from(flag: bool) -> Json {
        Json::Bool(flag)
    }
}

impl From<i64> for Json {
    fn from(number: i64) -> Json {
        Json::Number(Number::from(number))
    }
}

impl From<u64> for Json {
    fn from(number: u64) -> Json {
        Json::Number(Number::from(number))
    }
}

impl From<u32> for Json {
    fn from(number: u32) -> Json {
        Json::Number(Number::from(u64::from(number)))
    }
}

impl From<u8> for Json {
    fn from(number: u8) -> Json {
        Json::Number(Number::from(u64::from(number)))
    }
}

impl From<Number> for Json {
    fn from(number: Number) -> Json {
        Json::Number(number)
    }
}

impl<T: Into<Json>> From<Option<T>> for Json {
    fn from(value: Option<T>) -> Json {
        value.map_or(Json::Null, Into::into)
    }
}

impl From<Vec<Json>> for Json {
    fn from(items: Vec<Json>) -> Json {
        Json::Array(items)
    }
}

#[cfg(feature = "serde")]
impl serde::Serialize for Number {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self.0 {
            Repr::Signed(number) => serializer.serialize_i64(number),
            Repr::Unsigned(number) => serializer.serialize_u64(number),
        }
    }
}

#[cfg(feature = "serde")]
impl serde::Serialize for Json {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::{SerializeMap, SerializeSeq};
        match self {
            Json::Null => serializer.serialize_unit(),
            Json::Bool(flag) => serializer.serialize_bool(*flag),
            Json::Number(number) => number.serialize(serializer),
            Json::String(text) => serializer.serialize_str(text),
            Json::Array(items) => {
                let mut seq = serializer.serialize_seq(Some(items.len()))?;
                for item in items {
                    seq.serialize_element(item)?;
                }
                seq.end()
            }
            Json::Object(members) => {
                let mut map = serializer.serialize_map(Some(members.len()))?;
                for (key, value) in members {
                    map.serialize_entry(key, value)?;
                }
                map.end()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Json, Number};

    #[test]
    fn a_value_reads_back_as_what_it_is() {
        let object = Json::object([("b", Json::from("text")), ("a", vec![Json::Null].into())]);
        let members = object.as_object().expect("an object");
        let keys: Vec<&str> = members.keys().map(String::as_str).collect();
        assert_eq!(keys, ["a", "b"]);
        assert_eq!(object.get("b").and_then(Json::as_str), Some("text"));
        assert_eq!(object.get("a"), Some(&Json::Array(vec![Json::Null])));
        assert_eq!(object.get("c"), None);
        assert_eq!(object.as_str(), None);
        let text = Json::from("text");
        assert_eq!((text.as_object(), text.get("a")), (None, None));
    }

    /// Each value has one representation, whichever type it came from.
    #[test]
    fn a_number_equals_itself_from_either_type() {
        assert_eq!(Number::from(5_u64), Number::from(5_i64));
        let i64_max = u64::try_from(i64::MAX).unwrap();
        assert_eq!(Number::from(i64_max), Number::from(i64::MAX));
        assert_ne!(Number::from(i64_max + 1), Number::from(i64::MAX));
    }

    #[test]
    fn a_number_reads_back_as_the_types_that_hold_it() {
        let above = Number::from(u64::MAX);
        assert_eq!((above.as_i64(), above.as_u64()), (None, Some(u64::MAX)));
        let below = Number::from(i64::MIN);
        assert_eq!((below.as_i64(), below.as_u64()), (Some(i64::MIN), None));
        let both = Number::from(7_u64);
        assert_eq!((both.as_i64(), both.as_u64()), (Some(7), Some(7)));
        assert_eq!(above.to_string(), u64::MAX.to_string());
        assert_eq!(below.to_string(), i64::MIN.to_string());
    }
}
