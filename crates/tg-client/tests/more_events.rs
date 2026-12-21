//! Ephemeral messages, guest chats, widgets, managed bots, business
//! buttons, scheduled messages and stopped drafts, as handlers see them.

mod common;

use std::sync::{Arc, Mutex};

use common::*;
use tg_client::dispatcher::{Context, Dispatcher, Event, Me, StoppedGeneration, WidgetSource};
use tg_client::filters::{all, Filter};
use tg_client::{Client, PeerId, Update};
use tg_tl::{enums, types};

const ME: i64 = 1000;

fn user(id: i64) -> enums::Peer {
    types::PeerUser { user_id: id }.into()
}

fn event(update: impl Into<enums::Update>) -> Event {
    Event::from_update(&update.into())
}

fn message(id: i32, text: &str) -> enums::Message {
    fake_message(id, user(5), 1, text)
}

fn ephemeral(id: i32, text: &str) -> enums::EphemeralMessage {
    types::EphemeralMessage {
        out: true,
        welcome_template: false,
        invert_media: false,
        noforwards: false,
        id,
        from_id: user(ME),
        peer_id: Some(types::PeerChannel { channel_id: 300 }.into()),
        receiver_id: 5,
        top_msg_id: None,
        date: 9,
        message: text.into(),
        entities: None,
        media: None,
        reply_markup: None,
        reply_to: None,
        rich_message: None,
        chat_instance: Some(4),
        anchor_msg_id: None,
    }
    .into()
}

fn data_query() -> enums::WidgetQueryType {
    types::WidgetQueryTypeData { with_wallet: true }.into()
}

fn stop(random_id: i64) -> enums::SendMessageAction {
    types::SendMessageStopDraftAction { random_id }.into()
}

#[test]
fn messages_shown_to_one_user() {
    let Event::EphemeralMessage(new) = event(types::UpdateNewEphemeralMessage {
        message: ephemeral(3, "only you"),
    }) else {
        panic!("not an ephemeral message");
    };
    assert_eq!(
        (new.id, new.text.as_str(), new.receiver),
        (3, "only you", PeerId::User(5))
    );
    assert_eq!(new.chat, Some(PeerId::Channel(300)));
    assert!(matches!(
        event(types::UpdateEditEphemeralMessage { message: ephemeral(3, "edited") }),
        Event::EditedEphemeralMessage(edited) if edited.text == "edited"
    ));
    let Event::DeletedEphemeralMessages(deleted) = event(types::UpdateDeleteEphemeralMessages {
        peer: user(5),
        ids: vec![3, 4],
    }) else {
        panic!("not a deletion");
    };
    assert_eq!((deleted.chat, deleted.ids), (PeerId::User(5), vec![3, 4]));
    let Event::EphemeralCallbackQuery(press) = event(types::UpdateEphemeralBotCallbackQuery {
        query_id: 11,
        user_id: 5,
        peer: Some(user(5)),
        msg_id: 3,
        data: vec![1, 2],
        chat_instance: Some(8),
        message: ephemeral(3, "press"),
    }) else {
        panic!("not a press");
    };
    assert_eq!(
        (
            press.id,
            press.user,
            press.chat,
            press.message_id,
            press.data,
            press.chat_instance
        ),
        (11, PeerId::User(5), Some(PeerId::User(5)), 3, vec![1, 2], Some(8))
    );
    assert_eq!(press.message.text, "press");
}

#[test]
fn business_buttons_guests_and_managed_bots() {
    let Event::BusinessCallbackQuery(press) = event(types::UpdateBusinessBotCallbackQuery {
        query_id: 12,
        user_id: 6,
        connection_id: "conn".into(),
        message: message(20, "pick one"),
        reply_to_message: Some(message(19, "earlier")),
        chat_instance: 7,
        data: Some(vec![9]),
    }) else {
        panic!("not a business press");
    };
    assert_eq!(
        (press.id, press.user, press.connection_id.as_str()),
        (12, PeerId::User(6), "conn")
    );
    assert_eq!((press.message.id(), press.reply_to.map(|m| m.id())), (20, Some(19)));
    assert_eq!((press.data, press.chat_instance), (Some(vec![9]), 7));

    let Event::GuestQuery(guest) = event(types::UpdateBotGuestChatQuery {
        query_id: 13,
        message: message(30, "@bot help"),
        reference_messages: Some(vec![message(28, "a"), message(29, "b")]),
        qts: 1,
    }) else {
        panic!("not a guest query");
    };
    assert_eq!((guest.id, guest.message.text()), (13, "@bot help"));
    assert_eq!(guest.references.iter().map(|m| m.id()).collect::<Vec<_>>(), [28, 29]);
    assert!(matches!(
        event(types::UpdateBotGuestChatQuery {
            query_id: 14,
            message: message(31, "alone"),
            reference_messages: None,
            qts: 2,
        }),
        Event::GuestQuery(guest) if guest.references.is_empty()
    ));

    let Event::ManagedBot(managed) = event(types::UpdateManagedBot {
        user_id: 5,
        bot_id: 77,
        qts: 3,
    }) else {
        panic!("not a managed bot");
    };
    assert_eq!((managed.owner, managed.bot), (PeerId::User(5), PeerId::User(77)));
}

