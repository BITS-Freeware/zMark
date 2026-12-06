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
    /// A whole number: any `i64` or `u64`.
    Number(i128),
    /// A string.
    String(String),
    /// An array.
    Array(Vec<Json>),
    /// An object, its keys in sorted order.
    Object(BTreeMap<String, Json>),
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
        Json::Number(i128::from(number))
    }
}

impl From<u64> for Json {
    fn from(number: u64) -> Json {
        Json::Number(i128::from(number))
    }
}

impl From<u32> for Json {
    fn from(number: u32) -> Json {
        Json::Number(i128::from(number))
    }
}

impl From<u8> for Json {
    fn from(number: u8) -> Json {
        Json::Number(i128::from(number))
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
impl serde::Serialize for Json {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::{SerializeMap, SerializeSeq};
        match self {
            Json::Null => serializer.serialize_unit(),
            Json::Bool(flag) => serializer.serialize_bool(*flag),
            Json::Number(number) => match i64::try_from(*number) {
                Ok(signed) => serializer.serialize_i64(signed),
                Err(_) => serializer.serialize_u64(u64::try_from(*number).map_err(|_| {
                    serde::ser::Error::custom("a JSON number outside the i64 and u64 ranges")
                })?),
            },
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
