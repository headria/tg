//! What the less common updates say, as the dispatcher hands them to
//! handlers. See [`Event`](crate::dispatcher::Event).

use tg_tl::{enums, types};

use crate::client::Member;
use crate::peers::PeerId;
use crate::{EphemeralMessage, InviteLink, Message, PollResults, Reaction, ReactionCount, UserStatus};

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
        enums::Update::NewScheduledMessage(update) => {
            if matches!(update.message, enums::Message::Empty(_)) {
                return None;
            }
            Event::ScheduledMessage(Message::from(update.message.clone()))
        }
        enums::Update::NewEphemeralMessage(update) => {
            Event::EphemeralMessage(EphemeralMessage::from_raw(&update.message))
        }
        enums::Update::EditEphemeralMessage(update) => {
            Event::EditedEphemeralMessage(EphemeralMessage::from_raw(&update.message))
        }
        enums::Update::DeleteEphemeralMessages(update) => Event::DeletedEphemeralMessages(DeletedEphemeralMessages {
            chat: PeerId::from_peer(&update.peer),
            ids: update.ids.clone(),
        }),
        enums::Update::EphemeralBotCallbackQuery(update) => Event::EphemeralCallbackQuery(EphemeralCallbackQuery {
            id: update.query_id,
            user: PeerId::User(update.user_id),
            chat: update.peer.as_ref().map(PeerId::from_peer),
            message_id: update.msg_id,
            data: update.data.clone(),
            chat_instance: update.chat_instance,
            message: EphemeralMessage::from_raw(&update.message),
        }),
        enums::Update::BusinessBotCallbackQuery(update) => Event::BusinessCallbackQuery(BusinessCallbackQuery {
            id: update.query_id,
            user: PeerId::User(update.user_id),
            connection_id: update.connection_id.clone(),
            message: Message::from(update.message.clone()),
            reply_to: update.reply_to_message.clone().map(Message::from),
            data: update.data.clone(),
            chat_instance: update.chat_instance,
        }),
        enums::Update::BotGuestChatQuery(update) => Event::GuestQuery(GuestQuery {
            id: update.query_id,
            message: Message::from(update.message.clone()),
            references: update
                .reference_messages
                .iter()
                .flatten()
                .cloned()
                .map(Message::from)
                .collect(),
        }),
        enums::Update::ManagedBot(update) => Event::ManagedBot(ManagedBot {
            owner: PeerId::User(update.user_id),
            bot: PeerId::User(update.bot_id),
        }),
        enums::Update::BotWidgetQuery(update) => Event::WidgetQuery(WidgetQuery {
            id: update.query_id,
            kind: update.query_type.clone(),
            user: PeerId::User(update.user_id),
            source: WidgetSource::Message {
                chat: PeerId::from_peer(&update.peer),
                message_id: update.msg_id,
                chat_instance: update.chat_instance,
                chat_type: update.chat_type.clone(),
            },
            data: update.data.clone(),
            widget_id: update.widget_id,
            wallet_card: update.wallet_card.clone(),
        }),
        enums::Update::InlineBotWidgetQuery(update) => Event::WidgetQuery(WidgetQuery {
            id: update.query_id,
            kind: update.query_type.clone(),
            user: PeerId::User(update.user_id),
            source: WidgetSource::Inline {
                inline_message_id: update.inline_message_id.clone(),
                chat_instance: update.chat_instance,
                chat_type: update.chat_type.clone(),
            },
            data: update.data.clone(),
            widget_id: update.widget_id,
            wallet_card: update.wallet_card.clone(),
        }),
        enums::Update::BotProfileWidgetQuery(update) => Event::WidgetQuery(WidgetQuery {
            id: update.query_id,
            kind: update.query_type.clone(),
            user: PeerId::User(update.user_id),
            source: WidgetSource::Profile,
            data: update.data.clone(),
            widget_id: None,
            wallet_card: update.wallet_card.clone(),
        }),
        enums::Update::BotWidgetCopyQuery(update) => Event::SharedWidgetQuery(WidgetQuery {
            id: update.query_id,
            kind: update.query_type.clone(),
            user: PeerId::User(update.user_id),
            source: WidgetSource::Shared,
            data: update.data.clone(),
            widget_id: Some(update.widget_id),
            wallet_card: update.wallet_card.clone(),
        }),
        enums::Update::UserTyping(update) => stopped(
            PeerId::User(update.user_id),
            PeerId::User(update.user_id),
            update.top_msg_id,
            &update.action,
        )?,
        enums::Update::ChatUserTyping(update) => stopped(
            PeerId::Chat(update.chat_id),
            PeerId::from_peer(&update.from_id),
            None,
            &update.action,
        )?,
        enums::Update::ChannelUserTyping(update) => stopped(
            PeerId::Channel(update.channel_id),
            PeerId::from_peer(&update.from_id),
            update.top_msg_id,
            &update.action,
        )?,
        _ => return None,
    })
}

