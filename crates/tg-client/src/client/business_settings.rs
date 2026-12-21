//! A business account's settings: opening hours, location, greeting and
//! away messages, the intro new chats see, quick replies, links that open
//! a chat with a message typed in, and bots that answer for it.

use tg_tl::{enums, functions, types};

use super::messages::{geo_point, messages_of, random_id, sent_messages, updates_of};
use super::stickers::Sticker;
use super::{Client, FullChat, InputMessage, Message};
use crate::peers::PeerId;
use crate::Error;

/// The minutes in a week: [`WorkHours`] counts from Monday at midnight.
pub const MINUTES_PER_WEEK: i32 = 7 * 24 * 60;

/// When a business is open, by the minute in the week from Monday at
/// midnight in its time zone. An interval may run past the week's end,
/// into the next Monday.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WorkHours {
    /// A time zone's id, from [`Client::timezones`].
    pub timezone: String,
    /// Whether it is open as the answer was made. Set by Telegram.
    pub open_now: bool,
    /// From and to, in minutes from Monday at midnight.
    pub open: Vec<(i32, i32)>,
}

impl WorkHours {
    pub fn new(timezone: impl Into<String>) -> Self {
        Self {
            timezone: timezone.into(),
            ..Self::default()
        }
    }

    /// Open from one minute of the week to another.
    pub fn open(mut self, from: i32, to: i32) -> Self {
        self.open.push((from, to));
        self
    }

    /// Open on a day, Monday being 0, from one minute of the day to another.
    pub fn open_on(self, day: i32, from: i32, to: i32) -> Self {
        let start = day * 24 * 60;
        self.open(start + from, start + to)
    }

    /// Whether it is open at a minute of the week.
    pub fn is_open_at(&self, minute: i32) -> bool {
        let minute = minute.rem_euclid(MINUTES_PER_WEEK);
        self.open
            .iter()
            .any(|&(from, to)| (from..to).contains(&minute) || (from..to).contains(&(minute + MINUTES_PER_WEEK)))
    }

    fn from_raw(hours: &enums::BusinessWorkHours) -> Self {
        let enums::BusinessWorkHours::BusinessWorkHours(hours) = hours;
        Self {
            timezone: hours.timezone_id.clone(),
            open_now: hours.open_now,
            open: hours
                .weekly_open
                .iter()
                .map(|open| {
                    let enums::BusinessWeeklyOpen::BusinessWeeklyOpen(open) = open;
                    (open.start_minute, open.end_minute)
                })
                .collect(),
        }
    }

    fn to_raw(&self) -> enums::BusinessWorkHours {
        types::BusinessWorkHours {
            open_now: false,
            timezone_id: self.timezone.clone(),
            weekly_open: self
                .open
                .iter()
                .map(|&(start_minute, end_minute)| {
                    types::BusinessWeeklyOpen {
                        start_minute,
                        end_minute,
                    }
                    .into()
                })
                .collect(),
        }
        .into()
    }
}

/// Where a business is: an address, and a point on the map if it has one.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct BusinessLocation {
    pub address: String,
    /// Latitude and longitude.
    pub point: Option<(f64, f64)>,
}

impl BusinessLocation {
    fn from_raw(location: &enums::BusinessLocation) -> Self {
        let enums::BusinessLocation::BusinessLocation(location) = location;
        Self {
            address: location.address.clone(),
            point: match &location.geo_point {
                Some(enums::GeoPoint::GeoPoint(point)) => Some((point.lat, point.long)),
                _ => None,
            },
        }
    }
}

/// Which chats an automatic message, or a connected bot, is for. By
/// default, none: name the kinds, or the users.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Recipients {
    pub existing_chats: bool,
    pub new_chats: bool,
    pub contacts: bool,
    pub non_contacts: bool,
    /// The users below are left out, rather than taken in.
    pub exclude_selected: bool,
    pub users: Vec<PeerId>,
    /// Users left out even when a kind above takes them in. Only connected
    /// bots have this; messages leave it alone.
    pub excluded: Vec<PeerId>,
}

