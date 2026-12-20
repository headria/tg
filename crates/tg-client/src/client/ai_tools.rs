//! Telegram's AI text tools: rewriting a draft (proofreading, emoji, a
//! translation, a tone), summing up messages, and the tones themselves.

use tg_tl::{enums, functions, types};

use super::Client;
use crate::peers::PeerId;
use crate::Error;

/// A text with its formatting.
pub type Formatted = (String, Vec<enums::MessageEntity>);

fn formatted(text: enums::TextWithEntities) -> Formatted {
    let enums::TextWithEntities::TextWithEntities(text) = text;
    (text.text, text.entities)
}

/// Which tone a rewrite takes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToneRef {
    /// One of Telegram's own, by name, as a [`Tone`]'s `reference` gives it.
    Default(String),
    /// One that users made, by id.
    Id { id: i64, access_hash: i64 },
    /// One that users made, by its name in links.
    Slug(String),
    /// A prompt of this account's own, for this one rewrite.
    Prompt(String),
}

impl ToneRef {
    pub fn to_raw(&self) -> enums::InputAiComposeTone {
        match self {
            Self::Default(tone) => types::InputAiComposeToneDefault { tone: tone.clone() }.into(),
            Self::Id { id, access_hash } => types::InputAiComposeToneID {
                id: *id,
                access_hash: *access_hash,
            }
            .into(),
            Self::Slug(slug) => types::InputAiComposeToneSlug { slug: slug.clone() }.into(),
            Self::Prompt(prompt) => types::InputAiComposeToneSingleUse {
                custom_prompt: prompt.clone(),
            }
            .into(),
        }
    }
}

/// A tone that rewrites may take.
#[derive(Debug, Clone, PartialEq)]
pub struct Tone {
    /// How requests name it.
    pub reference: ToneRef,
    pub title: String,
    pub emoji_id: Option<i64>,
    /// For a tone that users made: its name in links, its prompt (for its
    /// author), how many installed it, who made it, and an example of a
    /// text before and after.
    pub slug: Option<String>,
    pub prompt: Option<String>,
    pub installs: Option<i32>,
    pub author: Option<PeerId>,
    /// This account made it.
    pub mine: bool,
    pub example: Option<(Formatted, Formatted)>,
}

impl Tone {
    pub fn from_raw(tone: &enums::AiComposeTone) -> Self {
        match tone {
            enums::AiComposeTone::AiComposeTone(tone) => Self {
                reference: ToneRef::Id {
                    id: tone.id,
                    access_hash: tone.access_hash,
                },
                title: tone.title.clone(),
                emoji_id: tone.emoji_id,
                slug: Some(tone.slug.clone()),
                prompt: tone.prompt.clone(),
                installs: tone.installs_count,
                author: tone.author_id.map(PeerId::User),
                mine: tone.creator,
                example: tone.example_english.clone().map(example),
            },
            enums::AiComposeTone::Default(tone) => Self {
                reference: ToneRef::Default(tone.tone.clone()),
                title: tone.title.clone(),
                emoji_id: Some(tone.emoji_id),
                slug: None,
                prompt: None,
                installs: None,
                author: None,
                mine: false,
                example: None,
            },
        }
    }
}

fn example(example: enums::AiComposeToneExample) -> (Formatted, Formatted) {
    let enums::AiComposeToneExample::AiComposeToneExample(example) = example;
    (formatted(example.from), formatted(example.to))
}

/// What a rewrite does: any of proofreading, adding emoji, translating
/// and taking a tone.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Rewrite {
    pub proofread: bool,
    pub emojify: bool,
    /// A language, by two letters such as "de".
    pub translate_to: Option<String>,
    pub tone: Option<ToneRef>,
}

impl Rewrite {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn proofread(mut self) -> Self {
        self.proofread = true;
        self
    }

    pub fn emojify(mut self) -> Self {
        self.emojify = true;
        self
    }

    pub fn translate_to(mut self, lang: impl Into<String>) -> Self {
        self.translate_to = Some(lang.into());
        self
    }

    pub fn tone(mut self, tone: ToneRef) -> Self {
        self.tone = Some(tone);
        self
    }

    fn style(&self) -> enums::InputAiComposeStyle {
        types::InputAiComposeStyle {
            emojify: self.emojify,
            proofread: self.proofread,
            tone: self.tone.as_ref().map(ToneRef::to_raw),
            to_lang: self.translate_to.clone(),
        }
        .into()
    }
}

/// A rewritten text, and for proofreading, the text with what changed
/// marked.
#[derive(Debug, Clone, PartialEq)]
pub struct Rewritten {
    pub text: Formatted,
    pub changes: Option<Formatted>,
}

/// A tone's new title, prompt or emoji, or whether its author is shown;
/// `None` keeps each as it is.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ToneEdit {
    pub title: Option<String>,
    pub prompt: Option<String>,
    pub emoji_id: Option<i64>,
    pub show_author: Option<bool>,
}