#[test]
fn widget_queries_say_where_they_came_from() {
    let card = || None::<enums::wallet::Card>;
    let Event::WidgetQuery(query) = event(types::UpdateBotWidgetQuery {
        query_id: 1,
        query_type: data_query(),
        user_id: 5,
        peer: user(5),
        msg_id: 40,
        chat_instance: 2,
        chat_type: "private".into(),
        data: vec![3],
        widget_id: Some(4),
        wallet_card: card(),
    }) else {
        panic!("not a widget query");
    };
    assert_eq!(
        (query.id, query.user, query.data, query.widget_id),
        (1, PeerId::User(5), vec![3], Some(4))
    );
    assert_eq!(query.kind, data_query());
    assert_eq!(
        query.source,
        WidgetSource::Message {
            chat: PeerId::User(5),
            message_id: 40,
            chat_instance: 2,
            chat_type: "private".into()
        }
    );

    let inline_id: enums::InputBotInlineMessageID = types::InputBotInlineMessageID64 {
        dc_id: 2,
        owner_id: 5,
        id: 6,
        access_hash: 7,
    }
    .into();
    let Event::WidgetQuery(query) = event(types::UpdateInlineBotWidgetQuery {
        query_id: 2,
        query_type: data_query(),
        user_id: 5,
        inline_message_id: inline_id.clone(),
        chat_instance: 3,
        chat_type: "group".into(),
        data: vec![],
        widget_id: None,
        wallet_card: card(),
    }) else {
        panic!("not an inline widget query");
    };
    assert_eq!(
        query.source,
        WidgetSource::Inline {
            inline_message_id: inline_id,
            chat_instance: 3,
            chat_type: "group".into()
        }
    );

    let Event::WidgetQuery(query) = event(types::UpdateBotProfileWidgetQuery {
        query_id: 3,
        query_type: data_query(),
        user_id: 6,
        data: vec![5],
        wallet_card: card(),
    }) else {
        panic!("not a profile widget query");
    };
    assert_eq!(
        (query.source, query.user, query.widget_id),
        (WidgetSource::Profile, PeerId::User(6), None)
    );

    let Event::SharedWidgetQuery(query) = event(types::UpdateBotWidgetCopyQuery {
        query_id: 4,
        query_type: data_query(),
        user_id: 7,
        data: vec![6],
        widget_id: 8,
        wallet_card: card(),
    }) else {
        panic!("not a shared widget query");
    };
    assert_eq!(
        (query.source, query.id, query.widget_id),
        (WidgetSource::Shared, 4, Some(8))
    );
}

#[test]
fn stopped_drafts_and_scheduled_messages() {
    assert_eq!(
        event(types::UpdateUserTyping {
            user_id: 5,
            top_msg_id: Some(2),
            action: stop(99),
        }),
        Event::StoppedGeneration(StoppedGeneration {
            chat: PeerId::User(5),
            user: PeerId::User(5),
            topic: Some(2),
            random_id: 99
        })
    );
    assert_eq!(
        event(types::UpdateChatUserTyping {
            chat_id: 40,
            from_id: user(6),
            action: stop(98),
        }),
        Event::StoppedGeneration(StoppedGeneration {
            chat: PeerId::Chat(40),
            user: PeerId::User(6),
            topic: None,
            random_id: 98
        })
    );
    assert_eq!(
        event(types::UpdateChannelUserTyping {
            channel_id: 300,
            top_msg_id: Some(3),
            from_id: user(7),
            action: stop(97),
        }),
        Event::StoppedGeneration(StoppedGeneration {
            chat: PeerId::Channel(300),
            user: PeerId::User(7),
            topic: Some(3),
            random_id: 97
        })
    );
    // Other typing is no event.
    for action in [
        enums::SendMessageAction::SendMessageTypingAction,
        enums::SendMessageAction::SendMessageCancelAction,
    ] {
        assert_eq!(
            event(types::UpdateUserTyping {
                user_id: 5,
                top_msg_id: None,
                action: action.clone(),
            }),
            Event::Other
        );
        assert_eq!(
            event(types::UpdateChatUserTyping {
                chat_id: 40,
                from_id: user(6),
                action: action.clone(),
            }),
            Event::Other
        );
        assert_eq!(
            event(types::UpdateChannelUserTyping {
                channel_id: 300,
                top_msg_id: None,
                from_id: user(7),
                action,
            }),
            Event::Other
        );
    }

    assert!(matches!(
        event(types::UpdateNewScheduledMessage { message: message(50, "later") }),
        Event::ScheduledMessage(scheduled) if scheduled.id() == 50 && scheduled.text() == "later"
    ));
    assert_eq!(
        event(types::UpdateNewScheduledMessage {
            message: types::MessageEmpty { id: 51, peer_id: None }.into()
        }),
        Event::Other
    );
}

