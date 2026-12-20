//! Privacy settings, against a fake data centre.

mod common;

use common::*;
use tg_client::{CachedPeer, Client, PeerId, PeerKind, PrivacyKey, PrivacyRule};
use tg_tl::{enums, functions, types, Deserializable, Identifiable, RemoteCall, Serializable};

const ME: i64 = 1000;
const ADA: i64 = 5;
const BOB: i64 = 6;

fn hash(id: i64) -> i64 {
    id * 7
}

fn result<T: Serializable>(value: T) -> Vec<Action> {
    vec![Action::Result(value.to_bytes())]
}

fn user_ids(users: &[enums::InputUser]) -> Vec<i64> {
    users
        .iter()
        .map(|user| match user {
            enums::InputUser::InputUser(user) => user.user_id,
            other => panic!("not a user: {other:?}"),
        })
        .collect()
}

/// What Telegram stores for the rules it was given.
fn stored(rule: &enums::InputPrivacyRule) -> enums::PrivacyRule {
    use enums::InputPrivacyRule as In;
    use enums::PrivacyRule as Out;
    match rule {
        In::InputPrivacyValueAllowAll => Out::PrivacyValueAllowAll,
        In::InputPrivacyValueAllowContacts => Out::PrivacyValueAllowContacts,
        In::InputPrivacyValueAllowCloseFriends => Out::PrivacyValueAllowCloseFriends,
        In::InputPrivacyValueAllowPremium => Out::PrivacyValueAllowPremium,
        In::InputPrivacyValueAllowBots => Out::PrivacyValueAllowBots,
        In::InputPrivacyValueAllowUsers(rule) => types::PrivacyValueAllowUsers {
            users: user_ids(&rule.users),
        }
        .into(),
        In::InputPrivacyValueAllowChatParticipants(rule) => types::PrivacyValueAllowChatParticipants {
            chats: rule.chats.clone(),
        }
        .into(),
        In::InputPrivacyValueDisallowAll => Out::PrivacyValueDisallowAll,
        In::InputPrivacyValueDisallowContacts => Out::PrivacyValueDisallowContacts,
        In::InputPrivacyValueDisallowBots => Out::PrivacyValueDisallowBots,
        In::InputPrivacyValueDisallowUsers(rule) => types::PrivacyValueDisallowUsers {
            users: user_ids(&rule.users),
        }
        .into(),
        In::InputPrivacyValueDisallowChatParticipants(rule) => types::PrivacyValueDisallowChatParticipants {
            chats: rule.chats.clone(),
        }
        .into(),
    }
}

fn rules(rules: Vec<enums::PrivacyRule>) -> Vec<Action> {
    result(enums::account::PrivacyRules::from(types::account::PrivacyRules {
        rules,
        chats: Vec::new(),
        users: Vec::new(),
    }))
}

fn settings() -> types::GlobalPrivacySettings {
    types::GlobalPrivacySettings {
        archive_and_mute_new_noncontact_peers: true,
        keep_archived_unmuted: false,
        keep_archived_folders: false,
        hide_read_marks: true,
        new_noncontact_peers_require_premium: false,
        display_gifts_button: false,
        noncontact_peers_paid_stars: None,
        disallowed_gifts: None,
    }
}

async fn fake() -> FakeDc {
    FakeDc::start(2, |call| {
        if call.is::<functions::account::GetPrivacy>() {
            let request = functions::account::GetPrivacy::from_bytes(&call.query).unwrap();
            match request.key {
                enums::InputPrivacyKey::StatusTimestamp => rules(vec![
                    types::PrivacyValueDisallowUsers { users: vec![BOB] }.into(),
                    types::PrivacyValueAllowChatParticipants { chats: vec![77] }.into(),
                    enums::PrivacyRule::PrivacyValueAllowContacts,
                ]),
                _ => rules(vec![enums::PrivacyRule::PrivacyValueAllowAll]),
            }
        } else if call.is::<functions::account::SetPrivacy>() {
            let request = functions::account::SetPrivacy::from_bytes(&call.query).unwrap();
            rules(request.rules.iter().map(stored).collect())
        } else if call.is::<functions::account::GetGlobalPrivacySettings>() {
            result(enums::GlobalPrivacySettings::from(settings()))
        } else if call.is::<functions::account::SetGlobalPrivacySettings>() {
            let request = functions::account::SetGlobalPrivacySettings::from_bytes(&call.query).unwrap();
            result(request.settings)
        } else if call.is::<functions::account::GetAccountTTL>() {
            result(enums::AccountDaysTTL::from(types::AccountDaysTTL { days: 365 }))
        } else if call.is::<functions::account::SetAccountTTL>() || call.is::<functions::account::SetAuthorizationTTL>()
        {
            vec![Action::Result(true.to_bytes())]
        } else {
            panic!("an unexpected request");
        }
    })
    .await
}

fn known(id: i64) -> CachedPeer {
    CachedPeer {
        id: PeerId::User(id),
        kind: PeerKind::User,
        access_hash: Some(hash(id)),
        min: false,
        username: None,
        other_usernames: Vec::new(),
        phone: None,
        name: String::new(),
    }
}

async fn client(dc: &FakeDc) -> Client {
    let mut session = session(2, &[2]);
    session.user_id = Some(ME);
    session.peers = vec![known(ADA), known(BOB)];
    Client::connect(config(&[(2, dc)]), session).await.unwrap()
}