fn tones(answer: enums::aicompose::Tones) -> Vec<Tone> {
    match answer {
        enums::aicompose::Tones::Tones(answer) => answer.tones.iter().map(Tone::from_raw).collect(),
        // Only with a hash, which this doesn't send.
        enums::aicompose::Tones::NotModified => Vec::new(),
    }
}

impl Client {
    /// Rewrites a text with Telegram's AI.
    pub async fn rewrite_text(
        &self,
        text: &str,
        entities: &[enums::MessageEntity],
        how: Rewrite,
    ) -> Result<Rewritten, Error> {
        let request = functions::messages::ComposeMessageWithAI {
            proofread: how.proofread,
            emojify: how.emojify,
            text: types::TextWithEntities {
                text: text.to_owned(),
                entities: self.input_entities(entities).await?.unwrap_or_default(),
            }
            .into(),
            translate_to_lang: how.translate_to,
            tone: how.tone.as_ref().map(ToneRef::to_raw),
        };
        let enums::messages::ComposedMessageWithAI::ComposedMessageWithAI(answer) = self.invoke(&request).await?;
        Ok(Rewritten {
            text: formatted(answer.result_text),
            changes: answer.diff_text.map(formatted),
        })
    }

    /// Sums up a message, in a language or the message's own, and with a
    /// tone's name or none.
    pub async fn summarize_message(
        &self,
        chat: PeerId,
        message_id: i32,
        to_lang: Option<&str>,
        tone: Option<&str>,
    ) -> Result<Formatted, Error> {
        let request = functions::messages::SummarizeText {
            peer: self.input_peer(chat).await?,
            id: message_id,
            to_lang: to_lang.map(str::to_owned),
            tone: tone.map(str::to_owned),
        };
        Ok(formatted(self.invoke(&request).await?))
    }

    /// The tones that rewrites may take: Telegram's and those this account
    /// made or saved.
    pub async fn ai_tones(&self) -> Result<Vec<Tone>, Error> {
        Ok(tones(self.invoke(&functions::aicompose::GetTones { hash: 0 }).await?))
    }

    /// A tone, as by a link to it.
    pub async fn ai_tone(&self, tone: ToneRef) -> Result<Option<Tone>, Error> {
        let request = functions::aicompose::GetTone { tone: tone.to_raw() };
        Ok(tones(self.invoke(&request).await?).into_iter().next())
    }

    /// Makes a tone of this account's own.
    pub async fn create_ai_tone(
        &self,
        title: &str,
        prompt: &str,
        emoji_id: i64,
        show_author: bool,
    ) -> Result<Tone, Error> {
        let request = functions::aicompose::CreateTone {
            display_author: show_author,
            emoji_id,
            title: title.to_owned(),
            prompt: prompt.to_owned(),
        };
        Ok(Tone::from_raw(&self.invoke(&request).await?))
    }

    /// Changes a tone that this account made.
    pub async fn edit_ai_tone(&self, tone: ToneRef, edit: ToneEdit) -> Result<Tone, Error> {
        let request = functions::aicompose::UpdateTone {
            tone: tone.to_raw(),
            display_author: edit.show_author,
            emoji_id: edit.emoji_id,
            title: edit.title,
            prompt: edit.prompt,
        };
        Ok(Tone::from_raw(&self.invoke(&request).await?))
    }

    /// Saves another's tone to this account's list, or with `false`, takes
    /// it off.
    pub async fn save_ai_tone(&self, tone: ToneRef, saved: bool) -> Result<(), Error> {
        let request = functions::aicompose::SaveTone {
            tone: tone.to_raw(),
            unsave: !saved,
        };
        self.invoke(&request).await.map(drop)
    }

    /// Deletes a tone that this account made.
    pub async fn delete_ai_tone(&self, tone: ToneRef) -> Result<(), Error> {
        let request = functions::aicompose::DeleteTone { tone: tone.to_raw() };
        self.invoke(&request).await.map(drop)
    }

    /// One of a tone's examples, by number: a text before and after.
    pub async fn ai_tone_example(&self, tone: ToneRef, number: i32) -> Result<(Formatted, Formatted), Error> {
        let request = functions::aicompose::GetToneExample {
            tone: tone.to_raw(),
            num: number,
        };
        Ok(example(self.invoke(&request).await?))
    }

    /// Rewrites what this account writes in a chat in a way, or with `None`,
    /// stops doing it.
    pub async fn set_chat_ai_style(&self, chat: PeerId, style: Option<Rewrite>) -> Result<(), Error> {
        let request = functions::aicompose::SetChatStyle {
            peer: self.input_peer(chat).await?,
            style: style.as_ref().map(Rewrite::style),
        };
        self.invoke(&request).await.map(drop)
    }
}