impl Recipients {
    /// Every private chat.
    pub fn all() -> Self {
        Self {
            existing_chats: true,
            new_chats: true,
            contacts: true,
            non_contacts: true,
            ..Self::default()
        }
    }

    /// Every private chat but these.
    pub fn all_but(users: Vec<PeerId>) -> Self {
        Self {
            exclude_selected: true,
            users,
            ..Self::all()
        }
    }

    /// Only these users.
    pub fn only(users: Vec<PeerId>) -> Self {
        Self {
            users,
            ..Self::default()
        }
    }

    fn from_raw(recipients: &enums::BusinessRecipients) -> Self {
        let enums::BusinessRecipients::BusinessRecipients(recipients) = recipients;
        Self {
            existing_chats: recipients.existing_chats,
            new_chats: recipients.new_chats,
            contacts: recipients.contacts,
            non_contacts: recipients.non_contacts,
            exclude_selected: recipients.exclude_selected,
            users: users_of(&recipients.users),
            excluded: Vec::new(),
        }
    }

    fn from_bot_raw(recipients: &enums::BusinessBotRecipients) -> Self {
        let enums::BusinessBotRecipients::BusinessBotRecipients(recipients) = recipients;
        Self {
            existing_chats: recipients.existing_chats,
            new_chats: recipients.new_chats,
            contacts: recipients.contacts,
            non_contacts: recipients.non_contacts,
            exclude_selected: recipients.exclude_selected,
            users: users_of(&recipients.users),
            excluded: users_of(&recipients.exclude_users),
        }
    }
}

fn users_of(ids: &Option<Vec<i64>>) -> Vec<PeerId> {
    ids.iter().flatten().map(|&id| PeerId::User(id)).collect()
}

/// A message sent by itself to someone who writes first, or comes back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GreetingMessage {
    /// The quick reply that is sent, by id.
    pub shortcut_id: i32,
    pub recipients: Recipients,
    /// Sent again after so many days without messages: 7, 14, 21 or 28.
    pub inactive_days: i32,
}

/// When an away message goes out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AwaySchedule {
    Always,
    /// When the business is closed, by its [`WorkHours`].
    OutsideWorkHours,
    /// Between two times, in seconds since 1970.
    Custom {
        from: i32,
        to: i32,
    },
}

/// A message sent by itself to whoever writes while the business is away.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AwayMessage {
    /// The quick reply that is sent, by id.
    pub shortcut_id: i32,
    pub schedule: AwaySchedule,
    pub recipients: Recipients,
    /// Only while the account is offline.
    pub offline_only: bool,
}

/// What a business shows in a chat that has no messages yet.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct BusinessIntro {
    pub title: String,
    pub description: String,
    pub sticker: Option<Sticker>,
}

/// A business account's settings, as anyone sees them. See
/// [`Client::business_profile`].
#[derive(Debug, Clone, Default, PartialEq)]
pub struct BusinessProfile {
    pub work_hours: Option<WorkHours>,
    pub location: Option<BusinessLocation>,
    /// Only the account itself sees its greeting and away messages.
    pub greeting: Option<GreetingMessage>,
    pub away: Option<AwayMessage>,
    pub intro: Option<BusinessIntro>,
}

/// A time zone that [`WorkHours`] can be in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Timezone {
    pub id: String,
    pub name: String,
    /// Ahead of UTC by this many seconds.
    pub utc_offset: i32,
}

/// Messages saved under a name, to send with `/name` or by themselves.
#[derive(Debug, Clone, PartialEq)]
pub struct QuickReply {
    pub id: i32,
    /// The name, without the slash.
    pub shortcut: String,
    /// How many messages it holds.
    pub count: i32,
    /// The id of its last message.
    pub top_message_id: i32,
    /// That message, if the answer carried it.
    pub top_message: Option<Message>,
}

/// A link that opens a chat with a business, with a message typed in.
#[derive(Debug, Clone, PartialEq)]
pub struct BusinessChatLink {
    /// The whole link, as `https://t.me/m/...`.
    pub link: String,
    pub text: String,
    pub entities: Vec<enums::MessageEntity>,
    /// A name for the account to know it by.
    pub title: Option<String>,
    pub views: i32,
}

