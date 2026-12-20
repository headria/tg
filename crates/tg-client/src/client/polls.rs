//! Polls, quizzes and reactions.

use tg_tl::{enums, functions, types};

use super::messages::{random_id, updates_of};
use super::{Client, InputMessage, Message};
use crate::peers::PeerId;
use crate::{text, Error};

/// A poll or quiz to send, with [`InputMessage::poll`].
///
/// ```
/// use tg_client::{InputMessage, NewPoll};
///
/// let poll = NewPoll::new("Tea or coffee?", ["Tea", "Coffee"]).public_voters();
/// let quiz = NewPoll::new("2 + 2?", ["3", "4", "5"]).quiz(1).solution("It is **4**.");
/// let message = InputMessage::default().poll(quiz);
/// ```
#[derive(Debug, Clone, PartialEq)]
pub struct NewPoll {
    pub question: String,
    pub answers: Vec<String>,
    /// Whether everyone sees who voted for what.
    pub public_voters: bool,
    /// Whether a voter may pick more than one answer. Not for a quiz.
    pub multiple_choice: bool,
    /// The right answers, by index, which makes the poll a quiz.
    pub correct: Option<Vec<usize>>,
    /// Shown after a wrong answer to a quiz, written in Markdown.
    pub solution: Option<String>,
    /// Closes this many seconds after it is sent, from 5 to 600.
    pub close_period: Option<i32>,
    /// Closes at this time, in seconds since 1970.
    pub close_date: Option<i32>,
    pub shuffle_answers: bool,
    /// Voters may add answers of their own. See [`Client::add_poll_answer`].
    pub open_answers: bool,
    /// A vote can't be taken back or changed.
    pub revoting_disabled: bool,
    /// The results show only once the poll is closed.
    pub hide_results_until_close: bool,
    /// In a channel, only its subscribers may vote.
    pub subscribers_only: bool,
}

impl NewPoll {
    pub fn new(question: impl Into<String>, answers: impl IntoIterator<Item = impl Into<String>>) -> Self {
        Self {
            question: question.into(),
            answers: answers.into_iter().map(Into::into).collect(),
            public_voters: false,
            multiple_choice: false,
            correct: None,
            solution: None,
            close_period: None,
            close_date: None,
            shuffle_answers: false,
            open_answers: false,
            revoting_disabled: false,
            hide_results_until_close: false,
            subscribers_only: false,
        }
    }

    pub fn public_voters(mut self) -> Self {
        self.public_voters = true;
        self
    }

    pub fn multiple_choice(mut self) -> Self {
        self.multiple_choice = true;
        self
    }

    /// A quiz, with this answer right.
    pub fn quiz(mut self, correct: usize) -> Self {
        self.correct = Some(vec![correct]);
        self
    }

    pub fn solution(mut self, markdown: impl Into<String>) -> Self {
        self.solution = Some(markdown.into());
        self
    }

    pub fn close_period(mut self, seconds: i32) -> Self {
        self.close_period = Some(seconds);
        self
    }

    pub fn close_date(mut self, date: i32) -> Self {
        self.close_date = Some(date);
        self
    }

    pub fn shuffle_answers(mut self) -> Self {
        self.shuffle_answers = true;
        self
    }

    pub fn open_answers(mut self) -> Self {
        self.open_answers = true;
        self
    }

    pub fn no_revoting(mut self) -> Self {
        self.revoting_disabled = true;
        self
    }

    pub fn hide_results_until_close(mut self) -> Self {
        self.hide_results_until_close = true;
        self
    }

    pub fn subscribers_only(mut self) -> Self {
        self.subscribers_only = true;
        self
    }

    pub(super) fn into_media(self) -> enums::InputMedia {
        let poll = types::Poll {
            id: random_id(),
            closed: false,
            public_voters: self.public_voters,
            multiple_choice: self.multiple_choice,
            quiz: self.correct.is_some(),
            open_answers: self.open_answers,
            revoting_disabled: self.revoting_disabled,
            shuffle_answers: self.shuffle_answers,
            hide_results_until_close: self.hide_results_until_close,
            creator: false,
            subscribers_only: self.subscribers_only,
            question: plain(self.question),
            answers: self
                .answers
                .into_iter()
                .map(|answer| {
                    types::InputPollAnswer {
                        text: plain(answer),
                        media: None,
                    }
                    .into()
                })
                .collect(),
            close_period: self.close_period,
            close_date: self.close_date,
            countries_iso2: None,
            hash: 0,
        };
        let (solution, solution_entities) = match self.solution {
            Some(solution) => {
                let (text, entities) = text::parse_markdown(&solution);
                (Some(text), Some(entities))
            }
            None => (None, None),
        };
        types::InputMediaPoll {
            poll: poll.into(),
            correct_answers: self
                .correct
                .map(|correct| correct.into_iter().map(|index| index as i32).collect()),
            attached_media: None,
            solution,
            solution_entities,
            solution_media: None,
        }
        .into()
    }
}

