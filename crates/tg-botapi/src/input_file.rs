use std::cell::RefCell;
use std::fmt;
use std::path::PathBuf;

use bytes::Bytes;
use serde::{Deserialize, Serialize};

/// A file to send: one that Telegram has, by its `file_id`, one on the web,
/// by its URL, or one to upload.
#[derive(Clone, PartialEq, Eq)]
pub enum InputFile {
    /// A `file_id`, or an HTTP URL that Telegram fetches.
    Id(String),
    /// Bytes to upload, with the file name to give them.
    Memory { name: String, data: Bytes },
    /// A file on disk to upload, read when the request is sent.
    Path(PathBuf),
}

impl InputFile {
    pub fn file_id(id: impl Into<String>) -> Self {
        Self::Id(id.into())
    }

    pub fn url(url: impl Into<String>) -> Self {
        Self::Id(url.into())
    }

    pub fn memory(name: impl Into<String>, data: impl Into<Bytes>) -> Self {
        Self::Memory {
            name: name.into(),
            data: data.into(),
        }
    }

    pub fn path(path: impl Into<PathBuf>) -> Self {
        Self::Path(path.into())
    }

    /// Whether this is uploaded, rather than named.
    pub fn is_upload(&self) -> bool {
        !matches!(self, Self::Id(_))
    }
}

impl From<&str> for InputFile {
    fn from(id: &str) -> Self {
        Self::Id(id.to_owned())
    }
}

impl From<String> for InputFile {
    fn from(id: String) -> Self {
        Self::Id(id)
    }
}

impl fmt::Debug for InputFile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Id(id) => f.debug_tuple("Id").field(id).finish(),
            Self::Memory { name, data } => f
                .debug_struct("Memory")
                .field("name", name)
                .field("len", &data.len())
                .finish(),
            Self::Path(path) => f.debug_tuple("Path").field(path).finish(),
        }
    }
}

thread_local! {
    /// The uploads met while a request is serialized.
    static UPLOADS: RefCell<Option<Vec<InputFile>>> = const { RefCell::new(None) };
}

/// The name that the `n`th upload of a request is sent under.
pub(crate) fn attach_name(n: usize) -> String {
    format!("file{n}")
}

/// Runs `serialize`, collecting the files to upload that it meets. Each is
/// written as `attach://fileN`, and sent as the multipart field `fileN`.
pub(crate) fn collect<T>(serialize: impl FnOnce() -> T) -> (T, Vec<InputFile>) {
    let outer = UPLOADS.with(|uploads| uploads.borrow_mut().replace(Vec::new()));
    let result = serialize();
    let collected = UPLOADS.with(|uploads| std::mem::replace(&mut *uploads.borrow_mut(), outer));
    (result, collected.unwrap_or_default())
}

impl Serialize for InputFile {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        if let Self::Id(id) = self {
            return serializer.serialize_str(id);
        }
        let name = UPLOADS.with(|uploads| {
            uploads.borrow_mut().as_mut().map(|list| {
                list.push(self.clone());
                attach_name(list.len() - 1)
            })
        });
        match name {
            Some(name) => serializer.serialize_str(&format!("attach://{name}")),
            None => Err(serde::ser::Error::custom(
                "a file to upload goes only in a request that a Bot sends",
            )),
        }
    }
}

impl<'de> Deserialize<'de> for InputFile {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        String::deserialize(deserializer).map(Self::Id)
    }
}
