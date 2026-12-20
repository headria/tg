//! Creates an authorization key with a Telegram data centre and makes a few
//! encrypted requests, over a blocking socket.
//!
//! ```sh
//! cargo run -p tg-mtproto --example handshake             # test DC 2, over TCP
//! cargo run -p tg-mtproto --example handshake -- --prod   # production DC 2
//! cargo run -p tg-mtproto --example handshake -- --https  # over HTTPS, through `curl`
//! ```
//!
//! No account or API credentials are needed. The key is thrown away.
//!
//! `--https` is for networks that only let HTTPS out, such as a sandbox behind
//! a proxy. It posts each packet to Telegram's web endpoint by running `curl`,
//! which already knows the machine's proxy and certificates. It is a stopgap
//! until the library has an HTTP transport of its own.

use std::error::Error;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use tg_mtproto::mtp::{Event, Mtp};
use tg_mtproto::transport::{Intermediate, Transport};
use tg_mtproto::{authentication, plain, MsgIdGenerator};
use tg_tl::mtproto::{enums, functions, types};
use tg_tl::{Deserializable, Serializable};

/// A way to exchange packets with a data centre.
enum Connection {
    Tcp {
        stream: TcpStream,
        transport: Intermediate,
        incoming: Vec<u8>,
    },
    /// Each packet is the body of a POST, and the response's body is the
    /// server's packet, so nothing arrives unless something was sent.
    Https {
        url: &'static str,
        pending: Option<Vec<u8>>,
    },
}

impl Connection {
    fn send(&mut self, payload: &[u8]) -> Result<(), Box<dyn Error>> {
        match self {
            Self::Tcp { stream, transport, .. } => {
                let mut wire = Vec::with_capacity(payload.len() + 8);
                transport.pack(payload, &mut wire);
                stream.write_all(&wire)?;
            }
            Self::Https { pending, .. } => *pending = Some(payload.to_vec()),
        }
        Ok(())
    }

    /// Whether the server has to be asked before it answers: over HTTP, when
    /// no request is waiting to be posted.
    fn needs_polling(&self) -> bool {
        matches!(self, Self::Https { pending: None, .. })
    }

    fn receive(&mut self) -> Result<Vec<u8>, Box<dyn Error>> {
        match self {
            Self::Tcp {
                stream,
                transport,
                incoming,
            } => loop {
                if let Some(unpacked) = transport.unpack(incoming)? {
                    let payload = incoming[unpacked.payload].to_vec();
                    incoming.drain(..unpacked.consumed);
                    return Ok(payload);
                }
                let mut chunk = [0u8; 4096];
                let read = stream.read(&mut chunk)?;
                if read == 0 {
                    return Err("the server closed the connection".into());
                }
                incoming.extend_from_slice(&chunk[..read]);
            },
            Self::Https { url, pending } => {
                let payload = pending
                    .take()
                    .ok_or("nothing was sent, so there is nothing to receive")?;
                let mut curl = Command::new("curl")
                    .args([
                        "--silent",
                        "--show-error",
                        "--fail",
                        "--max-time",
                        "30",
                        "--request",
                        "POST",
                    ])
                    .args([
                        "--header",
                        "Content-Type: application/octet-stream",
                        "--data-binary",
                        "@-",
                        url,
                    ])
                    .stdin(Stdio::piped())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped())
                    .spawn()?;
                curl.stdin.take().expect("stdin is piped").write_all(&payload)?;
                let output = curl.wait_with_output()?;
                if !output.status.success() {
                    return Err(format!("curl failed: {}", String::from_utf8_lossy(&output.stderr).trim()).into());
                }
                Ok(output.stdout)
            }
        }
    }
}

