//! Signing in and out.
//!
//! A bot signs in with its token, in one step. A user signs in with a code
//! that Telegram sends to the account's other devices or by SMS, and then,
//! if the account has one, with its two-step verification password:
//!
//! ```no_run
//! # async fn example(client: tg_client::Client) -> Result<(), Box<dyn std::error::Error>> {
//! use tg_client::SignInError;
//!
//! let token = client.request_login_code("+15550100").await?;
//! let code = "12345"; // As the user types it.
//! let user = match client.sign_in(&token, code).await {
//!     Ok(user) => user,
//!     Err(SignInError::PasswordRequired(password)) => {
//!         println!("hint: {:?}", password.hint());
//!         client.check_password(password, "the password").await?
//!     }
//!     Err(error) => return Err(error.into()),
//! };
//! # Ok(())
//! # }
//! ```

use std::fmt;

use tg_crypto::srp;
use tg_tl::{enums, functions, types};

use super::Client;
use crate::Error;

/// What [`Client::request_login_code`] gives, to pass to [`Client::sign_in`].
#[derive(Debug, Clone)]
pub struct LoginToken {
    phone: String,
    phone_code_hash: String,
    /// How the code was sent: to the account's other devices, by SMS, by a call.
    pub sent_as: enums::auth::SentCodeType,
    /// How the next code would be sent, if one is asked for after `timeout`.
    pub next_type: Option<enums::auth::CodeType>,
    /// Seconds before another code may be asked for.
    pub timeout: Option<i32>,
}

impl LoginToken {
    /// The phone number that the code was sent for.
    pub fn phone(&self) -> &str {
        &self.phone
    }

    pub(super) fn code_hash(&self) -> &str {
        &self.phone_code_hash
    }

    pub(super) fn from_sent(phone: &str, sent: enums::auth::SentCode) -> Result<Self, Error> {
        match sent {
            enums::auth::SentCode::SentCode(sent) => Ok(Self {
                phone: phone.to_owned(),
                phone_code_hash: sent.phone_code_hash,
                sent_as: sent.r#type,
                next_type: sent.next_type,
                timeout: sent.timeout,
            }),
            // Only sent in answer to logout tokens, which this doesn't send.
            enums::auth::SentCode::Success(_) => Err(Error::Unexpected("a sign-in without a code")),
            enums::auth::SentCode::PaymentRequired(_) => Err(Error::Unexpected("a sign-up that needs a payment")),
        }
    }
}

/// The terms of service that a user agrees to by signing up.
#[derive(Debug, Clone, PartialEq)]
pub struct TermsOfService {
    /// Names this version, to accept it by.
    pub id: String,
    pub text: String,
    pub entities: Vec<enums::MessageEntity>,
    /// To be shown before going on, rather than in passing.
    pub popup: bool,
    /// The age that the user must confirm they are, if any.
    pub min_age: Option<i32>,
}

impl TermsOfService {
    fn from_raw(terms: enums::help::TermsOfService) -> Self {
        let enums::help::TermsOfService::TermsOfService(terms) = terms;
        let enums::DataJSON::DataJSON(id) = terms.id;
        Self {
            id: id.data,
            text: terms.text,
            entities: terms.entities,
            popup: terms.popup,
            min_age: terms.min_age_confirm,
        }
    }
}

/// What [`Client::sign_up`] needs, from [`SignInError::SignUpRequired`].
#[derive(Debug, Clone)]
pub struct SignUpToken {
    login: LoginToken,
    /// The terms the new account agrees to. Show them first.
    pub terms: Option<TermsOfService>,
}

impl SignUpToken {
    /// The phone number that the account is for.
    pub fn phone(&self) -> &str {
        &self.login.phone
    }
}

/// What [`Client::check_password`] needs: the account's password parameters.
#[derive(Clone)]
pub struct PasswordToken {
    pub(super) password: Box<types::account::Password>,
}

impl PasswordToken {
    /// The hint that the user gave when setting the password.
    pub fn hint(&self) -> Option<&str> {
        self.password.hint.as_deref()
    }

    /// Whether the account has a recovery email address, to reset a forgotten password.
    pub fn has_recovery(&self) -> bool {
        self.password.has_recovery
    }
}

impl fmt::Debug for PasswordToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PasswordToken")
            .field("hint", &self.password.hint)
            .field("has_recovery", &self.password.has_recovery)
            .finish_non_exhaustive()
    }
}

