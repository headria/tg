//! Drafts, reports, read contents, unread marks and Saved Messages'
//! dialogs, against a fake data centre.

mod common;

use common::*;
use tg_client::{CachedPeer, Client, Draft, InputMessage, PeerId, PeerKind, ReportResult};
use tg_tl::{enums, functions, types, Deserializable, Identifiable, RemoteCall, Serializable};

const ME: i64 = 1000;
const ADA: i64 = 5;
const NEWS: i64 = 300;
/// How many chats the fake's Saved Messages holds messages from.
const SAVED: usize = 150;
/// The first of those chats; the rest follow.
const FIRST_SAVED: i64 = 10_000;

fn result<T: Serializable>(value: T) -> Vec<Action> {
    vec![Action::Result(value.to_bytes())]
}

fn ada_peer() -> enums::Peer {
    types::PeerUser { user_id: ADA }.into()
}

fn draft(peer: enums::Peer, draft: enums::DraftMessage) -> enums::Update {
    types::UpdateDraftMessage {
        peer,
        top_msg_id: Some(4),
        saved_peer_id: None,
        draft,
    }
    .into()
}

fn saved_page(offset_id: i32, limit: i32) -> Vec<Action> {
    // Dialog n's last message has id n + 1: the next page starts after it.
    let start = offset_id as usize;
    let end = (start + limit as usize).min(SAVED);
    let me: enums::Peer = types::PeerUser { user_id: ME }.into();
    let chat = |n: usize| FIRST_SAVED + n as i64;
    let messages = (start..end)
        .map(|n| {
            let mut message = fake_message(n as i32 + 1, me.clone(), 2_000 - n as i32, "saved");
            if let enums::Message::Message(message) = &mut message {
                message.saved_peer_id = Some(types::PeerUser { user_id: chat(n) }.into());
            }
            message
        })
        .collect();
    let dialogs = (start..end)
        .map(|n| {
            types::SavedDialog {
                pinned: n == 0,
                peer: types::PeerUser { user_id: chat(n) }.into(),
                top_message: n as i32 + 1,
            }
            .into()
        })
        .collect();
    let users = (start..end)
        .map(|n| fake_user(chat(n), chat(n) * 3, "Saved", &format!("saved{n}")))
        .collect();
    result(enums::messages::SavedDialogs::from(
        types::messages::SavedDialogsSlice {
            count: SAVED as i32,
            dialogs,
            messages,
            chats: Vec::new(),
            users,
        },
    ))
}

async fn fake() -> FakeDc {
    FakeDc::start(2, |call| {
        if call.is::<functions::messages::SaveDraft>()
            || call.is::<functions::messages::ClearAllDrafts>()
            || call.is::<functions::messages::ReportSpam>()
            || call.is::<functions::channels::ReadMessageContents>()
            || call.is::<functions::messages::ToggleSavedDialogPin>()
        {
            vec![Action::Result(true.to_bytes())]
        } else if call.is::<functions::messages::GetAllDrafts>() {
            let written = types::DraftMessage {
                no_webpage: false,
                invert_media: false,
                reply_to: Some(
                    types::InputReplyToMessage {
                        reply_to_msg_id: 9,
                        top_msg_id: Some(4),
                        reply_to_peer_id: None,
                        quote_text: None,
                        quote_entities: None,
                        quote_offset: None,
                        monoforum_peer_id: None,
                        todo_item_id: None,
                        poll_option: None,
                        quote_rich: None,
                    }
                    .into(),
                ),
                message: "half a thought".into(),
                entities: Some(vec![types::MessageEntityBold { offset: 0, length: 4 }.into()]),
                media: None,
                date: 50,
                effect: None,
                suggested_post: None,
                rich_message: None,
                ai_style: None,
            };
            let cleared = types::DraftMessageEmpty {
                date: Some(51),
                ai_style: None,
            };
            result(enums::Updates::from(types::Updates {
                updates: vec![
                    draft(ada_peer(), written.into()),
                    draft(types::PeerChannel { channel_id: NEWS }.into(), cleared.into()),
                ],
                users: Vec::new(),
                chats: Vec::new(),
                date: 1,
                seq: 0,
            }))
        } else if call.is::<functions::messages::Report>() {
            let request = functions::messages::Report::from_bytes(&call.query).unwrap();
            match (request.option.as_slice(), request.message.as_str()) {
                (b"", _) => result(enums::ReportResult::from(types::ReportResultChooseOption {
                    title: "Why?".into(),
                    options: vec![types::MessageReportOption {
                        text: "Spam".into(),
                        option: b"1".to_vec(),
                    }
                    .into()],
                })),
                (b"1", "") => result(enums::ReportResult::from(types::ReportResultAddComment {
                    optional: true,
                    option: b"1x".to_vec(),
                })),
                _ => result(enums::ReportResult::Reported),
            }
        } else if call.is::<functions::messages::ReadMessageContents>() {
            result(enums::messages::AffectedMessages::from(
                types::messages::AffectedMessages { pts: 0, pts_count: 0 },
            ))
        } else if call.is::<functions::messages::GetDialogUnreadMarks>() {
            let marks: Vec<enums::DialogPeer> = vec![
                types::DialogPeer { peer: ada_peer() }.into(),
                types::DialogPeerFolder { folder_id: 1 }.into(),
            ];
            result(marks)
        } else if call.is::<functions::messages::GetSavedDialogs>() {
            let request = functions::messages::GetSavedDialogs::from_bytes(&call.query).unwrap();
            saved_page(request.offset_id, request.limit)
        } else {
            panic!("an unexpected request");
        }
    })
    .await
}

