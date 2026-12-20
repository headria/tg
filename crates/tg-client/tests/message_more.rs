//! Search calendars and positions, readers and reactors, poll voters, link
//! previews, fact checks, transcription, chat themes and pinned orders,
//! against a fake data centre.

mod common;

use common::*;
use tg_client::{
    CachedPeer, CalendarPeriod, ChatTheme, Client, FactCheck, PeerId, PeerKind, PeerReaction, PollVote, Reaction,
    SearchPosition, Transcription,
};
use tg_tl::{enums, functions, types, Deserializable, Identifiable, RemoteCall, Serializable};

const ME: i64 = 1000;
const ADA: i64 = 500;
const BEN: i64 = 501;
const GROUP: i64 = 300;
const BASIC: i64 = 77;

fn result<T: Serializable>(value: T) -> Vec<Action> {
    vec![Action::Result(value.to_bytes())]
}

fn ada() -> enums::Peer {
    types::PeerUser { user_id: ADA }.into()
}

fn group() -> enums::Peer {
    types::PeerChannel { channel_id: GROUP }.into()
}

fn messages(ids: &[i32]) -> enums::messages::Messages {
    types::messages::Messages {
        messages: ids.iter().map(|id| fake_message(*id, ada(), *id, "m")).collect(),
        topics: Vec::new(),
        chats: Vec::new(),
        users: Vec::new(),
    }
    .into()
}

fn no_updates(chats: Vec<enums::Chat>) -> enums::Updates {
    types::Updates {
        updates: Vec::new(),
        users: Vec::new(),
        chats,
        date: 1,
        seq: 0,
    }
    .into()
}

fn transcribed(pending: bool) -> enums::messages::TranscribedAudio {
    types::messages::TranscribedAudio {
        pending,
        transcription_id: 9,
        text: "hello".into(),
        trial_remains_num: (!pending).then_some(2),
        trial_remains_until_date: (!pending).then_some(500),
    }
    .into()
}

