//! Checklists and paid media, against a fake data centre.

mod common;

use common::*;
use tg_client::{Checklist, ChecklistTask, Client, InputMessage, NewChecklist, PaidMediaItem, PeerId};
use tg_tl::{enums, functions, types, Deserializable, Identifiable, RemoteCall, Serializable};

const ME: i64 = 1000;
const ADA: i64 = 5;

fn result<T: Serializable>(value: T) -> Vec<Action> {
    vec![Action::Result(value.to_bytes())]
}

fn text(text: &str) -> enums::TextWithEntities {
    types::TextWithEntities {
        text: text.into(),
        entities: Vec::new(),
    }
    .into()
}

/// What a sent message's media come back as.
fn sent_media(media: &enums::InputMedia) -> enums::MessageMedia {
    match media {
        enums::InputMedia::Todo(todo) => types::MessageMediaToDo {
            todo: todo.todo.clone(),
            // Ada ticked the second task off at once.
            completions: Some(vec![types::TodoCompletion {
                id: 2,
                completed_by: types::PeerUser { user_id: ADA }.into(),
                date: 77,
            }
            .into()]),
        }
        .into(),
        enums::InputMedia::PaidMedia(paid) => types::MessageMediaPaidMedia {
            stars_amount: paid.stars_amount,
            extended_media: vec![
                types::MessageExtendedMediaPreview {
                    w: Some(90),
                    h: Some(60),
                    thumb: None,
                    video_duration: None,
                }
                .into(),
                types::MessageExtendedMedia {
                    media: Box::new(enums::MessageMedia::Empty),
                }
                .into(),
            ],
        }
        .into(),
        other => panic!("unexpected media: {other:?}"),
    }
}

async fn fake() -> FakeDc {
    FakeDc::start(2, |call| {
        if call.is::<functions::messages::SendMedia>() {
            let request = functions::messages::SendMedia::from_bytes(&call.query).unwrap();
            let mut message = fake_message(50, types::PeerUser { user_id: ADA }.into(), 1, &request.message);
            if let enums::Message::Message(message) = &mut message {
                message.media = Some(sent_media(&request.media));
            }
            result(enums::Updates::from(types::Updates {
                updates: vec![
                    types::UpdateMessageID {
                        id: 50,
                        random_id: request.random_id,
                    }
                    .into(),
                    types::UpdateNewMessage {
                        message,
                        pts: 0,
                        pts_count: 0,
                    }
                    .into(),
                ],
                users: Vec::new(),
                chats: Vec::new(),
                date: 1,
                seq: 0,
            }))
        } else if call.is::<functions::messages::UploadMedia>() {
            result(enums::MessageMedia::from(types::MessageMediaPhoto {
                spoiler: false,
                live_photo: false,
                photo: Some(
                    types::Photo {
                        has_stickers: false,
                        id: 8,
                        access_hash: 9,
                        file_reference: vec![1],
                        date: 1,
                        sizes: Vec::new(),
                        video_sizes: None,
                        dc_id: 2,
                    }
                    .into(),
                ),
                ttl_seconds: None,
                video: None,
            }))
        } else if call.is::<functions::upload::SaveFilePart>() {
            vec![Action::Result(true.to_bytes())]
        } else if call.is::<functions::messages::ToggleTodoCompleted>()
            || call.is::<functions::messages::AppendTodoList>()
        {
            result(enums::Updates::from(types::Updates {
                updates: Vec::new(),
                users: Vec::new(),
                chats: Vec::new(),
                date: 1,
                seq: 0,
            }))
        } else {
            panic!("an unexpected request");
        }
    })
    .await
}

