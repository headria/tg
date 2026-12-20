//! Prints updates as they arrive, in order, for a session that the `login`
//! example signed in.
//!
//! ```sh
//! export TG_API_ID=12345 TG_API_HASH=0123456789abcdef0123456789abcdef
//! cargo run -p tg-client --example login
//! cargo run -p tg-client --example updates
//! ```
//!
//! Flags: `--session PATH` (`login.session` by default), `--catch-up` to
//! start with what happened since the last run, `--save-media DIR` to
//! download the photo or file of each new message, `--test`, and `--http`
//! (needs `--features http`). Stop it with Ctrl-C. The update state is saved
//! after each update, so `--catch-up` starts from there next time.

use tg_client::{Client, Config, FileLocation, SessionData, TransportKind};
use tg_tl::enums;

fn text(message: &enums::Message) -> String {
    match message {
        enums::Message::Message(message) => format!("message {}: {:?}", message.id, message.message),
        enums::Message::Service(message) => format!("service message {}", message.id),
        enums::Message::Empty(message) => format!("deleted message {}", message.id),
    }
}

fn describe(update: &enums::Update) -> String {
    match update {
        enums::Update::NewMessage(new) => format!("new {}", text(&new.message)),
        enums::Update::NewChannelMessage(new) => format!("new channel {}", text(&new.message)),
        enums::Update::EditMessage(edit) => format!("edited {}", text(&edit.message)),
        enums::Update::EditChannelMessage(edit) => format!("edited channel {}", text(&edit.message)),
        enums::Update::DeleteMessages(deleted) => format!("deleted messages {:?}", deleted.messages),
        other => {
            // The constructor's name is enough for the rest.
            let debug = format!("{other:?}");
            debug.split(['(', ' ']).next().unwrap_or_default().to_owned()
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
    config.catch_up = flag("--catch-up");
    if flag("--http") {
        config.transport = TransportKind::Http;
    }

    let save_media = args.iter().skip_while(|arg| *arg != "--save-media").nth(1).cloned();
    if let Some(dir) = &save_media {
        std::fs::create_dir_all(dir)?;
    }

    let session = SessionData::load(&path)?;
    if session.user_id.is_none() {
        return Err(format!("{path} is not signed in: run the login example first").into());
    }
    let client = Client::connect(config, session).await?;
    println!("waiting for updates; Ctrl-C stops");
    loop {
        let update = client.next_update().await?;
        println!(
            "{} ({} users, {} chats)",
            describe(&update.update),
            update.users.len(),
            update.chats.len()
        );
        let message = match &update.update {
            enums::Update::NewMessage(new) => Some(&new.message),
            enums::Update::NewChannelMessage(new) => Some(&new.message),
            _ => None,
        };
        if let (Some(dir), Some(message)) = (&save_media, message) {
            if let (Some(location), enums::Message::Message(whole)) = (FileLocation::message(message), message) {
                let file = std::path::Path::new(dir).join(format!("{}-{}", whole.date, whole.id));
                let size = client.download_to_file(&location, &file).await?;
                println!("  saved {size} bytes to {}", file.display());
            }
        }
        client.session().await.save(&path)?;
    }
}