fn plain(text: String) -> enums::TextWithEntities {
    types::TextWithEntities {
        text,
        entities: Vec::new(),
    }
    .into()
}

/// How a poll's votes stand.
#[derive(Debug, Clone, PartialEq)]
pub struct PollResults {
    /// Votes for each answer, in the poll's order. Empty while the poll
    /// hides them from someone who hasn't voted.
    pub answers: Vec<AnswerVotes>,
    pub total_voters: Option<i32>,
    /// Shown after a wrong answer to a quiz.
    pub solution: Option<String>,
    pub raw: types::PollResults,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct AnswerVotes {
    pub option: Vec<u8>,
    pub voters: i32,
    /// This account voted for it.
    pub chosen: bool,
    /// The right answer of a quiz, once known.
    pub correct: bool,
}

impl PollResults {
    pub fn from_raw(results: &enums::PollResults) -> Self {
        let enums::PollResults::PollResults(raw) = results;
        Self {
            answers: raw
                .results
                .iter()
                .flatten()
                .map(|enums::PollAnswerVoters::PollAnswerVoters(votes)| AnswerVotes {
                    option: votes.option.clone(),
                    voters: votes.voters.unwrap_or_default(),
                    chosen: votes.chosen,
                    correct: votes.correct,
                })
                .collect(),
            total_voters: raw.total_voters,
            solution: raw.solution.clone(),
            raw: raw.clone(),
        }
    }
}

/// A reaction to a message.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Reaction {
    /// One of the emoji that the server allows, such as 👍.
    Emoji(String),
    /// A custom emoji, by document id. Only for Premium accounts.
    CustomEmoji(i64),
    /// Stars paid to the channel.
    Paid,
}

impl From<&str> for Reaction {
    fn from(emoji: &str) -> Self {
        Self::Emoji(emoji.to_owned())
    }
}

impl Reaction {
    pub fn from_raw(reaction: &enums::Reaction) -> Option<Self> {
        match reaction {
            enums::Reaction::Empty => None,
            enums::Reaction::Emoji(reaction) => Some(Self::Emoji(reaction.emoticon.clone())),
            enums::Reaction::CustomEmoji(reaction) => Some(Self::CustomEmoji(reaction.document_id)),
            enums::Reaction::Paid => Some(Self::Paid),
        }
    }

    pub fn to_raw(&self) -> enums::Reaction {
        match self {
            Self::Emoji(emoticon) => types::ReactionEmoji {
                emoticon: emoticon.clone(),
            }
            .into(),
            Self::CustomEmoji(document_id) => types::ReactionCustomEmoji {
                document_id: *document_id,
            }
            .into(),
            Self::Paid => enums::Reaction::Paid,
        }
    }
}

/// How many have reacted to a message one way.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReactionCount {
    pub reaction: Reaction,
    pub count: i32,
    /// This account reacted so, as its `n`th reaction (from 0).
    pub chosen_order: Option<i32>,
}

impl ReactionCount {
    /// `None` for a kind of reaction that this library doesn't know.
    pub fn from_raw(count: &enums::ReactionCount) -> Option<Self> {
        let enums::ReactionCount::ReactionCount(count) = count;
        Some(Self {
            reaction: Reaction::from_raw(&count.reaction)?,
            count: count.count,
            chosen_order: count.chosen_order,
        })
    }

    pub fn list(reactions: &enums::MessageReactions) -> Vec<Self> {
        let enums::MessageReactions::MessageReactions(reactions) = reactions;
        reactions.results.iter().filter_map(Self::from_raw).collect()
    }
}

