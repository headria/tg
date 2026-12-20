//! Lists of reactions, emoji and sticker sets: what may be reacted with,
//! the top and recent ones, tags in Saved Messages, paid reaction privacy,
//! emoji groups and keywords, featured and archived sets.

use tg_tl::{enums, functions, types};

use super::messages::updates_of;
use super::stickers::{by_name, covered_sets};
use super::{Client, Reaction, StickerSet};
use crate::peers::PeerId;
use crate::Error;

/// A reaction that the server allows, with its animations.
#[derive(Debug, Clone, PartialEq)]
pub struct AvailableReaction {
    pub emoji: String,
    pub title: String,
    /// No longer offered, though old reactions with it stay.
    pub inactive: bool,
    pub premium: bool,
    pub raw: types::AvailableReaction,
}

/// A tag in Saved Messages: a reaction with a title, and how many
/// messages carry it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReactionTag {
    pub reaction: Option<Reaction>,
    pub title: Option<String>,
    pub count: i32,
}

/// Who a paid reaction shows as coming from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaidReactionPrivacy {
    /// This account, as by default.
    Default,
    Anonymous,
    /// A channel this account runs.
    As(PeerId),
}

/// Which emoji groups to list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EmojiGroupKind {
    /// For the emoji keyboard.
    All,
    /// For emoji statuses.
    Statuses,
    /// For profile photos made of an emoji.
    ProfilePhotos,
    /// For stickers.
    Stickers,
}

/// A group of emoji, such as smileys or animals, shown by its icon.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EmojiGroup {
    pub title: String,
    /// The custom emoji for its icon.
    pub icon_emoji_id: i64,
    /// Empty for the group of Premium emoji.
    pub emoticons: Vec<String>,
    /// Greetings, shown first to new users.
    pub greeting: bool,
    pub premium: bool,
}

/// The words that suggest emoji in a language, or what changed in them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EmojiKeywords {
    pub language: String,
    pub from_version: i32,
    pub version: i32,
    pub keywords: Vec<(String, Vec<String>)>,
    /// Emoji no longer suggested by these words.
    pub deleted: Vec<(String, Vec<String>)>,
}

/// The sticker sets that Telegram shows as trending.
#[derive(Debug, Clone, PartialEq)]
pub struct FeaturedSets {
    pub count: i32,
    pub sets: Vec<StickerSet>,
    /// The ids of the sets not yet seen.
    pub unread: Vec<i64>,
    /// Only for Premium accounts.
    pub premium: bool,
}

/// Which archived sets to list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArchivedKind {
    Stickers,
    Masks,
    Emoji,
}

fn reactions(answer: enums::messages::Reactions) -> Vec<Reaction> {
    match answer {
        enums::messages::Reactions::Reactions(answer) => {
            answer.reactions.iter().filter_map(Reaction::from_raw).collect()
        }
        enums::messages::Reactions::NotModified => Vec::new(),
    }
}

fn featured(answer: enums::messages::FeaturedStickers) -> FeaturedSets {
    match answer {
        enums::messages::FeaturedStickers::FeaturedStickers(answer) => FeaturedSets {
            count: answer.count,
            sets: covered_sets(&answer.sets),
            unread: answer.unread,
            premium: answer.premium,
        },
        enums::messages::FeaturedStickers::NotModified(answer) => FeaturedSets {
            count: answer.count,
            sets: Vec::new(),
            unread: Vec::new(),
            premium: false,
        },
    }
}

fn keywords(answer: enums::EmojiKeywordsDifference) -> EmojiKeywords {
    let enums::EmojiKeywordsDifference::EmojiKeywordsDifference(answer) = answer;
    let mut keywords = Vec::new();
    let mut deleted = Vec::new();
    for keyword in answer.keywords {
        match keyword {
            enums::EmojiKeyword::EmojiKeyword(k) => keywords.push((k.keyword, k.emoticons)),
            enums::EmojiKeyword::Deleted(k) => deleted.push((k.keyword, k.emoticons)),
        }
    }
    EmojiKeywords {
        language: answer.lang_code,
        from_version: answer.from_version,
        version: answer.version,
        keywords,
        deleted,
    }
}

fn all_sets(answer: enums::messages::AllStickers) -> Vec<StickerSet> {
    match answer {
        enums::messages::AllStickers::AllStickers(all) => all.sets.iter().map(StickerSet::from_raw).collect(),
        enums::messages::AllStickers::NotModified => Vec::new(),
    }
}

