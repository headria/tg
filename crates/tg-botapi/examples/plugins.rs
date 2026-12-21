//! A bot that takes orders, to show the plugins together: a command menu
//! in two languages, a wizard that survives restarts, formatted answers,
//! "typing…" while it thinks, a rate limit, and a log of every request.
//!
//! ```sh
//! TG_BOT_TOKEN=123456:ABC-from-BotFather cargo run -p tg-botapi --example plugins
//! ```
//!
//! Send /order (or /bestellen). Stop it with Ctrl-C.

use std::time::Duration;

use tg_botapi::commands::{CommandGroup, MenuCommand};
use tg_botapi::dispatcher::Dispatcher;
use tg_botapi::fmt::{bold, italic, Text};
use tg_botapi::ratelimit::RateLimiter;
use tg_botapi::scenes::{Scenes, Wizard};
use tg_botapi::session::{Enhanced, FileStorage};
use tg_botapi::types::Message;
use tg_botapi::Bot;

fn order() -> Wizard {
    Wizard::new("order")
        .step(|step, update| async move {
            let chat = step.chat_id(&update).ok_or("no chat")?;
            step.bot().send_text(chat, "What would you like?").await?;
            step.next();
            Ok(())
        })
        .step(|step, update| async move {
            let chat = step.chat_id(&update).ok_or("no chat")?;
            let Some(dish) = update.message.and_then(|message| message.text) else {
                step.bot().send_text(chat, "Please write it out.").await?;
                return Ok(());
            };
            step.set("dish", &dish)?;
            step.bot().send_text(chat, "How many?").await?;
            step.next();
            Ok(())
        })
        .step(|step, update| async move {
            let chat = step.chat_id(&update).ok_or("no chat")?;
            let count = update
                .message
                .and_then(|message| message.text?.trim().parse::<u32>().ok());
            let Some(count) = count.filter(|count| *count > 0) else {
                step.bot().send_text(chat, "A number, please.").await?;
                return Ok(());
            };
            let dish: String = step.get("dish").unwrap_or_default();
            // "Typing…" while the kitchen is asked.
            let typing = step.bot().keep_chat_action(chat, "typing");
            tokio::time::sleep(Duration::from_secs(2)).await;
            drop(typing);
            let answer = Text::from("Coming up: ") + bold(format!("{count} × {dish}")) + "\n" + italic("Thank you!");
            step.bot().send_text(chat, answer).await?;
            step.leave();
            Ok(())
        })
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let token = std::env::var("TG_BOT_TOKEN").map_err(|_| "set TG_BOT_TOKEN")?;
    let bot = Bot::builder(token)
        .observe(|call| {
            let outcome = if call.result.is_ok() { "ok" } else { "failed" };
            println!("{} {outcome} in {:?}", call.method, call.elapsed);
        })
        .build();
    bot.delete_webhook().await?;

    let commands = CommandGroup::new()
        .command(MenuCommand::new("order", "Order something").localize("de", "bestellen", "Etwas bestellen"))
        .command(MenuCommand::new("cancel", "Stop ordering").localize("de", "abbrechen", "Bestellung abbrechen"));
    // Where each user is in the wizard, kept on disk for a day.
    let storage = Enhanced::new(FileStorage::new("orders")).time_to_live(Duration::from_secs(24 * 60 * 60));
    let scenes = Scenes::new(storage).wizard(order());

    let (ordering, cancelling) = (scenes.clone(), scenes.clone());
    let dispatcher = Dispatcher::new()
        .command_group(commands.clone())
        .rate_limit(RateLimiter::new(5, Duration::from_secs(10)))
        // /cancel goes before the wizards, which would take it otherwise.
        .group(i32::MIN)
        .on_message(commands.filter("cancel"), move |ctx, message: Message| {
            let scenes = cancelling.clone();
            async move {
                scenes.leave(&ctx, &message).await?;
                ctx.bot.send_text(&message, "Cancelled.").await?;
                Ok(())
            }
        })
        .group(0)
        .scenes(&scenes)
        .on_message(commands.filter("order"), move |ctx, message: Message| {
            let scenes = ordering.clone();
            async move { scenes.enter(&ctx, message, "order").await }
        })
        .on_message(commands.not_found(), move |ctx, message: Message| {
            let commands = commands.clone();
            async move {
                let typed = message.text.clone().unwrap_or_default();
                let language = message.from.as_ref().and_then(|user| user.language_code.clone());
                let answer = match commands.suggest(&typed, language.as_deref()) {
                    Some(name) => Text::from("Did you mean ") + bold(format!("/{name}")) + "?",
                    None => Text::from("I don't know that command."),
                };
                ctx.bot.send_text(&message, answer).await?;
                Ok(())
            }
        });

    println!("running; stop with Ctrl-C");
    tokio::select! {
        result = dispatcher.run(bot) => result?,
        _ = tokio::signal::ctrl_c() => {}
    }
    Ok(())
}
