//! Puts updates in order, and fetches the ones that were missed.
//!
//! The server numbers most updates in one of three sequences: `pts` for the
//! account's messages, `qts` for bot and secret-chat events, and one `pts`
//! per channel. `seq` numbers whole batches. An update whose number doesn't
//! follow on from the last one means that something in between was lost.
//! [`MessageBox`] holds such an update for a moment, in case the missing one
//! is only late, and then asks for the difference, as
//! <https://core.telegram.org/api/updates> describes.
//!
//! It does no IO: the caller passes in what arrives and the current time,
//! and makes the requests that [`MessageBox::next_action`] names.

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant};

use tg_tl::{enums, functions, types};

use crate::peers::PeerId;

/// How long an update waits for the ones before it.
pub(crate) const GAP_TIMEOUT: Duration = Duration::from_millis(500);
/// The server may stop sending updates without saying so. After this long
/// without any, the difference is fetched.
pub(crate) const IDLE_TIMEOUT: Duration = Duration::from_secs(15 * 60);

/// Where the account's update sequences stand. Saved with the session, so
/// that a client can catch up on what it missed while it was off.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UpdateState {
    pub pts: i32,
    pub qts: i32,
    pub date: i32,
    pub seq: i32,
    /// Each channel's `pts`, by channel id.
    pub channels: BTreeMap<i64, i32>,
}

/// One update, in order, with the users and chats that it mentions.
#[derive(Debug, Clone, PartialEq)]
pub struct Update {
    pub update: enums::Update,
    pub users: Arc<Vec<enums::User>>,
    pub chats: Arc<Vec<enums::Chat>>,
}

/// What the caller should do next.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Action {
    /// Wait for more to arrive, or until this time.
    Wait(Option<Instant>),
    GetDifference(functions::updates::GetDifference),
    GetChannelDifference(i64, functions::updates::GetChannelDifference),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Key {
    Common,
    Qts,
    Channel(i64),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Entry {
    key: Key,
    /// The sequence number after the update.
    pts: i32,
    /// How far the update moves the sequence.
    count: i32,
}

fn common(pts: i32, count: i32) -> Option<Entry> {
    Some(Entry {
        key: Key::Common,
        pts,
        count,
    })
}

fn qts(qts: i32) -> Option<Entry> {
    Some(Entry {
        key: Key::Qts,
        pts: qts,
        count: 1,
    })
}

fn channel(id: i64, pts: i32, count: i32) -> Option<Entry> {
    Some(Entry {
        key: Key::Channel(id),
        pts,
        count,
    })
}

fn channel_of(message: &enums::Message) -> Option<i64> {
    let peer = match message {
        enums::Message::Message(message) => &message.peer_id,
        enums::Message::Service(message) => &message.peer_id,
        enums::Message::Empty(message) => message.peer_id.as_ref()?,
    };
    match peer {
        enums::Peer::Channel(peer) => Some(peer.channel_id),
        _ => None,
    }
}

/// Which sequence an update belongs to, if any.
fn entry(update: &enums::Update) -> Option<Entry> {
    use enums::Update as U;
    match update {
        U::NewMessage(u) => common(u.pts, u.pts_count),
        U::DeleteMessages(u) => common(u.pts, u.pts_count),
        U::ReadHistoryInbox(u) => common(u.pts, u.pts_count),
        U::ReadHistoryOutbox(u) => common(u.pts, u.pts_count),
        U::WebPage(u) => common(u.pts, u.pts_count),
        U::ReadMessagesContents(u) => common(u.pts, u.pts_count),
        U::EditMessage(u) => common(u.pts, u.pts_count),
        U::FolderPeers(u) => common(u.pts, u.pts_count),
        U::PinnedMessages(u) => common(u.pts, u.pts_count),
        U::MessageWidgetData(u) => common(u.pts, u.pts_count),

        U::NewChannelMessage(u) => channel(channel_of(&u.message)?, u.pts, u.pts_count),
        U::EditChannelMessage(u) => channel(channel_of(&u.message)?, u.pts, u.pts_count),
        U::DeleteChannelMessages(u) => channel(u.channel_id, u.pts, u.pts_count),
        U::ChannelWebPage(u) => channel(u.channel_id, u.pts, u.pts_count),
        U::PinnedChannelMessages(u) => channel(u.channel_id, u.pts, u.pts_count),

        U::NewEncryptedMessage(u) => qts(u.qts),
        U::MessagePollVote(u) => qts(u.qts),
        U::ChatParticipant(u) => qts(u.qts),
        U::ChannelParticipant(u) => qts(u.qts),
        U::BotStopped(u) => qts(u.qts),
        U::BotChatInviteRequester(u) => qts(u.qts),
        U::BotChatBoost(u) => qts(u.qts),
        U::BotMessageReaction(u) => qts(u.qts),
        U::BotMessageReactions(u) => qts(u.qts),
        U::BotBusinessConnect(u) => qts(u.qts),
        U::BotNewBusinessMessage(u) => qts(u.qts),
        U::BotEditBusinessMessage(u) => qts(u.qts),
        U::BotDeleteBusinessMessage(u) => qts(u.qts),
        U::BotPurchasedPaidMedia(u) => qts(u.qts),
        U::ManagedBot(u) => qts(u.qts),
        U::BotGuestChatQuery(u) => qts(u.qts),
        U::BotStarsSubscription(u) => qts(u.qts),
        _ => None,
    }
}

/// An update, or for `updateShortSentMessage` nothing but a step in the sequence.
struct Item {
    update: Option<enums::Update>,
    entry: Option<Entry>,
}

impl Item {
    fn new(update: enums::Update) -> Self {
        Self {
            entry: entry(&update),
            update: Some(update),
        }
    }
}

struct Pending {
    item: Item,
    users: Arc<Vec<enums::User>>,
    chats: Arc<Vec<enums::Chat>>,
    deadline: Instant,
}

/// A batch whose `seq` is ahead of the local one.
struct PendingBatch {
    updates: enums::Updates,
    seq_start: i32,
    deadline: Instant,
}

type Users = Arc<Vec<enums::User>>;
type Chats = Arc<Vec<enums::Chat>>;

/// What [`MessageBox::recover`] is asked to fetch, gathered from the
/// calls made since it last ran.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct Recovery {
    pub common: bool,
    pub all_channels: bool,
    pub channels: BTreeSet<i64>,
}

