//! The dispatcher and its filters, against the fake data centre.

mod common;

use std::sync::{Arc, Mutex};

use common::*;
use tg_client::dispatcher::{Context, Dispatcher, Event, Me, StopPropagation};
use tg_client::{filters, CachedPeer, CallbackAnswer, Client, Message, PeerId, PeerKind, Update};
use tg_tl::{enums, functions, types, Deserializable, Serializable};

const ME: i64 = 1000;

type Log = Arc<Mutex<Vec<String>>>;

fn user_peer(id: i64) -> enums::Peer {
    types::PeerUser { user_id: id }.into()
}

fn chat_peer(id: i64) -> enums::Peer {
    types::PeerChat { chat_id: id }.into()
}

fn channel_peer(id: i64) -> enums::Peer {
    types::PeerChannel { channel_id: id }.into()
}

/// A message, changed by `edit`.
fn message(id: i32, peer: enums::Peer, text: &str, edit: impl FnOnce(&mut types::Message)) -> enums::Message {
    let mut message = fake_message(id, peer, 1_700_000_000, text);
    match &mut message {
        enums::Message::Message(message) => edit(message),
        _ => unreachable!(),
    }
    message
}

fn from(sender: i64) -> impl FnOnce(&mut types::Message) {
    move |message| message.from_id = Some(user_peer(sender))
}

fn bot_user(id: i64, username: &str) -> enums::User {
    let mut user = fake_user(id, 77, "Bot", username);
    if let enums::User::User(user) = &mut user {
        user.bot = true;
        user.bot_info_version = Some(1);
    }
    user
}

fn new_message(message: enums::Message, pts: i32) -> enums::Update {
    types::UpdateNewMessage {
        message,
        pts,
        pts_count: 1,
    }
    .into()
}

fn short(update: enums::Update) -> Vec<u8> {
    enums::Updates::from(types::UpdateShort {
        update,
        date: 1_700_000_100,
    })
    .to_bytes()
}

fn state() -> Vec<u8> {
    enums::updates::State::from(types::updates::State {
        pts: 10,
        qts: 0,
        date: 1_700_000_000,
        seq: 0,
        unread_count: 0,
    })
    .to_bytes()
}

fn pushed() -> Vec<Vec<u8>> {
    let messages = vec![
        new_message(message(11, user_peer(5), "/start", from(5)), 11),
        new_message(message(12, chat_peer(77), "/start@other_bot", from(5)), 12),
        new_message(
            message(13, chat_peer(77), "/HELP@echo_bot one \"two three\"", from(5)),
            13,
        ),
        new_message(message(14, user_peer(5), "/fail", from(5)), 14),
        new_message(message(15, user_peer(5), "hello", |m| m.out = true), 15),
        new_message(message(16, user_peer(5), "Say HELLO", from(5)), 16),
        types::UpdateDeleteMessages {
            messages: vec![11, 12],
            pts: 18,
            pts_count: 2,
        }
        .into(),
    ];
    let combined = enums::Updates::from(types::Updates {
        updates: messages,
        users: vec![fake_user(5, 55, "Ada", "ada")],
        chats: vec![fake_group(77, "Friends", 3)],
        date: 1_700_000_100,
        seq: 0,
    });
    let callback = types::UpdateBotCallbackQuery {
        query_id: 900,
        user_id: 5,
        peer: user_peer(5),
        msg_id: 11,
        chat_instance: 42,
        data: Some(b"vote:3".to_vec()),
        game_short_name: None,
    };
    let inline = types::UpdateBotInlineQuery {
        query_id: 901,
        user_id: 5,
        query: "find cats".into(),
        geo: None,
        peer_type: None,
        offset: "20".into(),
    };
    vec![combined.to_bytes(), short(callback.into()), short(inline.into())]
}

