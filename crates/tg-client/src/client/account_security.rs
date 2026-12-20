//! Keeping an account safe: password resets, deleting the account, login
//! emails, cancelling a deletion by phone, sign-in codes that leaked,
//! reports, session settings, passkeys, SIM binding and Telegram Passport.
//!
//! Passport data is encrypted on the device: these send and fetch the
//! encrypted values as they are, and making or opening them is left to
//! the caller.

use tg_tl::{enums, functions, types};

use super::messages::updates_of;
use super::{Client, LoginToken};
use crate::peers::PeerId;
use crate::Error;

/// What asking to reset a forgotten password led to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PasswordReset {
    /// The password is gone.
    Done,
    /// The reset takes effect at this time, unless declined from a signed
    /// in device with [`Client::decline_password_reset`].
    Pending { until: i32 },
    /// A reset was asked for lately; another may be asked for at this time.
    TooSoon { retry_at: i32 },
}

/// What an email address is being proved for.
#[derive(Debug, Clone)]
pub enum EmailPurpose {
    /// To sign in by, while signing in with this code token.
    LoginSetup(LoginToken),
    /// To sign in by, instead of the one set now.
    LoginChange,
    /// For Telegram Passport.
    Passport,
}

impl EmailPurpose {
    fn to_raw(&self) -> enums::EmailVerifyPurpose {
        match self {
            Self::LoginSetup(token) => types::EmailVerifyPurposeLoginSetup {
                phone_number: token.phone().to_owned(),
                phone_code_hash: token.code_hash().to_owned(),
            }
            .into(),
            Self::LoginChange => enums::EmailVerifyPurpose::LoginChange,
            Self::Passport => enums::EmailVerifyPurpose::Passport,
        }
    }
}

/// How an email address is proved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EmailProof {
    /// The code sent to it.
    Code(String),
    /// A token from signing in with Google.
    Google(String),
    /// A token from signing in with Apple.
    Apple(String),
}

impl EmailProof {
    fn into_raw(self) -> enums::EmailVerification {
        match self {
            Self::Code(code) => types::EmailVerificationCode { code }.into(),
            Self::Google(token) => types::EmailVerificationGoogle { token }.into(),
            Self::Apple(token) => types::EmailVerificationApple { token }.into(),
        }
    }
}

/// Where a code to prove an email address went.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SentEmail {
    /// The address with most of it hidden.
    pub pattern: String,
    pub code_length: i32,
}

/// An email address proved.
#[derive(Debug, Clone)]
pub enum EmailVerified {
    Done {
        email: String,
    },
    /// Proved while signing in: the code for signing in went out again, to
    /// pass to [`Client::sign_in`].
    Login {
        email: String,
        token: LoginToken,
    },
}

/// Why an account or a photo is reported.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReportReason {
    Spam,
    Violence,
    Pornography,
    ChildAbuse,
    Copyright,
    /// Not where its location says.
    GeoIrrelevant,
    Fake,
    IllegalDrugs,
    PersonalDetails,
    /// Anything else, said in the report's message.
    Other,
}

impl ReportReason {
    fn to_raw(self) -> enums::ReportReason {
        match self {
            Self::Spam => enums::ReportReason::InputReportReasonSpam,
            Self::Violence => enums::ReportReason::InputReportReasonViolence,
            Self::Pornography => enums::ReportReason::InputReportReasonPornography,
            Self::ChildAbuse => enums::ReportReason::InputReportReasonChildAbuse,
            Self::Copyright => enums::ReportReason::InputReportReasonCopyright,
            Self::GeoIrrelevant => enums::ReportReason::InputReportReasonGeoIrrelevant,
            Self::Fake => enums::ReportReason::InputReportReasonFake,
            Self::IllegalDrugs => enums::ReportReason::InputReportReasonIllegalDrugs,
            Self::PersonalDetails => enums::ReportReason::InputReportReasonPersonalDetails,
            Self::Other => enums::ReportReason::InputReportReasonOther,
        }
    }
}

/// What a session may do; `None` keeps a setting.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SessionSettings {
    /// Confirms that the session is this account's own, after the server
    /// asked about a new one.
    pub confirmed: bool,
    pub secret_chats_disabled: Option<bool>,
    pub calls_disabled: Option<bool>,
}

/// A passkey that signs this account in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Passkey {
    /// Names it, to delete it by.
    pub id: String,
    pub name: String,
    pub date: i32,
    /// The custom emoji for the app that keeps it.
    pub software_emoji_id: Option<i64>,
    pub last_used: Option<i32>,
}

