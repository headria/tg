//! Checks the generated code against bytes written out by hand.

use tg_tl::{enums, functions, mtproto, types, Deserializable, Identifiable, RawVec, Serializable};

fn roundtrip<T: Serializable + Deserializable + PartialEq + std::fmt::Debug>(value: &T) -> Vec<u8> {
    let bytes = value.to_bytes();
    assert_eq!(bytes.len() % 4, 0, "every value is a whole number of words");
    assert_eq!(&T::from_bytes(&bytes).unwrap(), value);
    bytes
}

// The schema in `schema/api.tl` is at least the layer that these tests were written for.
const _: () = assert!(tg_tl::LAYER >= 237);

#[test]
fn strings_are_padded() {
    assert_eq!("".to_bytes(), [0, 0, 0, 0]);
    assert_eq!("abc".to_bytes(), [3, b'a', b'b', b'c']);
    assert_eq!("abcd".to_bytes(), [4, b'a', b'b', b'c', b'd', 0, 0, 0]);

    let long = "x".repeat(254);
    let bytes = roundtrip(&long);
    assert_eq!(&bytes[..4], [254, 254, 0, 0]);
    assert_eq!(bytes.len(), 4 + 254 + 2);

    let edge = "y".repeat(253);
    assert_eq!(roundtrip(&edge).len(), 1 + 253 + 2);
}

#[test]
fn boxed_constructor() {
    let peer: enums::InputPeer = types::InputPeerUser {
        user_id: 1,
        access_hash: 2,
    }
    .into();
    let bytes = roundtrip(&peer);
    let mut expected = vec![0x4c, 0xa5, 0xe8, 0xdd];
    expected.extend_from_slice(&1i64.to_le_bytes());
    expected.extend_from_slice(&2i64.to_le_bytes());
    assert_eq!(bytes, expected);
    assert_eq!(peer.constructor_id(), types::InputPeerUser::CONSTRUCTOR_ID);

    assert_eq!(roundtrip(&enums::InputPeer::Empty), [0xea, 0x18, 0x3b, 0x7f]);
}

#[test]
fn bare_struct_has_no_id() {
    let user = types::InputPeerUser {
        user_id: 7,
        access_hash: -1,
    };
    assert_eq!(user.to_bytes().len(), 16);
}

#[test]
fn flags_are_computed() {
    let media = types::InputMediaPhotoExternal {
        spoiler: true,
        url: "u".into(),
        ttl_seconds: Some(5),
    };
    let bytes = roundtrip(&media);
    assert_eq!(&bytes[..4], 3u32.to_le_bytes());
    assert_eq!(&bytes[4..8], [1, b'u', 0, 0]);
    assert_eq!(&bytes[8..], 5i32.to_le_bytes());

    let media = types::InputMediaPhotoExternal {
        spoiler: false,
        url: "u".into(),
        ttl_seconds: None,
    };
    assert_eq!(roundtrip(&media), [0, 0, 0, 0, 1, b'u', 0, 0]);
}

#[test]
fn recursive_types_roundtrip() {
    let inner: enums::InputPeer = types::InputPeerChat { chat_id: 9 }.into();
    let outer: enums::InputPeer = types::InputPeerUserFromMessage {
        peer: Box::new(inner),
        msg_id: 3,
        user_id: 4,
    }
    .into();
    roundtrip(&outer);
}

#[test]
fn vectors() {
    let ids: Vec<i64> = vec![1, 2, 3];
    let bytes = roundtrip(&ids);
    assert_eq!(&bytes[..4], [0x15, 0xc4, 0xb5, 0x1c]);
    assert_eq!(&bytes[4..8], 3i32.to_le_bytes());
    assert_eq!(bytes.len(), 8 + 24);

    let raw = RawVec(vec![1i32, 2]);
    assert_eq!(roundtrip(&raw).len(), 4 + 8);

    assert_eq!(roundtrip(&true), [0xb5, 0x75, 0x72, 0x99]);
    assert_eq!(roundtrip(&false), [0x37, 0x97, 0x79, 0xbc]);
}