fn dispatcher(log: &Log) -> Dispatcher {
    let record = |log: &Log, entry: String| log.lock().unwrap().push(entry);
    let (l1, l2, l3, l4, l5, l6, l7, l8, l9, l10, l11) = (
        log.clone(),
        log.clone(),
        log.clone(),
        log.clone(),
        log.clone(),
        log.clone(),
        log.clone(),
        log.clone(),
        log.clone(),
        log.clone(),
        log.clone(),
    );
    Dispatcher::new()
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
                let command = message.command().unwrap();
                record(&log, format!("help:{}", command.args.join("|")));
                Ok(())
            }
        })
        .on_message(filters::command(&["fail"]), |_, _| async { Err("boom".into()) })
        .on_message(filters::group() & filters::text(), move |_, message: Message| {
            let log = l4.clone();
            async move {
                record(&log, format!("group:{}", message.id()));
                Ok(())
            }
        })
        .on_message(
            filters::incoming() & filters::contains("Hello"),
            move |_, message: Message| {
                let log = l5.clone();
                async move {
                    record(&log, format!("hello:{}", message.id()));
                    Ok(())
                }
            },
        )
        .on_callback_query(filters::data("nothing"), move |_, _| {
            let log = l6.clone();
            async move {
                record(&log, "wrong callback".into());
                Ok(())
            }
        })
        .on_callback_query(filters::data_prefix("vote:"), move |ctx, query| {
            let log = l7.clone();
            async move {
                record(&log, format!("vote:{}", &query.data_str().unwrap()[5..]));
                query.answer(&ctx.client, CallbackAnswer::text("Counted")).await?;
                Ok(())
            }
        })
        .on_inline_query(filters::query_prefix("find "), move |_, query| {
            let log = l8.clone();
            async move {
                record(&log, format!("inline:{}@{}", query.query, query.offset));
                Ok(())
            }
        })
        .on_deleted_messages(move |_, deleted| {
            let log = l9.clone();
            async move {
                record(&log, format!("deleted:{:?}", deleted.ids));
                Ok(())
            }
        })
        .group(1)
        .on_message(filters::all(), move |_, message: Message| {
            let log = l10.clone();
            async move {
                record(&log, format!("seen:{}", message.id()));
                Ok(())
            }
        })
        .group(2)
        .on_raw(move |_, _| {
            let log = l11.clone();
            async move {
                record(&log, "raw".into());
                Ok(())
            }
        })
}

/// Runs the dispatcher against a fake that sends `pushes` once it is
/// running, and returns its client.
async fn run(pushes: Vec<Vec<u8>>, dispatcher: Dispatcher) -> (FakeDc, Client, tokio::task::JoinHandle<()>) {
    let dc = FakeDc::start(2, move |call| {
        if call.is::<functions::users::GetUsers>() {
            vec![Action::Result(vec![bot_user(ME, "Echo_Bot")].to_bytes())]
        } else if call.is::<functions::updates::GetState>() {
            vec![Action::Result(state())]
        } else if call.is::<functions::messages::SetBotCallbackAnswer>() {
            vec![Action::Result(true.to_bytes())]
        } else {
            let mut actions: Vec<Action> = pushes.iter().cloned().map(Action::Push).collect();
            actions.push(Action::Result(nearest_dc(2)));
            actions
        }
    })
    .await;
    let mut session = session(2, &[2]);
    session.user_id = Some(ME);
    session.bot = true;
    let client = Client::connect(config(&[(2, &dc)]), session).await.unwrap();

    let running = tokio::spawn({
        let client = client.clone();
        async move {
            dispatcher.run(client).await.unwrap();
        }
    });
    eventually("the state was fetched", || {
        dc.calls().iter().any(|call| call.is::<functions::updates::GetState>())
    })
    .await;
    client.invoke(&functions::help::GetNearestDc {}).await.unwrap();
    (dc, client, running)
}

#[tokio::test]
async fn handlers_run_by_group_and_filter() {
    let log: Log = Arc::default();
    let (dc, _client, running) = run(pushed(), dispatcher(&log)).await;

    let expected = [
        "start",
        "group:12",
        "seen:12",
        "raw",
        "help:one|two three",
        "seen:13",
        "raw",
        "error:boom",
        "seen:14",
        "raw",
        "seen:15",
        "raw",
        "hello:16",
        "seen:16",
        "raw",
        "deleted:[11, 12]",
        "raw",
        "vote:3",
        "raw",
        "inline:find cats@20",
        "raw",
    ];
    eventually("every update was handled", || {
        log.lock().unwrap().len() >= expected.len()
    })
    .await;
    eventually("the query was answered", || {
        dc.calls()
            .iter()
            .any(|call| call.is::<functions::messages::SetBotCallbackAnswer>())
    })
    .await;
    running.abort();
    assert_eq!(*log.lock().unwrap(), expected);

    let calls = dc.calls();
    let answer = calls
        .iter()
        .find(|call| call.is::<functions::messages::SetBotCallbackAnswer>())
        .unwrap();
    let answer = functions::messages::SetBotCallbackAnswer::from_bytes(&answer.query).unwrap();
    assert_eq!(answer.query_id, 900);
    assert_eq!(answer.message.as_deref(), Some("Counted"));
    assert!(!answer.alert);
}

