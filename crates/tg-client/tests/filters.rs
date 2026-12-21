//! Filters on messages' media, service actions, senders and text.

mod common;

use std::sync::Arc;

use common::*;
use tg_client::dispatcher::{Context, Me};
use tg_client::filters::{self, Filter};
use tg_client::{CachedPeer, Client, Message, PeerId, PeerKind};
use tg_tl::{enums, types, Deserializable, Serializable};

const ME: i64 = 1000;

fn user_peer(id: i64) -> enums::Peer {
    types::PeerUser { user_id: id }.into()
}

fn channel_peer(id: i64) -> enums::Peer {
    types::PeerChannel { channel_id: id }.into()
}

fn message(peer: enums::Peer, text: &str, edit: impl FnOnce(&mut types::Message)) -> Message {
    let mut message = fake_message(1, peer, 1_700_000_000, text);
    match &mut message {
        enums::Message::Message(message) => edit(message),
        _ => unreachable!(),
    }
    message.into()
}

fn plain() -> Message {
    message(user_peer(5), "text", |_| {})
}

fn service(
    peer: enums::Peer,
    action: impl Into<enums::MessageAction>,
    edit: impl FnOnce(&mut types::MessageService),
) -> Message {
    let mut bytes = Vec::new();
    0x7a800e0au32.serialize(&mut bytes);
    0u32.serialize(&mut bytes);
    1i32.serialize(&mut bytes);
    peer.serialize(&mut bytes);
    1_700_000_000i32.serialize(&mut bytes);
    action.into().serialize(&mut bytes);
    let mut message = enums::Message::from_bytes(&bytes).unwrap();
    match &mut message {
        enums::Message::Service(message) => edit(message),
        _ => unreachable!(),
    }
    message.into()
}

fn act(action: impl Into<enums::MessageAction>) -> Message {
    service(user_peer(5), action, |_| {})
}

fn cached(id: PeerId, kind: PeerKind, username: Option<&str>, others: &[&str]) -> CachedPeer {
    CachedPeer {
        id,
        kind,
        access_hash: Some(1),
        min: false,
        username: username.map(str::to_owned),
        other_usernames: others.iter().map(|name| (*name).to_owned()).collect(),
        phone: None,
        name: "cached".into(),
    }
}

async fn context() -> (FakeDc, Context) {
    let dc = FakeDc::start(2, |_| vec![Action::Result(nearest_dc(2))]).await;
    let mut session = session(2, &[2]);
    session.user_id = Some(ME);
    session.peers = vec![
        cached(PeerId::User(5), PeerKind::User, Some("Alice"), &["alice_two"]),
        cached(PeerId::User(6), PeerKind::User, None, &[]),
        cached(PeerId::Channel(300), PeerKind::Broadcast, Some("news"), &[]),
    ];
    let client = Client::connect(config(&[(2, &dc)]), session).await.unwrap();
    let me = Me {
        id: ME,
        username: None,
        bot: false,
    };
    (
        dc,
        Context {
            client,
            me: Arc::new(me),
        },
    )
}

