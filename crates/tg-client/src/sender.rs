//! The task that owns a connection.
//!
//! One task per data centre holds the connection and the session's state.
//! Requests reach it through a channel, and each gets its answer through a
//! channel of its own, so any number of tasks can make requests at once and
//! share one connection.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;
use tokio::time::{interval_at, sleep, sleep_until, Instant, MissedTickBehavior};

use tg_mtproto::mtp::{Event, Mtp, RequestError, RequestId};
use tg_mtproto::transport;
use tg_tl::mtproto::{enums, functions, types};
use tg_tl::{Deserializable, Serializable};

use crate::connection::{Connection, Connector};
use crate::Error;

/// How long the server may hold a long poll open, over HTTP.
pub(crate) const HTTP_MAX_WAIT_MS: i32 = 25_000;
/// The least time between two long polls, so that a server that answers
/// them at once is not asked in a tight loop.
const POLL_SPACING: Duration = Duration::from_millis(250);
/// The server closes the connection when no ping arrives for this long
/// after the time that the next one is due, so a connection that the client
/// has lost track of does not stay open.
const PING_DISCONNECT_MARGIN: Duration = Duration::from_secs(15);
/// How many times in a row the connection may fail before the task gives up.
const MAX_FAILURES: u32 = 5;

type Reply = oneshot::Sender<Result<Vec<u8>, Error>>;

/// Something that the server sent without being asked, before it is put in order.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum RawUpdate {
    Updates(Box<tg_tl::enums::Updates>),
    /// The server started a new session, and may have dropped updates that
    /// it had queued for the old one.
    NewSession,
}

struct Request {
    body: Vec<u8>,
    /// Whether the request is an API call, which the server only takes on a
    /// connection that has said which application it is.
    api: bool,
    reply: Reply,
}

/// Makes requests on a sender task. The task stops when the last handle is dropped.
#[derive(Clone)]
pub(crate) struct SenderHandle {
    requests: mpsc::UnboundedSender<Request>,
    _task: Arc<AbortOnDrop>,
}

