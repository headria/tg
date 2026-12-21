//! Rich messages, history import and the smaller message calls, against
//! a fake data centre.

mod common;

use common::*;
use tg_client::{CachedPeer, Client, InputMessage, PeerId, PeerKind, Reaction, ReadMetric, RichCompose, ShareTheme};
use tg_tl::{enums, functions, types, Deserializable, Identifiable, RemoteCall, Serializable};

const ME: i64 = 1000;
const ADA: i64 = 500;
const NEWS: i64 = 300;
const IMPORT: i64 = 4242;

fn result<T: Serializable>(value: T) -> Vec<Action> {
    vec![Action::Result(value.to_bytes())]
}

fn rich(text: &str) -> enums::RichMessage {
    types::RichMessage {
        rtl: false,
        part: false,
        blocks: vec![types::PageBlockTitle {
            text: types::TextPlain { text: text.into() }.into(),
        }
        .into()],
        photos: Vec::new(),
        documents: Vec::new(),
    }
    .into()
}

fn title_of(message: &enums::RichMessage) -> String {
    let enums::RichMessage::RichMessage(message) = message;
    match &message.blocks[0] {
        enums::PageBlock::Title(block) => match &block.text {
            enums::RichText::TextPlain(text) => text.text.clone(),
            other => panic!("not plain text: {other:?}"),
        },
        other => panic!("not a title: {other:?}"),
    }
}

async fn fake() -> FakeDc {
    // The history deletion answers in two rounds.
    let mut rounds = 0;
    FakeDc::start(2, move |call| {
        if call.is::<functions::messages::GetRichMessage>() {
            let enums::Message::Message(mut message) = fake_message(7, types::PeerUser { user_id: ADA }.into(), 1, "")
            else {
                unreachable!()
            };
            message.rich_message = Some(rich("Whole"));
            result(enums::messages::Messages::from(types::messages::Messages {
                messages: vec![message.into()],
                topics: Vec::new(),
                chats: Vec::new(),
                users: Vec::new(),
            }))
        } else if call.is::<functions::messages::TranslateRichMessage>() {
            result(enums::messages::TranslatedRichMessage::from(
                types::messages::TranslatedRichMessage {
                    result: vec![rich("Hallo"), rich("Welt")],
                },
            ))
        } else if call.is::<functions::messages::ComposeRichMessageWithAI>() {
            result(enums::messages::ComposedRichMessageWithAI::from(
                types::messages::ComposedRichMessageWithAI { result: rich("Better") },
            ))
        } else if call.is::<functions::messages::CheckHistoryImport>() {
            result(enums::messages::HistoryImportParsed::from(
                types::messages::HistoryImportParsed {
                    pm: false,
                    group: true,
                    title: Some("Old group".into()),
                },
            ))
        } else if call.is::<functions::messages::CheckHistoryImportPeer>() {
            result(enums::messages::CheckedHistoryImportPeer::from(
                types::messages::CheckedHistoryImportPeer {
                    confirm_text: "Import into Ada?".into(),
                },
            ))
        } else if call.is::<functions::upload::SaveFilePart>() {
            result(true)
        } else if call.is::<functions::messages::InitHistoryImport>() {
            result(enums::messages::HistoryImport::from(types::messages::HistoryImport {
                id: IMPORT,
            }))
        } else if call.is::<functions::messages::UploadImportedMedia>() {
            result(enums::MessageMedia::from(types::MessageMediaGeo {
                geo: enums::GeoPoint::Empty,
            }))
        } else if call.is::<functions::messages::DeletePhoneCallHistory>() {
            rounds += 1;
            result(enums::messages::AffectedFoundMessages::from(
                types::messages::AffectedFoundMessages {
                    pts: rounds,
                    pts_count: 1,
                    offset: if rounds == 1 { 5 } else { 0 },
                    messages: if rounds == 1 { vec![1, 2] } else { vec![3] },
                },
            ))
        } else if call.is::<functions::messages::GetVoipModels>() {
            result(vec![enums::VoipModel::from(types::VoipModel {
                document: enums::Document::Empty(types::DocumentEmpty { id: 9 }),
                version: 3,
            })])
        } else if call.is::<functions::messages::SendMessage>() {
            vec![Action::Error(400, "MESSAGE_RICH_INVALID")]
        } else if call.is::<functions::messages::StartHistoryImport>()
            || call.is::<functions::messages::ReportMessagesDelivery>()
            || call.is::<functions::messages::ReportReadMetrics>()
            || call.is::<functions::messages::SetShareTheme>()
            || call.is::<functions::messages::SaveDraft>()
        {
            result(true)
        } else {
            panic!(
                "an unexpected request {:08x}",
                u32::from_le_bytes(call.query[..4].try_into().unwrap())
            )
        }
    })
    .await
}

