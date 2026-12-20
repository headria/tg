//! Lists the contacts of a session that the `login` example signed in, with
//! when each was last seen, or finds people and chats by name.
//!
//! ```sh
//! export TG_API_ID=12345 TG_API_HASH=0123456789abcdef0123456789abcdef
//! cargo run -p tg-client --example login
//! cargo run -p tg-client --example contacts
//! cargo run -p tg-client --example contacts -- --search ada
//! ```
//!
//! Also `--session PATH` (`login.session` by default), `--test`, and
//! `--http` (needs `--features http`).

use tg_client::{Client, Config, SessionData, TransportKind, UserStatus};

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let flag = |name: &str| args.iter().any(|arg| arg == name);
    let value = |name: &str| args.iter().skip_while(|arg| *arg != name).nth(1).cloned();
    let path = value("--session").unwrap_or_else(|| "login.session".into());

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

    if let Some(query) = value("--search") {
        for peer in client.search_contacts(&query, 20).await? {
            let username = peer.username.map(|name| format!("@{name}")).unwrap_or_default();
            println!("{:>14}  {:?}  {} {username}", peer.id.to_string(), peer.kind, peer.name);
        }
    } else {
        for contact in client.contacts().await? {
            let seen = match contact.status {
                UserStatus::Online { .. } => "online".to_owned(),
                UserStatus::Offline { was_online } => format!("seen at {was_online}"),
                other => format!("{other:?}"),
            };
            let mutual = if contact.mutual { "mutual" } else { "" };
            println!(
                "{:>14}  {:<24}  {seen:<20} {mutual}",
                contact.user.id.to_string(),
                contact.user.name
            );
        }
    }
    client.session().await.save(&path)?;
    Ok(())
}
