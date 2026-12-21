//! Chat members kept as their updates come, and looked up when not.

mod common;

use std::sync::{Arc, Mutex};

use common::*;
use serde_json::{json, Value};
use tg_botapi::dispatcher::{filters, BoxError, Context, Dispatcher};
use tg_botapi::members::{key, ChatMembers};
use tg_botapi::session::Storage;
use tg_botapi::types::{ChatMember, Update};

const GROUP: i64 = -100_500;

fn ctx(api: &FakeApi) -> Context {
    Context {
        bot: api.bot(),
        me: Arc::new(
            serde_json::from_value(json!({"id": 42, "is_bot": true, "first_name": "Bot", "username": "bot"})).unwrap(),
        ),
    }
}

fn member(status: &str, user_id: i64) -> Value {
    let mut member = json!({"status": status, "user": user(user_id, "Ada")});
    match status {
        "restricted" => {
            member["is_member"] = json!(true);
            member["until_date"] = json!(0);
        }
        "kicked" => member["until_date"] = json!(0),
        "administrator" => {
            for right in [
                "can_be_edited",
                "is_anonymous",
                "can_manage_chat",
                "can_delete_messages",
                "can_manage_video_chats",
                "can_restrict_members",
                "can_promote_members",
                "can_change_info",
                "can_invite_users",
                "can_post_stories",
                "can_edit_stories",
                "can_delete_stories",
            ] {
                member[right] = json!(false);
            }
        }
        _ => {}
    }
    member
}

fn parse(member: Value) -> ChatMember {
    serde_json::from_value(member).unwrap()
}

fn changed(kind: &str, new: Value) -> Update {
    serde_json::from_value(json!({
        "update_id": 1,
        kind: {
            "chat": {"id": GROUP, "type": "supergroup", "title": "Club"},
            "from": user(9, "Admin"),
            "date": 1_700_000_000,
            "old_chat_member": member("left", 7),
            "new_chat_member": new,
        }
    }))
    .unwrap()
}

fn group_message(from: i64, chat: Value) -> Update {
    serde_json::from_value(json!({
        "update_id": 2,
        "message": {
            "message_id": 5,
            "from": user(from, "Ada"),
            "chat": chat,
            "date": 1_700_000_000,
            "text": "hi",
        }
    }))
    .unwrap()
}

fn group() -> Value {
    json!({"id": GROUP, "type": "supergroup", "title": "Club"})
}

fn get_chat_member_answers(status: &'static str) -> impl FnMut(&Request) -> (u16, Value) {
    move |request| {
        assert_eq!(request.api_method(), "getChatMember");
        let user_id = request.json()["user_id"].as_i64().unwrap();
        ok(member(status, user_id))
    }
}

fn asked(api: &FakeApi) -> usize {
    api.requests()
        .iter()
        .filter(|r| r.api_method() == "getChatMember")
        .count()
}

#[test]
fn members_say_who_they_are_and_whether_they_are_in() {
    for (status, present) in [
        ("creator", true),
        ("administrator", true),
        ("member", true),
        ("restricted", true),
        ("left", false),
        ("kicked", false),
    ] {
        let member = parse(member(status, 7));
        assert_eq!(member.user().map(|user| user.id), Some(7), "{status}");
        assert_eq!(member.is_present(), present, "{status}");
    }
    let mut gone = member("restricted", 7);
    gone["is_member"] = json!(false);
    assert!(!parse(gone).is_present());
    let unknown = parse(json!({"status": "ghost", "user": user(7, "Ada")}));
    assert!(unknown.user().is_none() && !unknown.is_present());
    assert_eq!(key(GROUP, 7), "-100500_7");
}

#[tokio::test]
async fn updates_keep_members_before_the_handlers_see_them() {
    let api = FakeApi::start(get_chat_member_answers("member")).await;
    let members = ChatMembers::new();
    let seen: Arc<Mutex<Vec<bool>>> = Arc::default();
    let (log, kept) = (seen.clone(), members.clone());
    let dispatcher = Dispatcher::new()
        .chat_members(&members)
        .on_chat_member(filters::all(), move |_, _| {
            let (log, kept) = (log.clone(), kept.clone());
            async move {
                let kept = kept.cached(GROUP, 7).await?.is_some();
                log.lock().unwrap().push(kept);
                Ok(())
            }
        });
    let allowed = dispatcher.allowed_updates();
    assert!(allowed.contains(&"chat_member".to_owned()) && allowed.contains(&"my_chat_member".to_owned()));
    let ctx = ctx(&api);

    dispatcher
        .dispatch(&ctx, &changed("chat_member", member("member", 7)))
        .await;
    assert!(matches!(
        members.cached(GROUP, 7).await.unwrap(),
        Some(ChatMember::Member(_))
    ));
    // The handler ran too, after the member was kept.
    assert_eq!(*seen.lock().unwrap(), [true]);

    // Promoted: the new state replaces the old.
    dispatcher
        .dispatch(&ctx, &changed("chat_member", member("administrator", 7)))
        .await;
    assert!(matches!(
        members.cached(GROUP, 7).await.unwrap(),
        Some(ChatMember::Administrator(_))
    ));

    // Gone: forgotten.
    dispatcher
        .dispatch(&ctx, &changed("chat_member", member("kicked", 7)))
        .await;
    assert!(members.cached(GROUP, 7).await.unwrap().is_none());
    assert_eq!(members.storage().len(), 0);

    // The bot's own changes count too.
    dispatcher
        .dispatch(&ctx, &changed("my_chat_member", member("member", 42)))
        .await;
    assert!(members.cached(GROUP, 42).await.unwrap().is_some());

    // Kept anyway when asked.
    let keeping = ChatMembers::new().keep_left(true);
    let dispatcher = Dispatcher::new().chat_members(&keeping);
    dispatcher
        .dispatch(&ctx, &changed("chat_member", member("left", 7)))
        .await;
    assert!(matches!(
        keeping.cached(GROUP, 7).await.unwrap(),
        Some(ChatMember::Left(_))
    ));
    // Other updates are no business of theirs.
    dispatcher.dispatch(&ctx, &group_message(8, group())).await;
    assert_eq!(keeping.storage().len(), 1);
    assert_eq!(asked(&api), 0);
}

