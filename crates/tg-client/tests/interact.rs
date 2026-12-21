//! Polls, reactions, forum topics, inline bots and buttons, against a fake
//! data centre.

mod common;

use std::sync::{Arc, Mutex};

use common::*;
use tg_client::keyboard::{self, InlineButton};
use tg_client::{
    CallbackAnswer, Client, CommandScope, InlineAnswer, InlineArticle, InputMessage, NewPoll, PeerId, Reaction,
    ReactionCount, TopicEdit,
};
use tg_tl::{enums, functions, types, Deserializable, Identifiable, RemoteCall, Serializable};

const ME: i64 = 1000;
const ADA: i64 = 5;
const BOT: i64 = 9;
const CLUB: i64 = 77;
const POLL: i64 = 4242;
/// How many topics the club's forum has.
const TOPICS: i32 = 150;
const NEW_TOPIC: i32 = 9000;

fn hash(id: i64) -> i64 {
    id * 7
}

fn result<T: Serializable>(value: T) -> Vec<Action> {
    vec![Action::Result(value.to_bytes())]
}

fn updates(updates: Vec<enums::Update>) -> Vec<Action> {
    result(enums::Updates::from(types::Updates {
        updates,
        users: Vec::new(),
        chats: Vec::new(),
        date: 1_700_000_000,
        seq: 0,
    }))
}

fn new_message(message: enums::Message) -> enums::Update {
    types::UpdateNewMessage {
        message,
        pts: 0,
        pts_count: 0,
    }
    .into()
}

fn text(text: &str) -> enums::TextWithEntities {
    types::TextWithEntities {
        text: text.to_owned(),
        entities: Vec::new(),
    }
    .into()
}

/// The poll as the server keeps it: each answer with its option bytes.
fn stored_poll(closed: bool) -> types::Poll {
    types::Poll {
        id: POLL,
        closed,
        public_voters: false,
        multiple_choice: false,
        quiz: false,
        open_answers: false,
        revoting_disabled: false,
        shuffle_answers: false,
        hide_results_until_close: false,
        creator: true,
        subscribers_only: false,
        question: text("Tea or coffee?"),
        answers: ["Tea", "Coffee"]
            .iter()
            .enumerate()
            .map(|(index, answer)| {
                types::PollAnswer {
                    text: text(answer),
                    option: vec![b'0' + index as u8],
                    media: None,
                    added_by: None,
                    date: None,
                }
                .into()
            })
            .collect(),
        close_period: None,
        close_date: None,
        countries_iso2: None,
        hash: 1,
    }
}

fn results(votes: &[(i32, bool)]) -> enums::PollResults {
    types::PollResults {
        min: false,
        has_unread_votes: false,
        can_view_stats: false,
        results: Some(
            votes
                .iter()
                .enumerate()
                .map(|(index, (voters, chosen))| {
                    types::PollAnswerVoters {
                        chosen: *chosen,
                        correct: false,
                        option: vec![b'0' + index as u8],
                        voters: Some(*voters),
                        // Both or neither: they share a flag.
                        recent_voters: Some(Vec::new()),
                    }
                    .into()
                })
                .collect(),
        ),
        total_voters: Some(votes.iter().map(|(voters, _)| voters).sum()),
        recent_voters: None,
        solution: None,
        solution_entities: None,
        solution_media: None,
    }
    .into()
}

fn poll_message(id: i32, closed: bool) -> enums::Message {
    let mut message = fake_message(id, PeerId::User(ADA).to_peer(), 1_700_000_000, "");
    if let enums::Message::Message(m) = &mut message {
        m.media = Some(
            types::MessageMediaPoll {
                poll: stored_poll(closed).into(),
                results: Box::new(results(&[(2, false), (1, false)])),
                attached_media: None,
            }
            .into(),
        );
    }
    message
}

fn notify_settings() -> enums::PeerNotifySettings {
    let mut bytes = Vec::new();
    no_notify_settings(&mut bytes);
    enums::PeerNotifySettings::from_bytes(&bytes).unwrap()
}

/// Topic `id`, whose last message is `id * 10`.
fn topic(id: i32) -> enums::ForumTopic {
    types::ForumTopic {
        my: false,
        closed: id % 2 == 0,
        pinned: false,
        short: false,
        hidden: false,
        title_missing: false,
        id,
        date: 1_600_000_000 + id,
        peer: PeerId::Channel(CLUB).to_peer(),
        title: format!("Topic {id}"),
        icon_color: 0x6FB9F0,
        icon_emoji_id: None,
        top_message: id * 10,
        read_inbox_max_id: 0,
        read_outbox_max_id: 0,
        unread_count: id,
        unread_mentions_count: 0,
        unread_reactions_count: 0,
        unread_poll_votes_count: 0,
        from_id: PeerId::User(ADA).to_peer(),
        notify_settings: notify_settings(),
        draft: None,
    }
    .into()
}

