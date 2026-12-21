//! Methods on the Bot API's objects: the requests they make, against the
//! fake Bot API server.

mod common;

use common::*;
use serde_json::{json, Value};
use tg_botapi::types::{
    CallbackQuery, ChatJoinRequest, InlineKeyboardButton, InlineKeyboardMarkup, InlineQuery, Message, PreCheckoutQuery,
    ShippingOption, ShippingQuery,
};

const CHAT: i64 = -100_500;

/// Answers each method with what it returns, more or less.
async fn api() -> FakeApi {
    FakeApi::start(|request| match request.api_method() {
        "sendMessage" | "editMessageText" | "editMessageCaption" | "editMessageReplyMarkup" | "forwardMessage" => {
            ok(message(77, CHAT, "sent"))
        }
        "copyMessage" => ok(json!({"message_id": 78})),
        _ => ok(json!(true)),
    })
    .await
}

fn parse<T: serde::de::DeserializeOwned>(value: Value) -> T {
    serde_json::from_value(value).unwrap()
}

fn plain() -> Message {
    parse(message(5, CHAT, "hi"))
}

/// A message in a forum topic, from a business account.
fn in_topic() -> Message {
    let mut value = message(6, CHAT, "hi");
    value["message_thread_id"] = json!(3);
    value["is_topic_message"] = json!(true);
    value["business_connection_id"] = json!("biz");
    parse(value)
}

fn last(api: &FakeApi) -> (String, Value) {
    let request = api.last();
    (request.api_method().to_owned(), request.json())
}

#[tokio::test]
async fn a_message_answers_and_changes_itself() {
    let api = api().await;
    let bot = api.bot();
    let message = plain();

    message.answer(&bot, "hello").await.unwrap();
    assert_eq!(
        last(&api),
        ("sendMessage".into(), json!({"chat_id": CHAT, "text": "hello"}))
    );
    message
        .reply_text(&bot, "yes")
        .disable_notification(true)
        .await
        .unwrap();
    assert_eq!(
        last(&api).1,
        json!({"chat_id": CHAT, "text": "yes", "disable_notification": true, "reply_parameters": {"message_id": 5}})
    );

    message.edit_text(&bot, "changed").await.unwrap();
    assert_eq!(
        last(&api),
        (
            "editMessageText".into(),
            json!({"chat_id": CHAT, "message_id": 5, "text": "changed"})
        )
    );
    message.edit_caption(&bot, "a cat").await.unwrap();
    assert_eq!(
        last(&api),
        (
            "editMessageCaption".into(),
            json!({"chat_id": CHAT, "message_id": 5, "caption": "a cat"})
        )
    );
    let buttons = InlineKeyboardMarkup::new(vec![vec![InlineKeyboardButton::new("Go").callback_data("go")]]);
    message.edit_reply_markup(&bot, Some(buttons)).await.unwrap();
    assert_eq!(
        last(&api).1,
        json!({"chat_id": CHAT, "message_id": 5, "reply_markup": {"inline_keyboard": [[{"text": "Go", "callback_data": "go"}]]}})
    );
    message.edit_reply_markup(&bot, None).await.unwrap();
    assert_eq!(last(&api).1, json!({"chat_id": CHAT, "message_id": 5}));

    message.delete(&bot).await.unwrap();
    assert_eq!(
        last(&api),
        ("deleteMessage".into(), json!({"chat_id": CHAT, "message_id": 5}))
    );
    message.forward_to(&bot, 9).await.unwrap();
    assert_eq!(
        last(&api),
        (
            "forwardMessage".into(),
            json!({"chat_id": 9, "from_chat_id": CHAT, "message_id": 5})
        )
    );
    message.copy_to(&bot, 9).await.unwrap();
    assert_eq!(
        last(&api),
        (
            "copyMessage".into(),
            json!({"chat_id": 9, "from_chat_id": CHAT, "message_id": 5})
        )
    );
    message.pin(&bot).await.unwrap();
    assert_eq!(
        last(&api),
        ("pinChatMessage".into(), json!({"chat_id": CHAT, "message_id": 5}))
    );
    message.unpin(&bot).await.unwrap();
    assert_eq!(
        last(&api),
        ("unpinChatMessage".into(), json!({"chat_id": CHAT, "message_id": 5}))
    );
    message.react(&bot, "👍").await.unwrap();
    assert_eq!(
        last(&api),
        (
            "setMessageReaction".into(),
            json!({"chat_id": CHAT, "message_id": 5, "reaction": [{"type": "emoji", "emoji": "👍"}]})
        )
    );
    message.react(&bot, "").await.unwrap();
    assert_eq!(last(&api).1, json!({"chat_id": CHAT, "message_id": 5, "reaction": []}));
}

