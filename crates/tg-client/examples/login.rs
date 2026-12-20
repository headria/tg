//! Signs in and saves the session to a file, then says who it is signed in as.
//!
//! ```sh
//! export TG_API_ID=12345 TG_API_HASH=0123456789abcdef0123456789abcdef
//! cargo run -p tg-client --example login                # as a user, by phone number
//! cargo run -p tg-client --example login -- --bot       # as a bot, with its token
//! ```
//!
//! Flags: `--test` for Telegram's test servers, `--http` for HTTPS (needs
//! `--features http`), `--session PATH` for the file (`login.session` by
//! default). A second run with the same file is already signed in.
//!
//! The session file can act as the account: keep it private. The terminal
//! shows what is typed, the password included.

use std::io::{self, BufRead, Write};

use tg_client::{Client, Config, PasswordToken, SessionData, SignInError, TransportKind};
use tg_tl::{enums, functions};

fn prompt(question: &str) -> io::Result<String> {
    print!("{question}");
    io::stdout().flush()?;
    let mut line = String::new();
    io::stdin().lock().read_line(&mut line)?;
    Ok(line.trim().to_owned())
}

fn describe(user: &enums::User) -> String {
    match user {
        enums::User::User(user) => format!(
            "{} (id {}{}{})",
            user.first_name.as_deref().unwrap_or("?"),
            user.id,
            user.username
                .as_deref()
                .map(|name| format!(", @{name}"))
                .unwrap_or_default(),
            if user.bot { ", a bot" } else { "" },
        ),
        enums::User::Empty(user) => format!("id {}", user.id),
    }
}

async fn check_password(client: &Client, password: PasswordToken) -> Result<enums::User, Box<dyn std::error::Error>> {
    let hint = password.hint().unwrap_or("none").to_owned();
    loop {
        let secret = prompt(&format!("two-step verification password (hint: {hint}): "))?;
        match client.check_password(password.clone(), secret).await {
            Ok(user) => return Ok(user),
            Err(SignInError::InvalidPassword) => println!("that password is wrong"),
            Err(error) => return Err(error.into()),
        }
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().collect();
    let flag = |name: &str| args.iter().any(|arg| arg == name);
    let path = args
        .iter()
        .skip_while(|arg| *arg != "--session")
        .nth(1)
        .cloned()
        .unwrap_or_else(|| "login.session".into());

    let api_id = std::env::var("TG_API_ID").map_err(|_| "set TG_API_ID")?.parse()?;
    let api_hash = std::env::var("TG_API_HASH").map_err(|_| "set TG_API_HASH")?;
    let mut config = Config::new(api_id, api_hash);
    config.test_mode = flag("--test");
    if flag("--http") {
        config.transport = TransportKind::Http;
    }

    let client = Client::connect(config, SessionData::load(&path)?).await?;
    // Saved at once, so that the key is kept even if signing in fails.
    client.session().await.save(&path)?;

    if !client.is_authorized().await? {
        let user = if flag("--bot") {
            let token = match std::env::var("TG_BOT_TOKEN") {
                Ok(token) => token,
                Err(_) => prompt("bot token: ")?,
            };
            client.bot_sign_in(&token).await?
        } else {
            let phone = prompt("phone number, in international format: ")?;
            let token = client.request_login_code(&phone).await?;
            println!("a code was sent: {:?}", token.sent_as);
            loop {
                let code = prompt("code: ")?;
                match client.sign_in(&token, &code).await {
                    Ok(user) => break user,
                    Err(SignInError::InvalidCode) => println!("that code is wrong"),
                    Err(SignInError::PasswordRequired(password)) => break check_password(&client, password).await?,
                    Err(SignInError::SignUpRequired(sign_up)) => {
                        println!("this number has no account yet: making one");
                        if let Some(terms) = &sign_up.terms {
                            println!("{}", terms.text);
                            if prompt("agree to these terms of service? [y/N] ")? != "y" {
                                return Ok(());
                            }
                        }
                        let first_name = prompt("first name: ")?;
                        let last_name = prompt("last name (may be empty): ")?;
                        break client.sign_up(&sign_up, &first_name, &last_name).await?;
                    }
                    Err(error) => return Err(error.into()),
                }
            }
        };
        println!("signed in as {}", describe(&user));
        client.session().await.save(&path)?;
    }

    let users = client
        .invoke(&functions::users::GetUsers {
            id: vec![enums::InputUser::InputUserSelf],
        })
        .await?;
    for user in &users {
        println!("this session is {}", describe(user));
    }
    println!("session saved to {path}");
    Ok(())
}
