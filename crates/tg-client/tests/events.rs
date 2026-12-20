//! The less common updates, as handlers see them.

mod common;

use std::sync::{Arc, Mutex};

use common::*;
use tg_client::dispatcher::{
    BotStopped, BusinessConnection, ChatBoost, ChatMemberUpdate, Context, DeletedBusinessMessages, Dispatcher, Event,
    Me, MessageReaction, PaidMediaPurchase, PollAnswer,
};
use tg_client::filters::Filter;
use tg_client::{Client, MemberStatus, PeerId, Reaction, ReactionCount, Update, UserStatus};
use tg_tl::{enums, types};

const ME: i64 = 1000;

fn user(id: i64) -> enums::Peer {
    types::PeerUser { user_id: id }.into()
}

fn channel(id: i64) -> enums::Peer {
    types::PeerChannel { channel_id: id }.into()
}

fn emoji(emoticon: &str) -> enums::Reaction {
    types::ReactionEmoji {
        emoticon: emoticon.into(),
    }
    .into()
}

fn event(update: impl Into<enums::Update>) -> Event {
    Event::from_update(&update.into())
}

fn member(user_id: i64) -> enums::ChannelParticipant {
    types::ChannelParticipant {
        user_id,
        date: 1_700_000_000,
        subscription_until_date: None,
        rank: Some("fan".into()),
    }
    .into()
}

fn channel_member(prev: Option<i64>, new: Option<i64>) -> types::UpdateChannelParticipant {
    types::UpdateChannelParticipant {
        via_chatlist: true,
        channel_id: 300,
        date: 1_700_000_001,
        actor_id: 6,
        user_id: 5,
        prev_participant: prev.map(member),
        new_participant: new.map(member),
        invite: None,
        qts: 1,
    }
}

fn results() -> enums::PollResults {
    types::PollResults {
        min: false,
        has_unread_votes: false,
        can_view_stats: false,
        results: Some(vec![types::PollAnswerVoters {
            chosen: false,
            correct: false,
            option: b"0".to_vec(),
            voters: Some(3),
            recent_voters: None,
        }
        .into()]),
        total_voters: Some(3),
        recent_voters: None,
        solution: None,
        solution_entities: None,
        solution_media: None,
    }
    .into()
}

fn message(id: i32, text: &str) -> enums::Message {
    fake_message(id, user(5), 1_700_000_000, text)
}

#[test]
fn members_joining_and_leaving() {
    let Event::ChatMember(joined) = event(channel_member(None, Some(5))) else {
        panic!("not a member update");
    };
    assert_eq!(
        (joined.chat, joined.actor, joined.user, joined.date),
        (PeerId::Channel(300), PeerId::User(6), PeerId::User(5), 1_700_000_001)
    );
    assert!(joined.via_folder_link && joined.old.is_none());
    let new = joined.new.as_ref().unwrap();
    assert_eq!((new.status, new.rank.as_deref()), (MemberStatus::Member, Some("fan")));
    assert!(joined.joined() && !joined.left());

    let Event::ChatMember(left) = event(channel_member(Some(5), None)) else {
        panic!("not a member update");
    };
    assert!(left.left() && !left.joined());
    let Event::ChatMember(stayed) = event(channel_member(Some(5), Some(5))) else {
        panic!("not a member update");
    };
    assert!(!stayed.left() && !stayed.joined());
    let Event::ChatMember(never) = event(channel_member(None, None)) else {
        panic!("not a member update");
    };
    assert!(!never.left() && !never.joined(), "they were never in it");
    let gone: enums::ChannelParticipant = types::ChannelParticipantLeft { peer: user(5) }.into();
    let mut update = channel_member(Some(5), None);
    update.new_participant = Some(gone);
    let Event::ChatMember(gone) = event(update) else {
        panic!("not a member update");
    };
    assert!(gone.left(), "a Left participant is not in the chat");

    let group = types::UpdateChatParticipant {
        chat_id: 40,
        date: 1_700_000_002,
        actor_id: 5,
        user_id: 5,
        prev_participant: None,
        new_participant: Some(
            types::ChatParticipant {
                user_id: 5,
                inviter_id: 6,
                date: 1_700_000_002,
                rank: None,
            }
            .into(),
        ),
        invite: None,
        qts: 2,
    };
    let Event::ChatMember(group) = event(group) else {
        panic!("not a member update");
    };
    assert_eq!((group.chat, group.actor), (PeerId::Chat(40), PeerId::User(5)));
    assert!(group.joined() && !group.via_folder_link);
}

