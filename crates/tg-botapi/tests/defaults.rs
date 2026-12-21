//! A default parse mode, and requests sent again after server errors.

mod common;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use common::*;
use serde_json::json;
use tg_botapi::{Bot, Error, ParseMode};

#[tokio::test]
async fn texts_get_the_default_parse_mode_unless_they_have_their_own() {
    let api = FakeApi::start(|request| match request.api_method() {
        "sendMessage" => ok(message(1, 5, "hi")),
        _ => ok(json!(true)),
    })
    .await;
    let bot = Bot::builder(TOKEN)
        .api_url(api.url())
        .parse_mode(ParseMode::Html)
        .build();
    bot.send_message(5, "<b>hi</b>").await.unwrap();
    assert_eq!(api.last().json()["parse_mode"], "HTML");
    bot.send_message(5, "*hi*")
        .parse_mode(ParseMode::MarkdownV2)
        .await
        .unwrap();
    assert_eq!(api.last().json()["parse_mode"], "MarkdownV2");
    bot.send_message(5, "<as is>").entities(Vec::new()).await.unwrap();
    assert!(api.last().json().get("parse_mode").is_none());
    bot.send_gift("gift").user_id(5).text("<i>for you</i>").await.unwrap();
    let gift = api.last().json();
    assert_eq!(gift["text_parse_mode"], "HTML");
    assert!(gift.get("parse_mode").is_none());
    // Methods without formatted text are left alone.
    bot.send_chat_action(5, "typing").await.unwrap();
    assert!(api.last().json().get("parse_mode").is_none());
    bot.set_chat_description(-100).description("<b>").await.unwrap();
    assert!(api.last().json().get("parse_mode").is_none());

    // No default: none sent.
    api.bot().send_message(5, "<b>hi</b>").await.unwrap();
    assert!(api.last().json().get("parse_mode").is_none());
}

#[tokio::test]
async fn server_errors_are_tried_again_and_others_are_not() {
    let calls = Arc::new(AtomicUsize::new(0));
    let counted = calls.clone();
    let api = FakeApi::start(move |request| {
        let call = counted.fetch_add(1, Ordering::SeqCst);
        match request.api_method() {
            // Fails twice, then works.
            "getMe" if call % 3 < 2 => error(502, "Bad Gateway"),
            "getMe" => ok(json!({"id": 42, "is_bot": true, "first_name": "Bot"})),
            _ => error(400, "Bad Request: chat not found"),
        }
    })
    .await;
    let retrying = Bot::builder(TOKEN)
        .api_url(api.url())
        .retry_server_errors(2, Duration::from_millis(20))
        .build();
    let start = Instant::now();
    assert_eq!(retrying.get_me().await.unwrap().id, 42);
    assert_eq!(calls.load(Ordering::SeqCst), 3);
    // Waited 20 ms, then 40.
    assert!(start.elapsed() >= Duration::from_millis(60), "{:?}", start.elapsed());

    // Out of tries: the error.
    let once = Bot::builder(TOKEN)
        .api_url(api.url())
        .retry_server_errors(1, Duration::from_millis(1))
        .build();
    let error = once.get_me().await.unwrap_err();
    assert_eq!(error.api().unwrap().code, 502);
    assert_eq!(calls.load(Ordering::SeqCst), 5);

    // Not set: none.
    calls.store(0, Ordering::SeqCst);
    assert_eq!(api.bot().get_me().await.unwrap_err().api().unwrap().code, 502);
    assert_eq!(calls.load(Ordering::SeqCst), 1);

    // Client errors aren't tried again.
    calls.store(0, Ordering::SeqCst);
    let error = retrying.send_message(5, "hi").await.unwrap_err();
    assert_eq!(error.api().unwrap().code, 400);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn a_server_that_cannot_be_reached_is_tried_again() {
    // A port that nothing listens on: bound but never listening, held so
    // that no other test's server takes it.
    let held = tokio::net::TcpSocket::new_v4().unwrap();
    held.bind("127.0.0.1:0".parse().unwrap()).unwrap();
    let address = held.local_addr().unwrap();
    let url = format!("http://{address}");
    let start = Instant::now();
    let bot = Bot::builder(TOKEN)
        .api_url(&url)
        .retry_server_errors(2, Duration::from_millis(30))
        .build();
    assert!(matches!(bot.get_me().await, Err(Error::Http(_))));
    assert!(start.elapsed() >= Duration::from_millis(90), "{:?}", start.elapsed());
    let start = Instant::now();
    assert!(matches!(
        Bot::builder(TOKEN).api_url(url).build().get_me().await,
        Err(Error::Http(_))
    ));
    assert!(start.elapsed() < Duration::from_millis(90));
}
