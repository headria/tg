<p align="center">
  <img src="assets/banner.svg" alt="tg: Telegram for Rust. User accounts, bots and AI assistants in one async library." width="100%">
</p>

<p align="center">
  <a href="https://github.com/headria/tg/actions/workflows/ci.yml"><img src="https://github.com/headria/tg/actions/workflows/ci.yml/badge.svg?branch=main" alt="CI"></a>
  <a href="https://crates.io/crates/tg-client"><img src="https://img.shields.io/crates/v/tg-client?label=tg-client" alt="tg-client on crates.io"></a>
  <a href="https://crates.io/crates/tg-bot"><img src="https://img.shields.io/crates/v/tg-bot?label=tg-bot" alt="tg-bot on crates.io"></a>
  <a href="https://crates.io/crates/tg-mcp"><img src="https://img.shields.io/crates/v/tg-mcp?label=tg-mcp" alt="tg-mcp on crates.io"></a>
  <img src="https://img.shields.io/badge/rust-1.82%2B-orange" alt="Rust 1.82 or later">
  <img src="https://img.shields.io/badge/API%20layer-237-26A5E4" alt="Telegram API layer 237">
  <img src="https://img.shields.io/badge/Bot%20API-10.5-26A5E4" alt="Bot API 10.5">
  <a href="#license"><img src="https://img.shields.io/badge/license-MIT%20%7C%20Apache--2.0-blue" alt="License: MIT or Apache-2.0"></a>
</p>

<p align="center">
  <a href="#install">Install</a> ·
  <a href="#user-account">User account</a> ·
  <a href="#bot">Bot</a> ·
  <a href="#ai-assistant">AI assistant</a> ·
  <a href="#features">Features</a> ·
  <a href="#examples">Examples</a> ·
  <a href="#faq">FAQ</a>
</p>

# tg: Telegram library for Rust

An async Telegram client library, bot framework and MCP server in pure Rust. No TDLib.

| I want to… | Use |
|---|---|
| Automate a **user account**, or build a client (MTProto) | [**tg-client**](crates/tg-client/README.md) |
| Write a **bot** with a BotFather token (Bot API) | [**tg-bot**](crates/tg-bot/README.md) |
| Let **Claude or another AI** use my Telegram (MCP) | [**tg-mcp**](crates/tg-mcp/README.md) |

## Install

```toml
[dependencies]
tg-client = "0.1"  # user accounts
tg-bot = "0.1"     # bots
tokio = { version = "1", features = ["full"] }
```

