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

macro_rules! logs {
    ($log:expr, $name:literal) => {{
        let log = $log.clone();
        move |_, _| {
            let log = log.clone();
            async move {
                record(&log, $name.to_string());
                Ok(())
            }
        }
    }};
}

#[tokio::test]
async fn every_kind_of_update_has_its_handler() {
    let me: tg_botapi::types::BotFullInfo =
        serde_json::from_value(json!({"id": 42, "is_bot": true, "first_name": "Echo", "username": "Echo_Bot"}))
            .unwrap();
    let ctx = tg_botapi::dispatcher::Context {
        bot: tg_botapi::Bot::new(TOKEN),
        me: Arc::new(me),
    };
    let log: Log = Arc::default();
    let dispatcher = Dispatcher::new()
        .on_guest_message(filters::all(), logs!(log, "guest"))
        .on_edited_business_message(filters::all(), logs!(log, "edited business"))
        .on_purchased_paid_media(filters::all(), logs!(log, "paid media"))
        .on_chat_boost(filters::all(), logs!(log, "boost"))
        .on_managed_bot(filters::all(), logs!(log, "managed"))
        .on_stopped_message_generation(filters::all(), logs!(log, "stopped"))
        .on_business_connection(filters::all(), logs!(log, "-"))
        .on_deleted_business_messages(filters::all(), logs!(log, "-"))
        .on_message_reaction_count(filters::all(), logs!(log, "-"))
        .on_widget_query(filters::all(), logs!(log, "-"))
        .on_shared_widget_query(filters::all(), logs!(log, "-"))
        .on_removed_chat_boost(filters::all(), logs!(log, "-"))
        .on_subscription(filters::all(), logs!(log, "-"));
    // Every kind that a handler takes is asked for, and only those.
    let asked = dispatcher.allowed_updates();
    for kind in [
        "guest_message",
        "edited_business_message",
        "purchased_paid_media",
        "chat_boost",
        "managed_bot",
        "stopped_message_generation",
        "business_connection",
        "deleted_business_messages",
        "message_reaction_count",
        "widget_query",
        "shared_widget_query",
        "removed_chat_boost",
        "subscription",
    ] {
        assert!(asked.iter().any(|asked| asked == kind), "{kind} isn't asked for");
    }
    assert_eq!(asked.len(), 13);

    let updates: Vec<tg_botapi::types::Update> = serde_json::from_value(json!([
        {"update_id": 1, "guest_message": in_chat(1, chat(5, "private"), "hi")},
        {"update_id": 2, "edited_business_message": in_chat(2, chat(5, "private"), "edited")},
        {"update_id": 3, "purchased_paid_media": {"from": user(5, "Ada"), "paid_media_payload": "p"}},
        {"update_id": 4, "chat_boost": {"chat": chat(-100, "channel"), "boost": {
            "boost_id": "b", "add_date": 1, "expiration_date": 2,
            "source": {"source": "premium", "user": user(5, "Ada")}}}},
        {"update_id": 5, "managed_bot": {"user": user(5, "Ada"), "bot": user(77, "Helper")}},
        {"update_id": 6, "stopped_message_generation": {"chat": chat(5, "private"), "draft_id": 9}},
        // Nothing takes a plain message here.
        {"update_id": 7, "message": in_chat(3, chat(5, "private"), "plain")},
    ]))
    .unwrap();
    for update in &updates {
        dispatcher.dispatch(&ctx, update).await;
    }
    assert_eq!(
        *log.lock().unwrap(),
        ["guest", "edited business", "paid media", "boost", "managed", "stopped"]
    );
}

