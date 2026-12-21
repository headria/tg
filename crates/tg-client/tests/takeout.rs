//! Takeout sessions and the `invokeWith…` wrappers, and story reactions,
//! birthday suggestions, earlier profile photos and phone verification,
//! against a fake data centre.

mod common;

use common::*;
use tg_client::{Birthday, CachedPeer, Client, PeerId, PeerKind, Reaction, TakeoutScope};
use tg_tl::{enums, functions, types, Deserializable, Identifiable, RemoteCall, Serializable};

const ME: i64 = 1000;
const ADA: i64 = 500;
/// Only the wrapped answers name this user.
const CY: i64 = 502;
const BOT: i64 = 600;
const TAKEOUT: i64 = 42;

fn result<T: Serializable>(value: T) -> Vec<Action> {
    vec![Action::Result(value.to_bytes())]
}

fn no_updates() -> enums::Updates {
    types::Updates {
        updates: Vec::new(),
        users: Vec::new(),
        chats: Vec::new(),
        date: 1,
        seq: 0,
    }
    .into()
}

fn photo(id: i64) -> types::Photo {
    types::Photo {
        has_stickers: false,
        id,
        access_hash: id * 3,
        file_reference: vec![9],
        date: 1_700_000_000,
        sizes: Vec::new(),
        video_sizes: None,
        dc_id: 2,
    }
}

fn is_wrapper(call: &Call) -> bool {
    call.is::<functions::InvokeWithTakeout<functions::users::GetUsers>>()
        || call.is::<functions::InvokeWithoutUpdates<functions::users::GetUsers>>()
        || call.is::<functions::InvokeWithMessagesRange<functions::users::GetUsers>>()
        || call.is::<functions::InvokeWithReCaptcha<functions::users::GetUsers>>()
}

async fn fake() -> FakeDc {
    FakeDc::start(2, |call| {
        if call.is::<functions::account::InitTakeoutSession>() {
            result(enums::account::Takeout::from(types::account::Takeout { id: TAKEOUT }))
        } else if is_wrapper(call) {
            let finish = functions::account::FinishTakeoutSession { success: true }.to_bytes();
            let failed = functions::account::FinishTakeoutSession { success: false }.to_bytes();
            if call.query.ends_with(&finish) || call.query.ends_with(&failed) {
                result(true)
            } else {
                result(vec![fake_user(CY, CY * 7, "Cy", "cy")])
            }
        } else if call.is::<functions::stories::SendReaction>() || call.is::<functions::users::SuggestBirthday>() {
            result(no_updates())
        } else if call.is::<functions::photos::UpdateProfilePhoto>() {
            let request = functions::photos::UpdateProfilePhoto::from_bytes(&call.query).unwrap();
            let enums::InputPhoto::InputPhoto(input) = request.id else {
                panic!("no photo");
            };
            if input.id == 0 {
                return result(enums::photos::Photo::from(types::photos::Photo {
                    photo: types::PhotoEmpty { id: 0 }.into(),
                    users: Vec::new(),
                }));
            }
            result(enums::photos::Photo::from(types::photos::Photo {
                photo: photo(input.id).into(),
                users: Vec::new(),
            }))
        } else if call.is::<functions::account::SendVerifyPhoneCode>() {
            result(enums::auth::SentCode::from(types::auth::SentCode {
                r#type: types::auth::SentCodeTypeSms { length: 5 }.into(),
                phone_code_hash: "hash1".into(),
                next_type: None,
                timeout: Some(60),
            }))
        } else if call.is::<functions::account::VerifyPhone>() {
            let request = functions::account::VerifyPhone::from_bytes(&call.query).unwrap();
            if request.phone_code == "12345" {
                result(true)
            } else {
                vec![Action::Error(400, "PHONE_CODE_INVALID")]
            }
        } else {
            panic!(
                "an unexpected request {:08x}",
                u32::from_le_bytes(call.query[..4].try_into().unwrap())
            );
        }
    })
    .await
}

