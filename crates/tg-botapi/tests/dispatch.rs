//! The dispatcher, over long polling from the fake Bot API server.

mod common;

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use common::*;
use serde_json::json;
use tg_botapi::dispatcher::{filters, Dispatcher, StopPropagation};
use tg_botapi::types::{CallbackQuery, Message};

type Log = Arc<Mutex<Vec<String>>>;

fn chat(id: i64, kind: &str) -> serde_json::Value {
    json!({"id": id, "type": kind, "title": "Chat"})
}

fn in_chat(id: i64, chat: serde_json::Value, text: &str) -> serde_json::Value {
    json!({"message_id": id, "date": 0, "chat": chat, "from": user(5, "Ada"), "text": text})
}

fn updates() -> serde_json::Value {
    json!([
        {"update_id": 1, "message": in_chat(1, chat(5, "private"), "/start")},
        {"update_id": 2, "message": in_chat(2, chat(-9, "supergroup"), "/start@other_bot")},
        {"update_id": 3, "message": in_chat(3, chat(-9, "supergroup"), "/HELP@echo_bot a \"b c\"")},
        {"update_id": 4, "message": in_chat(4, chat(5, "private"), "/fail")},
        {"update_id": 5, "channel_post": in_chat(5, chat(-100, "channel"), "Hello there")},
        {"update_id": 6, "callback_query": {"id": "q", "from": user(5, "Ada"), "chat_instance": "c", "data": "vote:3"}},
        {"update_id": 7, "inline_query": {"id": "i", "from": user(5, "Ada"), "query": "find cats", "offset": ""}},
        {"update_id": 8, "edited_message": in_chat(1, chat(5, "private"), "/start")},
    ])
}

fn record(log: &Log, entry: String) {
    log.lock().unwrap().push(entry);
}

#[tokio::test]
async fn handlers_run_by_group_and_filter() {
    let mut served = false;
    let api = FakeApi::start(move |request| match request.api_method() {
        "getMe" => ok(json!({"id": 42, "is_bot": true, "first_name": "Echo", "username": "Echo_Bot"})),
        "answerCallbackQuery" => ok(json!(true)),
        "getUpdates" if !served => {
            served = true;
            ok(updates())
        }
        "getUpdates" => {
            // As long polling would, if briefly.
            std::thread::sleep(Duration::from_millis(20));
            ok(json!([]))
        }
        other => panic!("{other}"),
    })
    .await;

    let log: Log = Arc::default();
    let l = |log: &Log| log.clone();
    let (l1, l2, l3, l4, l5, l6, l7, l8) = (l(&log), l(&log), l(&log), l(&log), l(&log), l(&log), l(&log), l(&log));
    let l1b = log.clone();
    let dispatcher = Dispatcher::new()
        .sequential()
        .on_error(move |error| record(&l1, format!("error:{error}")))
        .on_message(filters::command(&["start"]) & filters::private(), move |_, _| {
            let log = l2.clone();
            async move {
                record(&log, "start".into());
                Err(StopPropagation.into())
            }
        })
        .on_message(filters::command(&["help"]), move |_, message: Message| {
            let log = l3.clone();
            async move {
                record(&log, format!("help:{}", message.command().unwrap().args.join("|")));
                Ok(())
            }
        })
        .on_message(filters::command(&["fail"]), |_, _| async { Err("boom".into()) })
        .on_message(filters::group() & filters::text(), move |_, message: Message| {
            let log = l4.clone();
            async move {
                record(&log, format!("group:{}", message.message_id));
                Ok(())
            }
        })
        .on_channel_post(
            filters::channel() & filters::contains("hello"),
            move |_, message: Message| {
                let log = l5.clone();
                async move {
                    record(&log, format!("post:{}", message.message_id));
                    Ok(())
                }
            },
        )
        .on_message(filters::channel(), move |_, _| {
            let log = l1b.clone();
            async move {
                record(&log, "a channel post as a message".into());
                Ok(())
            }
        })
        .on_callback_query(filters::data_prefix("vote:"), move |ctx, query: CallbackQuery| {
            let log = l6.clone();
            async move {
                record(&log, format!("vote:{}", &query.data.as_deref().unwrap()[5..]));
                ctx.bot.answer_callback_query(query.id).text("Counted").await?;
                Ok(())
            }
        })
        .on_inline_query(filters::query_prefix("find "), move |_, query| {
            let log = l7.clone();
            async move {
                record(&log, format!("inline:{}", query.query));
                Ok(())
            }
        })
        .group(1)
        .on_update(filters::all(), move |_, update| {
            let log = l8.clone();
            async move {
                record(&log, format!("update:{}", update.update_id));
                Ok(())
            }
        });
    let bot = api.bot();
    let running = tokio::spawn(async move {
        dispatcher.run(bot).await.unwrap();
    });

    let expected = [
        "start",
        "group:2",
        "update:2",
        "help:a|b c",
        "update:3",
        "error:boom",
        "update:4",
        "update:5",
        "vote:3",
        "update:6",
        "inline:find cats",
        "update:7",
        "update:8",
    ];
    let deadline = Instant::now() + Duration::from_secs(5);
    // Every handler ran, and the next page was asked for.
    let polled = |api: &FakeApi| api.requests().iter().filter(|r| r.api_method() == "getUpdates").count();
    while (log.lock().unwrap().len() < expected.len() + 1 || polled(&api) < 2) && Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    running.abort();
    // The channel post went to its own handler and not to on_message.
    let mut log = log.lock().unwrap().clone();
    let post = log.iter().position(|entry| entry == "post:5").expect("the post");
    log.remove(post);
    assert_eq!(log, expected);

    let requests = api.requests();
    let answer = requests
        .iter()
        .find(|r| r.api_method() == "answerCallbackQuery")
        .unwrap();
    assert_eq!(answer.json(), json!({"callback_query_id": "q", "text": "Counted"}));
    let polls: Vec<_> = requests.iter().filter(|r| r.api_method() == "getUpdates").collect();
    assert_eq!(polls[1].json()["offset"], 9);
    // With on_update, every kind is asked for.
    let kinds = polls[0].json()["allowed_updates"].as_array().unwrap().len();
    assert_eq!(kinds, tg_botapi::types::Update::KINDS.len());
}

#[test]
fn only_the_kinds_that_are_handled_are_asked_for() {
    let dispatcher = Dispatcher::new()
        .on_message(filters::all(), |_, _| async { Ok(()) })
        .on_chat_member(filters::all(), |_, _| async { Ok(()) })
        .on_message(filters::text(), |_, _| async { Ok(()) });
    assert_eq!(dispatcher.allowed_updates(), ["chat_member", "message"]);
    assert!(tg_botapi::types::Update::KINDS.contains(&"message_reaction"));
    assert!(!tg_botapi::types::Update::KINDS.contains(&"update_id"));
}

#[test]
fn commands_for_another_bot_are_left_alone() {
    let me: tg_botapi::types::BotFullInfo =
        serde_json::from_value(json!({"id": 42, "is_bot": true, "first_name": "Echo", "username": "Echo_Bot"}))
            .unwrap();
    let ctx = tg_botapi::dispatcher::Context {
        bot: tg_botapi::Bot::new(TOKEN),
        me: Arc::new(me),
    };
    let check = |text: &str| {
        let message: Message = serde_json::from_value(in_chat(1, chat(-9, "supergroup"), text)).unwrap();
        filters::command(&["start"]).check(&message, &ctx)
    };
    assert!(check("/start"));
    assert!(check("/start@echo_bot"));
    assert!(!check("/start@other_bot"));
    assert!(!check("/stop"));
}
