//! `tg-mcp`: a Model Context Protocol server for a Telegram user account.
//!
//! ```sh
//! export TG_API_ID=12345 TG_API_HASH=0123456789abcdef0123456789abcdef
//! tg-mcp login --session ~/.tg-mcp.session    # once, in a terminal
//! tg-mcp --session ~/.tg-mcp.session          # what the AI app runs
//! tg-mcp --session ~/.tg-mcp.session --allow-write
//! ```
//!
//! Flags: `--session PATH` (or `TG_SESSION`; `tg-mcp.session` by default),
//! `--allow-write` (or `TG_MCP_ALLOW_WRITE=1`) for the tools that send,
//! edit, delete, forward and mark as read, `--http` for MTProto over
//! HTTPS, `--test` for Telegram's test servers.
//!
//! Standard output carries the protocol; everything else goes to
//! standard error. The session file can act as the account: keep it private.

use std::io::{self, BufRead, Write};
use std::sync::Arc;

use tg_client::storage::FileStorage;
use tg_client::{Client, Config, PasswordToken, SignInError, TransportKind};
use tg_mcp::{Server, TelegramAccount};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

type BoxError = Box<dyn std::error::Error>;

struct Options {
    login: bool,
    session: String,
    allow_write: bool,
    http: bool,
    test: bool,
}

fn options() -> Result<Options, BoxError> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut options = Options {
        login: false,
        session: std::env::var("TG_SESSION").unwrap_or_else(|_| "tg-mcp.session".into()),
        allow_write: std::env::var("TG_MCP_ALLOW_WRITE").is_ok_and(|value| value == "1" || value == "true"),
        http: std::env::var("TG_TRANSPORT").is_ok_and(|value| value == "http"),
        test: false,
    };
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "login" => options.login = true,
            "serve" => {}
            "--session" => options.session = args.next().ok_or("--session needs a path")?,
            "--allow-write" => options.allow_write = true,
            "--http" => options.http = true,
            "--test" => options.test = true,
            "-h" | "--help" => {
                eprintln!(
                    "usage: tg-mcp [login] [--session PATH] [--allow-write] [--http] [--test]\n\
                     with TG_API_ID and TG_API_HASH set; sign in once with `tg-mcp login`"
                );
                std::process::exit(0);
            }
            other => return Err(format!("unknown argument {other}; see --help").into()),
        }
    }
    Ok(options)
}

fn config(options: &Options) -> Result<Config, BoxError> {
    let api_id = std::env::var("TG_API_ID").map_err(|_| "set TG_API_ID")?.parse()?;
    let api_hash = std::env::var("TG_API_HASH").map_err(|_| "set TG_API_HASH")?;
    let mut config = Config::new(api_id, api_hash);
    config.test_mode = options.test;
    if options.http {
        config.transport = TransportKind::Http;
    }
    Ok(config)
}

#[tokio::main(flavor = "current_thread")]
async fn main() {
    if let Err(error) = run().await {
        eprintln!("tg-mcp: {error}");
        std::process::exit(1);
    }
}

async fn run() -> Result<(), BoxError> {
    let options = options()?;
    let storage = Arc::new(FileStorage::new(&options.session));
    let client = Client::connect_with(config(&options)?, storage).await?;
    if options.login {
        return login(&client).await;
    }
    if !client.is_authorized().await? {
        return Err(format!("{} isn't signed in; run `tg-mcp login` first", options.session).into());
    }
    eprintln!(
        "tg-mcp: serving {} on standard input and output{}",
        options.session,
        if options.allow_write {
            ", writing allowed"
        } else {
            ", reading only"
        }
    );
    let server = Server::new(TelegramAccount::new(client), options.allow_write);
    let mut lines = BufReader::new(tokio::io::stdin()).lines();
    let mut stdout = tokio::io::stdout();
    while let Some(line) = lines.next_line().await? {
        if line.trim().is_empty() {
            continue;
        }
        if let Some(answer) = server.handle_line(&line).await {
            stdout.write_all(answer.as_bytes()).await?;
            stdout.write_all(b"\n").await?;
            stdout.flush().await?;
        }
    }
    Ok(())
}

fn prompt(question: &str) -> io::Result<String> {
    eprint!("{question}");
    io::stderr().flush()?;
    let mut line = String::new();
    io::stdin().lock().read_line(&mut line)?;
    Ok(line.trim().to_owned())
}

async fn check_password(client: &Client, password: PasswordToken) -> Result<tg_tl::enums::User, BoxError> {
    let hint = password.hint().unwrap_or("none").to_owned();
    loop {
        let secret = prompt(&format!(
            "two-step verification password (hint: {hint}; it shows as typed): "
        ))?;
        match client.check_password(password.clone(), secret).await {
            Ok(user) => return Ok(user),
            Err(SignInError::InvalidPassword) => eprintln!("that password is wrong"),
            Err(error) => return Err(error.into()),
        }
    }
}

/// Signs in by phone number, in the terminal. The session is saved as it changes.
async fn login(client: &Client) -> Result<(), BoxError> {
    if client.is_authorized().await? {
        eprintln!("already signed in");
        return Ok(());
    }
    let phone = prompt("phone number, in international format: ")?;
    let token = client.request_login_code(&phone).await?;
    loop {
        let code = prompt("the code Telegram sent: ")?;
        match client.sign_in(&token, &code).await {
            Ok(_) => break,
            Err(SignInError::InvalidCode) => eprintln!("that code is wrong"),
            Err(SignInError::PasswordRequired(password)) => {
                check_password(client, password).await?;
                break;
            }
            Err(SignInError::SignUpRequired(_)) => return Err("this number has no Telegram account".into()),
            Err(error) => return Err(error.into()),
        }
    }
    eprintln!("signed in; the AI app can now start tg-mcp with this session");
    Ok(())
}
