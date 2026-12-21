//! Menus: drawn, pressed, and moved between.

mod common;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use common::*;
use serde_json::{json, Value};
use tg_botapi::dispatcher::{filters, Context, Dispatcher};
use tg_botapi::menu::{Menu, Menus};
use tg_botapi::types::{CallbackQuery, Update};

type Log = Arc<Mutex<Vec<String>>>;

fn menus(log: &Log, alerts: &Arc<AtomicBool>) -> Menus {
    let (l1, l2, l3) = (log.clone(), log.clone(), log.clone());
    let (shown, toggled) = (alerts.clone(), alerts.clone());
    Menus::new()
        .menu(
            Menu::new("main")
                .text("Hello", move |press| {
                    let log = l1.clone();
                    async move {
                        log.lock()
                            .unwrap()
                            .push(format!("hello in {} from {}", press.chat(), press.menu()));
                        press.answer("Hello!").await?;
                        Ok(())
                    }
                })
                .submenu("Settings", "settings")
                .row()
                .url("Site", "https://example.com")
                .copy_text("Copy", "text")
                .row()
                .text("Fail", move |_| {
                    let log = l2.clone();
                    async move {
                        log.lock().unwrap().push("fail".into());
                        Err("broken".into())
                    }
                })
                .submenu("Nowhere", "missing"),
        )
        .menu(
            Menu::new("settings")
                .text_with(
                    move |chat| {
                        format!(
                            "Alerts {} for {chat}",
                            if shown.load(Ordering::SeqCst) { "on" } else { "off" }
                        )
                    },
                    move |press| {
                        let (alerts, log) = (toggled.clone(), l3.clone());
                        async move {
                            alerts.fetch_xor(true, Ordering::SeqCst);
                            log.lock().unwrap().push("toggled".into());
                            press.refresh().await?;
                            Ok(())
                        }
                    },
                )
                .row()
                .text("Alert", |press| async move {
                    press.alert("Careful").await?;
                    Ok(())
                })
                .text("Close", |press| async move {
                    press.close().await?;
                    Ok(())
                })
                .back("Back"),
        )
}

fn buttons(markup: &Value) -> Vec<Vec<(String, String)>> {
    markup["inline_keyboard"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            row.as_array()
                .unwrap()
                .iter()
                .map(|button| {
                    let what = ["callback_data", "url"]
                        .iter()
                        .find_map(|key| button[*key].as_str().map(|value| format!("{key}={value}")))
                        .or_else(|| button["copy_text"]["text"].as_str().map(|text| format!("copy={text}")))
                        .unwrap();
                    (button["text"].as_str().unwrap().to_owned(), what)
                })
                .collect()
        })
        .collect()
}

fn main_buttons() -> Vec<Vec<(String, String)>> {
    let b = |label: &str, what: &str| (label.to_owned(), what.to_owned());
    vec![
        vec![
            b("Hello", "callback_data=menu:main/0"),
            b("Settings", "callback_data=menu:main/1"),
        ],
        vec![b("Site", "url=https://example.com"), b("Copy", "copy=text")],
        vec![
            b("Fail", "callback_data=menu:main/4"),
            b("Nowhere", "callback_data=menu:main/5"),
        ],
    ]
}

fn settings_buttons(alerts: &str) -> Vec<Vec<(String, String)>> {
    let b = |label: &str, what: &str| (label.to_owned(), what.to_owned());
    vec![
        vec![b(&format!("Alerts {alerts} for -9"), "callback_data=menu:settings/0")],
        vec![
            b("Alert", "callback_data=menu:settings/1"),
            b("Close", "callback_data=menu:settings/2"),
            b("Back", "callback_data=menu:settings/3"),
        ],
    ]
}

fn press(id: u32, data: &str) -> Update {
    let message =
        json!({"message_id": 77, "date": 0, "chat": {"id": -9, "type": "supergroup", "title": "G"}, "text": "Menu"});
    serde_json::from_value(json!({"update_id": id, "callback_query": {
        "id": format!("q{id}"), "from": user(5, "Ada"), "chat_instance": "c", "message": message, "data": data,
    }}))
    .unwrap()
}

#[test]
fn menus_are_drawn_for_a_chat() {
    let (log, alerts) = (Log::default(), Arc::new(AtomicBool::new(false)));
    let menus = menus(&log, &alerts);
    assert_eq!(
        buttons(&serde_json::to_value(menus.markup("main", -9)).unwrap()),
        main_buttons()
    );
    assert_eq!(
        buttons(&serde_json::to_value(menus.markup("settings", -9)).unwrap()),
        settings_buttons("off")
    );
    alerts.store(true, Ordering::SeqCst);
    assert_eq!(
        buttons(&serde_json::to_value(menus.markup("settings", -9)).unwrap()),
        settings_buttons("on")
    );
}