impl BusinessChatLink {
    fn from_raw(link: enums::BusinessChatLink) -> Self {
        let enums::BusinessChatLink::BusinessChatLink(link) = link;
        Self {
            link: link.link,
            text: link.message,
            entities: link.entities.unwrap_or_default(),
            title: link.title,
            views: link.views,
        }
    }

    /// The part of the link after `t.me/m/`, which names it in requests.
    pub fn slug(&self) -> &str {
        slug_of(&self.link)
    }
}

/// Where a business chat link leads. See [`Client::resolve_business_chat_link`].
#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedChatLink {
    pub chat: PeerId,
    pub text: String,
    pub entities: Vec<enums::MessageEntity>,
}

/// A bot that answers a business account's chats for it.
#[derive(Debug, Clone, PartialEq)]
pub struct ConnectedBot {
    pub bot: PeerId,
    pub recipients: Recipients,
    pub rights: types::BusinessBotRights,
    /// Where it was connected from, if Telegram says.
    pub device: Option<String>,
    pub date: Option<i32>,
    pub location: Option<String>,
}

impl ConnectedBot {
    fn from_raw(bot: &enums::ConnectedBot) -> Self {
        let enums::ConnectedBot::ConnectedBot(bot) = bot;
        let enums::BusinessBotRights::BusinessBotRights(rights) = &bot.rights;
        Self {
            bot: PeerId::User(bot.bot_id),
            recipients: Recipients::from_bot_raw(&bot.recipients),
            rights: rights.clone(),
            device: bot.device.clone(),
            date: bot.date,
            location: bot.location.clone(),
        }
    }
}

/// `abc` from `https://t.me/m/abc`, `t.me/m/abc` or `abc`.
fn slug_of(link: &str) -> &str {
    link.trim_end_matches('/').rsplit('/').next().unwrap_or(link)
}

fn away_schedule(schedule: &enums::BusinessAwayMessageSchedule) -> AwaySchedule {
    match schedule {
        enums::BusinessAwayMessageSchedule::Always => AwaySchedule::Always,
        enums::BusinessAwayMessageSchedule::OutsideWorkHours => AwaySchedule::OutsideWorkHours,
        enums::BusinessAwayMessageSchedule::Custom(custom) => AwaySchedule::Custom {
            from: custom.start_date,
            to: custom.end_date,
        },
    }
}

impl Client {
    /// The settings a business account shows: its hours, location and
    /// intro, and to the account itself its greeting and away messages.
    pub async fn business_profile(&self, user: PeerId) -> Result<BusinessProfile, Error> {
        let FullChat::User(full) = self.get_chat(user).await?.full else {
            return Ok(BusinessProfile::default());
        };
        Ok(BusinessProfile {
            work_hours: full.business_work_hours.as_ref().map(WorkHours::from_raw),
            location: full.business_location.as_ref().map(BusinessLocation::from_raw),
            greeting: full.business_greeting_message.as_ref().map(|greeting| {
                let enums::BusinessGreetingMessage::BusinessGreetingMessage(greeting) = greeting;
                GreetingMessage {
                    shortcut_id: greeting.shortcut_id,
                    recipients: Recipients::from_raw(&greeting.recipients),
                    inactive_days: greeting.no_activity_days,
                }
            }),
            away: full.business_away_message.as_ref().map(|away| {
                let enums::BusinessAwayMessage::BusinessAwayMessage(away) = away;
                AwayMessage {
                    shortcut_id: away.shortcut_id,
                    schedule: away_schedule(&away.schedule),
                    recipients: Recipients::from_raw(&away.recipients),
                    offline_only: away.offline_only,
                }
            }),
            intro: full.business_intro.as_ref().map(|intro| {
                let enums::BusinessIntro::BusinessIntro(intro) = intro;
                BusinessIntro {
                    title: intro.title.clone(),
                    description: intro.description.clone(),
                    sticker: intro.sticker.as_ref().and_then(Sticker::from_raw),
                }
            }),
        })
    }

