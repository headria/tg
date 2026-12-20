//! AI rewrites, summaries and tones, against a fake data centre.

mod common;

use common::*;
use tg_client::{CachedPeer, Client, PeerId, PeerKind, Rewrite, Rewritten, Tone, ToneEdit, ToneRef};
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

fn bold(text: &str) -> enums::TextWithEntities {
    types::TextWithEntities {
        text: text.into(),
        entities: vec![types::MessageEntityBold { offset: 0, length: 1 }.into()],
    }
    .into()
}

fn own_tone() -> enums::AiComposeTone {
    types::AiComposeTone {
        creator: true,
        id: 40,
        access_hash: 41,
        slug: "pirate".into(),
        title: "Pirate".into(),
        emoji_id: Some(7),
        prompt: Some("talk like a pirate".into()),
        installs_count: Some(12),
        author_id: Some(ME),
        example_english: Some(
            types::AiComposeToneExample {
                from: text("hello"),
                to: text("ahoy"),
            }
            .into(),
        ),
    }
    .into()
}

fn default_tone() -> enums::AiComposeTone {
    types::AiComposeToneDefault {
        tone: "formal".into(),
        emoji_id: 8,
        title: "Formal".into(),
    }
    .into()
}

async fn fake() -> FakeDc {
    FakeDc::start(2, |call| {
        if call.is::<functions::messages::ComposeMessageWithAI>() {
            let request = functions::messages::ComposeMessageWithAI::from_bytes(&call.query).unwrap();
            result(enums::messages::ComposedMessageWithAI::from(
                types::messages::ComposedMessageWithAI {
                    result_text: bold("Fixed"),
                    diff_text: request.proofread.then(|| text("~~Fxed~~ Fixed")),
                },
            ))
        } else if call.is::<functions::messages::SummarizeText>() {
            result(bold("In short"))
        } else if call.is::<functions::aicompose::GetTones>() || call.is::<functions::aicompose::GetTone>() {
            let tones = if call.is::<functions::aicompose::GetTones>() {
                vec![default_tone(), own_tone()]
            } else {
                vec![own_tone()]
            };
            result(enums::aicompose::Tones::from(types::aicompose::Tones {
                hash: 1,
                tones,
                users: Vec::new(),
            }))
        } else if call.is::<functions::aicompose::CreateTone>() || call.is::<functions::aicompose::UpdateTone>() {
            result(own_tone())
        } else if call.is::<functions::aicompose::GetToneExample>() {
            result(enums::AiComposeToneExample::from(types::AiComposeToneExample {
                from: text("bye"),
                to: bold("farewell"),
            }))
        } else if call.is::<functions::aicompose::SaveTone>()
            || call.is::<functions::aicompose::DeleteTone>()
            || call.is::<functions::aicompose::SetChatStyle>()
        {
            result(true)
        } else {
            panic!("an unexpected request");
        }
    })
    .await
}