impl Client {
    /// The reactions that the server allows.
    pub async fn available_reactions(&self) -> Result<Vec<AvailableReaction>, Error> {
        Ok(
            match self
                .invoke(&functions::messages::GetAvailableReactions { hash: 0 })
                .await?
            {
                enums::messages::AvailableReactions::AvailableReactions(answer) => answer
                    .reactions
                    .into_iter()
                    .map(|enums::AvailableReaction::AvailableReaction(raw)| AvailableReaction {
                        emoji: raw.reaction.clone(),
                        title: raw.title.clone(),
                        inactive: raw.inactive,
                        premium: raw.premium,
                        raw,
                    })
                    .collect(),
                // Only with a hash, which this doesn't send.
                enums::messages::AvailableReactions::NotModified => Vec::new(),
            },
        )
    }

    /// The reactions used most, up to `limit`.
    pub async fn top_reactions(&self, limit: i32) -> Result<Vec<Reaction>, Error> {
        Ok(reactions(
            self.invoke(&functions::messages::GetTopReactions { limit, hash: 0 })
                .await?,
        ))
    }

    /// The reactions this account used lately, up to `limit`.
    pub async fn recent_reactions(&self, limit: i32) -> Result<Vec<Reaction>, Error> {
        Ok(reactions(
            self.invoke(&functions::messages::GetRecentReactions { limit, hash: 0 })
                .await?,
        ))
    }

    pub async fn clear_recent_reactions(&self) -> Result<(), Error> {
        self.invoke(&functions::messages::ClearRecentReactions {})
            .await
            .map(drop)
    }

    /// The reactions offered as tags in Saved Messages.
    pub async fn default_tag_reactions(&self) -> Result<Vec<Reaction>, Error> {
        Ok(reactions(
            self.invoke(&functions::messages::GetDefaultTagReactions { hash: 0 })
                .await?,
        ))
    }

    /// The tags used in Saved Messages, or in its dialog with one chat.
    pub async fn reaction_tags(&self, saved_chat: Option<PeerId>) -> Result<Vec<ReactionTag>, Error> {
        let peer = match saved_chat {
            Some(chat) => Some(self.input_peer(chat).await?),
            None => None,
        };
        Ok(
            match self
                .invoke(&functions::messages::GetSavedReactionTags { peer, hash: 0 })
                .await?
            {
                enums::messages::SavedReactionTags::SavedReactionTags(answer) => answer
                    .tags
                    .iter()
                    .map(|enums::SavedReactionTag::SavedReactionTag(tag)| ReactionTag {
                        reaction: Reaction::from_raw(&tag.reaction),
                        title: tag.title.clone(),
                        count: tag.count,
                    })
                    .collect(),
                enums::messages::SavedReactionTags::NotModified => Vec::new(),
            },
        )
    }

    /// Names a tag, or with `None`, takes its name away.
    pub async fn set_reaction_tag_title(&self, reaction: Reaction, title: Option<&str>) -> Result<(), Error> {
        let request = functions::messages::UpdateSavedReactionTag {
            reaction: reaction.to_raw(),
            title: title.map(str::to_owned),
        };
        self.invoke(&request).await.map(drop)
    }

    /// Who this account's paid reactions show as coming from by default.
    pub async fn paid_reaction_privacy(&self) -> Result<PaidReactionPrivacy, Error> {
        let updates = self.invoke(&functions::messages::GetPaidReactionPrivacy {}).await?;
        updates_of(&updates)
            .iter()
            .find_map(|update| match update {
                enums::Update::PaidReactionPrivacy(update) => Some(match &update.private {
                    enums::PaidReactionPrivacy::Default => PaidReactionPrivacy::Default,
                    enums::PaidReactionPrivacy::Anonymous => PaidReactionPrivacy::Anonymous,
                    enums::PaidReactionPrivacy::Peer(peer) => match &peer.peer {
                        enums::InputPeer::Channel(channel) => {
                            PaidReactionPrivacy::As(PeerId::Channel(channel.channel_id))
                        }
                        enums::InputPeer::User(user) => PaidReactionPrivacy::As(PeerId::User(user.user_id)),
                        _ => PaidReactionPrivacy::Default,
                    },
                }),
                _ => None,
            })
            .ok_or(Error::Unexpected("the answer holds no paid reaction privacy"))
    }

    /// Who this account's paid reaction to a message shows as coming from.
    pub async fn set_paid_reaction_privacy(
        &self,
        chat: PeerId,
        message_id: i32,
        privacy: PaidReactionPrivacy,
    ) -> Result<(), Error> {
        let private = match privacy {
            PaidReactionPrivacy::Default => enums::PaidReactionPrivacy::Default,
            PaidReactionPrivacy::Anonymous => enums::PaidReactionPrivacy::Anonymous,
            PaidReactionPrivacy::As(peer) => types::PaidReactionPrivacyPeer {
                peer: self.input_peer(peer).await?,
            }
            .into(),
        };
        let request = functions::messages::TogglePaidReactionPrivacy {
            peer: self.input_peer(chat).await?,
            msg_id: message_id,
            private,
        };
        self.invoke(&request).await.map(drop)
    }

