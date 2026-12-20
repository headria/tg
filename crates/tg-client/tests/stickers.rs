//! Sticker sets, against a fake data centre.

mod common;

use common::*;
use tg_client::{CachedPeer, Client, NewSticker, PeerId, PeerKind, StickerSetKind};
use tg_tl::{enums, functions, types, Deserializable, Identifiable, RemoteCall, Serializable};

const ME: i64 = 1000;
const ADA: i64 = 5;

fn result<T: Serializable>(value: T) -> Vec<Action> {
    vec![Action::Result(value.to_bytes())]
}

fn sticker(id: i64, emoji: &str) -> enums::Document {
    types::Document {
        id,
        access_hash: id * 3,
        file_reference: vec![id as u8],
        date: 1_700_000_000,
        mime_type: "image/webp".into(),
        size: 1000 + id,
        thumbs: None,
        video_thumbs: None,
        dc_id: 2,
        attributes: vec![
            types::DocumentAttributeImageSize { w: 512, h: 512 }.into(),
            types::DocumentAttributeSticker {
                mask: false,
                alt: emoji.into(),
                stickerset: enums::InputStickerSet::Empty,
                mask_coords: None,
            }
            .into(),
        ],
    }
    .into()
}

fn set(name: &str, installed: bool, creator: bool) -> enums::StickerSet {
    types::StickerSet {
        archived: false,
        official: false,
        masks: false,
        emojis: false,
        text_color: false,
        channel_emoji_status: false,
        creator,
        installed_date: installed.then_some(1_650_000_000),
        id: 42,
        access_hash: 43,
        title: format!("{name} title"),
        short_name: name.into(),
        thumbs: None,
        thumb_dc_id: None,
        thumb_version: None,
        thumb_document_id: None,
        count: 2,
        hash: 0,
    }
    .into()
}

fn whole(name: &str, documents: Vec<enums::Document>) -> enums::messages::StickerSet {
    types::messages::StickerSet {
        set: set(name, false, true),
        packs: Vec::new(),
        keywords: Vec::new(),
        documents,
    }
    .into()
}

fn short_name(set: &enums::InputStickerSet) -> &str {
    match set {
        enums::InputStickerSet::ShortName(set) => &set.short_name,
        other => panic!("not by short name: {other:?}"),
    }
}

