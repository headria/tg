//! Requests and answers, against a fake Bot API server.

mod common;

use std::time::{Duration, Instant};

use common::*;
use serde_json::json;
use tg_botapi::types::{
    InlineKeyboardButton, InlineKeyboardMarkup, InputMedia, InputMediaPhoto, InputMediaVideo, ReplyKeyboardRemove,
};
use tg_botapi::{Bot, Error, InputFile, MessageOrTrue, ParseMode};

#[tokio::test]
async fn messages_go_as_json_and_come_back_typed() {
    let api = FakeApi::start(|request| match request.api_method() {
        "sendMessage" => ok(message(10, 7, "<b>Hi</b>")),
        "getMe" => ok(
            json!({"id": 42, "is_bot": true, "first_name": "Bot", "username": "test_bot",
            "can_join_groups": true, "supports_inline_queries": true}),
        ),
        other => panic!("{other}"),
    })
    .await;
    let bot = api.bot();
    let me = bot.get_me().await.unwrap();
    assert_eq!((me.id, me.username.as_deref()), (42, Some("test_bot")));
    assert!(me.is_bot && me.can_join_groups && me.supports_inline_queries && !me.can_read_all_group_messages);
    assert_eq!(api.last().path, format!("/bot{TOKEN}/getMe"));

    let button = InlineKeyboardButton::new("Press").callback_data("pressed");
    let sent = bot
        .send_message(7, "<b>Hi</b>")
        .parse_mode(ParseMode::Html)
        .disable_notification(true)
        .reply_markup(InlineKeyboardMarkup::new(vec![vec![button]]))
        .await
        .unwrap();
    assert_eq!((sent.message_id, sent.chat.id), (10, 7));
    assert_eq!(sent.text.as_deref(), Some("<b>Hi</b>"));
    assert_eq!(sent.from.as_ref().unwrap().username.as_deref(), Some("test_bot"));

    let request = api.last();
    assert_eq!(request.method, "POST");
    assert_eq!(
        request.json(),
        json!({
            "chat_id": 7,
            "text": "<b>Hi</b>",
            "parse_mode": "HTML",
            "disable_notification": true,
            "reply_markup": {"inline_keyboard": [[{"text": "Press", "callback_data": "pressed"}]]},
        })
    );

    bot.send_message("@channel", "x")
        .reply_markup(ReplyKeyboardRemove::new())
        .await
        .unwrap();
    assert_eq!(
        api.last().json(),
        json!({"chat_id": "@channel", "text": "x", "reply_markup": {"remove_keyboard": true}})
    );
    bot.send_message("channel".to_owned(), "x").await.unwrap();
    assert_eq!(api.last().json()["chat_id"], "@channel");
}

