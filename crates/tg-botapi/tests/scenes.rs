//! Wizards whose place is kept in session storage.

mod common;

use std::sync::{Arc, Mutex};

use common::*;
use serde_json::json;
use tg_botapi::dispatcher::{filters, BoxError, Context, Dispatcher};
use tg_botapi::scenes::{SceneState, Scenes, Wizard};
use tg_botapi::session::{FileStorage, MemoryStorage, Storage};
use tg_botapi::types::Update;

type Log = Arc<Mutex<Vec<String>>>;

fn context() -> Context {
    let me = serde_json::from_value(json!({"id": 42, "is_bot": true, "first_name": "Echo", "username": "echo_bot"}))
        .unwrap();
    Context {
        bot: tg_botapi::Bot::new(TOKEN),
        me: Arc::new(me),
    }
}

fn text_from(id: i64, chat: i64, from: i64, text: &str) -> Update {
    serde_json::from_value(json!({"update_id": id, "message": {
        "message_id": id, "date": 0, "chat": {"id": chat, "type": "supergroup", "title": "Chat"},
        "from": user(from, "Ada"), "text": text,
    }}))
    .unwrap()
}

fn text(id: i64, text: &str) -> Update {
    text_from(id, -9, 5, text)
}

fn said(update: &Update) -> String {
    update.message.as_ref().and_then(|m| m.text.clone()).unwrap_or_default()
}

/// A wizard that asks for a name and an age, going back on "back", and
/// leaving on "cancel".
fn signup(log: &Log) -> Wizard {
    let (l0, l1, l2, leaving) = (log.clone(), log.clone(), log.clone(), log.clone());
    Wizard::new("signup")
        .step(move |step, update| {
            let log = l0.clone();
            async move {
                log.lock().unwrap().push(format!("ask name ({})", said(&update)));
                step.next();
                Ok(())
            }
        })
        .step(move |step, update| {
            let log = l1.clone();
            async move {
                let text = said(&update);
                if text == "cancel" {
                    step.leave();
                } else if text.is_empty() {
                    log.lock().unwrap().push("a name, please".into());
                } else {
                    step.set("name", &text)?;
                    log.lock().unwrap().push("ask age".into());
                    step.next();
                }
                Ok(())
            }
        })
        .step(move |step, update| {
            let log = l2.clone();
            async move {
                match said(&update).as_str() {
                    "back" => step.back(),
                    "again" => step.select(0),
                    "help" => step.enter("help"),
                    "boom" => return Err("the step failed".into()),
                    age => {
                        let name: String = step.get("name").unwrap();
                        log.lock()
                            .unwrap()
                            .push(format!("{name} is {age} (step {})", step.index()));
                        step.next();
                    }
                }
                Ok(())
            }
        })
        .on_leave(move |step, _| {
            let log = leaving.clone();
            async move {
                log.lock()
                    .unwrap()
                    .push(format!("left with {}", serde_json::Value::Object(step.data())));
                Ok(())
            }
        })
}

fn help(log: &Log) -> Wizard {
    let log = log.clone();
    Wizard::new("help").step(move |step, update| {
        let log = log.clone();
        async move {
            log.lock().unwrap().push(format!("help for {}", said(&update)));
            step.leave();
            Ok(())
        }
    })
}

fn dispatcher<S: Storage<SceneState>>(scenes: &Scenes<S>, log: &Log, errors: &Log) -> Dispatcher {
    let (entering, others, errors) = (scenes.clone(), log.clone(), errors.clone());
    Dispatcher::new()
        .on_error(move |error| errors.lock().unwrap().push(error.to_string()))
        .scenes(scenes)
        .on_message(filters::command(&["signup"]), move |ctx, message| {
            let scenes = entering.clone();
            async move { scenes.enter(&ctx, message, "signup").await }
        })
        .on_message(filters::all(), move |_, message| {
            let log = others.clone();
            async move {
                log.lock()
                    .unwrap()
                    .push(format!("other: {}", message.text.unwrap_or_default()));
                Ok::<(), BoxError>(())
            }
        })
}

async fn send(dispatcher: &Dispatcher, updates: &[Update]) {
    let ctx = context();
    for update in updates {
        dispatcher.dispatch(&ctx, update).await;
    }
}

#[tokio::test]
async fn a_wizard_takes_its_users_messages_step_by_step() {
    let (log, errors): (Log, Log) = Default::default();
    let scenes = Scenes::new(MemoryStorage::new())
        .wizard(signup(&log))
        .wizard(help(&log));
    let dispatcher = dispatcher(&scenes, &log, &errors);
    send(
        &dispatcher,
        &[
            text(1, "hello"),
            text(2, "/signup"),
            text_from(3, -9, 6, "someone else"),
            text_from(4, -7, 5, "another chat"),
            text(5, "Ada"),
            text(6, "back"),
            text(7, "Grace"),
            text(8, "36"),
            text(9, "after"),
        ],
    )
    .await;
    assert_eq!(
        *log.lock().unwrap(),
        [
            "other: hello",
            "ask name (/signup)",
            "other: someone else",
            "other: another chat",
            "ask age",
            "ask age",
            "Grace is 36 (step 2)",
            r#"left with {"name":"Grace"}"#,
            "other: after",
        ]
    );
    assert!(errors.lock().unwrap().is_empty());
    assert!(scenes.sessions().storage().is_empty(), "a finished wizard is forgotten");
}

