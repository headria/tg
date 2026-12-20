//! Obfuscated and padded framings, MTProxies, and SOCKS5 and HTTP proxies,
//! against a fake data centre.

mod common;

use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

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

/// What an `ee` proxy's front saw.
#[derive(Default)]
struct Front {
    /// The time in the hello, if it was signed with the key.
    hello_time: Option<u32>,
    /// Whether the hello named the domain.
    named: bool,
    /// The kinds of the records that came after the hello.
    records: Vec<u8>,
}

/// The front of an `ee` MTProxy, which checks a hello as such a proxy does
/// and answers it signed with `sign_with`, then passes what is inside the
/// records on to the fake data centre behind it, and wraps its answers.
async fn tls_front(
    key: [u8; 16],
    domain: &'static str,
    sign_with: [u8; 16],
    behind: SocketAddr,
) -> (SocketAddr, Arc<Mutex<Front>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let front: Arc<Mutex<Front>> = Arc::default();
    let log = front.clone();
    tokio::spawn(async move {
        let (mut client, _) = listener.accept().await.unwrap();
        let mut header = [0u8; 5];
        client.read_exact(&mut header).await.unwrap();
        assert_eq!(&header[..3], &[0x16, 0x03, 0x01]);
        let mut hello = header.to_vec();
        hello.resize(5 + u16::from_be_bytes([header[3], header[4]]) as usize, 0);
        client.read_exact(&mut hello[5..]).await.unwrap();

        let client_random: [u8; 32] = hello[11..43].try_into().unwrap();
        let mut unsigned = hello.clone();
        unsigned[11..43].fill(0);
        let signature = tg_crypto::hmac_sha256(&key, &[&unsigned]);
        if signature[..28] == client_random[..28] {
            let time: Vec<u8> = (28..32).map(|i| signature[i] ^ client_random[i]).collect();
            log.lock().unwrap().hello_time = Some(u32::from_le_bytes(time.try_into().unwrap()));
        }
        log.lock().unwrap().named = hello.windows(domain.len()).any(|w| w == domain.as_bytes());

        // ServerHello with the client's session id, ChangeCipherSpec, and
        // some data, signed over the client's random.
        let mut server_hello = vec![0x02, 0x00, 0x00, 0x46, 0x03, 0x03];
        server_hello.extend_from_slice(&[0; 32]);
        server_hello.extend_from_slice(&hello[43..76]);
        server_hello.extend_from_slice(&[0x13, 0x01, 0x00]);
        let mut answer = vec![0x16, 0x03, 0x03];
        answer.extend_from_slice(&(server_hello.len() as u16).to_be_bytes());
        answer.extend_from_slice(&server_hello);
        answer.extend_from_slice(&[0x14, 0x03, 0x03, 0x00, 0x01, 0x01, 0x17, 0x03, 0x03, 0x00, 0x20]);
        answer.extend_from_slice(&[0x5a; 32]);
        let signature = tg_crypto::hmac_sha256(&sign_with, &[&client_random, &answer]);
        answer[11..43].copy_from_slice(&signature);
        client.write_all(&answer).await.unwrap();

        let server = TcpStream::connect(behind).await.unwrap();
        let (mut client_read, mut client_write) = client.into_split();
        let (mut server_read, mut server_write) = server.into_split();
        let log = log.clone();
        tokio::spawn(async move {
            loop {
                let mut header = [0u8; 5];
                if client_read.read_exact(&mut header).await.is_err() {
                    return;
                }
                assert_eq!(&header[1..3], &[0x03, 0x03]);
                let mut body = vec![0u8; u16::from_be_bytes([header[3], header[4]]) as usize];
                client_read.read_exact(&mut body).await.unwrap();
                log.lock().unwrap().records.push(header[0]);
                if header[0] == 0x17 && server_write.write_all(&body).await.is_err() {
                    return;
                }
            }
        });
        let mut buffer = vec![0u8; 20_000];
        loop {
            let n = match server_read.read(&mut buffer).await {
                Ok(0) | Err(_) => return,
                Ok(n) => n,
            };
            // Split into small records, as a proxy may.
            for chunk in buffer[..n].chunks(100) {
                let mut record = vec![0x17, 0x03, 0x03];
                record.extend_from_slice(&(chunk.len() as u16).to_be_bytes());
                record.extend_from_slice(chunk);
                if client_write.write_all(&record).await.is_err() {
                    return;
                }
            }
        }
    });
    (address, front)
}

#[tokio::test]
async fn through_an_mtproxy_that_imitates_tls() {
    let key: [u8; 16] = core::array::from_fn(|i| (i as u8) * 0x11);
    let secret = "ee00112233445566778899aabbccddeeff7777772e6578616d706c652e6f7267";
    let dc = fake_dc().await;
    dc.state.lock().unwrap().proxy_secret = Some(key);
    let (front, seen) = tls_front(key, "www.example.org", key, dc.address).await;
    let mut config = common::config(&[]);
    config.proxy = Some(Proxy::mtproxy(front.to_string(), secret).unwrap());
    ask(config).await.unwrap();

    // Padded, as ee secrets ask, and for the data centre named inside.
    assert_eq!(framings(&dc), [(Framing::Padded, Some(2))]);
    let seen = seen.lock().unwrap();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as u32;
    let time = seen.hello_time.expect("a hello signed with the key");
    assert!(now.abs_diff(time) < 60, "{time} vs {now}");
    assert!(seen.named);
    assert_eq!(seen.records[0], 0x14);
    assert!(seen.records[1..].iter().all(|kind| *kind == 0x17));
}

#[tokio::test]
async fn an_answer_not_signed_with_the_secret_is_refused() {
    let key = [7u8; 16];
    let secret = "ee070707070707070707070707070707076578616d706c652e636f6d";
    let dc = fake_dc().await;
    dc.state.lock().unwrap().proxy_secret = Some(key);
    let (front, _) = tls_front(key, "example.com", [8; 16], dc.address).await;
    let mut config = common::config(&[]);
    config.proxy = Some(Proxy::mtproxy(front.to_string(), secret).unwrap());
    let error = ask(config).await.unwrap_err();
    assert!(
        matches!(&error, Error::Proxy(why) if why.contains("signed")),
        "{error:?}"
    );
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
