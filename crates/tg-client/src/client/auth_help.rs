//! The rest of signing in, and Telegram's help and language requests:
//! approving a QR login from this account, web tokens, passkeys and
//! Firebase phone checks, recovery codes, resetting the login email,
//! reporting a code that didn't come, paid sign-ups; the nearest data
//! centre, app updates, deep links, countries, support, promoted chats,
//! user notes for support, colours, and language packs.

use tg_tl::{enums, functions, types};

use super::account::Session;
use super::{Client, LoginToken};
use crate::peers::PeerId;
use crate::Error;

/// Where this client connects from, and which data centre is closest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NearestDc {
    /// The country, as two letters.
    pub country: String,
    pub this_dc: i32,
    pub nearest_dc: i32,
}

/// An update of the app to offer the user.
#[derive(Debug, Clone, PartialEq)]
pub struct AppUpdate {
    pub id: i32,
    pub version: String,
    pub text: String,
    pub entities: Vec<enums::MessageEntity>,
    /// Must be installed to go on.
    pub mandatory: bool,
    pub document: Option<enums::Document>,
    pub url: Option<String>,
}

/// What a `tg://` link that this app doesn't know about says.
#[derive(Debug, Clone, PartialEq)]
pub struct DeepLinkInfo {
    pub message: String,
    pub entities: Vec<enums::MessageEntity>,
    /// The app should be updated to open it.
    pub update_app: bool,
}

/// A country, with its calling codes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Country {
    /// As two letters.
    pub iso2: String,
    pub name: String,
    /// Not offered in lists.
    pub hidden: bool,
    /// Each calling code, with its number prefixes and patterns.
    pub codes: Vec<(String, Vec<String>, Vec<String>)>,
}

/// A note that support wrote about a user.
#[derive(Debug, Clone, PartialEq)]
pub struct UserNote {
    pub message: String,
    pub entities: Vec<enums::MessageEntity>,
    pub author: String,
    pub date: i32,
}

/// A string of a language pack.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LangString {
    Plain {
        key: String,
        value: String,
    },
    /// Forms by number, as the language's plural rules name them.
    Plural {
        key: String,
        zero: Option<String>,
        one: Option<String>,
        two: Option<String>,
        few: Option<String>,
        many: Option<String>,
        other: String,
    },
    /// Taken out of the pack.
    Deleted {
        key: String,
    },
}

impl LangString {
    fn from_raw(raw: enums::LangPackString) -> Self {
        match raw {
            enums::LangPackString::LangPackString(string) => Self::Plain {
                key: string.key,
                value: string.value,
            },
            enums::LangPackString::Pluralized(string) => Self::Plural {
                key: string.key,
                zero: string.zero_value,
                one: string.one_value,
                two: string.two_value,
                few: string.few_value,
                many: string.many_value,
                other: string.other_value,
            },
            enums::LangPackString::Deleted(string) => Self::Deleted { key: string.key },
        }
    }
}

/// A language pack, or what changed in it since a version.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LangPack {
    pub language: String,
    pub from_version: i32,
    pub version: i32,
    pub strings: Vec<LangString>,
}

impl LangPack {
    fn from_raw(enums::LangPackDifference::LangPackDifference(raw): enums::LangPackDifference) -> Self {
        Self {
            language: raw.lang_code,
            from_version: raw.from_version,
            version: raw.version,
            strings: raw.strings.into_iter().map(LangString::from_raw).collect(),
        }
    }
}

/// The sign-in token in a `tg://login?token=…` link, or the token as it is.
pub fn login_token_of(link: &str) -> Option<Vec<u8>> {
    let token = link.rsplit_once("token=").map_or(link, |(_, token)| token);
    let token = token.split('&').next().unwrap_or(token);
    from_base64_url(token)
}

fn from_base64_url(text: &str) -> Option<Vec<u8>> {
    let value = |c: u8| -> Option<u32> {
        Some(match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'-' | b'+' => 62,
            b'_' | b'/' => 63,
            _ => return None,
        } as u32)
    };
    let text = text.trim_end_matches('=').as_bytes();
    if text.len() % 4 == 1 {
        return None;
    }
    let mut out = Vec::with_capacity(text.len() * 3 / 4);
    for chunk in text.chunks(4) {
        let mut n = 0u32;
        for (i, c) in chunk.iter().enumerate() {
            n |= value(*c)? << (18 - 6 * i);
        }
        for i in 0..chunk.len() - 1 {
            out.push((n >> (16 - 8 * i)) as u8);
        }
    }
    Some(out)
}

