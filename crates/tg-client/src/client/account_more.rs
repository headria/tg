//! Account settings beyond privacy and profiles: themes, wallpapers,
//! automatic downloads and saving, sensitive content, notification
//! sounds, sites signed in through Telegram, push devices, the in-app
//! browser and the emoji lists that settings screens offer.

use tg_tl::{enums, functions, types};

use super::Client;
use crate::peers::PeerId;
use crate::Error;

/// The unique gift themes this account may set in chats, a page at a time.
#[derive(Debug, Clone, PartialEq)]
pub struct GiftThemes {
    pub themes: Vec<enums::ChatTheme>,
    /// To pass for the next page; `None` after the last one.
    pub next_offset: Option<String>,
}

/// Which of the three presets of automatic downloads to save.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DownloadPreset {
    Low,
    Medium,
    High,
}

/// What a setting for saving media to the gallery is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AutoSaveScope {
    /// Private chats.
    Users,
    /// Groups.
    Chats,
    /// Channels.
    Broadcasts,
    /// One chat, as an exception to its kind.
    Chat(PeerId),
}

/// Whether media marked as sensitive is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SensitiveContent {
    pub enabled: bool,
    /// Whether this account may change it (not on some platforms).
    pub can_change: bool,
}

/// A site that this account signed in to with Telegram.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WebSignIn {
    /// Names it, to sign it out by.
    pub hash: i64,
    pub bot_id: i64,
    pub domain: String,
    pub browser: String,
    pub platform: String,
    pub created: i32,
    pub active: i32,
    pub ip: String,
    pub region: String,
}

/// A device to send push notifications to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PushDevice {
    /// The kind of token, as Telegram numbers them: 1 for APNs, 2 for FCM,
    /// 4 for Simple Push, 10 for Web Push and so on.
    pub token_type: i32,
    pub token: String,
    /// For APNs: whether the sandbox is used.
    pub app_sandbox: bool,
    /// To encrypt the notifications with (for kinds that support it).
    pub secret: Vec<u8>,
    /// Other accounts signed in on the device, which aren't sent the
    /// notifications of this one.
    pub other_user_ids: Vec<i64>,
    /// Don't send notifications while the account is muted.
    pub no_muted: bool,
}

/// How links open from chats.
#[derive(Debug, Clone, PartialEq)]
pub struct BrowserSettings {
    /// Open links in the system browser rather than the in-app one.
    pub open_external: bool,
    pub display_close_button: bool,
    /// Sites that open in the system browser whatever the setting.
    pub external_exceptions: Vec<types::WebDomainException>,
    /// Sites that open in the in-app browser whatever the setting.
    pub in_app_exceptions: Vec<types::WebDomainException>,
}

impl BrowserSettings {
    fn from_raw(answer: enums::account::WebBrowserSettings) -> Self {
        match answer {
            enums::account::WebBrowserSettings::WebBrowserSettings(raw) => Self {
                open_external: raw.open_external_browser,
                display_close_button: raw.display_close_button,
                external_exceptions: raw
                    .external_exceptions
                    .into_iter()
                    .map(|enums::WebDomainException::WebDomainException(x)| x)
                    .collect(),
                in_app_exceptions: raw
                    .inapp_exceptions
                    .into_iter()
                    .map(|enums::WebDomainException::WebDomainException(x)| x)
                    .collect(),
            },
            // Only with a hash, which this doesn't send.
            enums::account::WebBrowserSettings::NotModified => Self {
                open_external: false,
                display_close_button: false,
                external_exceptions: Vec::new(),
                in_app_exceptions: Vec::new(),
            },
        }
    }
}

/// The emoji lists that settings screens offer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EmojiListKind {
    /// For the backgrounds of names and replies.
    Backgrounds,
    /// For group photos made of an emoji.
    GroupPhotos,
    /// For profile photos made of an emoji.
    ProfilePhotos,
    /// That channels can't take as their emoji status.
    ChannelRestrictedStatuses,
}