/// Why signing in did not finish.
#[derive(Debug)]
pub enum SignInError {
    /// The account has a two-step verification password: pass the token to
    /// [`Client::check_password`].
    PasswordRequired(PasswordToken),
    /// The code is wrong. Another try with the same token may work.
    InvalidCode,
    /// The code has expired: ask for a new one.
    CodeExpired,
    /// The password is wrong. Another try with the same token may work.
    InvalidPassword,
    /// The phone number has no account: pass the token to
    /// [`Client::sign_up`] to make one.
    SignUpRequired(Box<SignUpToken>),
    /// Anything else.
    Other(Error),
}

impl fmt::Display for SignInError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::PasswordRequired(_) => write!(f, "the account has a two-step verification password"),
            Self::InvalidCode => write!(f, "the login code is wrong"),
            Self::CodeExpired => write!(f, "the login code has expired"),
            Self::InvalidPassword => write!(f, "the password is wrong"),
            Self::SignUpRequired(_) => write!(f, "the phone number has no account"),
            Self::Other(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for SignInError {}

impl From<Error> for SignInError {
    fn from(error: Error) -> Self {
        Self::Other(error)
    }
}

/// Telegram asks for a sign-up where there is no login code to make one with.
pub(super) fn no_account() -> SignInError {
    SignInError::Other(Error::Unexpected("a sign-up without a login code"))
}

fn rpc_name(error: &Error) -> Option<&str> {
    match error {
        Error::Rpc(rpc) => Some(&rpc.name),
        _ => None,
    }
}

impl Client {
    /// Whether the session is signed in.
    ///
    /// Asks the server, since a session can be ended from another device.
    pub async fn is_authorized(&self) -> Result<bool, Error> {
        match self.invoke(&functions::updates::GetState {}).await {
            Ok(_) => Ok(true),
            Err(Error::Rpc(error)) if error.code == 401 => Ok(false),
            Err(error) => Err(error),
        }
    }

    /// Signs in as a bot, with the token that @BotFather gave.
    pub async fn bot_sign_in(&self, token: &str) -> Result<enums::User, Error> {
        let config = &self.inner.config;
        let request = functions::auth::ImportBotAuthorization {
            flags: 0,
            api_id: config.api_id,
            api_hash: config.api_hash.clone(),
            bot_auth_token: token.to_owned(),
        };
        match self.invoke(&request).await? {
            enums::auth::Authorization::Authorization(authorization) => Ok(self.signed_in(authorization.user).await),
            // Bots always exist.
            enums::auth::Authorization::SignUpRequired(_) => Err(Error::Unexpected("a bot that needs to sign up")),
        }
    }

    pub(super) fn code_settings() -> enums::CodeSettings {
        types::CodeSettings {
            allow_flashcall: false,
            current_number: false,
            allow_app_hash: false,
            allow_missed_call: false,
            allow_firebase: false,
            unknown_number: false,
            logout_tokens: None,
            token: None,
            app_sandbox: None,
        }
        .into()
    }

    /// Asks Telegram to send a login code for a phone number, in the
    /// international format.
    pub async fn request_login_code(&self, phone: &str) -> Result<LoginToken, Error> {
        let config = &self.inner.config;
        let request = functions::auth::SendCode {
            phone_number: phone.to_owned(),
            api_id: config.api_id,
            api_hash: config.api_hash.clone(),
            settings: Self::code_settings(),
        };
        LoginToken::from_sent(phone, self.invoke(&request).await?)
    }

    /// Sends the code again, the way [`LoginToken::next_type`] says, once
    /// [`LoginToken::timeout`] has passed. Use the new token after.
    pub async fn resend_login_code(&self, token: &LoginToken) -> Result<LoginToken, Error> {
        let request = functions::auth::ResendCode {
            phone_number: token.phone.clone(),
            phone_code_hash: token.phone_code_hash.clone(),
            reason: None,
        };
        LoginToken::from_sent(&token.phone, self.invoke(&request).await?)
    }

    /// Makes a code that was sent unusable, as when the user gives up.
    pub async fn cancel_login_code(&self, token: &LoginToken) -> Result<(), Error> {
        let request = functions::auth::CancelCode {
            phone_number: token.phone.clone(),
            phone_code_hash: token.phone_code_hash.clone(),
        };
        self.invoke(&request).await.map(drop)
    }

    /// Makes an account for a phone number that has none, after
    /// [`sign_in`](Self::sign_in) said so. Agrees to the token's terms of
    /// service, if it has any.
    ///
    /// ```no_run
    /// # async fn example(client: tg_client::Client, code: &str) -> Result<(), Box<dyn std::error::Error>> {
    /// use tg_client::SignInError;
    ///
    /// let token = client.request_login_code("+15550100").await?;
    /// match client.sign_in(&token, code).await {
    ///     Err(SignInError::SignUpRequired(sign_up)) => {
    ///         if let Some(terms) = &sign_up.terms {
    ///             println!("{}", terms.text);
    ///         }
    ///         client.sign_up(&sign_up, "Ada", "Lovelace").await?;
    ///     }
    ///     other => drop(other?),
    /// }
    /// # Ok(())
    /// # }
    /// ```
    pub async fn sign_up(&self, token: &SignUpToken, first_name: &str, last_name: &str) -> Result<enums::User, Error> {
        let request = functions::auth::SignUp {
            no_joined_notifications: false,
            phone_number: token.login.phone.clone(),
            phone_code_hash: token.login.phone_code_hash.clone(),
            first_name: first_name.to_owned(),
            last_name: last_name.to_owned(),
        };
        let enums::auth::Authorization::Authorization(authorization) = self.invoke(&request).await? else {
            return Err(Error::Unexpected("a sign-up that needs another sign-up"));
        };
        let user = self.signed_in(authorization.user).await;
        if let Some(terms) = &token.terms {
            self.accept_terms_of_service(&terms.id).await?;
        }
        Ok(user)
    }

    /// Agrees to a version of the terms of service, by its id.
    pub async fn accept_terms_of_service(&self, id: &str) -> Result<(), Error> {
        let request = functions::help::AcceptTermsOfService {
            id: types::DataJSON { data: id.to_owned() }.into(),
        };
        self.invoke(&request).await.map(drop)
    }

    /// New terms of service that the account has yet to agree to, if any.
    pub async fn terms_of_service_update(&self) -> Result<Option<TermsOfService>, Error> {
        match self.invoke(&functions::help::GetTermsOfServiceUpdate {}).await? {
            enums::help::TermsOfServiceUpdate::Empty(_) => Ok(None),
            enums::help::TermsOfServiceUpdate::TermsOfServiceUpdate(update) => {
                Ok(Some(TermsOfService::from_raw(update.terms_of_service)))
            }
        }
    }

    /// Sends a code to a new phone number, to move the account to it with
    /// [`change_phone`](Self::change_phone).
    pub async fn request_phone_change_code(&self, phone: &str) -> Result<LoginToken, Error> {
        let request = functions::account::SendChangePhoneCode {
            phone_number: phone.to_owned(),
            settings: Self::code_settings(),
        };
        LoginToken::from_sent(phone, self.invoke(&request).await?)
    }

    /// Moves the account to the phone number that the code was sent to.
    /// Returns the account as it now is.
    pub async fn change_phone(&self, token: &LoginToken, code: &str) -> Result<enums::User, Error> {
        let request = functions::account::ChangePhone {
            phone_number: token.phone.clone(),
            phone_code_hash: token.phone_code_hash.clone(),
            phone_code: code.to_owned(),
        };
        self.invoke(&request).await
    }

    /// Sends a code to a phone number, to prove that it is the user's, as
    /// some services, such as Telegram Passport, ask for. Check it with
    /// [`verify_phone`](Self::verify_phone).
    pub async fn request_phone_verification_code(&self, phone: &str) -> Result<LoginToken, Error> {
        let request = functions::account::SendVerifyPhoneCode {
            phone_number: phone.to_owned(),
            settings: Self::code_settings(),
        };
        LoginToken::from_sent(phone, self.invoke(&request).await?)
    }

    /// Proves the phone number that the code was sent to.
    pub async fn verify_phone(&self, token: &LoginToken, code: &str) -> Result<(), Error> {
        let request = functions::account::VerifyPhone {
            phone_number: token.phone.clone(),
            phone_code_hash: token.phone_code_hash.clone(),
            phone_code: code.to_owned(),
        };
        self.invoke(&request).await.map(drop)
    }

    /// Signs in with the code that [`request_login_code`](Self::request_login_code) had sent.
    pub async fn sign_in(&self, token: &LoginToken, code: &str) -> Result<enums::User, SignInError> {
        let request = functions::auth::SignIn {
            phone_number: token.phone.clone(),
            phone_code_hash: token.phone_code_hash.clone(),
            phone_code: Some(code.to_owned()),
            email_verification: None,
        };
        match self.invoke(&request).await {
            Ok(enums::auth::Authorization::Authorization(authorization)) => {
                Ok(self.signed_in(authorization.user).await)
            }
            Ok(enums::auth::Authorization::SignUpRequired(sign_up)) => {
                Err(SignInError::SignUpRequired(Box::new(SignUpToken {
                    login: token.clone(),
                    terms: sign_up.terms_of_service.map(TermsOfService::from_raw),
                })))
            }
            Err(error) => Err(match rpc_name(&error) {
                Some("SESSION_PASSWORD_NEEDED") => SignInError::PasswordRequired(self.password_token().await?),
                Some("PHONE_CODE_INVALID" | "PHONE_CODE_EMPTY") => SignInError::InvalidCode,
                Some("PHONE_CODE_EXPIRED") => SignInError::CodeExpired,
                Some("PHONE_NUMBER_UNOCCUPIED") => SignInError::SignUpRequired(Box::new(SignUpToken {
                    login: token.clone(),
                    terms: None,
                })),
                _ => SignInError::Other(error),
            }),
        }
    }

    /// Finishes signing in with the account's two-step verification password.
    ///
    /// The password itself never leaves the client: what is sent is a proof
    /// that it is known. Computing it takes a moment on purpose.
    pub async fn check_password(
        &self,
        mut token: PasswordToken,
        password: impl AsRef<[u8]>,
    ) -> Result<enums::User, SignInError> {
        let password = password.as_ref().to_vec();
        // The server's half of the proof is for one try. If it is gone, fetch another.
        for attempt in 0..2 {
            let input = compute_proof((*token.password).clone(), password.clone()).await?;
            match self.invoke(&functions::auth::CheckPassword { password: input }).await {
                Ok(enums::auth::Authorization::Authorization(authorization)) => {
                    return Ok(self.signed_in(authorization.user).await)
                }
                Ok(enums::auth::Authorization::SignUpRequired(_)) => return Err(no_account()),
                Err(error) => match rpc_name(&error) {
                    Some("PASSWORD_HASH_INVALID") => return Err(SignInError::InvalidPassword),
                    Some("SRP_ID_INVALID") if attempt == 0 => token = self.password_token().await?,
                    _ => return Err(SignInError::Other(error)),
                },
            }
        }
        unreachable!("the loop returns on its second pass")
    }

    /// Signs out, which ends the session on the server. The client's
    /// session forgets its keys, so the next connection starts a new one.
    pub async fn sign_out(&self) -> Result<(), Error> {
        let result = self.invoke(&functions::auth::LogOut {}).await;
        let mut state = self.inner.state.lock().await;
        state.session.auth_keys.clear();
        state.session.user_id = None;
        state.session.bot = false;
        state.session.updates = None;
        state.sender = None;
        drop(state);
        *self.peers() = crate::peers::PeerCache::new();
        self.restart_updates();
        result.map(drop)
    }

    pub(super) async fn password_token(&self) -> Result<PasswordToken, Error> {
        let enums::account::Password::Password(password) = self.invoke(&functions::account::GetPassword {}).await?;
        Ok(PasswordToken {
            password: Box::new(password),
        })
    }

    /// Remembers who the session is signed in as.
    pub(super) async fn signed_in(&self, user: enums::User) -> enums::User {
        if let enums::User::User(signed_in) = &user {
            let mut state = self.inner.state.lock().await;
            let previous = state.session.user_id.replace(signed_in.id);
            state.session.bot = signed_in.bot;
            drop(state);
            // Access hashes belong to an account, so another account's are no use.
            if previous.is_some_and(|previous| previous != signed_in.id) {
                let mut peers = self.peers();
                *peers = crate::peers::PeerCache::new();
                peers.add_user(&user);
            }
            self.restart_updates();
        }
        user
    }
}

/// The SRP answer to the server's parameters, off the async threads: the
/// password hash takes a hundred thousand rounds.
pub(super) async fn compute_proof(
    password: types::account::Password,
    secret: Vec<u8>,
) -> Result<enums::InputCheckPasswordSRP, SignInError> {
    let work = move || -> Result<enums::InputCheckPasswordSRP, SignInError> {
        let unsupported =
            || SignInError::Other(Error::Unexpected("a password algorithm that this client doesn't know"));
        let Some(enums::PasswordKdfAlgo::SHA256SHA256PBKDF2HMACSHA512iter100000SHA256ModPow(algo)) =
            &password.current_algo
        else {
            return Err(unsupported());
        };
        let (Some(g_b), Some(srp_id)) = (&password.srp_b, password.srp_id) else {
            return Err(unsupported());
        };
        let params = srp::Params {
            salt1: &algo.salt1,
            salt2: &algo.salt2,
            g: algo.g,
            p: &algo.p,
            g_b,
        };
        let answer = srp::answer(&params, &secret).map_err(|error| SignInError::Other(Error::Srp(error)))?;
        Ok(types::InputCheckPasswordSRP {
            srp_id,
            a: answer.g_a.to_vec(),
            m1: answer.m1.to_vec(),
        }
        .into())
    };
    match tokio::task::spawn_blocking(work).await {
        Ok(result) => result,
        Err(panic) => std::panic::resume_unwind(panic.into_panic()),
    }
}