    /// Sets this account's opening hours; `None` takes them away.
    pub async fn set_work_hours(&self, hours: Option<&WorkHours>) -> Result<(), Error> {
        let request = functions::account::UpdateBusinessWorkHours {
            business_work_hours: hours.map(WorkHours::to_raw),
        };
        self.invoke(&request).await.map(drop)
    }

    /// Sets where this business is; `None` takes it away.
    pub async fn set_business_location(&self, location: Option<&BusinessLocation>) -> Result<(), Error> {
        let request = functions::account::UpdateBusinessLocation {
            geo_point: location
                .and_then(|location| location.point)
                .map(|(latitude, longitude)| geo_point(latitude, longitude)),
            address: location.map(|location| location.address.clone()),
        };
        self.invoke(&request).await.map(drop)
    }

    async fn input_recipients(&self, recipients: &Recipients) -> Result<enums::InputBusinessRecipients, Error> {
        Ok(types::InputBusinessRecipients {
            existing_chats: recipients.existing_chats,
            new_chats: recipients.new_chats,
            contacts: recipients.contacts,
            non_contacts: recipients.non_contacts,
            exclude_selected: recipients.exclude_selected,
            users: match recipients.users.is_empty() {
                true => None,
                false => Some(self.input_users(&recipients.users).await?),
            },
        }
        .into())
    }

    /// Sets the message sent to someone who writes first; `None` stops it.
    pub async fn set_greeting_message(&self, greeting: Option<&GreetingMessage>) -> Result<(), Error> {
        let message = match greeting {
            Some(greeting) => Some(
                types::InputBusinessGreetingMessage {
                    shortcut_id: greeting.shortcut_id,
                    recipients: self.input_recipients(&greeting.recipients).await?,
                    no_activity_days: greeting.inactive_days,
                }
                .into(),
            ),
            None => None,
        };
        self.invoke(&functions::account::UpdateBusinessGreetingMessage { message })
            .await
            .map(drop)
    }

    /// Sets the message sent while away; `None` stops it.
    pub async fn set_away_message(&self, away: Option<&AwayMessage>) -> Result<(), Error> {
        let message = match away {
            Some(away) => Some(
                types::InputBusinessAwayMessage {
                    offline_only: away.offline_only,
                    shortcut_id: away.shortcut_id,
                    schedule: match away.schedule {
                        AwaySchedule::Always => enums::BusinessAwayMessageSchedule::Always,
                        AwaySchedule::OutsideWorkHours => enums::BusinessAwayMessageSchedule::OutsideWorkHours,
                        AwaySchedule::Custom { from, to } => types::BusinessAwayMessageScheduleCustom {
                            start_date: from,
                            end_date: to,
                        }
                        .into(),
                    },
                    recipients: self.input_recipients(&away.recipients).await?,
                }
                .into(),
            ),
            None => None,
        };
        self.invoke(&functions::account::UpdateBusinessAwayMessage { message })
            .await
            .map(drop)
    }

    /// Sets what a chat with no messages yet shows; `None` takes it away.
    pub async fn set_business_intro(&self, intro: Option<&BusinessIntro>) -> Result<(), Error> {
        let request = functions::account::UpdateBusinessIntro {
            intro: intro.map(|intro| {
                types::InputBusinessIntro {
                    title: intro.title.clone(),
                    description: intro.description.clone(),
                    sticker: intro.sticker.as_ref().map(Sticker::input_document),
                }
                .into()
            }),
        };
        self.invoke(&request).await.map(drop)
    }

    /// The time zones that opening hours can be in.
    pub async fn timezones(&self) -> Result<Vec<Timezone>, Error> {
        let answer = self.invoke(&functions::help::GetTimezonesList { hash: 0 }).await?;
        let enums::help::TimezonesList::TimezonesList(list) = answer else {
            return Ok(Vec::new());
        };
        Ok(list
            .timezones
            .into_iter()
            .map(|timezone| {
                let enums::Timezone::Timezone(timezone) = timezone;
                Timezone {
                    id: timezone.id,
                    name: timezone.name,
                    utc_offset: timezone.utc_offset,
                }
            })
            .collect())
    }