/// Which of the filters let the message through.
fn passing(ctx: &Context, filters: &[(&'static str, Filter<Message>)], message: &Message) -> Vec<&'static str> {
    filters
        .iter()
        .filter(|(_, filter)| filter.check(message, ctx))
        .map(|(name, _)| *name)
        .collect()
}

fn photo(edit: impl FnOnce(&mut types::MessageMediaPhoto)) -> Message {
    let mut media = types::MessageMediaPhoto {
        spoiler: false,
        live_photo: false,
        photo: Some(types::PhotoEmpty { id: 1 }.into()),
        ttl_seconds: None,
        video: None,
    };
    edit(&mut media);
    message(user_peer(5), "", |m| m.media = Some(media.into()))
}

fn video(edit: impl FnOnce(&mut types::MessageMediaDocument)) -> Message {
    let mut media = types::MessageMediaDocument {
        nopremium: false,
        spoiler: false,
        video: true,
        round: false,
        voice: false,
        document: Some(types::DocumentEmpty { id: 1 }.into()),
        alt_documents: None,
        video_cover: None,
        video_timestamp: None,
        ttl_seconds: None,
    };
    edit(&mut media);
    message(user_peer(5), "", |m| m.media = Some(media.into()))
}

#[tokio::test]
async fn media_details_are_told_apart() {
    let (_dc, ctx) = context().await;
    let all = [
        ("caption", filters::caption()),
        ("self_destruction", filters::self_destruction()),
        ("media_spoiler", filters::media_spoiler()),
        ("live_location", filters::live_location()),
        ("game", filters::game()),
        ("story", filters::story()),
    ];
    assert!(passing(&ctx, &all, &plain()).is_empty());
    assert!(passing(&ctx, &all, &photo(|_| {})).is_empty());
    let captioned = match photo(|_| {}).raw {
        enums::Message::Message(mut m) => {
            m.message = "look".into();
            Message::from(enums::Message::from(m))
        }
        _ => unreachable!(),
    };
    assert_eq!(passing(&ctx, &all, &captioned), ["caption"]);
    assert_eq!(
        passing(&ctx, &all, &photo(|p| p.ttl_seconds = Some(10))),
        ["self_destruction"]
    );
    assert_eq!(
        passing(&ctx, &all, &video(|v| v.ttl_seconds = Some(10))),
        ["self_destruction"]
    );
    assert_eq!(passing(&ctx, &all, &photo(|p| p.spoiler = true)), ["media_spoiler"]);
    assert_eq!(passing(&ctx, &all, &video(|v| v.spoiler = true)), ["media_spoiler"]);
    assert!(passing(&ctx, &all, &video(|_| {})).is_empty());

    let geo = |live: bool| {
        let point: enums::GeoPoint = types::GeoPointEmpty {}.into();
        let media: enums::MessageMedia = if live {
            types::MessageMediaGeoLive {
                geo: point,
                heading: None,
                period: 60,
                proximity_notification_radius: None,
            }
            .into()
        } else {
            types::MessageMediaGeo { geo: point }.into()
        };
        message(user_peer(5), "", |m| m.media = Some(media))
    };
    assert_eq!(passing(&ctx, &all, &geo(true)), ["live_location"]);
    assert!(passing(&ctx, &all, &geo(false)).is_empty());
    let story = message(user_peer(5), "", |m| {
        m.media = Some(
            types::MessageMediaStory {
                via_mention: false,
                peer: user_peer(5),
                id: 3,
                story: None,
            }
            .into(),
        )
    });
    assert_eq!(passing(&ctx, &all, &story), ["story"]);
}

fn reply_header(edit: impl FnOnce(&mut types::MessageReplyHeader)) -> enums::MessageReplyHeader {
    let mut bytes = Vec::new();
    0xddb5ab75u32.serialize(&mut bytes);
    0u32.serialize(&mut bytes);
    let mut header = enums::MessageReplyHeader::from_bytes(&bytes).unwrap();
    match &mut header {
        enums::MessageReplyHeader::MessageReplyHeader(header) => edit(header),
        _ => unreachable!(),
    }
    header
}

fn forward_header(edit: impl FnOnce(&mut types::MessageFwdHeader)) -> enums::MessageFwdHeader {
    let mut bytes = Vec::new();
    0x4e4df4bbu32.serialize(&mut bytes);
    0u32.serialize(&mut bytes);
    1_600_000_000i32.serialize(&mut bytes);
    let mut header = enums::MessageFwdHeader::from_bytes(&bytes).unwrap();
    let enums::MessageFwdHeader::MessageFwdHeader(inner) = &mut header;
    edit(inner);
    header
}

#[tokio::test]
async fn message_details_are_told_apart() {
    let (_dc, ctx) = context().await;
    let all = [
        ("quote", filters::quote()),
        ("reply_keyboard", filters::reply_keyboard()),
        ("paid_message", filters::paid_message()),
        ("sender_chat", filters::sender_chat()),
        ("linked_channel", filters::linked_channel()),
        ("direct", filters::direct()),
    ];
    assert!(passing(&ctx, &all, &plain()).is_empty());
    let quoting = message(user_peer(5), "", |m| {
        m.reply_to = Some(reply_header(|h| h.quote = true))
    });
    assert_eq!(passing(&ctx, &all, &quoting), ["quote"]);
    let replying = message(user_peer(5), "", |m| {
        m.reply_to = Some(reply_header(|h| h.reply_to_msg_id = Some(1)))
    });
    assert!(passing(&ctx, &all, &replying).is_empty());

    let keyboard = |markup: enums::ReplyMarkup| message(user_peer(5), "", |m| m.reply_markup = Some(markup));
    let keys = types::ReplyKeyboardMarkup {
        resize: false,
        single_use: false,
        selective: false,
        persistent: false,
        force_reply: false,
        rows: Vec::new(),
        placeholder: None,
    };
    assert_eq!(passing(&ctx, &all, &keyboard(keys.into())), ["reply_keyboard"]);
    let inline = types::ReplyInlineMarkup {
        force_reply: false,
        rows: Vec::new(),
    };
    assert!(passing(&ctx, &all, &keyboard(inline.into())).is_empty());
    assert!(passing(
        &ctx,
        &all,
        &keyboard(types::ReplyKeyboardHide { selective: false }.into())
    )
    .is_empty());

    let paid = message(user_peer(5), "", |m| m.paid_message_stars = Some(10));
    assert_eq!(passing(&ctx, &all, &paid), ["paid_message"]);

    // A channel's post is sent by the channel.
    assert_eq!(
        passing(&ctx, &all, &message(channel_peer(300), "", |_| {})),
        ["sender_chat"]
    );
    let as_group = message(channel_peer(301), "", |m| m.from_id = Some(channel_peer(301)));
    let in_basic_group = message(types::PeerChat { chat_id: 77 }.into(), "", |_| {});
    assert_eq!(passing(&ctx, &all, &in_basic_group), ["sender_chat"]);
    assert_eq!(passing(&ctx, &all, &as_group), ["sender_chat"]);
    let by_user = message(channel_peer(301), "", |m| m.from_id = Some(user_peer(5)));
    assert!(passing(&ctx, &all, &by_user).is_empty());

    let automatic = |from: i64, forwarded_from: i64, post: Option<i32>, chat: enums::Peer| {
        message(chat, "", |m| {
            m.from_id = Some(channel_peer(from));
            m.fwd_from = Some(forward_header(|h| {
                h.from_id = Some(channel_peer(forwarded_from));
                h.channel_post = post;
            }));
        })
    };
    assert_eq!(
        passing(&ctx, &all, &automatic(300, 300, Some(7), channel_peer(301))),
        ["sender_chat", "linked_channel"]
    );
    // Forwarded by someone else, not a post, or not into a group.
    assert_eq!(
        passing(&ctx, &all, &automatic(302, 300, Some(7), channel_peer(301))),
        ["sender_chat"]
    );
    assert_eq!(
        passing(&ctx, &all, &automatic(300, 300, None, channel_peer(301))),
        ["sender_chat"]
    );
    assert_eq!(
        passing(&ctx, &all, &automatic(300, 300, Some(7), user_peer(5))),
        ["sender_chat"]
    );

    let direct = message(channel_peer(301), "", |m| {
        m.from_id = Some(user_peer(5));
        m.saved_peer_id = Some(user_peer(5));
    });
    assert_eq!(passing(&ctx, &all, &direct), ["direct"]);
    let direct_service = service(channel_peer(301), types::MessageActionPinMessage {}, |m| {
        m.from_id = Some(user_peer(5));
        m.saved_peer_id = Some(user_peer(5));
    });
    assert_eq!(passing(&ctx, &all, &direct_service), ["direct"]);
    // Saved Messages keep the chat each message came from, too.
    let saved = message(user_peer(ME), "", |m| m.saved_peer_id = Some(user_peer(5)));
    assert!(passing(&ctx, &all, &saved).is_empty());
}

fn group_call() -> enums::InputGroupCall {
    types::InputGroupCall { id: 1, access_hash: 2 }.into()
}

fn star_gift() -> enums::StarGift {
    let mut bytes = Vec::new();
    0x313a9547u32.serialize(&mut bytes);
    0u32.serialize(&mut bytes);
    1i64.serialize(&mut bytes);
    enums::Document::from(types::DocumentEmpty { id: 9 }).serialize(&mut bytes);
    50i64.serialize(&mut bytes);
    40i64.serialize(&mut bytes);
    enums::StarGift::from_bytes(&bytes).unwrap()
}

fn offer(accepted: bool, declined: bool) -> Message {
    act(types::MessageActionStarGiftPurchaseOffer {
        accepted,
        declined,
        gift: star_gift(),
        price: types::StarsAmount { amount: 10, nanos: 0 }.into(),
        expires_at: 0,
    })
}

#[tokio::test]
async fn service_actions_are_told_apart() {
    let (_dc, ctx) = context().await;
    let all = [
        ("new_chat_title", filters::new_chat_title()),
        ("new_chat_photo", filters::new_chat_photo()),
        ("delete_chat_photo", filters::delete_chat_photo()),
        ("group_chat_created", filters::group_chat_created()),
        ("supergroup_chat_created", filters::supergroup_chat_created()),
        ("channel_chat_created", filters::channel_chat_created()),
        ("migrate_to_chat_id", filters::migrate_to_chat_id()),
        ("migrate_from_chat_id", filters::migrate_from_chat_id()),
        ("pinned_message", filters::pinned_message()),
        ("game_high_score", filters::game_high_score()),
        ("video_chat_started", filters::video_chat_started()),
        ("video_chat_ended", filters::video_chat_ended()),
        ("video_chat_scheduled", filters::video_chat_scheduled()),
        ("video_chat_members_invited", filters::video_chat_members_invited()),
        ("successful_payment", filters::successful_payment()),
        ("gift_code", filters::gift_code()),
        ("gift_offer", filters::gift_offer()),
        ("gift_offer_accepted", filters::gift_offer_accepted()),
        ("gift_offer_rejected", filters::gift_offer_rejected()),
        ("users_shared", filters::users_shared()),
        ("chat_shared", filters::chat_shared()),
    ];
    assert!(passing(&ctx, &all, &plain()).is_empty());
    let cases: Vec<(Message, &[&str])> = vec![
        (
            act(types::MessageActionChatEditTitle { title: "t".into() }),
            &["new_chat_title"],
        ),
        (
            act(types::MessageActionChatEditPhoto {
                photo: types::PhotoEmpty { id: 1 }.into(),
            }),
            &["new_chat_photo"],
        ),
        (act(types::MessageActionChatDeletePhoto {}), &["delete_chat_photo"]),
        (
            act(types::MessageActionChatCreate {
                title: "t".into(),
                users: vec![5],
            }),
            &["group_chat_created"],
        ),
        (
            service(
                channel_peer(301),
                types::MessageActionChannelCreate { title: "t".into() },
                |_| {},
            ),
            &["supergroup_chat_created"],
        ),
        (
            service(
                channel_peer(300),
                types::MessageActionChannelCreate { title: "t".into() },
                |m| m.post = true,
            ),
            &["channel_chat_created"],
        ),
        (
            act(types::MessageActionChatMigrateTo { channel_id: 301 }),
            &["migrate_to_chat_id"],
        ),
        (
            act(types::MessageActionChannelMigrateFrom {
                title: "t".into(),
                chat_id: 77,
            }),
            &["migrate_from_chat_id"],
        ),
        (act(types::MessageActionPinMessage {}), &["pinned_message"]),
        (
            act(types::MessageActionGameScore { game_id: 1, score: 9 }),
            &["game_high_score"],
        ),
        (
            act(types::MessageActionGroupCall {
                call: group_call(),
                duration: None,
            }),
            &["video_chat_started"],
        ),
        (
            act(types::MessageActionGroupCall {
                call: group_call(),
                duration: Some(60),
            }),
            &["video_chat_ended"],
        ),
        (
            act(types::MessageActionGroupCallScheduled {
                call: group_call(),
                schedule_date: 1,
            }),
            &["video_chat_scheduled"],
        ),
        (
            act(types::MessageActionInviteToGroupCall {
                call: group_call(),
                users: vec![5],
            }),
            &["video_chat_members_invited"],
        ),
        (
            act(types::MessageActionPaymentSent {
                recurring_init: false,
                recurring_used: false,
                currency: "XTR".into(),
                total_amount: 5,
                invoice_slug: None,
                subscription_until_date: None,
            }),
            &["successful_payment"],
        ),
        (offer(false, false), &["gift_offer"]),
        (offer(true, false), &["gift_offer_accepted"]),
        (offer(false, true), &["gift_offer_rejected"]),
        (
            act(types::MessageActionStarGiftPurchaseOfferDeclined {
                expired: true,
                gift: star_gift(),
                price: types::StarsAmount { amount: 10, nanos: 0 }.into(),
            }),
            &["gift_offer_rejected"],
        ),
        (
            act(types::MessageActionRequestedPeer {
                button_id: 1,
                peers: vec![user_peer(5), user_peer(6)],
            }),
            &["users_shared"],
        ),
        (
            act(types::MessageActionRequestedPeer {
                button_id: 1,
                peers: vec![channel_peer(300)],
            }),
            &["chat_shared"],
        ),
        (
            act(types::MessageActionRequestedPeerSentMe {
                button_id: 1,
                peers: vec![types::RequestedPeerUser {
                    user_id: 5,
                    first_name: None,
                    last_name: None,
                    username: None,
                    photo: None,
                }
                .into()],
            }),
            &["users_shared"],
        ),
        (
            act(types::MessageActionRequestedPeerSentMe {
                button_id: 1,
                peers: vec![types::RequestedPeerChat {
                    chat_id: 77,
                    title: None,
                    photo: None,
                }
                .into()],
            }),
            &["chat_shared"],
        ),
        (
            act(types::MessageActionRequestedPeer {
                button_id: 1,
                peers: Vec::new(),
            }),
            &[],
        ),
    ];
    for (message, expected) in cases {
        assert_eq!(passing(&ctx, &all, &message), expected, "{:?}", message.action());
    }
}

#[tokio::test]
async fn usernames_are_read_from_the_cache() {
    let (_dc, ctx) = context().await;
    let from = |names: &[&str], sender: i64| {
        filters::from_usernames(names).check(
            &message(channel_peer(300), "", |m| m.from_id = Some(user_peer(sender))),
            &ctx,
        )
    };
    assert!(from(&["alice"], 5));
    assert!(from(&["@ALICE"], 5));
    assert!(from(&["bob", "Alice_Two"], 5));
    assert!(!from(&["bob"], 5));
    // Not in the cache, or without a username.
    assert!(!from(&["alice"], 7));
    assert!(!from(&["alice"], 6));
    let chat =
        |names: &[&str], peer: enums::Peer| filters::chat_usernames(names).check(&message(peer, "", |_| {}), &ctx);
    assert!(chat(&["@News"], channel_peer(300)));
    assert!(!chat(&["alice"], channel_peer(300)));
    assert!(chat(&["alice"], user_peer(5)));
}

#[cfg(feature = "regex")]
#[tokio::test]
async fn patterns_search_texts_data_and_queries() {
    use tg_client::dispatcher::{CallbackQuery, InlineQuery};
    use tg_client::filters::Regex;

    let (_dc, ctx) = context().await;
    let greeting = filters::regex::<Message>(Regex::new(r"(?i)\bhello\b").unwrap());
    assert!(greeting.check(&message(user_peer(5), "Well, HELLO there", |_| {}), &ctx));
    assert!(!greeting.check(&message(user_peer(5), "hellos", |_| {}), &ctx));
    assert!(!greeting.check(&act(types::MessageActionPinMessage {}), &ctx));

    let query = |data: Option<&[u8]>| CallbackQuery {
        id: 1,
        user: PeerId::User(5),
        chat: None,
        message_id: None,
        inline_message_id: None,
        data: data.map(<[u8]>::to_vec),
        game: None,
        chat_instance: 0,
    };
    let votes = filters::regex::<CallbackQuery>(Regex::new(r"^vote:\d+$").unwrap());
    assert!(votes.check(&query(Some(b"vote:12")), &ctx));
    assert!(!votes.check(&query(Some(b"vote:x")), &ctx));
    assert!(!votes.check(&query(Some(b"vote:\xff")), &ctx));
    // Data that isn't text isn't searched at all.
    let any_vote = filters::regex::<CallbackQuery>(Regex::new(r"^vote:").unwrap());
    assert!(any_vote.check(&query(Some(b"vote:x")), &ctx));
    assert!(!any_vote.check(&query(Some(b"vote:\xff")), &ctx));
    assert!(!votes.check(&query(None), &ctx));

    let inline = |text: &str| InlineQuery {
        id: 1,
        user: PeerId::User(5),
        query: text.into(),
        offset: String::new(),
        chat_type: None,
        location: None,
    };
    let gifs = filters::regex::<InlineQuery>(Regex::new(r"^gif ").unwrap());
    assert!(gifs.check(&inline("gif cats"), &ctx));
    assert!(!gifs.check(&inline("cats gif "), &ctx));
}

fn rights() -> enums::ChatAdminRights {
    let mut bytes = Vec::new();
    0x5fb224d5u32.serialize(&mut bytes);
    1u32.serialize(&mut bytes);
    enums::ChatAdminRights::from_bytes(&bytes).unwrap()
}

#[tokio::test]
async fn admin_creator_and_forum_come_from_the_chats_seen() {
    let channel = |id: i64, edit: fn(&mut types::Channel)| {
        let mut chat = fake_channel(id, 1, "C", "", true);
        if let enums::Chat::Channel(channel) = &mut chat {
            edit(channel);
        }
        chat
    };
    let mut group = fake_group(77, "G", 3);
    if let enums::Chat::Chat(group) = &mut group {
        group.creator = true;
    }
    let chats = vec![
        channel(401, |c| c.admin_rights = Some(rights())),
        channel(402, |c| c.forum = true),
        channel(403, |c| c.admin_rights = Some(rights())),
        group,
        // Left, or banned: no longer an admin.
        types::ChannelForbidden {
            broadcast: false,
            megagroup: true,
            monoforum: false,
            id: 403,
            access_hash: 1,
            title: "C".into(),
            until_date: None,
        }
        .into(),
        // A copy in part says nothing of rights: what was known stays.
        channel(401, |c| c.min = true),
    ];
    let dc = FakeDc::start(2, move |call| {
        if call.is::<tg_tl::functions::messages::GetChats>() {
            let answer: enums::messages::Chats = types::messages::Chats { chats: chats.clone() }.into();
            vec![Action::Result(answer.to_bytes())]
        } else {
            vec![Action::Result(nearest_dc(2))]
        }
    })
    .await;
    let client = Client::connect(config(&[(2, &dc)]), session(2, &[2])).await.unwrap();
    let ctx = Context {
        client: client.clone(),
        me: Arc::new(Me {
            id: ME,
            username: None,
            bot: false,
        }),
    };
    assert_eq!(client.chat_flags(PeerId::Channel(401)), None);
    client
        .invoke(&tg_tl::functions::messages::GetChats { id: vec![] })
        .await
        .unwrap();

    let all = [
        ("admin", filters::admin()),
        ("creator", filters::creator()),
        ("forum", filters::forum()),
    ];
    let in_chat = |peer: enums::Peer| message(peer, "", |m| m.from_id = Some(user_peer(5)));
    assert_eq!(passing(&ctx, &all, &in_chat(channel_peer(401))), ["admin"]);
    assert_eq!(passing(&ctx, &all, &in_chat(channel_peer(402))), ["forum"]);
    assert!(passing(&ctx, &all, &in_chat(channel_peer(403))).is_empty());
    assert_eq!(
        passing(&ctx, &all, &in_chat(types::PeerChat { chat_id: 77 }.into())),
        ["admin", "creator"]
    );
    // Never seen.
    assert!(passing(&ctx, &all, &in_chat(channel_peer(404))).is_empty());
    assert!(passing(&ctx, &all, &in_chat(user_peer(5))).is_empty());
}
