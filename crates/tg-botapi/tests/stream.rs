//! Replies shown as drafts while they are written, then sent.

mod common;

use std::time::Duration;

use common::*;
use serde_json::json;
use tg_botapi::stream::{Reply, MOST};
use tg_botapi::types::MessageGenerationStopped;

fn fake() -> impl FnMut(&Request) -> (u16, serde_json::Value) {
    let mut id = 0;
    move |request| match request.api_method() {
        "sendMessageDraft" => ok(json!(true)),
        "sendMessage" => {
            id += 1;
            ok(message(id, 7, request.json()["text"].as_str().unwrap()))
        }
        other => panic!("{other}"),
    }
}

#[tokio::test]
async fn drafts_go_at_their_pace_and_the_whole_text_is_sent_at_the_end() {
    let api = FakeApi::start(fake()).await;
    let bot = api.bot();
    let mut reply = Reply::new(&bot, 7)
        .thread(3)
        .can_stop(true)
        .every(Duration::from_secs(60));
    reply.thinking().await.unwrap();
    reply.push("Once ").await.unwrap();
    // Within the pace: kept for the next draft.
    reply.push("upon ").await.unwrap();
    reply.push("a time").await.unwrap();
    assert_eq!(reply.text(), "Once upon a time");
    reply.flush().await.unwrap();
    // Nothing new: no draft.
    reply.flush().await.unwrap();
    let draft_id = reply.draft_id();
    let stopped: MessageGenerationStopped = serde_json::from_value(json!({
        "chat": {"id": 7, "type": "private"}, "draft_id": draft_id
    }))
    .unwrap();
    assert!(reply.stopped_by(&stopped));
    let messages = reply.finish().await.unwrap();
    assert_eq!(messages.len(), 1);

    let requests = api.requests();
    let sent: Vec<_> = requests
        .iter()
        .map(|request| (request.api_method().to_owned(), request.json()))
        .collect();
    assert_eq!(sent.len(), 4);
    assert_eq!(sent[0].0, "sendMessageDraft");
    assert_eq!(sent[0].1["text"], "");
    assert_eq!(sent[0].1["draft_id"], draft_id);
    assert_eq!(sent[0].1["message_thread_id"], 3);
    assert_eq!(sent[0].1["can_stop"], true);
    // The placeholder doesn't hold back the first text.
    assert_eq!(sent[1].0, "sendMessageDraft");
    assert_eq!(sent[1].1["text"], "Once ");
    assert_eq!(sent[2].1["text"], "Once upon a time");
    assert_eq!(sent[3].0, "sendMessage");
    assert_eq!(sent[3].1["text"], "Once upon a time");
    assert_eq!(sent[3].1["message_thread_id"], 3);
}

#[tokio::test]
async fn a_text_too_long_for_one_message_is_sent_in_parts_as_it_grows() {
    let api = FakeApi::start(fake()).await;
    let bot = api.bot();
    let mut reply = Reply::new(&bot, 7).every(Duration::ZERO);
    let first_draft = reply.draft_id();
    let line = format!("{}\n", "a".repeat(999));
    for _ in 0..5 {
        reply.push(&line).await.unwrap();
    }
    // 5000 units: the first four lines went as a message.
    assert_eq!(reply.sent().len(), 1);
    assert_eq!(reply.text(), line);
    assert_ne!(reply.draft_id(), first_draft);
    reply.push("end").await.unwrap();
    let messages = reply.finish().await.unwrap();
    assert_eq!(messages.len(), 2);

    let texts: Vec<_> = api
        .requests()
        .iter()
        .filter(|request| request.api_method() == "sendMessage")
        .map(|request| request.json()["text"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(texts[0], line.repeat(4).trim_end());
    assert!(texts[0].encode_utf16().count() <= MOST);
    assert_eq!(texts[1], format!("{line}end"));
    // No draft was ever longer than a message.
    for request in api.requests() {
        if request.api_method() == "sendMessageDraft" {
            assert!(request.json()["text"].as_str().unwrap().encode_utf16().count() <= MOST);
        }
    }
}

#[tokio::test]
async fn a_draft_that_is_told_to_slow_down_is_skipped() {
    let mut drafts = 0;
    let api = FakeApi::start(move |request| match request.api_method() {
        "sendMessageDraft" => {
            drafts += 1;
            if drafts == 1 {
                (
                    429,
                    json!({"ok": false, "error_code": 429, "description": "Too Many Requests: retry after 30",
                           "parameters": {"retry_after": 30}}),
                )
            } else {
                ok(json!(true))
            }
        }
        _ => ok(message(1, 7, "hi there")),
    })
    .await;
    let bot = tg_botapi::Bot::builder(TOKEN)
        .api_url(api.url())
        .flood_sleep_threshold(Duration::ZERO)
        .build();
    let mut reply = Reply::new(&bot, 7).every(Duration::ZERO);
    reply.push("hi").await.unwrap();
    // Held back for the 30 seconds asked.
    reply.push(" there").await.unwrap();
    reply.finish().await.unwrap();
    let methods: Vec<_> = api.requests().iter().map(|r| r.api_method().to_owned()).collect();
    assert_eq!(methods, ["sendMessageDraft", "sendMessage"]);
}

#[tokio::test]
async fn other_failures_are_given_back() {
    let api = FakeApi::start(|_| error(400, "Bad Request: chat not found")).await;
    let mut reply = Reply::new(&api.bot(), 7);
    let failed = reply.push("hi").await.unwrap_err();
    assert_eq!(failed.api().unwrap().code, 400);
}