async fn client(dc: &FakeDc) -> Client {
    let mut session = session(2, &[2]);
    session.user_id = Some(ME);
    session.peers = vec![tg_client::CachedPeer {
        id: PeerId::User(ADA),
        kind: tg_client::PeerKind::User,
        access_hash: Some(55),
        min: false,
        username: None,
        other_usernames: Vec::new(),
        phone: None,
        name: String::new(),
    }];
    Client::connect(config(&[(2, dc)]), session).await.unwrap()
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
async fn checklists_are_sent_ticked_and_added_to() {
    let dc = fake().await;
    let client = client(&dc).await;
    let ada_id = PeerId::User(ADA);

    let checklist = NewChecklist::new("Trip")
        .task("Tickets")
        .task("Bags")
        .others_can_add()
        .others_can_complete();
    let sent = client.send_checklist(ada_id, checklist).await.unwrap();
    let request = &requests::<functions::messages::SendMedia>(&dc)[0];
    assert_eq!(
        request.media,
        types::InputMediaTodo {
            todo: types::TodoList {
                others_can_append: true,
                others_can_complete: true,
                title: text("Trip"),
                list: vec![
                    types::TodoItem {
                        id: 1,
                        title: text("Tickets")
                    }
                    .into(),
                    types::TodoItem {
                        id: 2,
                        title: text("Bags")
                    }
                    .into(),
                ],
            }
            .into(),
        }
        .into()
    );
    let checklist = sent.checklist().unwrap();
    assert_eq!(
        checklist,
        Checklist {
            title: "Trip".into(),
            tasks: vec![
                ChecklistTask {
                    id: 1,
                    title: "Tickets".into(),
                    completed: None
                },
                ChecklistTask {
                    id: 2,
                    title: "Bags".into(),
                    completed: Some((ada_id, 77))
                },
            ],
            others_can_add: true,
            others_can_complete: true,
        }
    );
    assert_eq!(checklist.next_task_id(), 3);
    assert!(sent.paid_media().is_none());

    client
        .complete_checklist_tasks(ada_id, sent.id(), &[1], &[2])
        .await
        .unwrap();
    let ticked = &requests::<functions::messages::ToggleTodoCompleted>(&dc)[0];
    assert_eq!(
        (&ticked.peer, ticked.msg_id, &ticked.completed, &ticked.incompleted),
        (&ada(), 50, &vec![1], &vec![2])
    );

    client
        .add_checklist_tasks(&sent, &["Passports".into(), "Snacks".into()])
        .await
        .unwrap();
    let added = &requests::<functions::messages::AppendTodoList>(&dc)[0];
    assert_eq!((&added.peer, added.msg_id), (&ada(), 50));
    assert_eq!(
        added.list,
        [
            types::TodoItem {
                id: 3,
                title: text("Passports")
            }
            .into(),
            types::TodoItem {
                id: 4,
                title: text("Snacks")
            }
            .into(),
        ]
    );

    // A message without one has nothing to add to.
    let plain = tg_client::Message::from(fake_message(9, types::PeerUser { user_id: ADA }.into(), 1, "hi"));
    assert!(plain.checklist().is_none());
    assert!(client.add_checklist_tasks(&plain, &["x".into()]).await.is_err());
    assert_eq!(requests::<functions::messages::AppendTodoList>(&dc).len(), 1);
}

#[tokio::test]
async fn paid_media_store_their_uploads_first() {
    let dc = fake().await;
    let client = client(&dc).await;
    let photo = client.upload_bytes("a.jpg", vec![1; 10]).await.unwrap();
    let upload = InputMessage::default().photo(photo).media.unwrap();
    let by_url: enums::InputMedia = types::InputMediaPhotoExternal {
        spoiler: false,
        url: "https://example.com/b.jpg".into(),
        ttl_seconds: None,
    }
    .into();

    let sent = client
        .send_paid_media(PeerId::User(ADA), 25, vec![upload, by_url.clone()], Some("p1"), "Look")
        .await
        .unwrap();
    assert_eq!(requests::<functions::messages::UploadMedia>(&dc).len(), 1);
    let request = &requests::<functions::messages::SendMedia>(&dc)[0];
    assert_eq!(request.message, "Look");
    let enums::InputMedia::PaidMedia(paid) = &request.media else {
        panic!("not paid media")
    };
    assert_eq!((paid.stars_amount, paid.payload.as_deref()), (25, Some("p1")));
    assert_eq!(
        paid.extended_media,
        [
            types::InputMediaPhoto {
                spoiler: false,
                live_photo: false,
                id: types::InputPhoto {
                    id: 8,
                    access_hash: 9,
                    file_reference: vec![1]
                }
                .into(),
                ttl_seconds: None,
                video: None,
            }
            .into(),
            by_url,
        ]
    );

    let paid = sent.paid_media().unwrap();
    assert_eq!(paid.stars, 25);
    assert_eq!(
        paid.items,
        [
            PaidMediaItem::Preview {
                width: Some(90),
                height: Some(60),
                video_duration: None
            },
            PaidMediaItem::Media(Box::new(enums::MessageMedia::Empty)),
        ]
    );
    assert!(sent.checklist().is_none());
}
