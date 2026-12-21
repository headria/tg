//! Conversations: handlers waiting for what comes next, even one by one.

mod common;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::*;
use serde_json::json;
use tg_botapi::conversation::{Conversations, WaitError};
use tg_botapi::dispatcher::{filters, Dispatcher};
use tg_botapi::types::Message;
use tg_botapi::webhook::WebhookConfig;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};

type Log = Arc<Mutex<Vec<String>>>;

const SECRET: &str = "secret";

/// Posts an update to the webhook and reads the status it was answered with.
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

fn said(id: i64, chat: i64, from: i64, text: &str) -> serde_json::Value {
    json!({"update_id": id, "message": {
        "message_id": id, "date": 0, "chat": {"id": chat, "type": "supergroup", "title": "G"},
        "from": user(from, "U"), "text": text,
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

#[tokio::test]
async fn a_handler_waits_for_the_next_message_while_others_are_handled() {
    let api = FakeApi::start(|request| match request.api_method() {
        "getMe" => ok(json!({"id": 42, "is_bot": true, "first_name": "Bot", "username": "bot"})),
        other => panic!("{other}"),
    })
    .await;
    let conversations = Conversations::new();
    let log: Log = Arc::default();
    let (l1, l2, talk) = (log.clone(), log.clone(), conversations.clone());
    let dispatcher = Dispatcher::new()
        // One by one: the wait must not hold up the answer it waits for.
        .sequential()
        .conversations(&conversations)
        .on_message(filters::command(&["order"]), move |_, message: Message| {
            let (log, talk) = (l1.clone(), talk.clone());
            async move {
                let from = message.from.as_ref().unwrap().id;
                let timeout = if message.text.as_deref() == Some("/order quick") {
                    100
                } else {
                    5000
                };
                let answer = talk
                    .next_message_from(message.chat.id, from)
                    .timeout(Duration::from_millis(timeout));
                record(&log, format!("asked {from}"));
                match answer.await {
                    Ok(answer) => record(&log, format!("{from} ordered {}", answer.text.unwrap())),
                    Err(error) => record(&log, format!("{from}: {error}")),
                }
                Ok(())
            }
        })
        .on_message(filters::all(), move |_, message: Message| {
            let log = l2.clone();
            async move {
                record(&log, format!("handled {}", message.text.unwrap()));
                Ok(())
            }
        });
    assert_eq!(dispatcher.allowed_updates(), ["callback_query", "message"]);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let stop = Arc::new(tokio::sync::Notify::new());
    let stopping = stop.clone();
    let server = tokio::spawn(dispatcher.run_webhook(
        api.bot(),
        listener,
        WebhookConfig::new("/bot", SECRET),
        async move { stopping.notified().await },
    ));

    assert_eq!(post(addr, said(1, -9, 5, "/order")).await, 200);
    until(|| conversations.waiting() == 1).await;
    // Someone else in the chat, and the same user elsewhere: handled.
    post(addr, said(2, -9, 6, "hello")).await;
    post(addr, said(3, -8, 5, "elsewhere")).await;
    until(|| log.lock().unwrap().len() == 3).await;
    // The answer goes to the wait alone.
    post(addr, said(4, -9, 5, "pizza")).await;
    until(|| conversations.waiting() == 0).await;
    post(addr, said(5, -9, 5, "after")).await;
    until(|| log.lock().unwrap().len() == 5).await;

    // Nothing comes in time.
    post(addr, said(6, -9, 5, "/order quick")).await;
    until(|| log.lock().unwrap().len() == 7).await;
    assert_eq!(conversations.waiting(), 0);

    // Still waiting when the dispatcher stops.
    post(addr, said(7, -9, 7, "/order")).await;
    until(|| conversations.waiting() == 1).await;
    stop.notify_one();
    tokio::time::timeout(Duration::from_secs(2), server)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(
        *log.lock().unwrap(),
        [
            "asked 5",
            "handled hello",
            "handled elsewhere",
            "5 ordered pizza",
            "handled after",
            "asked 5",
            "5: nothing came in time",
            "asked 7",
            "7: the dispatcher stopped",
        ]
    );
}

#[tokio::test]
async fn a_wait_ends_even_while_its_chats_next_message_holds_the_worker() {
    let api = FakeApi::start(|request| match request.api_method() {
        "getMe" => ok(json!({"id": 42, "is_bot": true, "first_name": "Bot", "username": "bot"})),
        other => panic!("{other}"),
    })
    .await;
    let conversations = Conversations::new();
    let log: Log = Arc::default();
    let (l1, l2, talk) = (log.clone(), log.clone(), conversations.clone());
    let dispatcher = Dispatcher::new()
        .sequential()
        .in_order_by_chat()
        .conversations(&conversations)
        .on_message(filters::command(&["order"]), move |_, message: Message| {
            let (log, talk) = (l1.clone(), talk.clone());
            async move {
                let answer = talk.next_message_from(message.chat.id, 5).await?;
                record(&log, format!("ordered {}", answer.text.unwrap()));
                Ok(())
            }
        })
        .on_message(filters::all(), move |_, message: Message| {
            let log = l2.clone();
            async move {
                record(&log, format!("handled {}", message.text.unwrap()));
                Ok(())
            }
        });
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let stop = Arc::new(tokio::sync::Notify::new());
    let stopping = stop.clone();
    let server = tokio::spawn(dispatcher.run_webhook(
        api.bot(),
        listener,
        WebhookConfig::new("/bot", SECRET),
        async move { stopping.notified().await },
    ));
    post(addr, said(1, -9, 5, "/order")).await;
    until(|| conversations.waiting() == 1).await;
    // Someone else in the chat: it waits its turn, with the only worker.
    post(addr, said(2, -9, 6, "hello")).await;
    post(addr, said(3, -9, 5, "tea")).await;
    until(|| log.lock().unwrap().len() == 2).await;
    assert_eq!(*log.lock().unwrap(), ["ordered tea", "handled hello"]);
    stop.notify_one();
    tokio::time::timeout(Duration::from_secs(2), server)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
}

#[tokio::test]
async fn waits_take_updates_oldest_first_and_end_when_dropped() {
    let api = FakeApi::start(|_| ok(json!(true))).await;
    let ctx = tg_botapi::dispatcher::Context {
        bot: api.bot(),
        me: Arc::new(
            serde_json::from_value(json!({"id": 42, "is_bot": true, "first_name": "Bot", "username": "bot"})).unwrap(),
        ),
    };
    let conversations = Conversations::new();
    let log: Log = Arc::default();
    let l1 = log.clone();
    let dispatcher = Dispatcher::new()
        .conversations(&conversations)
        .on_update(filters::all(), move |_, update| {
            let log = l1.clone();
            async move {
                record(&log, format!("handled {}", update.update_id));
                Ok(())
            }
        });
    let update = |value| serde_json::from_value(value).unwrap();

    let first = conversations.next_message(-9);
    let second = conversations.next_message(-9);
    let texts = conversations.next_message_where(-9, filters::contains("yes"));
    let any = conversations.wait_for(filters::Filter::new(|update: &tg_botapi::types::Update, _| {
        update.update_id == 50
    }));
    assert_eq!(conversations.waiting(), 4);
    dispatcher.dispatch(&ctx, &update(said(1, -9, 5, "a"))).await;
    dispatcher.dispatch(&ctx, &update(said(2, -9, 5, "yes"))).await;
    dispatcher.dispatch(&ctx, &update(said(3, -9, 5, "yes"))).await;
    dispatcher.dispatch(&ctx, &update(said(4, -9, 5, "no"))).await;
    assert_eq!(first.await.unwrap().text.unwrap(), "a");
    assert_eq!(second.await.unwrap().text.unwrap(), "yes");
    assert_eq!(texts.await.unwrap().message_id, 3);
    assert_eq!(*log.lock().unwrap(), ["handled 4"]);
    dispatcher.dispatch(&ctx, &update(json!({"update_id": 50}))).await;
    assert_eq!(any.await.unwrap().update_id, 50);

    // Dropped, or timed out: gone, and the update goes to the handlers.
    let dropped = conversations.next_message(-9);
    let timed_out = conversations.next_message(-9).timeout(Duration::from_millis(10));
    assert_eq!(conversations.waiting(), 2);
    drop(dropped);
    assert_eq!(timed_out.await.err(), Some(WaitError::TimedOut));
    assert_eq!(conversations.waiting(), 0);
    dispatcher.dispatch(&ctx, &update(said(5, -9, 5, "b"))).await;
    assert_eq!(*log.lock().unwrap(), ["handled 4", "handled 5"]);

    // Presses on one message's buttons.
    let menu: Message = serde_json::from_value(said(6, -9, 42, "pick")["message"].clone()).unwrap();
    let pressed = conversations.next_callback_query(&menu);
    let press = |message_id: i64, chat: i64| {
        update(json!({"update_id": 7, "callback_query": {
            "id": "q", "from": user(5, "U"), "chat_instance": "c", "data": format!("{chat}:{message_id}"),
            "message": {"message_id": message_id, "date": 0, "chat": {"id": chat, "type": "supergroup", "title": "G"}},
        }}))
    };
    dispatcher.dispatch(&ctx, &press(5, -9)).await;
    dispatcher.dispatch(&ctx, &press(6, -8)).await;
    dispatcher.dispatch(&ctx, &press(6, -9)).await;
    assert_eq!(pressed.await.unwrap().data.unwrap(), "-9:6");
    assert_eq!(log.lock().unwrap().len(), 4);
}

/// Runs a dispatcher with an `/order` handler that waits for user 5's
/// answer, and a slow handler for the rest, behind a webhook.
async fn ordering(by_chat: bool) -> (std::net::SocketAddr, Conversations, Log, Arc<tokio::sync::Notify>) {
    let api = FakeApi::start(|request| match request.api_method() {
        "getMe" => ok(json!({"id": 42, "is_bot": true, "first_name": "Bot", "username": "bot"})),
        other => panic!("{other}"),
    })
    .await;
    let conversations = Conversations::new();
    let log: Log = Arc::default();
    let (l1, l2, talk) = (log.clone(), log.clone(), conversations.clone());
    let mut dispatcher = Dispatcher::new()
        .sequential()
        .conversations(&conversations)
        .on_message(filters::command(&["order"]), move |_, message: Message| {
            let (log, talk) = (l1.clone(), talk.clone());
            async move {
                let answer = talk.next_message_from(message.chat.id, 5).await?;
                record(&log, format!("got {}", answer.text.unwrap()));
                Ok(())
            }
        })
        .on_message(filters::all(), move |_, message: Message| {
            let log = l2.clone();
            async move {
                tokio::time::sleep(Duration::from_millis(150)).await;
                record(&log, format!("handled {}", message.text.unwrap()));
                Ok(())
            }
        });
    if by_chat {
        dispatcher = dispatcher.workers(4).in_order_by_chat();
    }
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let stop = Arc::new(tokio::sync::Notify::new());
    let stopping = stop.clone();
    tokio::spawn(async move {
        let _api = api;
        dispatcher
            .run_webhook(_api.bot(), listener, WebhookConfig::new("/bot", SECRET), async move {
                stopping.notified().await
            })
            .await
    });
    (addr, conversations, log, stop)
}

#[tokio::test]
async fn a_waiting_handler_gives_its_worker_back_and_waits_for_one_again() {
    let (addr, conversations, log, stop) = ordering(false).await;
    post(addr, said(1, -9, 5, "/order")).await;
    until(|| conversations.waiting() == 1).await;
    // The one worker handles this while the order waits...
    post(addr, said(2, -9, 6, "slow")).await;
    // ...and the order, answered, waits for it to finish.
    post(addr, said(3, -9, 5, "pizza")).await;
    until(|| log.lock().unwrap().len() == 2).await;
    assert_eq!(*log.lock().unwrap(), ["handled slow", "got pizza"]);
    stop.notify_one();
}

#[tokio::test]
async fn in_order_by_chat_the_chat_waits_for_the_answer() {
    let (addr, conversations, log, stop) = ordering(true).await;
    post(addr, said(1, -9, 5, "/order")).await;
    until(|| conversations.waiting() == 1).await;
    // After the order in its chat; at once in another.
    post(addr, said(2, -9, 6, "same chat")).await;
    post(addr, said(3, -8, 6, "other chat")).await;
    until(|| log.lock().unwrap().len() == 1).await;
    post(addr, said(4, -9, 5, "pizza")).await;
    until(|| log.lock().unwrap().len() == 3).await;
    assert_eq!(
        *log.lock().unwrap(),
        ["handled other chat", "got pizza", "handled same chat"]
    );
    stop.notify_one();
}