fn input_theme(theme: &types::Theme) -> enums::InputTheme {
    types::InputTheme {
        id: theme.id,
        access_hash: theme.access_hash,
    }
    .into()
}

fn input_wallpaper(wallpaper: &enums::WallPaper) -> enums::InputWallPaper {
    match wallpaper {
        enums::WallPaper::WallPaper(paper) => types::InputWallPaper {
            id: paper.id,
            access_hash: paper.access_hash,
        }
        .into(),
        enums::WallPaper::NoFile(paper) => types::InputWallPaperNoFile { id: paper.id }.into(),
    }
}

pub(super) fn input_document_of(document: &types::Document) -> enums::InputDocument {
    types::InputDocument {
        id: document.id,
        access_hash: document.access_hash,
        file_reference: document.file_reference.clone(),
    }
    .into()
}

fn themes_of(answer: enums::account::Themes) -> Vec<types::Theme> {
    match answer {
        enums::account::Themes::Themes(answer) => answer
            .themes
            .into_iter()
            .map(|enums::Theme::Theme(theme)| theme)
            .collect(),
        // Only with a hash, which this doesn't send.
        enums::account::Themes::NotModified => Vec::new(),
    }
}

fn theme_of(answer: enums::Theme) -> types::Theme {
    let enums::Theme::Theme(theme) = answer;
    theme
}

fn document_of(answer: enums::Document) -> Result<types::Document, Error> {
    match answer {
        enums::Document::Document(document) => Ok(document),
        enums::Document::Empty(_) => Err(Error::Unexpected("the document came back empty")),
    }
}

impl Client {
    /// The themes this account made or installed, in `format` (the app's
    /// theme format, such as `"tdesktop"` or `"android"`).
    pub async fn themes(&self, format: &str) -> Result<Vec<types::Theme>, Error> {
        let request = functions::account::GetThemes {
            format: format.to_owned(),
            hash: 0,
        };
        Ok(themes_of(self.invoke(&request).await?))
    }

    /// The themes that chats may take.
    pub async fn chat_themes(&self) -> Result<Vec<types::Theme>, Error> {
        Ok(themes_of(
            self.invoke(&functions::account::GetChatThemes { hash: 0 }).await?,
        ))
    }

    /// The unique gifts this account owns that chats may take as themes.
    pub async fn gift_chat_themes(&self, offset: &str, limit: i32) -> Result<GiftThemes, Error> {
        let request = functions::account::GetUniqueGiftChatThemes {
            offset: offset.to_owned(),
            limit,
            hash: 0,
        };
        Ok(match self.invoke(&request).await? {
            enums::account::ChatThemes::ChatThemes(answer) => GiftThemes {
                themes: answer.themes,
                next_offset: answer.next_offset.filter(|offset| !offset.is_empty()),
            },
            enums::account::ChatThemes::NotModified => GiftThemes {
                themes: Vec::new(),
                next_offset: None,
            },
        })
    }

    /// The theme with a link name, as in `t.me/addtheme/<slug>`.
    pub async fn theme_by_slug(&self, format: &str, slug: &str) -> Result<types::Theme, Error> {
        let request = functions::account::GetTheme {
            format: format.to_owned(),
            theme: types::InputThemeSlug { slug: slug.to_owned() }.into(),
        };
        Ok(theme_of(self.invoke(&request).await?))
    }

    /// Makes a theme from an uploaded theme file, settings, or both.
    pub async fn create_theme(
        &self,
        slug: &str,
        title: &str,
        document: Option<&types::Document>,
        settings: Vec<enums::InputThemeSettings>,
    ) -> Result<types::Theme, Error> {
        let request = functions::account::CreateTheme {
            slug: slug.to_owned(),
            title: title.to_owned(),
            document: document.map(input_document_of),
            settings: (!settings.is_empty()).then_some(settings),
        };
        Ok(theme_of(self.invoke(&request).await?))
    }

