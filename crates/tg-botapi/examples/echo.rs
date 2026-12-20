//! A bot that repeats what it is sent, over the Bot API, with a button and
//! inline answers.
//!
//! ```sh
//! TG_BOT_TOKEN=123456:ABC-from-BotFather cargo run -p tg-botapi --example echo
//! ```
//!
//! Stop it with Ctrl-C.

use tg_botapi::dispatcher::{filters, Dispatcher};
use tg_botapi::types::{
    InlineKeyboardButton, InlineKeyboardMarkup, InlineQueryResult, InlineQueryResultArticle, InputTextMessageContent,
    Message,
};
use tg_botapi::Bot;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let token = std::env::var("TG_BOT_TOKEN").map_err(|_| "set TG_BOT_TOKEN")?;
    let bot = Bot::new(token);
    // Long polling and a webhook don't go together.
    bot.delete_webhook().await?;

    let dispatcher = Dispatcher::new()
        .on_message(filters::command(&["start"]), |ctx, message: Message| async move {
            let button = InlineKeyboardButton::new("Press me").callback_data("pressed");
            ctx.bot
                .send_message(&message, "Send me anything and I'll send it back.")
                .reply_markup(InlineKeyboardMarkup::new(vec![vec![button]]))
                .await?;
            Ok(())
        })
        .on_message(
            filters::private() & !filters::command(&["start"]),
            |ctx, message: Message| async move {
                // Anything at all, sent back as it came.
                ctx.bot
                    .copy_message(&message, &message, message.message_id)
                    .reply_parameters(message.reply())
                    .await?;
                Ok(())
            },
        )
        .on_callback_query(filters::data("pressed"), |ctx, query| async move {
            ctx.bot.answer_callback_query(query.id.clone()).text("Pressed!").await?;
            if let Some(message) = &query.message {
                ctx.bot
                    .edit_message_text("The button was pressed.")
                    .chat_id(message.chat())
                    .message_id(message.message_id())
                    .await?;
            }
            Ok(())
        })
        .on_inline_query(filters::all(), |ctx, query| async move {
            let text = if query.query.is_empty() {
                "…".to_owned()
            } else {
                query.query.clone()
            };
            let article = |id: &str, title: &str, text: String| -> InlineQueryResult {
                InlineQueryResultArticle::new(id, title, InputTextMessageContent::new(text)).into()
            };
            let results = vec![
                article("upper", "Shout it", text.to_uppercase()),
                article("lower", "Whisper it", text.to_lowercase()),
            ];
            ctx.bot
                .answer_inline_query(query.id.clone(), results)
                .cache_time(0)
                .await?;
            Ok(())
        });

    println!("running; stop with Ctrl-C");
    tokio::select! {
        result = dispatcher.run(bot) => result?,
        _ = tokio::signal::ctrl_c() => {}
    }
    Ok(())
}
