# tg-client: Telegram client for Rust

An async Telegram client over MTProto, for **user accounts** (userbots, custom clients) and
**bots**. Part of [tg](https://github.com/headria/tg).

[Connect](#connect) · [Sign in](#sign-in) · [Sessions](#sessions) · [Messages](#messages) ·
[Files](#files) · [Updates](#updates) · [Bots](#bots-over-mtproto) · [Proxies](#proxies) ·
[Raw requests](#raw-requests) · [All methods](#find-a-method)

```toml
[dependencies]
tg-client = { git = "https://github.com/headria/tg" }
tg-tl = { git = "https://github.com/headria/tg" }  # only for raw requests
tokio = { version = "1", features = ["full"] }
```

| Feature | Adds |
|---|---|
| `http` | MTProto over HTTPS, for networks that block the rest |
| `sqlite` | Sessions in an SQLite database |
| `regex` | The `filters::regex` filter |

## Connect

Get an `api_id` and `api_hash` from <https://my.telegram.org>.

```rust,no_run
use std::sync::Arc;
use tg_client::{storage::FileStorage, Client, Config, InputMessage, Terminal};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let config = Config::new(12345, "your api_hash");
    let storage = Arc::new(FileStorage::new("my.session"));
    let client = Client::connect_with(config, storage).await?;
    client.start(&mut Terminal::new()).await?;

    // The ten chats at the top of the list.
    let mut dialogs = client.dialogs().limit(10);
    while let Some(dialog) = dialogs.next().await? {
        println!("{:?}: {} unread", dialog.id(), dialog.unread_count());
    }

    // A message to someone, by username.
    if let Some(friend) = client.resolve_username("username").await? {
        client.send_message(friend.id, InputMessage::markdown("**Hello** from Rust")).await?;
    }

    client.save().await?;
    Ok(())
}
```

The client reconnects by itself, waits out short flood waits and follows the account to its
data centre. `Config` has fields for all of it.

## Sign in

`Client::start` asks for everything in the terminal. Implement `SignInPrompt` to ask
elsewhere, or take the steps yourself:

```rust,no_run
# async fn example(client: tg_client::Client, code: String, password: String) -> Result<(), Box<dyn std::error::Error>> {
use tg_client::SignInError;

let token = client.request_login_code("+15550001122").await?;
match client.sign_in(&token, &code).await {
    Ok(_) => println!("signed in"),
    Err(SignInError::PasswordRequired(two_step)) => {
        client.check_password(two_step, password).await?;
    }
    Err(error) => return Err(error.into()),
}
# Ok(())
# }
```

There is also `qr_login` for QR codes and `bot_sign_in` for bot tokens.

## Sessions

`FileStorage` keeps a session in a file and `SqliteStorage` in a database; implement
`Storage` to keep it anywhere else. Sessions also come from other libraries:

```rust,no_run
# fn example(string: &str) -> Result<(), Box<dyn std::error::Error>> {
use tg_client::{tdata, SessionData};

// A string from Pyrogram, Kurigram, Telethon or GramJS.
let (session, api_id) = SessionData::from_any_string(string).ok_or("not a session string")?;

// Telegram Desktop's folder, with its local passcode if it has one.
let desktop = tdata::read("/home/me/.local/share/TelegramDesktop/tdata", "")?;
let session = desktop.accounts[desktop.active].session();
# Ok(())
# }
```

> [!WARNING]
> Whoever has a session can act as the account. Keep it as private as a password.

## Messages

```rust,no_run
# async fn example(client: tg_client::Client, chat: tg_client::PeerId) -> Result<(), Box<dyn std::error::Error>> {
use tg_client::InputMessage;

let sent = client.send_message(chat, InputMessage::html("<b>Bold</b> news")).await?;
sent.reply(&client, "A reply").await?;
sent.edit(&client, "Changed").await?;
client.send_photo(chat, "cat.jpg", InputMessage::text("A cat")).await?;

let mut history = client.history(chat).limit(50);
while let Some(message) = history.next().await? {
    println!("{}: {}", message.id(), message.text());
}

let mut found = client.search_messages(chat, "invoice").limit(20);
while let Some(message) = found.next().await? {
    println!("{}", message.text());
}
# Ok(())
# }
```

## Files

```rust,no_run
# async fn example(client: tg_client::Client, chat: tg_client::PeerId, message: tg_client::Message) -> Result<(), Box<dyn std::error::Error>> {
use tg_client::InputMessage;

client.send_document(chat, "report.pdf", InputMessage::text("The report")).await?;

if let Some(file) = message.file() {
    client.download_to_file(&file, "saved.bin").await?;
}
# Ok(())
# }
```

Big files go in parts, several at once. The `_with_progress` versions report how far they
are and can stop the transfer.

## Updates

Read them one by one with `client.next_update()`, or let a `Dispatcher` run handlers chosen
by filters. Filters combine with `&`, `|` and `!`.

```rust,no_run
# async fn example(client: tg_client::Client) -> Result<(), tg_client::Error> {
use tg_client::{dispatcher::Dispatcher, filters, Message};

Dispatcher::new()
    .on_message(
        filters::private() & filters::incoming() & filters::contains("hello"),
        |ctx, message: Message| async move {
            message.reply(&ctx.client, "Hi there!").await?;
            Ok(())
        },
    )
    .run_until(client, tg_client::idle())
    .await
# }
```

Updates arrive in order, and the ones that were missed are fetched.

## Bots over MTProto

Sign in with a token instead of a phone number and everything here works for a bot too:
buttons, inline queries, payments, games. For most bots
[tg-bot](https://github.com/headria/tg/tree/main/crates/tg-bot) is simpler, as it needs no
`api_id`. See the
[`echo_bot`](https://github.com/headria/tg/blob/main/crates/tg-client/examples/echo_bot.rs)
example.

## Proxies

```rust
use tg_client::{proxy::Proxy, Config};

let mut config = Config::new(12345, "your api_hash");
config.proxy = Some(Proxy::from_url("socks5://user:pass@127.0.0.1:1080")?);
# Ok::<(), tg_client::Error>(())
```

`http://` and MTProxy links (`tg://proxy?…`) work the same way, `dd` and fake-TLS `ee`
secrets included.

## Raw requests

Every function of the API is a struct in `tg_tl::functions`, and its answer is typed:

```rust,no_run
# async fn example(client: tg_client::Client) -> Result<(), tg_client::Error> {
use tg_tl::functions;

let nearest = client.invoke(&functions::help::GetNearestDc {}).await?;
println!("{nearest:?}");
# Ok(())
# }
```

## Find a method

A few of each kind. `cargo doc -p tg-client --open` has them all.

| To work with | Look at |
|---|---|
| Messages | `send_message` `send_album` `edit_message` `forward_messages` `copy_message` `delete_messages` `pin_message` `history` `search_messages` `search_global` `scheduled_messages` |
| Media | `send_photo` `send_video` `send_audio` `send_voice` `send_document` `send_sticker` `download_to_file` `upload_file` |
| Polls and reactions | `vote` `close_poll` `set_chat_reactions` `message_reactions` |
| Chats | `dialogs` `get_chat` `create_group` `create_channel` `join_chat` `leave_chat` `set_chat_title` `set_permissions` `set_slow_mode` `admin_log` |
| Members | `members` `get_member` `add_members` `ban_member` `kick_member` `set_member_tag` |
| Invite links | `create_invite_link` `invite_links` `join_requests` `answer_join_request` |
| Topics and folders | `topics` `edit_topic` `pin_topic` `folders` `save_folder` |
| Contacts and users | `contacts` `import_contacts` `search_contacts` `get_users` `common_chats` `resolve_username` |
| Account | `set_profile_photo` `set_username` `privacy` `set_privacy` `sessions` `end_session` `change_password` |
| Stories | `send_story` `stories` `all_stories` `story_viewers` `story_stats` |
| Stickers | `get_sticker_set` `install_sticker_set` `stickers_for_emoji` `custom_emoji` |
| Stars, gifts, payments | `stars_balance` `stars_transactions` `available_gifts` `send_gift` `send_invoice` `payment_form` |
| Business | `business_profile` `set_work_hours` `set_away_message` `quick_replies` `connected_bots` |
| Statistics | `channel_stats` `group_stats` `post_stats` |
| Calls (no sound or video) | `request_call` `join_group_call` `group_call_members` |
| Secret chats | `SecretChats` |
| Export | `start_takeout` |

## License

MIT or Apache-2.0, at your option. Not affiliated with Telegram.