async fn fake() -> FakeDc {
    FakeDc::start(2, |call| {
        let query = &call.query;
        if call.is::<functions::messages::GetStickerSet>() {
            let request = functions::messages::GetStickerSet::from_bytes(query).unwrap();
            match short_name(&request.stickerset) {
                "Animals" => result(whole("Animals", vec![sticker(1, "🐱"), sticker(2, "🐶")])),
                _ => vec![Action::Error(400, "STICKERSET_INVALID")],
            }
        } else if call.is::<functions::messages::GetAllStickers>() {
            result(enums::messages::AllStickers::from(types::messages::AllStickers {
                hash: 9,
                sets: vec![set("Animals", true, false), set("Faces", true, false)],
            }))
        } else if call.is::<functions::messages::InstallStickerSet>() {
            result(enums::messages::StickerSetInstallResult::Success)
        } else if call.is::<functions::messages::UninstallStickerSet>()
            || call.is::<functions::upload::SaveFilePart>()
            || call.is::<functions::stickers::DeleteStickerSet>()
        {
            vec![Action::Result(true.to_bytes())]
        } else if call.is::<functions::messages::UploadMedia>() {
            let request = functions::messages::UploadMedia::from_bytes(query).unwrap();
            assert_eq!(request.peer, enums::InputPeer::InputPeerSelf);
            let enums::InputMedia::UploadedDocument(media) = request.media else {
                panic!("not an uploaded document");
            };
            assert_eq!(media.mime_type, "application/x-tgsticker");
            result(enums::MessageMedia::from(types::MessageMediaDocument {
                nopremium: false,
                spoiler: false,
                video: false,
                round: false,
                voice: false,
                document: Some(sticker(7, "")),
                alt_documents: None,
                video_cover: None,
                video_timestamp: None,
                ttl_seconds: None,
            }))
        } else if call.is::<functions::stickers::CheckShortName>() {
            let request = functions::stickers::CheckShortName::from_bytes(query).unwrap();
            if request.short_name == "taken" {
                vec![Action::Error(400, "SHORT_NAME_OCCUPIED")]
            } else {
                vec![Action::Result(true.to_bytes())]
            }
        } else if call.is::<functions::stickers::CreateStickerSet>()
            || call.is::<functions::stickers::AddStickerToSet>()
            || call.is::<functions::stickers::RemoveStickerFromSet>()
            || call.is::<functions::stickers::ChangeStickerPosition>()
            || call.is::<functions::stickers::ReplaceSticker>()
            || call.is::<functions::stickers::RenameStickerSet>()
        {
            result(whole("mine_by_bot", vec![sticker(7, "🙂")]))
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
        access_hash: Some(35),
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

#[tokio::test]
async fn sets_are_read_and_installed() {
    let dc = fake().await;
    let client = client(&dc).await;
    let animals = client
        .get_sticker_set("https://t.me/addstickers/Animals")
        .await
        .unwrap();
    assert_eq!(
        (animals.short_name.as_str(), animals.title.as_str()),
        ("Animals", "Animals title")
    );
    assert_eq!(animals.stickers.len(), 2);
    let cat = &animals.stickers[0];
    assert_eq!((cat.emoji.as_str(), cat.id, cat.size), ("🐱", 1, 1001));
    assert_eq!(
        cat.input_document(),
        enums::InputDocument::from(types::InputDocument {
            id: 1,
            access_hash: 3,
            file_reference: vec![1]
        })
    );
    assert!(client.get_sticker_set("Nothing").await.is_err());

    let installed = client.installed_sticker_sets().await.unwrap();
    assert_eq!(
        installed.iter().map(|set| set.short_name.as_str()).collect::<Vec<_>>(),
        ["Animals", "Faces"]
    );
    assert!(installed.iter().all(|set| set.installed && set.stickers.is_empty()));

    client.install_sticker_set("Animals", true).await.unwrap();
    client.uninstall_sticker_set("Faces").await.unwrap();
    let install = requests::<functions::messages::InstallStickerSet>(&dc).remove(0);
    assert_eq!((short_name(&install.stickerset), install.archived), ("Animals", true));
    let uninstall = requests::<functions::messages::UninstallStickerSet>(&dc).remove(0);
    assert_eq!(short_name(&uninstall.stickerset), "Faces");
}

#[tokio::test]
async fn sets_are_made_and_changed() {
    let dc = fake().await;
    let client = client(&dc).await;
    assert!(client.sticker_set_name_free("free").await.unwrap());
    assert!(!client.sticker_set_name_free("taken").await.unwrap());

    let uploaded = client.upload_sticker("smile.tgs", vec![1; 1000]).await.unwrap();
    assert_eq!(uploaded.id, 7);
    let new = NewSticker::new(&uploaded, "🙂").keywords("smile, happy");
    let made = client
        .create_sticker_set(
            PeerId::User(ADA),
            "Mine",
            "mine_by_bot",
            StickerSetKind::Emoji,
            std::slice::from_ref(&new),
        )
        .await
        .unwrap();
    assert!(made.creator);
    assert_eq!(made.stickers[0].emoji, "🙂");
    let create = requests::<functions::stickers::CreateStickerSet>(&dc).remove(0);
    assert_eq!(
        create.user_id,
        enums::InputUser::from(types::InputUser {
            user_id: ADA,
            access_hash: 35
        })
    );
    assert!(create.emojis && !create.masks);
    assert_eq!(
        (create.title.as_str(), create.short_name.as_str()),
        ("Mine", "mine_by_bot")
    );
    let enums::InputStickerSetItem::InputStickerSetItem(item) = &create.stickers[0];
    assert_eq!(
        (item.emoji.as_str(), item.keywords.as_deref()),
        ("🙂", Some("smile, happy"))
    );
    assert_eq!(item.document, uploaded.input_document());

    let sticker = &made.stickers[0];
    client.add_sticker_to_set("mine_by_bot", &new).await.unwrap();
    client.move_sticker(sticker, 3).await.unwrap();
    client.replace_sticker(sticker, &new).await.unwrap();
    client.remove_sticker_from_set(sticker).await.unwrap();
    client.rename_sticker_set("mine_by_bot", "Still mine").await.unwrap();
    client.delete_sticker_set("mine_by_bot").await.unwrap();
    assert_eq!(
        requests::<functions::stickers::ChangeStickerPosition>(&dc)[0].position,
        3
    );
    assert_eq!(
        requests::<functions::stickers::RenameStickerSet>(&dc)[0].title,
        "Still mine"
    );
    assert_eq!(
        requests::<functions::stickers::RemoveStickerFromSet>(&dc)[0].sticker,
        sticker.input_document()
    );
    assert_eq!(
        short_name(&requests::<functions::stickers::DeleteStickerSet>(&dc)[0].stickerset),
        "mine_by_bot"
    );
}