#[tokio::test]
async fn a_stop_handles_what_was_fetched_and_confirms_it() {
    let mut served = false;
    let api = FakeApi::start(move |request| match request.api_method() {
        "getMe" => ok(json!({"id": 42, "is_bot": true, "first_name": "Echo", "username": "Echo_Bot"})),
        "getUpdates" if !served => {
            served = true;
            ok(json!([
                {"update_id": 10, "message": in_chat(1, chat(5, "private"), "a")},
                {"update_id": 11, "message": in_chat(2, chat(5, "private"), "b")},
                {"update_id": 12, "message": in_chat(3, chat(5, "private"), "c")},
            ]))
        }
        // The confirmation finds one more, which is left for later.
        "getUpdates" => ok(json!([{"update_id": 13, "message": in_chat(4, chat(5, "private"), "d")}])),
        other => panic!("{other}"),
    })
    .await;
    let log: Log = Arc::default();
    let stop = Arc::new(tokio::sync::Notify::new());
    let (l1, l2, l3, l4, stopping) = (log.clone(), log.clone(), log.clone(), log.clone(), stop.clone());
    let dispatcher = Dispatcher::new()
        .sequential()
        .on_error(move |error| record(&l4, format!("error:{error}")))
        .on_start(move |ctx| {
            let log = l1.clone();
            async move {
                record(&log, format!("start:{}", ctx.me.username.clone().unwrap_or_default()));
                Ok(())
            }
        })
        .on_message(filters::all(), move |_, message: Message| {
            let (log, stop) = (l2.clone(), stopping.clone());
            async move {
                if message.message_id == 1 {
                    stop.notify_one();
                }
                // The stop waits for these, the last one included.
                if message.message_id != 2 {
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
                record(&log, message.text.unwrap_or_default());
                Ok(())
            }
        })
        .on_stop(move |_| {
            let log = l3.clone();
            async move {
                record(&log, "stop".into());
                Err("stop hook failed".into())
            }
        });
    let bot = api.bot();
    tokio::time::timeout(
        Duration::from_secs(5),
        dispatcher.run_until(bot, async move { stop.notified().await }),
    )
    .await
    .expect("it stops")
    .unwrap();
    assert_eq!(
        *log.lock().unwrap(),
        ["start:Echo_Bot", "a", "b", "c", "stop", "error:stop hook failed"]
    );
    let polls: Vec<_> = api
        .requests()
        .into_iter()
        .filter(|r| r.api_method() == "getUpdates")
        .collect();
    assert_eq!(polls.len(), 2);
    let confirm = polls[1].json();
    assert_eq!(
        (
            confirm["offset"].clone(),
            confirm["limit"].clone(),
            confirm["timeout"].clone()
        ),
        (json!(13), json!(1), json!(0))
    );
    assert_eq!(confirm["allowed_updates"], json!(["message"]));
}

#[tokio::test]
async fn a_stop_cuts_waits_short() {
    for failing in [false, true] {
        let api = FakeApi::start(move |request| match request.api_method() {
            "getMe" => ok(json!({"id": 42, "is_bot": true, "first_name": "Echo", "username": "Echo_Bot"})),
            "getUpdates" if failing => error(500, "Internal Server Error"),
            "getUpdates" => (HANG, json!(null)),
            other => panic!("{other}"),
        })
        .await;
        let stopped: Log = Arc::default();
        let log = stopped.clone();
        let dispatcher = Dispatcher::new()
            .on_error(|_| {})
            .on_message(filters::all(), |_, _| async { Ok(()) })
            .on_stop(move |_| {
                let log = log.clone();
                async move {
                    record(&log, "stop".into());
                    Ok(())
                }
            });
        let started = Instant::now();
        dispatcher
            .run_until(api.bot(), tokio::time::sleep(Duration::from_millis(150)))
            .await
            .unwrap();
        assert!(
            started.elapsed() < Duration::from_millis(700),
            "failing {failing}: {:?}",
            started.elapsed()
        );
        assert_eq!(*stopped.lock().unwrap(), ["stop"]);
        // Nothing was handed out, so there is nothing to confirm.
        let polls = api.requests().iter().filter(|r| r.api_method() == "getUpdates").count();
        assert_eq!(polls, 1, "failing {failing}");
    }
}

#[tokio::test]
async fn each_chat_in_order_and_chats_at_once() {
    let mut served = false;
    let api = FakeApi::start(move |request| match request.api_method() {
        "getMe" => ok(json!({"id": 42, "is_bot": true, "first_name": "Echo", "username": "Echo_Bot"})),
        "getUpdates" if !served => {
            served = true;
            ok(json!([
                {"update_id": 1, "message": in_chat(1, chat(5, "private"), "slow")},
                {"update_id": 2, "message": in_chat(2, chat(5, "private"), "a")},
                {"update_id": 3, "edited_message": in_chat(1, chat(5, "private"), "b")},
                {"update_id": 4, "message": in_chat(3, chat(-9, "supergroup"), "other chat")},
                // No chat: it goes by its user, the one of chat 5.
                {"update_id": 5, "inline_query": {"id": "i", "from": user(5, "Ada"), "query": "c", "offset": ""}},
            ]))
        }
        // Once the chat's turn is over, a later update gets one of its own.
        "getUpdates" if request.json()["offset"] == 6 => {
            std::thread::sleep(Duration::from_millis(250));
            ok(json!([{"update_id": 6, "message": in_chat(4, chat(5, "private"), "d")}]))
        }
        "getUpdates" => ok(json!([])),
        other => panic!("{other}"),
    })
    .await;
    let log: Log = Arc::default();
    let (l1, l2, l3) = (log.clone(), log.clone(), log.clone());
    let slow = |log: Log| {
        move |_, message: Message| {
            let log = log.clone();
            async move {
                let text = message.text.unwrap_or_default();
                if text == "slow" {
                    tokio::time::sleep(Duration::from_millis(150)).await;
                }
                record(&log, text);
                Ok(())
            }
        }
    };
    let dispatcher = Dispatcher::new()
        .workers(4)
        .in_order_by_chat()
        .on_message(filters::all(), slow(l1))
        .on_edited_message(filters::all(), slow(l2))
        .on_inline_query(filters::all(), move |_, query| {
            let log = l3.clone();
            async move {
                record(&log, query.query);
                Ok(())
            }
        });
    let done = log.clone();
    let running = dispatcher.run_until(api.bot(), async move {
        while done.lock().unwrap().len() < 6 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    });
    tokio::time::timeout(Duration::from_secs(5), running)
        .await
        .expect("every update handled")
        .unwrap();
    assert_eq!(*log.lock().unwrap(), ["other chat", "slow", "a", "b", "c", "d"]);
}

#[tokio::test]
async fn pending_updates_can_be_dropped() {
    let api = FakeApi::start(move |request| match request.api_method() {
        "getMe" => ok(json!({"id": 42, "is_bot": true, "first_name": "Echo", "username": "Echo_Bot"})),
        // What came while the bot was away: only the last, as offset -1 asks.
        "getUpdates" if request.json()["offset"] == -1 => {
            ok(json!([{"update_id": 30, "message": in_chat(1, chat(5, "private"), "old")}]))
        }
        "getUpdates" if request.json()["offset"] == 31 => {
            ok(json!([{"update_id": 31, "message": in_chat(2, chat(5, "private"), "new")}]))
        }
        "getUpdates" => ok(json!([])),
        other => panic!("{other}"),
    })
    .await;
    let log: Log = Arc::default();
    let (l1, l2, done) = (log.clone(), log.clone(), log.clone());
    let dispatcher = Dispatcher::new()
        .drop_pending_updates()
        .on_start(move |_| {
            let log = l1.clone();
            async move {
                record(&log, "start".into());
                Ok(())
            }
        })
        .on_message(filters::all(), move |_, message: Message| {
            let log = l2.clone();
            async move {
                record(&log, message.text.unwrap_or_default());
                Ok(())
            }
        });
    let running = dispatcher.run_until(api.bot(), async move {
        while done.lock().unwrap().len() < 2 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    });
    tokio::time::timeout(Duration::from_secs(5), running)
        .await
        .expect("it ran")
        .unwrap();
    assert_eq!(*log.lock().unwrap(), ["start", "new"]);
    let polls: Vec<_> = api
        .requests()
        .into_iter()
        .filter(|r| r.api_method() == "getUpdates")
        .collect();
    let first = polls[0].json();
    assert_eq!(
        (
            first["offset"].clone(),
            first["limit"].clone(),
            first["timeout"].clone()
        ),
        (json!(-1), json!(1), json!(0))
    );
    assert_eq!(first["allowed_updates"], json!(["message"]));
    assert_eq!(polls[1].json()["offset"], 31);
}

#[tokio::test]
async fn a_poller_drops_what_it_holds_too() {
    let api = FakeApi::start(move |request| match request.json()["offset"].as_i64() {
        None => ok(json!([
            {"update_id": 1, "message": in_chat(1, chat(5, "private"), "a")},
            {"update_id": 2, "message": in_chat(2, chat(5, "private"), "b")},
        ])),
        Some(-1) => ok(json!([])),
        Some(3) => ok(json!([{"update_id": 3, "message": in_chat(3, chat(5, "private"), "c")}])),
        Some(other) => panic!("offset {other}"),
    })
    .await;
    let mut poller = api.bot().poller().timeout(0);
    assert_eq!(poller.next().await.unwrap().update_id, 1);
    poller.drop_pending().await.unwrap();
    assert_eq!(poller.next().await.unwrap().update_id, 3);
}

#[tokio::test]
async fn commands_carry_their_descriptions_and_are_set_as_it_starts() {
    let api = FakeApi::start(|request| match request.api_method() {
        "getMe" => ok(json!({"id": 42, "is_bot": true, "first_name": "Echo", "username": "echo_bot"})),
        "setMyCommands" => ok(json!(true)),
        "getUpdates" => ok(json!([])),
        other => panic!("{other}"),
    })
    .await;
    let log: Log = Arc::default();
    let (l1, l2) = (log.clone(), log.clone());
    let dispatcher = Dispatcher::new()
        .on_command("start", "Start the bot", move |_, message: Message| {
            let log = l1.clone();
            async move {
                record(&log, format!("start {}", message.text.unwrap()));
                Ok(())
            }
        })
        .on_command("help", "Show what it does", move |_, _| {
            let log = l2.clone();
            async move {
                record(&log, "help".into());
                Ok(())
            }
        })
        .set_commands();
    let listed: Vec<_> = dispatcher
        .commands()
        .iter()
        .map(|command| (command.command.clone(), command.description.clone()))
        .collect();
    assert_eq!(
        listed,
        [
            ("start".to_owned(), "Start the bot".to_owned()),
            ("help".to_owned(), "Show what it does".to_owned())
        ]
    );
    assert_eq!(dispatcher.allowed_updates(), ["message"]);

    let bot = api.bot();
    let ctx = tg_botapi::dispatcher::Context {
        bot: bot.clone(),
        me: Arc::new(
            serde_json::from_value(json!({"id": 42, "is_bot": true, "first_name": "Echo", "username": "echo_bot"}))
                .unwrap(),
        ),
    };
    for (id, text) in [(1, "/start now"), (2, "/help@echo_bot"), (3, "/other")] {
        let update =
            serde_json::from_value(json!({"update_id": id, "message": in_chat(id, chat(5, "private"), text)})).unwrap();
        dispatcher.dispatch(&ctx, &update).await;
    }
    assert_eq!(*log.lock().unwrap(), ["start /start now", "help"]);

    // Stopped at once: the commands are set all the same.
    dispatcher.run_until(bot, async {}).await.unwrap();
    let set = api
        .requests()
        .into_iter()
        .find(|request| request.api_method() == "setMyCommands")
        .expect("set");
    assert_eq!(
        set.json()["commands"],
        json!([
            {"command": "start", "description": "Start the bot"},
            {"command": "help", "description": "Show what it does"},
        ])
    );
}

#[tokio::test]
async fn commands_are_only_set_when_asked_and_failing_is_an_error() {
    let api = FakeApi::start(|request| match request.api_method() {
        "getMe" => ok(json!({"id": 42, "is_bot": true, "first_name": "Echo", "username": "echo_bot"})),
        "setMyCommands" => error(400, "Bad Request: command is invalid"),
        "getUpdates" => ok(json!([])),
        other => panic!("{other}"),
    })
    .await;
    let quiet = Dispatcher::new().on_command("start", "Start", |_, _| async { Ok(()) });
    quiet.run_until(api.bot(), async {}).await.unwrap();
    assert!(api
        .requests()
        .iter()
        .all(|request| request.api_method() != "setMyCommands"));

    let log: Log = Arc::default();
    let errors = log.clone();
    Dispatcher::new()
        .on_error(move |error| record(&errors, error.to_string()))
        .on_command("Bad Name", "Start", |_, _| async { Ok(()) })
        .set_commands()
        .run_until(api.bot(), async {})
        .await
        .unwrap();
    assert_eq!(
        *log.lock().unwrap(),
        ["the Bot API refused: Bad Request: command is invalid (400)"]
    );
}