async fn fake() -> FakeDc {
    FakeDc::start(2, |call| {
        if call.is::<functions::messages::GetScheduledMessages>() {
            let request = functions::messages::GetScheduledMessages::from_bytes(&call.query).unwrap();
            result(messages(&request.id))
        } else if call.is::<functions::messages::GetSearchResultsCalendar>() {
            result(enums::messages::SearchResultsCalendar::from(
                types::messages::SearchResultsCalendar {
                    inexact: true,
                    count: 30,
                    min_date: 100,
                    min_msg_id: 4,
                    offset_id_offset: Some(2),
                    periods: vec![types::SearchResultsCalendarPeriod {
                        date: 86400,
                        min_msg_id: 5,
                        max_msg_id: 9,
                        count: 3,
                    }
                    .into()],
                    messages: vec![fake_message(9, ada(), 86500, "pic")],
                    chats: Vec::new(),
                    users: Vec::new(),
                },
            ))
        } else if call.is::<functions::messages::GetSearchResultsPositions>() {
            result(enums::messages::SearchResultsPositions::from(
                types::messages::SearchResultsPositions {
                    count: 12,
                    positions: vec![types::SearchResultPosition {
                        msg_id: 9,
                        date: 86500,
                        offset: 0,
                    }
                    .into()],
                },
            ))
        } else if call.is::<functions::messages::GetMessageReadParticipants>() {
            result(vec![enums::ReadParticipantDate::from(types::ReadParticipantDate {
                user_id: BEN,
                date: 70,
            })])
        } else if call.is::<functions::messages::GetOutboxReadDate>() {
            result(enums::OutboxReadDate::from(types::OutboxReadDate { date: 71 }))
        } else if call.is::<functions::messages::GetMessageReactionsList>() {
            let request = functions::messages::GetMessageReactionsList::from_bytes(&call.query).unwrap();
            let (peers, next): (Vec<i64>, Option<&str>) = match request.offset.as_deref() {
                None if request.reaction.is_some() => (vec![BEN], None),
                None => (vec![ADA, BEN], Some("p2")),
                Some("p2") => (vec![ME], Some("")),
                _ => (Vec::new(), Some("p9")),
            };
            result(enums::messages::MessageReactionsList::from(
                types::messages::MessageReactionsList {
                    count: 3,
                    reactions: peers
                        .iter()
                        .map(|id| {
                            types::MessagePeerReaction {
                                big: *id == ADA,
                                unread: *id == BEN,
                                my: *id == ME,
                                peer_id: types::PeerUser { user_id: *id }.into(),
                                date: *id as i32,
                                reaction: types::ReactionEmoji {
                                    emoticon: "👍".into()
                                }
                                .into(),
                            }
                            .into()
                        })
                        .collect(),
                    chats: Vec::new(),
                    users: Vec::new(),
                    next_offset: next.map(str::to_owned),
                },
            ))
        } else if call.is::<functions::messages::GetPollVotes>() {
            let request = functions::messages::GetPollVotes::from_bytes(&call.query).unwrap();
            let (votes, next): (Vec<enums::MessagePeerVote>, Option<&str>) = match request.offset.as_deref() {
                None => (
                    vec![
                        types::MessagePeerVote {
                            peer: ada(),
                            option: vec![0],
                            date: 1,
                        }
                        .into(),
                        types::MessagePeerVoteInputOption { peer: group(), date: 2 }.into(),
                    ],
                    Some("v2"),
                ),
                // An empty page ends it, though it names a next.
                Some("v2") => (
                    vec![types::MessagePeerVoteMultiple {
                        peer: types::PeerUser { user_id: BEN }.into(),
                        options: vec![vec![0], vec![1]],
                        date: 3,
                    }
                    .into()],
                    Some("v3"),
                ),
                _ => (Vec::new(), Some("v4")),
            };
            result(enums::messages::VotesList::from(types::messages::VotesList {
                count: 3,
                votes,
                chats: Vec::new(),
                users: Vec::new(),
                next_offset: next.map(str::to_owned),
            }))
        } else if call.is::<functions::messages::GetUnreadReactions>() {
            result(messages(&[21, 22]))
        } else if call.is::<functions::messages::GetUnreadPollVotes>() {
            result(messages(&[23]))
        } else if call.is::<functions::messages::GetRecentLocations>() {
            result(messages(&[24]))
        } else if call.is::<functions::messages::SearchSentMedia>() {
            result(messages(&[25]))
        } else if call.is::<functions::messages::ReadPollVotes>() {
            result(enums::messages::AffectedHistory::from(
                types::messages::AffectedHistory {
                    pts: 0,
                    pts_count: 0,
                    offset: 0,
                },
            ))
        } else if call.is::<functions::messages::GetWebPage>() {
            result(enums::messages::WebPage::from(types::messages::WebPage {
                webpage: types::WebPageNotModified {
                    cached_page_views: Some(4),
                }
                .into(),
                chats: Vec::new(),
                users: Vec::new(),
            }))
        } else if call.is::<functions::messages::GetWebPagePreview>() {
            result(enums::messages::WebPagePreview::from(types::messages::WebPagePreview {
                media: enums::MessageMedia::Empty,
                chats: Vec::new(),
                users: Vec::new(),
            }))
        } else if call.is::<functions::messages::GetFactCheck>() {
            result(vec![
                enums::FactCheck::from(types::FactCheck {
                    need_check: false,
                    country: Some("DE".into()),
                    text: Some(
                        types::TextWithEntities {
                            text: "Not true".into(),
                            entities: Vec::new(),
                        }
                        .into(),
                    ),
                    hash: 5,
                }),
                types::FactCheck {
                    need_check: true,
                    country: None,
                    text: None,
                    hash: 6,
                }
                .into(),
            ])
        } else if call.is::<functions::messages::TranscribeAudio>() {
            result(transcribed(false))
        } else if call.is::<functions::messages::TranscribeAudioFile>() {
            result(transcribed(true))
        } else if call.is::<functions::messages::GetTranscriptionLangs>() {
            let request = functions::messages::GetTranscriptionLangs::from_bytes(&call.query).unwrap();
            let langs: Vec<String> = if request.peer.is_some() {
                vec!["en".into()]
            } else {
                vec!["en".into(), "de".into()]
            };
            result(langs)
        } else if call.is::<functions::messages::GetTranscriptionModels>() {
            result(Vec::<enums::TranscriptionModel>::new())
        } else if call.is::<functions::messages::GetSplitRanges>() {
            result(vec![enums::MessageRange::from(types::MessageRange {
                min_id: 1,
                max_id: 99,
            })])
        } else if call.is::<functions::messages::GetMessageEditData>() {
            let request = functions::messages::GetMessageEditData::from_bytes(&call.query).unwrap();
            result(enums::messages::MessageEditData::from(
                types::messages::MessageEditData {
                    caption: request.id == 1,
                },
            ))
        } else if call.is::<functions::messages::GetDefaultHistoryTTL>() {
            result(enums::DefaultHistoryTTL::from(types::DefaultHistoryTTL {
                period: 86400,
            }))
        } else if call.is::<functions::messages::GetPinnedSavedDialogs>() {
            result(enums::messages::SavedDialogs::from(types::messages::SavedDialogs {
                dialogs: vec![types::SavedDialog {
                    pinned: true,
                    peer: ada(),
                    top_message: 1,
                }
                .into()],
                messages: Vec::new(),
                chats: Vec::new(),
                users: Vec::new(),
            }))
        } else if call.is::<functions::messages::MigrateChat>() {
            result(no_updates(vec![
                fake_group(BASIC, "Old", 3),
                fake_channel(GROUP + 1, 9, "New", "new", true),
            ]))
        } else if call.is::<functions::messages::ReceivedMessages>() {
            result(vec![enums::ReceivedNotifyMessage::from(types::ReceivedNotifyMessage {
                id: 40,
                flags: 0,
            })])
        } else if call.is::<functions::messages::GetFutureChatCreatorAfterLeave>() {
            result(fake_user(BEN, BEN * 7, "Ben", "ben"))
        } else if call.is::<functions::messages::EditFactCheck>()
            || call.is::<functions::messages::DeleteFactCheck>()
            || call.is::<functions::messages::GetExtendedMedia>()
            || call.is::<functions::messages::SetChatTheme>()
            || call.is::<functions::messages::SetChatWallPaper>()
            || call.is::<functions::messages::ReorderPinnedForumTopics>()
        {
            result(no_updates(Vec::new()))
        } else if call.is::<functions::messages::RateTranscribedAudio>()
            || call.is::<functions::messages::SetDefaultHistoryTTL>()
            || call.is::<functions::messages::SetDefaultReaction>()
            || call.is::<functions::messages::TogglePeerTranslations>()
            || call.is::<functions::messages::ReorderPinnedDialogs>()
            || call.is::<functions::messages::ReorderPinnedSavedDialogs>()
            || call.is::<functions::messages::HidePeerSettingsBar>()
            || call.is::<functions::messages::ReportNotSpam>()
        {
            result(true)
        } else {
            panic!(
                "an unexpected request {:08x}",
                u32::from_le_bytes(call.query[..4].try_into().unwrap())
            );
        }
    })
    .await
}