    /// Reports someone's reaction to a message.
    pub async fn report_reaction(&self, chat: PeerId, message_id: i32, reactor: PeerId) -> Result<(), Error> {
        let request = functions::messages::ReportReaction {
            peer: self.input_peer(chat).await?,
            id: message_id,
            reaction_peer: self.input_peer(reactor).await?,
        };
        self.invoke(&request).await.map(drop)
    }

    /// The groups that emoji are shown in.
    pub async fn emoji_groups(&self, kind: EmojiGroupKind) -> Result<Vec<EmojiGroup>, Error> {
        let answer = match kind {
            EmojiGroupKind::All => self.invoke(&functions::messages::GetEmojiGroups { hash: 0 }).await?,
            EmojiGroupKind::Statuses => {
                self.invoke(&functions::messages::GetEmojiStatusGroups { hash: 0 })
                    .await?
            }
            EmojiGroupKind::ProfilePhotos => {
                self.invoke(&functions::messages::GetEmojiProfilePhotoGroups { hash: 0 })
                    .await?
            }
            EmojiGroupKind::Stickers => {
                self.invoke(&functions::messages::GetEmojiStickerGroups { hash: 0 })
                    .await?
            }
        };
        let groups = match answer {
            enums::messages::EmojiGroups::EmojiGroups(answer) => answer.groups,
            enums::messages::EmojiGroups::NotModified => Vec::new(),
        };
        Ok(groups
            .into_iter()
            .map(|group| match group {
                enums::EmojiGroup::EmojiGroup(g) => EmojiGroup {
                    title: g.title,
                    icon_emoji_id: g.icon_emoji_id,
                    emoticons: g.emoticons,
                    greeting: false,
                    premium: false,
                },
                enums::EmojiGroup::Greeting(g) => EmojiGroup {
                    title: g.title,
                    icon_emoji_id: g.icon_emoji_id,
                    emoticons: g.emoticons,
                    greeting: true,
                    premium: false,
                },
                enums::EmojiGroup::Premium(g) => EmojiGroup {
                    title: g.title,
                    icon_emoji_id: g.icon_emoji_id,
                    emoticons: Vec::new(),
                    greeting: false,
                    premium: true,
                },
            })
            .collect())
    }

    /// The words that suggest emoji in a language: all of them, or with
    /// `from_version`, what changed since.
    pub async fn emoji_keywords(&self, language: &str, from_version: Option<i32>) -> Result<EmojiKeywords, Error> {
        let lang_code = language.to_owned();
        Ok(keywords(match from_version {
            Some(from_version) => {
                self.invoke(&functions::messages::GetEmojiKeywordsDifference {
                    lang_code,
                    from_version,
                })
                .await?
            }
            None => {
                self.invoke(&functions::messages::GetEmojiKeywords { lang_code })
                    .await?
            }
        }))
    }

    /// The languages whose keywords suit these of the user's.
    pub async fn emoji_keyword_languages(&self, languages: &[&str]) -> Result<Vec<String>, Error> {
        let request = functions::messages::GetEmojiKeywordsLanguages {
            lang_codes: languages.iter().map(|lang| (*lang).to_owned()).collect(),
        };
        Ok(self
            .invoke(&request)
            .await?
            .into_iter()
            .map(|enums::EmojiLanguage::EmojiLanguage(lang)| lang.lang_code)
            .collect())
    }

    /// A link that signs in to suggest new emoji keywords in a language.
    pub async fn emoji_keywords_url(&self, language: &str) -> Result<String, Error> {
        let request = functions::messages::GetEmojiURL {
            lang_code: language.to_owned(),
        };
        let enums::EmojiURL::EmojiURL(url) = self.invoke(&request).await?;
        Ok(url.url)
    }

    /// The custom emoji sets that the account installed.
    pub async fn installed_emoji_sets(&self) -> Result<Vec<StickerSet>, Error> {
        Ok(all_sets(
            self.invoke(&functions::messages::GetEmojiStickers { hash: 0 }).await?,
        ))
    }

    /// The mask sets that the account installed.
    pub async fn installed_mask_sets(&self) -> Result<Vec<StickerSet>, Error> {
        Ok(all_sets(
            self.invoke(&functions::messages::GetMaskStickers { hash: 0 }).await?,
        ))
    }

    /// The trending sticker sets, or with `emoji`, custom emoji sets.
    pub async fn featured_sticker_sets(&self, emoji: bool) -> Result<FeaturedSets, Error> {
        Ok(featured(if emoji {
            self.invoke(&functions::messages::GetFeaturedEmojiStickers { hash: 0 })
                .await?
        } else {
            self.invoke(&functions::messages::GetFeaturedStickers { hash: 0 })
                .await?
        }))
    }

