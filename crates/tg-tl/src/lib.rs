//! Telegram API types and their binary serialization.
//!
//! The [`types`], [`enums`] and [`functions`] modules are generated at build
//! time from `schema/api.tl`, and [`mtproto`] from `schema/mtproto.tl`.
//!
//! - A struct in `types` is one constructor. It serializes *bare*, without its
//!   constructor id.
//! - An enum in `enums` is a *boxed* type. It serializes the id of the
//!   constructor that it holds, followed by that constructor's fields.
//! - A struct in `functions` is a request. It serializes its id and fields,
//!   and [`RemoteCall::Return`] is the type of its response.

use std::fmt;

include!(concat!(env!("OUT_DIR"), "/api.rs"));

/// The protocol's own types: key exchange and service messages.
pub mod mtproto {
    include!(concat!(env!("OUT_DIR"), "/mtproto.rs"));
}

/// What the two sides of a secret chat encrypt for each other: the
/// end-to-end schema, with the constructors of older layers.
pub mod secret {
    include!(concat!(env!("OUT_DIR"), "/secret.rs"));

    /// The end-to-end layer that this library speaks.
    pub const LAYER: i32 = 144;
}

/// The id that precedes a boxed `Vector`.
pub const VECTOR_ID: u32 = 0x1cb5c415;
/// The id of `boolTrue`.
pub const BOOL_TRUE_ID: u32 = 0x997275b5;
/// The id of `boolFalse`.
pub const BOOL_FALSE_ID: u32 = 0xbc799737;

/// Why a value could not be deserialized.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// The input ended before the value did.
    UnexpectedEof,
    /// The constructor id belongs to no constructor of the expected type.
    UnexpectedConstructor { id: u32 },
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnexpectedEof => write!(f, "unexpected end of input"),
            Self::UnexpectedConstructor { id } => write!(f, "unexpected constructor id {id:#010x}"),
        }
    }
}

impl std::error::Error for Error {}

pub type Result<T> = std::result::Result<T, Error>;

/// A read position in a byte slice.
#[derive(Debug, Clone)]
pub struct Cursor<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> Cursor<'a> {
    pub fn new(buf: &'a [u8]) -> Self {
        Self { buf, pos: 0 }
    }

    /// The number of bytes read so far.
    pub fn pos(&self) -> usize {
        self.pos
    }

    /// The number of bytes left.
    pub fn remaining(&self) -> usize {
        self.buf.len() - self.pos
    }

    /// Reads exactly `len` bytes, borrowing them from the input.
    pub fn read(&mut self, len: usize) -> Result<&'a [u8]> {
        if self.remaining() < len {
            return Err(Error::UnexpectedEof);
        }
        let out = &self.buf[self.pos..self.pos + len];
        self.pos += len;
        Ok(out)
    }

    /// Reads a fixed number of bytes into an array.
    pub fn read_array<const N: usize>(&mut self) -> Result<[u8; N]> {
        let mut out = [0; N];
        out.copy_from_slice(self.read(N)?);
        Ok(out)
    }

    /// Reads everything that is left.
    pub fn read_to_end(&mut self) -> &'a [u8] {
        let out = &self.buf[self.pos..];
        self.pos = self.buf.len();
        out
    }

    /// Reads a TL `bytes` value, borrowing it from the input.
    pub fn read_bytes(&mut self) -> Result<&'a [u8]> {
        let first = self.read(1)?[0];
        let (len, header) = if first == 254 {
            let b = self.read(3)?;
            (b[0] as usize | (b[1] as usize) << 8 | (b[2] as usize) << 16, 4)
        } else {
            (first as usize, 1)
        };
        let data = self.read(len)?;
        self.read(padding(header + len))?;
        Ok(data)
    }
}

/// The number of bytes that pad `len` up to a multiple of four.
fn padding(len: usize) -> usize {
    (4 - len % 4) % 4
}

