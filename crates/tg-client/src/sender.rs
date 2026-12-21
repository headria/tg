//! The task that owns a connection.
//!
//! One task per data centre holds the connection and the session's state.
//! Requests reach it through a channel, and each gets its answer through a
//! channel of its own, so any number of tasks can make requests at once and
//! share one connection.
//!
//! With perfect forward secrecy the session is under a temporary key, bound
//! to the permanent one. Before it expires the task makes the next one on a
//! connection of its own, binds it there, says there which application this
//! is, and moves over once the requests on their way have their answers.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use tokio::sync::{broadcast, mpsc, oneshot};
use tokio::task::JoinHandle;
use tokio::time::{interval_at, sleep, sleep_until, timeout, Instant, MissedTickBehavior};

use tg_crypto::rsa::PublicKey;
use tg_crypto::AuthKey;
use tg_mtproto::mtp::{Event, Mtp, RequestError, RequestId};
use tg_mtproto::{bind, transport};
use tg_tl::mtproto::{enums, functions, types};
use tg_tl::{Deserializable, Serializable};

use crate::connection::{create_auth_key, timed_out, Connection, Connector};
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
/// How long the requests on their way may take to be answered under the
/// old temporary key, once the next one is ready. Those that take longer
/// are sent again under the new one.
const DRAIN_TIMEOUT: Duration = Duration::from_secs(10);
/// How long to wait to try again after the next temporary key failed.
const RENEW_RETRY: Duration = Duration::from_secs(5);
/// The most time before a temporary key expires that the next one is made.
const MAX_RENEW_MARGIN: Duration = Duration::from_secs(60 * 60);

type Reply = oneshot::Sender<Result<Vec<u8>, Error>>;

/// Something that the server sent without being asked, before it is put in order.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum RawUpdate {
    Updates(Box<tg_tl::enums::Updates>),
    /// The server started a new session, and may have dropped updates that
    /// it had queued for the old one.
    NewSession,
}

/// A connection to a data centre opening or breaking.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectionEvent {
    /// A connection is up: the first one, or one that replaced a broken one.
    Connected { dc_id: i32 },
    /// The connection broke. A new one is being opened, unless the client
    /// gave up on the data centre.
    Disconnected { dc_id: i32 },
}

/// Where a connection's task sends what it hears that isn't an answer.
pub(crate) struct Outlets {
    pub updates: mpsc::Sender<RawUpdate>,
    pub connections: broadcast::Sender<ConnectionEvent>,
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
    /// The temporary key in use, or 0.
    temp_key_id: Arc<AtomicI64>,
    _task: Arc<AbortOnDrop<()>>,
}

struct AbortOnDrop<T>(JoinHandle<T>);

impl<T> Drop for AbortOnDrop<T> {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// What it takes to make temporary keys, for perfect forward secrecy.
#[derive(Clone)]
pub(crate) struct TempKeys {
    /// The key that they are bound to.
    pub perm_key: AuthKey,
    /// How long each lives.
    pub lifetime: Duration,
    /// The data centre's number in the key exchange.
    pub dc: i32,
    /// The public keys for the key exchange, if not Telegram's.
    pub server_keys: Option<Vec<PublicKey>>,
    /// How long each step may take.
    pub step_timeout: Duration,
}

/// A temporary key that is bound, and its session.
pub(crate) struct Bound {
    mtp: Mtp,
    /// When the server forgets the key.
    expires: Instant,
    /// Whether the session has said which application this is.
    inited: bool,
    /// What arrived along the way that answers nothing.
    events: Vec<Event>,
}

impl TempKeys {
    /// Makes a temporary key on `conn`, which nothing else uses yet, and
    /// binds it. With `init_prefix` it also says which application this is,
    /// so that requests can move over without saying it again.
    pub async fn create(&self, conn: &mut Connection, init_prefix: Option<&[u8]>) -> Result<Bound, Error> {
        let expires_in = expires_in(self.lifetime);
        let started = Instant::now();
        let finished = create_auth_key(
            conn,
            self.dc,
            self.server_keys.clone(),
            self.step_timeout,
            Some(expires_in),
        )
        .await?;
        let server_now = unix_now() + i64::from(finished.time_offset);
        let expires_at = i32::try_from(server_now + i64::from(expires_in)).unwrap_or(i32::MAX);
        let mut mtp = Mtp::new(finished.auth_key, finished.first_salt, finished.time_offset);
        let mut events = Vec::new();

        let request = mtp.enqueue_bind(self.perm_key.clone(), expires_at);
        let result = run_alone(conn, &mut mtp, request, &mut events, self.step_timeout).await?;
        if !bool::from_bytes(&result)? {
            return Err(Error::Unexpected("the server refused to bind the temporary key"));
        }
        let inited = match init_prefix {
            Some(prefix) => {
                let mut body = prefix.to_vec();
                tg_tl::functions::help::GetNearestDc {}.serialize(&mut body);
                let request = mtp.enqueue(body);
                run_alone(conn, &mut mtp, request, &mut events, self.step_timeout).await?;
                true
            }
            None => false,
        };
        Ok(Bound {
            mtp,
            expires: started + Duration::from_secs(expires_in as u64),
            inited,
            events,
        })
    }
}

/// A key's lifetime in whole seconds, as the key exchange names it.
fn expires_in(lifetime: Duration) -> i32 {
    i32::try_from(lifetime.as_secs()).unwrap_or(i32::MAX).max(1)
}

/// When to start making the key after one that expires at `expires`: a
/// quarter of its life before, and no more than an hour before.
fn renew_time(expires: Instant, lifetime: Duration) -> Instant {
    let margin = (lifetime / 4).min(MAX_RENEW_MARGIN);
    expires.checked_sub(margin).unwrap_or(expires)
}

fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs() as i64)
}