#[tokio::test]
async fn a_topic_and_a_business_account_are_kept() {
    let api = api().await;
    let bot = api.bot();
    let message = in_topic();

    message.reply_text(&bot, "yes").await.unwrap();
    assert_eq!(
        last(&api).1,
        json!({"business_connection_id": "biz", "chat_id": CHAT, "message_thread_id": 3, "text": "yes", "reply_parameters": {"message_id": 6}})
    );
    message.edit_text(&bot, "changed").await.unwrap();
    assert_eq!(last(&api).1["business_connection_id"], "biz");
    message.edit_caption(&bot, "c").await.unwrap();
    assert_eq!(last(&api).1["business_connection_id"], "biz");
    message.edit_reply_markup(&bot, None).await.unwrap();
    assert_eq!(last(&api).1["business_connection_id"], "biz");
    message.pin(&bot).await.unwrap();
    assert_eq!(last(&api).1["business_connection_id"], "biz");
    message.unpin(&bot).await.unwrap();
    assert_eq!(last(&api).1["business_connection_id"], "biz");

    // A reply in a group that isn't a forum names no thread.
    let mut value = message_value(7);
    value["message_thread_id"] = json!(4);
    parse::<Message>(value).answer(&bot, "hi").await.unwrap();
    assert_eq!(last(&api).1, json!({"chat_id": CHAT, "text": "hi"}));
    // A channel's direct messages topic is answered in it.
    let mut value = message_value(8);
    value["direct_messages_topic"] = json!({"topic_id": 12});
    parse::<Message>(value).answer(&bot, "hi").await.unwrap();
    assert_eq!(
        last(&api).1,
        json!({"chat_id": CHAT, "text": "hi", "direct_messages_topic_id": 12})
    );
}

fn message_value(id: i64) -> Value {
    message(id, CHAT, "hi")
}

fn press(message: Option<Value>, inline: Option<&str>) -> CallbackQuery {
    let mut value = json!({"id": "q1", "from": user(5, "Ada"), "chat_instance": "c", "data": "go"});
    if let Some(message) = message {
        value["message"] = message;
    }
    if let Some(inline) = inline {
        value["inline_message_id"] = json!(inline);
    }
    parse(value)
}

#[tokio::test]
async fn a_button_press_answers_and_edits_its_message() {
    let api = api().await;
    let bot = api.bot();
    let mut business = message_value(9);
    business["business_connection_id"] = json!("biz");
    let pressed = press(Some(business), None);

    pressed.answer(&bot).await.unwrap();
    assert_eq!(
        last(&api),
        ("answerCallbackQuery".into(), json!({"callback_query_id": "q1"}))
    );
    pressed.answer_text(&bot, "Done").show_alert(true).await.unwrap();
    assert_eq!(
        last(&api).1,
        json!({"callback_query_id": "q1", "text": "Done", "show_alert": true})
    );
    pressed.edit_text(&bot, "pressed").await.unwrap();
    assert_eq!(
        last(&api),
        (
            "editMessageText".into(),
            json!({"business_connection_id": "biz", "chat_id": CHAT, "message_id": 9, "text": "pressed"})
        )
    );
    pressed.edit_reply_markup(&bot, None).await.unwrap();
    assert_eq!(
        last(&api),
        (
            "editMessageReplyMarkup".into(),
            json!({"business_connection_id": "biz", "chat_id": CHAT, "message_id": 9})
        )
    );

    // Sent inline: by its id.
    let inline = press(None, Some("inl"));
    inline.edit_text(&bot, "pressed").await.unwrap();
    assert_eq!(last(&api).1, json!({"inline_message_id": "inl", "text": "pressed"}));
    let buttons = InlineKeyboardMarkup::new(vec![vec![InlineKeyboardButton::new("Again").callback_data("a")]]);
    inline.edit_reply_markup(&bot, Some(buttons)).await.unwrap();
    assert_eq!(
        last(&api).1,
        json!({"inline_message_id": "inl", "reply_markup": {"inline_keyboard": [[{"text": "Again", "callback_data": "a"}]]}})
    );
    // A message the bot can no longer read is still named.
    let old = press(
        Some(json!({"chat": {"id": CHAT, "type": "supergroup", "title": "Club"}, "message_id": 10, "date": 0})),
        None,
    );
    old.edit_text(&bot, "pressed").await.unwrap();
    assert_eq!(
        last(&api).1,
        json!({"chat_id": CHAT, "message_id": 10, "text": "pressed"})
    );
    old.edit_reply_markup(&bot, None).await.unwrap();
    assert_eq!(last(&api).1, json!({"chat_id": CHAT, "message_id": 10}));
    // Neither: the Bot API is left to say what's missing.
    press(None, None).edit_text(&bot, "x").await.unwrap();
    assert_eq!(last(&api).1, json!({"text": "x"}));
    press(None, None).edit_reply_markup(&bot, None).await.unwrap();
    assert_eq!(last(&api).1, json!({}));
}