    /// Sets that were trending before, from an offset.
    pub async fn old_featured_sticker_sets(&self, offset: i32, limit: i32) -> Result<FeaturedSets, Error> {
        Ok(featured(
            self.invoke(&functions::messages::GetOldFeaturedStickers { offset, limit, hash: 0 })
                .await?,
        ))
    }

    /// Marks trending sets as seen, or with none, all of them.
    pub async fn read_featured_sticker_sets(&self, ids: &[i64]) -> Result<(), Error> {
        self.invoke(&functions::messages::ReadFeaturedStickers { id: ids.to_vec() })
            .await
            .map(drop)
    }

    /// The archived sets of a kind, older than the set with `offset_id`
    /// (0 for the newest). Returns how many there are, and the sets.
    pub async fn archived_sticker_sets(
        &self,
        kind: ArchivedKind,
        offset_id: i64,
        limit: i32,
    ) -> Result<(i32, Vec<StickerSet>), Error> {
        let request = functions::messages::GetArchivedStickers {
            masks: kind == ArchivedKind::Masks,
            emojis: kind == ArchivedKind::Emoji,
            offset_id,
            limit,
        };
        let enums::messages::ArchivedStickers::ArchivedStickers(answer) = self.invoke(&request).await?;
        Ok((answer.count, covered_sets(&answer.sets)))
    }

    /// The sets of the stickers attached to a photo or video.
    pub async fn attached_sticker_sets(&self, media: enums::InputStickeredMedia) -> Result<Vec<StickerSet>, Error> {
        let sets = self.invoke(&functions::messages::GetAttachedStickers { media }).await?;
        Ok(covered_sets(&sets))
    }

    /// The custom emoji that stand for an emoji, by document id.
    pub async fn search_custom_emoji(&self, emoji: &str) -> Result<Vec<i64>, Error> {
        let request = functions::messages::SearchCustomEmoji {
            emoticon: emoji.to_owned(),
            hash: 0,
        };
        Ok(match self.invoke(&request).await? {
            enums::EmojiList::EmojiList(list) => list.document_id,
            enums::EmojiList::NotModified => Vec::new(),
        })
    }

    /// Searches custom emoji sets by name.
    pub async fn search_emoji_sets(&self, query: &str, exclude_featured: bool) -> Result<Vec<StickerSet>, Error> {
        let request = functions::messages::SearchEmojiStickerSets {
            exclude_featured,
            q: query.to_owned(),
            hash: 0,
        };
        Ok(match self.invoke(&request).await? {
            enums::messages::FoundStickerSets::FoundStickerSets(found) => covered_sets(&found.sets),
            enums::messages::FoundStickerSets::NotModified => Vec::new(),
        })
    }

    async fn toggle_sticker_sets(
        &self,
        names: &[&str],
        uninstall: bool,
        archive: bool,
        unarchive: bool,
    ) -> Result<(), Error> {
        let request = functions::messages::ToggleStickerSets {
            uninstall,
            archive,
            unarchive,
            stickersets: names.iter().map(|name| by_name(name)).collect(),
        };
        self.invoke(&request).await.map(drop)
    }

    /// Archives installed sets, by name, or with `false`, takes them out.
    pub async fn archive_sticker_sets(&self, names: &[&str], archive: bool) -> Result<(), Error> {
        self.toggle_sticker_sets(names, false, archive, !archive).await
    }

    /// Uninstalls several sets at once, by name.
    pub async fn uninstall_sticker_sets(&self, names: &[&str]) -> Result<(), Error> {
        self.toggle_sticker_sets(names, true, false, false).await
    }

    /// A file already on Telegram's servers, by its SHA-256, size and type,
    /// to send without uploading it.
    pub async fn document_by_hash(&self, sha256: &[u8], size: i64, mime_type: &str) -> Result<enums::Document, Error> {
        let request = functions::messages::GetDocumentByHash {
            sha256: sha256.to_vec(),
            size,
            mime_type: mime_type.to_owned(),
        };
        self.invoke(&request).await
    }

    /// The dice game for Stars: how it stands for this account, or `None`
    /// where it isn't offered.
    pub async fn emoji_game(&self) -> Result<Option<types::messages::EmojiGameDiceInfo>, Error> {
        Ok(match self.invoke(&functions::messages::GetEmojiGameInfo {}).await? {
            enums::messages::EmojiGameInfo::EmojiGameDiceInfo(info) => Some(info),
            enums::messages::EmojiGameInfo::EmojiGameUnavailable => None,
        })
    }
}