impl Passkey {
    fn from_raw(enums::Passkey::Passkey(raw): enums::Passkey) -> Self {
        Self {
            id: raw.id,
            name: raw.name,
            date: raw.date,
            software_emoji_id: raw.software_emoji_id,
            last_used: raw.last_usage_date,
        }
    }
}

/// The SIM card to bind this account to, as the device reads it.
pub type SimInfo = enums::InputSimInfo;

/// A Passport form that a service asks this account to fill in.
#[derive(Debug, Clone, PartialEq)]
pub struct PassportForm {
    pub required: Vec<enums::SecureRequiredType>,
    /// The values this account has of those asked for.
    pub values: Vec<types::SecureValue>,
    pub errors: Vec<enums::SecureValueError>,
    pub privacy_policy_url: Option<String>,
}

fn secure_values(values: Vec<enums::SecureValue>) -> Vec<types::SecureValue> {
    values
        .into_iter()
        .map(|enums::SecureValue::SecureValue(value)| value)
        .collect()
}

impl Client {
    /// Asks to reset a forgotten password, which takes a week unless the
    /// account has no recovery email and was not used lately.
    pub async fn reset_password(&self) -> Result<PasswordReset, Error> {
        Ok(match self.invoke(&functions::account::ResetPassword {}).await? {
            enums::account::ResetPasswordResult::ResetPasswordOk => PasswordReset::Done,
            enums::account::ResetPasswordResult::ResetPasswordRequestedWait(wait) => {
                PasswordReset::Pending { until: wait.until_date }
            }
            enums::account::ResetPasswordResult::ResetPasswordFailedWait(wait) => PasswordReset::TooSoon {
                retry_at: wait.retry_date,
            },
        })
    }

    /// Stops a pending reset of the password.
    pub async fn decline_password_reset(&self) -> Result<(), Error> {
        self.invoke(&functions::account::DeclinePasswordReset {})
            .await
            .map(drop)
    }

    /// The recovery email and the Passport secret that the password guards.
    pub async fn password_secrets(&self, password: &str) -> Result<types::account::PasswordSettings, Error> {
        let settings = self.password_settings().await?;
        let request = functions::account::GetPasswordSettings {
            password: self.proof_of(&settings, password).await?,
        };
        let enums::account::PasswordSettings::PasswordSettings(answer) = self.invoke(&request).await?;
        Ok(answer)
    }

    /// Deletes this account, with everything in it. With the password the
    /// deletion is at once; without one, for an account that has one, it
    /// waits a week.
    pub async fn delete_account(&self, reason: &str, password: Option<&str>) -> Result<(), Error> {
        let password = match password {
            Some(password) => {
                let settings = self.password_settings().await?;
                Some(self.proof_of(&settings, password).await?)
            }
            None => None,
        };
        let request = functions::account::DeleteAccount {
            reason: reason.to_owned(),
            password,
        };
        self.invoke(&request).await.map(drop)
    }

    /// Sends a code to prove an email address.
    pub async fn send_email_code(&self, purpose: &EmailPurpose, email: &str) -> Result<SentEmail, Error> {
        let request = functions::account::SendVerifyEmailCode {
            purpose: purpose.to_raw(),
            email: email.to_owned(),
        };
        let enums::account::SentEmailCode::SentEmailCode(sent) = self.invoke(&request).await?;
        Ok(SentEmail {
            pattern: sent.email_pattern,
            code_length: sent.length,
        })
    }

    pub async fn verify_email(&self, purpose: &EmailPurpose, proof: EmailProof) -> Result<EmailVerified, Error> {
        let request = functions::account::VerifyEmail {
            purpose: purpose.to_raw(),
            verification: proof.into_raw(),
        };
        match self.invoke(&request).await? {
            enums::account::EmailVerified::EmailVerified(answer) => Ok(EmailVerified::Done { email: answer.email }),
            enums::account::EmailVerified::Login(answer) => {
                let phone = match purpose {
                    EmailPurpose::LoginSetup(token) => token.phone(),
                    _ => "",
                };
                Ok(EmailVerified::Login {
                    email: answer.email,
                    token: LoginToken::from_sent(phone, answer.sent_code)?,
                })
            }
        }
    }

    /// Sends a code to stop the account from being deleted, with the hash
    /// from the link in the message that said it would be.
    pub async fn send_confirm_phone_code(&self, hash: &str) -> Result<LoginToken, Error> {
        let request = functions::account::SendConfirmPhoneCode {
            hash: hash.to_owned(),
            settings: Self::code_settings(),
        };
        LoginToken::from_sent("", self.invoke(&request).await?)
    }

