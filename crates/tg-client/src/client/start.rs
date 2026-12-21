//! Signing in by asking, as Kurigram's `start` does at the terminal.

use std::future::Future;
use std::io;

use tg_tl::enums;

use super::auth::{LoginToken, SignInError, TermsOfService};
use super::Client;
use crate::Error;

/// What [`Client::start`] asks for, and is told when an answer is wrong.
/// [`Terminal`] asks at the terminal.
pub trait SignInPrompt: Send {
    /// A phone number, in international format, or a bot's token.
    fn phone_or_token(&mut self) -> impl Future<Output = io::Result<String>> + Send;
    /// The login code, sent as `sent` says.
    fn code(&mut self, sent: &LoginToken) -> impl Future<Output = io::Result<String>> + Send;
    /// The account's two-step verification password.
    fn password(&mut self, hint: Option<&str>) -> impl Future<Output = io::Result<String>> + Send;
    /// The first and last name of a new account for a phone number that has
    /// none, having shown the terms of service that making it accepts;
    /// `None` makes no account.
    fn sign_up(
        &mut self,
        terms: Option<&TermsOfService>,
    ) -> impl Future<Output = io::Result<Option<(String, String)>>> + Send;
    /// What was wrong with the last answer, before it is asked again.
    fn wrong(&mut self, why: &str) -> impl Future<Output = ()> + Send;
}

/// Asks at the terminal. What is typed shows, unless the password is
/// [hidden](Self::hide_password), as Kurigram's `hide_password` option.
#[derive(Debug, Clone, Copy, Default)]
pub struct Terminal {
    hide_password: bool,
}

impl Terminal {
    pub fn new() -> Self {
        Self::default()
    }

    /// Reads the password without showing it as it is typed.
    pub fn hide_password(mut self) -> Self {
        self.hide_password = true;
        self
    }
}

async fn ask(question: String) -> io::Result<String> {
    tokio::task::spawn_blocking(move || {
        use std::io::{BufRead, Write};
        print!("{question}");
        io::stdout().flush()?;
        let mut line = String::new();
        if io::stdin().lock().read_line(&mut line)? == 0 {
            return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "no more input"));
        }
        Ok(line.trim().to_owned())
    })
    .await
    .unwrap_or_else(|panic| std::panic::resume_unwind(panic.into_panic()))
}

/// Asks with what is typed hidden, at the terminal the program runs in.
async fn ask_hidden(question: String) -> io::Result<String> {
    tokio::task::spawn_blocking(move || rpassword::prompt_password(question).map(|line| line.trim().to_owned()))
        .await
        .unwrap_or_else(|panic| std::panic::resume_unwind(panic.into_panic()))
}

impl SignInPrompt for Terminal {
    async fn phone_or_token(&mut self) -> io::Result<String> {
        ask("Phone number or bot token: ".into()).await
    }

    async fn code(&mut self, _: &LoginToken) -> io::Result<String> {
        ask("The code that was sent: ".into()).await
    }

    async fn password(&mut self, hint: Option<&str>) -> io::Result<String> {
        let hint = hint.map(|hint| format!(" (hint: {hint})")).unwrap_or_default();
        let question = format!("Two-step verification password{hint}: ");
        if self.hide_password {
            ask_hidden(question).await
        } else {
            ask(question).await
        }
    }

    async fn sign_up(&mut self, terms: Option<&TermsOfService>) -> io::Result<Option<(String, String)>> {
        if let Some(terms) = terms {
            println!("{}", terms.text);
        }
        let answer = ask("The number has no account. Make one, accepting the terms? (y/N): ".into()).await?;
        if !answer.eq_ignore_ascii_case("y") {
            return Ok(None);
        }
        let first = ask("First name: ".into()).await?;
        let last = ask("Last name: ".into()).await?;
        Ok(Some((first, last)))
    }

    async fn wrong(&mut self, why: &str) {
        println!("{why}");
    }
}