/// Appends a TL `bytes` value.
pub fn write_bytes(data: &[u8], buf: &mut Vec<u8>) {
    let header = if data.len() < 254 {
        buf.push(data.len() as u8);
        1
    } else {
        // The format has three bytes for the length, and Telegram's own limits
        // are far below that.
        assert!(data.len() < 1 << 24, "a TL string can hold at most 16 MiB");
        buf.push(254);
        buf.extend_from_slice(&(data.len() as u32).to_le_bytes()[..3]);
        4
    };
    buf.extend_from_slice(data);
    buf.resize(buf.len() + padding(header + data.len()), 0);
}

/// A constructor or function with a 32-bit id.
pub trait Identifiable {
    const CONSTRUCTOR_ID: u32;
}

/// A value that can be written in TL's binary format.
pub trait Serializable {
    /// Appends the value to `buf`.
    fn serialize(&self, buf: &mut Vec<u8>);

    /// The value as a new buffer.
    fn to_bytes(&self) -> Vec<u8> {
        let mut buf = Vec::new();
        self.serialize(&mut buf);
        buf
    }
}

/// A value that can be read from TL's binary format.
pub trait Deserializable: Sized {
    fn deserialize(cur: &mut Cursor<'_>) -> Result<Self>;

    /// Reads a value from the start of `bytes`. Trailing bytes are ignored.
    fn from_bytes(bytes: &[u8]) -> Result<Self> {
        Self::deserialize(&mut Cursor::new(bytes))
    }
}

/// A request, and the type of its response.
pub trait RemoteCall: Serializable {
    type Return: Deserializable;
}

/// A bare `vector`: a count and its items, with no id in front.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct RawVec<T>(pub Vec<T>);

macro_rules! impl_number {
    ($($ty:ty),*) => {$(
        impl Serializable for $ty {
            #[inline]
            fn serialize(&self, buf: &mut Vec<u8>) {
                buf.extend_from_slice(&self.to_le_bytes());
            }
        }

        impl Deserializable for $ty {
            #[inline]
            fn deserialize(cur: &mut Cursor<'_>) -> Result<Self> {
                Ok(<$ty>::from_le_bytes(cur.read_array()?))
            }
        }
    )*};
}

impl_number!(i32, u32, i64, f64);

impl Serializable for bool {
    fn serialize(&self, buf: &mut Vec<u8>) {
        let id = if *self { BOOL_TRUE_ID } else { BOOL_FALSE_ID };
        id.serialize(buf);
    }
}

impl Deserializable for bool {
    fn deserialize(cur: &mut Cursor<'_>) -> Result<Self> {
        match u32::deserialize(cur)? {
            BOOL_TRUE_ID => Ok(true),
            BOOL_FALSE_ID => Ok(false),
            id => Err(Error::UnexpectedConstructor { id }),
        }
    }
}

impl<const N: usize> Serializable for [u8; N] {
    #[inline]
    fn serialize(&self, buf: &mut Vec<u8>) {
        buf.extend_from_slice(self);
    }
}

impl<const N: usize> Deserializable for [u8; N] {
    #[inline]
    fn deserialize(cur: &mut Cursor<'_>) -> Result<Self> {
        cur.read_array()
    }
}

impl Serializable for str {
    fn serialize(&self, buf: &mut Vec<u8>) {
        write_bytes(self.as_bytes(), buf);
    }
}

impl Serializable for String {
    fn serialize(&self, buf: &mut Vec<u8>) {
        write_bytes(self.as_bytes(), buf);
    }
}

impl Deserializable for String {
    /// Invalid UTF-8 is replaced and not refused, since one bad string should
    /// not make a whole update unreadable.
    fn deserialize(cur: &mut Cursor<'_>) -> Result<Self> {
        Ok(String::from_utf8_lossy(cur.read_bytes()?).into_owned())
    }
}

impl Serializable for [u8] {
    fn serialize(&self, buf: &mut Vec<u8>) {
        write_bytes(self, buf);
    }
}

impl Serializable for Vec<u8> {
    fn serialize(&self, buf: &mut Vec<u8>) {
        write_bytes(self, buf);
    }
}

impl Deserializable for Vec<u8> {
    fn deserialize(cur: &mut Cursor<'_>) -> Result<Self> {
        Ok(cur.read_bytes()?.to_vec())
    }
}

fn write_items<T: Serializable>(items: &[T], buf: &mut Vec<u8>) {
    (items.len() as i32).serialize(buf);
    for item in items {
        item.serialize(buf);
    }
}

fn read_items<T: Deserializable>(cur: &mut Cursor<'_>) -> Result<Vec<T>> {
    let len = u32::deserialize(cur)? as usize;
    // The count comes from the network, so it doesn't get to reserve more
    // than the input could hold.
    let mut items = Vec::with_capacity(len.min(cur.remaining()));
    for _ in 0..len {
        items.push(T::deserialize(cur)?);
    }
    Ok(items)
}

impl<T: Serializable> Serializable for Vec<T> {
    fn serialize(&self, buf: &mut Vec<u8>) {
        VECTOR_ID.serialize(buf);
        write_items(self, buf);
    }
}

impl<T: Deserializable> Deserializable for Vec<T> {
    fn deserialize(cur: &mut Cursor<'_>) -> Result<Self> {
        match u32::deserialize(cur)? {
            VECTOR_ID => read_items(cur),
            id => Err(Error::UnexpectedConstructor { id }),
        }
    }
}

impl<T: Serializable> Serializable for RawVec<T> {
    fn serialize(&self, buf: &mut Vec<u8>) {
        write_items(&self.0, buf);
    }
}

impl<T: Deserializable> Deserializable for RawVec<T> {
    fn deserialize(cur: &mut Cursor<'_>) -> Result<Self> {
        read_items(cur).map(RawVec)
    }
}

impl<T: Serializable> Serializable for Box<T> {
    fn serialize(&self, buf: &mut Vec<u8>) {
        (**self).serialize(buf);
    }
}

impl<T: Deserializable> Deserializable for Box<T> {
    fn deserialize(cur: &mut Cursor<'_>) -> Result<Self> {
        T::deserialize(cur).map(Box::new)
    }
}

impl<T: Serializable + ?Sized> Serializable for &T {
    fn serialize(&self, buf: &mut Vec<u8>) {
        (**self).serialize(buf);
    }
}

/// Receives the users and chats that [`CollectPeers`] finds.
pub trait PeerSink {
    fn user(&mut self, user: &enums::User);
    fn chat(&mut self, chat: &enums::Chat);
    /// A message, which may mention peers seen only in part.
    fn message(&mut self, message: &enums::Message) {
        let _ = message;
    }
}

/// Finds every user and chat inside a value, however deep, such as those in
/// a request's result. Telegram sends a peer's access hash only along with
/// what mentions the peer, so a client keeps what this finds.
pub trait CollectPeers {
    fn collect_peers(&self, sink: &mut dyn PeerSink) {
        let _ = sink;
    }
}

macro_rules! no_peers {
    ($($ty:ty),*) => { $(impl CollectPeers for $ty {})* };
}
no_peers!(i32, u32, i64, u8, f64, bool, String);

impl<const N: usize> CollectPeers for [u8; N] {}

impl<T: CollectPeers> CollectPeers for Vec<T> {
    fn collect_peers(&self, sink: &mut dyn PeerSink) {
        for item in self {
            item.collect_peers(sink);
        }
    }
}

impl<T: CollectPeers> CollectPeers for RawVec<T> {
    fn collect_peers(&self, sink: &mut dyn PeerSink) {
        self.0.collect_peers(sink);
    }
}

impl<T: CollectPeers> CollectPeers for Option<T> {
    fn collect_peers(&self, sink: &mut dyn PeerSink) {
        if let Some(value) = self {
            value.collect_peers(sink);
        }
    }
}

impl<T: CollectPeers + ?Sized> CollectPeers for Box<T> {
    fn collect_peers(&self, sink: &mut dyn PeerSink) {
        (**self).collect_peers(sink);
    }
}

impl<T: RemoteCall + ?Sized> RemoteCall for &T {
    type Return = T::Return;
}

/// The examples in the README, compiled as tests.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;