#[test]
#[should_panic(expected = "no menu with the id \"nope\"")]
fn an_unknown_menu_is_a_mistake() {
    Menus::new().markup("nope", 1);
}

#[test]
#[should_panic(expected = "two menus with the id \"a\"")]
fn ids_are_not_shared() {
    let _ = Menus::new().menu(Menu::new("a")).menu(Menu::new("a"));
}

#[test]
fn ids_fit_in_the_data() {
    for bad in ["", "a/b", &"x".repeat(49)] {
        assert!(std::panic::catch_unwind(|| Menu::new(bad)).is_err(), "{bad:?}");
    }
    let longest = Menu::new("x".repeat(48)).text("t", |_| async { Ok(()) });
    let menus = Menus::new().menu(longest);
    let markup = serde_json::to_value(menus.markup(&"x".repeat(48), 1)).unwrap();
    // "menu:", the id, "/0": room left for a button's place up to 9999
    // in the 64 bytes of callback data.
    assert_eq!(
        markup["inline_keyboard"][0][0]["callback_data"].as_str().unwrap().len(),
        55
    );
}

#[tokio::test]
async fn presses_run_their_buttons_and_move_between_menus() {
    let not_modified = Arc::new(AtomicBool::new(false));
    let refuse = not_modified.clone();
    let api = FakeApi::start(move |request| match request.api_method() {
        "answerCallbackQuery" => ok(json!(true)),
        "editMessageReplyMarkup" if refuse.load(Ordering::SeqCst) => error(
            400,
            "Bad Request: message is not modified: specified new message content and reply markup are exactly the same",
        ),
        "editMessageReplyMarkup" => ok(json!(true)),
        other => panic!("{other}"),
    })
    .await;
    let (log, alerts) = (Log::default(), Arc::new(AtomicBool::new(false)));
    let (l1, l2) = (log.clone(), log.clone());
    let dispatcher = Dispatcher::new()
        .on_error(move |error| l1.lock().unwrap().push(format!("error: {error}")))
        .menus(&menus(&log, &alerts))
        .on_callback_query(filters::all(), move |_, query: CallbackQuery| {
            let log = l2.clone();
            async move {
                log.lock()
                    .unwrap()
                    .push(format!("other: {}", query.data.unwrap_or_default()));
                Ok(())
            }
        });
    assert_eq!(dispatcher.allowed_updates(), ["callback_query"]);
    let ctx = Context {
        bot: api.bot(),
        me: Arc::new(
            serde_json::from_value(json!({"id": 42, "is_bot": true, "first_name": "Bot", "username": "bot"})).unwrap(),
        ),
    };
    let mut seen = 0;
    // Each press: what was asked of the Bot API for it.
    let mut presses = Vec::new();
    for data in [
        "menu:main/0",
        "menu:main/1",
        "menu:settings/0",
        "menu:settings/1",
        "menu:settings/3",
        "menu:main/4",
        "menu:main/5",
        "menu:main/9",
        "menu:nope/0",
        "menu:main",
        "menu:main/x",
        "menu:settings/2",
    ] {
        dispatcher.dispatch(&ctx, &press(presses.len() as u32, data)).await;
        let requests = api.requests();
        let new: Vec<_> = requests[seen..]
            .iter()
            .map(|request| {
                let body = request.json();
                match request.api_method() {
                    "answerCallbackQuery" => {
                        let mut answer = format!("answer {}", body["callback_query_id"].as_str().unwrap());
                        if let Some(text) = body["text"].as_str() {
                            answer += &format!(" {text:?} alert={}", body["show_alert"]);
                        }
                        answer
                    }
                    _ => {
                        assert_eq!(
                            (body["chat_id"].clone(), body["message_id"].clone()),
                            (json!(-9), json!(77))
                        );
                        let rows = buttons(&body["reply_markup"]);
                        if rows == main_buttons() {
                            "edit main".to_owned()
                        } else if rows.is_empty() {
                            "edit closed".to_owned()
                        } else if rows == settings_buttons("on") {
                            "edit settings on".to_owned()
                        } else {
                            assert_eq!(rows, settings_buttons("off"));
                            "edit settings off".to_owned()
                        }
                    }
                }
            })
            .collect();
        seen = requests.len();
        presses.push(new.join(", "));
    }
    assert_eq!(
        presses,
        [
            // Answered by the handler, and not again.
            "answer q0 \"Hello!\" alert=false",
            "edit settings off, answer q1",
            "edit settings on, answer q2",
            "answer q3 \"Careful\" alert=true",
            "edit main, answer q4",
            // Failed, and answered all the same.
            "answer q5",
            // Leads to no menu, or the button is gone: drawn as it is.
            "edit main, answer q6",
            "edit main, answer q7",
            // Not a menu's.
            "",
            "",
            "",
            "edit closed, answer q11",
        ]
    );
    assert_eq!(
        *log.lock().unwrap(),
        [
            "hello in -9 from main",
            "toggled",
            "fail",
            "error: broken",
            "other: menu:nope/0",
            "other: menu:main",
            "other: menu:main/x",
        ]
    );

    // Drawn the same as before: not an error.
    not_modified.store(true, Ordering::SeqCst);
    dispatcher.dispatch(&ctx, &press(20, "menu:main/9")).await;
    assert_eq!(log.lock().unwrap().len(), 7);
    assert_eq!(api.last().api_method(), "answerCallbackQuery");
}