type Log = Arc<Mutex<Vec<String>>>;

fn update(update: impl Into<enums::Update>) -> Update {
    Update {
        update: update.into(),
        users: Arc::default(),
        chats: Arc::default(),
    }
}

macro_rules! logs {
    ($log:expr, $name:literal) => {{
        let log = $log.clone();
        move |_: Context, _| {
            let log = log.clone();
            async move {
                log.lock().unwrap().push($name.to_string());
                Ok(())
            }
        }
    }};
}

#[tokio::test]
async fn each_handler_gets_its_own_kind() {
    let dc = FakeDc::start(2, |_| vec![Action::Result(nearest_dc(2))]).await;
    let mut session = session(2, &[2]);
    session.user_id = Some(ME);
    let ctx = Context {
        client: Client::connect(config(&[(2, &dc)]), session).await.unwrap(),
        me: Arc::new(Me {
            id: ME,
            username: Some("bot".into()),
            bot: true,
        }),
    };
    let entries: Log = Arc::default();
    let not_shared =
        Filter::new(|query: &tg_client::dispatcher::WidgetQuery, _: &Context| query.source != WidgetSource::Profile);
    let dispatcher = Dispatcher::new()
        .on_scheduled_message(all(), logs!(entries, "scheduled"))
        .on_ephemeral_message(all(), logs!(entries, "ephemeral"))
        .on_edited_ephemeral_message(all(), logs!(entries, "edited ephemeral"))
        .on_deleted_ephemeral_messages(logs!(entries, "deleted ephemeral"))
        .on_ephemeral_callback_query(all(), logs!(entries, "ephemeral press"))
        .on_business_callback_query(all(), logs!(entries, "business press"))
        .on_guest_message(all(), logs!(entries, "guest"))
        .on_managed_bot(logs!(entries, "managed"))
        .on_widget_query(not_shared, logs!(entries, "widget"))
        .on_shared_widget_query(all(), logs!(entries, "shared widget"))
        .on_stopped_message_generation(logs!(entries, "stopped"));

    let updates = [
        update(types::UpdateNewScheduledMessage {
            message: message(1, "x"),
        }),
        update(types::UpdateNewEphemeralMessage {
            message: ephemeral(1, "x"),
        }),
        update(types::UpdateEditEphemeralMessage {
            message: ephemeral(1, "y"),
        }),
        update(types::UpdateDeleteEphemeralMessages {
            peer: user(5),
            ids: vec![1],
        }),
        update(types::UpdateEphemeralBotCallbackQuery {
            query_id: 1,
            user_id: 5,
            peer: None,
            msg_id: 1,
            data: vec![],
            chat_instance: None,
            message: ephemeral(1, "z"),
        }),
        update(types::UpdateBusinessBotCallbackQuery {
            query_id: 1,
            user_id: 5,
            connection_id: "c".into(),
            message: message(1, "x"),
            reply_to_message: None,
            chat_instance: 1,
            data: None,
        }),
        update(types::UpdateBotGuestChatQuery {
            query_id: 1,
            message: message(1, "x"),
            reference_messages: None,
            qts: 1,
        }),
        update(types::UpdateManagedBot {
            user_id: 5,
            bot_id: 6,
            qts: 1,
        }),
        // Filtered out: a query from the bot's profile.
        update(types::UpdateBotProfileWidgetQuery {
            query_id: 1,
            query_type: data_query(),
            user_id: 5,
            data: vec![],
            wallet_card: None,
        }),
        update(types::UpdateBotWidgetQuery {
            query_id: 2,
            query_type: data_query(),
            user_id: 5,
            peer: user(5),
            msg_id: 1,
            chat_instance: 1,
            chat_type: "private".into(),
            data: vec![],
            widget_id: None,
            wallet_card: None,
        }),
        update(types::UpdateBotWidgetCopyQuery {
            query_id: 3,
            query_type: data_query(),
            user_id: 5,
            data: vec![],
            widget_id: 1,
            wallet_card: None,
        }),
        update(types::UpdateUserTyping {
            user_id: 5,
            top_msg_id: None,
            action: stop(1),
        }),
        update(types::UpdateUserTyping {
            user_id: 5,
            top_msg_id: None,
            action: enums::SendMessageAction::SendMessageTypingAction,
        }),
    ];
    for update in &updates {
        dispatcher.dispatch(&ctx, update).await;
    }
    assert_eq!(
        *entries.lock().unwrap(),
        [
            "scheduled",
            "ephemeral",
            "edited ephemeral",
            "deleted ephemeral",
            "ephemeral press",
            "business press",
            "guest",
            "managed",
            "widget",
            "shared widget",
            "stopped"
        ]
    );
}