/// The club's topics after `offset_topic`, newest first, as one page.
fn topics_page(request: &functions::messages::GetForumTopics) -> enums::messages::ForumTopics {
    let below = if request.offset_topic == 0 {
        TOPICS + 1
    } else {
        request.offset_topic
    };
    let ids: Vec<i32> = (1..below).rev().take(request.limit as usize).collect();
    types::messages::ForumTopics {
        order_by_create_date: false,
        top_icons: None,
        count: TOPICS,
        topics: ids.iter().map(|id| topic(*id)).collect(),
        messages: ids
            .iter()
            .map(|id| fake_message(id * 10, PeerId::Channel(CLUB).to_peer(), 1_700_000_000 + id, "hi"))
            .collect(),
        chats: Vec::new(),
        users: Vec::new(),
        pts: 1,
    }
    .into()
}

fn bot_results() -> enums::messages::BotResults {
    let article = |id: &str, title: &str| {
        types::BotInlineResult {
            id: id.to_owned(),
            r#type: "article".to_owned(),
            title: Some(title.to_owned()),
            description: Some(format!("about {title}")),
            url: None,
            thumb: None,
            content: None,
            send_message: types::BotInlineMessageText {
                no_webpage: false,
                invert_media: false,
                message: title.to_owned(),
                entities: None,
                reply_markup: None,
            }
            .into(),
        }
        .into()
    };
    types::messages::BotResults {
        gallery: false,
        query_id: 555,
        next_offset: Some("2".to_owned()),
        switch_pm: Some(
            types::InlineBotSwitchPM {
                text: "Sign in".to_owned(),
                start_param: "login".to_owned(),
            }
            .into(),
        ),
        switch_webview: None,
        results: vec![article("a", "Apples"), article("b", "Bananas")],
        cache_time: 300,
        users: Vec::new(),
    }
    .into()
}

/// How many times `messages.deleteTopicHistory` has been answered.
#[derive(Default)]
struct Seen {
    topic_deletes: usize,
}