fn cached(id: PeerId, kind: PeerKind) -> CachedPeer {
    CachedPeer {
        id,
        kind,
        access_hash: Some(1),
        min: false,
        username: None,
        other_usernames: Vec::new(),
        phone: None,
        name: "cached".into(),
    }
}

async fn context(username: Option<&str>) -> (FakeDc, Context) {
    let dc = FakeDc::start(2, |_| vec![Action::Result(nearest_dc(2))]).await;
    let mut session = session(2, &[2]);
    session.user_id = Some(ME);
    session.peers = vec![
        cached(PeerId::Channel(300), PeerKind::Broadcast),
        cached(PeerId::Channel(301), PeerKind::Megagroup),
        cached(PeerId::User(9), PeerKind::Bot),
        cached(PeerId::User(5), PeerKind::User),
    ];
    let client = Client::connect(config(&[(2, &dc)]), session).await.unwrap();
    let me = Me {
        id: ME,
        username: username.map(str::to_owned),
        bot: username.is_some(),
    };
    (
        dc,
        Context {
            client,
            me: Arc::new(me),
        },
    )
}

#[tokio::test]
async fn filters_tell_messages_apart() {
    let (_dc, ctx) = context(None).await;
    let check =
        |filter: &filters::Filter<Message>, message: enums::Message| filter.check(&Message::from(message), &ctx);
    let plain = |peer: enums::Peer| message(1, peer, "text", |_| {});

    for (peer, private, group, channel) in [
        (user_peer(5), true, false, false),
        (chat_peer(77), false, true, false),
        (channel_peer(300), false, false, true),
        (channel_peer(301), false, true, false),
        // Not in the cache: neither, to be safe.
        (channel_peer(302), false, false, false),
    ] {
        assert_eq!(check(&filters::private(), plain(peer.clone())), private, "{peer:?}");
        assert_eq!(check(&filters::group(), plain(peer.clone())), group, "{peer:?}");
        assert_eq!(check(&filters::channel(), plain(peer.clone())), channel, "{peer:?}");
    }

    assert!(check(&filters::bot(), message(1, chat_peer(77), "", from(9))));
    assert!(!check(&filters::bot(), message(1, chat_peer(77), "", from(5))));
    assert!(check(
        &filters::from(&[PeerId::User(5)]),
        message(1, chat_peer(77), "", from(5))
    ));
    assert!(!check(
        &filters::from(&[PeerId::User(9)]),
        message(1, chat_peer(77), "", from(5))
    ));
    assert!(check(&filters::chat(&[PeerId::Chat(77)]), plain(chat_peer(77))));
    assert!(!check(&filters::chat(&[PeerId::Chat(77)]), plain(chat_peer(78))));

    let dice = message(1, user_peer(5), "", |m| {
        m.media = Some(
            types::MessageMediaDice {
                value: 6,
                emoticon: "🎲".into(),
                game_outcome: None,
            }
            .into(),
        )
    });
    assert!(check(&filters::dice(), dice.clone()));
    assert!(check(&filters::has_media(), dice.clone()));
    assert!(!check(&filters::photo(), dice.clone()));
    assert!(!check(&filters::text(), dice.clone()));
    assert!(!check(&filters::has_media(), plain(user_peer(5))));
    let empty = message(1, user_peer(5), "", |m| m.media = Some(enums::MessageMedia::Empty));
    assert!(!check(&filters::has_media(), empty));

    assert!(check(
        &filters::via_bot(),
        message(1, user_peer(5), "", |m| m.via_bot_id = Some(9))
    ));
    assert!(!check(&filters::via_bot(), plain(user_peer(5))));
    assert!(check(
        &filters::mentioned(),
        message(1, user_peer(5), "", |m| m.mentioned = true)
    ));
    assert!(check(
        &filters::media_group(),
        message(1, user_peer(5), "", |m| m.grouped_id = Some(3))
    ));
    assert!(check(
        &filters::outgoing(),
        message(1, user_peer(5), "", |m| m.out = true)
    ));
    assert!(check(&filters::me(), message(1, user_peer(ME), "", from(ME))));
    assert!(!check(&filters::me(), plain(user_peer(5))));

    // Without a username, a command that names a bot is someone else's.
    assert!(check(&filters::command(&["start"]), plain_text("/start now")));
    assert!(!check(&filters::command(&["start"]), plain_text("/start@some_bot")));
    assert!(!check(&filters::command(&["start"]), plain_text("/stop")));
    assert!(check(
        &filters::command_with_prefixes(&["ban"], &["!", "."]),
        plain_text(".BAN @x")
    ));
    assert!(!check(
        &filters::command_with_prefixes(&["ban"], &["!", "."]),
        plain_text("/ban")
    ));

    let both = filters::text() & filters::private();
    let either = filters::dice() | filters::private();
    let neither = !(filters::dice() | filters::private());
    assert!(check(&both, plain(user_peer(5))));
    assert!(!check(&both, plain(chat_peer(77))));
    assert!(check(&either, dice.clone()));
    assert!(check(&either, plain(user_peer(5))));
    assert!(!check(&either, plain(chat_peer(77))));
    assert!(check(&neither, plain(chat_peer(77))));
    assert!(!check(&neither, plain(user_peer(5))));
    let custom = filters::Filter::new(|message: &Message, ctx: &Context| message.id() == 7 && !ctx.me.bot);
    assert!(check(&custom, message(7, user_peer(5), "", |_| {})));
    assert!(!check(&custom, message(8, user_peer(5), "", |_| {})));
}