async fn client(dc: &FakeDc) -> Client {
    let mut session = session(2, &[2]);
    session.user_id = Some(ME);
    session.peers = vec![CachedPeer {
        id: PeerId::User(ADA),
        kind: PeerKind::User,
        access_hash: Some(ADA * 7),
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

fn input_ada() -> enums::InputPeer {
    types::InputPeerUser {
        user_id: ADA,
        access_hash: ADA * 7,
    }
    .into()
}

fn own() -> ToneRef {
    ToneRef::Id {
        id: 40,
        access_hash: 41,
    }
}

#[tokio::test]
async fn texts_are_rewritten_and_summed_up() {
    let dc = fake().await;
    let client = client(&dc).await;
    let entities = vec![types::MessageEntityItalic { offset: 0, length: 4 }.into()];

    let fixed = client
        .rewrite_text("Fxed", &entities, Rewrite::new().proofread())
        .await
        .unwrap();
    let bold_entities = vec![types::MessageEntityBold { offset: 0, length: 1 }.into()];
    assert_eq!(
        fixed,
        Rewritten {
            text: ("Fixed".into(), bold_entities.clone()),
            changes: Some(("~~Fxed~~ Fixed".into(), Vec::new())),
        }
    );
    let plain = client
        .rewrite_text(
            "hi",
            &[],
            Rewrite::new()
                .emojify()
                .translate_to("de")
                .tone(ToneRef::Default("formal".into())),
        )
        .await
        .unwrap();
    assert_eq!(plain.changes, None);
    client
        .rewrite_text("hi", &[], Rewrite::new().tone(ToneRef::Prompt("shorter".into())))
        .await
        .unwrap();
    client
        .rewrite_text("hi", &[], Rewrite::new().tone(ToneRef::Slug("pirate".into())))
        .await
        .unwrap();
    client
        .rewrite_text("hi", &[], Rewrite::new().tone(own()))
        .await
        .unwrap();
    let asked = requests::<functions::messages::ComposeMessageWithAI>(&dc);
    assert_eq!(
        asked[0].text,
        types::TextWithEntities {
            text: "Fxed".into(),
            entities: entities.clone()
        }
        .into()
    );
    assert_eq!(
        asked
            .iter()
            .map(|request| (request.proofread, request.emojify, request.translate_to_lang.as_deref()))
            .collect::<Vec<_>>(),
        [
            (true, false, None),
            (false, true, Some("de")),
            (false, false, None),
            (false, false, None),
            (false, false, None)
        ]
    );
    assert_eq!(
        asked.iter().map(|request| request.tone.clone()).collect::<Vec<_>>(),
        [
            None,
            Some(types::InputAiComposeToneDefault { tone: "formal".into() }.into()),
            Some(
                types::InputAiComposeToneSingleUse {
                    custom_prompt: "shorter".into()
                }
                .into()
            ),
            Some(types::InputAiComposeToneSlug { slug: "pirate".into() }.into()),
            Some(
                types::InputAiComposeToneID {
                    id: 40,
                    access_hash: 41
                }
                .into()
            ),
        ]
    );

    let summary = client
        .summarize_message(PeerId::User(ADA), 12, Some("en"), Some("formal"))
        .await
        .unwrap();
    assert_eq!(summary, ("In short".to_owned(), bold_entities));
    client
        .summarize_message(PeerId::User(ADA), 13, None, None)
        .await
        .unwrap();
    let summaries = requests::<functions::messages::SummarizeText>(&dc);
    assert_eq!(
        summaries
            .iter()
            .map(|request| (request.id, request.to_lang.as_deref(), request.tone.as_deref()))
            .collect::<Vec<_>>(),
        [(12, Some("en"), Some("formal")), (13, None, None)]
    );
    assert_eq!(summaries[0].peer, input_ada());

    client
        .set_chat_ai_style(PeerId::User(ADA), Some(Rewrite::new().proofread().translate_to("fr")))
        .await
        .unwrap();
    client.set_chat_ai_style(PeerId::User(ADA), None).await.unwrap();
    let styles = requests::<functions::aicompose::SetChatStyle>(&dc);
    assert_eq!(
        styles[0].style,
        Some(
            types::InputAiComposeStyle {
                emojify: false,
                proofread: true,
                tone: None,
                to_lang: Some("fr".into())
            }
            .into()
        )
    );
    assert_eq!((&styles[0].peer, &styles[1].style), (&input_ada(), &None));
}

#[tokio::test]
async fn tones_are_listed_made_and_kept() {
    let dc = fake().await;
    let client = client(&dc).await;

    let tones = client.ai_tones().await.unwrap();
    assert_eq!(
        tones[0],
        Tone {
            reference: ToneRef::Default("formal".into()),
            title: "Formal".into(),
            emoji_id: Some(8),
            slug: None,
            prompt: None,
            installs: None,
            author: None,
            mine: false,
            example: None,
        }
    );
    let pirate = Tone {
        reference: own(),
        title: "Pirate".into(),
        emoji_id: Some(7),
        slug: Some("pirate".into()),
        prompt: Some("talk like a pirate".into()),
        installs: Some(12),
        author: Some(PeerId::User(ME)),
        mine: true,
        example: Some((("hello".into(), Vec::new()), ("ahoy".into(), Vec::new()))),
    };
    assert_eq!(tones[1], pirate);

    assert_eq!(
        client.ai_tone(ToneRef::Slug("pirate".into())).await.unwrap(),
        Some(pirate.clone())
    );
    assert_eq!(
        requests::<functions::aicompose::GetTone>(&dc)[0].tone,
        types::InputAiComposeToneSlug { slug: "pirate".into() }.into()
    );

    assert_eq!(
        client
            .create_ai_tone("Pirate", "talk like a pirate", 7, true)
            .await
            .unwrap(),
        pirate
    );
    let created = &requests::<functions::aicompose::CreateTone>(&dc)[0];
    assert_eq!(
        (
            created.display_author,
            created.emoji_id,
            created.title.as_str(),
            created.prompt.as_str()
        ),
        (true, 7, "Pirate", "talk like a pirate")
    );

    let edit = ToneEdit {
        title: Some("Captain".into()),
        prompt: None,
        emoji_id: Some(9),
        show_author: Some(false),
    };
    client.edit_ai_tone(own(), edit).await.unwrap();
    let edited = &requests::<functions::aicompose::UpdateTone>(&dc)[0];
    assert_eq!(
        edited.tone,
        types::InputAiComposeToneID {
            id: 40,
            access_hash: 41
        }
        .into()
    );
    assert_eq!(
        (
            edited.title.as_deref(),
            edited.prompt.as_deref(),
            edited.emoji_id,
            edited.display_author
        ),
        (Some("Captain"), None, Some(9), Some(false))
    );

    client.save_ai_tone(own(), true).await.unwrap();
    client.save_ai_tone(own(), false).await.unwrap();
    let saves = requests::<functions::aicompose::SaveTone>(&dc);
    assert_eq!((saves[0].unsave, saves[1].unsave), (false, true));
    client.delete_ai_tone(own()).await.unwrap();
    assert_eq!(
        requests::<functions::aicompose::DeleteTone>(&dc)[0].tone,
        types::InputAiComposeToneID {
            id: 40,
            access_hash: 41
        }
        .into()
    );

    let (before, after) = client.ai_tone_example(own(), 2).await.unwrap();
    assert_eq!(before, ("bye".into(), Vec::new()));
    assert_eq!(after.0, "farewell");
    assert_eq!(requests::<functions::aicompose::GetToneExample>(&dc)[0].num, 2);
}