    /// Stops the account from being deleted with the code that
    /// [`send_confirm_phone_code`](Self::send_confirm_phone_code) sent.
    pub async fn confirm_phone(&self, token: &LoginToken, code: &str) -> Result<(), Error> {
        let request = functions::account::ConfirmPhone {
            phone_code_hash: token.code_hash().to_owned(),
            phone_code: code.to_owned(),
        };
        self.invoke(&request).await.map(drop)
    }

    /// Makes sign-in codes that were shared by mistake unusable.
    pub async fn invalidate_sign_in_codes(&self, codes: &[&str]) -> Result<(), Error> {
        let request = functions::account::InvalidateSignInCodes {
            codes: codes.iter().map(|code| (*code).to_owned()).collect(),
        };
        self.invoke(&request).await.map(drop)
    }

    /// Reports a user, group or channel to Telegram's moderators.
    pub async fn report_chat(&self, chat: PeerId, reason: ReportReason, message: &str) -> Result<(), Error> {
        let request = functions::account::ReportPeer {
            peer: self.input_peer(chat).await?,
            reason: reason.to_raw(),
            message: message.to_owned(),
        };
        self.invoke(&request).await.map(drop)
    }

    /// Reports one of the profile photos of a user, group or channel.
    pub async fn report_profile_photo(
        &self,
        chat: PeerId,
        photo: &types::Photo,
        reason: ReportReason,
        message: &str,
    ) -> Result<(), Error> {
        let request = functions::account::ReportProfilePhoto {
            peer: self.input_peer(chat).await?,
            photo_id: types::InputPhoto {
                id: photo.id,
                access_hash: photo.access_hash,
                file_reference: photo.file_reference.clone(),
            }
            .into(),
            reason: reason.to_raw(),
            message: message.to_owned(),
        };
        self.invoke(&request).await.map(drop)
    }

    /// Changes what one of this account's sessions may do (by the hash
    /// from [`sessions`](Self::sessions)).
    pub async fn set_session_settings(&self, hash: i64, settings: SessionSettings) -> Result<(), Error> {
        let request = functions::account::ChangeAuthorizationSettings {
            confirmed: settings.confirmed,
            hash,
            encrypted_requests_disabled: settings.secret_chats_disabled,
            call_requests_disabled: settings.calls_disabled,
        };
        self.invoke(&request).await.map(drop)
    }

    /// Lets a bot that asked to be connected to this account in.
    pub async fn confirm_bot_connection(&self, bot: PeerId) -> Result<(), Error> {
        let request = functions::account::ConfirmBotConnection {
            bot_id: self.input_user(bot).await?,
        };
        self.invoke(&request).await.map(drop)
    }

    pub async fn passkeys(&self) -> Result<Vec<Passkey>, Error> {
        let enums::account::Passkeys::Passkeys(answer) = self.invoke(&functions::account::GetPasskeys {}).await?;
        Ok(answer.passkeys.into_iter().map(Passkey::from_raw).collect())
    }

    pub async fn delete_passkey(&self, id: &str) -> Result<(), Error> {
        self.invoke(&functions::account::DeletePasskey { id: id.to_owned() })
            .await
            .map(drop)
    }

    /// The WebAuthn options to make a passkey with, as JSON.
    pub async fn passkey_registration_options(&self) -> Result<String, Error> {
        let enums::account::PasskeyRegistrationOptions::PasskeyRegistrationOptions(answer) =
            self.invoke(&functions::account::InitPasskeyRegistration {}).await?;
        let enums::DataJSON::DataJSON(json) = answer.options;
        Ok(json.data)
    }

    /// Adds the passkey that the device made from the registration options.
    pub async fn register_passkey(&self, credential: enums::InputPasskeyCredential) -> Result<Passkey, Error> {
        let request = functions::account::RegisterPasskey { credential };
        Ok(Passkey::from_raw(self.invoke(&request).await?))
    }

    /// Sends a code to bind this account to the SIM card in the device.
    pub async fn request_sim_bind(&self) -> Result<LoginToken, Error> {
        let request = functions::account::RequestSimBind {
            settings: Self::code_settings(),
        };
        LoginToken::from_sent("", self.invoke(&request).await?)
    }

    /// Binds this account to the SIM card with the code that
    /// [`request_sim_bind`](Self::request_sim_bind) sent.
    pub async fn confirm_sim_bind(
        &self,
        token: &LoginToken,
        code: &str,
        sim: Option<SimInfo>,
    ) -> Result<Vec<enums::Update>, Error> {
        let request = functions::account::ConfirmSimBind {
            phone_code_hash: token.code_hash().to_owned(),
            phone_code: code.to_owned(),
            sim,
        };
        Ok(updates_of(&self.invoke(&request).await?))
    }