fn plain_text(text: &str) -> enums::Message {
    message(1, user_peer(5), text, from(5))
}

#[tokio::test]
async fn commands_for_another_bot_are_left_alone() {
    let (_dc, ctx) = context(Some("Echo_Bot")).await;
    let check = |text: &str| filters::command(&["start"]).check(&Message::from(plain_text(text)), &ctx);
    assert!(check("/start"));
    assert!(check("/start@echo_bot"));
    assert!(!check("/start@other_bot"));
}

fn update(update: impl Into<enums::Update>) -> Update {
    Update {
        update: update.into(),
        users: Arc::default(),
        chats: Arc::default(),
    }
}

#[tokio::test]
async fn edits_deletions_and_inline_presses_reach_their_handlers() {
    let (_dc, ctx) = context(Some("Echo_Bot")).await;
    let log: Log = Arc::default();
    let (l1, l2, l3, l4, l5) = (log.clone(), log.clone(), log.clone(), log.clone(), log.clone());
    let dispatcher = Dispatcher::new()
        .on_message(filters::all(), move |_, message: Message| {
            let log = l1.clone();
            async move {
                log.lock().unwrap().push(format!("new:{}", message.id()));
                Ok(())
            }
        })
        .on_edited_message(filters::text(), move |_, message: Message| {
            let log = l2.clone();
            async move {
                log.lock().unwrap().push(format!("edited:{}", message.id()));
                Ok(())
            }
        })
        .on_deleted_messages(move |_, deleted| {
            let log = l3.clone();
            async move {
                log.lock()
                    .unwrap()
                    .push(format!("deleted:{:?}:{:?}", deleted.chat, deleted.ids));
                Ok(())
            }
        })
        .on_callback_query(filters::all(), move |_, query| {
            let log = l4.clone();
            async move {
                log.lock().unwrap().push(format!(
                    "pressed:{:?}:{}",
                    query.chat,
                    query.inline_message_id.is_some()
                ));
                Ok(())
            }
        })
        .on_chosen_inline_result(move |_, chosen| {
            let log = l5.clone();
            async move {
                log.lock()
                    .unwrap()
                    .push(format!("chosen:{}:{}", chosen.result_id, chosen.query));
                Ok(())
            }
        });

    let inline_id: enums::InputBotInlineMessageID = types::InputBotInlineMessageID64 {
        dc_id: 4,
        owner_id: 5,
        id: 6,
        access_hash: 7,
    }
    .into();
    let updates = [
        update(types::UpdateEditMessage {
            message: message(20, user_peer(5), "fixed", from(5)),
            pts: 1,
            pts_count: 1,
        }),
        update(types::UpdateEditChannelMessage {
            message: message(21, channel_peer(300), "", |_| {}),
            pts: 1,
            pts_count: 1,
        }),
        update(types::UpdateNewChannelMessage {
            message: message(22, channel_peer(300), "news", |_| {}),
            pts: 1,
            pts_count: 1,
        }),
        update(types::UpdateNewMessage {
            message: types::MessageEmpty { id: 23, peer_id: None }.into(),
            pts: 1,
            pts_count: 1,
        }),
        update(types::UpdateDeleteChannelMessages {
            channel_id: 300,
            messages: vec![1, 2],
            pts: 1,
            pts_count: 2,
        }),
        update(types::UpdateInlineBotCallbackQuery {
            query_id: 1,
            user_id: 5,
            msg_id: inline_id.clone(),
            chat_instance: 2,
            data: Some(b"x".to_vec()),
            game_short_name: None,
        }),
        update(types::UpdateBotInlineSend {
            user_id: 5,
            query: "cats".into(),
            geo: None,
            id: "r1".into(),
            msg_id: Some(inline_id),
        }),
    ];
    for update in &updates {
        dispatcher.dispatch(&ctx, update).await;
    }
    assert_eq!(
        *log.lock().unwrap(),
        [
            "edited:20",
            "new:22",
            "deleted:Some(Channel(300)):[1, 2]",
            "pressed:None:true",
            "chosen:r1:cats",
        ]
    );
    assert!(matches!(Event::from_update(&updates[3].update), Event::Other));
}

