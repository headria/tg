//! Albums: the messages of a media group, handled together.

mod common;

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use common::*;
use serde_json::json;
use tg_botapi::dispatcher::{filters, Dispatcher};
use tg_botapi::types::Message;
use tg_botapi::webhook::WebhookConfig;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};

type Log = Arc<Mutex<Vec<String>>>;

const SECRET: &str = "secret";

async fn post(addr: std::net::SocketAddr, update: serde_json::Value) -> u16 {
    let body = update.to_string();
    let request = format!(
        "POST /bot HTTP/1.1\r\nX-Telegram-Bot-Api-Secret-Token: {SECRET}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let mut stream = TcpStream::connect(addr).await.unwrap();
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut line = String::new();
    BufReader::new(stream).read_line(&mut line).await.unwrap();
    line.split(' ').nth(1).unwrap().parse().unwrap()
}

fn chat(id: i64) -> serde_json::Value {
    json!({"id": id, "type": "supergroup", "title": "G"})
}

/// A photo of album `group`, as update and message `id`.
fn photo(id: i64, chat_id: i64, group: &str) -> serde_json::Value {
    json!({"update_id": id, "message": {
        "message_id": id, "date": 0, "chat": chat(chat_id), "from": user(5, "U"),
        "media_group_id": group,
        "photo": [{"file_id": format!("f{id}"), "file_unique_id": format!("u{id}"), "width": 1, "height": 1}],
    }})
}

fn said(id: i64, chat_id: i64, text: &str) -> serde_json::Value {
    json!({"update_id": id, "message": {
        "message_id": id, "date": 0, "chat": chat(chat_id), "from": user(5, "U"), "text": text,
    }})
}

async fn until(what: impl Fn() -> bool) {
    tokio::time::timeout(Duration::from_secs(5), async {
        while !what() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("in time");
}

fn record(log: &Log, entry: impl Into<String>) {
    log.lock().unwrap().push(entry.into());
}

fn ids(album: &[Message]) -> String {
    let ids: Vec<String> = album.iter().map(|message| message.message_id.to_string()).collect();
    ids.join(",")
}

/// Serves the dispatcher's webhook; stops it when the notify is notified.
async fn serve(dispatcher: Dispatcher) -> (std::net::SocketAddr, Arc<tokio::sync::Notify>) {
    let api = FakeApi::start(|request| match request.api_method() {
        "getMe" => ok(json!({"id": 42, "is_bot": true, "first_name": "Bot", "username": "bot"})),
        other => panic!("{other}"),
    })
    .await;
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let stop = Arc::new(tokio::sync::Notify::new());
    let stopping = stop.clone();
    let bot = api.bot();
    // The fake lives as long as the test.
    std::mem::forget(api);
    tokio::spawn(async move {
        dispatcher
            .run_webhook(bot, listener, WebhookConfig::new("/bot", SECRET), async move {
                stopping.notified().await
            })
            .await
    });
    (addr, stop)
}

/// A dispatcher that logs albums, and other messages after them.
fn logging(log: &Log) -> Dispatcher {
    let (l1, l2) = (log.clone(), log.clone());
    Dispatcher::new()
        .media_group_wait(Duration::from_millis(300))
        .on_media_group(filters::all(), move |_, album| {
            let log = l1.clone();
            async move {
                record(&log, format!("album {} in {}", ids(&album), album[0].chat.id));
                Ok(())
            }
        })
        .on_message(filters::all(), move |_, message: Message| {
            let log = l2.clone();
            async move {
                let what = message
                    .text
                    .clone()
                    .unwrap_or_else(|| format!("photo {}", message.message_id));
                record(&log, format!("message {what}"));
                Ok(())
            }
        })
}

#[tokio::test]
async fn an_albums_messages_come_together_while_others_are_handled() {
    let log: Log = Arc::default();
    let dispatcher = logging(&log).sequential();
    assert_eq!(
        dispatcher.allowed_updates(),
        ["business_message", "channel_post", "message"]
    );
    let (addr, stop) = serve(dispatcher).await;

    // Out of order, with messages handled while the album waits.
    assert_eq!(post(addr, photo(12, -9, "a")).await, 200);
    post(addr, photo(11, -9, "a")).await;
    post(addr, said(20, -9, "same chat")).await;
    post(addr, said(21, -8, "elsewhere")).await;
    until(|| log.lock().unwrap().len() == 2).await;
    post(addr, photo(13, -9, "a")).await;
    // Another album, in another chat, at the same time.
    post(addr, photo(30, -8, "b")).await;
    until(|| log.lock().unwrap().len() == 4).await;
    let log = log.lock().unwrap().clone();
    assert_eq!(log[..2], ["message same chat", "message elsewhere"]);
    let mut albums = log[2..].to_vec();
    albums.sort();
    assert_eq!(albums, ["album 11,12,13 in -9", "album 30 in -8"]);
    stop.notify_one();
}

#[tokio::test]
async fn an_album_keeps_its_chats_order_even_one_by_one() {
    let log: Log = Arc::default();
    // One worker, which the chat's next message holds while it waits for
    // the album: the album must not wait for it in turn.
    let (addr, stop) = serve(logging(&log).sequential().in_order_by_chat()).await;
    post(addr, photo(12, -9, "a")).await;
    post(addr, photo(11, -9, "a")).await;
    post(addr, said(20, -9, "after the album")).await;
    post(addr, photo(13, -9, "a")).await;
    post(addr, said(21, -8, "elsewhere")).await;
    until(|| log.lock().unwrap().len() == 3).await;
    assert_eq!(
        *log.lock().unwrap(),
        ["album 11,12,13 in -9", "message after the album", "message elsewhere"]
    );
    stop.notify_one();
}

#[tokio::test]
async fn a_whole_album_goes_at_once_and_a_filter_decides_by_its_first() {
    let log: Log = Arc::default();
    let l1 = log.clone();
    let dispatcher = Dispatcher::new()
        .media_group_wait(Duration::from_secs(60))
        .on_media_group(filters::chat(&[-9]), move |_, album| {
            let log = l1.clone();
            async move {
                record(&log, format!("album {}", ids(&album)));
                Ok(())
            }
        })
        .on_message(filters::all(), {
            let log = log.clone();
            move |_, message: Message| {
                let log = log.clone();
                async move {
                    record(&log, format!("message {}", message.message_id));
                    Ok(())
                }
            }
        });
    let (addr, stop) = serve(dispatcher).await;

    // Ten is as many as an album holds: no waiting for more.
    let started = Instant::now();
    for id in 1..=10 {
        post(addr, photo(id, -9, "full")).await;
    }
    until(|| log.lock().unwrap().len() == 1).await;
    assert!(started.elapsed() < Duration::from_secs(5));
    assert_eq!(log.lock().unwrap()[0], "album 1,2,3,4,5,6,7,8,9,10");

    // Another chat's album isn't for the handler: each goes on alone.
    post(addr, photo(40, -7, "other")).await;
    post(addr, photo(41, -7, "other")).await;
    until(|| log.lock().unwrap().len() == 3).await;
    assert_eq!(log.lock().unwrap()[1..], ["message 40", "message 41"]);
    stop.notify_one();
}

#[tokio::test]
async fn a_channels_album_comes_together() {
    let log: Log = Arc::default();
    let (addr, stop) = serve(logging(&log)).await;
    for id in [3, 2] {
        let mut post_update = photo(id, -100, "c");
        post_update["channel_post"] = post_update["message"].take();
        post_update.as_object_mut().unwrap().remove("message");
        post(addr, post_update).await;
    }
    until(|| log.lock().unwrap().len() == 1).await;
    assert_eq!(log.lock().unwrap()[0], "album 2,3 in -100");
    stop.notify_one();
}