fn known(id: PeerId, kind: PeerKind, hash: i64) -> CachedPeer {
    CachedPeer {
        id,
        kind,
        access_hash: Some(hash),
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
    session.peers = vec![
        known(PeerId::User(ADA), PeerKind::User, 55),
        known(PeerId::Channel(NEWS), PeerKind::Broadcast, 66),
    ];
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

fn ada() -> enums::InputPeer {
    types::InputPeerUser {
        user_id: ADA,
        access_hash: 55,
    }
    .into()
}

#[tokio::test]
async fn drafts_are_kept_listed_and_cleared() {
    let dc = fake().await;
    let client = client(&dc).await;
    let ada_id = PeerId::User(ADA);

    let mut message = InputMessage::html("<b>half</b> a thought");
    message.reply_to = Some(9);
    message.no_webpage = true;
    client.save_draft(ada_id, message).await.unwrap();
    client.clear_draft(ada_id).await.unwrap();
    client.save_draft(ada_id, "**bold** idea").await.unwrap();
    let saved = requests::<functions::messages::SaveDraft>(&dc);
    let last = saved.last().unwrap();
    assert_eq!(
        (last.message.as_str(), &last.entities),
        (
            "bold idea",
            &Some(vec![types::MessageEntityBold { offset: 0, length: 4 }.into()])
        )
    );
    assert_eq!(
        (&saved[0].peer, saved[0].message.as_str(), saved[0].no_webpage),
        (&ada(), "half a thought", true)
    );
    assert_eq!(
        saved[0].entities,
        Some(vec![types::MessageEntityBold { offset: 0, length: 4 }.into()])
    );
    let Some(enums::InputReplyTo::Message(reply)) = &saved[0].reply_to else {
        panic!("not a reply")
    };
    assert_eq!(reply.reply_to_msg_id, 9);
    assert_eq!(
        (saved[1].message.as_str(), &saved[1].reply_to, &saved[1].entities),
        ("", &None, &None)
    );

    assert_eq!(
        client.all_drafts().await.unwrap(),
        [Draft {
            chat: ada_id,
            topic: Some(4),
            text: "half a thought".into(),
            entities: vec![types::MessageEntityBold { offset: 0, length: 4 }.into()],
            reply_to: Some(9),
            date: 50,
        }]
    );
    client.clear_all_drafts().await.unwrap();
    assert_eq!(requests::<functions::messages::ClearAllDrafts>(&dc).len(), 1);
}

#[tokio::test]
async fn reports_follow_what_each_answer_asks() {
    let dc = fake().await;
    let client = client(&dc).await;
    let ada_id = PeerId::User(ADA);

    client.report_spam(ada_id).await.unwrap();
    assert_eq!(requests::<functions::messages::ReportSpam>(&dc)[0].peer, ada());

    let ReportResult::ChooseOption { title, options } = client.report(ada_id, &[3, 4], b"", "").await.unwrap() else {
        panic!("no options")
    };
    assert_eq!(
        (title.as_str(), options),
        ("Why?", vec![("Spam".to_owned(), b"1".to_vec())])
    );
    assert_eq!(
        client.report(ada_id, &[3, 4], b"1", "").await.unwrap(),
        ReportResult::AddComment {
            optional: true,
            option: b"1x".to_vec()
        }
    );
    assert_eq!(
        client.report(ada_id, &[3, 4], b"1x", "it's spam").await.unwrap(),
        ReportResult::Reported
    );
    let reports = requests::<functions::messages::Report>(&dc);
    assert_eq!(
        (&reports[2].peer, &reports[2].id, reports[2].message.as_str()),
        (&ada(), &vec![3, 4], "it's spam")
    );
}

#[tokio::test]
async fn contents_are_read_and_unread_marks_listed() {
    let dc = fake().await;
    let client = client(&dc).await;

    client.read_message_contents(PeerId::User(ADA), &[7, 8]).await.unwrap();
    assert_eq!(requests::<functions::messages::ReadMessageContents>(&dc)[0].id, [7, 8]);
    client.read_message_contents(PeerId::Channel(NEWS), &[9]).await.unwrap();
    let channel = &requests::<functions::channels::ReadMessageContents>(&dc)[0];
    assert_eq!(
        (&channel.channel, &channel.id),
        (
            &types::InputChannel {
                channel_id: NEWS,
                access_hash: 66
            }
            .into(),
            &vec![9]
        )
    );
    assert_eq!(requests::<functions::messages::ReadMessageContents>(&dc).len(), 1);

    assert_eq!(client.unread_marks().await.unwrap(), [PeerId::User(ADA)]);
}

#[tokio::test]
async fn saved_messages_dialogs_are_read_page_by_page() {
    let dc = fake().await;
    let client = client(&dc).await;

    let mut dialogs = client.saved_dialogs();
    let mut all = Vec::new();
    while let Some(dialog) = dialogs.next().await.unwrap() {
        all.push(dialog);
    }
    assert_eq!(all.len(), SAVED);
    assert!(all[0].pinned && !all[1].pinned);
    let last = &all[SAVED - 1];
    let chat = PeerId::User(FIRST_SAVED + SAVED as i64 - 1);
    assert_eq!(last.chat, chat);
    let top = last.top_message.as_ref().unwrap();
    assert_eq!((top.id(), top.saved_from()), (SAVED as i32, Some(chat)));

    let pages = requests::<functions::messages::GetSavedDialogs>(&dc);
    assert_eq!(pages.len(), 2);
    assert_eq!((pages[0].offset_id, pages[0].offset_date, pages[0].limit), (0, 0, 100));
    assert_eq!(pages[0].offset_peer, enums::InputPeer::Empty);
    // After the hundredth dialog: its top message and chat.
    assert_eq!((pages[1].offset_id, pages[1].offset_date), (100, 2_000 - 99));
    assert_eq!(
        pages[1].offset_peer,
        types::InputPeerUser {
            user_id: FIRST_SAVED + 99,
            access_hash: (FIRST_SAVED + 99) * 3
        }
        .into()
    );

    let mut few = client.saved_dialogs().limit(2);
    assert!(few.next().await.unwrap().is_some());
    assert!(few.next().await.unwrap().is_some());
    assert!(few.next().await.unwrap().is_none());
    assert_eq!(requests::<functions::messages::GetSavedDialogs>(&dc)[2].limit, 2);

    client.pin_saved_dialog(PeerId::User(ADA), true).await.unwrap();
    let pin = &requests::<functions::messages::ToggleSavedDialogPin>(&dc)[0];
    assert!(pin.pinned);
    assert_eq!(pin.peer, types::InputDialogPeer { peer: ada() }.into());
}
