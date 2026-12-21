//! Defaults put into requests as they are sent.

use serde_json::{Map, Value};

/// Sets `mode_key` to `mode` when `text_key` is there and neither
/// `mode_key` nor `entities_key` is.
fn fill(object: &mut Map<String, Value>, text_key: &str, mode_key: &str, entities_key: &str, mode: &str) {
    if object.contains_key(text_key) && !object.contains_key(mode_key) && !object.contains_key(entities_key) {
        object.insert(mode_key.to_owned(), Value::String(mode.to_owned()));
    }
}

/// Puts a default parse mode into a request, wherever it has text whose
/// formatting isn't given otherwise: the text or caption, an album's or
/// new media's captions, a poll's question, explanation and options, and
/// a gift's text.
pub(crate) fn parse_mode(request: &mut Value, mode: &str) {
    let Some(object) = request.as_object_mut() else { return };
    fill(object, "text", "parse_mode", "entities", mode);
    fill(object, "caption", "parse_mode", "caption_entities", mode);
    // sendPoll.
    fill(object, "question", "question_parse_mode", "question_entities", mode);
    fill(
        object,
        "explanation",
        "explanation_parse_mode",
        "explanation_entities",
        mode,
    );
    if let Some(Value::Array(options)) = object.get_mut("options") {
        for option in options.iter_mut().filter_map(Value::as_object_mut) {
            fill(option, "text", "text_parse_mode", "text_entities", mode);
        }
    }
    // sendMediaGroup, editMessageMedia.
    match object.get_mut("media") {
        Some(Value::Array(media)) => {
            for item in media.iter_mut().filter_map(Value::as_object_mut) {
                fill(item, "caption", "parse_mode", "caption_entities", mode);
            }
        }
        Some(Value::Object(item)) => fill(item, "caption", "parse_mode", "caption_entities", mode),
        _ => {}
    }
}

/// The methods that format text with a `parse_mode` of the request's own
/// (or nested), and so take a default one.
pub(crate) fn takes_parse_mode(method: &str) -> bool {
    matches!(
        method,
        "sendMessage"
            | "sendMessageDraft"
            | "sendPhoto"
            | "sendAudio"
            | "sendDocument"
            | "sendVideo"
            | "sendAnimation"
            | "sendVoice"
            | "sendLivePhoto"
            | "sendPaidMedia"
            | "sendMediaGroup"
            | "sendPoll"
            | "sendWidget"
            | "sendSharedWidget"
            | "copyMessage"
            | "editMessageText"
            | "editMessageCaption"
            | "editMessageMedia"
            | "editEphemeralMessageText"
            | "editEphemeralMessageCaption"
            | "postStory"
            | "editStory"
    )
}

/// The gift methods, whose text's mode is `text_parse_mode`.
pub(crate) fn gift_parse_mode(request: &mut Value, mode: &str) {
    if let Some(object) = request.as_object_mut() {
        fill(object, "text", "text_parse_mode", "text_entities", mode);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn texts_without_formatting_of_their_own_get_the_default() {
        let mut message = json!({"chat_id": 1, "text": "<b>hi</b>"});
        parse_mode(&mut message, "HTML");
        assert_eq!(message["parse_mode"], "HTML");

        // Their own parse mode, or entities (even none), win.
        for mut request in [
            json!({"text": "a", "parse_mode": "MarkdownV2"}),
            json!({"text": "a", "entities": []}),
            json!({"caption": "a", "caption_entities": []}),
        ] {
            let before = request.clone();
            parse_mode(&mut request, "HTML");
            assert_eq!(request, before);
        }
        // No text: nothing to format.
        let mut photo = json!({"chat_id": 1, "photo": "id"});
        parse_mode(&mut photo, "HTML");
        assert_eq!(photo, json!({"chat_id": 1, "photo": "id"}));

        let mut caption = json!({"photo": "id", "caption": "c"});
        parse_mode(&mut caption, "HTML");
        assert_eq!(caption["parse_mode"], "HTML");
    }

    #[test]
    fn albums_polls_and_gifts_are_filled_in_too() {
        let mut album = json!({"media": [
            {"type": "photo", "media": "a", "caption": "one"},
            {"type": "photo", "media": "b", "caption": "two", "parse_mode": "MarkdownV2"},
            {"type": "photo", "media": "c", "caption": "three", "caption_entities": []},
            {"type": "photo", "media": "d"},
        ]});
        parse_mode(&mut album, "HTML");
        let modes: Vec<_> = album["media"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| item["parse_mode"].clone())
            .collect();
        assert_eq!(modes, [json!("HTML"), json!("MarkdownV2"), Value::Null, Value::Null]);
        let mut media = json!({"media": {"type": "video", "media": "v", "caption": "c"}});
        parse_mode(&mut media, "HTML");
        assert_eq!(media["media"]["parse_mode"], "HTML");

        let mut poll = json!({
            "question": "q", "explanation": "e", "explanation_entities": [],
            "options": [{"text": "a"}, {"text": "b", "text_entities": []}],
        });
        parse_mode(&mut poll, "HTML");
        assert_eq!(poll["question_parse_mode"], "HTML");
        assert!(poll.get("explanation_parse_mode").is_none());
        assert_eq!(poll["options"][0]["text_parse_mode"], "HTML");
        assert!(poll["options"][1].get("text_parse_mode").is_none());
        assert!(poll.get("parse_mode").is_none());

        let mut gift = json!({"gift_id": "g", "text": "t"});
        gift_parse_mode(&mut gift, "HTML");
        assert_eq!(gift["text_parse_mode"], "HTML");
        assert!(gift.get("parse_mode").is_none());
        assert!(takes_parse_mode("sendMediaGroup") && !takes_parse_mode("sendGift") && !takes_parse_mode("getMe"));
    }
}
