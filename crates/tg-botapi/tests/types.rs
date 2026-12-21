//! How the generated types read and write the Bot API's JSON.

use serde_json::json;
use tg_botapi::types::*;

fn read<T: serde::de::DeserializeOwned>(value: serde_json::Value) -> T {
    serde_json::from_value(value).unwrap()
}

fn write<T: serde::Serialize>(value: &T) -> serde_json::Value {
    serde_json::to_value(value).unwrap()
}

#[test]
fn enums_are_told_apart_by_their_tags() {
    let user = json!({"id": 5, "is_bot": false, "first_name": "Ada"});
    let admin: ChatMember = read(json!({"status": "administrator", "user": user, "can_be_edited": true,
        "can_delete_messages": true, "custom_title": "boss"}));
    let ChatMember::Administrator(admin) = admin else {
        panic!("{admin:?}")
    };
    assert!(admin.can_be_edited && admin.can_delete_messages && !admin.can_promote_members);
    assert_eq!(admin.custom_title.as_deref(), Some("boss"));
    assert_eq!(admin.user.first_name, "Ada");

    let banned: ChatMember = read(json!({"status": "kicked", "user": user, "until_date": 0}));
    assert!(matches!(banned, ChatMember::Banned(_)));
    let owner: ChatMember = read(json!({"status": "creator", "user": user, "is_anonymous": false}));
    assert!(matches!(owner, ChatMember::Owner(_)));

    // Written back, the tag comes first and the rest as they were.
    let written = write(&owner);
    assert_eq!(written["status"], "creator");
    assert_eq!(written["user"]["first_name"], "Ada");

    let origin: MessageOrigin = read(json!({"type": "hidden_user", "date": 1, "sender_user_name": "Anon"}));
    let MessageOrigin::HiddenUser(origin) = origin else {
        panic!()
    };
    assert_eq!(origin.sender_user_name, "Anon");

    let reaction: ReactionType = read(json!({"type": "emoji", "emoji": "👍"}));
    assert_eq!(write(&reaction), json!({"type": "emoji", "emoji": "👍"}));
    let custom: ReactionType = read(json!({"type": "custom_emoji", "custom_emoji_id": "123"}));
    assert!(matches!(custom, ReactionType::CustomEmoji(_)));
}

#[test]
fn kinds_from_a_newer_bot_api_are_kept() {
    let future = json!({"type": "hologram", "beam": 3});
    let reaction: ReactionType = read(future.clone());
    assert_eq!(reaction, ReactionType::Unknown(future.clone()));
    assert_eq!(write(&reaction), future);

    // Fields that a newer Bot API adds are left out.
    let user: User = read(json!({"id": 1, "is_bot": false, "first_name": "A", "has_wings": true}));
    assert_eq!(user.first_name, "A");
}

#[test]
fn inaccessible_messages_have_a_date_of_zero() {
    let chat = json!({"id": 7, "type": "private"});
    let gone: MaybeInaccessibleMessage = read(json!({"chat": chat, "message_id": 3, "date": 0}));
    assert!(matches!(gone, MaybeInaccessibleMessage::InaccessibleMessage(_)));
    let there: MaybeInaccessibleMessage = read(json!({"chat": chat, "message_id": 3, "date": 5, "text": "hi"}));
    let MaybeInaccessibleMessage::Message(message) = &there else {
        panic!()
    };
    assert_eq!(message.text.as_deref(), Some("hi"));
    assert_eq!((there.chat().id, there.message_id()), (7, 3));
}

#[test]
fn variants_that_share_a_tag_are_told_apart_by_their_fields() {
    let cached = InlineQueryResultCachedPhoto::new("1", "AgAD");
    let fresh = InlineQueryResultPhoto::new("2", "https://example.com/a.jpg", "https://example.com/t.jpg");
    let results: Vec<InlineQueryResult> = vec![cached.clone().into(), fresh.clone().into()];
    let written = write(&results);
    assert_eq!(written[0], json!({"type": "photo", "id": "1", "photo_file_id": "AgAD"}));
    assert_eq!(written[1]["type"], "photo");
    assert_eq!(written[1]["photo_url"], "https://example.com/a.jpg");
    let back: Vec<InlineQueryResult> = read(written);
    assert_eq!(back, results);

    let venue: InputMessageContent =
        read(json!({"latitude": 1.5, "longitude": 2.5, "title": "Cafe", "address": "Main St"}));
    assert!(matches!(venue, InputMessageContent::Venue(_)));
    let location: InputMessageContent = read(json!({"latitude": 1.5, "longitude": 2.5}));
    assert!(matches!(location, InputMessageContent::Location(_)));
    let text: InputMessageContent = InputTextMessageContent::new("hello").parse_mode("HTML").into();
    assert_eq!(write(&text), json!({"message_text": "hello", "parse_mode": "HTML"}));
}