fn requests<R: RemoteCall + Deserializable + Identifiable>(dc: &FakeDc) -> Vec<R> {
    dc.calls()
        .iter()
        .filter(|call| call.is::<R>())
        .map(|call| R::from_bytes(&call.query).unwrap())
        .collect()
}

#[tokio::test]
async fn privacy_settings_are_read_and_set() {
    let dc = fake().await;
    let client = client(&dc).await;

    assert_eq!(
        client.privacy(PrivacyKey::LastSeen).await.unwrap(),
        [
            PrivacyRule::DisallowUsers(vec![PeerId::User(BOB)]),
            PrivacyRule::AllowChatMembers(vec![77]),
            PrivacyRule::AllowContacts,
        ]
    );
    assert_eq!(client.privacy(PrivacyKey::Bio).await.unwrap(), [PrivacyRule::AllowAll]);

    let every_rule = vec![
        PrivacyRule::AllowUsers(vec![PeerId::User(ADA)]),
        PrivacyRule::DisallowUsers(vec![PeerId::User(BOB), PeerId::User(ADA)]),
        PrivacyRule::AllowChatMembers(vec![77]),
        PrivacyRule::DisallowChatMembers(vec![78]),
        PrivacyRule::AllowCloseFriends,
        PrivacyRule::AllowPremium,
        PrivacyRule::AllowBots,
        PrivacyRule::DisallowBots,
        PrivacyRule::DisallowContacts,
        PrivacyRule::AllowContacts,
        PrivacyRule::AllowAll,
        PrivacyRule::DisallowAll,
    ];
    let set = client.set_privacy(PrivacyKey::ProfilePhoto, &every_rule).await.unwrap();
    assert_eq!(set, every_rule, "every rule goes there and back");
    // Someone the cache doesn't know can't be named.
    assert!(client
        .set_privacy(PrivacyKey::Calls, &[PrivacyRule::AllowUsers(vec![PeerId::User(404)])])
        .await
        .is_err());

    let keys = [
        (PrivacyKey::LastSeen, enums::InputPrivacyKey::StatusTimestamp),
        (PrivacyKey::PhoneNumber, enums::InputPrivacyKey::PhoneNumber),
        (PrivacyKey::FindByPhone, enums::InputPrivacyKey::AddedByPhone),
        (PrivacyKey::ProfilePhoto, enums::InputPrivacyKey::ProfilePhoto),
        (PrivacyKey::Forwards, enums::InputPrivacyKey::Forwards),
        (PrivacyKey::Calls, enums::InputPrivacyKey::PhoneCall),
        (PrivacyKey::CallsPeerToPeer, enums::InputPrivacyKey::PhoneP2P),
        (PrivacyKey::ChatInvites, enums::InputPrivacyKey::ChatInvite),
        (PrivacyKey::VoiceMessages, enums::InputPrivacyKey::VoiceMessages),
        (PrivacyKey::Bio, enums::InputPrivacyKey::About),
        (PrivacyKey::Birthday, enums::InputPrivacyKey::Birthday),
        (PrivacyKey::GiftsAutoSave, enums::InputPrivacyKey::StarGiftsAutoSave),
        (PrivacyKey::NoPaidMessages, enums::InputPrivacyKey::NoPaidMessages),
        (PrivacyKey::SavedMusic, enums::InputPrivacyKey::SavedMusic),
    ];
    for (key, _) in &keys[2..] {
        if *key != PrivacyKey::Bio {
            client.privacy(*key).await.unwrap();
        }
    }
    let asked: Vec<_> = requests::<functions::account::GetPrivacy>(&dc)
        .into_iter()
        .map(|request| request.key)
        .collect();
    let mut expected = vec![keys[0].1.clone(), keys[9].1.clone()];
    expected.extend(
        keys[2..]
            .iter()
            .filter(|(key, _)| *key != PrivacyKey::Bio)
            .map(|(_, raw)| raw.clone()),
    );
    assert_eq!(asked, expected);
    client.set_privacy(PrivacyKey::PhoneNumber, &[]).await.unwrap();
    let set = requests::<functions::account::SetPrivacy>(&dc);
    assert_eq!(
        set.iter().map(|request| request.key.clone()).collect::<Vec<_>>(),
        [keys[3].1.clone(), keys[1].1.clone()]
    );
}

#[tokio::test]
async fn account_settings_are_read_and_set() {
    let dc = fake().await;
    let client = client(&dc).await;

    let mut global = client.global_privacy_settings().await.unwrap();
    assert!(global.archive_and_mute_new_noncontact_peers && global.hide_read_marks);
    global.hide_read_marks = false;
    let saved = client.set_global_privacy_settings(global.clone()).await.unwrap();
    assert_eq!(saved, global);
    assert_eq!(
        requests::<functions::account::SetGlobalPrivacySettings>(&dc)[0].settings,
        global.into()
    );

    assert_eq!(client.account_ttl().await.unwrap(), 365);
    client.set_account_ttl(180).await.unwrap();
    let enums::AccountDaysTTL::AccountDaysTTL(ttl) = &requests::<functions::account::SetAccountTTL>(&dc)[0].ttl;
    assert_eq!(ttl.days, 180);
    client.set_session_ttl(90).await.unwrap();
    assert_eq!(
        requests::<functions::account::SetAuthorizationTTL>(&dc)[0].authorization_ttl_days,
        90
    );
}