async fn dc() -> FakeDc {
    let seen: Arc<Mutex<Seen>> = Arc::default();
    FakeDc::start(2, move |call| {
        let query = &call.query;
        if call.is::<functions::contacts::ResolveUsername>() {
            result(enums::contacts::ResolvedPeer::from(types::contacts::ResolvedPeer {
                peer: PeerId::User(ADA).to_peer(),
                chats: vec![fake_channel(CLUB, hash(CLUB), "Club", "club", true)],
                users: vec![
                    fake_user(ADA, hash(ADA), "Ada", "ada"),
                    fake_user(BOT, hash(BOT), "Bot", "a_bot"),
                ],
            }))
        } else if call.is::<functions::messages::SendMedia>() {
            let request = functions::messages::SendMedia::from_bytes(query).unwrap();
            updates(vec![
                types::UpdateMessageID {
                    id: 40,
                    random_id: request.random_id,
                }
                .into(),
                new_message(poll_message(40, false)),
            ])
        } else if call.is::<functions::messages::SendVote>() {
            let request = functions::messages::SendVote::from_bytes(query).unwrap();
            let chosen = |option: u8| request.options.contains(&vec![option]);
            updates(vec![types::UpdateMessagePoll {
                peer: None,
                msg_id: None,
                top_msg_id: None,
                poll_id: POLL,
                poll: None,
                results: results(&[
                    (2 + i32::from(chosen(b'0')), chosen(b'0')),
                    (1 + i32::from(chosen(b'1')), chosen(b'1')),
                ]),
            }
            .into()])
        } else if call.is::<functions::messages::GetPollResults>() {
            updates(vec![types::UpdateMessagePoll {
                peer: None,
                msg_id: None,
                top_msg_id: None,
                poll_id: POLL,
                poll: None,
                results: results(&[(5, false), (6, false)]),
            }
            .into()])
        } else if call.is::<functions::messages::EditMessage>() {
            let request = functions::messages::EditMessage::from_bytes(query).unwrap();
            let Some(enums::InputMedia::Poll(media)) = request.media else {
                panic!("only polls are edited here")
            };
            let enums::Poll::Poll(poll) = media.poll;
            updates(vec![types::UpdateEditMessage {
                message: poll_message(request.id, poll.closed),
                pts: 0,
                pts_count: 0,
            }
            .into()])
        } else if call.is::<functions::messages::SendReaction>() {
            updates(Vec::new())
        } else if call.is::<functions::messages::GetMessagesReactions>() {
            let request = functions::messages::GetMessagesReactions::from_bytes(query).unwrap();
            updates(
                request
                    .id
                    .iter()
                    .map(|id| {
                        types::UpdateMessageReactions {
                            peer: PeerId::User(ADA).to_peer(),
                            msg_id: *id,
                            top_msg_id: None,
                            saved_peer_id: None,
                            reactions: types::MessageReactions {
                                min: false,
                                can_see_list: false,
                                reactions_as_tags: false,
                                results: vec![
                                    types::ReactionCount {
                                        chosen_order: Some(0),
                                        reaction: Reaction::from("👍").to_raw(),
                                        count: *id,
                                    }
                                    .into(),
                                    types::ReactionCount {
                                        chosen_order: None,
                                        reaction: Reaction::CustomEmoji(3).to_raw(),
                                        count: 1,
                                    }
                                    .into(),
                                ],
                                recent_reactions: None,
                                top_reactors: None,
                            }
                            .into(),
                        }
                        .into()
                    })
                    .collect(),
            )
        } else if call.is::<functions::messages::SetChatAvailableReactions>() {
            vec![Action::Error(400, "CHAT_NOT_MODIFIED")]
        } else if call.is::<functions::messages::GetForumTopics>() {
            result(topics_page(
                &functions::messages::GetForumTopics::from_bytes(query).unwrap(),
            ))
        } else if call.is::<functions::messages::GetForumTopicsByID>() {
            let request = functions::messages::GetForumTopicsByID::from_bytes(query).unwrap();
            let enums::messages::ForumTopics::ForumTopics(mut page) =
                topics_page(&functions::messages::GetForumTopics {
                    peer: request.peer,
                    q: None,
                    icon_emoji_id: None,
                    closed: None,
                    offset_date: 0,
                    offset_id: 0,
                    offset_topic: 0,
                    limit: TOPICS,
                });
            page.topics.retain(|topic| match topic {
                enums::ForumTopic::ForumTopic(topic) => request.topics.contains(&topic.id),
                enums::ForumTopic::Deleted(_) => false,
            });
            result(enums::messages::ForumTopics::from(page))
        } else if call.is::<functions::messages::CreateForumTopic>() {
            let request = functions::messages::CreateForumTopic::from_bytes(query).unwrap();
            let created = types::MessageService {
                out: true,
                mentioned: false,
                media_unread: false,
                reactions_are_possible: false,
                silent: false,
                post: false,
                legacy: false,
                id: NEW_TOPIC,
                from_id: Some(PeerId::User(ME).to_peer()),
                peer_id: PeerId::Channel(CLUB).to_peer(),
                saved_peer_id: None,
                reply_to: None,
                date: 1_700_000_000,
                action: types::MessageActionTopicCreate {
                    title_missing: false,
                    title: request.title,
                    icon_color: request.icon_color.unwrap_or_default(),
                    icon_emoji_id: request.icon_emoji_id,
                }
                .into(),
                reactions: None,
                ttl_period: None,
            };
            updates(vec![
                types::UpdateMessageID {
                    id: NEW_TOPIC,
                    random_id: request.random_id,
                }
                .into(),
                types::UpdateNewChannelMessage {
                    message: created.into(),
                    pts: 0,
                    pts_count: 0,
                }
                .into(),
            ])
        } else if call.is::<functions::messages::EditForumTopic>() {
            vec![Action::Error(400, "TOPIC_NOT_MODIFIED")]
        } else if call.is::<functions::messages::UpdatePinnedForumTopic>()
            || call.is::<functions::channels::ToggleForum>()
        {
            updates(Vec::new())
        } else if call.is::<functions::messages::DeleteTopicHistory>() {
            let mut seen = seen.lock().unwrap();
            seen.topic_deletes += 1;
            // Two parts left, then one, then none.
            let offset = 3 - seen.topic_deletes as i32;
            result(enums::messages::AffectedHistory::from(
                types::messages::AffectedHistory {
                    pts: 0,
                    pts_count: 0,
                    offset: offset.max(0),
                },
            ))
        } else if call.is::<functions::messages::SendMessage>() {
            let request = functions::messages::SendMessage::from_bytes(query).unwrap();
            updates(vec![
                types::UpdateMessageID {
                    id: 42,
                    random_id: request.random_id,
                }
                .into(),
                new_message(fake_message(
                    42,
                    PeerId::User(ADA).to_peer(),
                    1_700_000_000,
                    &request.message,
                )),
            ])
        } else if call.is::<functions::messages::SetTyping>() {
            result(true)
        } else if call.is::<functions::messages::GetMessagesViews>() {
            let request = functions::messages::GetMessagesViews::from_bytes(query).unwrap();
            let views = request
                .id
                .iter()
                .map(|id| {
                    types::MessageViews {
                        views: Some(*id * 10),
                        forwards: Some(1),
                        replies: None,
                    }
                    .into()
                })
                .collect();
            result(enums::messages::MessageViews::from(types::messages::MessageViews {
                views,
                chats: Vec::new(),
                users: Vec::new(),
            }))
        } else if call.is::<functions::messages::SummarizeText>() {
            result(text("In short: fruit"))
        } else if call.is::<functions::payments::ResolveStarGiftOffer>() {
            updates(Vec::new())
        } else if call.is::<functions::messages::GetInlineBotResults>() {
            result(bot_results())
        } else if call.is::<functions::messages::SendInlineBotResult>() {
            let request = functions::messages::SendInlineBotResult::from_bytes(query).unwrap();
            updates(vec![
                types::UpdateMessageID {
                    id: 41,
                    random_id: request.random_id,
                }
                .into(),
                new_message(fake_message(41, PeerId::User(ADA).to_peer(), 1_700_000_000, "Bananas")),
            ])
        } else if call.is::<functions::messages::GetBotCallbackAnswer>() {
            let request = functions::messages::GetBotCallbackAnswer::from_bytes(query).unwrap();
            result(enums::messages::BotCallbackAnswer::from(
                types::messages::BotCallbackAnswer {
                    alert: true,
                    has_url: false,
                    native_ui: false,
                    message: Some(format!("pressed {}", String::from_utf8_lossy(&request.data.unwrap()))),
                    url: None,
                    cache_time: 5,
                },
            ))
        } else if call.is::<functions::messages::StartBot>() {
            updates(Vec::new())
        } else if call.is::<functions::messages::SetBotCallbackAnswer>()
            || call.is::<functions::messages::SetInlineBotResults>()
            || call.is::<functions::messages::SetBotPrecheckoutResults>()
            || call.is::<functions::bots::SetBotCommands>()
            || call.is::<functions::bots::ResetBotCommands>()
            || call.is::<functions::bots::SetBotInfo>()
        {
            result(true)
        } else if call.is::<functions::auth::ExportAuthorization>() {
            result(enums::auth::ExportedAuthorization::from(
                types::auth::ExportedAuthorization {
                    id: 9,
                    bytes: b"ticket".to_vec(),
                },
            ))
        } else if call.is::<functions::bots::GetBotCommands>() {
            let commands: Vec<enums::BotCommand> = vec![types::BotCommand {
                ephemeral: false,
                command: "start".to_owned(),
                description: "Starts".to_owned(),
            }
            .into()];
            result(commands)
        } else {
            panic!(
                "a request the fake doesn't know: {:08x}",
                u32::from_le_bytes(query[..4].try_into().unwrap())
            );
        }
    })
    .await
}