fn user_of(answer: enums::auth::Authorization) -> Result<enums::User, Error> {
    match answer {
        enums::auth::Authorization::Authorization(authorization) => Ok(authorization.user),
        enums::auth::Authorization::SignUpRequired(_) => Err(Error::Unexpected("the sign-in needs a new account")),
    }
}

impl Client {
    fn api_credentials(&self) -> (i32, String) {
        let config = &self.inner.config;
        (config.api_id, config.api_hash.clone())
    }

    /// Signs in the app that shows a QR code, from this account: the token
    /// is the one in its `tg://login?token=` link (see [`login_token_of`]).
    pub async fn accept_login_token(&self, token: &[u8]) -> Result<Session, Error> {
        let request = functions::auth::AcceptLoginToken { token: token.to_vec() };
        let enums::Authorization::Authorization(session) = self.invoke(&request).await?;
        Ok(Session::from_raw(&session))
    }

    /// Signs in with a token that a Telegram web page made.
    pub async fn import_web_token(&self, token: &str) -> Result<enums::User, Error> {
        let (api_id, api_hash) = self.api_credentials();
        let request = functions::auth::ImportWebTokenAuthorization {
            api_id,
            api_hash,
            web_auth_token: token.to_owned(),
        };
        let user = user_of(self.invoke(&request).await?)?;
        Ok(self.signed_in(user).await)
    }

    /// Refuses a sign-in that a Telegram web page asked for.
    pub async fn cancel_web_token(&self, token: &str) -> Result<(), Error> {
        let request = functions::auth::CancelWebTokenAuthorization {
            web_auth_token: token.to_owned(),
        };
        self.invoke(&request).await.map(drop)
    }

    /// The WebAuthn options to sign in with a passkey, as JSON.
    pub async fn passkey_login_options(&self) -> Result<String, Error> {
        let (api_id, api_hash) = self.api_credentials();
        let request = functions::auth::InitPasskeyLogin { api_id, api_hash };
        let enums::auth::PasskeyLoginOptions::PasskeyLoginOptions(answer) = self.invoke(&request).await?;
        let enums::DataJSON::DataJSON(json) = answer.options;
        Ok(json.data)
    }

    /// Signs in with the passkey that the device signed the options with;
    /// `from` names the data centre and key that asked, when signing in
    /// there was moved here.
    pub async fn finish_passkey_login(
        &self,
        credential: enums::InputPasskeyCredential,
        from: Option<(i32, i64)>,
    ) -> Result<enums::User, Error> {
        let request = functions::auth::FinishPasskeyLogin {
            credential,
            from_dc_id: from.map(|(dc_id, _)| dc_id),
            from_auth_key_id: from.map(|(_, key_id)| key_id),
        };
        let user = user_of(self.invoke(&request).await?)?;
        Ok(self.signed_in(user).await)
    }

    /// Starts checking the phone number through Firebase, giving the
    /// nonce and the payload for the device's digital credential.
    pub async fn init_firebase_login(&self, except_ids: Option<Vec<i64>>) -> Result<(String, String), Error> {
        let (api_id, api_hash) = self.api_credentials();
        let request = functions::auth::InitFirebasePnvLogin {
            except_ids,
            api_id,
            api_hash,
        };
        let enums::auth::FirebasePnvIntent::FirebasePnvIntent(intent) = self.invoke(&request).await?;
        Ok((intent.nonce, intent.digital_credential_payload))
    }

    /// Signs in with the Google token that the Firebase check gave.
    pub async fn finish_firebase_login(&self, google_token: &str) -> Result<enums::User, Error> {
        let request = functions::auth::FinishFirebasePnvLogin {
            google_token: google_token.to_owned(),
        };
        let user = user_of(self.invoke(&request).await?)?;
        Ok(self.signed_in(user).await)
    }

    /// Makes an account after a Firebase check found none.
    pub async fn firebase_sign_up(&self, first_name: &str, last_name: &str, quiet: bool) -> Result<enums::User, Error> {
        let request = functions::auth::FirebasePnvSignUp {
            no_joined_notifications: quiet,
            first_name: first_name.to_owned(),
            last_name: last_name.to_owned(),
        };
        let user = user_of(self.invoke(&request).await?)?;
        Ok(self.signed_in(user).await)
    }

