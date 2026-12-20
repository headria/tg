//! More for and about bots: the media that previews a bot in its profile,
//! extra usernames, letting bots write first, webhook and custom
//! requests, similar and popular bots, bot settings, verifying chats,
//! emoji statuses set by bots, affiliate programs, the attachment menu,
//! signing in to sites through buttons, data from web apps, prepared
//! inline messages and widgets in messages.

use tg_tl::{enums, functions, types};

use super::bots::InlineArticle;
use super::messages::{input_media, random_id, updates_of};
use super::payments::StarsAmount;
use super::{Client, EmojiStatus, WebApp};
use crate::peers::PeerId;
use crate::Error;

/// A photo or video that previews a bot in its profile.
#[derive(Debug, Clone, PartialEq)]
pub struct PreviewMedia {
    pub date: i32,
    pub media: enums::MessageMedia,
}

impl PreviewMedia {
    fn from_raw(enums::BotPreviewMedia::BotPreviewMedia(raw): enums::BotPreviewMedia) -> Self {
        Self {
            date: raw.date,
            media: raw.media,
        }
    }

    fn input(&self) -> Result<enums::InputMedia, Error> {
        input_media(&self.media).ok_or(Error::Unexpected("the preview holds no photo or video"))
    }
}

/// The previews of a bot in one language, and the languages it has any in.
#[derive(Debug, Clone, PartialEq)]
pub struct PreviewInfo {
    pub media: Vec<PreviewMedia>,
    pub languages: Vec<String>,
}

/// Bots with web apps that many people open, a page at a time.
#[derive(Debug, Clone, PartialEq)]
pub struct PopularBots {
    pub bots: Vec<enums::User>,
    /// To pass for the next page; `None` after the last one.
    pub next_offset: Option<String>,
}

/// A bot's settings, as its owner changes them; `None` keeps a setting.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BotSettings {
    /// Answers inline queries.
    pub inline_mode: Option<bool>,
    /// The text in the message box while an inline query is typed.
    pub inline_placeholder: Option<String>,
    /// Asks for the user's location with inline queries.
    pub inline_geo: Option<bool>,
    /// The share of chosen inline results reported back, in percent.
    pub inline_feedback: Option<i32>,
    /// Can't be added to groups.
    pub no_chats: Option<bool>,
    /// Sees every message in groups, not only commands.
    pub chat_history: Option<bool>,
    /// Can be connected to business accounts.
    pub business: Option<bool>,
    /// Can make and manage other bots.
    pub can_manage_bots: Option<bool>,
    /// Can be called in guest chats.
    pub guest_chat: Option<bool>,
    /// Can guard chats against unwanted members.
    pub guard: Option<bool>,
    /// Shows its chat with users as topics.
    pub forum_view: Option<bool>,
    /// Users may make and manage topics in its chat.
    pub forum_can_manage_topics: Option<bool>,
    /// Shows the topics in a side bar.
    pub forum_sidebar: Option<bool>,
    /// Takes messages from other bots.
    pub bot_to_bot: Option<bool>,
    /// How callback queries reach it.
    pub callback_mode: Option<String>,
}

/// The program that pays affiliates a share of what users spend in a bot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AffiliateProgram {
    pub bot_id: i64,
    /// The affiliates' share, in thousandths.
    pub commission_permille: i32,
    /// How long affiliates are paid for each user; `None` for ever.
    pub duration_months: Option<i32>,
    /// When the program ends, once it was ended.
    pub end_date: Option<i32>,
    pub daily_revenue_per_user: Option<StarsAmount>,
}

impl AffiliateProgram {
    pub(super) fn from_raw(enums::StarRefProgram::StarRefProgram(raw): enums::StarRefProgram) -> Self {
        Self {
            bot_id: raw.bot_id,
            commission_permille: raw.commission_permille,
            duration_months: raw.duration_months,
            end_date: raw.end_date,
            daily_revenue_per_user: raw.daily_revenue_per_user.as_ref().map(StarsAmount::from_raw),
        }
    }
}

