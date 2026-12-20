//! Connects to Telegram and asks for the server's configuration.
//!
//! ```sh
//! TG_API_ID=12345 cargo run -p tg-client --example get_config --features http
//! ```
//!
//! Flags: `--prod` for the production servers (the test servers otherwise),
//! `--tcp` for a TCP connection (HTTPS otherwise, which also works on
//! networks that let nothing else out), `--idle SECONDS` to stay connected
//! that long and then ask again, which shows that an idle connection is kept,
//! `--obfuscate` to hide a TCP connection behind obfuscation, and `--proxy URL`
//! to connect through a proxy (`socks5://…`, `http://…`, or an MTProxy link).
//!
//! No account is needed, but the server only answers an application that it
//! knows: without a real `TG_API_ID` from <https://my.telegram.org>, every
//! request fails with `CONNECTION_API_ID_INVALID`. That failure still shows that the
//! connection, the key exchange and the encrypted session work.
//!
//! The key is thrown away.

use std::time::{Duration, Instant};

use tg_client::{Client, Config, Error, SessionData, TransportKind};
use tg_tl::{enums, functions};

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let production = std::env::args().any(|arg| arg == "--prod");
    let tcp = std::env::args().any(|arg| arg == "--tcp");
    let idle = match std::env::args().skip_while(|arg| arg != "--idle").nth(1) {
        Some(seconds) => Some(Duration::from_secs(seconds.parse()?)),
        None => None,
    };
    let obfuscate = std::env::args().any(|arg| arg == "--obfuscate");
    let proxy = match std::env::args().skip_while(|arg| arg != "--proxy").nth(1) {
        Some(url) => Some(tg_client::proxy::Proxy::from_url(&url)?),
        None => None,
    };
    let api_id = match std::env::var("TG_API_ID") {
        Ok(value) => value.parse()?,
        Err(_) => {
            println!("TG_API_ID is not set, so expect CONNECTION_API_ID_INVALID");
            0
        }
    };

    let mut config = Config::new(api_id, std::env::var("TG_API_HASH").unwrap_or_default());
    config.test_mode = !production;
    config.obfuscate = obfuscate;
    // An MTProxy only carries TCP.
    let tcp = tcp || obfuscate || matches!(proxy, Some(tg_client::proxy::Proxy::MtProxy { .. }));
    config.proxy = proxy;
    config.transport = if tcp {
        TransportKind::Abridged
    } else {
        TransportKind::Http
    };
    println!(
        "connecting to {} DC {} over {:?}",
        if production { "production" } else { "test" },
        config.dc_id,
        config.transport
    );

    let started = Instant::now();
    let client = Client::connect(config, SessionData::default()).await?;
    println!("connected, with a new authorization key, in {:?}", started.elapsed());

    let started = Instant::now();
    let (nearest, server_config) = tokio::join!(
        client.invoke(&functions::help::GetNearestDc {}),
        client.invoke(&functions::help::GetConfig {}),
    );
    println!("both requests answered in {:?}", started.elapsed());

    match nearest {
        Ok(enums::NearestDc::NearestDc(dc)) => {
            println!(
                "help.getNearestDc: country {}, this is DC {}, the nearest is DC {}",
                dc.country, dc.this_dc, dc.nearest_dc
            );
        }
        Err(Error::Rpc(error)) => println!("help.getNearestDc: {error}"),
        Err(error) => return Err(error.into()),
    }
    match server_config {
        Ok(enums::Config::Config(server)) => {
            println!(
                "help.getConfig: this is DC {}, {} addresses, test mode {}",
                server.this_dc,
                server.dc_options.len(),
                server.test_mode
            );
        }
        Err(Error::Rpc(error)) => println!("help.getConfig: {error}"),
        Err(error) => return Err(error.into()),
    }

    // The keys that CDN data centres sign their key exchange with. Only a
    // signed-in account may ask, so expect AUTH_KEY_UNREGISTERED here.
    match client.invoke(&functions::help::GetCdnConfig {}).await {
        Ok(enums::CdnConfig::CdnConfig(cdn)) => {
            let read = cdn
                .public_keys
                .iter()
                .filter(|enums::CdnPublicKey::CdnPublicKey(key)| {
                    tg_crypto::rsa::PublicKey::from_pem(&key.public_key).is_some()
                })
                .count();
            println!("help.getCdnConfig: {} CDN keys, {read} read", cdn.public_keys.len());
        }
        Err(Error::Rpc(error)) => println!("help.getCdnConfig: {error}"),
        Err(error) => return Err(error.into()),
    }

    if let Some(idle) = idle {
        println!("idle for {idle:?}");
        tokio::time::sleep(idle).await;
        let started = Instant::now();
        match client.invoke(&functions::help::GetNearestDc {}).await {
            Ok(_) => println!("help.getNearestDc after the pause: answered in {:?}", started.elapsed()),
            Err(Error::Rpc(error)) => {
                println!("help.getNearestDc after the pause: {error}, in {:?}", started.elapsed())
            }
            Err(error) => return Err(error.into()),
        }
    }
    Ok(())
}