    /// This account's quick replies, in their order.
    pub async fn quick_replies(&self) -> Result<Vec<QuickReply>, Error> {
        let answer = self.invoke(&functions::messages::GetQuickReplies { hash: 0 }).await?;
        let enums::messages::QuickReplies::QuickReplies(answer) = answer else {
            return Ok(Vec::new());
        };
        let messages: Vec<Message> = answer.messages.into_iter().map(Message::from).collect();
        Ok(answer
            .quick_replies
            .into_iter()
            .map(|reply| {
                let enums::QuickReply::QuickReply(reply) = reply;
                QuickReply {
                    id: reply.shortcut_id,
                    shortcut: reply.shortcut,
                    count: reply.count,
                    top_message_id: reply.top_message,
                    top_message: messages
                        .iter()
                        .find(|message| message.id() == reply.top_message)
                        .cloned(),
                }
            })
            .collect())
    }

    /// Whether a quick reply could have this name, or could hold another
    /// message under it.
    pub async fn check_quick_reply_shortcut(&self, shortcut: &str) -> Result<bool, Error> {
        let request = functions::messages::CheckQuickReplyShortcut {
            shortcut: shortcut.into(),
        };
        self.invoke(&request).await
    }

    /// Renames a quick reply.
    pub async fn rename_quick_reply(&self, shortcut_id: i32, shortcut: &str) -> Result<(), Error> {
        let request = functions::messages::EditQuickReplyShortcut {
            shortcut_id,
            shortcut: shortcut.into(),
        };
        self.invoke(&request).await.map(drop)
    }

    /// Deletes a quick reply and its messages.
    pub async fn delete_quick_reply(&self, shortcut_id: i32) -> Result<(), Error> {
        self.invoke(&functions::messages::DeleteQuickReplyShortcut { shortcut_id })
            .await
            .map(drop)
    }

    /// Puts the quick replies in this order, by id.
    pub async fn reorder_quick_replies(&self, order: &[i32]) -> Result<(), Error> {
        let request = functions::messages::ReorderQuickReplies { order: order.to_vec() };
        self.invoke(&request).await.map(drop)
    }

    /// The messages a quick reply holds.
    pub async fn quick_reply_messages(&self, shortcut_id: i32) -> Result<Vec<Message>, Error> {
        let request = functions::messages::GetQuickReplyMessages {
            shortcut_id,
            id: None,
            hash: 0,
        };
        Ok(messages_of(self.invoke(&request).await?))
    }

    /// Saves a message to a quick reply, by name, making it if it is new.
    /// Returns the message as saved.
    ///
    /// ```no_run
    /// # async fn example(client: tg_client::Client) -> Result<(), tg_client::Error> {
    /// client.add_quick_reply_message("hours", "We're open 9 to 5").await?;
    /// # Ok(())
    /// # }
    /// ```
    pub async fn add_quick_reply_message(
        &self,
        shortcut: &str,
        message: impl Into<InputMessage>,
    ) -> Result<Message, Error> {
        let me = self
            .inner
            .state
            .lock()
            .await
            .session
            .user_id
            .ok_or(Error::Unexpected("not signed in"))?;
        self.send_message(PeerId::User(me), message.into().quick_reply(shortcut))
            .await
    }

    /// Changes a message in a quick reply.
    pub async fn edit_quick_reply_message(
        &self,
        shortcut_id: i32,
        message_id: i32,
        message: impl Into<InputMessage>,
    ) -> Result<Message, Error> {
        self.edit_message_in(
            enums::InputPeer::InputPeerSelf,
            Some(shortcut_id),
            message_id,
            message.into(),
        )
        .await
    }

    /// Deletes messages from a quick reply.
    pub async fn delete_quick_reply_messages(&self, shortcut_id: i32, ids: &[i32]) -> Result<(), Error> {
        let request = functions::messages::DeleteQuickReplyMessages {
            shortcut_id,
            id: ids.to_vec(),
        };
        self.invoke(&request).await.map(drop)
    }