/// A bot in the attachment menu or the side menu.
#[derive(Debug, Clone, PartialEq)]
pub struct AttachMenuBot {
    pub bot_id: i64,
    pub short_name: String,
    /// Taken out of the menu by this account.
    pub inactive: bool,
    pub has_settings: bool,
    /// Asks to write to this account when added.
    pub request_write_access: bool,
    pub in_attach_menu: bool,
    pub in_side_menu: bool,
    pub raw: types::AttachMenuBot,
}

impl AttachMenuBot {
    fn from_raw(enums::AttachMenuBot::AttachMenuBot(raw): enums::AttachMenuBot) -> Self {
        Self {
            bot_id: raw.bot_id,
            short_name: raw.short_name.clone(),
            inactive: raw.inactive,
            has_settings: raw.has_settings,
            request_write_access: raw.request_write_access,
            in_attach_menu: raw.show_in_attach_menu,
            in_side_menu: raw.show_in_side_menu,
            raw,
        }
    }
}

/// One of a bot's named web apps, with what opening it asks for.
#[derive(Debug, Clone, PartialEq)]
pub struct BotApp {
    pub app: enums::BotApp,
    /// Not opened by this account before, so a notice is shown first.
    pub inactive: bool,
    pub request_write_access: bool,
    pub has_settings: bool,
}

/// What signing in to a site through a button or link starts with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UrlAuthTarget {
    /// A login button in a message.
    Button {
        chat: PeerId,
        message_id: i32,
        button_id: i32,
    },
    /// A link that signs in, as opened in the app.
    Url { url: String, in_app_origin: Option<String> },
}

/// What asking to sign in to a site gave.
#[derive(Debug, Clone, PartialEq)]
pub enum UrlAuth {
    /// The user is to agree, with what the bot asks for.
    Request(Box<types::UrlAuthResultRequest>),
    /// Signed in already: the link to open, with the sign-in in it.
    Accepted { url: Option<String> },
    /// The link is opened as it is.
    Default,
}

impl UrlAuth {
    fn from_raw(raw: enums::UrlAuthResult) -> Self {
        match raw {
            enums::UrlAuthResult::Request(request) => Self::Request(Box::new(request)),
            enums::UrlAuthResult::Accepted(accepted) => Self::Accepted { url: accepted.url },
            enums::UrlAuthResult::Default => Self::Default,
        }
    }
}

/// How a sign-in to a site is agreed to.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct UrlAuthAnswer {
    /// Lets the bot write to this account.
    pub write_allowed: bool,
    pub share_phone_number: bool,
    /// The code that the site shows, when the request asks to match one.
    pub match_code: Option<String>,
    pub ton_connect: Option<enums::InputTonConnectOauthSession>,
}

/// An inline message that a bot prepared for a user to send.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreparedMessage {
    /// To show it to the user with, from the web app.
    pub id: String,
    pub expires: i32,
}

/// An inline message prepared by a bot, as the user is shown it.
#[derive(Debug, Clone, PartialEq)]
pub struct PreparedInline {
    pub query_id: i64,
    pub result: enums::BotInlineResult,
    /// The kinds of chats it may be sent to.
    pub peer_types: Vec<enums::InlineQueryPeerType>,
    pub cache_time: i32,
}

fn json(data: &str) -> enums::DataJSON {
    types::DataJSON { data: data.to_owned() }.into()
}

fn json_of(enums::DataJSON::DataJSON(json): enums::DataJSON) -> String {
    json.data
}

impl Client {
    /// The previews of a bot in every language, as its owner sees them.
    pub async fn bot_preview_media(&self, bot: PeerId) -> Result<Vec<PreviewMedia>, Error> {
        let request = functions::bots::GetPreviewMedias {
            bot: self.input_user(bot).await?,
        };
        Ok(self
            .invoke(&request)
            .await?
            .into_iter()
            .map(PreviewMedia::from_raw)
            .collect())
    }