/// Whether a value is a bot's token, `123456:secret`, rather than a phone
/// number.
fn is_bot_token(value: &str) -> bool {
    value
        .split_once(':')
        .is_some_and(|(id, secret)| !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()) && !secret.is_empty())
}

/// A request refused for its input, which another answer may fix.
fn refused(error: &Error) -> bool {
    matches!(error, Error::Rpc(rpc) if rpc.code == 400 || rpc.code == 401)
}

impl Client {
    /// Signs in by asking, as Kurigram's `start` does: for a phone number
    /// or a bot's token, then the code, the two-step verification password
    /// and the name of a new account as they are needed. Wrong answers are
    /// said to be wrong and asked again. Already signed in, it asks
    /// nothing. Returns who it is signed in as.
    pub async fn start(&self, prompt: &mut impl SignInPrompt) -> Result<enums::User, Error> {
        if self.is_authorized().await? {
            return self.get_me().await;
        }
        loop {
            let value = prompt.phone_or_token().await?;
            let value = value.trim();
            if value.is_empty() {
                continue;
            }
            if is_bot_token(value) {
                match self.bot_sign_in(value).await {
                    Ok(user) => return Ok(user),
                    Err(error) if refused(&error) => prompt.wrong(&error.to_string()).await,
                    Err(error) => return Err(error),
                }
                continue;
            }
            let token = match self.request_login_code(value).await {
                Ok(token) => token,
                Err(error) if refused(&error) => {
                    prompt.wrong(&error.to_string()).await;
                    continue;
                }
                Err(error) => return Err(error),
            };
            if let Some(user) = self.answer_code(prompt, &token).await? {
                return Ok(user);
            }
        }
    }

    /// The code, and what follows it. `None` starts over, with a new code.
    async fn answer_code(
        &self,
        prompt: &mut impl SignInPrompt,
        token: &LoginToken,
    ) -> Result<Option<enums::User>, Error> {
        loop {
            let code = prompt.code(token).await?;
            match self.sign_in(token, code.trim()).await {
                Ok(user) => return Ok(Some(user)),
                Err(SignInError::InvalidCode) => prompt.wrong("The code is wrong.").await,
                Err(SignInError::CodeExpired) => {
                    prompt.wrong("The code has expired.").await;
                    return Ok(None);
                }
                Err(SignInError::PasswordRequired(password)) => loop {
                    let secret = prompt.password(password.hint()).await?;
                    match self.check_password(password.clone(), secret).await {
                        Ok(user) => return Ok(Some(user)),
                        Err(SignInError::InvalidPassword) => prompt.wrong("The password is wrong.").await,
                        Err(SignInError::Other(error)) => return Err(error),
                        Err(other) => return Err(Error::Unexpected(unexpected(&other))),
                    }
                },
                Err(SignInError::SignUpRequired(sign_up)) => {
                    return match prompt.sign_up(sign_up.terms.as_ref()).await? {
                        Some((first, last)) => self.sign_up(&sign_up, &first, &last).await.map(Some),
                        None => Err(Error::Unexpected("the phone number has no account")),
                    };
                }
                Err(SignInError::InvalidPassword) => return Err(Error::Unexpected("a password where none was sent")),
                Err(SignInError::Other(error)) => return Err(error),
            }
        }
    }
}

fn unexpected(error: &SignInError) -> &'static str {
    match error {
        SignInError::SignUpRequired(_) => "the account is gone",
        _ => "an answer to the password that isn't one",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bot_tokens_are_told_from_phone_numbers() {
        assert!(is_bot_token("123456:AAE-secret"));
        for value in ["+15551234567", "15551234567", ":secret", "123456:", "12a4:secret", ""] {
            assert!(!is_bot_token(value), "{value}");
        }
    }

    #[test]
    fn the_password_shows_unless_hidden() {
        assert!(!Terminal::new().hide_password);
        assert!(Terminal::default().hide_password().hide_password);
    }
}