    /// Asks to bind the SIM card by sending a text from it: the numbers to
    /// send it to and the token to put in it.
    pub async fn request_sim_bind_outbound(&self) -> Result<types::account::SimBindChallenge, Error> {
        let enums::account::SimBindChallenge::SimBindChallenge(answer) =
            self.invoke(&functions::account::RequestSimBindOutbound {}).await?;
        Ok(answer)
    }

    /// Says the text for binding the SIM card was sent.
    pub async fn confirm_sim_bind_outbound(&self, token: &str) -> Result<Vec<enums::Update>, Error> {
        let request = functions::account::ConfirmSimBindOutbound {
            token: token.to_owned(),
        };
        Ok(updates_of(&self.invoke(&request).await?))
    }

    /// Says whether there is a SIM card in the device, and whether it changed.
    pub async fn report_sim_state(
        &self,
        present: bool,
        changed: bool,
        sim: Option<SimInfo>,
    ) -> Result<Vec<enums::Update>, Error> {
        let request = functions::account::ReportSimState {
            sim_present: present,
            sim_changed: changed,
            sim,
        };
        Ok(updates_of(&self.invoke(&request).await?))
    }

    /// Tells the server what went wrong while binding the SIM card.
    pub async fn report_sim_bind_diagnostics(
        &self,
        events: Vec<enums::InputSimBindDiagnosticEvent>,
    ) -> Result<Vec<enums::Update>, Error> {
        let request = functions::account::ReportSimBindDiagnostics { events };
        Ok(updates_of(&self.invoke(&request).await?))
    }

    /// Asks whether this account is bound to its SIM card; the answer comes
    /// as an update.
    pub async fn sim_bind_state(&self) -> Result<Vec<enums::Update>, Error> {
        Ok(updates_of(&self.invoke(&functions::account::GetSimBindState {}).await?))
    }

    /// Every value this account keeps in Telegram Passport, encrypted.
    pub async fn passport_values(&self) -> Result<Vec<types::SecureValue>, Error> {
        Ok(secure_values(
            self.invoke(&functions::account::GetAllSecureValues {}).await?,
        ))
    }

    /// The Passport values of these kinds, encrypted.
    pub async fn passport_values_of(&self, kinds: &[enums::SecureValueType]) -> Result<Vec<types::SecureValue>, Error> {
        let request = functions::account::GetSecureValue { types: kinds.to_vec() };
        Ok(secure_values(self.invoke(&request).await?))
    }

    /// Saves a value, encrypted with the Passport secret that has this id.
    pub async fn save_passport_value(
        &self,
        value: types::InputSecureValue,
        secret_id: i64,
    ) -> Result<types::SecureValue, Error> {
        let request = functions::account::SaveSecureValue {
            value: value.into(),
            secure_secret_id: secret_id,
        };
        let enums::SecureValue::SecureValue(value) = self.invoke(&request).await?;
        Ok(value)
    }

    pub async fn delete_passport_values(&self, kinds: &[enums::SecureValueType]) -> Result<(), Error> {
        let request = functions::account::DeleteSecureValue { types: kinds.to_vec() };
        self.invoke(&request).await.map(drop)
    }

    /// The form that a bot's service asks this account to fill in, with the
    /// scope and public key from its request.
    pub async fn passport_form(&self, bot_id: i64, scope: &str, public_key: &str) -> Result<PassportForm, Error> {
        let request = functions::account::GetAuthorizationForm {
            bot_id,
            scope: scope.to_owned(),
            public_key: public_key.to_owned(),
        };
        let enums::account::AuthorizationForm::AuthorizationForm(form) = self.invoke(&request).await?;
        Ok(PassportForm {
            required: form.required_types,
            values: secure_values(form.values),
            errors: form.errors,
            privacy_policy_url: form.privacy_policy_url,
        })
    }

    /// Sends the values of a form to the service, with the hashes of those
    /// sent and the credentials encrypted with its public key.
    pub async fn accept_passport_form(
        &self,
        bot_id: i64,
        scope: &str,
        public_key: &str,
        value_hashes: Vec<types::SecureValueHash>,
        credentials: types::SecureCredentialsEncrypted,
    ) -> Result<(), Error> {
        let request = functions::account::AcceptAuthorization {
            bot_id,
            scope: scope.to_owned(),
            public_key: public_key.to_owned(),
            value_hashes: value_hashes.into_iter().map(Into::into).collect(),
            credentials: credentials.into(),
        };
        self.invoke(&request).await.map(drop)
    }
}