#[test]
fn statuses_reactions_and_polls() {
    assert_eq!(
        event(types::UpdateBotStopped {
            user_id: 5,
            date: 9,
            stopped: true,
            qts: 1
        }),
        Event::BotStopped(BotStopped {
            user: PeerId::User(5),
            date: 9,
            stopped: true
        })
    );
    let Event::UserStatus(status) = event(types::UpdateUserStatus {
        user_id: 5,
        status: types::UserStatusOffline { was_online: 42 }.into(),
    }) else {
        panic!("not a status");
    };
    assert_eq!(
        (status.user, status.status),
        (PeerId::User(5), UserStatus::Offline { was_online: 42 })
    );

    let reaction = types::UpdateBotMessageReaction {
        peer: channel(300),
        msg_id: 7,
        date: 10,
        actor: user(5),
        old_reactions: vec![emoji("👍")],
        new_reactions: vec![emoji("🔥"), enums::Reaction::Paid],
        qts: 1,
    };
    assert_eq!(
        event(reaction),
        Event::MessageReaction(MessageReaction {
            chat: PeerId::Channel(300),
            message_id: 7,
            date: 10,
            actor: PeerId::User(5),
            old: vec![Reaction::from("👍")],
            new: vec![Reaction::from("🔥"), Reaction::Paid],
        })
    );
    let count: enums::ReactionCount = types::ReactionCount {
        chosen_order: None,
        reaction: emoji("🔥"),
        count: 4,
    }
    .into();
    let Event::MessageReactionCount(counts) = event(types::UpdateBotMessageReactions {
        peer: channel(300),
        msg_id: 7,
        date: 11,
        reactions: vec![count.clone()],
        qts: 1,
    }) else {
        panic!("not reaction counts");
    };
    let fire = ReactionCount {
        reaction: Reaction::from("🔥"),
        count: 4,
        chosen_order: None,
    };
    assert_eq!(
        (counts.chat, counts.message_id, counts.date, counts.reactions.as_slice()),
        (PeerId::Channel(300), 7, Some(11), std::slice::from_ref(&fire))
    );
    let Event::MessageReactionCount(counts) = event(types::UpdateMessageReactions {
        peer: user(5),
        msg_id: 8,
        top_msg_id: None,
        saved_peer_id: None,
        reactions: types::MessageReactions {
            min: false,
            can_see_list: false,
            reactions_as_tags: false,
            results: vec![count],
            recent_reactions: None,
            top_reactors: None,
        }
        .into(),
    }) else {
        panic!("not reaction counts");
    };
    assert_eq!(
        (counts.chat, counts.message_id, counts.date, counts.reactions),
        (PeerId::User(5), 8, None, vec![fire])
    );

    let Event::Poll(poll) = event(types::UpdateMessagePoll {
        peer: Some(channel(300)),
        msg_id: Some(12),
        top_msg_id: None,
        poll_id: 99,
        poll: None,
        results: results(),
    }) else {
        panic!("not a poll");
    };
    assert_eq!(
        (poll.poll_id, poll.chat, poll.message_id, poll.results.total_voters),
        (99, Some(PeerId::Channel(300)), Some(12), Some(3))
    );
    assert_eq!(poll.results.answers[0].voters, 3);
    assert_eq!(
        event(types::UpdateMessagePollVote {
            poll_id: 99,
            peer: user(5),
            options: vec![b"0".to_vec()],
            positions: vec![0],
            qts: 1,
        }),
        Event::PollAnswer(PollAnswer {
            poll_id: 99,
            voter: PeerId::User(5),
            options: vec![b"0".to_vec()],
        })
    );
}

fn rights(reply: bool) -> enums::BusinessBotRights {
    types::BusinessBotRights {
        reply,
        read_messages: true,
        delete_sent_messages: false,
        delete_received_messages: false,
        edit_name: false,
        edit_bio: false,
        edit_profile_photo: false,
        edit_username: false,
        view_gifts: false,
        sell_gifts: false,
        change_gift_settings: false,
        transfer_and_upgrade_gifts: false,
        transfer_stars: false,
        manage_stories: false,
    }
    .into()
}