    /// A bot's previews in one language (empty for those of every
    /// language), and the languages that have their own.
    pub async fn bot_preview_info(&self, bot: PeerId, language: &str) -> Result<PreviewInfo, Error> {
        let request = functions::bots::GetPreviewInfo {
            bot: self.input_user(bot).await?,
            lang_code: language.to_owned(),
        };
        let enums::bots::PreviewInfo::PreviewInfo(info) = self.invoke(&request).await?;
        Ok(PreviewInfo {
            media: info.media.into_iter().map(PreviewMedia::from_raw).collect(),
            languages: info.lang_codes,
        })
    }

    /// Adds an uploaded photo or video to a bot's previews in a language.
    pub async fn add_bot_preview_media(
        &self,
        bot: PeerId,
        language: &str,
        media: enums::InputMedia,
    ) -> Result<PreviewMedia, Error> {
        let request = functions::bots::AddPreviewMedia {
            bot: self.input_user(bot).await?,
            lang_code: language.to_owned(),
            media,
        };
        Ok(PreviewMedia::from_raw(self.invoke(&request).await?))
    }

    /// Puts another photo or video in place of one of a bot's previews.
    pub async fn edit_bot_preview_media(
        &self,
        bot: PeerId,
        language: &str,
        old: &PreviewMedia,
        new: enums::InputMedia,
    ) -> Result<PreviewMedia, Error> {
        let request = functions::bots::EditPreviewMedia {
            bot: self.input_user(bot).await?,
            lang_code: language.to_owned(),
            media: old.input()?,
            new_media: new,
        };
        Ok(PreviewMedia::from_raw(self.invoke(&request).await?))
    }

    pub async fn delete_bot_preview_media(
        &self,
        bot: PeerId,
        language: &str,
        media: &[PreviewMedia],
    ) -> Result<(), Error> {
        let request = functions::bots::DeletePreviewMedia {
            bot: self.input_user(bot).await?,
            lang_code: language.to_owned(),
            media: media.iter().map(PreviewMedia::input).collect::<Result<_, _>>()?,
        };
        self.invoke(&request).await.map(drop)
    }

    /// Puts a bot's previews in a language in this order.
    pub async fn reorder_bot_preview_media(
        &self,
        bot: PeerId,
        language: &str,
        order: &[PreviewMedia],
    ) -> Result<(), Error> {
        let request = functions::bots::ReorderPreviewMedias {
            bot: self.input_user(bot).await?,
            lang_code: language.to_owned(),
            order: order.iter().map(PreviewMedia::input).collect::<Result<_, _>>()?,
        };
        self.invoke(&request).await.map(drop)
    }

    /// Gives a bot this account owns another username, such as one bought
    /// on Fragment.
    pub async fn add_bot_username(&self, bot: PeerId, username: &str) -> Result<(), Error> {
        let request = functions::bots::AddUsername {
            bot: self.input_user(bot).await?,
            username: username.to_owned(),
        };
        self.invoke(&request).await.map(drop)
    }

    pub async fn remove_bot_username(&self, bot: PeerId, username: &str) -> Result<(), Error> {
        let request = functions::bots::RemoveUsername {
            bot: self.input_user(bot).await?,
            username: username.to_owned(),
        };
        self.invoke(&request).await.map(drop)
    }

    /// Whether a bot may write to this account first.
    pub async fn can_bot_message(&self, bot: PeerId) -> Result<bool, Error> {
        let request = functions::bots::CanSendMessage {
            bot: self.input_user(bot).await?,
        };
        self.invoke(&request).await
    }

    /// Lets a bot write to this account first, as a web app asks.
    pub async fn allow_bot_to_message(&self, bot: PeerId) -> Result<(), Error> {
        let request = functions::bots::AllowSendMessage {
            bot: self.input_user(bot).await?,
        };
        self.invoke(&request).await.map(drop)
    }

    /// From a bot: answers a request that came through its webhook.
    pub async fn answer_webhook_query(&self, query_id: i64, data: &str) -> Result<(), Error> {
        let request = functions::bots::AnswerWebhookJSONQuery {
            query_id,
            data: json(data),
        };
        self.invoke(&request).await.map(drop)
    }