#[tokio::test]
async fn steps_jump_leave_enter_and_fail() {
    let (log, errors): (Log, Log) = Default::default();
    let scenes = Scenes::new(MemoryStorage::new())
        .wizard(signup(&log))
        .wizard(help(&log));
    let dispatcher = dispatcher(&scenes, &log, &errors);
    send(&dispatcher, &[text(1, "/signup"), text(2, "Ada")]).await;
    assert_eq!(scenes.current(&text(0, "")).await.unwrap(), Some(("signup".into(), 2)));

    send(&dispatcher, &[text(3, "again")]).await;
    assert_eq!(scenes.current(&text(0, "")).await.unwrap(), Some(("signup".into(), 0)));
    send(&dispatcher, &[text(4, "x"), text(5, "Ada"), text(6, "boom")]).await;
    assert_eq!(*errors.lock().unwrap(), ["the step failed"]);
    // A failed step stays where it was, and the update went no further.
    assert_eq!(scenes.current(&text(0, "")).await.unwrap(), Some(("signup".into(), 2)));
    assert!(!log.lock().unwrap().iter().any(|entry| entry == "other: boom"));

    log.lock().unwrap().clear();
    send(&dispatcher, &[text(7, "help"), text(8, "next")]).await;
    assert_eq!(
        *log.lock().unwrap(),
        [r#"left with {"name":"Ada"}"#, "help for help", "other: next"]
    );
    assert_eq!(scenes.current(&text(0, "")).await.unwrap(), None);

    log.lock().unwrap().clear();
    send(&dispatcher, &[text(9, "/signup"), text(10, "cancel"), text(11, "free")]).await;
    assert_eq!(
        *log.lock().unwrap(),
        ["ask name (/signup)", "left with {}", "other: free"]
    );

    // Leaving from outside, and entering again over a wizard going on.
    log.lock().unwrap().clear();
    let ctx = context();
    send(&dispatcher, &[text(12, "/signup"), text(13, "Ada")]).await;
    scenes.enter(&ctx, &text(14, "again"), "signup").await.unwrap();
    scenes.leave(&ctx, &text(15, "")).await.unwrap();
    scenes.leave(&ctx, &text(16, "")).await.unwrap();
    assert_eq!(
        *log.lock().unwrap(),
        [
            "ask name (/signup)",
            "ask age",
            r#"left with {"name":"Ada"}"#,
            "ask name (again)",
            "left with {}",
        ]
    );
    let nowhere: Update = serde_json::from_value(
        json!({"update_id": 1, "inline_query": {"id": "i", "from": user(5, "Ada"), "query": "", "offset": ""}}),
    )
    .unwrap();
    assert!(scenes.enter(&ctx, &nowhere, "signup").await.is_err());
    assert_eq!(scenes.current(&nowhere).await.unwrap(), None);
}

#[tokio::test]
async fn wizards_go_on_after_a_restart() {
    let directory = std::env::temp_dir().join(format!("tg-botapi-scenes-{}", std::process::id()));
    let (log, errors): (Log, Log) = Default::default();
    {
        let scenes = Scenes::new(FileStorage::new(&directory)).wizard(signup(&log));
        send(
            &dispatcher(&scenes, &log, &errors),
            &[text(1, "/signup"), text(2, "Ada")],
        )
        .await;
    }
    let scenes = Scenes::new(FileStorage::new(&directory)).wizard(signup(&log));
    send(&dispatcher(&scenes, &log, &errors), &[text(3, "36")]).await;
    assert_eq!(log.lock().unwrap()[2], "Ada is 36 (step 2)");
    std::fs::remove_dir_all(&directory).unwrap();

    // A wizard that is no longer there lets its users go.
    let storage = MemoryStorage::new();
    let state = SceneState {
        scene: Some("gone".into()),
        step: 1,
        ..SceneState::default()
    };
    storage.write("-9/5", &state).await.unwrap();
    let scenes = Scenes::new(storage);
    log.lock().unwrap().clear();
    send(&dispatcher(&scenes, &log, &errors), &[text(4, "free")]).await;
    assert_eq!(*log.lock().unwrap(), ["other: free"]);
    assert!(scenes.sessions().storage().is_empty());
}

#[tokio::test]
async fn wizards_entering_each_other_are_stopped() {
    let (log, errors): (Log, Log) = Default::default();
    let ping = Wizard::new("ping").step(|step, _| async move {
        step.enter("pong");
        Ok(())
    });
    let pong = Wizard::new("pong").step(|step, _| async move {
        step.enter("ping");
        Ok(())
    });
    let scenes = Scenes::new(MemoryStorage::new()).wizard(ping).wizard(pong);
    let error = scenes.enter(&context(), &text(1, "go"), "ping").await.unwrap_err();
    assert!(error.to_string().contains("too many"), "{error}");
    assert!(errors.lock().unwrap().is_empty() && log.lock().unwrap().is_empty());
}

#[tokio::test]
async fn button_presses_leaving_and_entering_nothing() {
    let (log, errors): (Log, Log) = Default::default();
    let steps = log.clone();
    let wizard = Wizard::new("buttons")
        .step(|step, _| async move {
            step.next();
            Ok(())
        })
        .step(move |step, update| {
            let log = steps.clone();
            async move {
                match update.callback_query {
                    Some(query) => log
                        .lock()
                        .unwrap()
                        .push(format!("pressed {}", query.data.unwrap_or_default())),
                    None if said(&update) == "elsewhere" => step.enter("missing"),
                    None => step.leave(),
                }
                Ok(())
            }
        })
        .on_leave(|_, _| async { Err("could not say goodbye".into()) });
    let scenes = Scenes::new(MemoryStorage::new()).wizard(wizard).wizard(help(&log));
    let dispatcher = dispatcher(&scenes, &log, &errors);
    let ctx = context();
    scenes.enter(&ctx, &text(1, "go"), "buttons").await.unwrap();
    let press: Update = serde_json::from_value(json!({"update_id": 2, "callback_query": {
        "id": "q", "from": user(5, "Ada"), "chat_instance": "c", "data": "yes",
        "message": {"message_id": 1, "date": 0, "chat": {"id": -9, "type": "supergroup", "title": "Chat"}},
    }}))
    .unwrap();
    send(&dispatcher, &[press]).await;
    assert_eq!(*log.lock().unwrap(), ["pressed yes"]);

    // Leaving fails in its handler: reported, and left all the same.
    send(&dispatcher, &[text(3, "bye")]).await;
    assert_eq!(*errors.lock().unwrap(), ["could not say goodbye"]);
    assert_eq!(scenes.current(&text(0, "")).await.unwrap(), None);
    assert!(!log.lock().unwrap().iter().any(|entry| entry.starts_with("other")));

    // Entering a wizard that isn't there: the update was taken, and that's all.
    errors.lock().unwrap().clear();
    scenes.enter(&ctx, &text(4, "go"), "buttons").await.unwrap();
    send(&dispatcher, &[text(5, "elsewhere"), text(6, "free")]).await;
    assert_eq!(*errors.lock().unwrap(), ["could not say goodbye"]);
    assert_eq!(log.lock().unwrap().last().unwrap(), "other: free");
    assert!(!log.lock().unwrap().iter().any(|entry| entry == "other: elsewhere"));

    // A wizard over at once is forgotten at once.
    scenes.enter(&ctx, &text(7, "now"), "help").await.unwrap();
    assert!(scenes.sessions().storage().is_empty());
}

#[tokio::test]
async fn entering_fails_or_finds_nothing() {
    let (log, errors): (Log, Log) = Default::default();
    let wizard = Wizard::new("door")
        .step(|step, _| async move {
            step.next();
            Ok(())
        })
        .step(|step, update| async move {
            if said(&update) == "nowhere" {
                step.enter("missing");
                Ok(())
            } else {
                step.enter("help");
                Err("the door is stuck".into())
            }
        });
    let scenes = Scenes::new(MemoryStorage::new()).wizard(wizard).wizard(help(&log));
    let dispatcher = dispatcher(&scenes, &log, &errors);
    assert_eq!(dispatcher.allowed_updates(), ["callback_query", "message"]);
    let ctx = context();

    scenes.enter(&ctx, &text(1, "go"), "door").await.unwrap();
    send(&dispatcher, &[text(2, "push")]).await;
    // Failed: no wizard entered, and still at the door.
    assert_eq!(*errors.lock().unwrap(), ["the door is stuck"]);
    assert_eq!(scenes.current(&text(0, "")).await.unwrap(), Some(("door".into(), 1)));
    assert!(log.lock().unwrap().is_empty());

    send(&dispatcher, &[text(3, "nowhere"), text(4, "free")]).await;
    assert_eq!(*log.lock().unwrap(), ["other: free"]);
    assert_eq!(errors.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn a_command_in_the_first_group_goes_before_wizards() {
    let (log, errors): (Log, Log) = Default::default();
    let scenes = Scenes::new(MemoryStorage::new()).wizard(signup(&log));
    let leaving = scenes.clone();
    let dispatcher = dispatcher(&scenes, &log, &errors).group(i32::MIN).on_message(
        filters::command(&["cancel"]),
        move |ctx, message| {
            let scenes = leaving.clone();
            async move {
                scenes.leave(&ctx, &message).await?;
                Err(tg_botapi::dispatcher::StopPropagation.into())
            }
        },
    );
    send(&dispatcher, &[text(1, "/signup"), text(2, "/cancel"), text(3, "free")]).await;
    assert_eq!(
        *log.lock().unwrap(),
        ["ask name (/signup)", "left with {}", "other: free"]
    );
}