async fn client(dc: &FakeDc) -> Client {
    let mut session = session(2, &[2]);
    session.user_id = Some(ME);
    let client = Client::connect(config(&[(2, dc)]), session).await.unwrap();
    client.resolve_username("ada").await.unwrap();
    client
}

fn requests<R: RemoteCall + Deserializable + Identifiable>(dc: &FakeDc) -> Vec<R> {
    dc.calls()
        .iter()
        .filter(|call| call.is::<R>())
        .map(|call| R::from_bytes(&call.query).unwrap())
        .collect()
}

#[tokio::test]
async fn polls_are_sent_voted_in_and_closed() {
    let dc = dc().await;
    let client = client(&dc).await;
    let poll = NewPoll::new("Tea or coffee?", ["Tea", "Coffee"]).public_voters();
    let message = client
        .send_message(PeerId::User(ADA), InputMessage::default().poll(poll))
        .await
        .unwrap();
    assert_eq!(message.id(), 40);
    let [sent] = &requests::<functions::messages::SendMedia>(&dc)[..] else {
        panic!("one poll sent")
    };
    let enums::InputMedia::Poll(media) = &sent.media else {
        panic!("not a poll")
    };
    let enums::Poll::Poll(sent_poll) = &media.poll;
    assert!(sent_poll.public_voters && !sent_poll.quiz);
    assert_eq!(media.correct_answers, None);

    let before = message.poll_results().unwrap();
    assert_eq!((before.total_voters, before.answers[0].voters), (Some(3), 2));

    let after = client.vote(&message, &[1]).await.unwrap();
    assert_eq!(
        requests::<functions::messages::SendVote>(&dc)[0].options,
        [b"1".to_vec()]
    );
    let votes: Vec<(i32, bool)> = after
        .answers
        .iter()
        .map(|answer| (answer.voters, answer.chosen))
        .collect();
    assert_eq!(votes, [(2, false), (2, true)]);
    assert!(client.vote(&message, &[2]).await.is_err(), "the poll has two answers");

    message.retract_vote(&client).await.unwrap();
    assert!(requests::<functions::messages::SendVote>(&dc)[1].options.is_empty());

    let now = client.poll_results(PeerId::User(ADA), 40).await.unwrap();
    assert_eq!(now.total_voters, Some(11));

    let closed = client.close_poll(&message).await.unwrap();
    assert!(closed.poll().unwrap().closed);
    let edit = &requests::<functions::messages::EditMessage>(&dc)[0];
    let Some(enums::InputMedia::Poll(media)) = &edit.media else {
        panic!("the edit carries the poll")
    };
    let enums::Poll::Poll(poll) = &media.poll;
    assert_eq!((poll.id, poll.closed), (POLL, true));
}