    /// From a bot: sends a request by name, with JSON parameters, as the
    /// Bot API does for methods it has no other way to reach.
    pub async fn send_custom_request(&self, method: &str, params: &str) -> Result<String, Error> {
        let request = functions::bots::SendCustomRequest {
            custom_method: method.to_owned(),
            params: json(params),
        };
        Ok(json_of(self.invoke(&request).await?))
    }

    /// Calls a method of a bot's web app on its server, as the app does.
    pub async fn invoke_web_app_method(&self, bot: PeerId, method: &str, params: &str) -> Result<String, Error> {
        let request = functions::bots::InvokeWebViewCustomMethod {
            bot: self.input_user(bot).await?,
            custom_method: method.to_owned(),
            params: json(params),
        };
        Ok(json_of(self.invoke(&request).await?))
    }

    /// Bots like this one.
    pub async fn similar_bots(&self, bot: PeerId) -> Result<Vec<enums::User>, Error> {
        let request = functions::bots::GetBotRecommendations {
            bot: self.input_user(bot).await?,
        };
        Ok(match self.invoke(&request).await? {
            enums::users::Users::Users(answer) => answer.users,
            enums::users::Users::Slice(answer) => answer.users,
        })
    }

    pub async fn popular_app_bots(&self, offset: &str, limit: i32) -> Result<PopularBots, Error> {
        let request = functions::bots::GetPopularAppBots {
            offset: offset.to_owned(),
            limit,
        };
        let enums::bots::PopularAppBots::PopularAppBots(answer) = self.invoke(&request).await?;
        Ok(PopularBots {
            bots: answer.users,
            next_offset: answer.next_offset.filter(|offset| !offset.is_empty()),
        })
    }

    /// From a bot: shows a user a button for its web app to have them press.
    /// Gives the id that the web app asks for it by.
    pub async fn request_web_app_button(&self, user: PeerId, button: enums::KeyboardButton) -> Result<String, Error> {
        let request = functions::bots::RequestWebViewButton {
            user_id: self.input_user(user).await?,
            button,
        };
        let enums::bots::RequestedButton::RequestedButton(answer) = self.invoke(&request).await?;
        Ok(answer.webapp_req_id)
    }

    /// The button that a bot asked its web app to show.
    pub async fn requested_web_app_button(
        &self,
        bot: PeerId,
        request_id: &str,
    ) -> Result<enums::KeyboardButton, Error> {
        let request = functions::bots::GetRequestedWebViewButton {
            bot: self.input_user(bot).await?,
            webapp_req_id: request_id.to_owned(),
        };
        self.invoke(&request).await
    }

    /// Changes the settings of a bot this account owns, or from a bot, its
    /// own (`None`).
    pub async fn set_bot_settings(&self, bot: Option<PeerId>, settings: BotSettings) -> Result<enums::User, Error> {
        let bot = match bot {
            Some(bot) => Some(self.input_user(bot).await?),
            None => None,
        };
        let request = functions::bots::SetBotSettings {
            bot,
            inline_mode: settings.inline_mode,
            inline_placeholder: settings.inline_placeholder,
            inline_geo: settings.inline_geo,
            inline_feedback: settings.inline_feedback,
            nochats: settings.no_chats,
            chat_history: settings.chat_history,
            business: settings.business,
            can_manage_bots: settings.can_manage_bots,
            guestchat: settings.guest_chat,
            guard: settings.guard,
            forum_view: settings.forum_view,
            forum_can_manage_topics: settings.forum_can_manage_topics,
            forum_sidebar: settings.forum_sidebar,
            bot_to_bot_communication_mode: settings.bot_to_bot,
            callback_mode: settings.callback_mode,
        };
        self.invoke(&request).await
    }