#[test]
fn rich_text_is_a_string_a_list_or_a_kind() {
    let text: RichText = read(
        json!(["plain ", {"type": "bold", "text": "loud"}, {"type": "url", "text": "here", "url": "https://x.org"}]),
    );
    let RichText::Concat(pieces) = &text else {
        panic!("{text:?}")
    };
    assert_eq!(pieces[0], RichText::Text("plain ".into()));
    let RichText::Bold(bold) = &pieces[1] else { panic!() };
    assert_eq!(*bold.text, RichText::Text("loud".into()));
    assert!(matches!(&pieces[2], RichText::Url(url) if url.url == "https://x.org"));
    assert_eq!(read::<RichText>(write(&text)), text);
}

#[test]
fn flags_and_lists_default_to_false_and_empty() {
    let message: Message = read(json!({"message_id": 1, "date": 0, "chat": {"id": 1, "type": "group", "title": "G"}}));
    assert!(message.photo.is_empty() && message.entities.is_empty());
    assert!(!message.has_protected_content && !message.is_topic_message);
    assert!(message.reply_to_message.is_none() && message.text.is_none());
    // Nothing that wasn't there is written.
    assert_eq!(
        write(&message),
        json!({"message_id": 1, "date": 0, "chat": {"id": 1, "type": "group", "title": "G"}})
    );
    assert_eq!(message.chat.kind, "group");

    let keyboard = ReplyKeyboardMarkup::new(vec![vec![KeyboardButton::new("Yes"), KeyboardButton::new("No")]])
        .resize_keyboard(true)
        .one_time_keyboard(true);
    assert_eq!(
        write(&keyboard),
        json!({"keyboard": [[{"text": "Yes"}, {"text": "No"}]], "resize_keyboard": true, "one_time_keyboard": true})
    );
    assert_eq!(
        write(&ForceReply::new().input_field_placeholder("Name?")),
        json!({"force_reply": true, "input_field_placeholder": "Name?"})
    );
}

#[test]
fn replies_nest_and_big_types_stay_small() {
    let message: Message = read(json!({
        "message_id": 2, "date": 0, "chat": {"id": 1, "type": "private"}, "text": "answer",
        "reply_to_message": {"message_id": 1, "date": 0, "chat": {"id": 1, "type": "private"}, "text": "question",
            "entities": [{"type": "bold", "offset": 0, "length": 8}]},
    }));
    let replied = message.reply_to_message.as_deref().unwrap();
    assert_eq!(replied.text.as_deref(), Some("question"));
    assert_eq!(replied.entities[0].kind, "bold");
    // Built on the stack and moved around freely.
    assert!(
        std::mem::size_of::<Message>() < 8 * 1024,
        "{}",
        std::mem::size_of::<Message>()
    );
    assert!(
        std::mem::size_of::<Update>() < 1024,
        "{}",
        std::mem::size_of::<Update>()
    );
}

#[test]
fn chat_ids_take_numbers_and_usernames() {
    assert_eq!(tg_botapi::ChatId::from(-100123i64), tg_botapi::ChatId::Id(-100123));
    assert_eq!(
        tg_botapi::ChatId::from("@news"),
        tg_botapi::ChatId::Username("@news".into())
    );
    assert_eq!(
        tg_botapi::ChatId::from("news"),
        tg_botapi::ChatId::Username("@news".into())
    );
    assert_eq!(write(&tg_botapi::ChatId::from(5)), json!(5));
    assert_eq!(tg_botapi::methods::VERSION, "Bot API 10.5");
}