    /// Asks for the login code by SMS after proving the app with Firebase:
    /// a SafetyNet or Play Integrity token, or an iOS push secret.
    pub async fn request_firebase_sms(
        &self,
        token: &LoginToken,
        safety_net: Option<&str>,
        play_integrity: Option<&str>,
        ios_push_secret: Option<&str>,
    ) -> Result<(), Error> {
        let request = functions::auth::RequestFirebaseSms {
            phone_number: token.phone().to_owned(),
            phone_code_hash: token.code_hash().to_owned(),
            safety_net_token: safety_net.map(str::to_owned),
            play_integrity_token: play_integrity.map(str::to_owned),
            ios_push_secret: ios_push_secret.map(str::to_owned),
        };
        self.invoke(&request).await.map(drop)
    }

    /// Whether a code from the recovery email is right, before using it.
    pub async fn check_recovery_code(&self, code: &str) -> Result<bool, Error> {
        let request = functions::auth::CheckRecoveryPassword { code: code.to_owned() };
        match self.invoke(&request).await {
            Ok(right) => Ok(right),
            Err(Error::Rpc(error)) if error.is("PASSWORD_RECOVERY_CODE_INVALID") || error.is("CODE_INVALID") => {
                Ok(false)
            }
            Err(error) => Err(error),
        }
    }

    /// Drops the login email of an account that can't reach it, sending
    /// the code another way.
    pub async fn reset_login_email(&self, token: &LoginToken) -> Result<LoginToken, Error> {
        let request = functions::auth::ResetLoginEmail {
            phone_number: token.phone().to_owned(),
            phone_code_hash: token.code_hash().to_owned(),
        };
        LoginToken::from_sent(token.phone(), self.invoke(&request).await?)
    }

    /// Tells Telegram that an SMS code didn't come, with the network code
    /// of the SIM's carrier.
    pub async fn report_missing_code(&self, token: &LoginToken, mnc: &str) -> Result<(), Error> {
        let request = functions::auth::ReportMissingCode {
            phone_number: token.phone().to_owned(),
            phone_code_hash: token.code_hash().to_owned(),
            mnc: mnc.to_owned(),
        };
        self.invoke(&request).await.map(drop)
    }

    /// Goes on with signing up once the payment form that it asked for was
    /// paid.
    pub async fn check_paid_sign_up(&self, token: &LoginToken, form_id: i64) -> Result<LoginToken, Error> {
        let request = functions::auth::CheckPaidAuth {
            phone_number: token.phone().to_owned(),
            phone_code_hash: token.code_hash().to_owned(),
            form_id,
        };
        LoginToken::from_sent(token.phone(), self.invoke(&request).await?)
    }

    pub async fn nearest_dc(&self) -> Result<NearestDc, Error> {
        let enums::NearestDc::NearestDc(dc) = self.invoke(&functions::help::GetNearestDc {}).await?;
        Ok(NearestDc {
            country: dc.country,
            this_dc: dc.this_dc,
            nearest_dc: dc.nearest_dc,
        })
    }

    /// An update of the app, if there is one; `source` says where the app
    /// was installed from.
    pub async fn app_update(&self, source: &str) -> Result<Option<AppUpdate>, Error> {
        let request = functions::help::GetAppUpdate {
            source: source.to_owned(),
        };
        Ok(match self.invoke(&request).await? {
            enums::help::AppUpdate::AppUpdate(update) => Some(AppUpdate {
                id: update.id,
                version: update.version,
                text: update.text,
                entities: update.entities,
                mandatory: update.can_not_skip,
                document: update.document,
                url: update.url,
            }),
            enums::help::AppUpdate::NoAppUpdate => None,
        })
    }

    /// What to say about a `tg://` link that the app doesn't know, if
    /// Telegram has something to say.
    pub async fn deep_link_info(&self, path: &str) -> Result<Option<DeepLinkInfo>, Error> {
        let request = functions::help::GetDeepLinkInfo {
            path: path.trim_start_matches("tg://").to_owned(),
        };
        Ok(match self.invoke(&request).await? {
            enums::help::DeepLinkInfo::DeepLinkInfo(info) => Some(DeepLinkInfo {
                message: info.message,
                entities: info.entities.unwrap_or_default(),
                update_app: info.update_app,
            }),
            enums::help::DeepLinkInfo::Empty => None,
        })
    }

    /// The countries and their calling codes, with names in a language.
    pub async fn countries(&self, language: &str) -> Result<Vec<Country>, Error> {
        let request = functions::help::GetCountriesList {
            lang_code: language.to_owned(),
            hash: 0,
        };
        Ok(match self.invoke(&request).await? {
            enums::help::CountriesList::CountriesList(list) => list
                .countries
                .into_iter()
                .map(|enums::help::Country::Country(country)| Country {
                    name: country.name.unwrap_or(country.default_name),
                    iso2: country.iso2,
                    hidden: country.hidden,
                    codes: country
                        .country_codes
                        .into_iter()
                        .map(|enums::help::CountryCode::CountryCode(code)| {
                            (
                                code.country_code,
                                code.prefixes.unwrap_or_default(),
                                code.patterns.unwrap_or_default(),
                            )
                        })
                        .collect(),
                })
                .collect(),
            // Only with a hash, which this doesn't send.
            enums::help::CountriesList::NotModified => Vec::new(),
        })
    }