    /// Sends a quick reply's messages to a chat: those named, or all of
    /// them when `ids` is empty. Returns the messages sent.
    pub async fn send_quick_reply(&self, chat: PeerId, shortcut_id: i32, ids: &[i32]) -> Result<Vec<Message>, Error> {
        let ids = match ids.is_empty() {
            true => self
                .quick_reply_messages(shortcut_id)
                .await?
                .iter()
                .map(Message::id)
                .rev()
                .collect(),
            false => ids.to_vec(),
        };
        let random_ids: Vec<i64> = ids.iter().map(|_| random_id()).collect();
        let request = functions::messages::SendQuickReplyMessages {
            peer: self.input_peer(chat).await?,
            shortcut_id,
            id: ids,
            random_id: random_ids.clone(),
        };
        let updates = self.invoke(&request).await?;
        Ok(sent_messages(&updates_of(&updates), &random_ids)
            .into_iter()
            .flatten()
            .collect())
    }

    async fn input_chat_link(
        &self,
        message: InputMessage,
        title: Option<&str>,
    ) -> Result<enums::InputBusinessChatLink, Error> {
        let message = self.with_defaults(message);
        Ok(types::InputBusinessChatLink {
            entities: self.input_entities(&message.entities).await?,
            message: message.text,
            title: title.map(str::to_owned),
        }
        .into())
    }

    /// Makes a link that opens a chat with this account, with a message
    /// typed in. `title` is a name for the account to know it by.
    pub async fn create_business_chat_link(
        &self,
        message: impl Into<InputMessage>,
        title: Option<&str>,
    ) -> Result<BusinessChatLink, Error> {
        let link = self.input_chat_link(message.into(), title).await?;
        let answer = self
            .invoke(&functions::account::CreateBusinessChatLink { link })
            .await?;
        Ok(BusinessChatLink::from_raw(answer))
    }

    /// Changes a business chat link's message and title, by the link or the
    /// part after `t.me/m/`.
    pub async fn edit_business_chat_link(
        &self,
        link: &str,
        message: impl Into<InputMessage>,
        title: Option<&str>,
    ) -> Result<BusinessChatLink, Error> {
        let request = functions::account::EditBusinessChatLink {
            slug: slug_of(link).into(),
            link: self.input_chat_link(message.into(), title).await?,
        };
        Ok(BusinessChatLink::from_raw(self.invoke(&request).await?))
    }

    /// Deletes a business chat link, by the link or the part after `t.me/m/`.
    pub async fn delete_business_chat_link(&self, link: &str) -> Result<(), Error> {
        let request = functions::account::DeleteBusinessChatLink {
            slug: slug_of(link).into(),
        };
        self.invoke(&request).await.map(drop)
    }

    /// This account's business chat links.
    pub async fn business_chat_links(&self) -> Result<Vec<BusinessChatLink>, Error> {
        let enums::account::BusinessChatLinks::BusinessChatLinks(answer) =
            self.invoke(&functions::account::GetBusinessChatLinks {}).await?;
        Ok(answer.links.into_iter().map(BusinessChatLink::from_raw).collect())
    }

    /// The chat a business chat link opens, and the message it types in.
    pub async fn resolve_business_chat_link(&self, link: &str) -> Result<ResolvedChatLink, Error> {
        let request = functions::account::ResolveBusinessChatLink {
            slug: slug_of(link).into(),
        };
        let enums::account::ResolvedBusinessChatLinks::ResolvedBusinessChatLinks(answer) =
            self.invoke(&request).await?;
        Ok(ResolvedChatLink {
            chat: PeerId::from_peer(&answer.peer),
            text: answer.message,
            entities: answer.entities.unwrap_or_default(),
        })
    }

    /// The bots that answer this account's chats for it.
    pub async fn connected_bots(&self) -> Result<Vec<ConnectedBot>, Error> {
        let enums::account::ConnectedBots::ConnectedBots(answer) =
            self.invoke(&functions::account::GetConnectedBots {}).await?;
        Ok(answer.connected_bots.iter().map(ConnectedBot::from_raw).collect())
    }