/// Runs one request on a connection that no task serves yet. What else
/// arrives goes into `events`.
async fn run_alone(
    conn: &mut Connection,
    mtp: &mut Mtp,
    request: RequestId,
    events: &mut Vec<Event>,
    step_timeout: Duration,
) -> Result<Vec<u8>, Error> {
    loop {
        while let Some(packet) = mtp.poll_outgoing() {
            conn.send(&packet).await?;
        }
        if conn.needs_poll() {
            let packet = mtp.encrypt_service(&http_wait());
            conn.send(&packet).await?;
        }
        let packet = timeout(step_timeout, conn.recv())
            .await
            .map_err(|_| timed_out("binding the temporary key"))??;
        if packet.is_empty() {
            continue;
        }
        let mut answer = None;
        for event in mtp.process(&packet)? {
            match event {
                Event::Response { request: id, result } if id == request => answer = Some(result),
                other => events.push(other),
            }
        }
        if let Some(result) = answer {
            return result.map_err(Error::from);
        }
    }
}

fn http_wait() -> Vec<u8> {
    let wait: enums::HttpWait = types::HttpWait {
        max_delay: 0,
        wait_after: 0,
        max_wait: HTTP_MAX_WAIT_MS,
    }
    .into();
    wait.to_bytes()
}

/// The key that a sender's session is under.
pub(crate) enum Keying {
    /// The permanent key itself.
    Permanent(Box<Mtp>),
    /// A temporary key, bound to the permanent one, and how to make the next.
    Temporary(Box<(TempKeys, Bound)>),
}

/// The next temporary key, made and bound, with its connection.
type Renewed = (Connection, Bound);

impl SenderHandle {
    /// Whether the task has stopped, so that a new one is needed.
    pub fn is_closed(&self) -> bool {
        self.requests.is_closed()
    }