async fn client(dc: &FakeDc) -> Client {
    let mut session = session(2, &[2]);
    session.user_id = Some(ME);
    session.peers = [
        (PeerId::User(ADA), PeerKind::User, ADA * 7),
        (PeerId::User(BEN), PeerKind::User, BEN * 7),
        (PeerId::Channel(GROUP), PeerKind::Megagroup, GROUP * 7),
    ]
    .into_iter()
    .map(|(id, kind, hash)| CachedPeer {
        id,
        kind,
        access_hash: Some(hash),
        min: false,
        username: None,
        other_usernames: Vec::new(),
        phone: None,
        name: String::new(),
    })
    .collect();
    Client::connect(config(&[(2, dc)]), session).await.unwrap()
}

fn requests<R: RemoteCall + Deserializable + Identifiable>(dc: &FakeDc) -> Vec<R> {
    dc.calls()
        .iter()
        .filter(|call| call.is::<R>())
        .map(|call| R::from_bytes(&call.query).unwrap())
        .collect()
}

fn input_ada() -> enums::InputPeer {
    types::InputPeerUser {
        user_id: ADA,
        access_hash: ADA * 7,
    }
    .into()
}

fn input_group() -> enums::InputPeer {
    types::InputPeerChannel {
        channel_id: GROUP,
        access_hash: GROUP * 7,
    }
    .into()
}