async fn client(dc: &FakeDc) -> Client {
    let mut session = session(2, &[2]);
    session.user_id = Some(ME);
    session.peers = [(ADA, PeerKind::User), (BOT, PeerKind::Bot)]
        .into_iter()
        .map(|(id, kind)| CachedPeer {
            id: PeerId::User(id),
            kind,
            access_hash: Some(id * 7),
            min: false,
            username: None,
            other_usernames: Vec::new(),
            phone: None,
            name: String::new(),
        })
        .collect();
    Client::connect(config(&[(2, dc)]), session).await.unwrap()
}

fn requests<R: RemoteCall + Deserializable + Identifiable>(dc: &FakeDc) -> Vec<R> {
    dc.calls()
        .iter()
        .filter(|call| call.is::<R>())
        .map(|call| R::from_bytes(&call.query).unwrap())
        .collect()
}

fn wrapped(dc: &FakeDc) -> Vec<Vec<u8>> {
    dc.calls()
        .iter()
        .filter(|call| is_wrapper(call))
        .map(|call| call.query.clone())
        .collect()
}

fn get_users() -> functions::users::GetUsers {
    functions::users::GetUsers {
        id: vec![enums::InputUser::InputUserSelf],
    }
}

fn input_user(id: i64) -> enums::InputUser {
    types::InputUser {
        user_id: id,
        access_hash: id * 7,
    }
    .into()
}

#[tokio::test]
async fn a_takeout_session_wraps_its_requests() {
    let dc = fake().await;
    let client = client(&dc).await;

    let scope = TakeoutScope {
        contacts: true,
        user_messages: true,
        chat_messages: false,
        megagroup_messages: true,
        channel_messages: false,
        files: Some(1 << 20),
    };
    let takeout = client.start_takeout(scope).await.unwrap();
    assert_eq!(takeout.id(), TAKEOUT);
    let init = &requests::<functions::account::InitTakeoutSession>(&dc)[0];
    assert_eq!(
        (
            init.contacts,
            init.message_users,
            init.message_chats,
            init.message_megagroups,
            init.message_channels,
            init.files,
            init.file_max_size
        ),
        (true, true, false, true, false, true, Some(1 << 20))
    );
    let scope = TakeoutScope {
        chat_messages: true,
        channel_messages: true,
        ..TakeoutScope::default()
    };
    client.start_takeout(scope).await.unwrap();
    let init = &requests::<functions::account::InitTakeoutSession>(&dc)[1];
    assert!(init.message_chats && init.message_channels && !init.contacts && !init.message_users);
    assert_eq!((init.files, init.file_max_size), (false, None));

    let users = takeout.invoke(&get_users()).await.unwrap();
    assert_eq!(users.len(), 1);
    // The answer's users go into the cache.
    assert_eq!(client.cached_peer(PeerId::User(CY)).unwrap().access_hash, Some(CY * 7));
    takeout.finish(true).await.unwrap();
    assert_eq!(
        wrapped(&dc),
        [
            functions::InvokeWithTakeout {
                takeout_id: TAKEOUT,
                query: get_users()
            }
            .to_bytes(),
            functions::InvokeWithTakeout {
                takeout_id: TAKEOUT,
                query: functions::account::FinishTakeoutSession { success: true }
            }
            .to_bytes(),
        ]
    );
}

#[tokio::test]
async fn the_other_wrappers() {
    let dc = fake().await;
    let client = client(&dc).await;

    client.invoke_without_updates(&get_users()).await.unwrap();
    client.invoke_in_range(3, 9, &get_users()).await.unwrap();
    client.invoke_with_recaptcha("tok", &get_users()).await.unwrap();
    assert_eq!(
        wrapped(&dc),
        [
            functions::InvokeWithoutUpdates { query: get_users() }.to_bytes(),
            functions::InvokeWithMessagesRange {
                range: types::MessageRange { min_id: 3, max_id: 9 }.into(),
                query: get_users(),
            }
            .to_bytes(),
            functions::InvokeWithReCaptcha {
                token: "tok".into(),
                query: get_users(),
            }
            .to_bytes(),
        ]
    );
    assert!(client.cached_peer(PeerId::User(CY)).is_some());
}