fn main() -> Result<(), Box<dyn Error>> {
    let production = std::env::args().any(|arg| arg == "--prod");
    let https = std::env::args().any(|arg| arg == "--https");
    let (address, url, dc) = if production {
        ("149.154.167.51:443", "https://venus.web.telegram.org/apiw1", 2)
    } else {
        (
            "149.154.167.40:443",
            "https://venus.web.telegram.org/apiw_test1",
            10_000 + 2,
        )
    };
    let name = if production { "production" } else { "test" };

    let mut connection = if https {
        println!("posting to {url} ({name} DC 2)");
        Connection::Https { url, pending: None }
    } else {
        println!("connecting to {address} ({name} DC 2)");
        let stream = TcpStream::connect_timeout(&address.parse()?, Duration::from_secs(10))?;
        stream.set_read_timeout(Some(Duration::from_secs(15)))?;
        stream.set_nodelay(true)?;
        Connection::Tcp {
            stream,
            transport: Intermediate::new(),
            incoming: Vec::new(),
        }
    };

    let started = Instant::now();
    let mut msg_ids = MsgIdGenerator::new(0);

    let (request, state) = authentication::step1();
    connection.send(&plain::pack(msg_ids.generate(), &request))?;
    let response = connection.receive()?;
    println!("1/3 server sent its challenge");

    let (request, state) = authentication::step2(state, plain::unpack(&response)?, dc)?;
    connection.send(&plain::pack(msg_ids.generate(), &request))?;
    let response = connection.receive()?;
    println!("2/3 server accepted the factors and sent its Diffie-Hellman parameters");

    let (request, state) = authentication::step3(state, plain::unpack(&response)?)?;
    connection.send(&plain::pack(msg_ids.generate(), &request))?;
    let response = connection.receive()?;
    let finished = authentication::finish(state, plain::unpack(&response)?)?;
    println!("3/3 server confirmed the key");
    println!(
        "authorization key created in {:?}: {:?}, clock offset {}s",
        started.elapsed(),
        finished.auth_key,
        finished.time_offset
    );

    // Three requests in one container: two that the protocol itself answers,
    // and an API call. The API call fails, since this connection never said
    // which application it is, and that failure is a real `rpc_error`.
    let mut mtp = Mtp::new(finished.auth_key, finished.first_salt, finished.time_offset);
    let ping_id = i64::from_le_bytes(tg_crypto::random_array());
    let ping = mtp.enqueue_request(&functions::Ping { ping_id });
    let salts = mtp.enqueue_request(&functions::GetFutureSalts { num: 3 });
    let nearest = mtp.enqueue_request(&tg_tl::functions::help::GetNearestDc {});
    println!("queued a ping, a request for future salts, and help.getNearestDc");

    let mut rounds = 0;
    while mtp.pending_requests() > 0 {
        rounds += 1;
        if rounds > 20 {
            return Err("the server didn't answer every request".into());
        }
        match mtp.poll_outgoing() {
            Some(packet) => connection.send(&packet)?,
            // Over HTTP the server holds what it has until the next request,
            // so ask it to answer within a few seconds.
            None if connection.needs_polling() => {
                let wait: enums::HttpWait = types::HttpWait {
                    max_delay: 0,
                    wait_after: 0,
                    max_wait: 5000,
                }
                .into();
                let packet = mtp.encrypt_service(&wait.to_bytes());
                connection.send(&packet)?;
            }
            None => {}
        }

        for event in mtp.process(&connection.receive()?)? {
            match event {
                Event::NewSession => println!("  server created a new session"),
                Event::Update(body) => println!("  an update of {} bytes", body.len()),
                Event::Response { request, result } if request == ping => {
                    let enums::Pong::Pong(pong) = enums::Pong::from_bytes(&result?)?;
                    if pong.ping_id != ping_id {
                        return Err("the pong doesn't match the ping".into());
                    }
                    println!("  pong with ping id {:#018x}", pong.ping_id);
                }
                Event::Response { request, result } if request == salts => {
                    let enums::FutureSalts::FutureSalts(salts) = enums::FutureSalts::from_bytes(&result?)?;
                    println!("  {} future salts, server time {}", salts.salts.0.len(), salts.now);
                }
                Event::Response { request, result } if request == nearest => match result {
                    Ok(body) => {
                        let tg_tl::enums::NearestDc::NearestDc(dc) = tg_tl::enums::NearestDc::from_bytes(&body)?;
                        println!(
                            "  nearest DC is {}, this is DC {}, country {}",
                            dc.nearest_dc, dc.this_dc, dc.country
                        );
                    }
                    Err(error) => println!("  help.getNearestDc: {error}"),
                },
                Event::Response { .. } => return Err("an answer to a request that wasn't made".into()),
            }
        }
    }
    // The answers still need their acknowledgements.
    if let Some(packet) = mtp.poll_outgoing() {
        connection.send(&packet)?;
        if connection.needs_polling() {
            connection.receive()?;
        }
    }

    println!("encrypted round trip works, {:?} in total", started.elapsed());
    Ok(())
}
