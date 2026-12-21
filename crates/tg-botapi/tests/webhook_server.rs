//! The dispatcher's own webhook server, posted to over loopback.

mod common;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::*;
use serde_json::json;
use tg_botapi::dispatcher::{filters, Dispatcher};
use tg_botapi::types::Message;
use tg_botapi::webhook::WebhookConfig;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};

type Log = Arc<Mutex<Vec<String>>>;

const SECRET: &str = "a-long-random-secret";

fn update(id: i64, text: &str) -> String {
    json!({"update_id": id, "message": message(id, 5, text)}).to_string()
}

fn post(path: &str, secret: Option<&str>, body: &str, extra: &str) -> String {
    let secret = secret
        .map(|secret| format!("X-Telegram-Bot-Api-Secret-Token: {secret}\r\n"))
        .unwrap_or_default();
    format!(
        "POST {path} HTTP/1.1\r\nHost: example.com\r\nContent-Type: application/json\r\n{secret}Content-Length: {}\r\n{extra}\r\n{body}",
        body.len()
    )
}

struct Answer {
    status: u16,
    close: bool,
}

async fn answer(read: &mut BufReader<tokio::net::tcp::OwnedReadHalf>) -> Option<Answer> {
    let mut line = String::new();
    if read.read_line(&mut line).await.unwrap() == 0 {
        return None;
    }
    let status = line.split(' ').nth(1).unwrap().parse().unwrap();
    let mut close = false;
    loop {
        let mut header = String::new();
        read.read_line(&mut header).await.unwrap();
        let header = header.trim_end().to_ascii_lowercase();
        if header.is_empty() {
            return Some(Answer { status, close });
        }
        assert!(
            header == "content-length: 0" || header == "connection: close",
            "{header}"
        );
        close |= header == "connection: close";
    }
}

/// Opens a connection and sends `request`; the first answer, and whether
/// the server closed the connection after it.
async fn send(addr: std::net::SocketAddr, request: &str) -> (u16, bool) {
    let (read, mut write) = TcpStream::connect(addr).await.unwrap().into_split();
    let mut read = BufReader::new(read);
    write.write_all(request.as_bytes()).await.unwrap();
    let Answer { status, close } = answer(&mut read).await.expect("an answer");
    let mut rest = Vec::new();
    let closed = tokio::time::timeout(Duration::from_millis(300), read.read_to_end(&mut rest))
        .await
        .is_ok();
    assert!(rest.is_empty());
    assert_eq!(close, closed, "says it closes when it does");
    (status, closed)
}