    /// Changes a theme this account made; `None` keeps a field.
    pub async fn update_theme(
        &self,
        theme: &types::Theme,
        format: &str,
        slug: Option<&str>,
        title: Option<&str>,
        document: Option<&types::Document>,
        settings: Option<Vec<enums::InputThemeSettings>>,
    ) -> Result<types::Theme, Error> {
        let request = functions::account::UpdateTheme {
            format: format.to_owned(),
            theme: input_theme(theme),
            slug: slug.map(str::to_owned),
            title: title.map(str::to_owned),
            document: document.map(input_document_of),
            settings,
        };
        Ok(theme_of(self.invoke(&request).await?))
    }

    /// Keeps a theme in this account's list, or with `unsave`, takes it out.
    pub async fn save_theme(&self, theme: &types::Theme, unsave: bool) -> Result<(), Error> {
        let request = functions::account::SaveTheme {
            theme: input_theme(theme),
            unsave,
        };
        self.invoke(&request).await.map(drop)
    }

    /// Makes a theme, or a base theme, this account's theme for the day or
    /// for the night.
    pub async fn install_theme(
        &self,
        theme: Option<&types::Theme>,
        format: Option<&str>,
        base_theme: Option<enums::BaseTheme>,
        dark: bool,
    ) -> Result<(), Error> {
        let request = functions::account::InstallTheme {
            dark,
            theme: theme.map(input_theme),
            format: format.map(str::to_owned),
            base_theme,
        };
        self.invoke(&request).await.map(drop)
    }

    /// Uploads a theme file, to make a theme of with
    /// [`create_theme`](Self::create_theme).
    pub async fn upload_theme(
        &self,
        file_name: &str,
        data: Vec<u8>,
        mime_type: &str,
        thumb: Option<Vec<u8>>,
    ) -> Result<types::Document, Error> {
        let file = self.upload_bytes(file_name, data).await?;
        let thumb = match thumb {
            Some(thumb) => Some(self.upload_bytes("thumb.jpg", thumb).await?),
            None => None,
        };
        let request = functions::account::UploadTheme {
            file,
            thumb,
            file_name: file_name.to_owned(),
            mime_type: mime_type.to_owned(),
        };
        document_of(self.invoke(&request).await?)
    }

    /// The wallpapers this account installed, then the default ones.
    pub async fn wallpapers(&self) -> Result<Vec<enums::WallPaper>, Error> {
        Ok(
            match self.invoke(&functions::account::GetWallPapers { hash: 0 }).await? {
                enums::account::WallPapers::WallPapers(answer) => answer.wallpapers,
                // Only with a hash, which this doesn't send.
                enums::account::WallPapers::NotModified => Vec::new(),
            },
        )
    }

    /// The wallpaper with a link name, as in `t.me/bg/<slug>`.
    pub async fn wallpaper_by_slug(&self, slug: &str) -> Result<enums::WallPaper, Error> {
        let request = functions::account::GetWallPaper {
            wallpaper: types::InputWallPaperSlug { slug: slug.to_owned() }.into(),
        };
        self.invoke(&request).await
    }

    /// The wallpapers again, as they are now.
    pub async fn refresh_wallpapers(&self, wallpapers: &[enums::WallPaper]) -> Result<Vec<enums::WallPaper>, Error> {
        let request = functions::account::GetMultiWallPapers {
            wallpapers: wallpapers.iter().map(input_wallpaper).collect(),
        };
        self.invoke(&request).await
    }

    /// Adds a wallpaper to this account's list with these settings.
    pub async fn install_wallpaper(
        &self,
        wallpaper: &enums::WallPaper,
        settings: types::WallPaperSettings,
    ) -> Result<(), Error> {
        let request = functions::account::InstallWallPaper {
            wallpaper: input_wallpaper(wallpaper),
            settings: settings.into(),
        };
        self.invoke(&request).await.map(drop)
    }

    /// Keeps a wallpaper with these settings, or with `unsave`, takes it out
    /// of this account's list.
    pub async fn save_wallpaper(
        &self,
        wallpaper: &enums::WallPaper,
        settings: types::WallPaperSettings,
        unsave: bool,
    ) -> Result<(), Error> {
        let request = functions::account::SaveWallPaper {
            wallpaper: input_wallpaper(wallpaper),
            unsave,
            settings: settings.into(),
        };
        self.invoke(&request).await.map(drop)
    }