#[test]
fn functions_write_their_id() {
    assert_eq!(functions::help::GetConfig {}.to_bytes(), [0x6b, 0x18, 0xf9, 0xc4]);

    let ping = mtproto::functions::Ping {
        ping_id: 0x0102030405060708,
    };
    assert_eq!(ping.to_bytes(), [0xec, 0x77, 0xbe, 0x7a, 8, 7, 6, 5, 4, 3, 2, 1]);
}

#[test]
fn generic_functions_wrap_their_query() {
    let request = functions::InvokeWithLayer {
        layer: tg_tl::LAYER,
        query: functions::help::GetConfig {},
    };
    let bytes = request.to_bytes();
    assert_eq!(&bytes[..4], [0x0d, 0x0d, 0x9b, 0xda]);
    assert_eq!(&bytes[4..8], tg_tl::LAYER.to_le_bytes());
    assert_eq!(&bytes[8..], [0x6b, 0x18, 0xf9, 0xc4]);

    // The response type follows the wrapped query.
    fn returns<R: tg_tl::RemoteCall<Return = enums::Config>>(_: &R) {}
    returns(&request);
}

#[test]
fn protocol_types() {
    let pong: mtproto::enums::Pong = mtproto::types::Pong { msg_id: 1, ping_id: 2 }.into();
    let bytes = roundtrip(&pong);
    assert_eq!(&bytes[..4], [0xc5, 0x73, 0x77, 0x34]);

    let salts: mtproto::enums::FutureSalts = mtproto::types::FutureSalts {
        req_msg_id: 1,
        now: 2,
        salts: RawVec(vec![mtproto::types::FutureSalt {
            valid_since: 3,
            valid_until: 4,
            salt: 5,
        }]),
    }
    .into();
    // id, req_msg_id, now, count, then one bare salt of 16 bytes.
    assert_eq!(roundtrip(&salts).len(), 4 + 8 + 4 + 4 + 16);
}

#[test]
fn errors() {
    assert_eq!(
        enums::InputPeer::from_bytes(&[1, 2, 3, 4]),
        Err(tg_tl::Error::UnexpectedConstructor { id: 0x04030201 })
    );
    assert_eq!(
        enums::InputPeer::from_bytes(&[0x4c, 0xa5, 0xe8, 0xdd, 0]),
        Err(tg_tl::Error::UnexpectedEof)
    );
    assert_eq!(String::from_bytes(&[5, b'a']), Err(tg_tl::Error::UnexpectedEof));
    // A huge count can't make the reader allocate.
    assert_eq!(
        Vec::<i64>::from_bytes(&[0x15, 0xc4, 0xb5, 0x1c, 0xff, 0xff, 0xff, 0x7f]),
        Err(tg_tl::Error::UnexpectedEof)
    );
}

#[test]
fn a_request_reads_back() {
    let request = functions::messages::SendMessage {
        no_webpage: true,
        silent: false,
        background: false,
        clear_draft: false,
        noforwards: false,
        update_stickersets_order: false,
        invert_media: false,
        allow_paid_floodskip: false,
        peer: enums::InputPeer::InputPeerSelf,
        reply_to: None,
        message: "hello".into(),
        random_id: 7,
        reply_markup: None,
        entities: Some(vec![types::MessageEntityBold { offset: 0, length: 5 }.into()]),
        schedule_date: None,
        schedule_repeat_period: None,
        send_as: None,
        quick_reply_shortcut: None,
        effect: None,
        allow_paid_stars: None,
        suggested_post: None,
        rich_message: None,
    };
    let bytes = roundtrip(&request);
    assert_eq!(
        bytes[..4],
        functions::messages::SendMessage::CONSTRUCTOR_ID.to_le_bytes()
    );
    // Another request's bytes are refused.
    assert!(functions::messages::GetHistory::from_bytes(&bytes).is_err());
}
