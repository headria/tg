//! Stateless questions: answers known by the link in the question.

mod common;

use std::sync::Arc;

use common::*;
use serde_json::{json, Value};
use tg_botapi::dispatcher::Context;
use tg_botapi::question::Question;
use tg_botapi::types::Message;

/// An answer to a message with these entities, in its text or caption.
fn answer(asked: Value) -> Message {
    let mut asked_message = message(10, 7, "Which city?");
    for (key, value) in asked.as_object().unwrap() {
        asked_message[key] = value.clone();
    }
    let mut answer = message(11, 7, "Paris");
    answer["reply_to_message"] = asked_message;
    serde_json::from_value(answer).unwrap()
}

#[tokio::test]
async fn a_question_is_asked_with_its_link_and_known_in_the_answer() {
    let api = FakeApi::start(|_| ok(message(10, 7, "Which city?"))).await;
    let bot = api.bot();
    let city = Question::new("city");
    assert_eq!(city.id(), "city");
    city.ask(&bot, 7, "Which city?", "trip 7#a").await.unwrap();
    let sent = api.last().json();
    assert_eq!(api.last().api_method(), "sendMessage");
    assert_eq!(sent["text"], "Which city?\u{2060}");
    assert_eq!(sent["reply_markup"], json!({"force_reply": true}));
    let entities = sent["entities"].clone();
    assert_eq!(
        entities,
        json!([{"type": "text_link", "offset": 11, "length": 1, "url": "http://t.me/#city#trip%207%23a"}])
    );

    // The reply comes with the question it answers, and its link.
    let reply = answer(json!({"entities": entities}));
    assert_eq!(city.state_of(&reply).as_deref(), Some("trip 7#a"));
    let me = serde_json::from_value(json!({"id": 42, "is_bot": true, "first_name": "Bot", "username": "bot"})).unwrap();
    let ctx = Context {
        bot: bot.clone(),
        me: Arc::new(me),
    };
    assert!(city.filter().check(&reply, &ctx));
    // A question asked with a photo, in its caption.
    let captioned = answer(json!({"caption": "Which?", "caption_entities": entities}));
    assert_eq!(city.state_of(&captioned).as_deref(), Some("trip 7#a"));

    // Another question's answer, a link of another kind, and no reply.
    assert_eq!(Question::new("cit").state_of(&reply), None);
    assert_eq!(Question::new("city2").state_of(&reply), None);
    let other_link = answer(json!({"entities": [
        {"type": "text_link", "offset": 0, "length": 1, "url": "https://t.me/#city#x"},
        {"type": "url", "offset": 0, "length": 1, "url": "http://t.me/#city#x"},
    ]}));
    assert_eq!(city.state_of(&other_link), None);
    let plain: Message = serde_json::from_value(message(12, 7, "Paris")).unwrap();
    assert_eq!(city.state_of(&plain), None);
    assert!(!city.filter().check(&plain, &ctx));

    // Formatted questions keep their formatting before the link.
    let text = city.text(tg_botapi::fmt::bold("Where?"), "");
    assert_eq!(text.text(), "Where?\u{2060}");
    assert_eq!(text.entities().len(), 2);
    assert_eq!(
        city.state_of(&answer(
            json!({"entities": serde_json::to_value(text.entities()).unwrap()})
        ))
        .as_deref(),
        Some("")
    );
}

#[test]
#[should_panic(expected = "no #")]
fn a_name_with_a_hash_is_refused() {
    Question::new("a#b");
}