    /// Takes every wallpaper out of this account's list but the defaults.
    pub async fn reset_wallpapers(&self) -> Result<(), Error> {
        self.invoke(&functions::account::ResetWallPapers {}).await.map(drop)
    }

    /// Uploads an image as a wallpaper, for this account or, with
    /// `for_chat`, to set in one chat.
    pub async fn upload_wallpaper(
        &self,
        data: Vec<u8>,
        mime_type: &str,
        settings: types::WallPaperSettings,
        for_chat: bool,
    ) -> Result<enums::WallPaper, Error> {
        let file = self.upload_bytes("wallpaper.jpg", data).await?;
        let request = functions::account::UploadWallPaper {
            for_chat,
            file,
            mime_type: mime_type.to_owned(),
            settings: settings.into(),
        };
        self.invoke(&request).await
    }

    /// The three presets of automatic downloads: low, medium and high.
    pub async fn auto_download_settings(&self) -> Result<types::account::AutoDownloadSettings, Error> {
        let enums::account::AutoDownloadSettings::AutoDownloadSettings(answer) =
            self.invoke(&functions::account::GetAutoDownloadSettings {}).await?;
        Ok(answer)
    }

    pub async fn save_auto_download_settings(
        &self,
        preset: DownloadPreset,
        settings: types::AutoDownloadSettings,
    ) -> Result<(), Error> {
        let request = functions::account::SaveAutoDownloadSettings {
            low: preset == DownloadPreset::Low,
            high: preset == DownloadPreset::High,
            settings: settings.into(),
        };
        self.invoke(&request).await.map(drop)
    }

    /// What media is saved to the gallery, by kind of chat, and the chats
    /// that are exceptions.
    pub async fn auto_save_settings(&self) -> Result<types::account::AutoSaveSettings, Error> {
        let enums::account::AutoSaveSettings::AutoSaveSettings(answer) =
            self.invoke(&functions::account::GetAutoSaveSettings {}).await?;
        Ok(answer)
    }

    pub async fn save_auto_save_settings(
        &self,
        scope: AutoSaveScope,
        settings: types::AutoSaveSettings,
    ) -> Result<(), Error> {
        let peer = match scope {
            AutoSaveScope::Chat(chat) => Some(self.input_peer(chat).await?),
            _ => None,
        };
        let request = functions::account::SaveAutoSaveSettings {
            users: scope == AutoSaveScope::Users,
            chats: scope == AutoSaveScope::Chats,
            broadcasts: scope == AutoSaveScope::Broadcasts,
            peer,
            settings: settings.into(),
        };
        self.invoke(&request).await.map(drop)
    }

    /// Drops every chat's exception to saving media.
    pub async fn delete_auto_save_exceptions(&self) -> Result<(), Error> {
        self.invoke(&functions::account::DeleteAutoSaveExceptions {})
            .await
            .map(drop)
    }

    pub async fn sensitive_content(&self) -> Result<SensitiveContent, Error> {
        let enums::account::ContentSettings::ContentSettings(answer) =
            self.invoke(&functions::account::GetContentSettings {}).await?;
        Ok(SensitiveContent {
            enabled: answer.sensitive_enabled,
            can_change: answer.sensitive_can_change,
        })
    }

    /// Shows media marked as sensitive, or hides it.
    pub async fn set_sensitive_content(&self, enabled: bool) -> Result<(), Error> {
        let request = functions::account::SetContentSettings {
            sensitive_enabled: enabled,
        };
        self.invoke(&request).await.map(drop)
    }

    /// Whether notifications that a contact joined Telegram are muted.
    pub async fn contact_sign_ups_muted(&self) -> Result<bool, Error> {
        self.invoke(&functions::account::GetContactSignUpNotification {}).await
    }