fn photos() -> enums::MessagesFilter {
    enums::MessagesFilter::InputMessagesFilterPhotos
}

#[tokio::test]
async fn where_search_results_fall() {
    let dc = fake().await;
    let client = client(&dc).await;
    let ada = PeerId::User(ADA);

    let scheduled = client.scheduled_messages_by_id(ada, &[3, 4]).await.unwrap();
    assert_eq!(scheduled.iter().map(|m| m.id()).collect::<Vec<_>>(), [3, 4]);

    let calendar = client.search_calendar(ada, photos(), 50, 60).await.unwrap();
    assert_eq!(
        (
            calendar.count,
            calendar.inexact,
            calendar.min_date,
            calendar.min_message_id,
            calendar.offset_id_offset
        ),
        (30, true, 100, 4, Some(2))
    );
    assert_eq!(
        calendar.periods,
        [CalendarPeriod {
            date: 86400,
            min_message_id: 5,
            max_message_id: 9,
            count: 3,
        }]
    );
    assert_eq!(calendar.messages[0].id(), 9);
    let asked = &requests::<functions::messages::GetSearchResultsCalendar>(&dc)[0];
    assert_eq!(
        (
            asked.peer.clone(),
            asked.filter.clone(),
            asked.offset_id,
            asked.offset_date
        ),
        (input_ada(), photos(), 50, 60)
    );

    let (count, positions) = client.search_positions(ada, photos(), 9, 20).await.unwrap();
    assert_eq!(
        (count, positions),
        (
            12,
            vec![SearchPosition {
                message_id: 9,
                date: 86500,
                offset: 0
            }]
        )
    );
    let asked = &requests::<functions::messages::GetSearchResultsPositions>(&dc)[0];
    assert_eq!((asked.offset_id, asked.limit), (9, 20));

    let found = client.search_sent_media("cat", photos(), 5).await.unwrap();
    assert_eq!(found[0].id(), 25);
    let asked = &requests::<functions::messages::SearchSentMedia>(&dc)[0];
    assert_eq!((asked.q.as_str(), asked.limit), ("cat", 5));
}

