//! Routing updates to dispatchers by a key.

mod common;

use std::sync::{Arc, Mutex};

use common::*;
use serde_json::json;
use tg_botapi::dispatcher::{filters, BoxError, Context, Dispatcher, Router, StopPropagation};
use tg_botapi::types::Update;

type Log = Arc<Mutex<Vec<String>>>;

fn ctx(api: &FakeApi) -> Context {
    Context {
        bot: api.bot(),
        me: Arc::new(
            serde_json::from_value(json!({"id": 42, "is_bot": true, "first_name": "Bot", "username": "bot"})).unwrap(),
        ),
    }
}

fn text(chat_kind: &str, text: &str) -> Update {
    serde_json::from_value(json!({
        "update_id": 1,
        "message": {
            "message_id": 1,
            "from": user(5, "Ada"),
            "chat": {"id": 5, "type": chat_kind, "title": "Chat"},
            "date": 0,
            "text": text,
        }
    }))
    .unwrap()
}

fn noting(log: &Log, name: &'static str) -> Dispatcher {
    let log = log.clone();
    Dispatcher::new().on_message(filters::all(), move |_, message| {
        let log = log.clone();
        async move {
            log.lock().unwrap().push(format!("{name}: {}", message.text.unwrap()));
            Ok(())
        }
    })
}

fn by_kind(_: &Context, update: &Update) -> Option<String> {
    let kind = update.chat()?.kind.clone();
    (kind != "channel").then_some(kind)
}

#[tokio::test]
async fn updates_go_to_their_route() {
    let api = FakeApi::start(|_| ok(json!(true))).await;
    let ctx = ctx(&api);
    let log: Log = Arc::default();
    let after = log.clone();
    let router = Router::new(by_kind)
        .route("private", noting(&log, "private"))
        .route("group", noting(&log, "group"))
        .otherwise(noting(&log, "otherwise"));
    let dispatcher = Dispatcher::new()
        .router(router)
        .group(1)
        .on_message(filters::all(), move |_, _| {
            let log = after.clone();
            async move {
                log.lock().unwrap().push("after".into());
                Ok(())
            }
        });
    dispatcher.dispatch(&ctx, &text("private", "a")).await;
    dispatcher.dispatch(&ctx, &text("group", "b")).await;
    // A key without a route, and no key.
    dispatcher.dispatch(&ctx, &text("supergroup", "c")).await;
    dispatcher.dispatch(&ctx, &text("channel", "d")).await;
    assert_eq!(
        *log.lock().unwrap(),
        [
            "private: a",
            "after",
            "group: b",
            "after",
            "otherwise: c",
            "after",
            "otherwise: d",
            "after"
        ]
    );
}

#[tokio::test]
async fn without_a_route_the_group_goes_on() {
    let api = FakeApi::start(|_| ok(json!(true))).await;
    let ctx = ctx(&api);
    let log: Log = Arc::default();
    let l = log.clone();
    let dispatcher = Dispatcher::new()
        .router(Router::new(by_kind).route("private", noting(&log, "private")))
        // The same group: it gets what the router has no route for.
        .on_message(filters::all(), move |_, message| {
            let log = l.clone();
            async move {
                log.lock()
                    .unwrap()
                    .push(format!("same group: {}", message.text.unwrap()));
                Ok(())
            }
        });
    dispatcher.dispatch(&ctx, &text("private", "a")).await;
    dispatcher.dispatch(&ctx, &text("group", "b")).await;
    dispatcher.dispatch(&ctx, &text("channel", "c")).await;
    assert_eq!(*log.lock().unwrap(), ["private: a", "same group: b", "same group: c"]);
}

#[tokio::test]
async fn a_route_has_its_own_groups_and_errors() {
    let api = FakeApi::start(|_| ok(json!(true))).await;
    let ctx = ctx(&api);
    let log: Log = Arc::default();
    let errors: Log = Arc::default();
    let (e, l1, l2, l3) = (errors.clone(), log.clone(), log.clone(), log.clone());
    let route = Dispatcher::new()
        .on_message(filters::contains("fail"), |_, _| async {
            Err::<(), BoxError>("broken".into())
        })
        .on_message(filters::contains("stop"), |_, _| async {
            Err::<(), BoxError>(StopPropagation.into())
        })
        .group(1)
        .on_message(filters::all(), move |_, message| {
            let log = l1.clone();
            async move {
                log.lock().unwrap().push(format!("route 1: {}", message.text.unwrap()));
                Ok(())
            }
        })
        .on_error(move |error| e.lock().unwrap().push(error.to_string()))
        .on_command("help", "How it works", move |_, _| {
            let log = l2.clone();
            async move {
                log.lock().unwrap().push("help".into());
                Ok(())
            }
        })
        .on_inline_query(filters::all(), |_, _| async { Ok(()) });
    let dispatcher = Dispatcher::new()
        .router(Router::new(|_, _| Some("all".into())).route("all", route))
        .group(5)
        .on_message(filters::all(), move |_, _| {
            let log = l3.clone();
            async move {
                log.lock().unwrap().push("after".into());
                Ok(())
            }
        });
    // What the route handles is asked for, and its commands are set.
    assert!(dispatcher.allowed_updates().contains(&"inline_query".to_owned()));
    assert_eq!(dispatcher.commands()[0].command, "help");

    dispatcher.dispatch(&ctx, &text("private", "fail")).await;
    // Stopped within the route, but the dispatcher it is in goes on.
    dispatcher.dispatch(&ctx, &text("private", "stop")).await;
    assert_eq!(*errors.lock().unwrap(), ["broken"]);
    assert_eq!(*log.lock().unwrap(), ["route 1: fail", "after", "after"]);
}