impl Recovery {
    pub fn is_empty(&self) -> bool {
        !self.common && !self.all_channels && self.channels.is_empty()
    }

    /// Adds a chat: a channel has updates of its own, and users and basic
    /// groups share those outside channels.
    pub fn add(&mut self, chat: PeerId) {
        match chat {
            PeerId::Channel(id) => {
                self.channels.insert(id);
            }
            PeerId::User(_) | PeerId::Chat(_) => self.common = true,
        }
    }
}

/// See [the module](self).
pub(crate) struct MessageBox {
    /// `None` until the state is known, as before signing in: updates then
    /// pass through unchecked.
    state: Option<UpdateState>,
    pending: Vec<Pending>,
    pending_batches: Vec<PendingBatch>,
    ready: VecDeque<Update>,
    need_difference: bool,
    channel_differences: BTreeSet<i64>,
    last_activity: Instant,
    /// Access hashes of channels, which fetching their difference needs.
    channel_hashes: HashMap<i64, i64>,
    /// The account's own id, for the messages that come in short form.
    self_id: Option<i64>,
}

impl MessageBox {
    pub fn new(now: Instant) -> Self {
        Self {
            state: None,
            pending: Vec::new(),
            pending_batches: Vec::new(),
            ready: VecDeque::new(),
            need_difference: false,
            channel_differences: BTreeSet::new(),
            last_activity: now,
            channel_hashes: HashMap::new(),
            self_id: None,
        }
    }

    pub fn state(&self) -> Option<&UpdateState> {
        self.state.as_ref()
    }

    pub fn is_tracking(&self) -> bool {
        self.state.is_some()
    }

    pub fn set_self_id(&mut self, self_id: Option<i64>) {
        self.self_id = self_id;
    }

    /// Starts checking from a state. With `catch_up`, what happened since
    /// that state is fetched first.
    pub fn set_state(&mut self, state: UpdateState, catch_up: bool, now: Instant) {
        self.state = Some(state);
        self.need_difference = catch_up;
        self.pending.clear();
        self.pending_batches.clear();
        self.channel_differences.clear();
        self.last_activity = now;
    }

    /// Stops checking, as after signing out.
    pub fn stop_tracking(&mut self) {
        self.state = None;
        self.need_difference = false;
        self.pending.clear();
        self.pending_batches.clear();
        self.channel_differences.clear();
    }

    /// The next update that is ready.
    pub fn pop(&mut self) -> Option<Update> {
        self.ready.pop_front()
    }

    /// The server started a new session and may have dropped updates.
    pub fn new_session(&mut self) {
        if self.is_tracking() {
            self.need_difference = true;
        }
    }

    /// Takes in a batch, from the update stream or from a request's result.
    pub fn process(&mut self, updates: enums::Updates, now: Instant) {
        self.last_activity = now;
        match updates {
            enums::Updates::TooLong => self.need_difference |= self.is_tracking(),
            enums::Updates::UpdateShort(short) => self.batch(
                vec![Item::new(short.update)],
                Arc::default(),
                Arc::default(),
                short.date,
                0,
                0,
                now,
            ),
            enums::Updates::UpdateShortMessage(short) => {
                let update = short_message(short, self.self_id);
                self.batch(vec![Item::new(update)], Arc::default(), Arc::default(), 0, 0, 0, now)
            }
            enums::Updates::UpdateShortChatMessage(short) => {
                let update = short_chat_message(short, self.self_id);
                self.batch(vec![Item::new(update)], Arc::default(), Arc::default(), 0, 0, 0, now)
            }
            enums::Updates::UpdateShortSentMessage(sent) => {
                let item = Item {
                    update: None,
                    entry: common(sent.pts, sent.pts_count),
                };
                self.batch(vec![item], Arc::default(), Arc::default(), 0, 0, 0, now)
            }
            enums::Updates::Combined(combined) => {
                if self.seq_is_ahead(combined.seq_start) {
                    let seq_start = combined.seq_start;
                    return self.hold_batch(enums::Updates::Combined(combined), seq_start, now);
                }
                let items = combined.updates.into_iter().map(Item::new).collect();
                let (users, chats) = (Arc::new(combined.users), Arc::new(combined.chats));
                self.batch(
                    items,
                    users,
                    chats,
                    combined.date,
                    combined.seq_start,
                    combined.seq,
                    now,
                )
            }
            enums::Updates::Updates(batch) => {
                if self.seq_is_ahead(batch.seq) {
                    let seq = batch.seq;
                    return self.hold_batch(enums::Updates::Updates(batch), seq, now);
                }
                let items = batch.updates.into_iter().map(Item::new).collect();
                let (users, chats) = (Arc::new(batch.users), Arc::new(batch.chats));
                self.batch(items, users, chats, batch.date, batch.seq, batch.seq, now)
            }
        }
    }

    fn seq_is_ahead(&self, seq_start: i32) -> bool {
        match &self.state {
            Some(state) => seq_start != 0 && seq_start > state.seq + 1,
            None => false,
        }
    }