fn two_messages() -> Vec<Vec<u8>> {
    let combined = enums::Updates::from(types::Updates {
        updates: vec![
            new_message(message(11, user_peer(5), "slow", from(5)), 11),
            new_message(message(12, user_peer(5), "quick", from(5)), 12),
        ],
        users: Vec::new(),
        chats: Vec::new(),
        date: 1_700_000_100,
        seq: 0,
    });
    vec![combined.to_bytes()]
}

#[tokio::test]
async fn sequential_handling_keeps_the_order() {
    let log: Log = Arc::default();
    let handled = log.clone();
    let dispatcher = Dispatcher::new()
        .sequential()
        .on_message(filters::all(), move |_, message: Message| {
            let log = handled.clone();
            async move {
                if message.text() == "slow" {
                    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                }
                log.lock().unwrap().push(message.text().to_owned());
                Ok(())
            }
        });
    let (_dc, _client, running) = run(two_messages(), dispatcher).await;
    eventually("both were handled", || log.lock().unwrap().len() == 2).await;
    running.abort();
    assert_eq!(*log.lock().unwrap(), ["slow", "quick"]);
}

#[tokio::test]
async fn workers_handle_updates_at_the_same_time() {
    // Each handler waits for the other: one at a time, neither would end.
    let barrier = Arc::new(tokio::sync::Barrier::new(2));
    let log: Log = Arc::default();
    let handled = log.clone();
    let dispatcher = Dispatcher::new()
        .workers(2)
        .on_message(filters::all(), move |_, message: Message| {
            let (log, barrier) = (handled.clone(), barrier.clone());
            async move {
                barrier.wait().await;
                log.lock().unwrap().push(message.text().to_owned());
                Ok(())
            }
        });
    let (_dc, _client, running) = run(two_messages(), dispatcher).await;
    eventually("both were handled", || log.lock().unwrap().len() == 2).await;
    running.abort();
}

fn push(log: &Log, entry: impl Into<String>) {
    log.lock().unwrap().push(entry.into());
}

