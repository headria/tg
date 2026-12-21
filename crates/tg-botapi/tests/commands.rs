//! Command menus by scope and language, and matching their commands.

mod common;

use std::sync::Arc;

use common::*;
use serde_json::{json, Value};
use tg_botapi::commands::{CommandGroup, MenuCommand};
use tg_botapi::dispatcher::{Context, Dispatcher, Router};
use tg_botapi::types::{
    BotCommandScopeAllChatAdministrators, BotCommandScopeAllPrivateChats, BotCommandScopeChat,
    BotCommandScopeChatMember, ChatId, Message,
};

fn group() -> CommandGroup {
    CommandGroup::new()
        .command(MenuCommand::new("start", "Start the bot").localize("de", "starten", "Bot starten"))
        .command(MenuCommand::new("help", "Help").scope(BotCommandScopeAllPrivateChats::new()))
        .command(MenuCommand::new("ban", "Ban someone").scope(BotCommandScopeAllChatAdministrators::new()))
        .command(
            MenuCommand::new("secret", "Only here").scope(BotCommandScopeChat::new(ChatId::Username("@Club".into()))),
        )
        .command(MenuCommand::new("mine", "Only Ada, here").scope(BotCommandScopeChatMember::new(ChatId::Id(-9), 5)))
}

fn context() -> Context {
    let me = serde_json::from_value(json!({"id": 42, "is_bot": true, "first_name": "Echo", "username": "echo_bot"}))
        .unwrap();
    Context {
        bot: tg_botapi::Bot::new(TOKEN),
        me: Arc::new(me),
    }
}

fn message(chat: Value, from: i64, text: &str) -> Message {
    serde_json::from_value(json!({"message_id": 1, "date": 0, "chat": chat, "from": user(from, "Ada"), "text": text}))
        .unwrap()
}

#[test]
fn commands_match_by_any_name_where_they_are_listed() {
    let (group, ctx) = (group(), context());
    let private = json!({"id": 5, "type": "private", "first_name": "Ada"});
    let club = json!({"id": -9, "type": "supergroup", "title": "Club", "username": "club"});
    let other = json!({"id": -7, "type": "group", "title": "Other"});
    let matched = |chat: &Value, from: i64, text: &str| {
        group
            .matching(&message(chat.clone(), from, text), Some("echo_bot"))
            .map(MenuCommand::name)
    };
    assert_eq!(matched(&private, 5, "/start"), Some("start"));
    assert_eq!(matched(&private, 5, "/STARTEN@Echo_Bot now"), Some("start"));
    assert_eq!(matched(&private, 5, "/start@other_bot"), None);
    assert_eq!(matched(&private, 5, "/help"), Some("help"));
    assert_eq!(matched(&club, 5, "/help"), None);
    assert_eq!(matched(&club, 5, "/ban"), Some("ban"));
    assert_eq!(matched(&private, 5, "/ban"), None);
    assert_eq!(matched(&club, 6, "/secret"), Some("secret"));
    assert_eq!(matched(&other, 6, "/secret"), None);
    assert_eq!(matched(&club, 5, "/mine"), Some("mine"));
    assert_eq!(matched(&club, 6, "/mine"), None);
    assert_eq!(matched(&other, 5, "/mine"), None);
    assert_eq!(matched(&private, 5, "start"), None);

    let start = group.filter("start");
    assert!(start.check(&message(private.clone(), 5, "/starten"), &ctx));
    assert!(!start.check(&message(private.clone(), 5, "/help"), &ctx));
    assert!(!group
        .filter("nothing")
        .check(&message(private.clone(), 5, "/start"), &ctx));
    assert!(group.any().check(&message(private.clone(), 5, "/help"), &ctx));
    assert!(!group.any().check(&message(private.clone(), 5, "/weather"), &ctx));

    let not_found = group.not_found();
    assert!(not_found.check(&message(private.clone(), 5, "/strat"), &ctx));
    assert!(
        not_found.check(&message(club.clone(), 5, "/help"), &ctx),
        "not listed in groups"
    );
    assert!(!not_found.check(&message(private.clone(), 5, "/start"), &ctx));
    assert!(!not_found.check(&message(private.clone(), 5, "/strat@other_bot"), &ctx));
    assert!(!not_found.check(&message(private.clone(), 5, "hello"), &ctx));
    assert_eq!(group.suggest("/strat", Some("de")), Some("starten"));

    // A bot without a username takes no command that names a bot.
    let nameless = Context {
        bot: ctx.bot.clone(),
        me: Arc::new(serde_json::from_value(json!({"id": 42, "is_bot": true, "first_name": "Echo"})).unwrap()),
    };
    assert!(group
        .matching(&message(private.clone(), 5, "/start@echo_bot"), None)
        .is_none());
    assert!(!not_found.check(&message(private.clone(), 5, "/strat@echo_bot"), &nameless));
    assert!(not_found.check(&message(private.clone(), 5, "/strat"), &nameless));

    let bang = group.clone().prefixes(&["!"]);
    assert!(bang.matching(&message(private.clone(), 5, "!start"), None).is_some());
    assert!(bang.matching(&message(private, 5, "/start"), None).is_none());
}