#[test]
fn updates_say_their_chat_and_sender() {
    let user = |id: i64| json!({"id": id, "is_bot": false, "first_name": "U"});
    let chat = |id: i64| json!({"id": id, "type": "supergroup", "title": "C"});
    let message = json!({"message_id": 1, "date": 0, "chat": chat(-1), "from": user(1)});
    let member = json!({"chat": chat(-2), "from": user(2), "date": 0,
        "old_chat_member": {"status": "left", "user": user(2)}, "new_chat_member": {"status": "member", "user": user(2)}});
    let boost =
        json!({"boost_id": "b", "add_date": 0, "expiration_date": 0, "source": {"source": "premium", "user": user(9)}});
    let cases = [
        ("message", message.clone(), Some(-1), Some(1)),
        ("edited_message", message.clone(), Some(-1), Some(1)),
        ("channel_post", message.clone(), Some(-1), Some(1)),
        ("edited_channel_post", message.clone(), Some(-1), Some(1)),
        ("business_message", message.clone(), Some(-1), Some(1)),
        ("edited_business_message", message.clone(), Some(-1), Some(1)),
        ("guest_message", message.clone(), Some(-1), Some(1)),
        (
            "callback_query",
            json!({"id": "q", "from": user(3), "chat_instance": "c", "message": message}),
            Some(-1),
            Some(3),
        ),
        (
            "inline_query",
            json!({"id": "i", "from": user(4), "query": "", "offset": ""}),
            None,
            Some(4),
        ),
        (
            "chosen_inline_result",
            json!({"result_id": "r", "from": user(5), "query": ""}),
            None,
            Some(5),
        ),
        (
            "shipping_query",
            json!({"id": "s", "from": user(6), "invoice_payload": "p",
            "shipping_address": {"country_code": "NL", "state": "", "city": "A", "street_line1": "s", "street_line2": "", "post_code": "1"}}),
            None,
            Some(6),
        ),
        (
            "pre_checkout_query",
            json!({"id": "p", "from": user(7), "currency": "XTR", "total_amount": 1, "invoice_payload": "p"}),
            None,
            Some(7),
        ),
        ("my_chat_member", member.clone(), Some(-2), Some(2)),
        ("chat_member", member, Some(-2), Some(2)),
        (
            "chat_join_request",
            json!({"chat": chat(-3), "from": user(8), "user_chat_id": 8, "date": 0}),
            Some(-3),
            Some(8),
        ),
        (
            "message_reaction",
            json!({"chat": chat(-4), "message_id": 1, "user": user(10), "date": 0, "old_reaction": [], "new_reaction": []}),
            Some(-4),
            Some(10),
        ),
        (
            "message_reaction_count",
            json!({"chat": chat(-5), "message_id": 1, "date": 0, "reactions": []}),
            Some(-5),
            None,
        ),
        ("chat_boost", json!({"chat": chat(-6), "boost": boost}), Some(-6), None),
        (
            "removed_chat_boost",
            json!({"chat": chat(-7), "boost_id": "b", "remove_date": 0, "source": {"source": "premium", "user": user(9)}}),
            Some(-7),
            None,
        ),
        (
            "deleted_business_messages",
            json!({"business_connection_id": "b", "chat": chat(-8), "message_ids": [1]}),
            Some(-8),
            None,
        ),
        (
            "stopped_message_generation",
            json!({"chat": chat(-9), "draft_id": 1}),
            Some(-9),
            None,
        ),
        (
            "poll_answer",
            json!({"poll_id": "p", "user": user(11), "option_ids": [], "option_persistent_ids": []}),
            None,
            Some(11),
        ),
        (
            "poll_answer",
            json!({"poll_id": "p", "voter_chat": chat(-10), "option_ids": [], "option_persistent_ids": []}),
            Some(-10),
            None,
        ),
        (
            "business_connection",
            json!({"id": "b", "user": user(12), "user_chat_id": 12, "date": 0, "is_enabled": true}),
            None,
            Some(12),
        ),
        (
            "purchased_paid_media",
            json!({"from": user(13), "paid_media_payload": "p"}),
            None,
            Some(13),
        ),
        (
            "managed_bot",
            json!({"user": user(14), "bot": user(15)}),
            None,
            Some(14),
        ),
        (
            "subscription",
            json!({"user": user(16), "invoice_payload": "p", "state": "active"}),
            None,
            Some(16),
        ),
        (
            "poll",
            json!({"id": "p", "question": "q", "options": [], "total_voter_count": 0, "is_closed": false,
            "is_anonymous": true, "type": "regular", "allows_multiple_answers": false}),
            None,
            None,
        ),
    ];
    for (kind, value, chat, from) in cases {
        let update: Update = read(json!({"update_id": 1, kind: value}));
        assert_eq!(update.chat().map(|chat| chat.id), chat, "{kind}");
        assert_eq!(update.from().map(|user| user.id), from, "{kind}");
    }
}