#[tokio::test]
async fn hooks_run_at_start_stop_and_around_broken_connections() {
    let closed = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let dc = FakeDc::start(2, {
        let closed = closed.clone();
        move |call| {
            if call.is::<functions::users::GetUsers>() {
                vec![Action::Result(vec![bot_user(ME, "Echo_Bot")].to_bytes())]
            } else if call.is::<functions::updates::GetState>() {
                vec![Action::Result(state())]
            } else if call.is::<functions::help::GetConfig>() && !closed.swap(true, std::sync::atomic::Ordering::SeqCst)
            {
                // Once: the connection breaks, and the request goes again on a new one.
                vec![Action::Close]
            } else if call.is::<functions::help::GetConfig>() {
                vec![Action::Result(nearest_dc(2))]
            } else {
                let slow = new_message(message(11, user_peer(5), "slow", from(5)), 11);
                vec![Action::Push(short(slow)), Action::Result(nearest_dc(2))]
            }
        }
    })
    .await;
    let mut session = session(2, &[2]);
    session.user_id = Some(ME);
    session.bot = true;
    let client = Client::connect(config(&[(2, &dc)]), session).await.unwrap();

    let log: Log = Arc::default();
    let (l1, l2, l3, l4, l5) = (log.clone(), log.clone(), log.clone(), log.clone(), log.clone());
    let dispatcher = Dispatcher::new()
        .on_start(move |ctx| {
            let log = l1.clone();
            async move {
                push(&log, format!("start as {}", ctx.me.id));
                Ok(())
            }
        })
        .on_connect(move |_, dc_id| {
            let log = l2.clone();
            async move {
                push(&log, format!("connect {dc_id}"));
                Ok(())
            }
        })
        .on_disconnect(move |_, dc_id| {
            let log = l3.clone();
            async move {
                push(&log, format!("disconnect {dc_id}"));
                Ok(())
            }
        })
        .on_message(filters::all(), move |_, message: Message| {
            let log = l4.clone();
            async move {
                push(&log, format!("handling {}", message.text()));
                tokio::time::sleep(std::time::Duration::from_millis(150)).await;
                push(&log, "handled");
                Ok(())
            }
        })
        .on_stop(move |_| {
            let log = l5.clone();
            async move {
                push(&log, "stop");
                Ok(())
            }
        });
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let running = tokio::spawn({
        let client = client.clone();
        async move {
            dispatcher
                .run_until(client, async {
                    let _ = stopped.await;
                })
                .await
                .unwrap();
        }
    });
    eventually("the state was fetched", || {
        dc.calls().iter().any(|call| call.is::<functions::updates::GetState>())
    })
    .await;
    assert_eq!(*log.lock().unwrap(), ["start as 1000"]);

    // Its answer isn't a config: only the broken connection matters.
    client
        .invoke_serialized(functions::help::GetConfig {}.to_bytes())
        .await
        .unwrap();
    eventually("the hooks heard of the new connection", || {
        log.lock().unwrap().len() == 3
    })
    .await;
    assert_eq!(*log.lock().unwrap(), ["start as 1000", "disconnect 2", "connect 2"]);

    client.invoke(&functions::help::GetNearestDc {}).await.unwrap();
    eventually("the handler started", || log.lock().unwrap().len() == 4).await;
    stop.send(()).unwrap();
    running.await.unwrap();
    // The handler that was running finished before the stop hook ran.
    assert_eq!(
        *log.lock().unwrap(),
        [
            "start as 1000",
            "disconnect 2",
            "connect 2",
            "handling slow",
            "handled",
            "stop"
        ]
    );
}

fn logging(log: &Log, name: &'static str, group: i32) -> Dispatcher {
    let log = log.clone();
    Dispatcher::new().group(group).on_message(filters::all(), move |_, _| {
        let log = log.clone();
        async move {
            push(&log, name);
            Ok(())
        }
    })
}

#[tokio::test]
async fn handlers_come_and_go_while_it_runs() {
    let (_dc, ctx) = context(Some("echo_bot")).await;
    let log: Log = Arc::default();
    let incoming = update(new_message(plain_text("hi"), 1));

    // Built in, in group 1: added sets in group 0 go before it.
    let dispatcher = {
        let log = log.clone();
        Dispatcher::new().group(1).on_message(filters::all(), move |_, _| {
            let log = log.clone();
            async move {
                push(&log, "built in");
                Ok(())
            }
        })
    };
    let handle = dispatcher.handle();
    dispatcher.dispatch(&ctx, &incoming).await;
    assert_eq!(std::mem::take(&mut *log.lock().unwrap()), ["built in"]);

    let first = handle.add(logging(&log, "first", 0));
    // In the same group as the first: it comes after it, so only the first runs.
    let second = handle.add(logging(&log, "second", 0));
    let third = handle.add(logging(&log, "third", 2));
    assert_ne!(first, second);
    dispatcher.dispatch(&ctx, &incoming).await;
    assert_eq!(
        std::mem::take(&mut *log.lock().unwrap()),
        ["first", "built in", "third"]
    );

    assert!(handle.remove(first));
    assert!(!handle.remove(first));
    dispatcher.dispatch(&ctx, &incoming).await;
    assert_eq!(
        std::mem::take(&mut *log.lock().unwrap()),
        ["second", "built in", "third"]
    );

    assert!(handle.clone().remove(second) && handle.remove(third));
    dispatcher.dispatch(&ctx, &incoming).await;
    assert_eq!(std::mem::take(&mut *log.lock().unwrap()), ["built in"]);
}