#[tokio::test]
async fn stories_birthdays_photos_and_phones() {
    let dc = fake().await;
    let client = client(&dc).await;
    let ada = PeerId::User(ADA);

    client
        .react_to_story(ada, 7, Some(Reaction::from("🔥")), true)
        .await
        .unwrap();
    client.react_to_story(ada, 7, None, false).await.unwrap();
    let reactions = requests::<functions::stories::SendReaction>(&dc);
    let peer: enums::InputPeer = types::InputPeerUser {
        user_id: ADA,
        access_hash: ADA * 7,
    }
    .into();
    assert_eq!(
        reactions
            .iter()
            .map(|r| (r.add_to_recent, r.peer.clone(), r.story_id, r.reaction.clone()))
            .collect::<Vec<_>>(),
        [
            (
                true,
                peer.clone(),
                7,
                types::ReactionEmoji {
                    emoticon: "🔥".into()
                }
                .into()
            ),
            (false, peer, 7, enums::Reaction::Empty),
        ]
    );

    let birthday = Birthday {
        day: 3,
        month: 4,
        year: Some(1990),
    };
    client.suggest_birthday(ada, birthday).await.unwrap();
    let suggested = &requests::<functions::users::SuggestBirthday>(&dc)[0];
    assert_eq!(
        (suggested.id.clone(), suggested.birthday.clone()),
        (input_user(ADA), birthday.to_raw())
    );

    let current = client.reuse_profile_photo(&photo(12), false, None).await.unwrap();
    assert_eq!(current, photo(12));
    client
        .reuse_profile_photo(&photo(13), true, Some(PeerId::User(BOT)))
        .await
        .unwrap();
    let updates = requests::<functions::photos::UpdateProfilePhoto>(&dc);
    assert_eq!(
        updates
            .iter()
            .map(|u| (u.fallback, u.bot.clone(), u.id.clone()))
            .collect::<Vec<_>>(),
        [
            (
                false,
                None,
                types::InputPhoto {
                    id: 12,
                    access_hash: 36,
                    file_reference: vec![9]
                }
                .into()
            ),
            (
                true,
                Some(input_user(BOT)),
                types::InputPhoto {
                    id: 13,
                    access_hash: 39,
                    file_reference: vec![9]
                }
                .into()
            ),
        ]
    );
    assert!(client.reuse_profile_photo(&photo(0), false, None).await.is_err());

    let token = client.request_phone_verification_code("+4915112345").await.unwrap();
    assert_eq!(
        requests::<functions::account::SendVerifyPhoneCode>(&dc)[0].phone_number,
        "+4915112345"
    );
    assert!(client.verify_phone(&token, "00000").await.is_err());
    client.verify_phone(&token, "12345").await.unwrap();
    let verify = &requests::<functions::account::VerifyPhone>(&dc)[1];
    assert_eq!(
        (
            verify.phone_number.as_str(),
            verify.phone_code_hash.as_str(),
            verify.phone_code.as_str()
        ),
        ("+4915112345", "hash1", "12345")
    );
}

#[tokio::test]
async fn a_takeout_client_runs_every_request_in_the_session() {
    let dc = fake().await;
    let client = client(&dc).await;
    let takeout = client.start_takeout(TakeoutScope::default()).await.unwrap();

    let exporting = takeout.client();
    exporting.get_me().await.unwrap();
    // Its clones keep the session.
    exporting.clone().get_me().await.unwrap();
    takeout.finish(false).await.unwrap();
    let get_me = functions::InvokeWithTakeout {
        takeout_id: TAKEOUT,
        query: get_users(),
    }
    .to_bytes();
    assert_eq!(
        wrapped(&dc),
        [
            get_me.clone(),
            get_me,
            functions::InvokeWithTakeout {
                takeout_id: TAKEOUT,
                query: functions::account::FinishTakeoutSession { success: false }
            }
            .to_bytes(),
        ]
    );
}