#[tokio::test]
async fn posts_are_checked_and_handled() {
    let api = FakeApi::start(|request| match request.api_method() {
        "getMe" => ok(json!({"id": 42, "is_bot": true, "first_name": "Echo", "username": "echo_bot"})),
        other => panic!("{other}"),
    })
    .await;
    let log: Log = Arc::default();
    let (l1, l2) = (log.clone(), log.clone());
    let dispatcher = Dispatcher::new()
        .on_message(filters::all(), move |_, message: Message| {
            let log = l1.clone();
            async move {
                log.lock().unwrap().push(message.text.unwrap_or_default());
                Ok(())
            }
        })
        .on_stop(move |_| {
            let log = l2.clone();
            async move {
                log.lock().unwrap().push("stop".into());
                Ok(())
            }
        });
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let mut config = WebhookConfig::new("/bot", SECRET);
    config.max_body = 4096;
    let stop = Arc::new(tokio::sync::Notify::new());
    let stopping = stop.clone();
    let server =
        tokio::spawn(dispatcher.run_webhook(api.bot(), listener, config, async move { stopping.notified().await }));

    // Several posts over one connection; the last one asks to close it.
    let (read, mut write) = TcpStream::connect(addr).await.unwrap().into_split();
    let mut read = BufReader::new(read);
    for (id, text) in [(1, "one"), (2, "two")] {
        write
            .write_all(post("/bot?x=1", Some(SECRET), &update(id, text), "").as_bytes())
            .await
            .unwrap();
        let answer = answer(&mut read).await.unwrap();
        assert_eq!((answer.status, answer.close), (200, false));
    }
    // Not an update: refused, but the connection stays open.
    write
        .write_all(post("/bot", Some(SECRET), "{\"nope\":", "").as_bytes())
        .await
        .unwrap();
    let answer_ = answer(&mut read).await.unwrap();
    assert_eq!((answer_.status, answer_.close), (400, false));
    write
        .write_all(post("/bot", Some(SECRET), &update(3, "three"), "Connection: close\r\n").as_bytes())
        .await
        .unwrap();
    let answer_ = answer(&mut read).await.unwrap();
    assert_eq!((answer_.status, answer_.close), (200, true));
    assert!(answer(&mut read).await.is_none(), "closed");

    // Refusals close the connection: their bodies are left unread.
    let body = update(4, "four");
    assert_eq!(send(addr, &post("/other", Some(SECRET), &body, "")).await, (404, true));
    assert_eq!(send(addr, &post("/bot", Some("wrong"), &body, "")).await, (401, true));
    assert_eq!(send(addr, &post("/bot", None, &body, "")).await, (401, true));
    let get = format!("GET /bot HTTP/1.1\r\nX-Telegram-Bot-Api-Secret-Token: {SECRET}\r\n\r\n");
    assert_eq!(send(addr, &get).await, (405, true));
    let chunked = format!(
        "POST /bot HTTP/1.1\r\nX-Telegram-Bot-Api-Secret-Token: {SECRET}\r\nTransfer-Encoding: chunked\r\n\r\n"
    );
    assert_eq!(send(addr, &chunked).await, (411, true));
    let both = format!(
        "POST /bot HTTP/1.1\r\nX-Telegram-Bot-Api-Secret-Token: {SECRET}\r\nTransfer-Encoding: chunked\r\nContent-Length: 2\r\n\r\n{{}}"
    );
    assert_eq!(send(addr, &both).await, (400, true));
    let big = format!("{{\"update_id\": 9, \"pad\": \"{}\"}}", "x".repeat(4096));
    assert_eq!(send(addr, &post("/bot", Some(SECRET), &big, "")).await, (413, true));
    // At the limit is fine.
    let base = update(5, "five");
    let base = base.strip_suffix('}').unwrap();
    let at_limit = format!("{base}, \"pad\": \"{}\"}}", "x".repeat(4096 - base.len() - 12));
    assert_eq!(at_limit.len(), 4096);
    assert_eq!(send(addr, &post("/bot", Some(SECRET), &at_limit, "")).await.0, 200);

    // An idle connection, open when the server stops, is closed.
    let idle = TcpStream::connect(addr).await.unwrap();
    tokio::time::sleep(Duration::from_millis(50)).await;
    stop.notify_one();
    tokio::time::timeout(Duration::from_secs(5), server)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let mut rest = Vec::new();
    let (mut idle_read, _idle_write) = idle.into_split();
    tokio::time::timeout(Duration::from_secs(1), idle_read.read_to_end(&mut rest))
        .await
        .unwrap()
        .unwrap();
    assert!(rest.is_empty());
    assert!(TcpStream::connect(addr).await.is_err(), "no longer listening");

    let mut log = log.lock().unwrap().clone();
    let stop_hook = log.pop();
    log.sort();
    assert_eq!(log, ["five", "one", "three", "two"]);
    assert_eq!(stop_hook.as_deref(), Some("stop"));
}

#[tokio::test]
async fn the_server_stops_after_the_handlers_finish() {
    let api = FakeApi::start(|request| match request.api_method() {
        "getMe" => ok(json!({"id": 42, "is_bot": true, "first_name": "Echo", "username": "echo_bot"})),
        other => panic!("{other}"),
    })
    .await;
    let log: Log = Arc::default();
    let (l1, l2) = (log.clone(), log.clone());
    let stop = Arc::new(tokio::sync::Notify::new());
    let stopping = stop.clone();
    let dispatcher = Dispatcher::new()
        .on_message(filters::all(), move |_, message: Message| {
            let log = l1.clone();
            async move {
                tokio::time::sleep(Duration::from_millis(200)).await;
                log.lock().unwrap().push(message.text.unwrap_or_default());
                Ok(())
            }
        })
        .on_stop(move |_| {
            let log = l2.clone();
            async move {
                log.lock().unwrap().push("stop".into());
                Ok(())
            }
        });
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(dispatcher.run_webhook(
        api.bot(),
        listener,
        WebhookConfig::new("/bot", SECRET),
        async move { stopping.notified().await },
    ));
    assert_eq!(
        send(
            addr,
            &post("/bot", Some(SECRET), &update(1, "slow"), "Connection: close\r\n")
        )
        .await,
        (200, true)
    );
    // A post half sent when the server stops is still read and handled.
    let (read, mut write) = TcpStream::connect(addr).await.unwrap().into_split();
    let mut read = BufReader::new(read);
    let request = post("/bot", Some(SECRET), &update(2, "late"), "");
    let (first, rest) = request.split_at(request.len() - 10);
    write.write_all(first.as_bytes()).await.unwrap();
    tokio::time::sleep(Duration::from_millis(50)).await;
    stop.notify_one();
    tokio::time::sleep(Duration::from_millis(100)).await;
    write.write_all(rest.as_bytes()).await.unwrap();
    let late = answer(&mut read).await.unwrap();
    assert_eq!(late.status, 200);
    // And then the connection closes.
    assert!(answer(&mut read).await.is_none());
    tokio::time::timeout(Duration::from_secs(5), server)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let mut log = log.lock().unwrap().clone();
    log[..2].sort();
    assert_eq!(log, ["late", "slow", "stop"]);
}