#[tokio::test]
async fn reactions_are_set_and_counted() {
    let dc = dc().await;
    let client = client(&dc).await;
    let chat = PeerId::User(ADA);
    client
        .react(chat, 7, &["👍".into(), Reaction::CustomEmoji(3)], true)
        .await
        .unwrap();
    client.react(chat, 7, &[], false).await.unwrap();
    let sent: Vec<(bool, Option<Vec<enums::Reaction>>)> = requests::<functions::messages::SendReaction>(&dc)
        .into_iter()
        .map(|request| (request.big, request.reaction))
        .collect();
    assert_eq!(
        sent,
        [
            (
                true,
                Some(vec![Reaction::from("👍").to_raw(), Reaction::CustomEmoji(3).to_raw()])
            ),
            (false, Some(Vec::new())),
        ]
    );

    let counts = client.message_reactions(chat, &[7, 8]).await.unwrap();
    assert_eq!(counts.len(), 2);
    assert_eq!(
        counts[1],
        (
            8,
            vec![
                ReactionCount {
                    reaction: "👍".into(),
                    count: 8,
                    chosen_order: Some(0)
                },
                ReactionCount {
                    reaction: Reaction::CustomEmoji(3),
                    count: 1,
                    chosen_order: None
                },
            ]
        )
    );

    // Setting what is already set isn't an error.
    let club = PeerId::Channel(CLUB);
    client.set_chat_reactions(club, &["❤".into()]).await.unwrap();
    client.allow_all_reactions(club, true).await.unwrap();
    client.set_chat_reactions(club, &[]).await.unwrap();
    let available: Vec<enums::ChatReactions> = requests::<functions::messages::SetChatAvailableReactions>(&dc)
        .into_iter()
        .map(|request| request.available_reactions)
        .collect();
    assert!(matches!(
        &available[..],
        [enums::ChatReactions::Some(_), enums::ChatReactions::All(all), enums::ChatReactions::None] if all.allow_custom
    ));
}

#[tokio::test]
async fn topics_are_listed_page_by_page_and_run() {
    let dc = dc().await;
    let client = client(&dc).await;
    let club = PeerId::Channel(CLUB);
    let mut topics = client.topics(club);
    let mut ids = Vec::new();
    while let Some(topic) = topics.next().await.unwrap() {
        ids.push(topic.id);
    }
    assert_eq!(topics.total(), Some(TOPICS as usize));
    assert_eq!(ids, (1..=TOPICS).rev().collect::<Vec<_>>());
    let pages: Vec<(i32, i32, i32)> = requests::<functions::messages::GetForumTopics>(&dc)
        .iter()
        .map(|request| (request.offset_date, request.offset_id, request.offset_topic))
        .collect();
    // The next page starts at the last topic's last message, by its date.
    assert_eq!(pages, [(0, 0, 0), (1_700_000_051, 510, 51)]);

    let found = client.get_topics(club, &[3, 999, 8]).await.unwrap();
    let found: Vec<Option<(i32, bool, PeerId)>> = found
        .iter()
        .map(|topic| topic.as_ref().map(|topic| (topic.id, topic.closed, topic.creator)))
        .collect();
    assert_eq!(
        found,
        [
            Some((3, false, PeerId::User(ADA))),
            None,
            Some((8, true, PeerId::User(ADA)))
        ]
    );

    let id = client.create_topic(club, "News", Some(0x6FB9F0), None).await.unwrap();
    assert_eq!(id, NEW_TOPIC);
    assert_eq!(requests::<functions::messages::CreateForumTopic>(&dc)[0].title, "News");

    client
        .edit_topic(club, id, TopicEdit::default().title("Old news").closed(true))
        .await
        .unwrap();
    let edit = &requests::<functions::messages::EditForumTopic>(&dc)[0];
    assert_eq!(
        (edit.title.as_deref(), edit.closed, edit.hidden),
        (Some("Old news"), Some(true), None)
    );
    client.pin_topic(club, id, true).await.unwrap();
    client.delete_topic(club, id).await.unwrap();
    // Until the server says nothing is left.
    assert_eq!(requests::<functions::messages::DeleteTopicHistory>(&dc).len(), 3);
    client.set_forum(club, true).await.unwrap();
    assert!(requests::<functions::channels::ToggleForum>(&dc)[0].enabled);
}