struct AbortOnDrop(JoinHandle<()>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

impl SenderHandle {
    /// Whether the task has stopped, so that a new one is needed.
    pub fn is_closed(&self) -> bool {
        self.requests.is_closed()
    }

    /// Sends a serialized request and waits for its serialized result.
    pub async fn invoke(&self, body: Vec<u8>, api: bool) -> Result<Vec<u8>, Error> {
        let (reply, response) = oneshot::channel();
        self.requests
            .send(Request { body, api, reply })
            .map_err(|_| Error::Disconnected { cause: None })?;
        response.await.unwrap_or(Err(Error::Disconnected { cause: None }))
    }
}

/// Starts the task for a connection that is open and has its key.
pub(crate) fn spawn(
    dc_id: i32,
    connector: Connector,
    conn: Connection,
    mtp: Mtp,
    ping_interval: Duration,
    init_prefix: Arc<[u8]>,
    updates: mpsc::Sender<RawUpdate>,
) -> SenderHandle {
    let (requests_tx, requests) = mpsc::unbounded_channel();
    let sender = Sender {
        dc_id,
        connector,
        conn,
        mtp,
        requests,
        waiters: HashMap::new(),
        with_init: HashSet::new(),
        internal: HashSet::new(),
        ping_interval,
        init_prefix,
        inited: false,
        updates,
        ping: None,
        failures: 0,
        next_poll: Instant::now(),
    };
    SenderHandle {
        requests: requests_tx,
        _task: Arc::new(AbortOnDrop(tokio::spawn(sender.run()))),
    }
}

struct Sender {
    dc_id: i32,
    connector: Connector,
    conn: Connection,
    mtp: Mtp,
    requests: mpsc::UnboundedReceiver<Request>,
    /// Who waits for each request's answer.
    waiters: HashMap<RequestId, Reply>,
    /// The requests that carry `initConnection`.
    with_init: HashSet<RequestId>,
    /// The task's own requests, whose answers nobody waits for.
    internal: HashSet<RequestId>,
    ping_interval: Duration,
    /// `invokeWithLayer(initConnection(…` up to where the query goes.
    init_prefix: Arc<[u8]>,
    /// Whether the server has accepted `initConnection` on this connection.
    inited: bool,
    updates: mpsc::Sender<RawUpdate>,
    /// The ping that has no pong yet.
    ping: Option<RequestId>,
    /// Connection failures since the last packet that was understood.
    failures: u32,
    /// When the next long poll may be sent.
    next_poll: Instant,
}

impl Sender {
    async fn run(mut self) {
        let mut pings = interval_at(Instant::now() + self.ping_interval, self.ping_interval);
        pings.set_missed_tick_behavior(MissedTickBehavior::Delay);
        loop {
            match self.step(&mut pings).await {
                Ok(true) => {}
                Ok(false) => return,
                Err(error) => {
                    if let Err(error) = self.reconnect(error).await {
                        self.fail_all(error);
                        return;
                    }
                    pings.reset();
                }
            }
        }
    }

    /// Sends what is due and handles one event. Returns `false` once nobody
    /// can make requests any more.
    async fn step(&mut self, pings: &mut tokio::time::Interval) -> Result<bool, Error> {
        self.cancel_abandoned();
        while let Some(packet) = self.mtp.poll_outgoing() {
            self.conn.send(&packet).await?;
        }
        if self.conn.needs_poll() && Instant::now() >= self.next_poll {
            let wait: enums::HttpWait = types::HttpWait {
                max_delay: 0,
                wait_after: 0,
                max_wait: HTTP_MAX_WAIT_MS,
            }
            .into();
            let packet = self.mtp.encrypt_service(&wait.to_bytes());
            self.conn.send(&packet).await?;
            self.next_poll = Instant::now() + POLL_SPACING;
        }

        let polled = self.conn.is_polled();
        let poll_is_due = self.conn.needs_poll();
        tokio::select! {
            request = self.requests.recv() => match request {
                Some(request) => self.enqueue(request),
                None => return Ok(false),
            },
            packet = self.conn.recv() => {
                let packet = packet?;
                if !packet.is_empty() {
                    let events = self.mtp.process(&packet)?;
                    self.failures = 0;
                    for event in events {
                        self.handle(event);
                    }
                }
            }
            _ = pings.tick(), if !polled => {
                if self.ping.is_some() {
                    let error = std::io::Error::new(std::io::ErrorKind::TimedOut, "the server stopped answering pings");
                    return Err(Error::Io(error));
                }
                let request = self.mtp.enqueue_request(&functions::PingDelayDisconnect {
                    ping_id: i64::from_le_bytes(tg_crypto::random_array()),
                    disconnect_delay: (self.ping_interval + PING_DISCONNECT_MARGIN).as_secs().max(1) as i32,
                });
                self.internal.insert(request);
                self.ping = Some(request);
            }
            _ = sleep_until(self.next_poll), if poll_is_due => {}
        }
        Ok(true)
    }

    /// Gives up on the requests whose callers stopped waiting, so that one
    /// that wasn't sent yet never is, and the server drops the answer of
    /// one that was.
    fn cancel_abandoned(&mut self) {
        let abandoned: Vec<RequestId> = self
            .waiters
            .iter()
            .filter(|(_, waiter)| waiter.is_closed())
            .map(|(request, _)| *request)
            .collect();
        for request in abandoned {
            self.waiters.remove(&request);
            self.with_init.remove(&request);
            self.mtp.cancel(request);
        }
    }

    fn enqueue(&mut self, request: Request) {
        let with_init = request.api && !self.inited;
        let id = if with_init {
            let mut body = Vec::with_capacity(self.init_prefix.len() + request.body.len());
            body.extend_from_slice(&self.init_prefix);
            body.extend_from_slice(&request.body);
            self.mtp.enqueue(body)
        } else {
            self.mtp.enqueue(request.body)
        };
        if with_init {
            self.with_init.insert(id);
        }
        self.waiters.insert(id, request.reply);
    }

    fn handle(&mut self, event: Event) {
        match event {
            Event::Response { request, result } => {
                if self.internal.remove(&request) {
                    if self.ping == Some(request) {
                        self.ping = None;
                    }
                    return;
                }
                let had_init = self.with_init.remove(&request);
                match &result {
                    Ok(_) if had_init => self.inited = true,
                    Err(RequestError::Rpc(error)) if error.message == "CONNECTION_NOT_INITED" => self.inited = false,
                    _ => {}
                }
                if let Some(waiter) = self.waiters.remove(&request) {
                    // The caller may have stopped waiting.
                    let _ = waiter.send(result.map_err(Error::from));
                }
            }
            Event::Update(body) => {
                // Anything that is not an `Updates` is a service message that
                // this client has no use for yet.
                if let Ok(updates) = tg_tl::enums::Updates::from_bytes(&body) {
                    self.push_update(RawUpdate::Updates(Box::new(updates)));
                }
            }
            Event::NewSession => self.push_update(RawUpdate::NewSession),
        }
    }

    fn push_update(&mut self, update: RawUpdate) {
        // When nobody reads updates the queue fills up, and new ones are
        // dropped. The server keeps them, to be fetched as a difference.
        let _ = self.updates.try_send(update);
    }

    /// Opens a new connection after `error` broke the old one, and queues
    /// again every request that has no answer. Returns the last error when
    /// it gives up.
    async fn reconnect(&mut self, mut error: Error) -> Result<(), Error> {
        loop {
            // The server doesn't know the key. A new connection won't change that.
            if matches!(error, Error::Transport(transport::Error::Status(-404))) {
                return Err(error);
            }
            self.failures += 1;
            if self.failures > MAX_FAILURES {
                return Err(error);
            }
            if self.failures > 1 {
                sleep(Duration::from_millis(250 << (self.failures - 1))).await;
            }
            match self.connector.connect(self.dc_id).await {
                Ok(conn) => {
                    self.conn = conn;
                    self.mtp.reset_connection();
                    self.inited = false;
                    self.ping = None;
                    self.next_poll = Instant::now();
                    return Ok(());
                }
                Err(next) => error = next,
            }
        }
    }

    /// Answers every request that is waiting, and every one that is on its way, with the failure.
    fn fail_all(&mut self, error: Error) {
        let cause = Some(Arc::new(error));
        self.requests.close();
        for (_, waiter) in self.waiters.drain() {
            let _ = waiter.send(Err(Error::Disconnected { cause: cause.clone() }));
        }
        while let Ok(request) = self.requests.try_recv() {
            let _ = request.reply.send(Err(Error::Disconnected { cause: cause.clone() }));
        }
    }
}