    /// The text to invite friends to Telegram with.
    pub async fn invite_text(&self) -> Result<String, Error> {
        let enums::help::InviteText::InviteText(text) = self.invoke(&functions::help::GetInviteText {}).await?;
        Ok(text.message)
    }

    /// The support account, and its phone number.
    pub async fn support(&self) -> Result<(String, enums::User), Error> {
        let enums::help::Support::Support(support) = self.invoke(&functions::help::GetSupport {}).await?;
        Ok((support.phone_number, support.user))
    }

    /// The name that support shows to users, from a support account.
    pub async fn support_name(&self) -> Result<String, Error> {
        let enums::help::SupportName::SupportName(name) = self.invoke(&functions::help::GetSupportName {}).await?;
        Ok(name.name)
    }

    /// From a support account: the note about a user.
    pub async fn user_note(&self, user: PeerId) -> Result<Option<UserNote>, Error> {
        let request = functions::help::GetUserInfo {
            user_id: self.input_user(user).await?,
        };
        Ok(note_of(self.invoke(&request).await?))
    }

    /// From a support account: writes the note about a user (empty to
    /// delete it).
    pub async fn set_user_note(
        &self,
        user: PeerId,
        message: &str,
        entities: Vec<enums::MessageEntity>,
    ) -> Result<Option<UserNote>, Error> {
        let request = functions::help::EditUserInfo {
            user_id: self.input_user(user).await?,
            message: message.to_owned(),
            entities,
        };
        Ok(note_of(self.invoke(&request).await?))
    }

    /// The proxy's sponsored chat, public service announcements and the
    /// suggestions to show.
    pub async fn promo_data(&self) -> Result<Option<types::help::PromoData>, Error> {
        Ok(match self.invoke(&functions::help::GetPromoData {}).await? {
            enums::help::PromoData::PromoData(data) => Some(data),
            enums::help::PromoData::Empty(_) => None,
        })
    }

    /// Hides the chat that the proxy or a service announcement promotes.
    pub async fn hide_promo(&self, chat: PeerId) -> Result<(), Error> {
        let request = functions::help::HidePromoData {
            peer: self.input_peer(chat).await?,
        };
        self.invoke(&request).await.map(drop)
    }

    /// Stops showing a suggestion, for this account or (with `chat`) for a
    /// chat it runs.
    pub async fn dismiss_suggestion(&self, chat: Option<PeerId>, suggestion: &str) -> Result<(), Error> {
        let peer = match chat {
            Some(chat) => self.input_peer(chat).await?,
            None => enums::InputPeer::Empty,
        };
        let request = functions::help::DismissSuggestion {
            peer,
            suggestion: suggestion.to_owned(),
        };
        self.invoke(&request).await.map(drop)
    }

    /// The `t.me` links opened lately from a site.
    pub async fn recent_me_urls(&self, referer: &str) -> Result<Vec<enums::RecentMeUrl>, Error> {
        let request = functions::help::GetRecentMeUrls {
            referer: referer.to_owned(),
        };
        let enums::help::RecentMeUrls::RecentMeUrls(urls) = self.invoke(&request).await?;
        Ok(urls.urls)
    }

    /// What the Premium screen shows.
    pub async fn premium_promo(&self) -> Result<types::help::PremiumPromo, Error> {
        let enums::help::PremiumPromo::PremiumPromo(promo) = self.invoke(&functions::help::GetPremiumPromo {}).await?;
        Ok(promo)
    }

    /// The colours that names and replies may take (`profile` for those
    /// of profile pages).
    pub async fn peer_colors(&self, profile: bool) -> Result<Vec<enums::help::PeerColorOption>, Error> {
        let answer = if profile {
            self.invoke(&functions::help::GetPeerProfileColors { hash: 0 }).await?
        } else {
            self.invoke(&functions::help::GetPeerColors { hash: 0 }).await?
        };
        Ok(match answer {
            enums::help::PeerColors::PeerColors(colors) => colors.colors,
            enums::help::PeerColors::NotModified => Vec::new(),
        })
    }

