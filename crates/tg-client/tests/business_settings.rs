//! A business account's settings, against a fake data centre.

mod common;

use common::*;
use tg_client::{
    AwayMessage, AwaySchedule, BusinessIntro, BusinessLocation, CachedPeer, Client, GreetingMessage, PeerId, PeerKind,
    Recipients, WorkHours,
};
use tg_tl::{enums, functions, types, Deserializable, Identifiable, RemoteCall, Serializable};

const ME: i64 = 1000;
const SHOP: i64 = 5;
const ADA: i64 = 6;
const BOT: i64 = 7;

fn result<T: Serializable>(value: T) -> Vec<Action> {
    vec![Action::Result(value.to_bytes())]
}

fn updates(updates: Vec<enums::Update>) -> Vec<Action> {
    result(enums::Updates::from(types::Updates {
        updates,
        users: Vec::new(),
        chats: Vec::new(),
        date: 1,
        seq: 0,
    }))
}

fn me() -> enums::Peer {
    types::PeerUser { user_id: ME }.into()
}

fn recipients(users: Option<Vec<i64>>) -> enums::BusinessRecipients {
    types::BusinessRecipients {
        existing_chats: true,
        new_chats: false,
        contacts: false,
        non_contacts: true,
        exclude_selected: users.is_some(),
        users,
    }
    .into()
}

/// The shop's full profile, with every business setting there is.
fn full_shop() -> Vec<u8> {
    // The bare type: no constructor id.
    let mut bytes = Vec::new();
    0u32.serialize(&mut bytes);
    0u32.serialize(&mut bytes);
    SHOP.serialize(&mut bytes);
    0x2441c84bu32.serialize(&mut bytes);
    0u32.serialize(&mut bytes);
    no_notify_settings(&mut bytes);
    0i32.serialize(&mut bytes);
    let mut full = types::UserFull::from_bytes(&bytes).unwrap();
    full.business_work_hours = Some(
        types::BusinessWorkHours {
            open_now: true,
            timezone_id: "Europe/Berlin".into(),
            weekly_open: vec![
                types::BusinessWeeklyOpen {
                    start_minute: 540,
                    end_minute: 1020,
                }
                .into(),
                types::BusinessWeeklyOpen {
                    start_minute: 1980,
                    end_minute: 2460,
                }
                .into(),
            ],
        }
        .into(),
    );
    full.business_location = Some(
        types::BusinessLocation {
            geo_point: Some(
                types::GeoPoint {
                    long: 13.4,
                    lat: 52.5,
                    access_hash: 1,
                    accuracy_radius: None,
                }
                .into(),
            ),
            address: "Main Street 1".into(),
        }
        .into(),
    );
    full.business_greeting_message = Some(
        types::BusinessGreetingMessage {
            shortcut_id: 1,
            recipients: recipients(None),
            no_activity_days: 14,
        }
        .into(),
    );
    full.business_away_message = Some(
        types::BusinessAwayMessage {
            offline_only: true,
            shortcut_id: 2,
            schedule: types::BusinessAwayMessageScheduleCustom {
                start_date: 100,
                end_date: 200,
            }
            .into(),
            recipients: recipients(Some(vec![ADA])),
        }
        .into(),
    );
    full.business_intro = Some(
        types::BusinessIntro {
            title: "Welcome".into(),
            description: "Ask us anything".into(),
            sticker: None,
        }
        .into(),
    );
    enums::users::UserFull::from(types::users::UserFull {
        full_user: full.into(),
        chats: Vec::new(),
        users: vec![fake_user(SHOP, SHOP * 7, "Shop", "shop")],
    })
    .to_bytes()
}

fn chat_link(link: &types::InputBusinessChatLink, slug: &str) -> Vec<Action> {
    result(enums::BusinessChatLink::from(types::BusinessChatLink {
        link: format!("https://t.me/m/{slug}"),
        message: link.message.clone(),
        entities: link.entities.clone(),
        title: link.title.clone(),
        views: 3,
    }))
}