#[tokio::test]
async fn every_menu_is_set_as_the_bot_starts() {
    let api = FakeApi::start(|request| match request.api_method() {
        "getMe" => ok(json!({"id": 42, "is_bot": true, "first_name": "Echo", "username": "echo_bot"})),
        "setMyCommands" => ok(json!(true)),
        "getUpdates" => ok(json!([])),
        other => panic!("{other}"),
    })
    .await;
    Dispatcher::new()
        .command_group(group())
        .run_until(api.bot(), async {})
        .await
        .unwrap();
    let set: Vec<Value> = api
        .requests()
        .into_iter()
        .filter(|request| request.api_method() == "setMyCommands")
        .map(|request| request.json())
        .collect();
    let shape: Vec<(Value, Value, Vec<String>)> = set
        .iter()
        .map(|call| {
            let names = call["commands"].as_array().unwrap().iter();
            (
                call["scope"]["type"].clone(),
                call["language_code"].clone(),
                names.map(|c| c["command"].as_str().unwrap().to_owned()).collect(),
            )
        })
        .collect();
    let names = |names: &[&str]| names.iter().map(|name| (*name).to_owned()).collect::<Vec<_>>();
    assert_eq!(
        shape,
        [
            (json!("default"), Value::Null, names(&["start"])),
            (json!("default"), json!("de"), names(&["starten"])),
            (json!("all_private_chats"), Value::Null, names(&["help"])),
            (json!("all_chat_administrators"), Value::Null, names(&["ban"])),
            (json!("chat"), Value::Null, names(&["secret"])),
            (json!("chat_member"), Value::Null, names(&["mine"])),
        ]
    );
    assert_eq!(set[1]["commands"][0]["description"], "Bot starten");
    assert_eq!(set[4]["scope"]["chat_id"], "@Club");
    assert_eq!(
        (&set[5]["scope"]["chat_id"], &set[5]["scope"]["user_id"]),
        (&json!(-9), &json!(5))
    );
}

#[tokio::test]
async fn setting_menus_stops_at_the_first_refusal() {
    let api = FakeApi::start(|request| match request.json()["scope"]["type"].as_str() {
        Some("all_private_chats") => error(400, "Bad Request: BOT_COMMAND_INVALID"),
        _ => ok(json!(true)),
    })
    .await;
    let error = group().set(&api.bot()).await.unwrap_err();
    assert!(error.to_string().contains("BOT_COMMAND_INVALID"), "{error}");
    assert_eq!(api.requests().len(), 3);
}

#[tokio::test]
async fn a_routes_menus_are_set_too() {
    let api = FakeApi::start(|request| match request.api_method() {
        "getMe" => ok(json!({"id": 42, "is_bot": true, "first_name": "Echo", "username": "echo_bot"})),
        "setMyCommands" => ok(json!(true)),
        "getUpdates" => ok(json!([])),
        other => panic!("{other}"),
    })
    .await;
    let route = Dispatcher::new().command_group(CommandGroup::new().command(MenuCommand::new("routed", "Routed")));
    Dispatcher::new()
        .router(Router::new(|_, _| Some("all".into())).route("all", route))
        .run_until(api.bot(), async {})
        .await
        .unwrap();
    let set = api.last();
    assert_eq!(set.api_method(), "setMyCommands");
    assert_eq!(set.json()["commands"][0]["command"], "routed");
}
