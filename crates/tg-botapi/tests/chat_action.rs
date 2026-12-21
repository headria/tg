//! Chat actions kept up while a request or other work goes on.

mod common;

use std::time::Duration;

use common::*;
use serde_json::{json, Value};
use tg_botapi::methods::SendChatAction;
use tg_botapi::InputFile;

fn actions(api: &FakeApi) -> Vec<Value> {
    api.requests()
        .into_iter()
        .filter(|request| request.api_method() == "sendChatAction")
        .map(|request| request.json())
        .collect()
}

#[tokio::test]
async fn an_action_repeats_until_dropped() {
    let api = FakeApi::start(|_| ok(json!(true))).await;
    let mut action = SendChatAction::new(7, "typing");
    action.message_thread_id = Some(3);
    let typing = api.bot().keep_chat_action_every(action, Duration::from_millis(40));
    tokio::time::sleep(Duration::from_millis(150)).await;
    drop(typing);
    let sent = actions(&api);
    assert!((3..=5).contains(&sent.len()), "{}", sent.len());
    assert!(sent
        .iter()
        .all(|action| action["chat_id"] == 7 && action["action"] == "typing" && action["message_thread_id"] == 3));
    tokio::time::sleep(Duration::from_millis(120)).await;
    assert_eq!(actions(&api).len(), sent.len());
}

#[tokio::test]
async fn a_request_shows_its_action_while_it_is_sent() {
    let api = FakeApi::start(|request| match request.api_method() {
        "sendChatAction" => ok(json!(true)),
        "sendDocument" if request.json()["caption"] == "slow" => (HANG, Value::Null),
        "sendDocument" => ok(message(10, 7, "")),
        "getMe" => ok(user(42, "Echo")),
        other => panic!("{other}"),
    })
    .await;
    let bot = api.bot();
    bot.send_document(7, InputFile::file_id("a"))
        .send_with_action()
        .await
        .unwrap();
    let sent = actions(&api);
    assert_eq!(sent.len(), 1);
    assert_eq!(
        (&sent[0]["chat_id"], &sent[0]["action"]),
        (&json!(7), &json!("upload_document"))
    );

    // One that takes long repeats it, and stops when it ends.
    let slow = bot
        .send_document(7, InputFile::file_id("b"))
        .caption("slow")
        .send_with_action_every(Duration::from_millis(40));
    assert!(tokio::time::timeout(Duration::from_millis(150), slow).await.is_err());
    let repeated = actions(&api).len();
    assert!((3..=6).contains(&repeated), "{repeated}");
    tokio::time::sleep(Duration::from_millis(120)).await;
    assert_eq!(actions(&api).len(), repeated);

    // A method that sends nothing slow is just sent.
    bot.get_me().send_with_action().await.unwrap();
    assert_eq!(actions(&api).len(), repeated);
}