#[tokio::test]
async fn each_chat_in_order_and_chats_at_once() {
    let dc = FakeDc::start(2, |call| {
        if call.is::<functions::users::GetUsers>() {
            vec![Action::Result(vec![bot_user(ME, "Echo_Bot")].to_bytes())]
        } else if call.is::<functions::updates::GetState>() {
            vec![Action::Result(state())]
        } else {
            let updates = enums::Updates::from(types::Updates {
                updates: vec![
                    new_message(message(11, user_peer(5), "slow", from(5)), 11),
                    new_message(message(12, user_peer(5), "a", from(5)), 12),
                    types::UpdateEditMessage {
                        message: message(11, user_peer(5), "b", from(5)),
                        pts: 13,
                        pts_count: 1,
                    }
                    .into(),
                    new_message(message(13, chat_peer(77), "other chat", from(6)), 14),
                ],
                users: vec![fake_user(5, 55, "Ada", "ada"), fake_user(6, 66, "Bob", "bob")],
                chats: vec![fake_group(77, "Friends", 3)],
                date: 1_700_000_100,
                seq: 0,
            });
            // No chat: it goes by its user, the one of chat 5.
            let inline = types::UpdateBotInlineQuery {
                query_id: 901,
                user_id: 5,
                query: "c".into(),
                geo: None,
                peer_type: None,
                offset: String::new(),
            };
            vec![
                Action::Push(updates.to_bytes()),
                Action::Push(short(inline.into())),
                Action::Result(nearest_dc(2)),
            ]
        }
    })
    .await;
    let mut session = session(2, &[2]);
    session.user_id = Some(ME);
    session.bot = true;
    let client = Client::connect(config(&[(2, &dc)]), session).await.unwrap();

    let log: Log = Arc::default();
    let (l1, l2, l3) = (log.clone(), log.clone(), log.clone());
    let slow = |log: Log| {
        move |_, message: Message| {
            let log = log.clone();
            async move {
                if message.text() == "slow" {
                    tokio::time::sleep(std::time::Duration::from_millis(150)).await;
                }
                push(&log, message.text());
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
                push(&log, query.query);
                Ok(())
            }
        });
    let done = log.clone();
    let running = tokio::spawn({
        let client = client.clone();
        async move {
            dispatcher
                .run_until(client, async move {
                    while done.lock().unwrap().len() < 5 {
                        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
                    }
                })
                .await
                .unwrap();
        }
    });
    eventually("the state was fetched", || {
        dc.calls().iter().any(|call| call.is::<functions::updates::GetState>())
    })
    .await;
    client.invoke(&functions::help::GetNearestDc {}).await.unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(5), running)
        .await
        .expect("every update handled")
        .unwrap();
    assert_eq!(*log.lock().unwrap(), ["other chat", "slow", "a", "b", "c"]);
}

#[test]
fn events_say_their_chat_and_user() {
    let event = |update: enums::Update| Event::from_update(&update);
    let new = event(new_message(message(1, chat_peer(77), "hi", from(5)), 1));
    assert_eq!(
        (new.chat(), new.user()),
        (Some(PeerId::Chat(77)), Some(PeerId::User(5)))
    );
    let post = event(new_message(message(1, channel_peer(300), "post", |_| {}), 1));
    assert_eq!(
        (post.chat(), post.user()),
        (Some(PeerId::Channel(300)), Some(PeerId::Channel(300)))
    );
    let inline = event(
        types::UpdateBotInlineQuery {
            query_id: 1,
            user_id: 5,
            query: String::new(),
            geo: None,
            peer_type: None,
            offset: String::new(),
        }
        .into(),
    );
    assert_eq!((inline.chat(), inline.user()), (None, Some(PeerId::User(5))));
    let callback = event(
        types::UpdateBotCallbackQuery {
            query_id: 1,
            user_id: 5,
            peer: chat_peer(77),
            msg_id: 3,
            chat_instance: 0,
            data: None,
            game_short_name: None,
        }
        .into(),
    );
    assert_eq!(
        (callback.chat(), callback.user()),
        (Some(PeerId::Chat(77)), Some(PeerId::User(5)))
    );
    let deleted = event(
        types::UpdateDeleteChannelMessages {
            channel_id: 300,
            messages: vec![1],
            pts: 2,
            pts_count: 1,
        }
        .into(),
    );
    assert_eq!((deleted.chat(), deleted.user()), (Some(PeerId::Channel(300)), None));
    assert_eq!((Event::Other.chat(), Event::Other.user()), (None, None));
}
