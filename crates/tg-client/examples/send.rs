//! Sends a message, as a session that the `login` example signed in, and
//! prints the last few messages of the chat.
//!
//! ```sh
//! export TG_API_ID=12345 TG_API_HASH=0123456789abcdef0123456789abcdef
//! cargo run -p tg-client --example login
//! cargo run -p tg-client --example send -- --to @username '**Hello** from __Rust__'
//! ```
//!
//! The text is Markdown, or HTML with `--html`. `--to` takes a username or
//! `me` (the default: Saved Messages). `--file PATH` sends a file with the
//! text as its caption, and `--photo PATH` a photo. Also `--session PATH`
//! (`login.session` by default), `--test` and `--http` (needs `--features http`).

use tg_client::{Client, Config, InputMessage, PeerId, SessionData, TransportKind};

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let flag = |name: &str| args.iter().any(|arg| arg == name);
    let value = |name: &str| args.iter().skip_while(|arg| *arg != name).nth(1).cloned();
    let text = args
        .iter()
        .enumerate()
        .filter(|(i, arg)| {
            !arg.starts_with("--")
                && (*i == 0 || !["--to", "--file", "--photo", "--session"].contains(&args[i - 1].as_str()))
        })
        .map(|(_, arg)| arg.clone())
        .next_back()
        .ok_or("say what to send")?;
    let path = value("--session").unwrap_or_else(|| "login.session".into());

    let api_id = std::env::var("TG_API_ID").map_err(|_| "set TG_API_ID")?.parse()?;
    let api_hash = std::env::var("TG_API_HASH").map_err(|_| "set TG_API_HASH")?;
    let mut config = Config::new(api_id, api_hash);
    config.test_mode = flag("--test");
    if flag("--http") {
        config.transport = TransportKind::Http;
    }

    let session = SessionData::load(&path)?;
    let Some(me) = session.user_id else {
        return Err(format!("{path} is not signed in: run the login example first").into());
    };
    let client = Client::connect(config, session).await?;

    let chat = match value("--to").as_deref() {
        None | Some("me") => PeerId::User(me),
        Some(username) => {
            client
                .resolve_username(username)
                .await?
                .ok_or_else(|| format!("nobody is called {username}"))?
                .id
        }
    };
    let message = if flag("--html") {
        InputMessage::html(&text)
    } else {
        InputMessage::markdown(&text)
    };
    let sent = if let Some(file) = value("--file") {
        client.send_document(chat, file, message).await?
    } else if let Some(photo) = value("--photo") {
        client.send_photo(chat, photo, message).await?
    } else {
        client.send_message(chat, message).await?
    };
    println!("sent message {} to {chat}", sent.id());

    let mut history = client.history(chat).limit(5);
    while let Some(message) = history.next().await? {
        println!("{:>8}  {}", message.id(), message.markdown());
    }
    client.session().await.save(&path)?;
    Ok(())
}