#[tokio::test]
async fn inline_results_and_buttons_from_a_user() {
    let dc = dc().await;
    let client = client(&dc).await;
    let (bot, chat) = (PeerId::User(BOT), PeerId::User(ADA));
    let answer = client.inline_query(bot, chat, "fruit", "").await.unwrap();
    assert_eq!(answer.next_offset.as_deref(), Some("2"));
    assert_eq!(answer.switch_pm, Some(("Sign in".to_owned(), "login".to_owned())));
    let titles: Vec<(&str, &str, Option<&str>)> = answer
        .results
        .iter()
        .map(|result| (result.id(), result.kind(), result.title()))
        .collect();
    assert_eq!(
        titles,
        [("a", "article", Some("Apples")), ("b", "article", Some("Bananas"))]
    );
    assert_eq!(
        requests::<functions::messages::GetInlineBotResults>(&dc)[0].query,
        "fruit"
    );

    let sent = client.send_inline_result(chat, &answer.results[1]).await.unwrap();
    assert_eq!((sent.id(), sent.text()), (41, "Bananas"));
    let request = &requests::<functions::messages::SendInlineBotResult>(&dc)[0];
    assert_eq!((request.query_id, request.id.as_str()), (555, "b"));

    let again = sent.answer_inline_result(&client, &answer.results[0]).await.unwrap();
    assert_eq!(again.id(), 41);
    let request = &requests::<functions::messages::SendInlineBotResult>(&dc)[1];
    assert_eq!(request.id, "a");
    assert_eq!(request.peer, client.input_peer(chat).await.unwrap());

    let answer = client.press_button(chat, 41, b"yes").await.unwrap();
    assert_eq!(
        answer,
        CallbackAnswer {
            message: Some("pressed yes".to_owned()),
            alert: true,
            url: None,
            cache_time: 5
        }
    );
    client.start_bot(bot, bot, "ref").await.unwrap();
    assert_eq!(requests::<functions::messages::StartBot>(&dc)[0].start_param, "ref");
}

#[tokio::test]
async fn a_bot_answers_and_lists_its_commands() {
    let dc = dc().await;
    let client = client(&dc).await;
    client
        .answer_callback_query(1, CallbackAnswer::text("done").alert().cache_time(9))
        .await
        .unwrap();
    let answer = &requests::<functions::messages::SetBotCallbackAnswer>(&dc)[0];
    assert_eq!(
        (
            answer.query_id,
            answer.alert,
            answer.message.as_deref(),
            answer.cache_time
        ),
        (1, true, Some("done"), 9)
    );

    let buttons = keyboard::inline([vec![InlineButton::callback("More", "more")]]);
    let results = vec![
        InlineArticle::article("1", "Hello", InputMessage::html("<b>Hi</b>").reply_markup(buttons)),
        InlineArticle::photo_url("2", "https://example.org/a.jpg", "a cat"),
    ];
    let answer = InlineAnswer {
        cache_time: 60,
        personal: true,
        next_offset: Some("20".to_owned()),
        ..InlineAnswer::default()
    };
    client.answer_inline_query(2, results, answer).await.unwrap();
    let request = &requests::<functions::messages::SetInlineBotResults>(&dc)[0];
    assert_eq!(
        (
            request.query_id,
            request.private,
            request.cache_time,
            request.next_offset.as_deref()
        ),
        (2, true, 60, Some("20"))
    );
    let enums::InputBotInlineResult::InputBotInlineResult(article) = &request.results[0] else {
        panic!("not an article")
    };
    let enums::InputBotInlineMessage::Text(message) = &article.send_message else {
        panic!("an article sends text")
    };
    assert_eq!(message.message, "Hi");
    assert_eq!(message.entities.as_ref().map(Vec::len), Some(1));
    assert!(message.reply_markup.is_some());

    client
        .set_bot_commands(
            &[("/start", "Starts"), ("help", "Helps")],
            CommandScope::ChatMember(PeerId::Channel(CLUB), PeerId::User(ADA)),
            "en",
        )
        .await
        .unwrap();
    let request = &requests::<functions::bots::SetBotCommands>(&dc)[0];
    let commands: Vec<&str> = request
        .commands
        .iter()
        .map(|enums::BotCommand::BotCommand(command)| command.command.as_str())
        .collect();
    assert_eq!(commands, ["start", "help"]);
    let enums::BotCommandScope::PeerUser(scope) = &request.scope else {
        panic!("not one member's scope")
    };
    assert!(matches!(&scope.peer, enums::InputPeer::Channel(channel) if channel.access_hash == hash(CLUB)));
    assert!(matches!(&scope.user_id, enums::InputUser::InputUser(user) if user.user_id == ADA));
    assert_eq!(
        client.bot_commands(CommandScope::Default, "").await.unwrap(),
        [("start".to_owned(), "Starts".to_owned())]
    );
    client
        .delete_bot_commands(CommandScope::AllGroupChats, "")
        .await
        .unwrap();
    assert!(matches!(
        requests::<functions::bots::ResetBotCommands>(&dc)[0].scope,
        enums::BotCommandScope::Chats
    ));
    client.answer_pre_checkout_query(3, Some("sold out")).await.unwrap();
    let check = &requests::<functions::messages::SetBotPrecheckoutResults>(&dc)[0];
    assert_eq!((check.success, check.error.as_deref()), (false, Some("sold out")));
    client.set_bot_info("", None, Some("about"), None).await.unwrap();
}

