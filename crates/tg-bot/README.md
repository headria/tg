# tg-bot: Telegram Bot API for Rust

An async **Telegram bot framework**: every type and method of Bot API 10.5, with a
dispatcher, sessions, conversations, menus and webhooks built in. Part of
[tg](https://github.com/headria/tg).

[First bot](#first-bot) · [Requests](#requests) · [Keyboards](#keyboards) ·
[Sessions](#sessions) · [Conversations](#conversations) · [Menus](#menus) ·
[Webhooks](#webhooks) · [Web Apps](#web-apps) · [Streaming](#streamed-replies) ·
[From grammY or Telegraf](#coming-from-grammy-or-telegraf)

```toml
[dependencies]
tg-bot = { git = "https://github.com/headria/tg" }
tokio = { version = "1", features = ["full"] }
```

| Feature | Adds |
|---|---|
| `sqlite` | Sessions in an SQLite database |
| `regex` | The `filters::regex` filter |
| `ed25519` | Web App data checked without the bot's token |

## First bot

Get a token from [@BotFather](https://t.me/BotFather), then:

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

The first handler whose filter matches gets the update. Filters combine with `&`, `|` and
`!`.

## Requests

Each Bot API method is a function that takes the required parameters. The optional ones are
set before `.await`:

```rust,no_run
# async fn example(bot: tg_bot::Bot, chat_id: i64) -> Result<(), tg_bot::Error> {
use tg_bot::{InputFile, ParseMode};

bot.send_message(chat_id, "<b>Hello</b>").parse_mode(ParseMode::Html).await?;
bot.send_photo(chat_id, InputFile::path("cat.jpg")).caption("A cat").await?;
# Ok(())
# }
```

Settings for the whole bot go through `Bot::builder`: a default parse mode, a throttle that
keeps to Telegram's limits, retries, a Bot API server of your own, and hooks on every
request.

## Keyboards

```rust,no_run
# async fn example(bot: tg_bot::Bot, chat_id: i64) -> Result<(), tg_bot::Error> {
use tg_bot::types::{InlineKeyboardButton, InlineKeyboardMarkup};

let yes = InlineKeyboardButton::new("Yes").callback_data("yes");
let no = InlineKeyboardButton::new("No").callback_data("no");
bot.send_message(chat_id, "Sure?")
    .reply_markup(InlineKeyboardMarkup::new(vec![vec![yes, no]]))
    .await?;
# Ok(())
# }
```

Handle the presses with `.on_callback_query(filters::data("yes"), …)`.

## Sessions

Data kept per chat, per user or by your own key, in memory, files, SQLite or a storage of
your own:

```rust,no_run
use tg_bot::dispatcher::{filters, Dispatcher};
use tg_bot::session::{MemoryStorage, Sessions};
use tg_bot::types::Message;

#[derive(Clone, Default)]
struct Counter {
    messages: u32,
}

let sessions = Sessions::new(MemoryStorage::new(), Counter::default);
Dispatcher::new().on_message(filters::text(), move |ctx, message: Message| {
    let sessions = sessions.clone();
    async move {
        let mut session = sessions.get(&message).await?;
        session.messages += 1;
        let text = format!("{} messages so far", session.messages);
        session.save().await?;
        ctx.bot.send_message(&message, text).await?;
        Ok(())
    }
});
```

## Conversations

Ask, then wait for the answer in the same handler:

```rust,no_run
use std::time::Duration;
use tg_bot::conversation::Conversations;
use tg_bot::dispatcher::{filters, Dispatcher};
use tg_bot::types::Message;

let conversations = Conversations::new();
let talk = conversations.clone();
Dispatcher::new()
    .conversations(&conversations)
    .on_message(filters::command(&["order"]), move |ctx, message: Message| {
        let talk = talk.clone();
        async move {
            let answer = talk.next_message(message.chat.id).timeout(Duration::from_secs(60));
            ctx.bot.send_message(&message, "What would you like?").await?;
            if let Ok(answer) = answer.await {
                let text = format!("One {}, coming up", answer.text.unwrap_or_default());
                ctx.bot.send_message(&message, text).await?;
            }
            Ok(())
        }
    });
```

For steps that go on after a restart, use the wizards in `scenes`, as the
[`plugins`](https://github.com/headria/tg/blob/main/crates/tg-bot/examples/plugins.rs)
example does.

## Menus

Keyboards whose buttons run their own code and lead from one menu to another:

```rust,no_run
use tg_bot::dispatcher::{filters, Dispatcher};
use tg_bot::menu::{Menu, Menus};
use tg_bot::types::Message;

let menus = Menus::new()
    .menu(
        Menu::new("main")
            .text("Say hello", |press| async move {
                press.answer("Hello!").await?;
                Ok(())
            })
            .submenu("More ›", "more"),
    )
    .menu(Menu::new("more").url("Website", "https://example.com").row().back("‹ Back"));

let shown = menus.clone();
Dispatcher::new()
    .menus(&menus)
    .on_message(filters::command(&["menu"]), move |ctx, message: Message| {
        let markup = shown.markup("main", message.chat.id);
        async move {
            ctx.bot.send_message(&message, "Menu").reply_markup(markup).await?;
            Ok(())
        }
    });
```

## Webhooks

`Dispatcher::run_webhook` serves them itself, and checks the path and the secret. In a web
framework you already have, check and read each post with `webhook::parse`:

```rust,no_run
# async fn example(bot: tg_bot::Bot, header: Option<&str>, body: &[u8]) -> Result<(), Box<dyn std::error::Error>> {
bot.set_webhook("https://example.com/bot").secret_token("a-long-random-secret").await?;

// For each POST, with its X-Telegram-Bot-Api-Secret-Token header:
let update = tg_bot::webhook::parse(body, header, "a-long-random-secret")?;
# Ok(())
# }
```

## Web Apps

Check that `initData` really comes from Telegram before trusting it:

```rust
use std::time::Duration;
use tg_bot::web_app;

# let (init_data, token) = ("auth_date=1&hash=00", "123:ABC");
match web_app::check(init_data, token, Some(Duration::from_secs(86_400))) {
    Ok(data) => println!("user {:?}", data.user().map(|user| user.id)),
    Err(why) => println!("not from Telegram: {why}"),
}
```

`web_app::check_login` does the same for the Login Widget.

## Streamed replies

Show an answer while it is being written, such as a language model's:

```rust,no_run
# async fn example(bot: tg_bot::Bot, chat_id: i64) -> Result<(), tg_bot::Error> {
use tg_bot::stream::Reply;

let mut reply = Reply::new(&bot, chat_id);
reply.thinking().await?;
for piece in ["Once ", "upon ", "a time…"] {
    reply.push(piece).await?;
}
reply.finish().await?;
# Ok(())
# }
```

## Coming from grammY or Telegraf

| There | Here |
|---|---|
| `session`, `enhanceStorage` | `session::Sessions`, `session::Enhanced` |
| grammY conversations | `conversation::Conversations` |
| Telegraf scenes, `WizardScene` | `scenes::Scenes`, `scenes::Wizard` |
| grammY menu | `menu::Menus` |
| grammY commands | `commands::CommandGroup` |
| grammY i18n (Fluent) | `i18n::I18n` |
| grammY router | `dispatcher::Router` |
| grammY ratelimiter | `Dispatcher::rate_limit` |
| grammY transformer-throttler | `BotBuilder::throttle` |
| grammY hydrate | `hydrate` |
| grammY parse-mode `fmt` | `fmt` |
| grammY auto-chat-action | `send_with_action`, `keep_chat_action` |
| grammY chat-members | `members` |
| grammY stateless-question | `question::Question` |
| grammY callback-data | `callback_data::CallbackData` |
| grammY stream | `stream::Reply` |
| Media group plugins | `Dispatcher::on_media_group` |
| API transformers | `BotBuilder::transform`, `BotBuilder::observe` |

## License

MIT or Apache-2.0, at your option. Not affiliated with Telegram.