    pub async fn mute_contact_sign_ups(&self, muted: bool) -> Result<(), Error> {
        let request = functions::account::SetContactSignUpNotification { silent: muted };
        self.invoke(&request).await.map(drop)
    }

    /// Whose reactions to this account's messages and stories notify it,
    /// and with which sound.
    pub async fn reaction_notify_settings(&self) -> Result<types::ReactionsNotifySettings, Error> {
        let enums::ReactionsNotifySettings::ReactionsNotifySettings(answer) =
            self.invoke(&functions::account::GetReactionsNotifySettings {}).await?;
        Ok(answer)
    }

    pub async fn set_reaction_notify_settings(
        &self,
        settings: types::ReactionsNotifySettings,
    ) -> Result<types::ReactionsNotifySettings, Error> {
        let request = functions::account::SetReactionsNotifySettings {
            settings: settings.into(),
        };
        let enums::ReactionsNotifySettings::ReactionsNotifySettings(answer) = self.invoke(&request).await?;
        Ok(answer)
    }

    /// The sounds this account saved for notifications.
    pub async fn saved_ringtones(&self) -> Result<Vec<types::Document>, Error> {
        Ok(
            match self.invoke(&functions::account::GetSavedRingtones { hash: 0 }).await? {
                enums::account::SavedRingtones::SavedRingtones(answer) => answer
                    .ringtones
                    .into_iter()
                    .filter_map(|document| match document {
                        enums::Document::Document(document) => Some(document),
                        enums::Document::Empty(_) => None,
                    })
                    .collect(),
                // Only with a hash, which this doesn't send.
                enums::account::SavedRingtones::NotModified => Vec::new(),
            },
        )
    }

    /// Saves a sound for notifications, or with `unsave`, takes it out. When
    /// the server had to convert it, this gives the converted sound.
    pub async fn save_ringtone(&self, sound: &types::Document, unsave: bool) -> Result<Option<types::Document>, Error> {
        let request = functions::account::SaveRingtone {
            id: input_document_of(sound),
            unsave,
        };
        match self.invoke(&request).await? {
            enums::account::SavedRingtone::SavedRingtone => Ok(None),
            enums::account::SavedRingtone::Converted(answer) => document_of(answer.document).map(Some),
        }
    }

    /// Uploads a sound to save for notifications with
    /// [`save_ringtone`](Self::save_ringtone).
    pub async fn upload_ringtone(
        &self,
        file_name: &str,
        data: Vec<u8>,
        mime_type: &str,
    ) -> Result<types::Document, Error> {
        let file = self.upload_bytes(file_name, data).await?;
        let request = functions::account::UploadRingtone {
            file,
            file_name: file_name.to_owned(),
            mime_type: mime_type.to_owned(),
        };
        document_of(self.invoke(&request).await?)
    }

    /// The sites this account signed in to with Telegram.
    pub async fn web_sign_ins(&self) -> Result<Vec<WebSignIn>, Error> {
        let enums::account::WebAuthorizations::WebAuthorizations(answer) =
            self.invoke(&functions::account::GetWebAuthorizations {}).await?;
        Ok(answer
            .authorizations
            .into_iter()
            .map(|enums::WebAuthorization::WebAuthorization(raw)| WebSignIn {
                hash: raw.hash,
                bot_id: raw.bot_id,
                domain: raw.domain,
                browser: raw.browser,
                platform: raw.platform,
                created: raw.date_created,
                active: raw.date_active,
                ip: raw.ip,
                region: raw.region,
            })
            .collect())
    }

    /// Signs this account out of one site.
    pub async fn sign_out_of_site(&self, hash: i64) -> Result<(), Error> {
        self.invoke(&functions::account::ResetWebAuthorization { hash })
            .await
            .map(drop)
    }

    /// Signs this account out of every site.
    pub async fn sign_out_of_all_sites(&self) -> Result<(), Error> {
        self.invoke(&functions::account::ResetWebAuthorizations {})
            .await
            .map(drop)
    }