#[tokio::test]
async fn an_inline_message_is_edited_where_it_lives() {
    let home = dc().await;
    let mut authorized = false;
    let other = FakeDc::start(4, move |call| {
        if call.is::<functions::auth::ImportAuthorization>() {
            let request = functions::auth::ImportAuthorization::from_bytes(&call.query).unwrap();
            assert_eq!((request.id, request.bytes.as_slice()), (9, &b"ticket"[..]));
            authorized = true;
            // auth.authorization with userEmpty: the client only needs the call to work.
            let mut out = Vec::new();
            0x2ea2c0d4u32.serialize(&mut out);
            0u32.serialize(&mut out);
            0xd3bc4b7au32.serialize(&mut out);
            ME.serialize(&mut out);
            return vec![Action::Result(out)];
        }
        assert!(
            call.is::<functions::messages::EditInlineBotMessage>(),
            "an unexpected request on DC 4"
        );
        if !authorized {
            return vec![Action::Error(401, "AUTH_KEY_UNREGISTERED")];
        }
        result(true)
    })
    .await;
    let mut session = session(2, &[2, 4]);
    session.user_id = Some(BOT);
    let mut config = config(&[(2, &home), (4, &other)]);
    config.parse_mode = Some(tg_client::text::ParseMode::Markdown);
    let client = Client::connect(config, session).await.unwrap();

    let id: enums::InputBotInlineMessageID = types::InputBotInlineMessageID64 {
        dc_id: 4,
        owner_id: ADA,
        id: 12,
        access_hash: 34,
    }
    .into();
    client.edit_inline_message(&id, "**edited**").await.unwrap();
    // The first is refused there, until the account is signed in.
    let [_, edit] = &requests::<functions::messages::EditInlineBotMessage>(&other)[..] else {
        panic!("two edits on DC 4")
    };
    assert_eq!((edit.id.clone(), edit.message.as_deref()), (id.clone(), Some("edited")));
    assert_eq!(edit.entities.as_ref().map(Vec::len), Some(1));
    assert!(requests::<functions::messages::EditInlineBotMessage>(&home).is_empty());

    // Only the buttons, or only the media: the text stays as it is.
    client.edit_inline_reply_markup(&id, None).await.unwrap();
    let edit = requests::<functions::messages::EditInlineBotMessage>(&other)
        .pop()
        .unwrap();
    assert_eq!(
        (edit.message, edit.entities, edit.media, edit.reply_markup),
        (None, None, None, None)
    );
    let media: enums::InputMedia = types::InputMediaDocumentExternal {
        spoiler: false,
        url: "https://example.com/a.pdf".to_owned(),
        ttl_seconds: None,
        video_cover: None,
        video_timestamp: None,
    }
    .into();
    client.edit_inline_media(&id, media.clone(), None).await.unwrap();
    let edit = requests::<functions::messages::EditInlineBotMessage>(&other)
        .pop()
        .unwrap();
    assert_eq!((edit.id, edit.message, edit.media), (id, None, Some(media)));
    assert!(requests::<functions::messages::EditInlineBotMessage>(&home).is_empty());
}

