//! What the less common updates say, as the dispatcher hands them to
//! handlers. See [`Event`](crate::dispatcher::Event).

use tg_tl::{enums, types};

use crate::client::Member;
use crate::peers::PeerId;
use crate::{InviteLink, Message, PollResults, Reaction, ReactionCount, UserStatus};

/// Someone joined, left, was promoted, restricted or banned in a group or
/// channel that the bot is in, or the bot itself was.
#[derive(Debug, Clone, PartialEq)]
pub struct ChatMemberUpdate {
    pub chat: PeerId,
    /// Who made the change: the user themselves when they joined or left.
    pub actor: PeerId,
    pub user: PeerId,
    pub date: i32,
    /// What they were before, if they were in the chat.
    pub old: Option<Member>,
    /// What they are now, if they are in it.
    pub new: Option<Member>,
    /// The link they joined by.
    pub invite: Option<InviteLink>,
    /// They joined by a link to a chat folder.
    pub via_folder_link: bool,
}

impl ChatMemberUpdate {
    pub(crate) fn from_update(update: &enums::Update) -> Option<Self> {
        match update {
            enums::Update::ChannelParticipant(update) => Some(Self {
                chat: PeerId::Channel(update.channel_id),
                actor: PeerId::User(update.actor_id),
                user: PeerId::User(update.user_id),
                date: update.date,
                old: update.prev_participant.as_ref().map(Member::of_channel),
                new: update.new_participant.as_ref().map(Member::of_channel),
                invite: update.invite.as_ref().and_then(InviteLink::from_raw),
                via_folder_link: update.via_chatlist,
            }),
            enums::Update::ChatParticipant(update) => Some(Self {
                chat: PeerId::Chat(update.chat_id),
                actor: PeerId::User(update.actor_id),
                user: PeerId::User(update.user_id),
                date: update.date,
                old: update.prev_participant.as_ref().map(Member::of_group),
                new: update.new_participant.as_ref().map(Member::of_group),
                invite: update.invite.as_ref().and_then(InviteLink::from_raw),
                via_folder_link: false,
            }),
            _ => None,
        }
    }

    fn is_in(member: &Option<Member>) -> bool {
        use crate::client::MemberStatus::*;
        matches!(
            member.as_ref().map(|member| member.status),
            Some(Creator | Admin | Member | Restricted)
        )
    }

    /// They were not in the chat, and now are.
    pub fn joined(&self) -> bool {
        !Self::is_in(&self.old) && Self::is_in(&self.new)
    }

    /// They were in the chat, and now aren't.
    pub fn left(&self) -> bool {
        Self::is_in(&self.old) && !Self::is_in(&self.new)
    }
}

/// A user blocked the bot, or unblocked it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BotStopped {
    pub user: PeerId,
    pub date: i32,
    /// Blocked, rather than unblocked.
    pub stopped: bool,
}

/// A user came online or went offline.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UserStatusUpdate {
    pub user: PeerId,
    pub status: UserStatus,
}

/// Someone changed their reactions to a message, as a bot that is an
/// admin of the chat sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessageReaction {
    pub chat: PeerId,
    pub message_id: i32,
    pub date: i32,
    /// Who reacted: a user, or a channel or group posting as itself.
    pub actor: PeerId,
    pub old: Vec<Reaction>,
    pub new: Vec<Reaction>,
}

/// The reactions to a message changed. Bots get these for anonymous
/// reactions in channels; accounts for messages they look at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessageReactionCount {
    pub chat: PeerId,
    pub message_id: i32,
    /// When, for bots.
    pub date: Option<i32>,
    pub reactions: Vec<ReactionCount>,
}

/// A poll's results changed, or a bot's poll was closed.
#[derive(Debug, Clone, PartialEq)]
pub struct PollUpdate {
    pub poll_id: i64,
    /// Where it was sent, when Telegram says.
    pub chat: Option<PeerId>,
    pub message_id: Option<i32>,
    /// The poll itself, when it changed.
    pub poll: Option<types::Poll>,
    pub results: PollResults,
}

/// Someone voted in a bot's poll that isn't anonymous, or took their
/// vote back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PollAnswer {
    pub poll_id: i64,
    /// A user, or a channel voting as itself.
    pub voter: PeerId,
    /// The answers chosen, by their options; none when the vote was taken back.
    pub options: Vec<Vec<u8>>,
}

/// A business account connected the bot, changed what it may do, or
/// disconnected it.
#[derive(Debug, Clone, PartialEq)]
pub struct BusinessConnection {
    pub id: String,
    pub user: PeerId,
    /// The data centre that requests for this connection go to.
    pub dc_id: i32,
    pub date: i32,
    pub disabled: bool,
    /// What the bot may do in the account's chats.
    pub rights: Option<types::BusinessBotRights>,
}

impl BusinessConnection {
    pub fn from_raw(connection: &enums::BotBusinessConnection) -> Self {
        let enums::BotBusinessConnection::BotBusinessConnection(connection) = connection;
        Self {
            id: connection.connection_id.clone(),
            user: PeerId::User(connection.user_id),
            dc_id: connection.dc_id,
            date: connection.date,
            disabled: connection.disabled,
            rights: connection
                .rights
                .as_ref()
                .map(|enums::BusinessBotRights::BusinessBotRights(rights)| rights.clone()),
        }
    }

