//! The app config: limits and switches that Telegram sends as JSON, such
//! as how long a caption may be or which reactions there are.

use std::fmt::{self, Write};

use tg_tl::{enums, functions};

use super::Client;
use crate::Error;

/// A JSON value, as Telegram sends one.
#[derive(Debug, Clone, PartialEq)]
pub enum Json {
    Null,
    Bool(bool),
    Number(f64),
    String(String),
    Array(Vec<Json>),
    /// Keys in the order they came.
    Object(Vec<(String, Json)>),
}

impl Json {
    pub fn from_raw(value: enums::JSONValue) -> Self {
        match value {
            enums::JSONValue::JsonNull => Self::Null,
            enums::JSONValue::JsonBool(value) => Self::Bool(value.value),
            enums::JSONValue::JsonNumber(value) => Self::Number(value.value),
            enums::JSONValue::JsonString(value) => Self::String(value.value),
            enums::JSONValue::JsonArray(array) => Self::Array(array.value.into_iter().map(Self::from_raw).collect()),
            enums::JSONValue::JsonObject(object) => Self::Object(
                object
                    .value
                    .into_iter()
                    .map(|entry| {
                        let enums::JSONObjectValue::JsonObjectValue(entry) = entry;
                        (entry.key, Self::from_raw(entry.value))
                    })
                    .collect(),
            ),
        }
    }

    /// An object's value for a key.
    pub fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Self::Object(entries) => entries.iter().find(|(name, _)| name == key).map(|(_, value)| value),
            _ => None,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(value) => Some(*value),
            _ => None,
        }
    }

    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Self::Number(value) => Some(*value),
            _ => None,
        }
    }

    /// A number that is whole and fits.
    pub fn as_i64(&self) -> Option<i64> {
        let value = self.as_f64()?;
        (value.fract() == 0.0 && value.abs() < 9.007_199_254_740_992e15).then_some(value as i64)
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::String(value) => Some(value),
            _ => None,
        }
    }

    pub fn as_array(&self) -> Option<&[Json]> {
        match self {
            Self::Array(values) => Some(values),
            _ => None,
        }
    }
}

fn write_string(f: &mut fmt::Formatter<'_>, text: &str) -> fmt::Result {
    f.write_char('"')?;
    for c in text.chars() {
        match c {
            '"' => f.write_str("\\\"")?,
            '\\' => f.write_str("\\\\")?,
            '\n' => f.write_str("\\n")?,
            '\r' => f.write_str("\\r")?,
            '\t' => f.write_str("\\t")?,
            c if u32::from(c) < 0x20 => write!(f, "\\u{:04x}", u32::from(c))?,
            c => f.write_char(c)?,
        }
    }
    f.write_char('"')
}

/// Compact JSON text.
impl fmt::Display for Json {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Null => f.write_str("null"),
            Self::Bool(value) => write!(f, "{value}"),
            // JSON has no infinities or NaN.
            Self::Number(value) if !value.is_finite() => f.write_str("null"),
            Self::Number(value) => match self.as_i64() {
                Some(whole) => write!(f, "{whole}"),
                None => write!(f, "{value}"),
            },
            Self::String(value) => write_string(f, value),
            Self::Array(values) => {
                f.write_char('[')?;
                for (n, value) in values.iter().enumerate() {
                    if n > 0 {
                        f.write_char(',')?;
                    }
                    write!(f, "{value}")?;
                }
                f.write_char(']')
            }
            Self::Object(entries) => {
                f.write_char('{')?;
                for (n, (key, value)) in entries.iter().enumerate() {
                    if n > 0 {
                        f.write_char(',')?;
                    }
                    write_string(f, key)?;
                    write!(f, ":{value}")?;
                }
                f.write_char('}')
            }
        }
    }
}

impl Client {
    /// The app config, an object of limits and switches. Its keys are not
    /// part of the API and may change.
    ///
    /// ```no_run
    /// # async fn example(client: tg_client::Client) -> Result<(), tg_client::Error> {
    /// let config = client.app_config().await?;
    /// let limit = config.get("caption_length_limit_default").and_then(|limit| limit.as_i64());
    /// # Ok(())
    /// # }
    /// ```
    pub async fn app_config(&self) -> Result<Json, Error> {
        match self.invoke(&functions::help::GetAppConfig { hash: 0 }).await? {
            enums::help::AppConfig::AppConfig(config) => Ok(Json::from_raw(config.config)),
            // Only with a hash, which this doesn't send.
            enums::help::AppConfig::NotModified => Err(Error::Unexpected("an app config that didn't change")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_is_written_compactly() {
        let value = Json::Object(vec![
            ("a".into(), Json::Number(5.0)),
            ("b".into(), Json::Number(-0.5)),
            ("c\"".into(), Json::String("x\n\\\u{1}é".into())),
            (
                "d".into(),
                Json::Array(vec![
                    Json::Null,
                    Json::Bool(true),
                    Json::Bool(false),
                    Json::Number(f64::NAN),
                ]),
            ),
            ("e".into(), Json::Object(Vec::new())),
            ("f".into(), Json::Number(1e300)),
        ]);
        assert_eq!(
            value.to_string(),
            r#"{"a":5,"b":-0.5,"c\"":"x\n\\\u0001é","d":[null,true,false,null],"e":{},"f":1000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000}"#
        );
        assert_eq!(Json::String("\r\t".into()).to_string(), r#""\r\t""#);
    }

    #[test]
    fn values_are_read_by_kind() {
        let value = Json::Object(vec![
            ("n".into(), Json::Number(4096.0)),
            ("half".into(), Json::Number(2.5)),
            ("big".into(), Json::Number(1e20)),
            ("on".into(), Json::Bool(true)),
            ("name".into(), Json::String("x".into())),
            ("list".into(), Json::Array(vec![Json::Null])),
        ]);
        assert_eq!(value.get("n").and_then(Json::as_i64), Some(4096));
        assert_eq!(value.get("half").and_then(Json::as_i64), None);
        assert_eq!(value.get("half").and_then(Json::as_f64), Some(2.5));
        assert_eq!(value.get("big").and_then(Json::as_i64), None);
        assert_eq!(
            Json::Number(-9.007_199_254_740_991e15).as_i64(),
            Some(-9_007_199_254_740_991)
        );
        assert_eq!(value.get("on").and_then(Json::as_bool), Some(true));
        assert_eq!(value.get("name").and_then(Json::as_str), Some("x"));
        assert_eq!(value.get("list").and_then(Json::as_array), Some(&[Json::Null][..]));
        assert_eq!(value.get("missing"), None);
        assert_eq!(Json::Null.get("n"), None);
        assert_eq!(Json::Null.as_bool(), None);
        assert_eq!(Json::Bool(true).as_f64(), None);
        assert_eq!(Json::Bool(true).as_str(), None);
        assert_eq!(Json::Bool(true).as_array(), None);
    }
}