#[tokio::test]
async fn queries_and_join_requests_answer_themselves() {
    let api = api().await;
    let bot = api.bot();

    let inline: InlineQuery = parse(json!({"id": "i1", "from": user(5, "Ada"), "query": "cats", "offset": ""}));
    inline.answer(&bot, Vec::new()).cache_time(5).await.unwrap();
    assert_eq!(
        last(&api),
        (
            "answerInlineQuery".into(),
            json!({"inline_query_id": "i1", "results": [], "cache_time": 5})
        )
    );

    let checkout: PreCheckoutQuery = parse(json!({
        "id": "p1", "from": user(5, "Ada"), "currency": "XTR", "total_amount": 5, "invoice_payload": "x"
    }));
    checkout.accept(&bot).await.unwrap();
    assert_eq!(
        last(&api),
        (
            "answerPreCheckoutQuery".into(),
            json!({"pre_checkout_query_id": "p1", "ok": true})
        )
    );
    checkout.reject(&bot, "Sold out").await.unwrap();
    assert_eq!(
        last(&api).1,
        json!({"pre_checkout_query_id": "p1", "ok": false, "error_message": "Sold out"})
    );

    let shipping: ShippingQuery = parse(json!({
        "id": "s1", "from": user(5, "Ada"), "invoice_payload": "x",
        "shipping_address": {"country_code": "NL", "state": "", "city": "A", "street_line1": "B", "street_line2": "", "post_code": "1"}
    }));
    let option = ShippingOption::new("post", "Post", Vec::new());
    shipping.accept(&bot, vec![option]).await.unwrap();
    assert_eq!(
        last(&api),
        (
            "answerShippingQuery".into(),
            json!({"shipping_query_id": "s1", "ok": true, "shipping_options": [{"id": "post", "title": "Post", "prices": []}]})
        )
    );
    shipping.reject(&bot, "Not there").await.unwrap();
    assert_eq!(
        last(&api).1,
        json!({"shipping_query_id": "s1", "ok": false, "error_message": "Not there"})
    );

    let request: ChatJoinRequest = parse(json!({
        "chat": {"id": CHAT, "type": "supergroup", "title": "Club"}, "from": user(5, "Ada"), "user_chat_id": 5, "date": 0
    }));
    request.approve(&bot).await.unwrap();
    assert_eq!(
        last(&api),
        ("approveChatJoinRequest".into(), json!({"chat_id": CHAT, "user_id": 5}))
    );
    request.decline(&bot).await.unwrap();
    assert_eq!(
        last(&api),
        ("declineChatJoinRequest".into(), json!({"chat_id": CHAT, "user_id": 5}))
    );
}

#[tokio::test]
async fn a_message_downloads_its_file() {
    let api = FakeApi::start(|request| {
        if request.path.starts_with("/file/") {
            (200, json!("bytes"))
        } else {
            let id = request.json()["file_id"].as_str().unwrap().to_owned();
            ok(json!({"file_id": id, "file_unique_id": "u", "file_path": format!("photos/{id}.jpg")}))
        }
    })
    .await;
    let bot = api.bot();
    let size = |id: &str, side: i64| json!({"file_id": id, "file_unique_id": id, "width": side, "height": side});
    let mut value = message_value(3);
    value["photo"] = json!([size("small", 90), size("large", 800), size("middle", 320)]);
    let photo: Message = parse(value);
    assert_eq!(photo.file_id(), Some("large"));
    assert_eq!(&photo.download(&bot).await.unwrap()[..], b"\"bytes\"");
    assert_eq!(api.requests()[0].json(), json!({"file_id": "large"}));
    let to = std::env::temp_dir().join(format!("tg-botapi-photo-{}.jpg", std::process::id()));
    assert_eq!(photo.download_to(&bot, &to).await.unwrap(), 7);
    assert_eq!(std::fs::read(&to).unwrap(), b"\"bytes\"");
    std::fs::remove_file(&to).unwrap();

    let file = |kind: &str, extra: Value| -> Message {
        let mut value = message_value(4);
        let mut media = json!({"file_id": kind, "file_unique_id": "u"});
        for (key, field) in extra.as_object().unwrap() {
            media[key] = field.clone();
        }
        value[kind] = media;
        parse(value)
    };
    let side = json!({"width": 1, "height": 1, "duration": 1});
    assert_eq!(file("animation", side.clone()).file_id(), Some("animation"));
    assert_eq!(file("audio", json!({"duration": 1})).file_id(), Some("audio"));
    assert_eq!(file("document", json!({})).file_id(), Some("document"));
    assert_eq!(file("video", side.clone()).file_id(), Some("video"));
    assert_eq!(
        file("video_note", json!({"length": 1, "duration": 1})).file_id(),
        Some("video_note")
    );
    assert_eq!(file("voice", json!({"duration": 1})).file_id(), Some("voice"));
    let sticker = json!({"type": "regular", "width": 1, "height": 1, "is_animated": false, "is_video": false});
    assert_eq!(file("sticker", sticker).file_id(), Some("sticker"));

    let text = plain();
    assert_eq!(text.file_id(), None);
    assert!(text.download(&bot).await.is_err());
    assert!(text.download_to(&bot, &to).await.is_err());
    assert!(!to.exists());
    assert_eq!(api.requests().len(), 4);
}
