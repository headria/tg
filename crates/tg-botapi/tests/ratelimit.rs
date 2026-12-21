//! Rate limiting in the dispatcher: what gets through, who is told, and
//! what still sees every update.

mod common;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::*;
use serde_json::json;
use tg_botapi::dispatcher::{filters, BoxError, Context, Dispatcher};
use tg_botapi::members::ChatMembers;
use tg_botapi::ratelimit::RateLimiter;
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

fn message(id: i64, from: i64, chat: i64) -> Update {
    serde_json::from_value(json!({
        "update_id": id,
        "message": {
            "message_id": id,
            "from": user(from, "Ada"),
            "chat": {"id": chat, "type": "supergroup", "title": "Club"},
            "date": 1_700_000_000,
            "text": format!("m{id}"),
        }
    }))
    .unwrap()
}

fn post(id: i64) -> Update {
    serde_json::from_value(json!({
        "update_id": id,
        "channel_post": {
            "message_id": id,
            "chat": {"id": -100, "type": "channel", "title": "News"},
            "date": 1_700_000_000,
            "text": "post",
        }
    }))
    .unwrap()
}

fn joined(user_id: i64) -> Update {
    serde_json::from_value(json!({
        "update_id": 99,
        "chat_member": {
            "chat": {"id": -9, "type": "supergroup", "title": "Club"},
            "from": user(user_id, "Ada"),
            "date": 1_700_000_000,
            "old_chat_member": {"status": "left", "user": user(user_id, "Ada")},
            "new_chat_member": {"status": "member", "user": user(user_id, "Ada")},
        }
    }))
    .unwrap()
}

fn dispatcher(limiter: RateLimiter, log: &Log) -> Dispatcher {
    let (messages, posts) = (log.clone(), log.clone());
    Dispatcher::new()
        .rate_limit(limiter)
        .on_message(filters::all(), move |_, message| {
            let log = messages.clone();
            async move {
                log.lock().unwrap().push(message.text.unwrap());
                Ok(())
            }
        })
        .on_channel_post(filters::all(), move |_, _| {
            let log = posts.clone();
            async move {
                log.lock().unwrap().push("post".into());
                Ok(())
            }
        })
}

#[tokio::test]
async fn too_many_from_one_sender_are_dropped() {
    let api = FakeApi::start(|_| ok(json!(true))).await;
    let ctx = ctx(&api);
    let log: Log = Arc::default();
    let told: Log = Arc::default();
    let t = told.clone();
    let limiter = RateLimiter::new(2, Duration::from_secs(60)).on_exceeded(move |_, update| {
        let told = t.clone();
        async move {
            told.lock().unwrap().push(update.update_id.to_string());
            Ok(())
        }
    });
    let dispatcher = dispatcher(limiter, &log);
    for id in 1..=4 {
        dispatcher.dispatch(&ctx, &message(id, 5, -9)).await;
    }
    // Another user, in the same chat, and a post with no sender.
    dispatcher.dispatch(&ctx, &message(5, 6, -9)).await;
    for id in 6..=8 {
        dispatcher.dispatch(&ctx, &post(id)).await;
    }
    assert_eq!(*log.lock().unwrap(), ["m1", "m2", "m5", "post", "post", "post"]);
    // Told once, of the first one over.
    assert_eq!(*told.lock().unwrap(), ["3"]);
}

#[tokio::test]
async fn limits_can_go_by_chat_and_errors_are_reported() {
    let api = FakeApi::start(|_| ok(json!(true))).await;
    let ctx = ctx(&api);
    let log: Log = Arc::default();
    let errors: Log = Arc::default();
    let e = errors.clone();
    let limiter = RateLimiter::new(1, Duration::from_secs(60))
        .key(|update| update.chat().map(|chat| chat.id))
        .on_exceeded(|_, _| async { Err::<(), BoxError>("can't tell them".into()) });
    let dispatcher = dispatcher(limiter, &log).on_error(move |error| e.lock().unwrap().push(error.to_string()));
    dispatcher.dispatch(&ctx, &message(1, 5, -9)).await;
    dispatcher.dispatch(&ctx, &message(2, 6, -9)).await;
    dispatcher.dispatch(&ctx, &message(3, 6, -10)).await;
    dispatcher.dispatch(&ctx, &message(4, 7, -9)).await;
    assert_eq!(*log.lock().unwrap(), ["m1", "m3"]);
    assert_eq!(*errors.lock().unwrap(), ["can't tell them"]);
}

#[tokio::test]
async fn watchers_see_what_is_dropped() {
    let api = FakeApi::start(|_| ok(json!(true))).await;
    let ctx = ctx(&api);
    let log: Log = Arc::default();
    let members = ChatMembers::new();
    let dispatcher = dispatcher(RateLimiter::new(1, Duration::from_secs(60)), &log).chat_members(&members);
    dispatcher.dispatch(&ctx, &message(1, 7, -9)).await;
    // Over the limit for the handlers, but kept all the same.
    dispatcher.dispatch(&ctx, &joined(7)).await;
    assert!(members.cached(-9, 7).await.unwrap().is_some());
    assert_eq!(*log.lock().unwrap(), ["m1"]);
}
