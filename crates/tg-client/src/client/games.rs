//! For bots: games and their high scores, the menu button beside a
//! chat's text field, the admin rights a bot asks for when it is added,
//! and answers to web apps.

use tg_tl::{enums, functions, types};

use super::{AdminRights, Client, InlineArticle, InputMessage, Message};
use crate::peers::PeerId;
use crate::Error;

/// A place in a game's high scores.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HighScore {
    /// From 1.
    pub position: i32,
    pub user: PeerId,
    pub score: i32,
}

fn high_scores(answer: enums::messages::HighScores) -> Vec<HighScore> {
    let enums::messages::HighScores::HighScores(answer) = answer;
    answer
        .scores
        .iter()
        .map(|enums::HighScore::HighScore(score)| HighScore {
            position: score.pos,
            user: PeerId::User(score.user_id),
            score: score.score,
        })
        .collect()
}

/// What the button beside a private chat's text field does.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum MenuButton {
    /// Whatever the bot's default is.
    #[default]
    Default,
    /// Lists the bot's commands.
    Commands,
    /// Opens a web app.
    WebApp { text: String, url: String },
}

impl MenuButton {
    pub fn from_raw(button: &enums::BotMenuButton) -> Self {
        match button {
            enums::BotMenuButton::Default => Self::Default,
            enums::BotMenuButton::Commands => Self::Commands,
            enums::BotMenuButton::BotMenuButton(button) => Self::WebApp {
                text: button.text.clone(),
                url: button.url.clone(),
            },
        }
    }

    pub fn to_raw(&self) -> enums::BotMenuButton {
        match self {
            Self::Default => enums::BotMenuButton::Default,
            Self::Commands => enums::BotMenuButton::Commands,
            Self::WebApp { text, url } => types::BotMenuButton {
                text: text.clone(),
                url: url.clone(),
            }
            .into(),
        }
    }
}

impl InputMessage {
    /// One of this bot's games, by the short name it was made with in
    /// @BotFather.
    pub fn game(self, short_name: impl Into<String>) -> Self {
        self.media(types::InputMediaGame {
            id: types::InputGameShortName {
                bot_id: enums::InputUser::InputUserSelf,
                short_name: short_name.into(),
            }
            .into(),
        })
    }
}

fn inline_dc(id: &enums::InputBotInlineMessageID) -> i32 {
    match id {
        enums::InputBotInlineMessageID::InputBotInlineMessageID(id) => id.dc_id,
        enums::InputBotInlineMessageID::InputBotInlineMessageID64(id) => id.dc_id,
    }
}

impl Client {
    /// From a bot: sends one of its games.
    pub async fn send_game(&self, chat: PeerId, short_name: &str) -> Result<Message, Error> {
        self.send_message(chat, InputMessage::default().game(short_name)).await
    }

    /// From a bot: sets a player's score in the game in a message. A lower
    /// score than theirs is refused unless `force`. With `edit_message`,
    /// the message shows the new score.
    pub async fn set_game_score(
        &self,
        chat: PeerId,
        message_id: i32,
        user: PeerId,
        score: i32,
        force: bool,
        edit_message: bool,
    ) -> Result<(), Error> {
        let request = functions::messages::SetGameScore {
            edit_message,
            force,
            peer: self.input_peer(chat).await?,
            id: message_id,
            user_id: self.input_user(user).await?,
            score,
        };
        self.invoke(&request).await?;
        Ok(())
    }

    /// From a bot: sets a player's score in a game sent inline, on the data
    /// centre that holds the message.
    pub async fn set_inline_game_score(
        &self,
        id: &enums::InputBotInlineMessageID,
        user: PeerId,
        score: i32,
        force: bool,
        edit_message: bool,
    ) -> Result<(), Error> {
        let request = functions::messages::SetInlineGameScore {
            edit_message,
            force,
            id: id.clone(),
            user_id: self.input_user(user).await?,
            score,
        };
        self.invoke_in_dc(inline_dc(id), &request).await?;
        Ok(())
    }

    /// From a bot: the high scores around a player's in the game in a message.
    pub async fn game_high_scores(&self, chat: PeerId, message_id: i32, user: PeerId) -> Result<Vec<HighScore>, Error> {
        let request = functions::messages::GetGameHighScores {
            peer: self.input_peer(chat).await?,
            id: message_id,
            user_id: self.input_user(user).await?,
        };
        Ok(high_scores(self.invoke(&request).await?))
    }

    /// From a bot: the high scores around a player's in a game sent inline.
    pub async fn inline_game_high_scores(
        &self,
        id: &enums::InputBotInlineMessageID,
        user: PeerId,
    ) -> Result<Vec<HighScore>, Error> {
        let request = functions::messages::GetInlineGameHighScores {
            id: id.clone(),
            user_id: self.input_user(user).await?,
        };
        Ok(high_scores(self.invoke_in_dc(inline_dc(id), &request).await?))
    }

    /// From a bot: sets its menu button in one user's chat, or with `None`,
    /// for everyone who has not got one of their own.
    pub async fn set_menu_button(&self, user: Option<PeerId>, button: &MenuButton) -> Result<(), Error> {
        let user_id = match user {
            Some(user) => self.input_user(user).await?,
            None => enums::InputUser::Empty,
        };
        let request = functions::bots::SetBotMenuButton {
            user_id,
            button: button.to_raw(),
        };
        self.invoke(&request).await?;
        Ok(())
    }

    /// From a bot: its menu button in one user's chat, or with `None`, the default.
    pub async fn menu_button(&self, user: Option<PeerId>) -> Result<MenuButton, Error> {
        let user_id = match user {
            Some(user) => self.input_user(user).await?,
            None => enums::InputUser::Empty,
        };
        let request = functions::bots::GetBotMenuButton { user_id };
        Ok(MenuButton::from_raw(&self.invoke(&request).await?))
    }

    /// From a bot: the admin rights it suggests when added to a channel,
    /// or with `channels: false`, to a group.
    pub async fn set_default_admin_rights(&self, rights: AdminRights, channels: bool) -> Result<(), Error> {
        let admin_rights = rights.to_raw().into();
        if channels {
            self.invoke(&functions::bots::SetBotBroadcastDefaultAdminRights { admin_rights })
                .await?;
        } else {
            self.invoke(&functions::bots::SetBotGroupDefaultAdminRights { admin_rights })
                .await?;
        }
        Ok(())
    }

    /// From a bot: answers a web app opened from an inline button or the
    /// attachment menu by sending a message in the user's name. Returns
    /// the sent message's inline id, when there is one.
    pub async fn answer_web_app_query(
        &self,
        query_id: &str,
        result: InlineArticle,
    ) -> Result<Option<enums::InputBotInlineMessageID>, Error> {
        let entities = self.input_entities(&result.message.entities).await?;
        let request = functions::messages::SendWebViewResultMessage {
            bot_query_id: query_id.to_owned(),
            result: result.into_raw(entities),
        };
        let enums::WebViewMessageSent::WebViewMessageSent(sent) = self.invoke(&request).await?;
        Ok(sent.msg_id)
    }
}
