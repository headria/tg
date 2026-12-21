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