#[tokio::test]
async fn readers_reactors_and_voters() {
    let dc = fake().await;
    let client = client(&dc).await;
    let chat = PeerId::Channel(GROUP);

    assert_eq!(client.read_by(chat, 5).await.unwrap(), [(PeerId::User(BEN), 70)]);
    assert_eq!(client.outbox_read_date(PeerId::User(ADA), 5).await.unwrap(), 71);
    let asked = &requests::<functions::messages::GetOutboxReadDate>(&dc)[0];
    assert_eq!((asked.peer.clone(), asked.msg_id), (input_ada(), 5));

    let mut reactors = client.reactors(chat, 5);
    assert_eq!(reactors.count(), None);
    let mut all = Vec::new();
    while let Some(reaction) = reactors.next().await.unwrap() {
        all.push(reaction);
    }
    assert!(reactors.next().await.unwrap().is_none());
    assert_eq!(reactors.count(), Some(3));
    assert_eq!(
        all.iter().map(|r| r.peer).collect::<Vec<_>>(),
        [PeerId::User(ADA), PeerId::User(BEN), PeerId::User(ME)]
    );
    assert_eq!(
        all[0],
        PeerReaction {
            peer: PeerId::User(ADA),
            reaction: Some(Reaction::from("👍")),
            date: ADA as i32,
            big: true,
            unread: false,
            my: false,
        }
    );
    assert!(all[1].unread && all[2].my);
    assert_eq!(
        requests::<functions::messages::GetMessageReactionsList>(&dc)
            .iter()
            .map(|r| (r.offset.clone(), r.limit, r.id))
            .collect::<Vec<_>>(),
        [(None, 100, 5), (Some("p2".into()), 100, 5)]
    );

    let mut thumbs = client.reactors(chat, 5).reaction(Reaction::from("👍"));
    assert_eq!(thumbs.next().await.unwrap().unwrap().peer, PeerId::User(BEN));
    assert!(thumbs.next().await.unwrap().is_none());
    assert_eq!(
        requests::<functions::messages::GetMessageReactionsList>(&dc)[2].reaction,
        Some(
            types::ReactionEmoji {
                emoticon: "👍".into()
            }
            .into()
        )
    );
    assert_eq!(requests::<functions::messages::GetMessageReactionsList>(&dc).len(), 3);

    let mut votes = client.poll_votes(chat, 6).option(&[0]);
    let mut all = Vec::new();
    while let Some(vote) = votes.next().await.unwrap() {
        all.push(vote);
    }
    assert!(votes.next().await.unwrap().is_none());
    assert_eq!(votes.count(), Some(3));
    assert_eq!(
        all,
        [
            PollVote {
                peer: PeerId::User(ADA),
                options: vec![vec![0]],
                date: 1,
            },
            PollVote {
                peer: PeerId::Channel(GROUP),
                options: Vec::new(),
                date: 2,
            },
            PollVote {
                peer: PeerId::User(BEN),
                options: vec![vec![0], vec![1]],
                date: 3,
            },
        ]
    );
    let asked = requests::<functions::messages::GetPollVotes>(&dc);
    assert_eq!(
        asked
            .iter()
            .map(|r| (r.offset.clone(), r.option.clone(), r.id))
            .collect::<Vec<_>>(),
        [
            (None, Some(vec![0]), 6),
            (Some("v2".into()), Some(vec![0]), 6),
            (Some("v3".into()), Some(vec![0]), 6),
        ]
    );

    let unread = client.unread_reactions(chat, Some(4), 10).await.unwrap();
    assert_eq!(unread.iter().map(|m| m.id()).collect::<Vec<_>>(), [21, 22]);
    let asked = &requests::<functions::messages::GetUnreadReactions>(&dc)[0];
    assert_eq!((asked.top_msg_id, asked.limit), (Some(4), 10));
    assert_eq!(client.unread_poll_votes(chat, None, 3).await.unwrap()[0].id(), 23);
    assert_eq!(requests::<functions::messages::GetUnreadPollVotes>(&dc)[0].limit, 3);
    client.read_poll_votes(chat, Some(4)).await.unwrap();
    let read = &requests::<functions::messages::ReadPollVotes>(&dc)[0];
    assert_eq!((read.peer.clone(), read.top_msg_id), (input_group(), Some(4)));
}

