//! A bot that repeats what it is sent, with a button and inline answers,
//! written with the dispatcher.
//!
//! ```sh
//! export TG_API_ID=12345 TG_API_HASH=0123456789abcdef0123456789abcdef
//! export TG_BOT_TOKEN=123456:ABC-from-BotFather
//! cargo run -p tg-client --example echo_bot
//! ```
//!
//! The token is needed only the first time: the session is kept in
//! `bot.session` (or `--session PATH`), which then stands for the bot, so
//! keep it private. Also `--test`, and `--http` (needs `--features http`).

use tg_client::dispatcher::Dispatcher;
use tg_client::keyboard::{self, InlineButton};
use tg_client::{filters, CallbackAnswer, Client, Config, InlineAnswer, InlineArticle, InputMessage, Message};
use tg_client::{SessionData, TransportKind};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let flag = |name: &str| args.iter().any(|arg| arg == name);
    let value = |name: &str| args.iter().skip_while(|arg| *arg != name).nth(1).cloned();
    let path = value("--session").unwrap_or_else(|| "bot.session".into());

    let api_id = std::env::var("TG_API_ID").map_err(|_| "set TG_API_ID")?.parse()?;
    let api_hash = std::env::var("TG_API_HASH").map_err(|_| "set TG_API_HASH")?;
    let mut config = Config::new(api_id, api_hash);
    config.test_mode = flag("--test");
    if flag("--http") {
        config.transport = TransportKind::Http;
    }

    let client = Client::connect(config, SessionData::load(&path)?).await?;
    if !client.is_authorized().await? {
        let token = std::env::var("TG_BOT_TOKEN").map_err(|_| "set TG_BOT_TOKEN")?;
        client.bot_sign_in(&token).await?;
    }
    client.session().await.save(&path)?;
    println!("running; stop with Ctrl-C");

    let dispatcher = Dispatcher::new()
        .on_message(filters::command(&["start"]), |ctx, message: Message| async move {
            let buttons = keyboard::inline([vec![InlineButton::callback("Press me", "pressed")]]);
            let reply = InputMessage::text("Send me anything and I'll send it back.")
                .reply_to(message.id())
                .reply_markup(buttons);
            ctx.client.send_message(message.chat().unwrap(), reply).await?;
            Ok(())
        })
        .on_message(
            filters::private() & filters::incoming() & filters::text(),
            |ctx, message: Message| async move {
                let echo = InputMessage::text(message.text()).reply_to(message.id());
                ctx.client.send_message(message.chat().unwrap(), echo).await?;
                Ok(())
            },
        )
        .on_callback_query(filters::data("pressed"), |ctx, query| async move {
            query.answer(&ctx.client, CallbackAnswer::text("Pressed!")).await?;
            query.edit_message(&ctx.client, "The button was pressed.").await?;
            Ok(())
        })
        .on_inline_query(filters::all(), |ctx, query| async move {
            let text = if query.query.is_empty() { "…" } else { &query.query };
            let results = vec![
                InlineArticle::article("upper", "Shout it", text.to_uppercase()),
                InlineArticle::article("lower", "Whisper it", text.to_lowercase()),
            ];
            query.answer(&ctx.client, results, InlineAnswer::default()).await?;
            Ok(())
        });

    tokio::select! {
        result = dispatcher.run(client.clone()) => result?,
        _ = tokio::signal::ctrl_c() => {}
    }
    client.session().await.save(&path)?;
    Ok(())
}