fn rights() -> types::BusinessBotRights {
    types::BusinessBotRights {
        reply: true,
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
}

async fn fake() -> FakeDc {
    FakeDc::start(2, |call| {
        if call.is::<functions::users::GetFullUser>() {
            vec![Action::Result(full_shop())]
        } else if call.is::<functions::account::UpdateBusinessWorkHours>()
            || call.is::<functions::account::UpdateBusinessLocation>()
            || call.is::<functions::account::UpdateBusinessGreetingMessage>()
            || call.is::<functions::account::UpdateBusinessAwayMessage>()
            || call.is::<functions::account::UpdateBusinessIntro>()
            || call.is::<functions::messages::EditQuickReplyShortcut>()
            || call.is::<functions::messages::DeleteQuickReplyShortcut>()
            || call.is::<functions::messages::ReorderQuickReplies>()
            || call.is::<functions::account::DeleteBusinessChatLink>()
            || call.is::<functions::account::ToggleConnectedBotPaused>()
            || call.is::<functions::account::DisablePeerConnectedBot>()
        {
            result(true)
        } else if call.is::<functions::messages::CheckQuickReplyShortcut>() {
            let request = functions::messages::CheckQuickReplyShortcut::from_bytes(&call.query).unwrap();
            result(request.shortcut != "taken")
        } else if call.is::<functions::help::GetTimezonesList>() {
            result(enums::help::TimezonesList::from(types::help::TimezonesList {
                timezones: vec![types::Timezone {
                    id: "Europe/Berlin".into(),
                    name: "Berlin".into(),
                    utc_offset: 3600,
                }
                .into()],
                hash: 1,
            }))
        } else if call.is::<functions::messages::GetQuickReplies>() {
            result(enums::messages::QuickReplies::from(types::messages::QuickReplies {
                quick_replies: vec![
                    types::QuickReply {
                        shortcut_id: 1,
                        shortcut: "hello".into(),
                        top_message: 12,
                        count: 2,
                    }
                    .into(),
                    types::QuickReply {
                        shortcut_id: 2,
                        shortcut: "away".into(),
                        top_message: 20,
                        count: 1,
                    }
                    .into(),
                ],
                messages: vec![fake_message(12, me(), 1, "second")],
                chats: Vec::new(),
                users: Vec::new(),
            }))
        } else if call.is::<functions::messages::GetQuickReplyMessages>() {
            result(enums::messages::Messages::from(types::messages::Messages {
                // Newest first.
                messages: vec![fake_message(12, me(), 2, "second"), fake_message(11, me(), 1, "first")],
                topics: Vec::new(),
                chats: Vec::new(),
                users: Vec::new(),
            }))
        } else if call.is::<functions::messages::SendQuickReplyMessages>() {
            let request = functions::messages::SendQuickReplyMessages::from_bytes(&call.query).unwrap();
            let peer: enums::Peer = types::PeerUser { user_id: ADA }.into();
            // The answer names the second message first.
            let mut sent = Vec::new();
            for (n, random_id) in request.random_id.iter().enumerate().rev() {
                let id = 50 + n as i32;
                sent.push(
                    types::UpdateMessageID {
                        id,
                        random_id: *random_id,
                    }
                    .into(),
                );
                sent.push(
                    types::UpdateNewMessage {
                        message: fake_message(id, peer.clone(), 3, &format!("copy of {}", request.id[n])),
                        pts: 0,
                        pts_count: 0,
                    }
                    .into(),
                );
            }
            updates(sent)
        } else if call.is::<functions::messages::SendMessage>() {
            let request = functions::messages::SendMessage::from_bytes(&call.query).unwrap();
            updates(vec![
                types::UpdateMessageID {
                    id: 13,
                    random_id: request.random_id,
                }
                .into(),
                types::UpdateQuickReplyMessage {
                    message: fake_message(13, me(), 4, &request.message),
                }
                .into(),
            ])
        } else if call.is::<functions::messages::EditMessage>() {
            let request = functions::messages::EditMessage::from_bytes(&call.query).unwrap();
            updates(vec![types::UpdateQuickReplyMessage {
                message: fake_message(request.id, me(), 5, request.message.as_deref().unwrap()),
            }
            .into()])
        } else if call.is::<functions::messages::DeleteQuickReplyMessages>()
            || call.is::<functions::account::UpdateConnectedBot>()
        {
            updates(Vec::new())
        } else if call.is::<functions::account::CreateBusinessChatLink>() {
            let request = functions::account::CreateBusinessChatLink::from_bytes(&call.query).unwrap();
            let enums::InputBusinessChatLink::InputBusinessChatLink(link) = &request.link;
            chat_link(link, "new")
        } else if call.is::<functions::account::EditBusinessChatLink>() {
            let request = functions::account::EditBusinessChatLink::from_bytes(&call.query).unwrap();
            let enums::InputBusinessChatLink::InputBusinessChatLink(link) = &request.link;
            chat_link(link, &request.slug)
        } else if call.is::<functions::account::GetBusinessChatLinks>() {
            result(enums::account::BusinessChatLinks::from(
                types::account::BusinessChatLinks {
                    links: vec![types::BusinessChatLink {
                        link: "https://t.me/m/abc".into(),
                        message: "Hi!".into(),
                        entities: None,
                        title: None,
                        views: 9,
                    }
                    .into()],
                    chats: Vec::new(),
                    users: Vec::new(),
                },
            ))
        } else if call.is::<functions::account::ResolveBusinessChatLink>() {
            result(enums::account::ResolvedBusinessChatLinks::from(
                types::account::ResolvedBusinessChatLinks {
                    peer: types::PeerUser { user_id: SHOP }.into(),
                    message: "I'd like a table".into(),
                    entities: None,
                    chats: Vec::new(),
                    users: vec![fake_user(SHOP, SHOP * 7, "Shop", "shop")],
                },
            ))
        } else if call.is::<functions::account::GetConnectedBots>() {
            result(enums::account::ConnectedBots::from(types::account::ConnectedBots {
                connected_bots: vec![types::ConnectedBot {
                    bot_id: BOT,
                    recipients: types::BusinessBotRecipients {
                        existing_chats: true,
                        new_chats: true,
                        contacts: false,
                        non_contacts: false,
                        exclude_selected: false,
                        users: Some(vec![ADA]),
                        exclude_users: Some(vec![SHOP]),
                    }
                    .into(),
                    rights: rights().into(),
                    device: Some("Phone".into()),
                    date: Some(77),
                    location: None,
                }
                .into()],
                users: vec![fake_user(BOT, BOT * 7, "Helper", "helper_bot")],
            }))
        } else {
            panic!("an unexpected request");
        }
    })
    .await
}

fn known(id: PeerId) -> CachedPeer {
    CachedPeer {
        id,
        kind: PeerKind::User,
        access_hash: Some(id.id() * 7),
        min: false,
        username: None,
        other_usernames: Vec::new(),
        phone: None,
        name: String::new(),
    }
}

async fn client(dc: &FakeDc) -> Client {
    let mut session = session(2, &[2]);
    session.user_id = Some(ME);
    session.peers = [SHOP, ADA, BOT].map(|id| known(PeerId::User(id))).to_vec();
    // Plain strings are read as Markdown, as Kurigram's `parse_mode` has them.
    let mut config = config(&[(2, dc)]);
    config.parse_mode = Some(tg_client::text::ParseMode::Markdown);
    Client::connect(config, session).await.unwrap()
}

fn requests<R: RemoteCall + Deserializable + Identifiable>(dc: &FakeDc) -> Vec<R> {
    dc.calls()
        .iter()
        .filter(|call| call.is::<R>())
        .map(|call| R::from_bytes(&call.query).unwrap())
        .collect()
}

fn input_user(id: i64) -> enums::InputUser {
    types::InputUser {
        user_id: id,
        access_hash: id * 7,
    }
    .into()
}

#[tokio::test]
async fn a_business_profile_is_read_and_set() {
    let dc = fake().await;
    let client = client(&dc).await;

    let profile = client.business_profile(PeerId::User(SHOP)).await.unwrap();
    let hours = profile.work_hours.clone().unwrap();
    assert_eq!(
        hours,
        WorkHours {
            timezone: "Europe/Berlin".into(),
            open_now: true,
            open: vec![(540, 1020), (1980, 2460)],
        }
    );
    assert_eq!(
        profile.location,
        Some(BusinessLocation {
            address: "Main Street 1".into(),
            point: Some((52.5, 13.4)),
        })
    );
    let greeting = profile.greeting.clone().unwrap();
    assert_eq!((greeting.shortcut_id, greeting.inactive_days), (1, 14));
    assert_eq!(
        greeting.recipients,
        Recipients {
            existing_chats: true,
            non_contacts: true,
            ..Recipients::default()
        }
    );
    let away = profile.away.clone().unwrap();
    assert_eq!(
        (away.shortcut_id, away.schedule, away.offline_only),
        (2, AwaySchedule::Custom { from: 100, to: 200 }, true)
    );
    assert_eq!(away.recipients.users, [PeerId::User(ADA)]);
    assert!(away.recipients.exclude_selected);
    assert_eq!(
        profile.intro,
        Some(BusinessIntro {
            title: "Welcome".into(),
            description: "Ask us anything".into(),
            sticker: None,
        })
    );

    // Set again as read, then taken away.
    client.set_work_hours(Some(&hours)).await.unwrap();
    client.set_work_hours(None).await.unwrap();
    let asked = requests::<functions::account::UpdateBusinessWorkHours>(&dc);
    let Some(enums::BusinessWorkHours::BusinessWorkHours(sent)) = &asked[0].business_work_hours else {
        panic!("no hours")
    };
    assert_eq!(sent.timezone_id, "Europe/Berlin");
    assert!(!sent.open_now, "Telegram works it out");
    assert_eq!(
        sent.weekly_open,
        [
            types::BusinessWeeklyOpen {
                start_minute: 540,
                end_minute: 1020
            }
            .into(),
            types::BusinessWeeklyOpen {
                start_minute: 1980,
                end_minute: 2460
            }
            .into(),
        ]
    );
    assert!(asked[1].business_work_hours.is_none());

    client.set_business_location(profile.location.as_ref()).await.unwrap();
    let no_map = BusinessLocation {
        address: "Somewhere".into(),
        point: None,
    };
    client.set_business_location(Some(&no_map)).await.unwrap();
    client.set_business_location(None).await.unwrap();
    let asked = requests::<functions::account::UpdateBusinessLocation>(&dc);
    let Some(enums::InputGeoPoint::InputGeoPoint(point)) = &asked[0].geo_point else {
        panic!("no point")
    };
    assert_eq!((point.lat, point.long), (52.5, 13.4));
    assert_eq!(asked[0].address.as_deref(), Some("Main Street 1"));
    assert_eq!(
        (asked[1].geo_point.is_none(), asked[1].address.as_deref()),
        (true, Some("Somewhere"))
    );
    assert_eq!((asked[2].geo_point.is_none(), asked[2].address.is_none()), (true, true));

    client
        .set_greeting_message(Some(&GreetingMessage {
            shortcut_id: 1,
            recipients: Recipients::all(),
            inactive_days: 7,
        }))
        .await
        .unwrap();
    client.set_greeting_message(None).await.unwrap();
    let asked = requests::<functions::account::UpdateBusinessGreetingMessage>(&dc);
    let Some(enums::InputBusinessGreetingMessage::InputBusinessGreetingMessage(sent)) = &asked[0].message else {
        panic!("no greeting")
    };
    assert_eq!((sent.shortcut_id, sent.no_activity_days), (1, 7));
    assert_eq!(
        sent.recipients,
        types::InputBusinessRecipients {
            existing_chats: true,
            new_chats: true,
            contacts: true,
            non_contacts: true,
            exclude_selected: false,
            users: None,
        }
        .into()
    );
    assert!(asked[1].message.is_none());

    for schedule in [
        AwaySchedule::Always,
        AwaySchedule::OutsideWorkHours,
        AwaySchedule::Custom { from: 5, to: 9 },
    ] {
        client
            .set_away_message(Some(&AwayMessage {
                shortcut_id: 2,
                schedule,
                recipients: Recipients::all_but(vec![PeerId::User(ADA)]),
                offline_only: schedule == AwaySchedule::Always,
            }))
            .await
            .unwrap();
    }
    client.set_away_message(None).await.unwrap();
    let asked = requests::<functions::account::UpdateBusinessAwayMessage>(&dc);
    let sent: Vec<_> = asked
        .iter()
        .take(3)
        .map(|request| {
            let Some(enums::InputBusinessAwayMessage::InputBusinessAwayMessage(sent)) = &request.message else {
                panic!("no away message")
            };
            sent.clone()
        })
        .collect();
    assert_eq!(
        sent.iter().map(|sent| sent.schedule.clone()).collect::<Vec<_>>(),
        [
            enums::BusinessAwayMessageSchedule::Always,
            enums::BusinessAwayMessageSchedule::OutsideWorkHours,
            types::BusinessAwayMessageScheduleCustom {
                start_date: 5,
                end_date: 9
            }
            .into(),
        ]
    );
    assert_eq!(
        sent.iter()
            .map(|sent| (sent.shortcut_id, sent.offline_only))
            .collect::<Vec<_>>(),
        [(2, true), (2, false), (2, false)]
    );
    assert_eq!(
        sent[0].recipients,
        types::InputBusinessRecipients {
            existing_chats: true,
            new_chats: true,
            contacts: true,
            non_contacts: true,
            exclude_selected: true,
            users: Some(vec![input_user(ADA)]),
        }
        .into()
    );
    assert!(asked[3].message.is_none());

    client.set_business_intro(profile.intro.as_ref()).await.unwrap();
    client.set_business_intro(None).await.unwrap();
    let asked = requests::<functions::account::UpdateBusinessIntro>(&dc);
    assert_eq!(
        asked[0].intro,
        Some(
            types::InputBusinessIntro {
                title: "Welcome".into(),
                description: "Ask us anything".into(),
                sticker: None,
            }
            .into()
        )
    );
    assert!(asked[1].intro.is_none());

    let zones = client.timezones().await.unwrap();
    assert_eq!(
        zones
            .iter()
            .map(|zone| (zone.id.as_str(), zone.name.as_str(), zone.utc_offset))
            .collect::<Vec<_>>(),
        [("Europe/Berlin", "Berlin", 3600)]
    );
}

#[tokio::test]
async fn quick_replies_are_kept_and_sent() {
    let dc = fake().await;
    let client = client(&dc).await;

    let replies = client.quick_replies().await.unwrap();
    assert_eq!(
        replies
            .iter()
            .map(|reply| (reply.id, reply.shortcut.as_str(), reply.count, reply.top_message_id))
            .collect::<Vec<_>>(),
        [(1, "hello", 2, 12), (2, "away", 1, 20)]
    );
    assert_eq!(
        replies[0].top_message.as_ref().map(|message| message.text()),
        Some("second")
    );
    assert!(replies[1].top_message.is_none(), "not in the answer");

    assert!(client.check_quick_reply_shortcut("free").await.unwrap());
    assert!(!client.check_quick_reply_shortcut("taken").await.unwrap());
    client.rename_quick_reply(1, "hi").await.unwrap();
    client.delete_quick_reply(2).await.unwrap();
    client.reorder_quick_replies(&[2, 1]).await.unwrap();
    let renamed = &requests::<functions::messages::EditQuickReplyShortcut>(&dc)[0];
    assert_eq!((renamed.shortcut_id, renamed.shortcut.as_str()), (1, "hi"));
    assert_eq!(
        requests::<functions::messages::DeleteQuickReplyShortcut>(&dc)[0].shortcut_id,
        2
    );
    assert_eq!(
        requests::<functions::messages::ReorderQuickReplies>(&dc)[0].order,
        [2, 1]
    );

    let messages = client.quick_reply_messages(1).await.unwrap();
    assert_eq!(
        messages.iter().map(|message| message.id()).collect::<Vec<_>>(),
        [12, 11]
    );
    let asked = &requests::<functions::messages::GetQuickReplyMessages>(&dc)[0];
    assert_eq!((asked.shortcut_id, &asked.id), (1, &None));

    let saved = client.add_quick_reply_message("hello", "a third").await.unwrap();
    assert_eq!((saved.id(), saved.text()), (13, "a third"));
    let asked = &requests::<functions::messages::SendMessage>(&dc)[0];
    assert_eq!(asked.peer, enums::InputPeer::InputPeerSelf);
    assert_eq!(
        asked.quick_reply_shortcut,
        Some(
            types::InputQuickReplyShortcut {
                shortcut: "hello".into()
            }
            .into()
        )
    );

    let edited = client.edit_quick_reply_message(1, 11, "the first").await.unwrap();
    assert_eq!((edited.id(), edited.text()), (11, "the first"));
    let asked = &requests::<functions::messages::EditMessage>(&dc)[0];
    assert_eq!((asked.quick_reply_shortcut_id, asked.id), (Some(1), 11));
    assert_eq!(asked.peer, enums::InputPeer::InputPeerSelf);

    client.delete_quick_reply_messages(1, &[11]).await.unwrap();
    let deleted = &requests::<functions::messages::DeleteQuickReplyMessages>(&dc)[0];
    assert_eq!((deleted.shortcut_id, &deleted.id[..]), (1, &[11][..]));

    // All of them, oldest first, and back in the order sent.
    let sent = client.send_quick_reply(PeerId::User(ADA), 1, &[]).await.unwrap();
    assert_eq!(
        sent.iter().map(|message| message.text()).collect::<Vec<_>>(),
        ["copy of 11", "copy of 12"]
    );
    let sent = client.send_quick_reply(PeerId::User(ADA), 1, &[12]).await.unwrap();
    assert_eq!(
        sent.iter().map(|message| message.text()).collect::<Vec<_>>(),
        ["copy of 12"]
    );
    let asked = requests::<functions::messages::SendQuickReplyMessages>(&dc);
    assert_eq!((&asked[0].id[..], &asked[1].id[..]), (&[11, 12][..], &[12][..]));
    assert_eq!(
        asked[0].peer,
        types::InputPeerUser {
            user_id: ADA,
            access_hash: ADA * 7
        }
        .into()
    );
    assert_ne!(asked[0].random_id[0], asked[0].random_id[1]);
    assert_eq!(
        requests::<functions::messages::GetQuickReplyMessages>(&dc).len(),
        2,
        "once to find them all"
    );
}

#[tokio::test]
async fn chat_links_and_connected_bots() {
    let dc = fake().await;
    let client = client(&dc).await;

    let link = client
        .create_business_chat_link("**Hi**, a table please", Some("tables"))
        .await
        .unwrap();
    assert_eq!(link.link, "https://t.me/m/new");
    assert_eq!(link.slug(), "new");
    assert_eq!(
        (link.text.as_str(), link.title.as_deref(), link.views),
        ("Hi, a table please", Some("tables"), 3)
    );
    assert_eq!(link.entities.len(), 1);
    let asked = &requests::<functions::account::CreateBusinessChatLink>(&dc)[0];
    let enums::InputBusinessChatLink::InputBusinessChatLink(sent) = &asked.link;
    assert_eq!(
        sent.entities,
        Some(vec![types::MessageEntityBold { offset: 0, length: 2 }.into()])
    );

    let edited = client
        .edit_business_chat_link("https://t.me/m/new", "Plain", None)
        .await
        .unwrap();
    assert_eq!(
        (edited.slug(), edited.text.as_str(), edited.title.as_deref()),
        ("new", "Plain", None)
    );
    let asked = &requests::<functions::account::EditBusinessChatLink>(&dc)[0];
    let enums::InputBusinessChatLink::InputBusinessChatLink(sent) = &asked.link;
    assert_eq!((asked.slug.as_str(), &sent.entities), ("new", &None));

    client.delete_business_chat_link("t.me/m/new").await.unwrap();
    assert_eq!(
        requests::<functions::account::DeleteBusinessChatLink>(&dc)[0].slug,
        "new"
    );

    let links = client.business_chat_links().await.unwrap();
    assert_eq!(
        links
            .iter()
            .map(|link| (link.slug(), link.text.as_str(), link.views))
            .collect::<Vec<_>>(),
        [("abc", "Hi!", 9)]
    );

    let resolved = client.resolve_business_chat_link("https://t.me/m/xyz").await.unwrap();
    assert_eq!(
        (resolved.chat, resolved.text.as_str()),
        (PeerId::User(SHOP), "I'd like a table")
    );
    assert_eq!(
        requests::<functions::account::ResolveBusinessChatLink>(&dc)[0].slug,
        "xyz"
    );

    let bots = client.connected_bots().await.unwrap();
    assert_eq!(bots.len(), 1);
    let bot = &bots[0];
    assert_eq!(
        (bot.bot, &bot.rights, bot.device.as_deref(), bot.date),
        (PeerId::User(BOT), &rights(), Some("Phone"), Some(77))
    );
    assert_eq!(
        bot.recipients,
        Recipients {
            existing_chats: true,
            new_chats: true,
            users: vec![PeerId::User(ADA)],
            excluded: vec![PeerId::User(SHOP)],
            ..Recipients::default()
        }
    );

    client
        .connect_bot(PeerId::User(BOT), &bot.recipients, rights())
        .await
        .unwrap();
    client.disconnect_bot(PeerId::User(BOT)).await.unwrap();
    let asked = requests::<functions::account::UpdateConnectedBot>(&dc);
    assert_eq!((asked[0].deleted, &asked[0].rights), (false, &Some(rights().into())));
    assert_eq!(asked[0].bot, input_user(BOT));
    assert_eq!(
        asked[0].recipients,
        types::InputBusinessBotRecipients {
            existing_chats: true,
            new_chats: true,
            contacts: false,
            non_contacts: false,
            exclude_selected: false,
            users: Some(vec![input_user(ADA)]),
            exclude_users: Some(vec![input_user(SHOP)]),
        }
        .into()
    );
    assert_eq!((asked[1].deleted, &asked[1].rights), (true, &None));
    assert_eq!(
        asked[1].recipients,
        types::InputBusinessBotRecipients {
            existing_chats: false,
            new_chats: false,
            contacts: false,
            non_contacts: false,
            exclude_selected: false,
            users: None,
            exclude_users: None,
        }
        .into()
    );

    client.pause_connected_bot(PeerId::User(ADA), true).await.unwrap();
    client.pause_connected_bot(PeerId::User(ADA), false).await.unwrap();
    client.disable_connected_bot(PeerId::User(ADA)).await.unwrap();
    let paused = requests::<functions::account::ToggleConnectedBotPaused>(&dc);
    assert_eq!(
        paused.iter().map(|request| request.paused).collect::<Vec<_>>(),
        [true, false]
    );
    assert_eq!(
        requests::<functions::account::DisablePeerConnectedBot>(&dc)[0].peer,
        types::InputPeerUser {
            user_id: ADA,
            access_hash: ADA * 7
        }
        .into()
    );
}