API reference: [tg-client](https://docs.rs/tg-client), [tg-bot](https://docs.rs/tg-bot),
[tg-tl](https://docs.rs/tg-tl).

## User account

Get an `api_id` and `api_hash` from <https://my.telegram.org>. The first run asks for your
phone number and login code; after that the saved session is used.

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

> [!WARNING]
> A session file can act as your account. Keep it as private as a password.

[**Read the tg-client guide →**](crates/tg-client/README.md)

## Bot

All you need is a token from [@BotFather](https://t.me/BotFather).

```rust,no_run
use tg_bot::dispatcher::{filters, Dispatcher};
use tg_bot::types::Message;
use tg_bot::Bot;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let bot = Bot::new(std::env::var("TG_BOT_TOKEN")?);

    Dispatcher::new()
        .on_message(filters::command(&["start"]), |ctx, message: Message| async move {
            ctx.bot.send_message(&message, "Send me anything!").await?;
            Ok(())
        })
        .on_message(filters::text(), |ctx, message: Message| async move {
            let text = message.text.clone().unwrap_or_default();
            ctx.bot.send_message(&message, text).await?;
            Ok(())
        })
        .run(bot)
        .await?;
    Ok(())
}
```

[**Read the tg-bot guide →**](crates/tg-bot/README.md)

## AI assistant

```sh
cargo install tg-mcp
export TG_API_ID=12345 TG_API_HASH=your_api_hash
tg-mcp login --session ~/.tg-mcp.session

claude mcp add telegram --env TG_API_ID=12345 --env TG_API_HASH=your_api_hash \
  -- tg-mcp --session ~/.tg-mcp.session
```

Then ask: *"What did I miss on Telegram today?"* It can only read, unless you start it with
`--allow-write`.

[**Read the tg-mcp guide →**](crates/tg-mcp/README.md)

## Features

| | |
|---|---|
| **Sign in** | Phone code, two-step password, QR code or bot token |
| **Bring your session** | Pyrogram, Kurigram, Telethon, GramJS, Telegram Desktop |
| **Messages** | HTML and Markdown, albums, polls, reactions, topics, search, scheduling |
| **Files** | Parallel uploads and downloads, with progress |
| **Chats** | Members, admin rights, invite links, folders, statistics |
| **More of Telegram** | Stories, stickers, gifts, Stars, payments, Telegram Business |
| **Secret chats** | End-to-end encrypted, files included |
| **Updates** | In order, with missed ones fetched again |
| **Bot framework** | Sessions, conversations, wizards, menus, i18n, rate limits, webhooks |
| **Web Apps** | `initData` and Login Widget checks |
| **Network** | Reconnects, waits out floods, SOCKS5, HTTP and MTProxy proxies |
| **Raw API** | All 913 functions of layer 237, and all 194 Bot API methods, typed |

**Not included:** sound and video in calls, and key handling for the TON wallet and
Telegram Passport.

## Examples

```sh
git clone https://github.com/headria/tg && cd tg
TG_BOT_TOKEN=... cargo run -p tg-bot --example echo
```

| Example | Crate | What it does |
|---|---|---|
| [`login`](crates/tg-client/examples/login.rs) | `tg-client` | Signs in and saves the session that the next four use |
| [`send`](crates/tg-client/examples/send.rs) | `tg-client` | Sends a message, photo or file |
| [`dialogs`](crates/tg-client/examples/dialogs.rs) | `tg-client` | Lists chats, or a group's members |
| [`contacts`](crates/tg-client/examples/contacts.rs) | `tg-client` | Lists contacts, or searches people |
| [`updates`](crates/tg-client/examples/updates.rs) | `tg-client` | Prints updates as they arrive |
| [`echo_bot`](crates/tg-client/examples/echo_bot.rs) | `tg-client` | A bot over MTProto |
| [`echo`](crates/tg-bot/examples/echo.rs) | `tg-bot` | A bot over the Bot API |
| [`plugins`](crates/tg-bot/examples/plugins.rs) | `tg-bot` | Wizards, command menus, formatting, rate limits |

The `tg-client` ones need `TG_API_ID` and `TG_API_HASH`.

## FAQ

<details>
<summary><b>Bot API or MTProto: which one do I need?</b></summary>

The Bot API is an HTTPS service for bots only, and a token is all it takes. MTProto is what
Telegram's own apps speak: it works for user accounts as well as bots, does everything the
apps do, and needs an `api_id`.
</details>

<details>
<summary><b>Can I reuse a Telethon, Pyrogram or GramJS session?</b></summary>

Yes, with `SessionData::from_any_string`. Telegram Desktop's `tdata` folder can be read too.
See [sessions](crates/tg-client/README.md#sessions).
</details>

<details>
<summary><b>I come from grammY or Telegraf. Where are the plugins?</b></summary>

Built into `tg-bot`. See [what replaces what](crates/tg-bot/README.md#coming-from-grammy-or-telegraf).
</details>

<details>
<summary><b>Can my account be banned?</b></summary>

Telegram allows other clients, but limits and bans accounts that spam or abuse the API. Read
its [terms](https://core.telegram.org/api/terms) before you automate an account.
</details>

<details>
<summary><b>A method is missing. What now?</b></summary>

Every API function can be sent as a raw request:
`client.invoke(&tg_tl::functions::help::GetConfig {}).await?`.
</details>

<details>
<summary><b>Is it stable?</b></summary>

It is version 0.1, so names may still change. See the [changelog](CHANGELOG.md).
</details>

## All crates

| Crate | What it is |
|---|---|
| [`tg-client`](crates/tg-client/README.md) | Client for user accounts and bots, over MTProto |
| [`tg-bot`](crates/tg-bot/README.md) | The Bot API, with a bot framework |
| [`tg-mcp`](crates/tg-mcp/README.md) | MCP server for a user account |
| [`tg-mtproto`](crates/tg-mtproto/README.md) | The MTProto 2.0 protocol, without IO |
| [`tg-tl`](crates/tg-tl/README.md) | Every type and function of the Telegram API |
| [`tg-crypto`](crates/tg-crypto/README.md) | The cryptography that MTProto needs |
| [`tg-tl-gen`](crates/tg-tl-gen/README.md), [`tg-tl-parser`](crates/tg-tl-parser/README.md) | From Telegram's schema files to Rust code |

## Contributing

`cargo test --workspace --all-features` runs everything, without a network or an account.
Bug reports and pull requests are welcome in the
[issues](https://github.com/headria/tg/issues). Never paste a session, token or `api_hash`
there.

To move to a new API layer, replace the files in [`schema`](crates/tg-tl/schema) (from
[Telegram Desktop](https://github.com/telegramdesktop/tdesktop/tree/dev/Telegram/SourceFiles/mtproto/scheme));
for a new Bot API version, replace [`api.json`](crates/tg-bot/spec/api.json) (from
[telegram-bot-api-spec](https://github.com/PaulSonOfLars/telegram-bot-api-spec), MIT). Then
rebuild.

## License

[MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your option. An independent project,
not affiliated with Telegram.