impl Message {
    /// The poll that the message carries.
    pub fn poll(&self) -> Option<&types::Poll> {
        match self.media()? {
            enums::MessageMedia::Poll(media) => {
                let enums::Poll::Poll(poll) = &media.poll;
                Some(poll)
            }
            _ => None,
        }
    }

    /// The votes of the poll that the message carries, as they stood when
    /// it was fetched.
    pub fn poll_results(&self) -> Option<PollResults> {
        match self.media()? {
            enums::MessageMedia::Poll(media) => Some(PollResults::from_raw(&media.results)),
            _ => None,
        }
    }

    /// The reactions to the message.
    pub fn reactions(&self) -> Vec<ReactionCount> {
        match &self.raw {
            enums::Message::Message(m) => m.reactions.as_ref().map(ReactionCount::list).unwrap_or_default(),
            _ => Vec::new(),
        }
    }
}

/// The text of a poll's answers, in order.
pub(crate) fn answer_options(poll: &types::Poll) -> Vec<Vec<u8>> {
    poll.answers
        .iter()
        .map(|answer| match answer {
            enums::PollAnswer::PollAnswer(answer) => answer.option.clone(),
            // Only in polls being sent.
            enums::PollAnswer::InputPollAnswer(_) => Vec::new(),
        })
        .collect()
}

/// The results in an answer's `updateMessagePoll`.
fn poll_update(updates: &enums::Updates) -> Option<PollResults> {
    updates_of(updates).into_iter().find_map(|update| match update {
        enums::Update::MessagePoll(update) => Some(PollResults::from_raw(&update.results)),
        _ => None,
    })
}

impl Client {
    /// Votes in the poll that a message carries, for the answers at these
    /// indexes. No answers takes the vote back. Returns the votes as they
    /// now stand.
    pub async fn vote(&self, message: &Message, answers: &[usize]) -> Result<PollResults, Error> {
        let chat = message.chat().ok_or(Error::Unexpected("the message has no chat"))?;
        let poll = message.poll().ok_or(Error::Unexpected("the message carries no poll"))?;
        let options = answer_options(poll);
        let options = answers
            .iter()
            .map(|index| options.get(*index).cloned())
            .collect::<Option<Vec<_>>>()
            .ok_or(Error::Unexpected("the poll has no answer at that index"))?;
        let request = functions::messages::SendVote {
            peer: self.input_peer(chat).await?,
            msg_id: message.id(),
            options,
        };
        let updates = self.invoke(&request).await?;
        poll_update(&updates).ok_or(Error::Unexpected("the poll is not in the answer"))
    }

    /// How a poll's votes stand now.
    pub async fn poll_results(&self, chat: PeerId, message_id: i32) -> Result<PollResults, Error> {
        let request = functions::messages::GetPollResults {
            peer: self.input_peer(chat).await?,
            msg_id: message_id,
            poll_hash: 0,
        };
        let updates = self.invoke(&request).await?;
        poll_update(&updates).ok_or(Error::Unexpected("the poll is not in the answer"))
    }

    /// Closes a poll that this account sent, so nobody can vote any more.
    pub async fn close_poll(&self, message: &Message) -> Result<Message, Error> {
        let chat = message.chat().ok_or(Error::Unexpected("the message has no chat"))?;
        let mut poll = message
            .poll()
            .ok_or(Error::Unexpected("the message carries no poll"))?
            .clone();
        poll.closed = true;
        let media = types::InputMediaPoll {
            poll: poll.into(),
            correct_answers: None,
            attached_media: None,
            solution: None,
            solution_entities: None,
            solution_media: None,
        };
        let edit = InputMessage {
            text: message.text().to_owned(),
            entities: message.entities().to_vec(),
            ..InputMessage::default()
        }
        .media(media);
        self.edit_message(chat, message.id(), edit).await
    }

    /// Adds an answer to a poll that takes new ones
    /// ([`NewPoll::open_answers`]).
    pub async fn add_poll_answer(&self, chat: PeerId, message_id: i32, answer: &str) -> Result<(), Error> {
        let request = functions::messages::AddPollAnswer {
            peer: self.input_peer(chat).await?,
            msg_id: message_id,
            answer: types::InputPollAnswer {
                text: plain(answer.to_owned()),
                media: None,
            }
            .into(),
        };
        self.invoke(&request).await.map(drop)
    }

