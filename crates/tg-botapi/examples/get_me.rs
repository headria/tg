//! Asks the Bot API who the bot is.
//!
//! ```sh
//! TG_BOT_TOKEN=123456:ABC-from-BotFather cargo run -p tg-botapi --example get_me
//! ```
//!
//! Without a real token the Bot API answers 401, which still shows that the
//! requests get through. Add `-- --test` for the test environment.

use tg_botapi::{methods, Bot};

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let token = std::env::var("TG_BOT_TOKEN").unwrap_or_else(|_| "1:not-a-token".into());
    let test = std::env::args().any(|arg| arg == "--test");
    let bot = Bot::builder(token).test_environment(test).build();
    println!("{}", methods::VERSION);
    match bot.get_me().await {
        Ok(me) => println!(
            "@{} ({}), id {}, inline: {}",
            me.username.unwrap_or_default(),
            me.first_name,
            me.id,
            me.supports_inline_queries
        ),
        Err(error) => println!("{error}"),
    }
    Ok(())
}