#[test]
fn business_boosts_and_paid_media() {
    let connect = |rights| types::UpdateBotBusinessConnect {
        connection: types::BotBusinessConnection {
            disabled: true,
            connection_id: "conn".into(),
            user_id: 5,
            dc_id: 4,
            date: 13,
            rights,
        }
        .into(),
        qts: 1,
    };
    let Event::BusinessConnection(connection) = event(connect(Some(rights(true)))) else {
        panic!("not a business connection");
    };
    assert_eq!(
        (
            connection.id.as_str(),
            connection.user,
            connection.dc_id,
            connection.date
        ),
        ("conn", PeerId::User(5), 4, 13)
    );
    assert!(connection.disabled && connection.can_reply());
    assert!(connection.rights.as_ref().unwrap().read_messages);
    let Event::BusinessConnection(connection) = event(connect(Some(rights(false)))) else {
        panic!("not a business connection");
    };
    assert!(!connection.can_reply());
    let Event::BusinessConnection(connection) = event(connect(None)) else {
        panic!("not a business connection");
    };
    assert_eq!(
        connection,
        BusinessConnection {
            id: "conn".into(),
            user: PeerId::User(5),
            dc_id: 4,
            date: 13,
            disabled: true,
            rights: None,
        }
    );

    let Event::BusinessMessage(new) = event(types::UpdateBotNewBusinessMessage {
        connection_id: "conn".into(),
        message: message(1, "hello"),
        reply_to_message: Some(message(0, "earlier")),
        qts: 1,
    }) else {
        panic!("not a business message");
    };
    assert_eq!(
        (
            new.connection_id.as_str(),
            new.message.text(),
            new.reply_to.map(|reply| reply.id())
        ),
        ("conn", "hello", Some(0))
    );
    let Event::EditedBusinessMessage(edited) = event(types::UpdateBotEditBusinessMessage {
        connection_id: "conn".into(),
        message: message(1, "hello!"),
        reply_to_message: None,
        qts: 1,
    }) else {
        panic!("not an edited business message");
    };
    assert_eq!((edited.message.text(), edited.reply_to), ("hello!", None));
    assert_eq!(
        event(types::UpdateBotDeleteBusinessMessage {
            connection_id: "conn".into(),
            peer: user(5),
            messages: vec![1, 2],
            qts: 1,
        }),
        Event::DeletedBusinessMessages(DeletedBusinessMessages {
            connection_id: "conn".into(),
            chat: PeerId::User(5),
            ids: vec![1, 2],
        })
    );

    let boost = |user_id, multiplier| types::UpdateBotChatBoost {
        peer: channel(300),
        boost: types::Boost {
            gift: true,
            giveaway: false,
            unclaimed: false,
            id: "b1".into(),
            user_id,
            giveaway_msg_id: None,
            date: 14,
            expires: 15,
            used_gift_slug: None,
            multiplier,
            stars: None,
        }
        .into(),
        qts: 1,
    };
    assert_eq!(
        event(boost(Some(5), None)),
        Event::ChatBoost(ChatBoost {
            chat: PeerId::Channel(300),
            id: "b1".into(),
            user: Some(PeerId::User(5)),
            date: 14,
            expires: 15,
            gift: true,
            giveaway: false,
            multiplier: 1,
        })
    );
    let Event::ChatBoost(boost) = event(boost(None, Some(4))) else {
        panic!("not a boost");
    };
    assert_eq!((boost.user, boost.multiplier), (None, 4));
    assert_eq!(
        event(types::UpdateBotPurchasedPaidMedia {
            user_id: 5,
            payload: "album".into(),
            qts: 1,
        }),
        Event::PaidMediaPurchase(PaidMediaPurchase {
            user: PeerId::User(5),
            payload: "album".into(),
        })
    );
}

type Log = Arc<Mutex<Vec<String>>>;

fn log(log: &Log, entry: String) {
    log.lock().unwrap().push(entry);
}