    /// Takes an answer out of a poll, by its option bytes, as the poll's
    /// answers name them.
    pub async fn delete_poll_answer(&self, chat: PeerId, message_id: i32, option: &[u8]) -> Result<(), Error> {
        let request = functions::messages::DeletePollAnswer {
            peer: self.input_peer(chat).await?,
            msg_id: message_id,
            option: option.to_vec(),
        };
        self.invoke(&request).await.map(drop)
    }

    /// Sets this account's reactions to a message, in place of those it
    /// had; none takes them away. `big` plays the larger animation.
    ///
    /// ```no_run
    /// # async fn example(client: tg_client::Client, chat: tg_client::PeerId) -> Result<(), tg_client::Error> {
    /// client.react(chat, 42, &["👍".into()], false).await?;
    /// # Ok(())
    /// # }
    /// ```
    pub async fn react(&self, chat: PeerId, message_id: i32, reactions: &[Reaction], big: bool) -> Result<(), Error> {
        let request = functions::messages::SendReaction {
            big,
            add_to_recent: true,
            peer: self.input_peer(chat).await?,
            msg_id: message_id,
            reaction: Some(reactions.iter().map(Reaction::to_raw).collect()),
        };
        self.invoke(&request).await?;
        Ok(())
    }

    /// The reactions to messages as they stand now, by message id.
    pub async fn message_reactions(&self, chat: PeerId, ids: &[i32]) -> Result<Vec<(i32, Vec<ReactionCount>)>, Error> {
        let request = functions::messages::GetMessagesReactions {
            peer: self.input_peer(chat).await?,
            id: ids.to_vec(),
        };
        let updates = self.invoke(&request).await?;
        Ok(updates_of(&updates)
            .into_iter()
            .filter_map(|update| match update {
                enums::Update::MessageReactions(update) => {
                    Some((update.msg_id, ReactionCount::list(&update.reactions)))
                }
                _ => None,
            })
            .collect())
    }

    /// Which reactions members of a group or channel may use: these, or
    /// none when empty. See [`allow_all_reactions`](Self::allow_all_reactions).
    pub async fn set_chat_reactions(&self, chat: PeerId, reactions: &[Reaction]) -> Result<(), Error> {
        let available = if reactions.is_empty() {
            enums::ChatReactions::None
        } else {
            types::ChatReactionsSome {
                reactions: reactions.iter().map(Reaction::to_raw).collect(),
            }
            .into()
        };
        self.set_available_reactions(chat, available).await
    }

    /// Lets members of a group or channel use every reaction, and custom
    /// emoji too with `custom`.
    pub async fn allow_all_reactions(&self, chat: PeerId, custom: bool) -> Result<(), Error> {
        let available = types::ChatReactionsAll { allow_custom: custom }.into();
        self.set_available_reactions(chat, available).await
    }

    async fn set_available_reactions(&self, chat: PeerId, available: enums::ChatReactions) -> Result<(), Error> {
        let request = functions::messages::SetChatAvailableReactions {
            peer: self.input_peer(chat).await?,
            available_reactions: available,
            reactions_limit: None,
            paid_enabled: None,
        };
        match self.invoke(&request).await {
            Ok(_) => Ok(()),
            Err(Error::Rpc(error)) if error.is("CHAT_NOT_MODIFIED") => Ok(()),
            Err(error) => Err(error),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_quiz_names_its_right_answer_and_solution() {
        let enums::InputMedia::Poll(media) = NewPoll::new("2 + 2?", ["3", "4"])
            .quiz(1)
            .solution("**4**")
            .into_media()
        else {
            panic!("not a poll")
        };
        let enums::Poll::Poll(poll) = &media.poll;
        assert!(poll.quiz && !poll.multiple_choice);
        assert_eq!(poll.answers.len(), 2);
        assert_eq!(media.correct_answers, Some(vec![1]));
        assert_eq!(media.solution.as_deref(), Some("4"));
        assert_eq!(media.solution_entities.map(|entities| entities.len()), Some(1));
    }

    #[test]
    fn reactions_read_back() {
        for reaction in [Reaction::from("👍"), Reaction::CustomEmoji(7), Reaction::Paid] {
            assert_eq!(Reaction::from_raw(&reaction.to_raw()), Some(reaction));
        }
        assert_eq!(Reaction::from_raw(&enums::Reaction::Empty), None);
    }
}
