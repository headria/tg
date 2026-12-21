//! Callback data with fields: what a button says, packed into its data
//! and read back from the press, as grammY's callback-data plugin and
//! aiogram's callback factories do.
//!
//! ```
//! use tg_botapi::callback_data::CallbackData;
//!
//! let vote = CallbackData::new("vote", &["poll", "choice"]);
//! let data = vote.pack([3.to_string(), "yes".into()]).unwrap();
//! assert_eq!(data, "vote:3:yes");
//! let values = vote.unpack(&data).unwrap();
//! assert_eq!(values.parse::<i64>("poll"), Some(3));
//! assert_eq!(values.get("choice"), Some("yes"));
//! ```
//!
//! With a dispatcher, [`filter`](CallbackData::filter) takes the presses
//! of its buttons, and [`filter_where`](CallbackData::filter_where) those
//! with some values:
//!
//! ```no_run
//! # fn example() -> tg_botapi::dispatcher::Dispatcher {
//! use tg_botapi::callback_data::CallbackData;
//! use tg_botapi::dispatcher::Dispatcher;
//!
//! let vote = CallbackData::new("vote", &["poll", "choice"]);
//! let yes = vote.filter_where(&[("choice", "yes")]);
//! Dispatcher::new().on_callback_query(yes, move |ctx, query| {
//!     let vote = vote.clone();
//!     async move {
//!         let poll = vote.unpack_query(&query).and_then(|values| values.parse::<i64>("poll"));
//!         ctx.bot.answer_callback_query(query.id).text(format!("Yes to {poll:?}")).await?;
//!         Ok(())
//!     }
//! })
//! # }
//! ```

use std::fmt;
use std::str::FromStr;
use std::sync::Arc;

use crate::dispatcher::Filter;
use crate::types::{CallbackQuery, InlineKeyboardButton};

/// The most bytes that a button's callback data may have.
pub const MOST: usize = 64;

/// A kind of button's data: a prefix, and the names of its fields, packed
/// in order after the prefix with a separator between them (`:` unless
/// set).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallbackData {
    prefix: String,
    fields: Arc<[String]>,
    separator: char,
}

/// Why data couldn't be packed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PackError {
    /// Not as many values as the fields.
    Count { fields: usize, values: usize },
    /// A value has the separator in it, by the field's name, or the
    /// prefix does, as `"prefix"`.
    Separator(String),
    /// Longer than the [64 bytes](MOST) that Telegram takes, by its length.
    TooLong(usize),
}

impl fmt::Display for PackError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Count { fields, values } => write!(f, "{values} values for {fields} fields"),
            Self::Separator(field) => write!(f, "the value of {field} has the separator in it"),
            Self::TooLong(length) => write!(f, "{length} bytes of callback data, more than {MOST}"),
        }
    }
}

impl std::error::Error for PackError {}

/// The values read back from data, by field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Values {
    fields: Arc<[String]>,
    values: Vec<String>,
}

impl Values {
    /// A field's value, by its name.
    pub fn get(&self, field: &str) -> Option<&str> {
        let index = self.fields.iter().position(|name| name == field)?;
        Some(&self.values[index])
    }

    /// A field's value parsed, as a number or anything else that parses.
    pub fn parse<T: FromStr>(&self, field: &str) -> Option<T> {
        self.get(field)?.parse().ok()
    }

    /// The fields and their values, in order.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
        self.fields
            .iter()
            .map(String::as_str)
            .zip(self.values.iter().map(String::as_str))
    }
}

impl CallbackData {
    /// The prefix must not have the separator in it.
    pub fn new(prefix: impl Into<String>, fields: &[&str]) -> Self {
        Self {
            prefix: prefix.into(),
            fields: fields.iter().map(|field| (*field).to_owned()).collect(),
            separator: ':',
        }
    }

    /// Packs with this separator, which the prefix must not have in it.
    pub fn separator(mut self, separator: char) -> Self {
        self.separator = separator;
        self
    }

    pub fn prefix(&self) -> &str {
        &self.prefix
    }

    /// The data for these values, one for each field, in order.
    pub fn pack<V: ToString>(&self, values: impl IntoIterator<Item = V>) -> Result<String, PackError> {
        let values: Vec<String> = values.into_iter().map(|value| value.to_string()).collect();
        if values.len() != self.fields.len() {
            return Err(PackError::Count {
                fields: self.fields.len(),
                values: values.len(),
            });
        }
        if self.prefix.contains(self.separator) {
            return Err(PackError::Separator("prefix".to_owned()));
        }
        let mut data = self.prefix.clone();
        for (field, value) in self.fields.iter().zip(&values) {
            if value.contains(self.separator) {
                return Err(PackError::Separator(field.clone()));
            }
            data.push(self.separator);
            data.push_str(value);
        }
        if data.len() > MOST {
            return Err(PackError::TooLong(data.len()));
        }
        Ok(data)
    }

    /// A button with the data for these values.
    pub fn button<V: ToString>(
        &self,
        text: impl Into<String>,
        values: impl IntoIterator<Item = V>,
    ) -> Result<InlineKeyboardButton, PackError> {
        Ok(InlineKeyboardButton::new(text).callback_data(self.pack(values)?))
    }

    /// The values in data of this kind; `None` for other data.
    pub fn unpack(&self, data: &str) -> Option<Values> {
        let mut parts = data.split(self.separator);
        if parts.next()? != self.prefix {
            return None;
        }
        let values: Vec<String> = parts.map(str::to_owned).collect();
        (values.len() == self.fields.len()).then(|| Values {
            fields: self.fields.clone(),
            values,
        })
    }

    /// The values in a press's data, if it is of this kind.
    pub fn unpack_query(&self, query: &CallbackQuery) -> Option<Values> {
        self.unpack(query.data.as_deref()?)
    }

    /// Presses of buttons with data of this kind.
    pub fn filter(&self) -> Filter<CallbackQuery> {
        self.filter_where(&[])
    }

    /// Presses of buttons with data of this kind and these values.
    pub fn filter_where(&self, conditions: &[(&str, &str)]) -> Filter<CallbackQuery> {
        let this = self.clone();
        let conditions: Vec<(String, String)> = conditions
            .iter()
            .map(|(field, value)| ((*field).to_owned(), (*value).to_owned()))
            .collect();
        Filter::new(move |query: &CallbackQuery, _| {
            this.unpack_query(query).is_some_and(|values| {
                conditions
                    .iter()
                    .all(|(field, value)| values.get(field) == Some(value.as_str()))
            })
        })
    }
}