    async fn update_connected_bot(
        &self,
        bot: PeerId,
        recipients: &Recipients,
        rights: Option<types::BusinessBotRights>,
        deleted: bool,
    ) -> Result<(), Error> {
        let input_users = |users: Vec<enums::InputUser>| (!users.is_empty()).then_some(users);
        let request = functions::account::UpdateConnectedBot {
            deleted,
            rights: rights.map(Into::into),
            bot: self.input_user(bot).await?,
            recipients: types::InputBusinessBotRecipients {
                existing_chats: recipients.existing_chats,
                new_chats: recipients.new_chats,
                contacts: recipients.contacts,
                non_contacts: recipients.non_contacts,
                exclude_selected: recipients.exclude_selected,
                users: input_users(self.input_users(&recipients.users).await?),
                exclude_users: input_users(self.input_users(&recipients.excluded).await?),
            }
            .into(),
        };
        self.invoke(&request).await.map(drop)
    }

    /// Lets a bot answer chats for this account, or changes which chats
    /// and what it may do.
    pub async fn connect_bot(
        &self,
        bot: PeerId,
        recipients: &Recipients,
        rights: types::BusinessBotRights,
    ) -> Result<(), Error> {
        self.update_connected_bot(bot, recipients, Some(rights), false).await
    }

    /// Stops a bot from answering chats for this account.
    pub async fn disconnect_bot(&self, bot: PeerId) -> Result<(), Error> {
        self.update_connected_bot(bot, &Recipients::default(), None, true).await
    }

    /// Pauses the connected bot in one chat, or lets it go on.
    pub async fn pause_connected_bot(&self, chat: PeerId, paused: bool) -> Result<(), Error> {
        let request = functions::account::ToggleConnectedBotPaused {
            peer: self.input_peer(chat).await?,
            paused,
        };
        self.invoke(&request).await.map(drop)
    }

    /// Stops the connected bot in one chat for good.
    pub async fn disable_connected_bot(&self, chat: PeerId) -> Result<(), Error> {
        let request = functions::account::DisablePeerConnectedBot {
            peer: self.input_peer(chat).await?,
        };
        self.invoke(&request).await.map(drop)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hours_wrap_into_the_next_week() {
        // Sunday 22:00 to Monday 02:00, then Monday 09:00 to 17:00.
        let hours = WorkHours::new("Europe/Berlin")
            .open_on(6, 22 * 60, 26 * 60)
            .open_on(0, 9 * 60, 17 * 60);
        assert_eq!(hours.open, [(9960, 10_200), (540, 1020)]);
        assert!(hours.is_open_at(9960));
        assert!(!hours.is_open_at(9959));
        assert!(hours.is_open_at(60), "Monday 01:00 is in Sunday's night");
        assert!(!hours.is_open_at(120), "the end is not open");
        assert!(hours.is_open_at(540) && !hours.is_open_at(1020));
        assert!(hours.is_open_at(540 + MINUTES_PER_WEEK));
        assert!(!hours.is_open_at(300));
        assert_eq!(WorkHours::from_raw(&hours.to_raw()), hours);
    }

    #[test]
    fn links_are_named_by_their_slug() {
        for link in ["https://t.me/m/abc", "t.me/m/abc/", "abc"] {
            assert_eq!(slug_of(link), "abc");
        }
    }

    #[test]
    fn recipients_by_kind() {
        let all = Recipients::all();
        assert!(all.existing_chats && all.new_chats && all.contacts && all.non_contacts);
        assert!(!all.exclude_selected && all.users.is_empty());
        let but = Recipients::all_but(vec![PeerId::User(5)]);
        assert!(but.exclude_selected && but.contacts);
        assert_eq!(but.users, [PeerId::User(5)]);
        let only = Recipients::only(vec![PeerId::User(6)]);
        assert!(!only.exclude_selected && !only.contacts && !only.new_chats);
        assert_eq!(only.users, [PeerId::User(6)]);
    }
}
