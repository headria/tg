//! The account's two-step verification password, its sessions on other
//! devices, and signing in by QR code.

use std::time::Duration;

use tg_crypto::srp;
use tg_tl::{enums, functions, types};

use super::auth::{compute_proof, SignInError};
use super::Client;
use crate::Error;

/// What setting a password did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PasswordSet {
    Done,
    /// The recovery email needs confirming: a code of this length was sent
    /// to it, for [`Client::confirm_password_email`]. The password is in
    /// place once it is confirmed.
    EmailCodeSent {
        code_length: i32,
    },
}

/// One of the account's sessions: an app signed in on some device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Session {
    /// What [`Client::end_session`] takes.
    pub hash: i64,
    /// This session.
    pub current: bool,
    pub device_model: String,
    pub platform: String,
    pub system_version: String,
    pub app_name: String,
    pub app_version: String,
    /// Made by one of Telegram's own apps.
    pub official_app: bool,
    /// Signed in with a code, but not yet with the account's password.
    pub password_pending: bool,
    /// When it signed in, and when it was last used, in seconds since 1970.
    pub created: i32,
    pub active: i32,
    pub ip: String,
    pub country: String,
    pub region: String,
}

impl Session {
    pub(super) fn from_raw(session: &types::Authorization) -> Self {
        Self {
            hash: session.hash,
            current: session.current,
            device_model: session.device_model.clone(),
            platform: session.platform.clone(),
            system_version: session.system_version.clone(),
            app_name: session.app_name.clone(),
            app_version: session.app_version.clone(),
            official_app: session.official_app,
            password_pending: session.password_pending,
            created: session.date_created,
            active: session.date_active,
            ip: session.ip.clone(),
            country: session.country.clone(),
            region: session.region.clone(),
        }
    }
}

fn error_of(error: SignInError) -> Error {
    match error {
        SignInError::Other(error) => error,
        other => Error::Unexpected(match other {
            SignInError::InvalidPassword => "the password is wrong",
            _ => "a sign-in error while changing the password",
        }),
    }
}

impl Client {
    /// The account's password parameters, as `account.getPassword` gives them.
    pub(super) async fn password_settings(&self) -> Result<types::account::Password, Error> {
        Ok(*self.password_token().await?.password)
    }

    /// Turns on two-step verification. With an `email`, the password can be
    /// recovered through it, once it is confirmed.
    pub async fn enable_password(
        &self,
        password: &str,
        hint: Option<&str>,
        email: Option<&str>,
    ) -> Result<PasswordSet, Error> {
        let settings = self.password_settings().await?;
        if settings.has_password {
            return Err(Error::Unexpected(
                "the account has a password already: change it instead",
            ));
        }
        let new = new_password(&settings, password, hint, email).await?;
        self.update_password(enums::InputCheckPasswordSRP::InputCheckPasswordEmpty, new)
            .await
    }

    /// Changes the account's password, given the current one.
    pub async fn change_password(&self, current: &str, new: &str, hint: Option<&str>) -> Result<PasswordSet, Error> {
        let settings = self.password_settings().await?;
        let proof = self.proof_of(&settings, current).await?;
        let new = new_password(&settings, new, hint, None).await?;
        self.update_password(proof, new).await
    }

    /// Turns two-step verification off, given the password.
    pub async fn remove_password(&self, current: &str) -> Result<(), Error> {
        let settings = self.password_settings().await?;
        let proof = self.proof_of(&settings, current).await?;
        let none = types::account::PasswordInputSettings {
            new_algo: Some(enums::PasswordKdfAlgo::Unknown),
            new_password_hash: Some(Vec::new()),
            hint: Some(String::new()),
            email: None,
            new_secure_settings: None,
        };
        self.update_password(proof, none).await.map(drop)
    }

    /// Confirms the recovery email with the code that was sent to it.
    pub async fn confirm_password_email(&self, code: &str) -> Result<(), Error> {
        let request = functions::account::ConfirmPasswordEmail { code: code.to_owned() };
        self.invoke(&request).await?;
        Ok(())
    }

    /// Sends the recovery email's code again.
    pub async fn resend_password_email(&self) -> Result<(), Error> {
        self.invoke(&functions::account::ResendPasswordEmail {}).await?;
        Ok(())
    }

    /// Gives up on the recovery email that isn't confirmed yet.
    pub async fn cancel_password_email(&self) -> Result<(), Error> {
        self.invoke(&functions::account::CancelPasswordEmail {}).await?;
        Ok(())
    }