    /// The bot may answer messages for the account.
    pub fn can_reply(&self) -> bool {
        self.rights.as_ref().is_some_and(|rights| rights.reply)
    }
}

/// A message in a chat of a business account that the bot manages.
#[derive(Debug, Clone, PartialEq)]
pub struct BusinessMessage {
    /// The connection the bot manages the account by.
    pub connection_id: String,
    pub message: Message,
    pub reply_to: Option<Message>,
}

/// Messages deleted in a chat of a business account that the bot manages.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeletedBusinessMessages {
    pub connection_id: String,
    pub chat: PeerId,
    pub ids: Vec<i32>,
}

/// A boost given to a channel that the bot is an admin of, or one that
/// was taken back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatBoost {
    pub chat: PeerId,
    pub id: String,
    /// Who boosted, unless it came from a giveaway that nobody claimed.
    pub user: Option<PeerId>,
    pub date: i32,
    pub expires: i32,
    /// Came with a gifted Premium subscription.
    pub gift: bool,
    pub giveaway: bool,
    /// Counts as this many boosts.
    pub multiplier: i32,
}

impl ChatBoost {
    pub fn from_raw(chat: PeerId, boost: &enums::Boost) -> Self {
        let enums::Boost::Boost(boost) = boost;
        Self {
            chat,
            id: boost.id.clone(),
            user: boost.user_id.map(PeerId::User),
            date: boost.date,
            expires: boost.expires,
            gift: boost.gift,
            giveaway: boost.giveaway,
            multiplier: boost.multiplier.unwrap_or(1),
        }
    }
}

/// A user paid for media that the bot sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaidMediaPurchase {
    pub user: PeerId,
    /// The payload that the bot sent the media with.
    pub payload: String,
}

/// The event for one of the updates in this module.
pub(crate) fn event_of(update: &enums::Update) -> Option<crate::dispatcher::Event> {
    use crate::dispatcher::Event;
    Some(match update {
        enums::Update::ChannelParticipant(_) | enums::Update::ChatParticipant(_) => {
            Event::ChatMember(ChatMemberUpdate::from_update(update)?)
        }
        enums::Update::BotStopped(update) => Event::BotStopped(BotStopped {
            user: PeerId::User(update.user_id),
            date: update.date,
            stopped: update.stopped,
        }),
        enums::Update::UserStatus(update) => Event::UserStatus(UserStatusUpdate {
            user: PeerId::User(update.user_id),
            status: UserStatus::from_raw(Some(&update.status)),
        }),
        enums::Update::BotMessageReaction(update) => Event::MessageReaction(MessageReaction {
            chat: PeerId::from_peer(&update.peer),
            message_id: update.msg_id,
            date: update.date,
            actor: PeerId::from_peer(&update.actor),
            old: update.old_reactions.iter().filter_map(Reaction::from_raw).collect(),
            new: update.new_reactions.iter().filter_map(Reaction::from_raw).collect(),
        }),
        enums::Update::BotMessageReactions(update) => Event::MessageReactionCount(MessageReactionCount {
            chat: PeerId::from_peer(&update.peer),
            message_id: update.msg_id,
            date: Some(update.date),
            reactions: update.reactions.iter().filter_map(ReactionCount::from_raw).collect(),
        }),
        enums::Update::MessageReactions(update) => Event::MessageReactionCount(MessageReactionCount {
            chat: PeerId::from_peer(&update.peer),
            message_id: update.msg_id,
            date: None,
            reactions: ReactionCount::list(&update.reactions),
        }),
        enums::Update::MessagePoll(update) => Event::Poll(PollUpdate {
            poll_id: update.poll_id,
            chat: update.peer.as_ref().map(PeerId::from_peer),
            message_id: update.msg_id,
            poll: update.poll.as_ref().map(|enums::Poll::Poll(poll)| poll.clone()),
            results: PollResults::from_raw(&update.results),
        }),
        enums::Update::MessagePollVote(update) => Event::PollAnswer(PollAnswer {
            poll_id: update.poll_id,
            voter: PeerId::from_peer(&update.peer),
            options: update.options.clone(),
        }),
        enums::Update::BotBusinessConnect(update) => {
            Event::BusinessConnection(BusinessConnection::from_raw(&update.connection))
        }
        enums::Update::BotNewBusinessMessage(update) => Event::BusinessMessage(BusinessMessage {
            connection_id: update.connection_id.clone(),
            message: Message::from(update.message.clone()),
            reply_to: update.reply_to_message.clone().map(Message::from),
        }),
        enums::Update::BotEditBusinessMessage(update) => Event::EditedBusinessMessage(BusinessMessage {
            connection_id: update.connection_id.clone(),
            message: Message::from(update.message.clone()),
            reply_to: update.reply_to_message.clone().map(Message::from),
        }),
        enums::Update::BotDeleteBusinessMessage(update) => Event::DeletedBusinessMessages(DeletedBusinessMessages {
            connection_id: update.connection_id.clone(),
            chat: PeerId::from_peer(&update.peer),
            ids: update.messages.clone(),
        }),
        enums::Update::BotChatBoost(update) => {
            Event::ChatBoost(ChatBoost::from_raw(PeerId::from_peer(&update.peer), &update.boost))
        }
        enums::Update::BotPurchasedPaidMedia(update) => Event::PaidMediaPurchase(PaidMediaPurchase {
            user: PeerId::User(update.user_id),
            payload: update.payload.clone(),
        }),
        _ => return None,
    })
}