#[tokio::test]
async fn previews_fact_checks_and_transcription() {
    let dc = fake().await;
    let client = client(&dc).await;
    let chat = PeerId::Channel(GROUP);

    assert_eq!(client.recent_locations(chat, 4).await.unwrap()[0].id(), 24);
    assert_eq!(requests::<functions::messages::GetRecentLocations>(&dc)[0].limit, 4);
    assert_eq!(
        client.web_page("https://telegra.ph/x").await.unwrap(),
        types::WebPageNotModified {
            cached_page_views: Some(4)
        }
        .into()
    );
    assert_eq!(
        client.link_preview("see example.com", Vec::new()).await.unwrap(),
        enums::MessageMedia::Empty
    );
    let entities = vec![types::MessageEntityUrl { offset: 4, length: 11 }.into()];
    client.link_preview("see example.com", entities.clone()).await.unwrap();
    let asked = requests::<functions::messages::GetWebPagePreview>(&dc);
    assert_eq!(
        (asked[0].entities.clone(), asked[1].entities.clone()),
        (None, Some(entities))
    );

    assert_eq!(
        client.fact_checks(chat, &[1, 2]).await.unwrap(),
        [
            FactCheck {
                need_check: false,
                country: Some("DE".into()),
                text: Some(("Not true".into(), Vec::new())),
                hash: 5,
            },
            FactCheck {
                need_check: true,
                country: None,
                text: None,
                hash: 6,
            },
        ]
    );
    client.set_fact_check(chat, 1, "Context", Vec::new()).await.unwrap();
    let edit = &requests::<functions::messages::EditFactCheck>(&dc)[0];
    assert_eq!(
        (edit.msg_id, edit.text.clone()),
        (
            1,
            types::TextWithEntities {
                text: "Context".into(),
                entities: Vec::new()
            }
            .into()
        )
    );
    client.delete_fact_check(chat, 1).await.unwrap();
    assert_eq!(requests::<functions::messages::DeleteFactCheck>(&dc)[0].msg_id, 1);
    client.refresh_extended_media(chat, &[7, 8]).await.unwrap();
    assert_eq!(requests::<functions::messages::GetExtendedMedia>(&dc)[0].id, [7, 8]);

    assert_eq!(
        client.transcribe(chat, 3).await.unwrap(),
        Transcription {
            id: 9,
            text: "hello".into(),
            pending: false,
            trial: Some((2, 500)),
        }
    );
    let file: enums::InputFile = types::InputFile {
        id: 1,
        parts: 1,
        name: "a.ogg".into(),
        md5_checksum: String::new(),
    }
    .into();
    let pending = client.transcribe_file(file).await.unwrap();
    assert!(pending.pending && pending.trial.is_none());
    client.rate_transcription(chat, 3, 9, false).await.unwrap();
    let rated = &requests::<functions::messages::RateTranscribedAudio>(&dc)[0];
    assert_eq!((rated.msg_id, rated.transcription_id, rated.good), (3, 9, false));
    assert_eq!(client.transcription_languages(Some(chat)).await.unwrap(), ["en"]);
    assert_eq!(client.transcription_languages(None).await.unwrap(), ["en", "de"]);
    assert!(client.transcription_models(3).await.unwrap().is_empty());
    assert_eq!(
        requests::<functions::messages::GetTranscriptionModels>(&dc)[0].version,
        3
    );

    assert_eq!(client.split_ranges().await.unwrap(), [(1, 99)]);
    assert!(client.only_caption_editable(chat, 1).await.unwrap());
    assert!(!client.only_caption_editable(chat, 2).await.unwrap());
}