#[tokio::test]
async fn handlers_get_their_events() {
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
    let l = |entries: &Log| entries.clone();
    let (l1, l2, l3, l4, l5, l6) = (
        l(&entries),
        l(&entries),
        l(&entries),
        l(&entries),
        l(&entries),
        l(&entries),
    );
    let (l7, l8, l9, l10, l11, l12, l13) = (
        l(&entries),
        l(&entries),
        l(&entries),
        l(&entries),
        l(&entries),
        l(&entries),
        l(&entries),
    );
    let only_joins = Filter::new(|update: &ChatMemberUpdate, _: &Context| update.joined());
    let dispatcher = Dispatcher::new()
        .on_chat_member_updated(only_joins, move |_, update| {
            let l = l1.clone();
            async move {
                log(&l, format!("member:{:?}", update.user));
                Ok(())
            }
        })
        .on_bot_stopped(move |_, stopped| {
            let l = l2.clone();
            async move {
                log(&l, format!("stopped:{}", stopped.stopped));
                Ok(())
            }
        })
        .on_user_status(tg_client::filters::all(), move |_, status| {
            let l = l3.clone();
            async move {
                log(&l, format!("status:{:?}", status.user));
                Ok(())
            }
        })
        .on_message_reaction(tg_client::filters::all(), move |_, reaction| {
            let l = l4.clone();
            async move {
                log(&l, format!("reaction:{}", reaction.message_id));
                Ok(())
            }
        })
        .on_message_reaction_count(tg_client::filters::all(), move |_, counts| {
            let l = l5.clone();
            async move {
                log(&l, format!("counts:{}", counts.message_id));
                Ok(())
            }
        })
        .on_poll(move |_, poll| {
            let l = l6.clone();
            async move {
                log(&l, format!("poll:{}", poll.poll_id));
                Ok(())
            }
        })
        .on_poll_answer(move |_, answer| {
            let l = l7.clone();
            async move {
                log(&l, format!("vote:{}", answer.poll_id));
                Ok(())
            }
        })
        .on_business_connection(move |_, connection| {
            let l = l8.clone();
            async move {
                log(&l, format!("connection:{}", connection.id));
                Ok(())
            }
        })
        .on_business_message(tg_client::filters::all(), move |_, message| {
            let l = l9.clone();
            async move {
                log(&l, format!("business:{}", message.message.text()));
                Ok(())
            }
        })
        .on_edited_business_message(tg_client::filters::all(), move |_, message| {
            let l = l10.clone();
            async move {
                log(&l, format!("business edit:{}", message.message.text()));
                Ok(())
            }
        })
        .on_deleted_business_messages(move |_, deleted| {
            let l = l11.clone();
            async move {
                log(&l, format!("business deleted:{:?}", deleted.ids));
                Ok(())
            }
        })
        .on_chat_boost(move |_, boost| {
            let l = l12.clone();
            async move {
                log(&l, format!("boost:{}", boost.id));
                Ok(())
            }
        })
        .on_purchased_paid_media(move |_, purchase| {
            let l = l13.clone();
            async move {
                log(&l, format!("paid:{}", purchase.payload));
                Ok(())
            }
        });

    let updates: Vec<enums::Update> = vec![
        channel_member(Some(5), None).into(),
        channel_member(None, Some(5)).into(),
        types::UpdateBotStopped {
            user_id: 5,
            date: 9,
            stopped: false,
            qts: 1,
        }
        .into(),
        types::UpdateUserStatus {
            user_id: 5,
            status: enums::UserStatus::Empty,
        }
        .into(),
        types::UpdateBotMessageReaction {
            peer: channel(300),
            msg_id: 7,
            date: 10,
            actor: user(5),
            old_reactions: Vec::new(),
            new_reactions: Vec::new(),
            qts: 1,
        }
        .into(),
        types::UpdateBotMessageReactions {
            peer: channel(300),
            msg_id: 8,
            date: 11,
            reactions: Vec::new(),
            qts: 1,
        }
        .into(),
        types::UpdateMessagePoll {
            peer: None,
            msg_id: None,
            top_msg_id: None,
            poll_id: 99,
            poll: None,
            results: results(),
        }
        .into(),
        types::UpdateMessagePollVote {
            poll_id: 98,
            peer: user(5),
            options: Vec::new(),
            positions: Vec::new(),
            qts: 1,
        }
        .into(),
        types::UpdateBotBusinessConnect {
            connection: types::BotBusinessConnection {
                disabled: false,
                connection_id: "conn".into(),
                user_id: 5,
                dc_id: 2,
                date: 13,
                rights: None,
            }
            .into(),
            qts: 1,
        }
        .into(),
        types::UpdateBotNewBusinessMessage {
            connection_id: "conn".into(),
            message: message(1, "hi"),
            reply_to_message: None,
            qts: 1,
        }
        .into(),
        types::UpdateBotEditBusinessMessage {
            connection_id: "conn".into(),
            message: message(1, "hi!"),
            reply_to_message: None,
            qts: 1,
        }
        .into(),
        types::UpdateBotDeleteBusinessMessage {
            connection_id: "conn".into(),
            peer: user(5),
            messages: vec![1],
            qts: 1,
        }
        .into(),
        types::UpdateBotChatBoost {
            peer: channel(300),
            boost: types::Boost {
                gift: false,
                giveaway: false,
                unclaimed: false,
                id: "b2".into(),
                user_id: None,
                giveaway_msg_id: None,
                date: 1,
                expires: 2,
                used_gift_slug: None,
                multiplier: None,
                stars: None,
            }
            .into(),
            qts: 1,
        }
        .into(),
        types::UpdateBotPurchasedPaidMedia {
            user_id: 5,
            payload: "album".into(),
            qts: 1,
        }
        .into(),
    ];
    for update in updates {
        let update = Update {
            update,
            users: Arc::default(),
            chats: Arc::default(),
        };
        dispatcher.dispatch(&ctx, &update).await;
    }
    assert_eq!(
        *entries.lock().unwrap(),
        [
            "member:User(5)",
            "stopped:false",
            "status:User(5)",
            "reaction:7",
            "counts:8",
            "poll:99",
            "vote:98",
            "connection:conn",
            "business:hi",
            "business edit:hi!",
            "business deleted:[1]",
            "boost:b2",
            "paid:album",
        ]
    );
}
