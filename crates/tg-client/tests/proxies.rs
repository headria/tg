//! Obfuscated and padded framings, MTProxies, and SOCKS5 and HTTP proxies,
//! against a fake data centre.

mod common;

use std::time::Duration;

use common::*;
use tg_client::proxy::Proxy;
use tg_client::{Client, Config, Error, TransportKind};
use tg_tl::{enums, functions};

async fn fake_dc() -> FakeDc {
    FakeDc::start(2, |call| {
        assert!(call.is::<functions::help::GetNearestDc>());
        vec![Action::Result(nearest_dc(2))]
    })
    .await
}

/// Connects with this configuration, and makes a request on it.
async fn ask(config: Config) -> Result<(), Error> {
    let client = Client::connect(config, session(2, &[2])).await?;
    let enums::NearestDc::NearestDc(nearest) = client.invoke(&functions::help::GetNearestDc {}).await?;
    assert_eq!(nearest.this_dc, 2);
    Ok(())
}

fn framings(dc: &FakeDc) -> Vec<(Framing, Option<i16>)> {
    dc.state.lock().unwrap().framings.clone()
}

#[tokio::test]
async fn obfuscated_framings() {
    for (kind, framing) in [
        (TransportKind::Abridged, Framing::Abridged),
        (TransportKind::Intermediate, Framing::Intermediate),
        (TransportKind::PaddedIntermediate, Framing::Padded),
    ] {
        let dc = fake_dc().await;
        let mut config = common::config(&[(2, &dc)]);
        config.transport = kind;
        config.obfuscate = true;
        ask(config).await.unwrap();
        assert_eq!(framings(&dc), [(framing, Some(2))], "{kind:?}");
    }

    // Padding works without the obfuscation too.
    let dc = fake_dc().await;
    let mut config = common::config(&[(2, &dc)]);
    config.transport = TransportKind::PaddedIntermediate;
    ask(config).await.unwrap();
    assert_eq!(framings(&dc), [(Framing::Padded, None)]);

    // The full framing has no tag to obfuscate with.
    let dc = fake_dc().await;
    let mut config = common::config(&[(2, &dc)]);
    config.transport = TransportKind::Full;
    config.obfuscate = true;
    assert!(matches!(ask(config).await, Err(Error::TransportUnavailable(_))));
}

#[tokio::test]
async fn through_an_mtproxy() {
    const SECRET: &str = "00112233445566778899aabbccddeeff";
    for (secret, framing) in [
        (SECRET.to_owned(), Framing::Intermediate),
        (format!("dd{SECRET}"), Framing::Padded),
    ] {
        // The fake is the proxy: it takes the secret, and the stream names
        // the data centre that it is for.
        let dc = fake_dc().await;
        dc.state.lock().unwrap().proxy_secret = Some(core::array::from_fn(|i| (i as u8) * 0x11));
        let mut config = common::config(&[]);
        config.transport = TransportKind::Intermediate;
        config.proxy = Some(Proxy::mtproxy(dc.address.to_string(), &secret).unwrap());
        ask(config).await.unwrap();
        assert_eq!(framings(&dc), [(framing, Some(2))]);
        // And Telegram hears which proxy it was.
        let init = dc.calls()[0].init.clone().unwrap();
        assert_eq!(init.proxy, Some(("127.0.0.1".to_owned(), i32::from(dc.address.port()))));
    }

    // A proxy with another secret can't read the stream, and hangs up.
    let dc = fake_dc().await;
    dc.state.lock().unwrap().proxy_secret = Some([9; 16]);
    let mut config = common::config(&[]);
    config.proxy = Some(Proxy::mtproxy(dc.address.to_string(), SECRET).unwrap());
    config.connect_timeout = Duration::from_secs(1);
    assert!(ask(config).await.is_err());
    assert!(dc.calls().is_empty());
}

#[tokio::test]
async fn through_socks5() {
    let dc = fake_dc().await;
    let proxy = FakeProxy::socks5(Some(("me", "secret"))).await;
    let mut config = common::config(&[(2, &dc)]);
    config.proxy = Some(Proxy::socks5(proxy.address.to_string()).with_login("me", "secret"));
    ask(config).await.unwrap();
    assert_eq!(*proxy.targets.lock().unwrap(), [dc.address]);

    let open = FakeProxy::socks5(None).await;
    let mut config = common::config(&[(2, &dc)]);
    config.proxy = Some(Proxy::from_url(&format!("socks5://{}", open.address)).unwrap());
    ask(config).await.unwrap();

    let mut config = common::config(&[(2, &dc)]);
    config.proxy = Some(Proxy::socks5(proxy.address.to_string()).with_login("me", "wrong"));
    let error = ask(config).await.unwrap_err();
    assert!(error.to_string().contains("username and password"), "{error}");
}

#[tokio::test]
async fn through_an_http_proxy() {
    let dc = fake_dc().await;
    let proxy = FakeProxy::http(Some(("me", "secret"))).await;
    let mut config = common::config(&[(2, &dc)]);
    config.transport = TransportKind::Intermediate;
    config.obfuscate = true;
    config.proxy = Some(Proxy::from_url(&format!("http://me:secret@{}", proxy.address)).unwrap());
    ask(config).await.unwrap();
    assert_eq!(*proxy.targets.lock().unwrap(), [dc.address]);
    // Obfuscated inside the proxy's tunnel.
    assert_eq!(framings(&dc), [(Framing::Intermediate, Some(2))]);

    let mut config = common::config(&[(2, &dc)]);
    config.proxy = Some(Proxy::http(proxy.address.to_string()));
    let error = ask(config).await.unwrap_err();
    assert!(error.to_string().contains("407"), "{error}");
}