    /// From a bot that verifies others, or for one this account owns:
    /// marks a user, group or channel as verified, with a description, or
    /// takes the mark away.
    pub async fn set_custom_verification(
        &self,
        bot: Option<PeerId>,
        chat: PeerId,
        enabled: bool,
        description: Option<&str>,
    ) -> Result<(), Error> {
        let bot = match bot {
            Some(bot) => Some(self.input_user(bot).await?),
            None => None,
        };
        let request = functions::bots::SetCustomVerification {
            enabled,
            bot,
            peer: self.input_peer(chat).await?,
            custom_description: description.map(|text| {
                types::TextWithEntities {
                    text: text.to_owned(),
                    entities: Vec::new(),
                }
                .into()
            }),
        };
        self.invoke(&request).await.map(drop)
    }

    /// Lets a bot set this account's emoji status, or stops it.
    pub async fn allow_bot_emoji_status(&self, bot: PeerId, enabled: bool) -> Result<(), Error> {
        let request = functions::bots::ToggleUserEmojiStatusPermission {
            bot: self.input_user(bot).await?,
            enabled,
        };
        self.invoke(&request).await.map(drop)
    }

    /// From a bot: sets the emoji status of a user who allowed it, or with
    /// `None` removes it.
    pub async fn set_user_emoji_status(&self, user: PeerId, status: Option<&EmojiStatus>) -> Result<(), Error> {
        let request = functions::bots::UpdateUserEmojiStatus {
            user_id: self.input_user(user).await?,
            emoji_status: status.map_or(enums::EmojiStatus::Empty, EmojiStatus::to_raw),
        };
        self.invoke(&request).await.map(drop)
    }

    /// Starts or changes a bot's affiliate program; a commission of 0 ends
    /// it.
    pub async fn set_affiliate_program(
        &self,
        bot: PeerId,
        commission_permille: i32,
        duration_months: Option<i32>,
    ) -> Result<AffiliateProgram, Error> {
        let request = functions::bots::UpdateStarRefProgram {
            bot: self.input_user(bot).await?,
            commission_permille,
            duration_months,
        };
        Ok(AffiliateProgram::from_raw(self.invoke(&request).await?))
    }

    /// Whether a bot's web app may have the app download a file from this
    /// link under this name.
    pub async fn check_download_file(&self, bot: PeerId, file_name: &str, url: &str) -> Result<bool, Error> {
        let request = functions::bots::CheckDownloadFileParams {
            bot: self.input_user(bot).await?,
            file_name: file_name.to_owned(),
            url: url.to_owned(),
        };
        self.invoke(&request).await
    }

    /// The bots in this account's attachment and side menus.
    pub async fn attach_menu_bots(&self) -> Result<Vec<AttachMenuBot>, Error> {
        Ok(
            match self.invoke(&functions::messages::GetAttachMenuBots { hash: 0 }).await? {
                enums::AttachMenuBots::AttachMenuBots(answer) => {
                    answer.bots.into_iter().map(AttachMenuBot::from_raw).collect()
                }
                // Only with a hash, which this doesn't send.
                enums::AttachMenuBots::NotModified => Vec::new(),
            },
        )
    }

    /// One bot of the attachment menu, whether added or not.
    pub async fn attach_menu_bot(&self, bot: PeerId) -> Result<AttachMenuBot, Error> {
        let request = functions::messages::GetAttachMenuBot {
            bot: self.input_user(bot).await?,
        };
        let enums::AttachMenuBotsBot::AttachMenuBotsBot(answer) = self.invoke(&request).await?;
        Ok(AttachMenuBot::from_raw(answer.bot))
    }

    /// Adds a bot to the attachment menu or takes it out; `write_allowed`
    /// lets it write to this account.
    pub async fn set_attach_menu_bot(&self, bot: PeerId, enabled: bool, write_allowed: bool) -> Result<(), Error> {
        let request = functions::messages::ToggleBotInAttachMenu {
            write_allowed,
            bot: self.input_user(bot).await?,
            enabled,
        };
        self.invoke(&request).await.map(drop)
    }

