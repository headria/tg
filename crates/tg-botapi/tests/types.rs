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