async fn client(dc: &FakeDc) -> Client {
    let mut session = session(2, &[2]);
    session.user_id = Some(ME);
    session.peers = [
        (PeerId::User(ADA), PeerKind::User, ADA),
        (PeerId::Channel(NEWS), PeerKind::Broadcast, NEWS),
    ]
    .into_iter()
    .map(|(id, kind, n)| CachedPeer {
        id,
        kind,
        access_hash: Some(n * 7),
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

fn ada_peer() -> enums::InputPeer {
    types::InputPeerUser {
        user_id: ADA,
        access_hash: ADA * 7,
    }
    .into()
}

#[tokio::test]
async fn rich_messages() {
    let dc = fake().await;
    let client = client(&dc).await;
    let ada = PeerId::User(ADA);

    // Sending and drafts carry the rich content.
    let sent = client
        .send_message(ada, InputMessage::default().rich_html("<h1>Hi</h1>"))
        .await;
    assert!(sent.is_err());
    let asked = &requests::<functions::messages::SendMessage>(&dc)[0];
    assert!(matches!(
        asked.rich_message,
        Some(enums::InputRichMessage::HTML(ref rich)) if rich.html == "<h1>Hi</h1>"
    ));
    client
        .save_draft(ada, InputMessage::default().rich_markdown("# Draft"))
        .await
        .unwrap();
    assert!(matches!(
        requests::<functions::messages::SaveDraft>(&dc)[0].rich_message,
        Some(enums::InputRichMessage::Markdown(ref rich)) if rich.markdown == "# Draft"
    ));

    let whole = client.rich_message(ada, 7).await.unwrap().unwrap();
    assert_eq!(title_of(whole.rich().unwrap()), "Whole");
    let asked = &requests::<functions::messages::GetRichMessage>(&dc)[0];
    assert_eq!((asked.peer.clone(), asked.id), (ada_peer(), 7));

    let translated = client
        .translate_rich_messages(ada, &[7, 8], "de", Some("formal"))
        .await
        .unwrap();
    assert_eq!(translated.iter().map(title_of).collect::<Vec<_>>(), ["Hallo", "Welt"]);
    let draft = enums::InputRichMessage::from(types::InputRichMessageMarkdown {
        rtl: false,
        noautolink: false,
        markdown: "# Hello".into(),
        files: None,
    });
    client
        .translate_rich_texts(vec![draft.clone()], "fr", None)
        .await
        .unwrap();
    let asked = requests::<functions::messages::TranslateRichMessage>(&dc);
    assert_eq!(
        (asked[0].peer.clone(), asked[0].id.clone(), asked[0].text.is_none()),
        (Some(ada_peer()), Some(vec![7, 8]), true)
    );
    assert_eq!(
        (asked[0].to_lang.as_str(), asked[0].tone.as_deref()),
        ("de", Some("formal"))
    );
    assert_eq!(
        (
            asked[1].peer.is_none(),
            asked[1].id.is_none(),
            asked[1].text.as_ref().map(Vec::len)
        ),
        (true, true, Some(1))
    );
    assert_eq!((asked[1].to_lang.as_str(), asked[1].tone.as_deref()), ("fr", None));

    let compose = RichCompose {
        proofread: true,
        emojify: false,
        translate_to: Some("es".into()),
        tone: Some(tg_client::ToneRef::Slug("calm".into())),
    };
    let better = client.compose_rich_message(draft, compose).await.unwrap();
    assert_eq!(title_of(&better), "Better");
    let asked = &requests::<functions::messages::ComposeRichMessageWithAI>(&dc)[0];
    assert_eq!(
        (asked.proofread, asked.emojify, asked.translate_to_lang.as_deref()),
        (true, false, Some("es"))
    );
    assert!(matches!(asked.tone, Some(enums::InputAiComposeTone::Slug(ref tone)) if tone.slug == "calm"));
    assert!(asked.text.is_some());
}

#[tokio::test]
async fn history_import() {
    let dc = fake().await;
    let client = client(&dc).await;
    let ada = PeerId::User(ADA);

    let kind = client.check_history_import("[1/1/24] Ada: hi").await.unwrap();
    assert_eq!(
        (kind.private, kind.group, kind.title.as_deref()),
        (false, true, Some("Old group"))
    );
    assert_eq!(
        requests::<functions::messages::CheckHistoryImport>(&dc)[0].import_head,
        "[1/1/24] Ada: hi"
    );
    assert_eq!(client.check_history_import_peer(ada).await.unwrap(), "Import into Ada?");

    let media = vec![(
        "photo.jpg".to_owned(),
        enums::InputMedia::from(types::InputMediaGeoPoint {
            geo_point: enums::InputGeoPoint::Empty,
        }),
    )];
    let id = client
        .import_history(ada, "chat.txt", b"[1/1/24] Ada: hi".to_vec(), media)
        .await
        .unwrap();
    assert_eq!(id, IMPORT);
    let init = &requests::<functions::messages::InitHistoryImport>(&dc)[0];
    assert_eq!((init.peer.clone(), init.media_count), (ada_peer(), 1));
    assert!(matches!(init.file, enums::InputFile::InputFile(ref file) if file.name == "chat.txt"));
    let uploaded = &requests::<functions::messages::UploadImportedMedia>(&dc)[0];
    assert_eq!(
        (uploaded.import_id, uploaded.file_name.as_str(), uploaded.peer.clone()),
        (IMPORT, "photo.jpg", ada_peer())
    );
    let started = &requests::<functions::messages::StartHistoryImport>(&dc)[0];
    assert_eq!((started.import_id, started.peer.clone()), (IMPORT, ada_peer()));
    // The import starts only once the media are up.
    let order: Vec<_> = dc
        .calls()
        .iter()
        .filter_map(|call| {
            if call.is::<functions::messages::UploadImportedMedia>() {
                Some("media")
            } else if call.is::<functions::messages::StartHistoryImport>() {
                Some("start")
            } else {
                None
            }
        })
        .collect();
    assert_eq!(order, ["media", "start"]);
}

#[tokio::test]
async fn smaller_calls() {
    let dc = fake().await;
    let client = client(&dc).await;
    let ada = PeerId::User(ADA);
    let news = PeerId::Channel(NEWS);

    client.report_messages_delivery(ada, &[1, 2], true).await.unwrap();
    let asked = &requests::<functions::messages::ReportMessagesDelivery>(&dc)[0];
    assert_eq!(
        (asked.push, asked.id.clone(), asked.peer.clone()),
        (true, vec![1, 2], ada_peer())
    );

    let metric = ReadMetric {
        message_id: 5,
        view_id: 6,
        time_in_view_ms: 700,
        active_time_in_view_ms: 600,
        height_to_viewport: 250,
        seen_range: 1000,
        recommendation_rank: Some(2),
        surface: Some("feed".into()),
        ..ReadMetric::default()
    };
    client.report_read_metrics(news, &[metric]).await.unwrap();
    let asked = &requests::<functions::messages::ReportReadMetrics>(&dc)[0];
    let enums::InputMessageReadMetric::InputMessageReadMetric(sent) = &asked.metrics[0];
    assert_eq!(
        (
            sent.msg_id,
            sent.view_id,
            sent.time_in_view_ms,
            sent.active_time_in_view_ms
        ),
        (5, 6, 700, 600)
    );
    assert_eq!(
        (
            sent.height_to_viewport_ratio_permille,
            sent.seen_range_ratio_permille,
            sent.recommendation_rank,
            sent.surface.as_deref(),
            sent.recommendation_id,
        ),
        (250, 1000, Some(2), Some("feed"), None)
    );

    client.set_share_theme(ada, ShareTheme::Default).await.unwrap();
    client
        .set_share_theme(
            ada,
            ShareTheme::Backdrop {
                id: Some(4),
                emojis: Some(vec![Reaction::Emoji("🔥".into())]),
            },
        )
        .await
        .unwrap();
    let asked = requests::<functions::messages::SetShareTheme>(&dc);
    assert!(matches!(asked[0].theme, enums::ShareTheme::Default));
    let enums::ShareTheme::EmojiBackdrop(backdrop) = &asked[1].theme else {
        panic!("not a backdrop")
    };
    assert_eq!(backdrop.backdrop_id, Some(4));
    assert!(matches!(
        backdrop.emojis.as_deref(),
        Some([enums::Reaction::Emoji(emoji)]) if emoji.emoticon == "🔥"
    ));

    // Asked for again until nothing is left.
    assert_eq!(client.delete_call_history(true).await.unwrap(), 3);
    let asked = requests::<functions::messages::DeletePhoneCallHistory>(&dc);
    assert_eq!(asked.len(), 2);
    assert!(asked.iter().all(|asked| asked.revoke));

    let models = client.voip_models(2).await.unwrap();
    assert_eq!(models[0].version, 3);
    assert_eq!(requests::<functions::messages::GetVoipModels>(&dc)[0].version, 2);
}