#[tokio::test]
async fn files_are_uploaded_as_multipart() {
    let api = FakeApi::start(|request| match request.api_method() {
        "sendPhoto" | "sendDocument" => ok(message(11, 7, "")),
        "sendMediaGroup" => ok(json!([message(12, 7, ""), message(13, 7, "")])),
        other => panic!("{other}"),
    })
    .await;
    let bot = api.bot();

    bot.send_photo(7, InputFile::memory("cat.jpg", &b"\xff\xd8 not really a jpeg"[..]))
        .caption("A cat")
        .reply_markup(InlineKeyboardMarkup::new(vec![vec![
            InlineKeyboardButton::new("Like").callback_data("like")
        ]]))
        .await
        .unwrap();
    let request = api.last();
    let parts = request.parts();
    let photo = parts.iter().find(|part| part.name == "photo").unwrap();
    assert_eq!(photo.file_name.as_deref(), Some("cat.jpg"));
    assert_eq!(photo.data, b"\xff\xd8 not really a jpeg");
    assert_eq!(request.field("chat_id").as_deref(), Some("7"));
    assert_eq!(request.field("caption").as_deref(), Some("A cat"));
    let markup: serde_json::Value = serde_json::from_str(&request.field("reply_markup").unwrap()).unwrap();
    assert_eq!(markup["inline_keyboard"][0][0]["callback_data"], "like");
    assert_eq!(parts.len(), 4);

    // From disk, with a thumbnail from memory.
    let dir = std::env::temp_dir().join(format!("tg-botapi-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("report.pdf");
    std::fs::write(&path, b"%PDF-1.4").unwrap();
    bot.send_document(7, InputFile::path(&path))
        .thumbnail(InputFile::memory("thumb.jpg", &b"thumb"[..]))
        .await
        .unwrap();
    let parts = api.last().parts();
    let names: Vec<(&str, Option<&str>)> = parts
        .iter()
        .map(|part| (part.name.as_str(), part.file_name.as_deref()))
        .collect();
    assert!(names.contains(&("document", Some("report.pdf"))), "{names:?}");
    assert!(names.contains(&("thumbnail", Some("thumb.jpg"))), "{names:?}");
    assert_eq!(parts.iter().find(|p| p.name == "document").unwrap().data, b"%PDF-1.4");
    std::fs::remove_dir_all(&dir).unwrap();

    // A file that Telegram has goes by its id, as JSON.
    bot.send_photo(7, "AgACAgIAAxkDAAJi").await.unwrap();
    assert_eq!(api.last().json(), json!({"chat_id": 7, "photo": "AgACAgIAAxkDAAJi"}));

    // An album: uploads are attached by name from inside the JSON.
    let album: Vec<InputMedia> = vec![
        InputMediaPhoto::new(InputFile::memory("a.jpg", &b"first"[..]))
            .caption("one")
            .into(),
        InputMediaVideo::new("BAACAgIAAxUH").supports_streaming(true).into(),
        InputMediaPhoto::new(InputFile::memory("b.jpg", &b"second"[..])).into(),
    ];
    let sent = bot.send_media_group(7, album).await.unwrap();
    assert_eq!(sent.len(), 2);
    let request = api.last();
    let media: serde_json::Value = serde_json::from_str(&request.field("media").unwrap()).unwrap();
    assert_eq!(
        media,
        json!([
            {"type": "photo", "media": "attach://file0", "caption": "one"},
            {"type": "video", "media": "BAACAgIAAxUH", "supports_streaming": true},
            {"type": "photo", "media": "attach://file1"},
        ])
    );
    let parts = request.parts();
    let file = |name: &str| parts.iter().find(|p| p.name == name).unwrap().data.clone();
    assert_eq!(file("file0"), b"first");
    assert_eq!(file("file1"), b"second");
}

#[tokio::test]
async fn flood_waits_are_waited_out_up_to_the_threshold() {
    let mut calls = 0;
    let api = FakeApi::start(move |_| {
        calls += 1;
        if calls % 2 == 1 {
            (
                429,
                json!({"ok": false, "error_code": 429, "description": "Too Many Requests: retry after 1",
                    "parameters": {"retry_after": 1}}),
            )
        } else {
            ok(json!(true))
        }
    })
    .await;
    let started = Instant::now();
    assert!(api.bot().delete_webhook().await.unwrap());
    assert!(started.elapsed() >= Duration::from_secs(1));
    assert_eq!(api.requests().len(), 2);

    let impatient = Bot::builder(TOKEN)
        .api_url(api.url())
        .flood_sleep_threshold(Duration::ZERO)
        .build();
    let error = impatient.delete_webhook().await.unwrap_err();
    let error = error.api().unwrap();
    assert_eq!((error.code, error.retry_after), (429, Some(1)));
    assert_eq!(api.requests().len(), 3);
}

#[tokio::test]
async fn errors_say_what_went_wrong_without_the_token() {
    let api = FakeApi::start(|request| match request.api_method() {
        "sendMessage" => error(400, "Bad Request: chat not found"),
        "getChat" => (
            400,
            json!({"ok": false, "error_code": 400, "description": "Bad Request: group chat was upgraded to a supergroup chat",
                "parameters": {"migrate_to_chat_id": -1001234567890i64}}),
        ),
        _ => (200, json!("not the Bot API")),
    })
    .await;
    let bot = api.bot();
    let error = bot.send_message(7, "x").await.unwrap_err();
    let api_error = error.api().unwrap();
    assert_eq!(api_error.code, 400);
    assert!(api_error.is("CHAT NOT FOUND"));
    assert_eq!(
        error.to_string(),
        "the Bot API refused: Bad Request: chat not found (400)"
    );

    let error = bot.get_chat(5).await.unwrap_err();
    assert_eq!(error.api().unwrap().migrate_to_chat_id, Some(-1001234567890));

    let error = bot.get_me().await.unwrap_err();
    assert!(matches!(error, Error::Decode { method: "getMe", .. }), "{error:?}");

    // Nobody listens: an HTTP error, and the URL with the token is gone.
    let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", closed.local_addr().unwrap());
    drop(closed);
    let error = Bot::builder(TOKEN).api_url(url).build().get_me().await.unwrap_err();
    assert!(matches!(error, Error::Http(_)));
    for text in [error.to_string(), format!("{error:?}"), format!("{bot:?}")] {
        assert!(!text.contains("secret-token"), "{text}");
    }
    assert_eq!(bot.id(), Some(123456));
}

#[tokio::test]
async fn long_polling_moves_past_what_it_was_given() {
    let mut round = 0;
    let api = FakeApi::start(move |request| {
        assert_eq!(request.api_method(), "getUpdates");
        round += 1;
        match round {
            1 => ok(json!([
                {"update_id": 100, "message": message(1, 7, "one")},
                {"update_id": 101, "callback_query": {"id": "q1", "from": user(7, "Ada"), "chat_instance": "c",
                    "data": "pressed", "message": {"chat": {"id": 7, "type": "private"}, "message_id": 1, "date": 0}}},
            ])),
            2 => ok(json!([])),
            _ => ok(json!([{"update_id": 102, "edited_message": message(1, 7, "one, edited")}])),
        }
    })
    .await;
    let mut poller = api
        .bot()
        .poller()
        .timeout(0)
        .allowed_updates(["message", "callback_query"]);
    let first = poller.next().await.unwrap();
    assert_eq!(first.update_id, 100);
    assert_eq!(first.message.as_ref().unwrap().text.as_deref(), Some("one"));
    assert_eq!(first.chat().unwrap().id, 7);
    let second = poller.next().await.unwrap();
    let query = second.callback_query.as_ref().unwrap();
    assert_eq!(query.data.as_deref(), Some("pressed"));
    assert!(matches!(
        query.message.as_deref(),
        Some(tg_botapi::types::MaybeInaccessibleMessage::InaccessibleMessage(_))
    ));
    assert_eq!(second.from().unwrap().first_name, "Ada");
    assert_eq!(second.chat().unwrap().id, 7);
    let third = poller.next().await.unwrap();
    assert_eq!(third.any_message().unwrap().text.as_deref(), Some("one, edited"));
    assert_eq!(poller.next_offset(), Some(103));

    let asked: Vec<serde_json::Value> = api.requests().iter().map(|r| r.json()).collect();
    assert_eq!(
        asked,
        [
            json!({"timeout": 0, "allowed_updates": ["message", "callback_query"]}),
            json!({"offset": 102, "timeout": 0, "allowed_updates": ["message", "callback_query"]}),
            json!({"offset": 102, "timeout": 0, "allowed_updates": ["message", "callback_query"]}),
        ]
    );
}

#[tokio::test]
async fn edits_return_the_message_or_true() {
    let api = FakeApi::start(|request| {
        if request.json().get("inline_message_id").is_some() {
            ok(json!(true))
        } else {
            ok(message(5, 7, "edited"))
        }
    })
    .await;
    let bot = api.bot();
    let edited = bot.edit_message_text("edited").chat_id(7).message_id(5).await.unwrap();
    assert_eq!(edited.message().unwrap().text.as_deref(), Some("edited"));
    let inline = bot.edit_message_text("edited").inline_message_id("AAA").await.unwrap();
    assert_eq!(inline, MessageOrTrue::True);
}

#[tokio::test]
async fn files_download_by_path_and_by_id() {
    let api = FakeApi::start(|request| {
        if request.path.starts_with("/file/") {
            (200, json!("the file's bytes"))
        } else {
            ok(json!({"file_id": "BQAC", "file_unique_id": "AgAD", "file_size": 18, "file_path": "documents/file_3.pdf"}))
        }
    })
    .await;
    let bot = api.bot();
    let data = bot.download_file("BQAC").await.unwrap();
    assert_eq!(&data[..], b"\"the file's bytes\"");
    let requests = api.requests();
    assert_eq!(requests[0].json(), json!({"file_id": "BQAC"}));
    assert_eq!(requests[1].method, "GET");
    assert_eq!(requests[1].path, format!("/file/bot{TOKEN}/documents/file_3.pdf"));
}

#[tokio::test]
async fn the_test_environment_has_its_own_paths() {
    let api =
        FakeApi::start(|_| ok(json!({"id": 1, "is_bot": true, "first_name": "Bot", "username": "test_bot"}))).await;
    let bot = Bot::builder(TOKEN).api_url(api.url()).test_environment(true).build();
    bot.get_me().await.unwrap();
    assert_eq!(api.last().path, format!("/bot{TOKEN}/test/getMe"));
}

#[tokio::test]
async fn a_flood_wait_at_the_threshold_is_waited_out() {
    let mut calls = 0;
    let api = FakeApi::start(move |_| {
        calls += 1;
        if calls == 1 {
            (
                429,
                json!({"ok": false, "error_code": 429, "description": "Too Many Requests: retry after 1",
                    "parameters": {"retry_after": 1}}),
            )
        } else {
            // Some answers have no result at all.
            (200, json!({"ok": true}))
        }
    })
    .await;
    let bot = Bot::builder(TOKEN)
        .api_url(api.url())
        .flood_sleep_threshold(Duration::from_secs(1))
        .build();
    assert!(bot.delete_webhook().await.unwrap());
}

#[tokio::test]
async fn long_polling_may_wait_longer_than_other_requests() {
    let api = FakeApi::start(|request| {
        if request.api_method() == "getUpdates" {
            std::thread::sleep(Duration::from_millis(600));
            ok(json!([{"update_id": 1}]))
        } else {
            std::thread::sleep(Duration::from_millis(600));
            ok(json!(true))
        }
    })
    .await;
    let bot = Bot::builder(TOKEN)
        .api_url(api.url())
        .timeout(Duration::from_millis(300))
        .build();
    let update = bot.poller().timeout(1).next().await.unwrap();
    assert_eq!(update.update_id, 1);
    assert!(matches!(bot.close().await, Err(Error::Http(_))));
}

#[tokio::test]
async fn files_download_to_disk() {
    let big = "x".repeat(300_000);
    let body = big.clone();
    let api = FakeApi::start(move |request| {
        if request.path.ends_with("/missing.pdf") {
            (404, json!({"ok": false}))
        } else if request.path.starts_with("/file/") {
            (200, json!(body))
        } else if request.json()["file_id"] == "gone" {
            ok(json!({"file_id": "gone", "file_unique_id": "AgAE", "file_path": "documents/missing.pdf"}))
        } else {
            ok(json!({"file_id": "BQAC", "file_unique_id": "AgAD", "file_path": "documents/file_3.pdf"}))
        }
    })
    .await;
    let bot = api.bot();
    let dir = std::env::temp_dir().join(format!("tg-botapi-download-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let to = dir.join("file.pdf");

    let written = bot.download_file_to("BQAC", &to).await.unwrap();
    assert_eq!(written, big.len() as u64 + 2);
    assert_eq!(std::fs::read(&to).unwrap(), format!("\"{big}\"").into_bytes());
    assert_eq!(api.last().path, format!("/file/bot{TOKEN}/documents/file_3.pdf"));

    // Refused: what was there stays.
    assert!(bot.download_file_to("gone", &to).await.is_err());
    assert_eq!(std::fs::metadata(&to).unwrap().len(), written);

    // From a local Bot API server, the path is on its disk.
    let copy = dir.join("copy.pdf");
    let local = bot.download_to(to.to_str().unwrap(), &copy).await.unwrap();
    assert_eq!(
        (local, std::fs::read(&copy).unwrap()),
        (written, std::fs::read(&to).unwrap())
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

#[tokio::test]
async fn a_download_cut_short_leaves_no_file() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut request = [0; 4096];
        let _ = stream.read(&mut request).await.unwrap();
        // Promises a thousand bytes and sends ten.
        stream
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 1000\r\n\r\n0123456789")
            .await
            .unwrap();
    });
    let bot = Bot::builder(TOKEN).api_url(format!("http://{address}")).build();
    let to = std::env::temp_dir().join(format!("tg-botapi-cut-{}.bin", std::process::id()));
    assert!(bot.download_to("documents/file.bin", &to).await.is_err());
    assert!(!to.exists());
}

#[tokio::test]
async fn formatted_text_is_sent_with_its_entities() {
    use tg_botapi::fmt::{bold, link, Text};
    let api = FakeApi::start(|_| ok(message(10, 7, "Hi"))).await;
    let bot = api.bot();
    bot.send_text(7, Text::from("Hi ") + bold("there") + " " + link("docs", "https://x.y"))
        .await
        .unwrap();
    let sent = api.last().json();
    assert_eq!(sent["text"], "Hi there docs");
    assert_eq!(sent["parse_mode"], serde_json::Value::Null);
    assert_eq!(
        sent["entities"],
        json!([
            {"type": "bold", "offset": 3, "length": 5},
            {"type": "text_link", "offset": 9, "length": 4, "url": "https://x.y"},
        ])
    );
    // Plain, with a default parse mode: the text is not read as HTML.
    let bot = tg_botapi::Bot::builder(TOKEN)
        .api_url(api.url())
        .parse_mode(ParseMode::Html)
        .build();
    bot.send_text(7, "1 < 2").await.unwrap();
    let sent = api.last().json();
    assert_eq!(
        (&sent["entities"], &sent["parse_mode"]),
        (&json!([]), &serde_json::Value::Null)
    );
}

#[tokio::test]
async fn requests_are_transformed_and_observed() {
    use std::sync::{Arc, Mutex};
    let api = FakeApi::start(|request| match request.api_method() {
        "sendMessage" => ok(message(10, 7, "Hi")),
        _ => error(400, "Bad Request: chat not found"),
    })
    .await;
    let seen: Arc<Mutex<Vec<(String, bool, serde_json::Value)>>> = Arc::default();
    let log = seen.clone();
    let bot = Bot::builder(TOKEN)
        .api_url(api.url())
        .parse_mode(ParseMode::Html)
        .transform(|method, params| {
            if method == "sendMessage" {
                params["disable_notification"] = json!(true);
            }
        })
        .transform(|_, params| {
            // After the parse mode, and after the transform before.
            assert_eq!(params.get("parse_mode").is_some(), params.get("text").is_some());
            params["protect_content"] = json!(params.get("disable_notification").is_some());
        })
        .observe(move |call| {
            log.lock()
                .unwrap()
                .push((call.method.to_owned(), call.result.is_ok(), call.params.clone()));
            assert!(call.elapsed < Duration::from_secs(5));
        })
        .build();
    bot.send_message(7, "Hi").await.unwrap();
    let sent = api.last().json();
    assert_eq!(
        (&sent["disable_notification"], &sent["protect_content"]),
        (&json!(true), &json!(true))
    );
    assert_eq!(sent["parse_mode"], "HTML");
    assert!(bot.get_chat(8).await.is_err());
    assert_eq!(api.last().json()["protect_content"], json!(false));

    let seen = seen.lock().unwrap();
    assert_eq!(
        seen.iter()
            .map(|(method, ok, _)| (method.as_str(), *ok))
            .collect::<Vec<_>>(),
        [("sendMessage", true), ("getChat", false)]
    );
    assert_eq!(seen[0].2, sent);
    assert!(!format!("{:?}", seen[1].2).contains("secret"), "the token stays out");
}