    /// One of a bot's named web apps, as t.me/{bot}/{name} names it.
    pub async fn bot_app(&self, bot: PeerId, short_name: &str) -> Result<BotApp, Error> {
        let request = functions::messages::GetBotApp {
            app: types::InputBotAppShortName {
                bot_id: self.input_user(bot).await?,
                short_name: short_name.to_owned(),
            }
            .into(),
            hash: 0,
        };
        let enums::messages::BotApp::BotApp(answer) = self.invoke(&request).await?;
        Ok(BotApp {
            app: answer.app,
            inactive: answer.inactive,
            request_write_access: answer.request_write_access,
            has_settings: answer.has_settings,
        })
    }

    async fn url_auth_target(
        &self,
        target: &UrlAuthTarget,
    ) -> Result<(Option<enums::InputPeer>, Option<i32>, Option<i32>, Option<String>), Error> {
        Ok(match target {
            UrlAuthTarget::Button {
                chat,
                message_id,
                button_id,
            } => (
                Some(self.input_peer(*chat).await?),
                Some(*message_id),
                Some(*button_id),
                None,
            ),
            UrlAuthTarget::Url { url, .. } => (None, None, None, Some(url.clone())),
        })
    }

    /// Asks to sign in to a site through a login button or link.
    pub async fn request_url_auth(&self, target: &UrlAuthTarget) -> Result<UrlAuth, Error> {
        let (peer, msg_id, button_id, url) = self.url_auth_target(target).await?;
        let request = functions::messages::RequestUrlAuth {
            peer,
            msg_id,
            button_id,
            url,
            in_app_origin: match target {
                UrlAuthTarget::Url { in_app_origin, .. } => in_app_origin.clone(),
                UrlAuthTarget::Button { .. } => None,
            },
        };
        Ok(UrlAuth::from_raw(self.invoke(&request).await?))
    }

    /// Agrees to sign in to the site.
    pub async fn accept_url_auth(&self, target: &UrlAuthTarget, answer: UrlAuthAnswer) -> Result<UrlAuth, Error> {
        let (peer, msg_id, button_id, url) = self.url_auth_target(target).await?;
        let request = functions::messages::AcceptUrlAuth {
            write_allowed: answer.write_allowed,
            share_phone_number: answer.share_phone_number,
            peer,
            msg_id,
            button_id,
            url,
            match_code: answer.match_code,
            tonconnect_session: answer.ton_connect,
        };
        Ok(UrlAuth::from_raw(self.invoke(&request).await?))
    }

    pub async fn decline_url_auth(&self, url: &str) -> Result<(), Error> {
        let request = functions::messages::DeclineUrlAuth { url: url.to_owned() };
        self.invoke(&request).await.map(drop)
    }

    /// Whether the code that the site shows is the one asked for.
    pub async fn check_url_auth_code(&self, url: &str, code: &str) -> Result<bool, Error> {
        let request = functions::messages::CheckUrlAuthMatchCode {
            url: url.to_owned(),
            match_code: code.to_owned(),
        };
        self.invoke(&request).await
    }

    /// Keeps a web app opened in a chat open, as apps do every minute so
    /// that its query doesn't expire.
    pub async fn prolong_web_app(&self, bot: PeerId, chat: PeerId, query_id: i64, silent: bool) -> Result<(), Error> {
        let request = functions::messages::ProlongWebView {
            silent,
            peer: self.input_peer(chat).await?,
            bot: self.input_user(bot).await?,
            query_id,
            reply_to: None,
            send_as: None,
        };
        self.invoke(&request).await.map(drop)
    }

    /// Sends a bot the data from a web app opened by a keyboard button.
    pub async fn send_web_app_data(&self, bot: PeerId, button_text: &str, data: &str) -> Result<(), Error> {
        let request = functions::messages::SendWebViewData {
            bot: self.input_user(bot).await?,
            random_id: random_id(),
            button_text: button_text.to_owned(),
            data: data.to_owned(),
        };
        self.invoke(&request).await.map(drop)
    }