#[tokio::test]
async fn inline_messages_are_edited_by_their_id() {
    let api = FakeApi::start(|_| ok(json!(true))).await;
    let menus = Menus::new()
        .menu(Menu::new("a").submenu("To b", "b").text("Who", |press| async move {
            press.answer(press.chat().to_string()).await?;
            Ok(())
        }))
        .menu(Menu::new("b").back("Back"));
    let dispatcher = Dispatcher::new().menus(&menus);
    let ctx = Context {
        bot: api.bot(),
        me: Arc::new(
            serde_json::from_value(json!({"id": 42, "is_bot": true, "first_name": "Bot", "username": "bot"})).unwrap(),
        ),
    };
    let inline = |data: &str| -> Update {
        serde_json::from_value(json!({"update_id": 1, "callback_query": {
            "id": "q", "from": user(5, "Ada"), "chat_instance": "c", "inline_message_id": "inl", "data": data,
        }}))
        .unwrap()
    };
    dispatcher.dispatch(&ctx, &inline("menu:a/0")).await;
    let edit = api.requests()[0].json();
    assert_eq!(edit["inline_message_id"], "inl");
    assert!(edit.get("chat_id").is_none());
    assert_eq!(
        edit["reply_markup"]["inline_keyboard"][0][0]["callback_data"],
        "menu:b/0"
    );
    dispatcher.dispatch(&ctx, &inline("menu:b/0")).await;
    assert_eq!(
        api.requests()[2].json()["reply_markup"]["inline_keyboard"][0][0]["callback_data"],
        "menu:a/0"
    );
    // Labels are drawn for the user who pressed.
    dispatcher.dispatch(&ctx, &inline("menu:a/1")).await;
    assert_eq!(api.last().json()["text"], "5");
    // Back from a menu that nothing leads to: nothing to edit.
    let lone = Dispatcher::new().menus(&Menus::new().menu(Menu::new("lone").back("Back")));
    let before = api.requests().len();
    lone.dispatch(&ctx, &inline("menu:lone/0")).await;
    let after = api.requests();
    assert_eq!(after.len(), before + 1);
    assert_eq!(after[before].api_method(), "answerCallbackQuery");
}

#[tokio::test]
async fn back_goes_to_the_first_menu_leading_here_and_answers_failing_are_errors() {
    let api = FakeApi::start(|request| match request.api_method() {
        "answerCallbackQuery" => error(400, "Bad Request: query is too old"),
        _ => ok(json!(true)),
    })
    .await;
    let menus = Menus::new()
        .menu(Menu::new("first").submenu("Shared", "shared"))
        .menu(Menu::new("second").submenu("Shared", "shared"))
        .menu(Menu::new("shared").back("Back").text("Quiet", |_| async { Ok(()) }));
    let errors: Log = Arc::default();
    let seen = errors.clone();
    let dispatcher = Dispatcher::new()
        .on_error(move |error| seen.lock().unwrap().push(error.to_string()))
        .menus(&menus);
    let ctx = Context {
        bot: api.bot(),
        me: Arc::new(
            serde_json::from_value(json!({"id": 42, "is_bot": true, "first_name": "Bot", "username": "bot"})).unwrap(),
        ),
    };
    dispatcher.dispatch(&ctx, &press(1, "menu:shared/0")).await;
    let edit = api.requests()[0].json();
    assert_eq!(
        edit["reply_markup"]["inline_keyboard"][0][0]["callback_data"],
        "menu:first/0"
    );
    // The handler did its part; answering it didn't.
    dispatcher.dispatch(&ctx, &press(2, "menu:shared/1")).await;
    assert_eq!(
        *errors.lock().unwrap(),
        ["the Bot API refused: Bad Request: query is too old (400)"; 2]
    );
}