#[tokio::test]
async fn themes_settings_and_orders() {
    let dc = fake().await;
    let client = client(&dc).await;
    let ada = PeerId::User(ADA);

    for theme in [
        ChatTheme::None,
        ChatTheme::Emoji("🌸".into()),
        ChatTheme::Gift("Cake-1".into()),
    ] {
        client.set_chat_theme(ada, theme).await.unwrap();
    }
    assert_eq!(
        requests::<functions::messages::SetChatTheme>(&dc)
            .iter()
            .map(|r| r.theme.clone())
            .collect::<Vec<_>>(),
        [
            enums::InputChatTheme::Empty,
            types::InputChatTheme {
                emoticon: "🌸".into()
            }
            .into(),
            types::InputChatThemeUniqueGift { slug: "Cake-1".into() }.into(),
        ]
    );

    let wallpaper: enums::InputWallPaper = types::InputWallPaperSlug { slug: "sky".into() }.into();
    client
        .set_chat_wallpaper(ada, wallpaper.clone(), None, true)
        .await
        .unwrap();
    client.accept_chat_wallpaper(ada, 33).await.unwrap();
    client.revert_chat_wallpaper(ada).await.unwrap();
    let set = requests::<functions::messages::SetChatWallPaper>(&dc);
    assert_eq!(
        set.iter()
            .map(|s| (s.for_both, s.revert, s.wallpaper.clone(), s.id))
            .collect::<Vec<_>>(),
        [
            (true, false, Some(wallpaper), None),
            (false, false, None, Some(33)),
            (false, true, None, None),
        ]
    );

    assert_eq!(client.default_auto_delete().await.unwrap(), 86400);
    client.set_default_auto_delete(3600).await.unwrap();
    assert_eq!(
        requests::<functions::messages::SetDefaultHistoryTTL>(&dc)[0].period,
        3600
    );
    client.set_default_reaction(Reaction::from("❤")).await.unwrap();
    assert_eq!(
        requests::<functions::messages::SetDefaultReaction>(&dc)[0].reaction,
        types::ReactionEmoji { emoticon: "❤".into() }.into()
    );
    client.set_translation_disabled(ada, true).await.unwrap();
    let toggled = &requests::<functions::messages::TogglePeerTranslations>(&dc)[0];
    assert_eq!((toggled.disabled, toggled.peer.clone()), (true, input_ada()));

    client
        .reorder_pinned_dialogs(1, &[ada, PeerId::Channel(GROUP)], true)
        .await
        .unwrap();
    let order = &requests::<functions::messages::ReorderPinnedDialogs>(&dc)[0];
    assert_eq!(
        (order.force, order.folder_id, order.order.clone()),
        (
            true,
            1,
            vec![
                types::InputDialogPeer { peer: input_ada() }.into(),
                types::InputDialogPeer { peer: input_group() }.into(),
            ]
        )
    );
    client.reorder_pinned_saved_dialogs(&[ada], false).await.unwrap();
    let order = &requests::<functions::messages::ReorderPinnedSavedDialogs>(&dc)[0];
    assert_eq!(
        (order.force, order.order.clone()),
        (false, vec![types::InputDialogPeer { peer: input_ada() }.into()])
    );
    client
        .reorder_pinned_topics(PeerId::Channel(GROUP), &[3, 1], true)
        .await
        .unwrap();
    let order = &requests::<functions::messages::ReorderPinnedForumTopics>(&dc)[0];
    assert_eq!((order.force, order.order.clone()), (true, vec![3, 1]));
    let pinned = client.pinned_saved_dialogs().await.unwrap();
    assert_eq!(
        pinned.iter().map(|d| (d.chat, d.pinned)).collect::<Vec<_>>(),
        [(ada, true)]
    );

    assert_eq!(
        client.migrate_group(PeerId::Chat(BASIC)).await.unwrap(),
        PeerId::Channel(GROUP + 1)
    );
    assert_eq!(requests::<functions::messages::MigrateChat>(&dc)[0].chat_id, BASIC);
    assert!(client.migrate_group(ada).await.is_err());
    assert_eq!(requests::<functions::messages::MigrateChat>(&dc).len(), 1);

    client.hide_chat_bar(ada).await.unwrap();
    client.report_not_spam(ada).await.unwrap();
    assert_eq!(
        requests::<functions::messages::HidePeerSettingsBar>(&dc)[0].peer,
        input_ada()
    );
    assert_eq!(requests::<functions::messages::ReportNotSpam>(&dc)[0].peer, input_ada());
    assert_eq!(client.confirm_received(40).await.unwrap(), [(40, 0)]);
    let enums::User::User(owner) = client.future_owner_after_leaving(PeerId::Channel(GROUP)).await.unwrap() else {
        panic!("empty");
    };
    assert_eq!(owner.id, BEN);
}