#[tokio::test]
async fn members_not_kept_are_asked_for_once() {
    let api = FakeApi::start(get_chat_member_answers("member")).await;
    let members = ChatMembers::new();
    let bot = api.bot();

    let member = members.get(&bot, GROUP, 7).await.unwrap();
    assert!(matches!(member, ChatMember::Member(_)));
    assert_eq!(api.last().json(), json!({"chat_id": GROUP, "user_id": 7}));
    members.get(&bot, GROUP, 7).await.unwrap();
    assert_eq!(asked(&api), 1);

    members.forget(GROUP, 7).await.unwrap();
    assert!(members.cached(GROUP, 7).await.unwrap().is_none());
    members.get(&bot, GROUP, 7).await.unwrap();
    assert_eq!(asked(&api), 2);

    // Those who aren't in the chat are asked for each time, unless kept.
    let api = FakeApi::start(get_chat_member_answers("left")).await;
    let bot = api.bot();
    let members = ChatMembers::new();
    members.get(&bot, GROUP, 7).await.unwrap();
    members.get(&bot, GROUP, 7).await.unwrap();
    assert_eq!(asked(&api), 2);
    let members = ChatMembers::new().keep_left(true);
    members.get(&bot, GROUP, 7).await.unwrap();
    members.get(&bot, GROUP, 7).await.unwrap();
    assert_eq!(asked(&api), 3);

    // Telegram's errors come through.
    let api = FakeApi::start(|_| error(400, "Bad Request: user not found")).await;
    let failed = ChatMembers::new().get(&api.bot(), GROUP, 7).await.unwrap_err();
    assert!(failed.to_string().contains("user not found"), "{failed}");
}

#[tokio::test]
async fn every_sender_can_be_kept() {
    let api = FakeApi::start(get_chat_member_answers("member")).await;
    let members = ChatMembers::new().every_sender(true);
    let seen: Arc<Mutex<Vec<Option<bool>>>> = Arc::default();
    let (log, kept) = (seen.clone(), members.clone());
    let dispatcher = Dispatcher::new()
        .chat_members(&members)
        .on_message(filters::all(), move |_, message| {
            let (log, kept) = (log.clone(), kept.clone());
            async move {
                let user = message.from.as_ref().unwrap().id;
                let member = kept.cached(message.chat.id, user).await?;
                log.lock().unwrap().push(member.map(|member| member.is_present()));
                Ok(())
            }
        });
    let ctx = ctx(&api);

    dispatcher.dispatch(&ctx, &group_message(7, group())).await;
    dispatcher.dispatch(&ctx, &group_message(7, group())).await;
    assert_eq!(asked(&api), 1);
    // Private chats have no members to keep.
    let private = json!({"id": 7, "type": "private", "first_name": "Ada"});
    dispatcher.dispatch(&ctx, &group_message(7, private)).await;
    assert_eq!(asked(&api), 1);
    assert_eq!(*seen.lock().unwrap(), [Some(true), Some(true), None]);
}

/// A storage that can't write.
struct Broken;

impl Storage<ChatMember> for Broken {
    async fn read(&self, _: &str) -> Result<Option<ChatMember>, BoxError> {
        Ok(None)
    }
    async fn write(&self, _: &str, _: &ChatMember) -> Result<(), BoxError> {
        Err("disk full".into())
    }
    async fn delete(&self, _: &str) -> Result<(), BoxError> {
        Ok(())
    }
}

#[tokio::test]
async fn a_storage_failing_is_an_error_but_handlers_still_run() {
    let api = FakeApi::start(|_| panic!("nothing to ask")).await;
    let errors: Arc<Mutex<Vec<String>>> = Arc::default();
    let handled = Arc::new(Mutex::new(0));
    let (log, count) = (errors.clone(), handled.clone());
    let dispatcher = Dispatcher::new()
        .chat_members(&ChatMembers::with_storage(Broken))
        .on_error(move |error| log.lock().unwrap().push(error.to_string()))
        .on_chat_member(filters::all(), move |_, _| {
            let count = count.clone();
            async move {
                *count.lock().unwrap() += 1;
                Ok(())
            }
        });
    dispatcher
        .dispatch(&ctx(&api), &changed("chat_member", member("member", 7)))
        .await;
    assert_eq!(*errors.lock().unwrap(), ["disk full"]);
    assert_eq!(*handled.lock().unwrap(), 1);
}
