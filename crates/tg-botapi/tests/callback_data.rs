//! Callback data with fields, packed into buttons and read from presses.

mod common;

use std::sync::Arc;

use common::*;
use serde_json::json;
use tg_botapi::callback_data::{CallbackData, PackError, MOST};
use tg_botapi::dispatcher::Context;
use tg_botapi::types::CallbackQuery;

fn context() -> Context {
    let me = serde_json::from_value(json!({"id": 42, "is_bot": true, "first_name": "Bot", "username": "bot"})).unwrap();
    Context {
        bot: tg_botapi::Bot::new(TOKEN),
        me: Arc::new(me),
    }
}

fn press(data: Option<&str>) -> CallbackQuery {
    let mut value = json!({"id": "q", "from": user(5, "Ada"), "chat_instance": "c"});
    if let Some(data) = data {
        value["data"] = data.into();
    }
    serde_json::from_value(value).unwrap()
}

#[test]
fn values_are_packed_and_read_back() {
    let vote = CallbackData::new("vote", &["poll", "choice"]);
    assert_eq!(vote.prefix(), "vote");
    let data = vote.pack([3.to_string(), "yes".into()]).unwrap();
    assert_eq!(data, "vote:3:yes");
    let values = vote.unpack(&data).unwrap();
    assert_eq!((values.get("poll"), values.get("choice")), (Some("3"), Some("yes")));
    assert_eq!(values.parse::<i64>("poll"), Some(3));
    assert_eq!(values.parse::<i64>("choice"), None);
    assert_eq!(values.get("other"), None);
    assert_eq!(values.iter().collect::<Vec<_>>(), [("poll", "3"), ("choice", "yes")]);

    // Empty values are values too.
    assert_eq!(
        vote.unpack(&vote.pack(["", ""]).unwrap()).unwrap().get("choice"),
        Some("")
    );
    // Other data isn't of this kind.
    assert_eq!(vote.unpack("vote:3"), None);
    assert_eq!(vote.unpack("vote:3:yes:more"), None);
    assert_eq!(vote.unpack("voter:3:yes"), None);
    assert_eq!(vote.unpack("vote"), None);
    assert_eq!(
        CallbackData::new("ping", &[])
            .unpack("ping")
            .map(|values| values.iter().count()),
        Some(0)
    );

    // Another separator.
    let page = CallbackData::new("page", &["n"]).separator('|');
    assert_eq!(page.pack([2]).unwrap(), "page|2");
    assert_eq!(page.unpack("page|2").unwrap().parse::<u32>("n"), Some(2));
    assert_eq!(page.unpack("page:2"), None);
}

#[test]
fn what_cant_be_packed_is_refused() {
    let vote = CallbackData::new("vote", &["poll", "choice"]);
    assert_eq!(vote.pack(["1"]), Err(PackError::Count { fields: 2, values: 1 }));
    assert_eq!(vote.pack(["1", "a:b"]), Err(PackError::Separator("choice".into())));
    let long = "x".repeat(MOST - "vote:1:".len());
    assert_eq!(vote.pack(["1", long.as_str()]).unwrap().len(), MOST);
    let longer = format!("{long}x");
    assert_eq!(vote.pack(["1", longer.as_str()]), Err(PackError::TooLong(MOST + 1)));
    assert_eq!(
        CallbackData::new("a:b", &[]).pack(Vec::<String>::new()),
        Err(PackError::Separator("prefix".into()))
    );
    assert_eq!(
        PackError::TooLong(70).to_string(),
        "70 bytes of callback data, more than 64"
    );
}

#[test]
fn buttons_and_filters_use_the_data() {
    let vote = CallbackData::new("vote", &["poll", "choice"]);
    let button = vote.button("Yes", ["3", "yes"]).unwrap();
    assert_eq!(serde_json::to_value(&button).unwrap()["callback_data"], "vote:3:yes");
    assert!(vote.button("No", ["3"]).is_err());

    let ctx = context();
    let any = vote.filter();
    assert!(any.check(&press(Some("vote:3:yes")), &ctx));
    assert!(!any.check(&press(Some("vote:3")), &ctx));
    assert!(!any.check(&press(Some("other:3:yes")), &ctx));
    assert!(!any.check(&press(None), &ctx));
    let yes = vote.filter_where(&[("choice", "yes")]);
    assert!(yes.check(&press(Some("vote:3:yes")), &ctx));
    assert!(!yes.check(&press(Some("vote:3:no")), &ctx));
    let both = vote.filter_where(&[("choice", "yes"), ("poll", "4")]);
    assert!(!both.check(&press(Some("vote:3:yes")), &ctx));
    assert!(both.check(&press(Some("vote:4:yes")), &ctx));
    // A field that isn't one of the kind's matches nothing.
    assert!(!vote
        .filter_where(&[("nope", "")])
        .check(&press(Some("vote:3:yes")), &ctx));
    assert_eq!(
        vote.unpack_query(&press(Some("vote:9:no"))).unwrap().get("poll"),
        Some("9")
    );
    assert_eq!(vote.unpack_query(&press(None)), None);
}