    /// While signing in, when the password is forgotten: sends a code to
    /// the recovery email, and gives the email's pattern, such as
    /// `a***@e*****.com`.
    pub async fn request_password_recovery(&self) -> Result<String, Error> {
        let enums::auth::PasswordRecovery::PasswordRecovery(recovery) =
            self.invoke(&functions::auth::RequestPasswordRecovery {}).await?;
        Ok(recovery.email_pattern)
    }

    /// Finishes signing in with the code from the recovery email. This
    /// removes the password.
    pub async fn recover_password(&self, code: &str) -> Result<enums::User, SignInError> {
        let request = functions::auth::RecoverPassword {
            code: code.to_owned(),
            new_settings: None,
        };
        match self.invoke(&request).await? {
            enums::auth::Authorization::Authorization(authorization) => Ok(self.signed_in(authorization.user).await),
            enums::auth::Authorization::SignUpRequired(_) => Err(super::auth::no_account()),
        }
    }

    pub(super) async fn proof_of(
        &self,
        settings: &types::account::Password,
        password: &str,
    ) -> Result<enums::InputCheckPasswordSRP, Error> {
        if !settings.has_password {
            return Err(Error::Unexpected("the account has no password"));
        }
        compute_proof(settings.clone(), password.as_bytes().to_vec())
            .await
            .map_err(error_of)
    }

    async fn update_password(
        &self,
        password: enums::InputCheckPasswordSRP,
        new: types::account::PasswordInputSettings,
    ) -> Result<PasswordSet, Error> {
        let request = functions::account::UpdatePasswordSettings {
            password,
            new_settings: new.into(),
        };
        match self.invoke(&request).await {
            Ok(_) => Ok(PasswordSet::Done),
            Err(Error::Rpc(error)) if error.is("EMAIL_UNCONFIRMED") => Ok(PasswordSet::EmailCodeSent {
                code_length: error.value.and_then(|n| i32::try_from(n).ok()).unwrap_or(0),
            }),
            Err(error) => Err(error),
        }
    }

    /// The account's sessions, this one included.
    pub async fn sessions(&self) -> Result<Vec<Session>, Error> {
        let enums::account::Authorizations::Authorizations(answer) =
            self.invoke(&functions::account::GetAuthorizations {}).await?;
        Ok(answer
            .authorizations
            .iter()
            .map(|enums::Authorization::Authorization(session)| Session::from_raw(session))
            .collect())
    }

    /// Signs another session out.
    pub async fn end_session(&self, hash: i64) -> Result<(), Error> {
        self.invoke(&functions::account::ResetAuthorization { hash }).await?;
        Ok(())
    }

    /// Signs every other session out.
    pub async fn end_other_sessions(&self) -> Result<(), Error> {
        self.invoke(&functions::auth::ResetAuthorizations {}).await?;
        Ok(())
    }

    /// Starts signing in by QR code: show [`QrLogin::url`] as a QR code,
    /// and scan it with an app that is signed in, under Settings, Devices.
    /// `except` lists accounts already signed in here, by user id.
    pub async fn qr_login(&self, except: &[i64]) -> Result<QrLogin, Error> {
        let mut login = QrLogin {
            client: self.clone(),
            except: except.to_vec(),
            token: Vec::new(),
            expires: 0,
        };
        match login.export().await {
            Ok(None) => Ok(login),
            Ok(Some(_)) => Err(Error::Unexpected("signed in before the code was shown")),
            Err(SignInError::Other(error)) => Err(error),
            Err(_) => Err(Error::Unexpected("a sign-in error before the code was shown")),
        }
    }
}

/// The new password's settings: the server's algorithm with more salt of
/// our own, and the verifier.
async fn new_password(
    settings: &types::account::Password,
    password: &str,
    hint: Option<&str>,
    email: Option<&str>,
) -> Result<types::account::PasswordInputSettings, Error> {
    let enums::PasswordKdfAlgo::SHA256SHA256PBKDF2HMACSHA512iter100000SHA256ModPow(algo) = &settings.new_algo else {
        return Err(Error::Unexpected("a password algorithm that this client doesn't know"));
    };
    let mut algo = algo.clone();
    let password = password.as_bytes().to_vec();
    let verifier = tokio::task::spawn_blocking(move || -> Result<_, Error> {
        tg_crypto::dh::check_params(algo.g, &algo.p)
            .map_err(|_| Error::Unexpected("the server's password parameters aren't safe"))?;
        algo.salt1.extend_from_slice(&tg_crypto::random_array::<32>());
        let hash = srp::password_hash(&password, &algo.salt1, &algo.salt2);
        let verifier = srp::verifier(algo.g, &algo.p, &hash).to_vec();
        Ok((algo, verifier))
    });
    let (algo, verifier) = match verifier.await {
        Ok(result) => result?,
        Err(panic) => std::panic::resume_unwind(panic.into_panic()),
    };
    Ok(types::account::PasswordInputSettings {
        new_algo: Some(algo.into()),
        new_password_hash: Some(verifier),
        hint: Some(hint.unwrap_or_default().to_owned()),
        email: email.map(str::to_owned),
        new_secure_settings: None,
    })
}

