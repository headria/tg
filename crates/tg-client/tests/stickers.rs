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
            || call.is::<functions::stickers::ChangeSticker>()
            || call.is::<functions::stickers::SetStickerSetThumb>()
        {
            result(whole("mine_by_bot", vec![sticker(7, "🙂")]))
        } else if call.is::<functions::stickers::SuggestShortName>() {
            let request = functions::stickers::SuggestShortName::from_bytes(query).unwrap();
            result(enums::stickers::SuggestedShortName::from(
                types::stickers::SuggestedShortName {
                    short_name: format!("{}_by_me", request.title.to_lowercase()),
                },
            ))
        } else if call.is::<functions::messages::GetMyStickers>() {
            result(enums::messages::MyStickers::from(types::messages::MyStickers {
                count: 1,
                sets: vec![types::StickerSetNoCovered {
                    set: set("mine_by_bot", false, true),
                }
                .into()],
            }))
        } else if call.is::<functions::messages::ReorderStickerSets>() {
            result(true)
        } else if call.is::<functions::messages::GetFavedStickers>() {
            result(enums::messages::FavedStickers::from(types::messages::FavedStickers {
                hash: 1,
                packs: Vec::new(),
                stickers: vec![sticker(1, "🐱"), enums::Document::Empty(types::DocumentEmpty { id: 3 })],
            }))
        } else if call.is::<functions::messages::GetRecentStickers>() {
            let request = functions::messages::GetRecentStickers::from_bytes(query).unwrap();
            let stickers = if request.attached {
                vec![sticker(4, "🎩")]
            } else {
                vec![sticker(2, "🐶")]
            };
            result(enums::messages::RecentStickers::from(types::messages::RecentStickers {
                hash: 1,
                packs: Vec::new(),
                dates: vec![1; stickers.len()],
                stickers,
            }))
        } else if call.is::<functions::messages::GetStickers>() {
            let request = functions::messages::GetStickers::from_bytes(query).unwrap();
            if request.emoticon == "🐶" {
                result(enums::messages::Stickers::from(types::messages::Stickers {
                    hash: 1,
                    stickers: vec![sticker(2, "🐶")],
                }))
            } else {
                result(enums::messages::Stickers::NotModified)
            }
        } else if call.is::<functions::messages::SearchStickers>() {
            let request = functions::messages::SearchStickers::from_bytes(query).unwrap();
            if request.offset == 0 {
                result(enums::messages::FoundStickers::from(types::messages::FoundStickers {
                    next_offset: Some(1),
                    hash: 1,
                    stickers: vec![sticker(1, "🐱")],
                }))
            } else {
                result(enums::messages::FoundStickers::from(
                    types::messages::FoundStickersNotModified { next_offset: None },
                ))
            }
        } else if call.is::<functions::messages::SearchStickerSets>() {
            let covered = |name| {
                enums::StickerSetCovered::from(types::StickerSetNoCovered {
                    set: set(name, false, false),
                })
            };
            result(enums::messages::FoundStickerSets::from(
                types::messages::FoundStickerSets {
                    hash: 1,
                    sets: vec![
                        covered("Animals"),
                        types::StickerSetCovered {
                            set: set("Faces", true, false),
                            cover: sticker(5, "🙂"),
                        }
                        .into(),
                        types::StickerSetMultiCovered {
                            set: set("Cats", false, false),
                            covers: Vec::new(),
                        }
                        .into(),
                        types::StickerSetFullCovered {
                            set: set("Dogs", false, false),
                            packs: Vec::new(),
                            keywords: Vec::new(),
                            documents: Vec::new(),
                        }
                        .into(),
                    ],
                },
            ))
        } else if call.is::<functions::messages::GetCustomEmojiDocuments>() {
            let request = functions::messages::GetCustomEmojiDocuments::from_bytes(query).unwrap();
            result(
                request
                    .document_id
                    .iter()
                    .map(|id| sticker(*id, "⭐"))
                    .collect::<Vec<_>>(),
            )
        } else if call.is::<functions::messages::FaveSticker>()
            || call.is::<functions::messages::SaveRecentSticker>()
            || call.is::<functions::messages::ClearRecentStickers>()
        {
            vec![Action::Result(true.to_bytes())]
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

#[tokio::test]
async fn favorite_recent_and_found_stickers() {
    let dc = fake().await;
    let client = client(&dc).await;
    let ids = |stickers: &[tg_client::Sticker]| stickers.iter().map(|sticker| sticker.id).collect::<Vec<_>>();

    let favorites = client.favorite_stickers().await.unwrap();
    assert_eq!(ids(&favorites), [1]);
    client.set_favorite_sticker(&favorites[0], false).await.unwrap();
    client.set_favorite_sticker(&favorites[0], true).await.unwrap();
    let faved = requests::<functions::messages::FaveSticker>(&dc);
    assert_eq!((faved[0].unfave, faved[1].unfave), (true, false));
    assert_eq!(faved[0].id, favorites[0].input_document());

    let recent = client.recent_stickers(false).await.unwrap();
    assert_eq!(ids(&recent), [2]);
    assert_eq!(ids(&client.recent_stickers(true).await.unwrap()), [4]);
    client.set_recent_sticker(&recent[0], true, false).await.unwrap();
    client.set_recent_sticker(&recent[0], false, true).await.unwrap();
    let saved = requests::<functions::messages::SaveRecentSticker>(&dc);
    assert_eq!(
        saved
            .iter()
            .map(|save| (save.attached, save.unsave))
            .collect::<Vec<_>>(),
        [(true, true), (false, false)]
    );
    client.clear_recent_stickers(true).await.unwrap();
    assert!(requests::<functions::messages::ClearRecentStickers>(&dc)[0].attached);

    let dogs = client.stickers_for_emoji("🐶").await.unwrap();
    assert_eq!((dogs.len(), dogs[0].emoji.as_str()), (1, "🐶"));
    assert!(client.stickers_for_emoji("🦄").await.unwrap().is_empty());

    let page = client.search_stickers("cat", true, 0, 10).await.unwrap();
    assert_eq!((ids(&page.stickers), page.next_offset), (vec![1], Some(1)));
    let page = client.search_stickers("cat", false, 1, 10).await.unwrap();
    assert_eq!((page.stickers.len(), page.next_offset), (0, None));
    let searches = requests::<functions::messages::SearchStickers>(&dc);
    assert_eq!(
        (searches[0].q.as_str(), searches[0].emojis, searches[0].limit),
        ("cat", true, 10)
    );
    assert_eq!((searches[1].emojis, searches[1].offset), (false, 1));

    let sets = client.search_sticker_sets("an").await.unwrap();
    assert_eq!(
        sets.iter().map(|set| set.short_name.as_str()).collect::<Vec<_>>(),
        ["Animals", "Faces", "Cats", "Dogs"]
    );
    assert!(sets[1].installed);
    assert_eq!(requests::<functions::messages::SearchStickerSets>(&dc)[0].q, "an");

    let emoji = client.custom_emoji(&[8, 9]).await.unwrap();
    assert_eq!(ids(&emoji), [8, 9]);
}

#[tokio::test]
async fn own_sets_are_edited_and_ordered() {
    let dc = fake().await;
    let client = client(&dc).await;
    let set = client.get_sticker_set("Animals").await.unwrap();
    let cat = &set.stickers[0];

    client
        .edit_sticker(cat, Some("😺🐱"), Some("cat, kitty"))
        .await
        .unwrap();
    client.edit_sticker(cat, None, None).await.unwrap();
    let edits = requests::<functions::stickers::ChangeSticker>(&dc);
    assert_eq!(edits[0].sticker, cat.input_document());
    assert_eq!(
        (
            edits[0].emoji.as_deref(),
            edits[0].keywords.as_deref(),
            &edits[0].mask_coords
        ),
        (Some("😺🐱"), Some("cat, kitty"), &None)
    );
    assert_eq!((edits[1].emoji.as_deref(), edits[1].keywords.as_deref()), (None, None));

    let changed = client.set_sticker_set_thumb("mine_by_bot", Some(cat)).await.unwrap();
    assert_eq!(changed.short_name, "mine_by_bot");
    client.set_sticker_set_thumb("mine_by_bot", None).await.unwrap();
    client.set_emoji_set_thumb("mine_by_bot", Some(77)).await.unwrap();
    client.set_emoji_set_thumb("mine_by_bot", None).await.unwrap();
    let thumbs = requests::<functions::stickers::SetStickerSetThumb>(&dc);
    assert_eq!(short_name(&thumbs[0].stickerset), "mine_by_bot");
    assert_eq!(
        thumbs
            .iter()
            .map(|thumb| (thumb.thumb.clone(), thumb.thumb_document_id))
            .collect::<Vec<_>>(),
        [
            (Some(cat.input_document()), None),
            (None, None),
            (None, Some(77)),
            (None, Some(0)),
        ]
    );

    assert_eq!(client.suggest_sticker_set_name("Cats").await.unwrap(), "cats_by_me");
    let mine = client.my_sticker_sets().await.unwrap();
    assert_eq!(
        mine.iter().map(|set| set.short_name.as_str()).collect::<Vec<_>>(),
        ["mine_by_bot"]
    );
    let asked = &requests::<functions::messages::GetMyStickers>(&dc)[0];
    assert_eq!((asked.offset_id, asked.limit), (0, 100));

    client
        .reorder_sticker_sets(StickerSetKind::Stickers, &[3, 1])
        .await
        .unwrap();
    client.reorder_sticker_sets(StickerSetKind::Masks, &[2]).await.unwrap();
    client.reorder_sticker_sets(StickerSetKind::Emoji, &[]).await.unwrap();
    assert_eq!(
        requests::<functions::messages::ReorderStickerSets>(&dc)
            .iter()
            .map(|request| (request.masks, request.emojis, request.order.clone()))
            .collect::<Vec<_>>(),
        [
            (false, false, vec![3, 1]),
            (true, false, vec![2]),
            (false, true, vec![])
        ]
    );
}
