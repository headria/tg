//! Filters on messages' fields, entities and text.

mod common;

use std::sync::Arc;

use common::*;
use serde_json::{json, Value};
use tg_botapi::dispatcher::filters::{self, Filter};
use tg_botapi::dispatcher::Context;
use tg_botapi::types::Message;

fn context() -> Context {
    let me = serde_json::from_value(json!({"id": 42, "is_bot": true, "first_name": "Echo", "username": "Echo_Bot"}))
        .unwrap();
    Context {
        bot: tg_botapi::Bot::new(TOKEN),
        me: Arc::new(me),
    }
}

/// A message in a group, with these fields as well.
fn message(fields: Value) -> Message {
    let mut value = json!({"message_id": 1, "date": 0, "chat": {"id": -9, "type": "supergroup", "title": "Chat"}, "from": user(5, "Ada")});
    value
        .as_object_mut()
        .unwrap()
        .extend(fields.as_object().unwrap().clone());
    serde_json::from_value(value).unwrap()
}

fn passing(filters: &[(&'static str, Filter<Message>)], message: &Message) -> Vec<&'static str> {
    let ctx = context();
    filters
        .iter()
        .filter(|(_, filter)| filter.check(message, &ctx))
        .map(|(name, _)| *name)
        .collect()
}

#[test]
fn fields_are_told_apart() {
    let all = [
        ("sender_chat", filters::sender_chat()),
        ("quote", filters::quote()),
        ("paid_message", filters::paid_message()),
        ("business", filters::business()),
        ("edited", filters::edited()),
        ("automatic_forward", filters::automatic_forward()),
        ("media_spoiler", filters::media_spoiler()),
        ("new_chat_title", filters::new_chat_title()),
        ("new_chat_photo", filters::new_chat_photo()),
        ("delete_chat_photo", filters::delete_chat_photo()),
        ("supergroup_chat_created", filters::supergroup_chat_created()),
        ("migrate_from_chat_id", filters::migrate_from_chat_id()),
        ("pinned_message", filters::pinned_message()),
        ("video_chat_started", filters::video_chat_started()),
        ("video_chat_ended", filters::video_chat_ended()),
        ("forum_topic_closed", filters::forum_topic_closed()),
        ("connected_website", filters::connected_website()),
        ("inline_keyboard", filters::inline_keyboard()),
    ];
    assert!(passing(&all, &message(json!({"text": "hi"}))).is_empty());
    let cases = [
        (
            json!({"sender_chat": {"id": -9, "type": "supergroup", "title": "Chat"}}),
            "sender_chat",
        ),
        (json!({"quote": {"text": "q", "position": 0}}), "quote"),
        (json!({"paid_star_count": 3}), "paid_message"),
        (json!({"business_connection_id": "b"}), "business"),
        (json!({"edit_date": 5}), "edited"),
        (json!({"is_automatic_forward": true}), "automatic_forward"),
        (json!({"has_media_spoiler": true}), "media_spoiler"),
        (json!({"new_chat_title": "t"}), "new_chat_title"),
        (
            json!({"new_chat_photo": [{"file_id": "f", "file_unique_id": "u", "width": 1, "height": 1}]}),
            "new_chat_photo",
        ),
        (json!({"delete_chat_photo": true}), "delete_chat_photo"),
        (json!({"supergroup_chat_created": true}), "supergroup_chat_created"),
        (json!({"migrate_from_chat_id": -5}), "migrate_from_chat_id"),
        (
            json!({"pinned_message": {"chat": {"id": -9, "type": "supergroup"}, "message_id": 3, "date": 0}}),
            "pinned_message",
        ),
        (json!({"video_chat_started": {}}), "video_chat_started"),
        (json!({"video_chat_ended": {"duration": 60}}), "video_chat_ended"),
        (json!({"forum_topic_closed": {}}), "forum_topic_closed"),
        (json!({"connected_website": "example.com"}), "connected_website"),
        (json!({"reply_markup": {"inline_keyboard": []}}), "inline_keyboard"),
    ];
    for (fields, name) in cases {
        assert_eq!(passing(&all, &message(fields.clone())), [name], "{fields}");
    }
    // Flags and lists that are there but off or empty.
    let off = json!({"is_automatic_forward": false, "has_media_spoiler": false, "new_chat_photo": [], "delete_chat_photo": false});
    assert!(passing(&all, &message(off)).is_empty());
}

fn entity(kind: &str) -> Value {
    json!({"type": kind, "offset": 0, "length": 2})
}

#[test]
fn entities_are_found_in_texts_and_captions() {
    let ctx = context();
    let url = filters::entity("url");
    let check = |filter: &Filter<Message>, fields: Value| filter.check(&message(fields), &ctx);
    assert!(check(
        &url,
        json!({"text": "hi", "entities": [entity("bold"), entity("url")]})
    ));
    assert!(check(
        &url,
        json!({"caption": "hi", "caption_entities": [entity("url")]})
    ));
    assert!(!check(&url, json!({"text": "hi", "entities": [entity("bold")]})));
    assert!(!check(&url, json!({"text": "hi"})));
    assert!(check(
        &filters::entity("bold"),
        json!({"text": "hi", "entities": [entity("bold")]})
    ));
}

#[cfg(feature = "regex")]
#[test]
fn patterns_search_texts_data_queries_and_payloads() {
    use tg_botapi::dispatcher::filters::Regex;
    use tg_botapi::types::{CallbackQuery, InlineQuery, PreCheckoutQuery};

    let ctx = context();
    let greeting = filters::regex::<Message>(Regex::new(r"(?i)\bhello\b").unwrap());
    assert!(greeting.check(&message(json!({"text": "Well, HELLO there"})), &ctx));
    assert!(greeting.check(&message(json!({"caption": "hello"})), &ctx));
    assert!(!greeting.check(&message(json!({"text": "hellos"})), &ctx));
    assert!(!greeting.check(&message(json!({})), &ctx));

    let query = |data: Option<&str>| -> CallbackQuery {
        let mut value = json!({"id": "q", "from": user(5, "Ada"), "chat_instance": "c"});
        if let Some(data) = data {
            value["data"] = data.into();
        }
        serde_json::from_value(value).unwrap()
    };
    let votes = filters::regex::<CallbackQuery>(Regex::new(r"^vote:\d+$").unwrap());
    assert!(votes.check(&query(Some("vote:12")), &ctx));
    assert!(!votes.check(&query(Some("vote:x")), &ctx));
    assert!(!votes.check(&query(None), &ctx));

    let inline: InlineQuery =
        serde_json::from_value(json!({"id": "i", "from": user(5, "Ada"), "query": "gif cats", "offset": ""})).unwrap();
    assert!(filters::regex::<InlineQuery>(Regex::new(r"^gif ").unwrap()).check(&inline, &ctx));
    assert!(!filters::regex::<InlineQuery>(Regex::new(r"^cats").unwrap()).check(&inline, &ctx));

    let checkout: PreCheckoutQuery = serde_json::from_value(json!({
        "id": "p", "from": user(5, "Ada"), "currency": "XTR", "total_amount": 5, "invoice_payload": "order:7"
    }))
    .unwrap();
    assert!(filters::regex::<PreCheckoutQuery>(Regex::new(r"^order:\d+$").unwrap()).check(&checkout, &ctx));
    assert!(!filters::regex::<PreCheckoutQuery>(Regex::new(r"^cart:").unwrap()).check(&checkout, &ctx));
}

#[tokio::test(start_paused = true)]
async fn rate_limits_let_each_sender_through_so_often() {
    use std::time::Duration;
    use tg_botapi::throttle::Limit;
    use tg_botapi::types::{InlineQuery, Update};

    let ctx = context();
    let limit = filters::rate_limit::<Message>(Limit::new(2, Duration::from_secs(1)));
    let from = |id: i64| message(json!({"from": user(id, "U")}));
    let (ada, bo) = (from(5), from(6));
    assert!(limit.check(&ada, &ctx));
    assert!(limit.check(&ada, &ctx));
    assert!(!limit.check(&ada, &ctx), "a third within the second");
    assert!(limit.check(&bo, &ctx), "others have their own");
    // Those turned away aren't counted: room again a second after the
    // first two, for two.
    tokio::time::advance(Duration::from_millis(999)).await;
    assert!(!limit.check(&ada, &ctx));
    tokio::time::advance(Duration::from_millis(1)).await;
    assert!(limit.check(&ada, &ctx));
    assert!(limit.check(&ada, &ctx));
    assert!(!limit.check(&ada, &ctx));

    // Posted by a channel: its id is the sender. With no sender at all: passed.
    let mut posted = message(json!({"sender_chat": {"id": -100, "type": "channel", "title": "C"}}));
    posted.from = None;
    let once = filters::rate_limit::<Message>(Limit::new(1, Duration::from_secs(1)));
    assert!(once.check(&posted, &ctx));
    assert!(!once.check(&posted, &ctx));
    let update: Update = serde_json::from_value(json!({"update_id": 1})).unwrap();
    let updates = filters::rate_limit::<Update>(Limit::new(1, Duration::from_secs(1)));
    assert!(updates.check(&update, &ctx));
    assert!(updates.check(&update, &ctx));
    let query: InlineQuery =
        serde_json::from_value(json!({"id": "i", "from": user(5, "U"), "query": "", "offset": ""})).unwrap();
    let queries = filters::rate_limit::<InlineQuery>(Limit::new(1, Duration::from_secs(1)));
    assert!(queries.check(&query, &ctx));
    assert!(!queries.check(&query, &ctx));

    // Combined: only what the filters before it let through is counted.
    let commands = filters::command(&["go"]) & filters::rate_limit(Limit::new(1, Duration::from_secs(1)));
    let text = |text: &str| message(json!({"text": text}));
    assert!(!commands.check(&text("hello"), &ctx));
    assert!(commands.check(&text("/go"), &ctx));
    assert!(!commands.check(&text("/go"), &ctx));
}

#[tokio::test(start_paused = true)]
async fn senders_who_went_quiet_are_forgotten() {
    use std::time::Duration;
    use tg_botapi::throttle::Limit;

    let ctx = context();
    let limit = filters::rate_limit::<Message>(Limit::new(1, Duration::from_secs(1)));
    for id in 1..=1025 {
        assert!(limit.check(&message(json!({"from": user(id, "U")})), &ctx));
    }
    tokio::time::advance(Duration::from_secs(1)).await;
    // Sweeping forgets the first 1025 once their windows are empty: each
    // may come again, and so may the newer ones, at once.
    for id in 2000..=3100 {
        assert!(limit.check(&message(json!({"from": user(id, "U")})), &ctx));
    }
    assert!(limit.check(&message(json!({"from": user(1, "U")})), &ctx));
    assert!(!limit.check(&message(json!({"from": user(1, "U")})), &ctx));
}

#[test]
fn reactions_say_what_was_added_removed_and_kept() {
    use tg_botapi::types::{MessageReactionUpdated, ReactionType};
    let ctx = context();
    let emoji = |emoji: &str| json!({"type": "emoji", "emoji": emoji});
    let update = |old: Value, new: Value| -> MessageReactionUpdated {
        serde_json::from_value(json!({
            "chat": {"id": -9, "type": "supergroup", "title": "Chat"}, "message_id": 3, "user": user(5, "Ada"),
            "date": 0, "old_reaction": old, "new_reaction": new,
        }))
        .unwrap()
    };
    let custom = json!({"type": "custom_emoji", "custom_emoji_id": "77"});
    let changed = update(
        json!([emoji("👍"), emoji("🔥")]),
        json!([emoji("🔥"), emoji("❤"), custom, {"type": "paid"}]),
    );
    let change = changed.reactions();
    assert_eq!(change.emoji_added(), ["❤"]);
    assert_eq!(change.emoji_removed(), ["👍"]);
    assert_eq!(change.emoji_kept(), ["🔥"]);
    assert_eq!(change.added.len(), 3);
    assert!(matches!(change.added[2], ReactionType::Paid(_)));

    assert!(filters::reaction(&["❤"]).check(&changed, &ctx));
    assert!(filters::reaction(&["😁", "❤"]).check(&changed, &ctx));
    assert!(filters::reaction(&[]).check(&changed, &ctx));
    // Kept and taken away aren't added.
    assert!(!filters::reaction(&["🔥"]).check(&changed, &ctx));
    assert!(!filters::reaction(&["👍"]).check(&changed, &ctx));
    assert!(filters::reaction_removed(&["👍"]).check(&changed, &ctx));
    assert!(!filters::reaction_removed(&["🔥", "❤"]).check(&changed, &ctx));
    assert!(filters::reaction_removed(&[]).check(&changed, &ctx));

    // Only a custom emoji added: no emoji.
    let only_custom = update(json!([]), json!([{"type": "custom_emoji", "custom_emoji_id": "77"}]));
    assert!(!filters::reaction(&[]).check(&only_custom, &ctx));
    assert!(!filters::reaction_removed(&[]).check(&only_custom, &ctx));
    assert_eq!(only_custom.reactions().added.len(), 1);
}

#[test]
fn membership_changes_go_by_status() {
    use tg_botapi::members::MemberStatus;
    use tg_botapi::types::ChatMemberUpdated;
    let ctx = context();
    let member = |status: &str, extra: Value| -> Value {
        let mut value = json!({"status": status, "user": user(7, "Bo")});
        for (key, field) in extra.as_object().unwrap() {
            value[key] = field.clone();
        }
        value
    };
    let rights = json!({
        "can_be_edited": false, "is_anonymous": false, "can_manage_chat": true, "can_delete_messages": true,
        "can_manage_video_chats": true, "can_restrict_members": true, "can_promote_members": false,
        "can_change_info": true, "can_invite_users": true, "can_post_stories": false, "can_edit_stories": false,
        "can_delete_stories": false,
    });
    let restricted = |is_member: bool| {
        member(
            "restricted",
            json!({"is_member": is_member, "can_send_messages": false, "can_send_audios": false,
                "can_send_documents": false, "can_send_photos": false, "can_send_videos": false,
                "can_send_video_notes": false, "can_send_voice_notes": false, "can_send_polls": false,
                "can_send_other_messages": false, "can_add_web_page_previews": false, "can_change_info": false,
                "can_invite_users": false, "can_pin_messages": false, "can_manage_topics": false, "until_date": 0}),
        )
    };
    let change = |old: Value, new: Value| -> ChatMemberUpdated {
        serde_json::from_value(json!({
            "chat": {"id": -9, "type": "supergroup", "title": "Chat"}, "from": user(5, "Ada"), "date": 0,
            "old_chat_member": old, "new_chat_member": new,
        }))
        .unwrap()
    };
    let left = member("left", json!({}));
    let plain = member("member", json!({}));
    let admin = member("administrator", rights);
    let banned = member("kicked", json!({"until_date": 0}));

    let joined = change(left.clone(), plain.clone());
    assert!(filters::joined().check(&joined, &ctx));
    assert!(!filters::left().check(&joined, &ctx));
    // Restricted but a member is in; restricted and not one is out.
    assert!(filters::joined().check(&change(restricted(false), restricted(true)), &ctx));
    assert!(filters::left().check(&change(restricted(true), restricted(false)), &ctx));
    assert!(filters::left().check(&change(plain.clone(), banned.clone()), &ctx));
    assert!(!filters::joined().check(&change(banned.clone(), left.clone()), &ctx));

    let promoted = change(plain.clone(), admin.clone());
    assert!(filters::promoted().check(&promoted, &ctx));
    assert!(!filters::demoted().check(&promoted, &ctx));
    assert!(filters::demoted().check(&change(admin.clone(), restricted(true)), &ctx));
    assert!(!filters::promoted().check(&change(left.clone(), admin.clone()), &ctx));
    assert!(!filters::joined().check(&promoted, &ctx));

    let free = filters::member_change(MemberStatus::Restricted, MemberStatus::Free);
    assert!(free.check(&change(restricted(true), plain.clone()), &ctx));
    assert!(!free.check(&change(restricted(true), restricted(true)), &ctx));
    let unbanned = filters::member_change(MemberStatus::Banned, MemberStatus::Left);
    assert!(unbanned.check(&change(banned, left), &ctx));
    // A kind of member this version doesn't know is neither in nor out.
    let unknown = change(json!({"status": "someday", "user": user(7, "Bo")}), plain);
    assert!(!filters::joined().check(&unknown, &ctx));
    assert!(!MemberStatus::Out.matches(&unknown.old_chat_member));
    assert!(MemberStatus::Member.matches(&unknown.new_chat_member));
    assert!(MemberStatus::Owner
        .matches(&serde_json::from_value(member("creator", json!({"is_anonymous": false}))).unwrap()));
}

#[test]
fn hashtags_cashtags_and_mentions_go_by_their_text() {
    let ctx = context();
    // "😀 " is three UTF-16 units: entities count in those.
    let text = "😀 #News and $usd for @Some_One, #tag@chat";
    let tagged = message(json!({"text": text, "entities": [
        {"type": "hashtag", "offset": 3, "length": 5},
        {"type": "cashtag", "offset": 13, "length": 4},
        {"type": "mention", "offset": 22, "length": 9},
        {"type": "hashtag", "offset": 33, "length": 9},
    ]}));
    assert_eq!(tagged.entity_texts("hashtag"), ["#News", "#tag@chat"]);
    assert_eq!(tagged.entity_texts("mention"), ["@Some_One"]);
    assert!(tagged.entity_texts("url").is_empty());
    assert!(filters::hashtag(&["news"]).check(&tagged, &ctx));
    assert!(filters::hashtag(&["#NEWS"]).check(&tagged, &ctx));
    assert!(filters::hashtag(&["tag"]).check(&tagged, &ctx));
    assert!(!filters::hashtag(&["new", "chat"]).check(&tagged, &ctx));
    assert!(filters::cashtag(&["USD"]).check(&tagged, &ctx));
    assert!(!filters::cashtag(&["eur"]).check(&tagged, &ctx));
    assert!(filters::mention(&["some_one"]).check(&tagged, &ctx));
    assert!(filters::mention(&["@x", "@SOME_ONE"]).check(&tagged, &ctx));
    assert!(!filters::mention(&["some"]).check(&tagged, &ctx));

    // In a caption, and with an entity that runs past the end.
    let captioned =
        message(json!({"caption": "#a", "caption_entities": [{"type": "hashtag", "offset": 0, "length": 9}]}));
    assert_eq!(captioned.entity_texts("hashtag"), ["#a"]);
    assert!(filters::hashtag(&["a"]).check(&captioned, &ctx));
    // The text alone, without an entity, isn't a hashtag.
    assert!(!filters::hashtag(&["news"]).check(&message(json!({"text": "#news"})), &ctx));
}

#[test]
fn game_and_inline_presses_are_told_apart() {
    use tg_botapi::types::CallbackQuery;
    let ctx = context();
    let press = |extra: Value| -> CallbackQuery {
        let mut value = json!({"id": "q", "from": user(5, "Ada"), "chat_instance": "c"});
        for (key, field) in extra.as_object().unwrap() {
            value[key] = field.clone();
        }
        serde_json::from_value(value).unwrap()
    };
    let game = press(json!({"game_short_name": "snake", "inline_message_id": "AAA"}));
    let plain = press(json!({"data": "x"}));
    assert!(filters::game_query(&[]).check(&game, &ctx));
    assert!(filters::game_query(&["tetris", "snake"]).check(&game, &ctx));
    assert!(!filters::game_query(&["tetris"]).check(&game, &ctx));
    assert!(!filters::game_query(&[]).check(&plain, &ctx));
    assert!(filters::inline_message().check(&game, &ctx));
    assert!(!filters::inline_message().check(&plain, &ctx));
}