    /// Sends this account's push notifications to a device.
    pub async fn register_device(&self, device: PushDevice) -> Result<(), Error> {
        let request = functions::account::RegisterDevice {
            no_muted: device.no_muted,
            token_type: device.token_type,
            token: device.token,
            app_sandbox: device.app_sandbox,
            secret: device.secret,
            other_uids: device.other_user_ids,
        };
        self.invoke(&request).await.map(drop)
    }

    /// Stops sending push notifications to a device.
    pub async fn unregister_device(&self, token_type: i32, token: &str, other_user_ids: &[i64]) -> Result<(), Error> {
        let request = functions::account::UnregisterDevice {
            token_type,
            token: token.to_owned(),
            other_uids: other_user_ids.to_vec(),
        };
        self.invoke(&request).await.map(drop)
    }

    /// Says the app is locked with a passcode for `period` seconds (0 once
    /// unlocked), so that notifications hide what they're about.
    pub async fn set_device_locked(&self, period: i32) -> Result<(), Error> {
        self.invoke(&functions::account::UpdateDeviceLocked { period })
            .await
            .map(drop)
    }

    pub async fn browser_settings(&self) -> Result<BrowserSettings, Error> {
        Ok(BrowserSettings::from_raw(
            self.invoke(&functions::account::GetWebBrowserSettings { hash: 0 })
                .await?,
        ))
    }

    pub async fn set_browser_settings(
        &self,
        open_external: bool,
        display_close_button: bool,
    ) -> Result<BrowserSettings, Error> {
        let request = functions::account::UpdateWebBrowserSettings {
            open_external_browser: open_external,
            display_close_button,
        };
        Ok(BrowserSettings::from_raw(self.invoke(&request).await?))
    }

    /// Makes a site open in the system browser (`Some(true)`) or the in-app
    /// one (`Some(false)`) whatever the setting, or with `None`, drops its
    /// exception.
    pub async fn set_browser_exception(&self, url: &str, open_external: Option<bool>) -> Result<(), Error> {
        let request = functions::account::ToggleWebBrowserSettingsException {
            delete: open_external.is_none(),
            open_external_browser: open_external,
            url: url.to_owned(),
        };
        self.invoke(&request).await.map(drop)
    }

    /// Drops every site's exception to the browser setting.
    pub async fn delete_browser_exceptions(&self) -> Result<BrowserSettings, Error> {
        Ok(BrowserSettings::from_raw(
            self.invoke(&functions::account::DeleteWebBrowserSettingsExceptions {})
                .await?,
        ))
    }

    /// The custom emoji in one of the lists that settings offer.
    pub async fn emoji_list(&self, kind: EmojiListKind) -> Result<Vec<i64>, Error> {
        let answer = match kind {
            EmojiListKind::Backgrounds => {
                self.invoke(&functions::account::GetDefaultBackgroundEmojis { hash: 0 })
                    .await?
            }
            EmojiListKind::GroupPhotos => {
                self.invoke(&functions::account::GetDefaultGroupPhotoEmojis { hash: 0 })
                    .await?
            }
            EmojiListKind::ProfilePhotos => {
                self.invoke(&functions::account::GetDefaultProfilePhotoEmojis { hash: 0 })
                    .await?
            }
            EmojiListKind::ChannelRestrictedStatuses => {
                self.invoke(&functions::account::GetChannelRestrictedStatusEmojis { hash: 0 })
                    .await?
            }
        };
        Ok(match answer {
            enums::EmojiList::EmojiList(list) => list.document_id,
            // Only with a hash, which this doesn't send.
            enums::EmojiList::NotModified => Vec::new(),
        })
    }

    /// The emoji statuses offered to channels.
    pub async fn channel_default_emoji_statuses(&self) -> Result<Vec<enums::EmojiStatus>, Error> {
        Ok(
            match self
                .invoke(&functions::account::GetChannelDefaultEmojiStatuses { hash: 0 })
                .await?
            {
                enums::account::EmojiStatuses::EmojiStatuses(answer) => answer.statuses,
                enums::account::EmojiStatuses::NotModified => Vec::new(),
            },
        )
    }
}