    /// The settings of Telegram Passport, as JSON.
    pub async fn passport_config(&self) -> Result<Option<String>, Error> {
        Ok(
            match self.invoke(&functions::help::GetPassportConfig { hash: 0 }).await? {
                enums::help::PassportConfig::PassportConfig(config) => {
                    let enums::DataJSON::DataJSON(json) = config.countries_langs;
                    Some(json.data)
                }
                enums::help::PassportConfig::NotModified => None,
            },
        )
    }

    /// Sends the app's events, such as crashes or what was clicked, to
    /// Telegram.
    pub async fn save_app_log(&self, events: Vec<enums::InputAppEvent>) -> Result<(), Error> {
        self.invoke(&functions::help::SaveAppLog { events }).await.map(drop)
    }

    /// From a bot that uses a webhook: tells Telegram how many updates
    /// wait and what went wrong.
    pub async fn set_bot_updates_status(&self, pending: i32, message: &str) -> Result<(), Error> {
        let request = functions::help::SetBotUpdatesStatus {
            pending_updates_count: pending,
            message: message.to_owned(),
        };
        self.invoke(&request).await.map(drop)
    }

    /// The languages of a pack, such as `"android"` or `"tdesktop"`.
    pub async fn languages(&self, pack: &str) -> Result<Vec<types::LangPackLanguage>, Error> {
        let request = functions::langpack::GetLanguages {
            lang_pack: pack.to_owned(),
        };
        Ok(self
            .invoke(&request)
            .await?
            .into_iter()
            .map(|enums::LangPackLanguage::LangPackLanguage(language)| language)
            .collect())
    }

    pub async fn language(&self, pack: &str, language: &str) -> Result<types::LangPackLanguage, Error> {
        let request = functions::langpack::GetLanguage {
            lang_pack: pack.to_owned(),
            lang_code: language.to_owned(),
        };
        let enums::LangPackLanguage::LangPackLanguage(language) = self.invoke(&request).await?;
        Ok(language)
    }

    /// Every string of a language in a pack.
    pub async fn lang_pack(&self, pack: &str, language: &str) -> Result<LangPack, Error> {
        let request = functions::langpack::GetLangPack {
            lang_pack: pack.to_owned(),
            lang_code: language.to_owned(),
        };
        Ok(LangPack::from_raw(self.invoke(&request).await?))
    }

    /// What changed in a language since a version.
    pub async fn lang_pack_difference(&self, pack: &str, language: &str, from_version: i32) -> Result<LangPack, Error> {
        let request = functions::langpack::GetDifference {
            lang_pack: pack.to_owned(),
            lang_code: language.to_owned(),
            from_version,
        };
        Ok(LangPack::from_raw(self.invoke(&request).await?))
    }

    /// Some strings of a language, by key.
    pub async fn lang_strings(&self, pack: &str, language: &str, keys: &[&str]) -> Result<Vec<LangString>, Error> {
        let request = functions::langpack::GetStrings {
            lang_pack: pack.to_owned(),
            lang_code: language.to_owned(),
            keys: keys.iter().map(|key| (*key).to_owned()).collect(),
        };
        Ok(self
            .invoke(&request)
            .await?
            .into_iter()
            .map(LangString::from_raw)
            .collect())
    }
}

fn note_of(answer: enums::help::UserInfo) -> Option<UserNote> {
    match answer {
        enums::help::UserInfo::UserInfo(info) => Some(UserNote {
            message: info.message,
            entities: info.entities,
            author: info.author,
            date: info.date,
        }),
        enums::help::UserInfo::Empty => None,
    }
}

#[cfg(test)]
mod tests {
    use super::{from_base64_url, login_token_of};

    #[test]
    fn base64_url_decodes() {
        assert_eq!(from_base64_url(""), Some(Vec::new()));
        assert_eq!(from_base64_url("Zg"), Some(b"f".to_vec()));
        assert_eq!(from_base64_url("Zm8"), Some(b"fo".to_vec()));
        assert_eq!(from_base64_url("Zm9v"), Some(b"foo".to_vec()));
        assert_eq!(from_base64_url("Zm9vYg=="), Some(b"foob".to_vec()));
        assert_eq!(from_base64_url("-_8"), Some(vec![0xfb, 0xff]));
        assert_eq!(from_base64_url("Z"), None);
        assert_eq!(from_base64_url("Z!"), None);
    }

    #[test]
    fn token_from_link() {
        assert_eq!(login_token_of("tg://login?token=Zm9v"), Some(b"foo".to_vec()));
        assert_eq!(login_token_of("tg://login?token=Zm9v&x=1"), Some(b"foo".to_vec()));
        assert_eq!(login_token_of("Zm9v"), Some(b"foo".to_vec()));
    }
}
