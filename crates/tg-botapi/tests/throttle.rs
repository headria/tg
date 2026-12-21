//! A throttled bot waits before sending past its limits, and only then.

mod common;

use std::time::{Duration, Instant};

use common::*;
use serde_json::json;
use tg_botapi::throttle::{Limit, Throttle};
use tg_botapi::Bot;

#[tokio::test]
async fn sends_wait_for_room_and_other_requests_do_not() {
    let api = FakeApi::start(|request| match request.api_method() {
        "sendMessage" | "editMessageText" => {
            let chat = request.json()["chat_id"].as_i64().unwrap();
            ok(message(1, chat, "hi"))
        }
        "sendChatAction" => ok(json!(true)),
        other => panic!("{other}"),
    })
    .await;
    let throttle = Throttle::new().private(Limit::new(1, Duration::from_millis(200)));
    let bot = Bot::builder(TOKEN).api_url(api.url()).throttle(throttle).build();

    let start = Instant::now();
    bot.send_message(5, "one").await.unwrap();
    // Not counted: at once, however many.
    for _ in 0..3 {
        bot.send_chat_action(5, "typing").await.unwrap();
        bot.edit_message_text("edited").chat_id(5).message_id(1).await.unwrap();
    }
    // Another chat: at once.
    bot.send_message(6, "other").await.unwrap();
    assert!(start.elapsed() < Duration::from_millis(150), "{:?}", start.elapsed());
    // The same chat: after its window.
    bot.send_message(5, "two").await.unwrap();
    bot.send_message(5, "three").await.unwrap();
    let elapsed = start.elapsed();
    assert!(elapsed >= Duration::from_millis(400), "{elapsed:?}");
    assert!(elapsed < Duration::from_millis(1000), "{elapsed:?}");

    // Without a throttle, nothing waits.
    let bot = api.bot();
    let start = Instant::now();
    for _ in 0..3 {
        bot.send_message(5, "quick").await.unwrap();
    }
    assert!(start.elapsed() < Duration::from_millis(150));
}
