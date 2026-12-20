//! Lists the chats of a session that the `login` example signed in, or the
//! members of one of them.
//!
//! ```sh
//! export TG_API_ID=12345 TG_API_HASH=0123456789abcdef0123456789abcdef
//! cargo run -p tg-client --example login
//! cargo run -p tg-client --example dialogs
//! cargo run -p tg-client --example dialogs -- --members @somegroup
//! ```
//!
//! Flags: `--limit N` (20 by default), `--archived`, `--members CHAT` for a
//! group's or channel's members, `--session PATH` (`login.session` by
//! default), `--test`, and `--http` (needs `--features http`).

use tg_client::{Client, Config, SessionData, TransportKind};

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let flag = |name: &str| args.iter().any(|arg| arg == name);
    let value = |name: &str| args.iter().skip_while(|arg| *arg != name).nth(1).cloned();
    let path = value("--session").unwrap_or_else(|| "login.session".into());
    let limit = value("--limit").map(|limit| limit.parse()).transpose()?.unwrap_or(20);

    let api_id = std::env::var("TG_API_ID").map_err(|_| "set TG_API_ID")?.parse()?;
    let api_hash = std::env::var("TG_API_HASH").map_err(|_| "set TG_API_HASH")?;
    let mut config = Config::new(api_id, api_hash);
    config.test_mode = flag("--test");
    if flag("--http") {
        config.transport = TransportKind::Http;
    }

    let session = SessionData::load(&path)?;
    if session.user_id.is_none() {
        return Err(format!("{path} is not signed in: run the login example first").into());
    }
    let client = Client::connect(config, session).await?;

    if let Some(chat) = value("--members") {
        let chat = client
            .resolve_username(&chat)
            .await?
            .ok_or_else(|| format!("nobody is called {chat}"))?;
        let info = client.get_chat(chat.id).await?;
        println!("{} ({} members)", chat.name, info.members_count.unwrap_or_default());
        let mut members = client.members(chat.id).limit(limit);
        while let Some(member) = members.next().await? {
            let name = member.user.map(|user| user.name).unwrap_or_default();
            println!("{:>14}  {:?}  {name}", member.peer.to_string(), member.status);
        }
    } else {
        let mut dialogs = client.dialogs().limit(limit);
        if flag("--archived") {
            dialogs = dialogs.archived();
        }
        while let Some(dialog) = dialogs.next().await? {
            let last = dialog
                .last_message
                .as_ref()
                .map(|message| message.text().lines().next().unwrap_or_default().to_owned())
                .unwrap_or_default();
            println!(
                "{:>14}  {:>4} unread  {:?} {}: {last}",
                dialog.id().to_string(),
                dialog.unread_count(),
                dialog.chat.kind,
                dialog.chat.name
            );
        }
    }
    client.session().await.save(&path)?;
    Ok(())
}