    /// Shares chats with a bot through a button that asked for them, in a
    /// message or (with `web_app_request`) shown by its web app.
    pub async fn send_requested_peers(
        &self,
        chat: PeerId,
        message_id: Option<i32>,
        web_app_request: Option<&str>,
        button_id: i32,
        peers: &[PeerId],
    ) -> Result<Vec<enums::Update>, Error> {
        let mut requested = Vec::with_capacity(peers.len());
        for peer in peers {
            requested.push(self.input_peer(*peer).await?);
        }
        let request = functions::messages::SendBotRequestedPeer {
            peer: self.input_peer(chat).await?,
            msg_id: message_id,
            webapp_req_id: web_app_request.map(str::to_owned),
            button_id,
            requested_peers: requested,
        };
        Ok(updates_of(&self.invoke(&request).await?))
    }

    /// The web app of the bot that handles a request to join a chat.
    pub async fn chat_join_web_app(&self, query_id: i64, theme_params: Option<&str>) -> Result<WebApp, Error> {
        let request = functions::messages::RequestChatJoinWebView {
            query_id,
            theme_params: theme_params.map(json),
            platform: "android".to_owned(),
        };
        Ok(WebApp::from_raw(self.invoke(&request).await?))
    }

    /// From a bot: prepares a message for a user to send from its web app,
    /// to chats of these kinds (any, if empty).
    pub async fn save_prepared_inline_message(
        &self,
        user: PeerId,
        result: InlineArticle,
        peer_types: &[enums::InlineQueryPeerType],
    ) -> Result<PreparedMessage, Error> {
        let entities = self.input_entities(&result.message.entities).await?;
        let request = functions::messages::SavePreparedInlineMessage {
            result: result.into_raw(entities),
            user_id: self.input_user(user).await?,
            peer_types: (!peer_types.is_empty()).then(|| peer_types.to_vec()),
        };
        let enums::messages::BotPreparedInlineMessage::BotPreparedInlineMessage(answer) = self.invoke(&request).await?;
        Ok(PreparedMessage {
            id: answer.id,
            expires: answer.expire_date,
        })
    }

    /// A message that a bot prepared for this account to send.
    pub async fn prepared_inline_message(&self, bot: PeerId, id: &str) -> Result<PreparedInline, Error> {
        let request = functions::messages::GetPreparedInlineMessage {
            bot: self.input_user(bot).await?,
            id: id.to_owned(),
        };
        let enums::messages::PreparedInlineMessage::PreparedInlineMessage(answer) = self.invoke(&request).await?;
        Ok(PreparedInline {
            query_id: answer.query_id,
            result: answer.result,
            peer_types: answer.peer_types,
            cache_time: answer.cache_time,
        })
    }

    /// Invites contacts to start a bot.
    pub async fn invite_users_to_bot(&self, bot: PeerId, users: &[PeerId]) -> Result<(), Error> {
        let request = functions::messages::InviteUsersToBot {
            bot: self.input_user(bot).await?,
            users: self.input_users(users).await?,
        };
        self.invoke(&request).await.map(drop)
    }

    /// Asks the widget in a message for data, as the widget does.
    pub async fn query_message_widget(
        &self,
        chat: PeerId,
        message_id: i32,
        query_type: enums::WidgetQueryType,
        data: &[u8],
    ) -> Result<Option<String>, Error> {
        let request = functions::messages::GetBotWidgetQueryAnswer {
            peer: self.input_peer(chat).await?,
            msg_id: message_id,
            query_type,
            data: data.to_vec(),
        };
        let enums::messages::BotWidgetQueryAnswer::BotWidgetQueryAnswer(answer) = self.invoke(&request).await?;
        Ok(answer.result)
    }

    /// The data that the widget in a message shows to everyone, and how
    /// often, in seconds, to ask for it again.
    pub async fn message_widget_data(&self, chat: PeerId, message_id: i32) -> Result<Option<(String, i32)>, Error> {
        let request = functions::messages::GetWidgetPublicData {
            peer: self.input_peer(chat).await?,
            msg_id: message_id,
            hash: 0,
        };
        Ok(match self.invoke(&request).await? {
            enums::messages::WidgetPublicData::WidgetPublicData(answer) => Some((answer.data, answer.period)),
            // Only with a hash, which this doesn't send.
            enums::messages::WidgetPublicData::NotModified(_) => None,
        })
    }
}