    fn hold_batch(&mut self, updates: enums::Updates, seq_start: i32, now: Instant) {
        self.pending_batches.push(PendingBatch {
            updates,
            seq_start,
            deadline: now + GAP_TIMEOUT,
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn batch(
        &mut self,
        items: Vec<Item>,
        users: Users,
        chats: Chats,
        date: i32,
        seq_start: i32,
        seq: i32,
        now: Instant,
    ) {
        self.remember_hashes(&chats);
        if let Some(state) = &self.state {
            // A batch that was already applied, as a whole.
            if seq_start != 0 && seq_start <= state.seq {
                return;
            }
        }
        for item in items {
            self.apply(item, &users, &chats, now);
        }
        if let Some(state) = &mut self.state {
            if seq != 0 {
                state.seq = seq;
                state.date = date;
                self.drain_batches(now);
            }
        }
    }

    /// Applies the batches that now follow on, and drops those that are behind.
    fn drain_batches(&mut self, now: Instant) {
        loop {
            let Some(seq) = self.state.as_ref().map(|state| state.seq) else {
                return;
            };
            self.pending_batches.retain(|batch| batch.seq_start > seq);
            let Some(index) = self.pending_batches.iter().position(|batch| batch.seq_start == seq + 1) else {
                return;
            };
            let batch = self.pending_batches.remove(index);
            self.process(batch.updates, now);
        }
    }

    fn remember_hashes(&mut self, chats: &[enums::Chat]) {
        for chat in chats {
            match chat {
                enums::Chat::Channel(channel) if !channel.min => {
                    if let Some(hash) = channel.access_hash {
                        self.channel_hashes.insert(channel.id, hash);
                    }
                }
                enums::Chat::ChannelForbidden(channel) => {
                    self.channel_hashes.insert(channel.id, channel.access_hash);
                }
                _ => {}
            }
        }
    }

    fn emit(&mut self, update: Option<enums::Update>, users: &Users, chats: &Chats) {
        if let Some(update) = update {
            self.ready.push_back(Update {
                update,
                users: users.clone(),
                chats: chats.clone(),
            });
        }
    }

    fn local(&mut self, key: Key) -> Option<&mut i32> {
        let state = self.state.as_mut()?;
        match key {
            Key::Common => Some(&mut state.pts),
            Key::Qts => Some(&mut state.qts),
            Key::Channel(id) => state.channels.get_mut(&id),
        }
    }

    fn apply(&mut self, item: Item, users: &Users, chats: &Chats, now: Instant) {
        let Some(state) = &mut self.state else {
            return self.emit(item.update, users, chats);
        };
        if let Some(enums::Update::ChannelTooLong(too_long)) = &item.update {
            if let Some(pts) = too_long.pts {
                state.channels.entry(too_long.channel_id).or_insert(pts);
            }
            if state.channels.contains_key(&too_long.channel_id) {
                self.channel_differences.insert(too_long.channel_id);
            }
            return;
        }
        let Some(entry) = item.entry else {
            return self.emit(item.update, users, chats);
        };
        if let Key::Channel(id) = entry.key {
            // The first update from a channel starts its sequence.
            if let std::collections::btree_map::Entry::Vacant(vacant) = state.channels.entry(id) {
                vacant.insert(entry.pts);
                return self.emit(item.update, users, chats);
            }
        }

        let local = *self.local(entry.key).expect("the sequence exists");
        if local + entry.count == entry.pts {
            *self.local(entry.key).expect("the sequence exists") = entry.pts;
            self.emit(item.update, users, chats);
            self.drain(entry.key, now);
        } else if local + entry.count < entry.pts {
            self.pending.push(Pending {
                item,
                users: users.clone(),
                chats: chats.clone(),
                deadline: now + GAP_TIMEOUT,
            });
        }
        // Otherwise it was already applied.
    }

    /// Applies the held updates that now follow on, and drops those that are behind.
    fn drain(&mut self, key: Key, now: Instant) {
        loop {
            let Some(local) = self.local(key).copied() else {
                self.pending
                    .retain(|pending| pending.item.entry.map(|entry| entry.key) != Some(key));
                return;
            };
            self.pending.retain(|pending| match pending.item.entry {
                Some(entry) if entry.key == key => local + entry.count <= entry.pts,
                _ => true,
            });
            let next = self.pending.iter().position(|pending| {
                matches!(pending.item.entry, Some(entry) if entry.key == key && local + entry.count == entry.pts)
            });
            let Some(index) = next else {
                return;
            };
            let pending = self.pending.remove(index);
            self.apply(pending.item, &pending.users, &pending.chats, now);
        }
    }

    /// What to do next: fetch a difference, or wait.
    ///
    /// `channel_hash` looks up the access hashes that the box itself was not sent.
    pub fn next_action(&mut self, now: Instant, bot: bool, channel_hash: &dyn Fn(i64) -> Option<i64>) -> Action {
        if self.state.is_none() {
            return Action::Wait(None);
        }

        // Gaps that didn't fill in time.
        let mut expired_channels = Vec::new();
        for pending in &self.pending {
            if pending.deadline <= now {
                match pending.item.entry.map(|entry| entry.key) {
                    Some(Key::Channel(id)) => expired_channels.push(id),
                    _ => self.need_difference = true,
                }
            }
        }
        self.channel_differences.extend(expired_channels);
        if self.pending_batches.iter().any(|batch| batch.deadline <= now) {
            self.need_difference = true;
        }
        if now >= self.last_activity + IDLE_TIMEOUT {
            self.need_difference = true;
        }

        let state = self.state.as_ref().expect("checked above");
        if self.need_difference {
            return Action::GetDifference(functions::updates::GetDifference {
                pts: state.pts,
                pts_limit: None,
                pts_total_limit: None,
                date: state.date,
                qts: state.qts,
                qts_limit: None,
            });
        }
        while let Some(&id) = self.channel_differences.iter().next() {
            let pts = self.state.as_ref().and_then(|state| state.channels.get(&id)).copied();
            let access_hash = self.channel_hashes.get(&id).copied().or_else(|| channel_hash(id));
            let (Some(pts), Some(access_hash)) = (pts, access_hash) else {
                // Without its hash the channel can't be asked about.
                self.forget_channel(id);
                continue;
            };
            let request = functions::updates::GetChannelDifference {
                force: false,
                channel: types::InputChannel {
                    channel_id: id,
                    access_hash,
                }
                .into(),
                filter: enums::ChannelMessagesFilter::Empty,
                pts,
                limit: if bot { 100_000 } else { 100 },
            };
            return Action::GetChannelDifference(id, request);
        }

        let gap = self.pending.iter().map(|pending| pending.deadline);
        let batches = self.pending_batches.iter().map(|batch| batch.deadline);
        let earliest = gap.chain(batches).min();
        let idle = self.last_activity + IDLE_TIMEOUT;
        Action::Wait(Some(earliest.map_or(idle, |earliest| earliest.min(idle))))
    }

    /// Takes in the answer to [`Action::GetDifference`].
    pub fn apply_difference(&mut self, difference: enums::updates::Difference, now: Instant) {
        self.last_activity = now;
        let (messages, encrypted, other, users, chats, new_state, done) = match difference {
            enums::updates::Difference::Empty(empty) => {
                if let Some(state) = &mut self.state {
                    state.date = empty.date;
                    state.seq = empty.seq;
                }
                self.difference_done(now);
                return;
            }
            enums::updates::Difference::TooLong(too_long) => {
                // Too much to fetch: start from where the server says.
                if let Some(state) = &mut self.state {
                    state.pts = too_long.pts;
                }
                return;
            }
            enums::updates::Difference::Difference(d) => (
                d.new_messages,
                d.new_encrypted_messages,
                d.other_updates,
                d.users,
                d.chats,
                d.state,
                true,
            ),
            enums::updates::Difference::Slice(d) => (
                d.new_messages,
                d.new_encrypted_messages,
                d.other_updates,
                d.users,
                d.chats,
                d.intermediate_state,
                false,
            ),
        };
        let enums::updates::State::State(new_state) = new_state;
        let (users, chats) = (Arc::new(users), Arc::new(chats));
        self.remember_hashes(&chats);

        for message in messages {
            let update = types::UpdateNewMessage {
                message,
                pts: new_state.pts,
                pts_count: 0,
            };
            self.emit(Some(update.into()), &users, &chats);
        }
        for message in encrypted {
            let update = types::UpdateNewEncryptedMessage {
                message,
                qts: new_state.qts,
            };
            self.emit(Some(update.into()), &users, &chats);
        }
        self.apply_other_updates(other, &users, &chats, now);

        if let Some(state) = &mut self.state {
            state.pts = new_state.pts;
            state.qts = new_state.qts;
            state.date = new_state.date;
            state.seq = new_state.seq;
        }
        if done {
            self.difference_done(now);
        }
    }

    /// The difference's other updates are already counted in its state,
    /// except those of channels, which have sequences of their own.
    fn apply_other_updates(&mut self, updates: Vec<enums::Update>, users: &Users, chats: &Chats, now: Instant) {
        for update in updates {
            let item = Item::new(update);
            let own_sequence = matches!(
                item.entry,
                Some(Entry {
                    key: Key::Channel(_),
                    ..
                })
            ) || matches!(item.update, Some(enums::Update::ChannelTooLong(_)));
            if own_sequence {
                self.apply(item, users, chats, now);
            } else {
                self.emit(item.update, users, chats);
            }
        }
    }

    fn difference_done(&mut self, now: Instant) {
        self.need_difference = false;
        // What was held is either in the difference or follows on from it.
        self.drain(Key::Common, now);
        self.drain(Key::Qts, now);
        self.drain_batches(now);
        // A batch that is still ahead will be fetched again if nothing fills it.
        for batch in &mut self.pending_batches {
            batch.deadline = now + GAP_TIMEOUT;
        }
    }

    /// Takes in the answer to [`Action::GetChannelDifference`].
    pub fn apply_channel_difference(&mut self, id: i64, difference: enums::updates::ChannelDifference, now: Instant) {
        self.last_activity = now;
        let (pts, done) = match difference {
            enums::updates::ChannelDifference::Empty(empty) => (Some(empty.pts), empty.r#final),
            enums::updates::ChannelDifference::TooLong(too_long) => {
                let (users, chats) = (Arc::new(too_long.users), Arc::new(too_long.chats));
                self.remember_hashes(&chats);
                let pts = match &too_long.dialog {
                    enums::Dialog::Dialog(dialog) => dialog.pts,
                    _ => None,
                };
                for message in too_long.messages {
                    let update = types::UpdateNewChannelMessage {
                        message,
                        pts: pts.unwrap_or(0),
                        pts_count: 0,
                    };
                    self.emit(Some(update.into()), &users, &chats);
                }
                (pts, too_long.r#final)
            }
            enums::updates::ChannelDifference::ChannelDifference(d) => {
                let (users, chats) = (Arc::new(d.users), Arc::new(d.chats));
                self.remember_hashes(&chats);
                for message in d.new_messages {
                    let update = types::UpdateNewChannelMessage {
                        message,
                        pts: d.pts,
                        pts_count: 0,
                    };
                    self.emit(Some(update.into()), &users, &chats);
                }
                for update in d.other_updates {
                    self.emit(Some(update), &users, &chats);
                }
                (Some(d.pts), d.r#final)
            }
        };
        if let (Some(pts), Some(state)) = (pts, &mut self.state) {
            state.channels.insert(id, pts);
        }
        if done {
            self.channel_differences.remove(&id);
            self.drain(Key::Channel(id), now);
        }
    }

    /// Fetches what may have been missed even without a sign of a gap:
    /// with `common`, the updates outside channels, and the channels in
    /// `channels` (or, with `all_channels`, every channel whose place is
    /// known). Channels whose place isn't known are left alone.
    pub fn recover(&mut self, recovery: &Recovery) {
        let Some(state) = &self.state else {
            return;
        };
        self.need_difference |= recovery.common;
        if recovery.all_channels {
            self.channel_differences.extend(state.channels.keys().copied());
        } else {
            // Those whose place isn't known are dropped as their turn comes.
            self.channel_differences.extend(recovery.channels.iter().copied());
        }
    }

    /// The channel can't be asked about, as when the account left it.
    pub fn forget_channel(&mut self, id: i64) {
        self.channel_differences.remove(&id);
        if let Some(state) = &mut self.state {
            state.channels.remove(&id);
        }
        self.pending
            .retain(|pending| pending.item.entry.map(|entry| entry.key) != Some(Key::Channel(id)));
    }
}

fn peer_user(user_id: i64) -> enums::Peer {
    types::PeerUser { user_id }.into()
}

/// The full message that `updateShortMessage` stands for.
fn short_message(short: types::UpdateShortMessage, self_id: Option<i64>) -> enums::Update {
    // An outgoing message was sent by this account, to `user_id`.
    let from = if short.out { self_id.unwrap_or(0) } else { short.user_id };
    let message = message_from_short(
        ShortFields {
            out: short.out,
            mentioned: short.mentioned,
            media_unread: short.media_unread,
            silent: short.silent,
            id: short.id,
            message: short.message,
            date: short.date,
            fwd_from: short.fwd_from,
            via_bot_id: short.via_bot_id,
            reply_to: short.reply_to,
            entities: short.entities,
            ttl_period: short.ttl_period,
        },
        peer_user(from),
        peer_user(short.user_id),
    );
    types::UpdateNewMessage {
        message,
        pts: short.pts,
        pts_count: short.pts_count,
    }
    .into()
}

/// The full message that `updateShortChatMessage` stands for.
fn short_chat_message(short: types::UpdateShortChatMessage, _self_id: Option<i64>) -> enums::Update {
    let message = message_from_short(
        ShortFields {
            out: short.out,
            mentioned: short.mentioned,
            media_unread: short.media_unread,
            silent: short.silent,
            id: short.id,
            message: short.message,
            date: short.date,
            fwd_from: short.fwd_from,
            via_bot_id: short.via_bot_id,
            reply_to: short.reply_to,
            entities: short.entities,
            ttl_period: short.ttl_period,
        },
        peer_user(short.from_id),
        types::PeerChat { chat_id: short.chat_id }.into(),
    );
    types::UpdateNewMessage {
        message,
        pts: short.pts,
        pts_count: short.pts_count,
    }
    .into()
}

/// The fields that both short forms carry.
pub(crate) struct ShortFields {
    pub out: bool,
    pub mentioned: bool,
    pub media_unread: bool,
    pub silent: bool,
    pub id: i32,
    pub message: String,
    pub date: i32,
    pub fwd_from: Option<enums::MessageFwdHeader>,
    pub via_bot_id: Option<i64>,
    pub reply_to: Option<enums::MessageReplyHeader>,
    pub entities: Option<Vec<enums::MessageEntity>>,
    pub ttl_period: Option<i32>,
}

pub(crate) fn message_from_short(short: ShortFields, from: enums::Peer, peer: enums::Peer) -> enums::Message {
    types::Message {
        out: short.out,
        mentioned: short.mentioned,
        media_unread: short.media_unread,
        silent: short.silent,
        post: false,
        from_scheduled: false,
        legacy: false,
        edit_hide: false,
        pinned: false,
        noforwards: false,
        invert_media: false,
        offline: false,
        video_processing_pending: false,
        paid_suggested_post_stars: false,
        paid_suggested_post_ton: false,
        id: short.id,
        from_id: Some(from),
        from_boosts_applied: None,
        from_rank: None,
        peer_id: peer,
        saved_peer_id: None,
        fwd_from: short.fwd_from,
        via_bot_id: short.via_bot_id,
        via_business_bot_id: None,
        guestchat_via_from: None,
        reply_to: short.reply_to,
        date: short.date,
        message: short.message,
        media: None,
        reply_markup: None,
        entities: short.entities,
        views: None,
        forwards: None,
        replies: None,
        edit_date: None,
        post_author: None,
        grouped_id: None,
        reactions: None,
        restriction_reason: None,
        ttl_period: short.ttl_period,
        quick_reply_shortcut_id: None,
        effect: None,
        factcheck: None,
        report_delivery_until_date: None,
        paid_message_stars: None,
        suggested_post: None,
        schedule_repeat_period: None,
        summary_from_language: None,
        rich_message: None,
    }
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    const ME: i64 = 1000;
    const CHANNEL: i64 = 77;
    const HASH: i64 = 0x7a5;

    fn state(pts: i32, qts: i32, seq: i32) -> UpdateState {
        UpdateState {
            pts,
            qts,
            date: 1_700_000_000,
            seq,
            channels: BTreeMap::new(),
        }
    }

    fn tracking(now: Instant) -> MessageBox {
        let mut mbox = MessageBox::new(now);
        mbox.set_self_id(Some(ME));
        mbox.set_state(state(10, 5, 3), false, now);
        mbox
    }

    fn message(id: i32, peer: enums::Peer) -> enums::Message {
        types::MessageEmpty {
            id,
            peer_id: Some(peer),
        }
        .into()
    }

    fn new_message(id: i32, pts: i32) -> enums::Update {
        types::UpdateNewMessage {
            message: message(id, peer_user(5)),
            pts,
            pts_count: 1,
        }
        .into()
    }

    fn new_channel_message(id: i32, pts: i32) -> enums::Update {
        types::UpdateNewChannelMessage {
            message: message(id, types::PeerChannel { channel_id: CHANNEL }.into()),
            pts,
            pts_count: 1,
        }
        .into()
    }

    fn bot_stopped(qts: i32) -> enums::Update {
        types::UpdateBotStopped {
            user_id: 5,
            date: 1_700_000_000,
            stopped: true,
            qts,
        }
        .into()
    }

    fn short(update: enums::Update) -> enums::Updates {
        types::UpdateShort {
            update,
            date: 1_700_000_100,
        }
        .into()
    }

    fn batch(updates: Vec<enums::Update>, chats: Vec<enums::Chat>, seq: i32) -> enums::Updates {
        types::Updates {
            updates,
            users: Vec::new(),
            chats,
            date: 1_700_000_200,
            seq,
        }
        .into()
    }

    fn channel_chat() -> enums::Chat {
        types::ChannelForbidden {
            broadcast: true,
            megagroup: false,
            monoforum: false,
            id: CHANNEL,
            access_hash: HASH,
            title: "news".into(),
            until_date: None,
        }
        .into()
    }

    fn message_id(message: &enums::Message) -> i32 {
        match message {
            enums::Message::Empty(m) => m.id,
            enums::Message::Message(m) => m.id,
            enums::Message::Service(m) => m.id,
        }
    }

    /// What is ready, in order: message ids, and `q` and the qts for bot events.
    fn ready(mbox: &mut MessageBox) -> Vec<String> {
        std::iter::from_fn(|| mbox.pop())
            .map(|update| match update.update {
                enums::Update::NewMessage(u) => format!("m{}", message_id(&u.message)),
                enums::Update::NewChannelMessage(u) => format!("c{}", message_id(&u.message)),
                enums::Update::BotStopped(u) => format!("q{}", u.qts),
                other => format!("{other:?}"),
            })
            .collect()
    }

    fn difference(messages: Vec<i32>, pts: i32, qts: i32, seq: i32) -> enums::updates::Difference {
        let new_state: enums::updates::State = types::updates::State {
            pts,
            qts,
            date: 1_700_000_300,
            seq,
            unread_count: 0,
        }
        .into();
        types::updates::Difference {
            topics: None,
            new_messages: messages.into_iter().map(|id| message(id, peer_user(5))).collect(),
            new_encrypted_messages: Vec::new(),
            other_updates: Vec::new(),
            chats: Vec::new(),
            users: Vec::new(),
            state: new_state,
        }
        .into()
    }

    fn is_wait(action: &Action) -> bool {
        matches!(action, Action::Wait(_))
    }

    #[test]
    fn updates_in_order_go_straight_through() {
        let now = Instant::now();
        let mut mbox = tracking(now);
        mbox.process(short(new_message(1, 11)), now);
        mbox.process(short(new_message(2, 12)), now);
        // A repeat of one that was applied.
        mbox.process(short(new_message(2, 12)), now);
        assert_eq!(ready(&mut mbox), ["m1", "m2"]);
        assert_eq!(mbox.state().unwrap().pts, 12);
        assert!(is_wait(&mbox.next_action(now, false, &|_| None)));
    }

    #[test]
    fn a_late_update_fills_its_gap() {
        let now = Instant::now();
        let mut mbox = tracking(now);
        mbox.process(short(new_message(2, 12)), now);
        assert_eq!(ready(&mut mbox), Vec::<String>::new());
        // It waits for the one before it, but not forever.
        assert_eq!(
            mbox.next_action(now, false, &|_| None),
            Action::Wait(Some(now + GAP_TIMEOUT))
        );

        mbox.process(short(new_message(1, 11)), now + Duration::from_millis(100));
        assert_eq!(ready(&mut mbox), ["m1", "m2"]);
        assert_eq!(mbox.state().unwrap().pts, 12);
        assert!(is_wait(
            &mbox.next_action(now + Duration::from_secs(1), false, &|_| None)
        ));
    }

    #[test]
    fn a_gap_that_stays_open_fetches_the_difference() {
        let now = Instant::now();
        let mut mbox = tracking(now);
        mbox.process(short(new_message(3, 13)), now);

        let later = now + GAP_TIMEOUT;
        let Action::GetDifference(request) = mbox.next_action(later, false, &|_| None) else {
            panic!("no difference asked for");
        };
        assert_eq!((request.pts, request.qts, request.date), (10, 5, 1_700_000_000));

        // The difference has the missing messages, and the held one too.
        mbox.apply_difference(difference(vec![1, 2, 3], 13, 5, 4), later);
        assert_eq!(ready(&mut mbox), ["m1", "m2", "m3"]);
        assert_eq!(
            mbox.state().unwrap(),
            &UpdateState {
                date: 1_700_000_300,
                ..state(13, 5, 4)
            }
        );
        assert!(is_wait(&mbox.next_action(later, false, &|_| None)));
    }

    #[test]
    fn a_slice_is_followed_by_more() {
        let now = Instant::now();
        let mut mbox = tracking(now);
        mbox.process(enums::Updates::TooLong, now);
        assert!(matches!(
            mbox.next_action(now, false, &|_| None),
            Action::GetDifference(_)
        ));

        let enums::updates::Difference::Difference(whole) = difference(vec![1], 11, 5, 3) else {
            unreachable!()
        };
        let slice = types::updates::DifferenceSlice {
            topics: None,
            new_messages: whole.new_messages,
            new_encrypted_messages: Vec::new(),
            other_updates: Vec::new(),
            chats: Vec::new(),
            users: Vec::new(),
            intermediate_state: whole.state,
        };
        mbox.apply_difference(slice.into(), now);
        let Action::GetDifference(request) = mbox.next_action(now, false, &|_| None) else {
            panic!("a slice is not the end");
        };
        assert_eq!(request.pts, 11);
        mbox.apply_difference(difference(vec![2], 12, 5, 3), now);
        assert_eq!(ready(&mut mbox), ["m1", "m2"]);
        assert!(is_wait(&mbox.next_action(now, false, &|_| None)));

        mbox.apply_difference(types::updates::DifferenceTooLong { pts: 500 }.into(), now);
        assert_eq!(mbox.state().unwrap().pts, 500);
    }

    #[test]
    fn bot_events_follow_their_own_sequence() {
        let now = Instant::now();
        let mut mbox = tracking(now);
        mbox.process(short(bot_stopped(7)), now);
        mbox.process(short(new_message(1, 11)), now);
        mbox.process(short(bot_stopped(6)), now);
        assert_eq!(ready(&mut mbox), ["m1", "q6", "q7"]);
        assert_eq!((mbox.state().unwrap().pts, mbox.state().unwrap().qts), (11, 7));
    }

    #[test]
    fn batches_follow_their_seq() {
        let now = Instant::now();
        let mut mbox = tracking(now);
        // seq 5 comes before seq 4, and waits for it.
        mbox.process(batch(vec![new_message(2, 12)], Vec::new(), 5), now);
        assert_eq!(ready(&mut mbox), Vec::<String>::new());
        mbox.process(batch(vec![new_message(1, 11)], Vec::new(), 4), now);
        assert_eq!(ready(&mut mbox), ["m1", "m2"]);
        assert_eq!(mbox.state().unwrap().seq, 5);

        // One that was applied before is dropped as a whole.
        mbox.process(batch(vec![new_message(9, 19)], Vec::new(), 5), now);
        assert_eq!(ready(&mut mbox), Vec::<String>::new());

        // One that nothing fills leads to the difference.
        mbox.process(batch(vec![new_message(3, 13)], Vec::new(), 9), now);
        assert!(is_wait(&mbox.next_action(now, false, &|_| None)));
        assert!(matches!(
            mbox.next_action(now + GAP_TIMEOUT, false, &|_| None),
            Action::GetDifference(_)
        ));
    }

    #[test]
    fn a_channel_with_a_gap_fetches_its_own_difference() {
        let now = Instant::now();
        let mut mbox = tracking(now);
        // The first update of a channel starts its sequence.
        mbox.process(batch(vec![new_channel_message(1, 100)], vec![channel_chat()], 0), now);
        assert_eq!(mbox.state().unwrap().channels[&CHANNEL], 100);
        mbox.process(short(new_channel_message(3, 102)), now);
        assert_eq!(ready(&mut mbox), ["c1"]);

        let later = now + GAP_TIMEOUT;
        let Action::GetChannelDifference(id, request) = mbox.next_action(later, false, &|_| None) else {
            panic!("no channel difference asked for");
        };
        assert_eq!((id, request.pts, request.limit), (CHANNEL, 100, 100));
        assert_eq!(
            request.channel,
            types::InputChannel {
                channel_id: CHANNEL,
                access_hash: HASH
            }
            .into()
        );

        // Not the last part: it asks again.
        let part = types::updates::ChannelDifference {
            r#final: false,
            pts: 101,
            timeout: None,
            topics: None,
            new_messages: vec![message(2, types::PeerChannel { channel_id: CHANNEL }.into())],
            other_updates: Vec::new(),
            chats: Vec::new(),
            users: Vec::new(),
        };
        mbox.apply_channel_difference(CHANNEL, part.into(), later);
        let Action::GetChannelDifference(_, request) = mbox.next_action(later, true, &|_| None) else {
            panic!("no second request");
        };
        // Bots may fetch more at once.
        assert_eq!((request.pts, request.limit), (101, 100_000));

        let rest = types::updates::ChannelDifferenceEmpty {
            r#final: true,
            pts: 101,
            timeout: None,
        };
        mbox.apply_channel_difference(CHANNEL, rest.into(), later);
        // The held update follows on from the difference.
        assert_eq!(ready(&mut mbox), ["c2", "c3"]);
        assert_eq!(mbox.state().unwrap().channels[&CHANNEL], 102);
        assert!(is_wait(&mbox.next_action(later, false, &|_| None)));
    }

    #[test]
    fn a_channel_without_its_hash_is_forgotten() {
        let now = Instant::now();
        let mut mbox = tracking(now);
        mbox.process(short(new_channel_message(1, 100)), now);
        mbox.process(short(new_channel_message(3, 102)), now);
        assert!(is_wait(&mbox.next_action(now + GAP_TIMEOUT, false, &|_| None)));
        assert!(!mbox.state().unwrap().channels.contains_key(&CHANNEL));
        assert_eq!(ready(&mut mbox), ["c1"]);
    }

    #[test]
    fn a_channel_hash_can_come_from_the_peer_cache() {
        let now = Instant::now();
        let mut mbox = tracking(now);
        mbox.process(short(new_channel_message(1, 100)), now);
        mbox.process(short(new_channel_message(3, 102)), now);
        let lookup = |id: i64| (id == CHANNEL).then_some(HASH);
        let Action::GetChannelDifference(_, request) = mbox.next_action(now + GAP_TIMEOUT, false, &lookup) else {
            panic!("no channel difference asked for");
        };
        assert_eq!(
            request.channel,
            types::InputChannel {
                channel_id: CHANNEL,
                access_hash: HASH
            }
            .into()
        );
    }

    fn recovery(common: bool, all_channels: bool, channels: &[i64]) -> Recovery {
        Recovery {
            common,
            all_channels,
            channels: channels.iter().copied().collect(),
        }
    }

    #[test]
    fn recovering_asks_for_what_it_was_told_to() {
        let now = Instant::now();
        let lookup = |id: i64| (id == CHANNEL).then_some(HASH);
        assert!(Recovery::default().is_empty());
        assert!(!recovery(false, false, &[1]).is_empty());
        assert!(!recovery(false, true, &[]).is_empty());

        let mut added = Recovery::default();
        added.add(PeerId::Channel(CHANNEL));
        assert_eq!(added, recovery(false, false, &[CHANNEL]));
        added.add(PeerId::Chat(3));
        assert_eq!(added, recovery(true, false, &[CHANNEL]));
        let mut added = Recovery::default();
        added.add(PeerId::User(5));
        assert_eq!(added, recovery(true, false, &[]));

        // Before the state is known, nothing.
        let mut mbox = MessageBox::new(now);
        mbox.recover(&recovery(true, true, &[]));
        assert!(matches!(mbox.next_action(now, false, &lookup), Action::Wait(None)));

        // Outside channels: the common difference, from where it stands.
        let mut mbox = tracking(now);
        mbox.recover(&recovery(true, false, &[]));
        let Action::GetDifference(request) = mbox.next_action(now, false, &lookup) else {
            panic!("no difference asked for");
        };
        assert_eq!((request.pts, request.qts), (10, 5));

        // A channel whose place is known; others are left alone.
        let mut mbox = tracking(now);
        mbox.process(short(new_channel_message(1, 100)), now);
        assert_eq!(ready(&mut mbox), ["c1"]);
        mbox.recover(&recovery(false, false, &[CHANNEL + 1]));
        assert!(is_wait(&mbox.next_action(now, false, &lookup)));
        mbox.recover(&recovery(false, false, &[CHANNEL]));
        let Action::GetChannelDifference(id, request) = mbox.next_action(now, false, &lookup) else {
            panic!("no channel difference asked for");
        };
        assert_eq!((id, request.pts), (CHANNEL, 100));

        // Every known channel.
        let mut mbox = tracking(now);
        mbox.process(short(new_channel_message(1, 100)), now);
        mbox.recover(&recovery(false, true, &[]));
        let Action::GetChannelDifference(id, _) = mbox.next_action(now, false, &lookup) else {
            panic!("no channel difference asked for");
        };
        assert_eq!(id, CHANNEL);
    }

    #[test]
    fn channel_too_long_asks_for_the_channel() {
        let now = Instant::now();
        let mut mbox = tracking(now);
        let too_long = types::UpdateChannelTooLong {
            channel_id: CHANNEL,
            pts: Some(40),
            last_msg_id: None,
            last_msg_date: None,
        };
        mbox.process(batch(vec![too_long.into()], vec![channel_chat()], 0), now);
        let Action::GetChannelDifference(_, request) = mbox.next_action(now, false, &|_| None) else {
            panic!("no channel difference asked for");
        };
        assert_eq!(request.pts, 40);
    }

    #[test]
    fn short_messages_become_whole_ones() {
        let now = Instant::now();
        let mut mbox = tracking(now);
        let sent = types::UpdateShortMessage {
            out: true,
            mentioned: false,
            media_unread: false,
            silent: false,
            id: 9,
            user_id: 5,
            message: "hi".into(),
            pts: 11,
            pts_count: 1,
            date: 1_700_000_500,
            fwd_from: None,
            via_bot_id: None,
            reply_to: None,
            entities: None,
            ttl_period: None,
        };
        mbox.process(sent.into(), now);
        let update = mbox.pop().unwrap();
        let enums::Update::NewMessage(new) = update.update else {
            panic!("not a new message");
        };
        let enums::Message::Message(message) = new.message else {
            panic!("not a whole message");
        };
        assert_eq!((message.id, message.message.as_str(), message.out), (9, "hi", true));
        assert_eq!(message.from_id, Some(peer_user(ME)));
        assert_eq!(message.peer_id, peer_user(5));
        assert_eq!(new.pts, 11);
    }

    #[test]
    fn a_sent_message_moves_the_sequence_and_shows_nothing() {
        let now = Instant::now();
        let mut mbox = tracking(now);
        let sent = types::UpdateShortSentMessage {
            out: true,
            id: 9,
            pts: 11,
            pts_count: 1,
            date: 1_700_000_500,
            media: None,
            entities: None,
            ttl_period: None,
        };
        mbox.process(short(new_message(2, 12)), now);
        mbox.process(sent.into(), now);
        assert_eq!(ready(&mut mbox), ["m2"]);
        assert_eq!(mbox.state().unwrap().pts, 12);
    }

    #[test]
    fn without_a_state_nothing_is_checked() {
        let now = Instant::now();
        let mut mbox = MessageBox::new(now);
        mbox.process(short(new_message(2, 50)), now);
        mbox.process(short(new_message(1, 20)), now);
        assert_eq!(ready(&mut mbox), ["m2", "m1"]);
        assert_eq!(
            mbox.next_action(now + IDLE_TIMEOUT, false, &|_| None),
            Action::Wait(None)
        );
    }

    #[test]
    fn silence_and_new_sessions_fetch_the_difference() {
        let now = Instant::now();
        let mut mbox = tracking(now);
        assert_eq!(
            mbox.next_action(now, false, &|_| None),
            Action::Wait(Some(now + IDLE_TIMEOUT))
        );
        assert!(matches!(
            mbox.next_action(now + IDLE_TIMEOUT, false, &|_| None),
            Action::GetDifference(_)
        ));

        let mut mbox = tracking(now);
        mbox.new_session();
        assert!(matches!(
            mbox.next_action(now, false, &|_| None),
            Action::GetDifference(_)
        ));

        let mut mbox = MessageBox::new(now);
        mbox.set_state(state(10, 5, 3), true, now);
        assert!(matches!(
            mbox.next_action(now, false, &|_| None),
            Action::GetDifference(_)
        ));
    }
}
