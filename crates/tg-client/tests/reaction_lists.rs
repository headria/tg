//! Lists of reactions, emoji and sticker sets, against a fake data centre.

mod common;

use common::*;
use tg_client::{
    ArchivedKind, CachedPeer, Client, EmojiGroup, EmojiGroupKind, EmojiKeywords, PaidReactionPrivacy, PeerId, PeerKind,
    Reaction, ReactionTag,
};
use tg_tl::{enums, functions, types, Deserializable, Identifiable, RemoteCall, Serializable};

const ME: i64 = 1000;
const ADA: i64 = 500;
const NEWS: i64 = 300;

fn result<T: Serializable>(value: T) -> Vec<Action> {
    vec![Action::Result(value.to_bytes())]
}

fn emoji(e: &str) -> enums::Reaction {
    types::ReactionEmoji { emoticon: e.into() }.into()
}

fn set(name: &str, id: i64) -> enums::StickerSet {
    types::StickerSet {
        archived: false,
        official: false,
        masks: false,
        emojis: false,
        text_color: false,
        channel_emoji_status: false,
        creator: false,
        installed_date: None,
        id,
        access_hash: id + 1,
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

fn covered(name: &str, id: i64) -> enums::StickerSetCovered {
    types::StickerSetCovered {
        set: set(name, id),
        cover: types::DocumentEmpty { id: 1 }.into(),
    }
    .into()
}

fn no_updates(updates: Vec<enums::Update>) -> enums::Updates {
    types::Updates {
        updates,
        users: Vec::new(),
        chats: Vec::new(),
        date: 1,
        seq: 0,
    }
    .into()
}

fn group(title: &str) -> enums::messages::EmojiGroups {
    types::messages::EmojiGroups {
        hash: 1,
        groups: vec![
            types::EmojiGroup {
                title: title.into(),
                icon_emoji_id: 5,
                emoticons: vec!["😀".into()],
            }
            .into(),
            types::EmojiGroupGreeting {
                title: "Hi".into(),
                icon_emoji_id: 6,
                emoticons: vec!["👋".into()],
            }
            .into(),
            types::EmojiGroupPremium {
                title: "Premium".into(),
                icon_emoji_id: 7,
            }
            .into(),
        ],
    }
    .into()
}

fn keywords(from_version: i32) -> enums::EmojiKeywordsDifference {
    types::EmojiKeywordsDifference {
        lang_code: "en".into(),
        from_version,
        version: 9,
        keywords: vec![
            types::EmojiKeyword {
                keyword: "cat".into(),
                emoticons: vec!["🐱".into()],
            }
            .into(),
            types::EmojiKeywordDeleted {
                keyword: "dog".into(),
                emoticons: vec!["🐶".into()],
            }
            .into(),
        ],
    }
    .into()
}

fn featured() -> enums::messages::FeaturedStickers {
    types::messages::FeaturedStickers {
        premium: true,
        hash: 0,
        count: 2,
        sets: vec![covered("hot", 10), covered("new", 12)],
        unread: vec![12],
    }
    .into()
}

async fn fake() -> FakeDc {
    FakeDc::start(2, |call| {
        if call.is::<functions::messages::GetAvailableReactions>() {
            let doc = || -> enums::Document { types::DocumentEmpty { id: 1 }.into() };
            result(enums::messages::AvailableReactions::from(
                types::messages::AvailableReactions {
                    hash: 1,
                    reactions: vec![types::AvailableReaction {
                        inactive: true,
                        premium: false,
                        reaction: "👍".into(),
                        title: "Thumbs Up".into(),
                        static_icon: doc(),
                        appear_animation: doc(),
                        select_animation: doc(),
                        activate_animation: doc(),
                        effect_animation: doc(),
                        around_animation: None,
                        center_icon: None,
                    }
                    .into()],
                },
            ))
        } else if call.is::<functions::messages::GetTopReactions>() {
            result(enums::messages::Reactions::from(types::messages::Reactions {
                hash: 1,
                reactions: vec![emoji("👍"), enums::Reaction::Empty, emoji("🔥")],
            }))
        } else if call.is::<functions::messages::GetRecentReactions>() {
            result(enums::messages::Reactions::NotModified)
        } else if call.is::<functions::messages::GetDefaultTagReactions>() {
            result(enums::messages::Reactions::from(types::messages::Reactions {
                hash: 1,
                reactions: vec![types::ReactionCustomEmoji { document_id: 8 }.into()],
            }))
        } else if call.is::<functions::messages::GetSavedReactionTags>() {
            let request = functions::messages::GetSavedReactionTags::from_bytes(&call.query).unwrap();
            result(enums::messages::SavedReactionTags::from(
                types::messages::SavedReactionTags {
                    tags: vec![types::SavedReactionTag {
                        reaction: emoji("⭐"),
                        title: request.peer.is_none().then(|| "Later".into()),
                        count: 3,
                    }
                    .into()],
                    hash: 1,
                },
            ))
        } else if call.is::<functions::messages::GetPaidReactionPrivacy>() {
            result(no_updates(vec![types::UpdatePaidReactionPrivacy {
                private: types::PaidReactionPrivacyPeer {
                    peer: types::InputPeerChannel {
                        channel_id: NEWS,
                        access_hash: NEWS * 7,
                    }
                    .into(),
                }
                .into(),
            }
            .into()]))
        } else if call.is::<functions::messages::GetEmojiGroups>() {
            result(group("All"))
        } else if call.is::<functions::messages::GetEmojiStatusGroups>() {
            result(group("Statuses"))
        } else if call.is::<functions::messages::GetEmojiProfilePhotoGroups>() {
            result(group("Photos"))
        } else if call.is::<functions::messages::GetEmojiStickerGroups>() {
            result(enums::messages::EmojiGroups::NotModified)
        } else if call.is::<functions::messages::GetEmojiKeywords>() {
            result(keywords(0))
        } else if call.is::<functions::messages::GetEmojiKeywordsDifference>() {
            let request = functions::messages::GetEmojiKeywordsDifference::from_bytes(&call.query).unwrap();
            result(keywords(request.from_version))
        } else if call.is::<functions::messages::GetEmojiKeywordsLanguages>() {
            result(vec![enums::EmojiLanguage::from(types::EmojiLanguage {
                lang_code: "en".into(),
            })])
        } else if call.is::<functions::messages::GetEmojiURL>() {
            result(enums::EmojiURL::from(types::EmojiURL {
                url: "https://translations.telegram.org/x".into(),
            }))
        } else if call.is::<functions::messages::GetEmojiStickers>() {
            result(enums::messages::AllStickers::from(types::messages::AllStickers {
                hash: 0,
                sets: vec![set("emoji", 20)],
            }))
        } else if call.is::<functions::messages::GetMaskStickers>() {
            result(enums::messages::AllStickers::NotModified)
        } else if call.is::<functions::messages::GetFeaturedStickers>()
            || call.is::<functions::messages::GetOldFeaturedStickers>()
        {
            result(featured())
        } else if call.is::<functions::messages::GetFeaturedEmojiStickers>() {
            result(enums::messages::FeaturedStickers::from(
                types::messages::FeaturedStickersNotModified { count: 4 },
            ))
        } else if call.is::<functions::messages::GetArchivedStickers>() {
            result(enums::messages::ArchivedStickers::from(
                types::messages::ArchivedStickers {
                    count: 7,
                    sets: vec![covered("old", 30)],
                },
            ))
        } else if call.is::<functions::messages::GetAttachedStickers>() {
            result(vec![covered("on photo", 40)])
        } else if call.is::<functions::messages::SearchCustomEmoji>() {
            result(enums::EmojiList::from(types::EmojiList {
                hash: 0,
                document_id: vec![1, 2],
            }))
        } else if call.is::<functions::messages::SearchEmojiStickerSets>() {
            result(enums::messages::FoundStickerSets::from(
                types::messages::FoundStickerSets {
                    hash: 0,
                    sets: vec![covered("cats", 50)],
                },
            ))
        } else if call.is::<functions::messages::GetDocumentByHash>() {
            result(enums::Document::from(types::DocumentEmpty { id: 60 }))
        } else if call.is::<functions::messages::GetEmojiGameInfo>() {
            result(enums::messages::EmojiGameInfo::EmojiGameUnavailable)
        } else if call.is::<functions::messages::ClearRecentReactions>()
            || call.is::<functions::messages::UpdateSavedReactionTag>()
            || call.is::<functions::messages::TogglePaidReactionPrivacy>()
            || call.is::<functions::messages::ReportReaction>()
            || call.is::<functions::messages::ReadFeaturedStickers>()
            || call.is::<functions::messages::ToggleStickerSets>()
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
        (PeerId::Channel(NEWS), PeerKind::Broadcast, NEWS * 7),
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

fn input_news() -> enums::InputPeer {
    types::InputPeerChannel {
        channel_id: NEWS,
        access_hash: NEWS * 7,
    }
    .into()
}

fn names(sets: &[tg_client::StickerSet]) -> Vec<&str> {
    sets.iter().map(|set| set.short_name.as_str()).collect()
}

#[tokio::test]
async fn reactions_lists_and_tags() {
    let dc = fake().await;
    let client = client(&dc).await;

    let available = client.available_reactions().await.unwrap();
    assert_eq!(
        (
            available[0].emoji.as_str(),
            available[0].title.as_str(),
            available[0].inactive,
            available[0].premium
        ),
        ("👍", "Thumbs Up", true, false)
    );
    assert_eq!(
        client.top_reactions(5).await.unwrap(),
        [Reaction::from("👍"), Reaction::from("🔥")]
    );
    assert_eq!(requests::<functions::messages::GetTopReactions>(&dc)[0].limit, 5);
    assert!(client.recent_reactions(3).await.unwrap().is_empty());
    assert_eq!(requests::<functions::messages::GetRecentReactions>(&dc)[0].limit, 3);
    client.clear_recent_reactions().await.unwrap();
    assert_eq!(
        client.default_tag_reactions().await.unwrap(),
        [Reaction::CustomEmoji(8)]
    );

    assert_eq!(
        client.reaction_tags(None).await.unwrap(),
        [ReactionTag {
            reaction: Some(Reaction::from("⭐")),
            title: Some("Later".into()),
            count: 3,
        }]
    );
    assert_eq!(
        client.reaction_tags(Some(PeerId::User(ADA))).await.unwrap()[0].title,
        None
    );
    client
        .set_reaction_tag_title(Reaction::from("⭐"), Some("Read later"))
        .await
        .unwrap();
    let tag = &requests::<functions::messages::UpdateSavedReactionTag>(&dc)[0];
    assert_eq!(
        (tag.reaction.clone(), tag.title.as_deref()),
        (emoji("⭐"), Some("Read later"))
    );

    assert_eq!(
        client.paid_reaction_privacy().await.unwrap(),
        PaidReactionPrivacy::As(PeerId::Channel(NEWS))
    );
    for privacy in [
        PaidReactionPrivacy::Default,
        PaidReactionPrivacy::Anonymous,
        PaidReactionPrivacy::As(PeerId::Channel(NEWS)),
    ] {
        client
            .set_paid_reaction_privacy(PeerId::Channel(NEWS), 4, privacy)
            .await
            .unwrap();
    }
    assert_eq!(
        requests::<functions::messages::TogglePaidReactionPrivacy>(&dc)
            .iter()
            .map(|r| r.private.clone())
            .collect::<Vec<_>>(),
        [
            enums::PaidReactionPrivacy::Default,
            enums::PaidReactionPrivacy::Anonymous,
            types::PaidReactionPrivacyPeer { peer: input_news() }.into(),
        ]
    );

    client
        .report_reaction(PeerId::Channel(NEWS), 4, PeerId::User(ADA))
        .await
        .unwrap();
    let report = &requests::<functions::messages::ReportReaction>(&dc)[0];
    assert_eq!(
        (report.peer.clone(), report.id, report.reaction_peer.clone()),
        (
            input_news(),
            4,
            types::InputPeerUser {
                user_id: ADA,
                access_hash: ADA * 7
            }
            .into()
        )
    );
}

#[tokio::test]
async fn emoji_groups_and_keywords() {
    let dc = fake().await;
    let client = client(&dc).await;

    let all = client.emoji_groups(EmojiGroupKind::All).await.unwrap();
    assert_eq!(
        all,
        [
            EmojiGroup {
                title: "All".into(),
                icon_emoji_id: 5,
                emoticons: vec!["😀".into()],
                greeting: false,
                premium: false,
            },
            EmojiGroup {
                title: "Hi".into(),
                icon_emoji_id: 6,
                emoticons: vec!["👋".into()],
                greeting: true,
                premium: false,
            },
            EmojiGroup {
                title: "Premium".into(),
                icon_emoji_id: 7,
                emoticons: Vec::new(),
                greeting: false,
                premium: true,
            },
        ]
    );
    assert_eq!(
        client.emoji_groups(EmojiGroupKind::Statuses).await.unwrap()[0].title,
        "Statuses"
    );
    assert_eq!(
        client.emoji_groups(EmojiGroupKind::ProfilePhotos).await.unwrap()[0].title,
        "Photos"
    );
    assert!(client.emoji_groups(EmojiGroupKind::Stickers).await.unwrap().is_empty());

    assert_eq!(
        client.emoji_keywords("en", None).await.unwrap(),
        EmojiKeywords {
            language: "en".into(),
            from_version: 0,
            version: 9,
            keywords: vec![("cat".into(), vec!["🐱".into()])],
            deleted: vec![("dog".into(), vec!["🐶".into()])],
        }
    );
    assert_eq!(client.emoji_keywords("en", Some(4)).await.unwrap().from_version, 4);
    let asked = &requests::<functions::messages::GetEmojiKeywordsDifference>(&dc)[0];
    assert_eq!((asked.lang_code.as_str(), asked.from_version), ("en", 4));
    assert_eq!(client.emoji_keyword_languages(&["en", "en-GB"]).await.unwrap(), ["en"]);
    assert_eq!(
        requests::<functions::messages::GetEmojiKeywordsLanguages>(&dc)[0].lang_codes,
        ["en", "en-GB"]
    );
    assert_eq!(
        client.emoji_keywords_url("en").await.unwrap(),
        "https://translations.telegram.org/x"
    );
    assert_eq!(client.search_custom_emoji("😺").await.unwrap(), [1, 2]);
    assert_eq!(
        requests::<functions::messages::SearchCustomEmoji>(&dc)[0].emoticon,
        "😺"
    );
    assert!(client.emoji_game().await.unwrap().is_none());
}

#[tokio::test]
async fn sticker_set_lists() {
    let dc = fake().await;
    let client = client(&dc).await;

    assert_eq!(names(&client.installed_emoji_sets().await.unwrap()), ["emoji"]);
    assert!(client.installed_mask_sets().await.unwrap().is_empty());

    let hot = client.featured_sticker_sets(false).await.unwrap();
    assert_eq!(
        (hot.count, names(&hot.sets), hot.unread.as_slice(), hot.premium),
        (2, vec!["hot", "new"], &[12][..], true)
    );
    let emoji = client.featured_sticker_sets(true).await.unwrap();
    assert_eq!((emoji.count, emoji.sets.len()), (4, 0));
    client.old_featured_sticker_sets(20, 10).await.unwrap();
    let old = &requests::<functions::messages::GetOldFeaturedStickers>(&dc)[0];
    assert_eq!((old.offset, old.limit), (20, 10));
    client.read_featured_sticker_sets(&[12]).await.unwrap();
    assert_eq!(requests::<functions::messages::ReadFeaturedStickers>(&dc)[0].id, [12]);

    for kind in [ArchivedKind::Stickers, ArchivedKind::Masks, ArchivedKind::Emoji] {
        let (count, sets) = client.archived_sticker_sets(kind, 99, 5).await.unwrap();
        assert_eq!((count, names(&sets)), (7, vec!["old"]));
    }
    assert_eq!(
        requests::<functions::messages::GetArchivedStickers>(&dc)
            .iter()
            .map(|r| (r.masks, r.emojis, r.offset_id, r.limit))
            .collect::<Vec<_>>(),
        [(false, false, 99, 5), (true, false, 99, 5), (false, true, 99, 5)]
    );

    let media: enums::InputStickeredMedia = types::InputStickeredMediaPhoto {
        id: types::InputPhoto {
            id: 1,
            access_hash: 2,
            file_reference: Vec::new(),
        }
        .into(),
    }
    .into();
    assert_eq!(
        names(&client.attached_sticker_sets(media.clone()).await.unwrap()),
        ["on photo"]
    );
    assert_eq!(
        requests::<functions::messages::GetAttachedStickers>(&dc)[0].media,
        media
    );

    assert_eq!(names(&client.search_emoji_sets("cat", true).await.unwrap()), ["cats"]);
    let search = &requests::<functions::messages::SearchEmojiStickerSets>(&dc)[0];
    assert_eq!((search.q.as_str(), search.exclude_featured), ("cat", true));

    client.archive_sticker_sets(&["a", "b"], true).await.unwrap();
    client.archive_sticker_sets(&["a"], false).await.unwrap();
    client.uninstall_sticker_sets(&["c"]).await.unwrap();
    let by_name = |name: &str| -> enums::InputStickerSet {
        types::InputStickerSetShortName {
            short_name: name.into(),
        }
        .into()
    };
    assert_eq!(
        requests::<functions::messages::ToggleStickerSets>(&dc)
            .iter()
            .map(|r| (r.uninstall, r.archive, r.unarchive, r.stickersets.clone()))
            .collect::<Vec<_>>(),
        [
            (false, true, false, vec![by_name("a"), by_name("b")]),
            (false, false, true, vec![by_name("a")]),
            (true, false, false, vec![by_name("c")]),
        ]
    );

    assert_eq!(
        client.document_by_hash(&[1; 32], 100, "image/png").await.unwrap(),
        types::DocumentEmpty { id: 60 }.into()
    );
    let asked = &requests::<functions::messages::GetDocumentByHash>(&dc)[0];
    assert_eq!((asked.size, asked.mime_type.as_str()), (100, "image/png"));
}