/// Signing in by QR code. See [`Client::qr_login`].
pub struct QrLogin {
    client: Client,
    except: Vec<i64>,
    token: Vec<u8>,
    expires: i32,
}

impl QrLogin {
    /// What the QR code holds.
    pub fn url(&self) -> String {
        format!("tg://login?token={}", base64_url(&self.token))
    }

    /// When the code stops working, in seconds since 1970. [`wait`](Self::wait)
    /// makes a new one then.
    pub fn expires(&self) -> i32 {
        self.expires
    }

    /// Asks whether the code was scanned. `None` while it wasn't, after
    /// which the [`url`](Self::url) may have changed.
    pub async fn check(&mut self) -> Result<Option<enums::User>, SignInError> {
        self.export().await
    }

    /// Waits until the code is scanned, asking every `interval`, and signs in.
    /// Show [`url`](Self::url) again each time `on_new_code` is called.
    pub async fn wait(
        &mut self,
        interval: Duration,
        mut on_new_code: impl FnMut(&QrLogin),
    ) -> Result<enums::User, SignInError> {
        loop {
            tokio::time::sleep(interval).await;
            let shown = self.token.clone();
            if let Some(user) = self.check().await? {
                return Ok(user);
            }
            if self.token != shown {
                on_new_code(self);
            }
        }
    }

    async fn export(&mut self) -> Result<Option<enums::User>, SignInError> {
        let config = &self.client.inner.config;
        let request = functions::auth::ExportLoginToken {
            api_id: config.api_id,
            api_hash: config.api_hash.clone(),
            except_ids: self.except.clone(),
        };
        let answer = match self.client.invoke(&request).await {
            Ok(answer) => answer,
            Err(Error::Rpc(error)) if error.is("SESSION_PASSWORD_NEEDED") => {
                return Err(SignInError::PasswordRequired(self.client.password_token().await?))
            }
            Err(error) => return Err(error.into()),
        };
        let authorization = match answer {
            enums::auth::LoginToken::LoginToken(token) => {
                self.token = token.token;
                self.expires = token.expires;
                return Ok(None);
            }
            // The account is on another data centre: the session moves
            // there and takes the token in.
            enums::auth::LoginToken::MigrateTo(migrate) => {
                let from = self.client.dc_id().await;
                self.client.migrate(from, migrate.dc_id).await?;
                let request = functions::auth::ImportLoginToken { token: migrate.token };
                match self.client.invoke(&request).await {
                    Ok(enums::auth::LoginToken::Success(success)) => success.authorization,
                    Ok(_) => return Err(Error::Unexpected("a login token that moved twice").into()),
                    Err(Error::Rpc(error)) if error.is("SESSION_PASSWORD_NEEDED") => {
                        return Err(SignInError::PasswordRequired(self.client.password_token().await?))
                    }
                    Err(error) => return Err(error.into()),
                }
            }
            enums::auth::LoginToken::Success(success) => success.authorization,
        };
        match authorization {
            enums::auth::Authorization::Authorization(authorization) => {
                Ok(Some(self.client.signed_in(authorization.user).await))
            }
            enums::auth::Authorization::SignUpRequired(_) => Err(super::auth::no_account()),
        }
    }
}

/// Base64 with the URL alphabet and no padding, as login links carry tokens.
fn base64_url(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity(bytes.len() * 4 / 3 + 3);
    for chunk in bytes.chunks(3) {
        let n = chunk
            .iter()
            .enumerate()
            .fold(0u32, |n, (i, byte)| n | u32::from(*byte) << (16 - 8 * i));
        for i in 0..=chunk.len() {
            out.push(ALPHABET[(n >> (18 - 6 * i) & 63) as usize] as char);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_are_url_safe_base64() {
        assert_eq!(base64_url(b""), "");
        assert_eq!(base64_url(b"f"), "Zg");
        assert_eq!(base64_url(b"fo"), "Zm8");
        assert_eq!(base64_url(b"foo"), "Zm9v");
        assert_eq!(base64_url(b"foobar"), "Zm9vYmFy");
        assert_eq!(base64_url(&[0xfb, 0xff, 0xfe]), "-__-");
    }
}