#[tokio::test]
async fn files_are_sent_again_by_bot_api_id() {
    let dc = dc().await;
    let client = client(&dc).await;
    let file_id = "BQACAgIAAxkDAAJih2shNggKMoLA-zYXpPC3a3V0OhMeAALHqAAC8w8ISapbcYxe68wVPQQ";
    let message = InputMessage::text("again").file_id(file_id).unwrap();
    client.send_message(PeerId::User(ADA), message).await.unwrap();
    let [sent] = &requests::<functions::messages::SendMedia>(&dc)[..] else {
        panic!("one file sent")
    };
    let enums::InputMedia::Document(media) = &sent.media else {
        panic!("not a document")
    };
    let enums::InputDocument::InputDocument(document) = &media.id else {
        panic!("no document")
    };
    assert_eq!(document.id, 0x4908_0ff3_0000_a8c7);
    assert_eq!(document.file_reference.len(), 25);
    assert_eq!(sent.message, "again");

    // A message's file has the same id as the Bot API gives it.
    let mut received = fake_message(50, PeerId::User(ADA).to_peer(), 1_700_000_000, "");
    if let enums::Message::Message(m) = &mut received {
        m.media = Some(
            types::MessageMediaDocument {
                nopremium: false,
                spoiler: false,
                video: false,
                round: false,
                voice: false,
                document: Some(
                    types::Document {
                        id: document.id,
                        access_hash: document.access_hash,
                        file_reference: document.file_reference.clone(),
                        date: 0,
                        mime_type: "application/pdf".to_owned(),
                        size: 10,
                        thumbs: None,
                        video_thumbs: None,
                        dc_id: 2,
                        attributes: Vec::new(),
                    }
                    .into(),
                ),
                alt_documents: None,
                video_cover: None,
                video_timestamp: None,
                ttl_seconds: None,
            }
            .into(),
        );
    }
    let received = tg_client::Message::from(received);
    let id = received.file_id().unwrap();
    assert_eq!(id.to_string(), file_id);
    assert_eq!(id.unique_id().as_deref(), Some("AgADx6gAAvMPCEk"));
}

#[tokio::test]
async fn long_requests_reach_the_server_packed() {
    let dc = dc().await;
    let client = client(&dc).await;
    let names: Vec<String> = (0..50).map(|i| format!("command{i}")).collect();
    let commands: Vec<(&str, &str)> = names
        .iter()
        .map(|name| (name.as_str(), "Does the same as the others"))
        .collect();
    client
        .set_bot_commands(&commands, CommandScope::Default, "")
        .await
        .unwrap();
    assert_eq!(dc.packed(), 1);
    assert_eq!(requests::<functions::bots::SetBotCommands>(&dc)[0].commands.len(), 50);
}

#[tokio::test]
async fn a_message_answers_counts_views_and_sums_up() {
    let dc = dc().await;
    let client = client(&dc).await;
    let chat = PeerId::User(ADA);
    let message = tg_client::Message::from(fake_message(7, chat.to_peer(), 1_700_000_000, "Hi"));

    let answer = message.answer(&client, "Hello").await.unwrap();
    assert_eq!((answer.id(), answer.text()), (42, "Hello"));
    let sent = &requests::<functions::messages::SendMessage>(&dc)[0];
    assert_eq!(sent.reply_to, None);
    assert_eq!(sent.peer, client.input_peer(chat).await.unwrap());

    message
        .send_action(&client, enums::SendMessageAction::SendMessageTypingAction)
        .await
        .unwrap();
    let typing = &requests::<functions::messages::SetTyping>(&dc)[0];
    assert_eq!(typing.action, enums::SendMessageAction::SendMessageTypingAction);

    let views = message.view(&client).await.unwrap().unwrap();
    assert_eq!((views.views, views.forwards), (Some(70), Some(1)));
    let asked = &requests::<functions::messages::GetMessagesViews>(&dc)[0];
    assert_eq!((asked.id.as_slice(), asked.increment), (&[7][..], true));

    let summary = message.summarize(&client, Some("de")).await.unwrap();
    assert_eq!(summary.0, "In short: fruit");
    let asked = &requests::<functions::messages::SummarizeText>(&dc)[0];
    assert_eq!(
        (asked.id, asked.to_lang.as_deref(), asked.tone.as_deref()),
        (7, Some("de"), None)
    );

    message.accept_gift_offer(&client).await.unwrap();
    message.decline_gift_offer(&client).await.unwrap();
    let resolved: Vec<(i32, bool)> = requests::<functions::payments::ResolveStarGiftOffer>(&dc)
        .iter()
        .map(|request| (request.offer_msg_id, request.decline))
        .collect();
    assert_eq!(resolved, [(7, false), (7, true)]);
}