    /// The id of the temporary key that the session is under, if it is under one.
    pub fn temp_key_id(&self) -> Option<i64> {
        Some(self.temp_key_id.load(Ordering::Relaxed)).filter(|id| *id != 0)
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
    keying: Keying,
    ping_interval: Duration,
    init_prefix: Arc<[u8]>,
    outlets: Outlets,
) -> SenderHandle {
    let Outlets { updates, connections } = outlets;
    let (requests_tx, requests) = mpsc::unbounded_channel();
    let (mtp, temp) = match keying {
        Keying::Permanent(mtp) => (*mtp, None),
        Keying::Temporary(temp) => {
            let (keys, bound) = *temp;
            // Taken over below, with what came along.
            let placeholder = Mtp::new(keys.perm_key.clone(), 0, 0);
            (placeholder, Some((keys, bound)))
        }
    };
    let temp_key_id = Arc::new(AtomicI64::new(0));
    let mut sender = Sender {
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
        connections,
        ping: None,
        failures: 0,
        next_poll: Instant::now(),
        temp_keys: None,
        renew_at: None,
        renewal: None,
        ready: None,
        drain_until: Instant::now(),
        held: Vec::new(),
        unbound: false,
        temp_key_id: temp_key_id.clone(),
    };
    if let Some((keys, bound)) = temp {
        sender.temp_keys = Some(keys);
        sender.use_bound(bound);
    }
    sender.tell(ConnectionEvent::Connected { dc_id });
    SenderHandle {
        requests: requests_tx,
        temp_key_id,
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
    /// Where connections opening and breaking are told.
    connections: broadcast::Sender<ConnectionEvent>,
    /// The ping that has no pong yet.
    ping: Option<RequestId>,
    /// Connection failures since the last packet that was understood.
    failures: u32,
    /// When the next long poll may be sent.
    next_poll: Instant,
    /// How to make temporary keys, when the session is under one.
    temp_keys: Option<TempKeys>,
    /// When to start making the next temporary key.
    renew_at: Option<Instant>,
    /// The next temporary key, being made on a connection of its own.
    renewal: Option<AbortOnDrop<Result<Renewed, Error>>>,
    /// The next temporary key, once it is ready, waiting for the answers to
    /// the requests on their way.
    ready: Option<Renewed>,
    /// When the session moves to the key in `ready`, answers or not.
    drain_until: Instant,
    /// Requests that came while `ready` waits. They go under the new key.
    held: Vec<Request>,
    /// Whether the server said that the temporary key is not bound.
    unbound: bool,
    /// The temporary key in use, for the handles.
    temp_key_id: Arc<AtomicI64>,
}

impl Sender {
    /// Tells whoever listens that a connection opened or broke.
    fn tell(&self, event: ConnectionEvent) {
        // Nobody may be listening.
        let _ = self.connections.send(event);
    }

    async fn run(mut self) {
        let mut pings = interval_at(Instant::now() + self.ping_interval, self.ping_interval);
        pings.set_missed_tick_behavior(MissedTickBehavior::Delay);
        loop {
            match self.step(&mut pings).await {
                Ok(true) if std::mem::take(&mut self.unbound) => {
                    let error = Error::Unexpected("the server says that the temporary key is not bound");
                    self.tell(ConnectionEvent::Disconnected { dc_id: self.dc_id });
                    if let Err(error) = self.renew_now(error).await {
                        self.fail_all(error);
                        return;
                    }
                    self.tell(ConnectionEvent::Connected { dc_id: self.dc_id });
                    pings.reset();
                }
                Ok(true) => {}
                Ok(false) => return,
                // The server forgot the temporary key, as it may at any time.
                Err(error @ Error::Transport(transport::Error::Status(-404))) if self.temp_keys.is_some() => {
                    self.tell(ConnectionEvent::Disconnected { dc_id: self.dc_id });
                    if let Err(error) = self.renew_now(error).await {
                        self.fail_all(error);
                        return;
                    }
                    self.tell(ConnectionEvent::Connected { dc_id: self.dc_id });
                    pings.reset();
                }
                Err(error) => {
                    self.tell(ConnectionEvent::Disconnected { dc_id: self.dc_id });
                    if let Err(error) = self.reconnect(error).await {
                        self.fail_all(error);
                        return;
                    }
                    self.tell(ConnectionEvent::Connected { dc_id: self.dc_id });
                    pings.reset();
                }
            }
        }
    }

    /// Sends what is due and handles one event. Returns `false` once nobody
    /// can make requests any more.
    async fn step(&mut self, pings: &mut tokio::time::Interval) -> Result<bool, Error> {
        self.cancel_abandoned();
        self.switch_if_ready();
        while let Some(packet) = self.mtp.poll_outgoing() {
            self.conn.send(&packet).await?;
        }
        if self.conn.needs_poll() && Instant::now() >= self.next_poll {
            let packet = self.mtp.encrypt_service(&http_wait());
            self.conn.send(&packet).await?;
            self.next_poll = Instant::now() + POLL_SPACING;
        }

        let polled = self.conn.is_polled();
        let poll_is_due = self.conn.needs_poll();
        let renew_at = self.renew_at;
        let renewing = self.renewal.is_some();
        let switch_at = self.ready.as_ref().map(|_| self.drain_until);
        tokio::select! {
            request = self.requests.recv() => match request {
                Some(request) if self.ready.is_some() => self.held.push(request),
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
            _ = sleep_until(renew_at.unwrap_or_else(Instant::now)), if renew_at.is_some() => self.start_renewal(),
            result = wait_for(&mut self.renewal), if renewing => {
                self.renewal = None;
                match result {
                    Ok(ready) => {
                        self.ready = Some(ready);
                        self.drain_until = Instant::now() + DRAIN_TIMEOUT;
                    }
                    // The current key still works for a while.
                    Err(_) => self.renew_at = Some(Instant::now() + RENEW_RETRY),
                }
            }
            _ = sleep_until(switch_at.unwrap_or_else(Instant::now)), if switch_at.is_some() => {}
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
        // Those held back while the key changes were never sent.
        self.held.retain(|request| !request.reply.is_closed());
    }

    /// Starts making the next temporary key, on a connection of its own.
    fn start_renewal(&mut self) {
        self.renew_at = None;
        let Some(keys) = self.temp_keys.clone() else {
            return;
        };
        let connector = self.connector.clone();
        let dc_id = self.dc_id;
        let init_prefix = self.init_prefix.clone();
        self.renewal = Some(AbortOnDrop(tokio::spawn(async move {
            let mut conn = connector.connect(dc_id).await?;
            let bound = keys.create(&mut conn, Some(&init_prefix)).await?;
            Ok((conn, bound))
        })));
    }

    /// Moves to the next temporary key once it is ready and the requests on
    /// their way have their answers, or have waited long enough.
    fn switch_if_ready(&mut self) {
        if !self.waiters.is_empty() && Instant::now() < self.drain_until {
            return;
        }
        if let Some((conn, bound)) = self.ready.take() {
            self.conn = conn;
            self.use_bound(bound);
        }
    }

    /// Moves the session under a temporary key that is bound. Requests that
    /// have no answer go again under it.
    fn use_bound(&mut self, bound: Bound) {
        self.mtp.switch_to(bound.mtp);
        self.inited = bound.inited;
        self.next_poll = Instant::now();
        let key_id = bind::auth_key_id(self.mtp.session().auth_key());
        self.temp_key_id.store(key_id, Ordering::Relaxed);
        if let Some(keys) = &self.temp_keys {
            self.renew_at = Some(renew_time(bound.expires, keys.lifetime));
        }
        for event in bound.events {
            self.handle(event);
        }
        for request in std::mem::take(&mut self.held) {
            self.enqueue(request);
        }
    }

    /// Replaces a temporary key that the server no longer takes, at once.
    /// Returns the last error when it gives up.
    async fn renew_now(&mut self, mut error: Error) -> Result<(), Error> {
        let Some(keys) = self.temp_keys.clone() else {
            return Err(error);
        };
        self.renewal = None;
        self.renew_at = None;
        loop {
            // A key that is ready is as new as one made now.
            if let Some((conn, bound)) = self.ready.take() {
                self.conn = conn;
                self.use_bound(bound);
                return Ok(());
            }
            self.failures += 1;
            if self.failures > MAX_FAILURES {
                return Err(error);
            }
            if self.failures > 1 {
                sleep(Duration::from_millis(250 << (self.failures - 1))).await;
            }
            let attempt = async {
                let mut conn = self.connector.connect(self.dc_id).await?;
                let bound = keys.create(&mut conn, Some(&self.init_prefix)).await?;
                Ok::<_, Error>((conn, bound))
            };
            match attempt.await {
                Ok(ready) => self.ready = Some(ready),
                Err(next) => error = next,
            }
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
                    Err(RequestError::Rpc(error))
                        if error.code == 401 && error.message == "AUTH_KEY_PERM_EMPTY" && self.temp_keys.is_some() =>
                    {
                        self.unbound = true;
                    }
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
        for request in self.held.drain(..) {
            let _ = request.reply.send(Err(Error::Disconnected { cause: cause.clone() }));
        }
        while let Ok(request) = self.requests.try_recv() {
            let _ = request.reply.send(Err(Error::Disconnected { cause: cause.clone() }));
        }
    }
}

/// Waits for the next temporary key, or forever when none is being made.
async fn wait_for(renewal: &mut Option<AbortOnDrop<Result<Renewed, Error>>>) -> Result<Renewed, Error> {
    match renewal {
        Some(task) => match (&mut task.0).await {
            Ok(result) => result,
            Err(error) if error.is_panic() => std::panic::resume_unwind(error.into_panic()),
            Err(_) => Err(Error::Unexpected("making the temporary key was stopped")),
        },
        None => std::future::pending().await,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_renewed_a_quarter_of_their_life_early() {
        let expires = Instant::now() + Duration::from_secs(100_000);
        assert_eq!(
            renew_time(expires, Duration::from_secs(400)),
            expires - Duration::from_secs(100)
        );
        assert_eq!(
            renew_time(expires, Duration::from_secs(4 * 3600)),
            expires - Duration::from_secs(3600)
        );
        // A day's key is made again an hour before, as TDLib does.
        assert_eq!(
            renew_time(expires, Duration::from_secs(24 * 3600)),
            expires - Duration::from_secs(3600)
        );
    }

    #[test]
    fn lifetimes_are_whole_seconds() {
        assert_eq!(expires_in(Duration::from_secs(86_400)), 86_400);
        assert_eq!(expires_in(Duration::from_millis(2_900)), 2);
        assert_eq!(expires_in(Duration::from_millis(10)), 1);
        assert_eq!(expires_in(Duration::from_secs(u64::MAX)), i32::MAX);
    }
}