/// A user stopping the draft that a bot was streaming to them, out of a
/// typing update; other typing is no event.
fn stopped(
    chat: PeerId,
    user: PeerId,
    topic: Option<i32>,
    action: &enums::SendMessageAction,
) -> Option<crate::dispatcher::Event> {
    match action {
        enums::SendMessageAction::SendMessageStopDraftAction(stop) => {
            Some(crate::dispatcher::Event::StoppedGeneration(StoppedGeneration {
                chat,
                user,
                topic,
                random_id: stop.random_id,
            }))
        }
        _ => None,
    }
}

/// Ephemeral messages that were deleted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeletedEphemeralMessages {
    pub chat: PeerId,
    pub ids: Vec<i32>,
}

/// A button pressed under an ephemeral message that the bot sent.
#[derive(Debug, Clone, PartialEq)]
pub struct EphemeralCallbackQuery {
    pub id: i64,
    pub user: PeerId,
    /// None in the bot's own chat with the user.
    pub chat: Option<PeerId>,
    pub message_id: i32,
    pub data: Vec<u8>,
    pub chat_instance: Option<i64>,
    pub message: EphemeralMessage,
}

/// A button pressed under a message in a chat of a business account that
/// the bot manages.
#[derive(Debug, Clone, PartialEq)]
pub struct BusinessCallbackQuery {
    pub id: i64,
    pub user: PeerId,
    pub connection_id: String,
    pub message: Message,
    pub reply_to: Option<Message>,
    pub data: Option<Vec<u8>>,
    pub chat_instance: i64,
}

/// A message to the bot in a chat that it was asked into as a guest, to
/// answer with
/// [`Client::answer_guest_chat_query`](crate::Client::answer_guest_chat_query).
#[derive(Debug, Clone, PartialEq)]
pub struct GuestQuery {
    pub id: i64,
    pub message: Message,
    /// The messages it refers to.
    pub references: Vec<Message>,
}

/// A user made a bot that this bot manages.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ManagedBot {
    pub owner: PeerId,
    pub bot: PeerId,
}

/// Where a widget that a user acted on is.
#[derive(Debug, Clone, PartialEq)]
pub enum WidgetSource {
    /// Under a message the bot sent.
    Message {
        chat: PeerId,
        message_id: i32,
        chat_instance: i64,
        chat_type: String,
    },
    /// Under an inline message.
    Inline {
        inline_message_id: enums::InputBotInlineMessageID,
        chat_instance: i64,
        chat_type: String,
    },
    /// On the bot's profile.
    Profile,
    /// A copy of a widget that a user shared.
    Shared,
}

/// A user acting on one of the bot's widgets: asking for its data, to sign
/// something or reporting a sent transaction.
#[derive(Debug, Clone, PartialEq)]
pub struct WidgetQuery {
    pub id: i64,
    pub kind: enums::WidgetQueryType,
    pub user: PeerId,
    pub source: WidgetSource,
    pub data: Vec<u8>,
    pub widget_id: Option<i64>,
    pub wallet_card: Option<enums::wallet::Card>,
}

/// A user stopped the draft that the bot was streaming to them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StoppedGeneration {
    pub chat: PeerId,
    pub user: PeerId,
    /// The forum topic it was in.
    pub topic: Option<i32>,
    /// The draft's id, as the bot gave it.
    pub random_id: i64,
}
