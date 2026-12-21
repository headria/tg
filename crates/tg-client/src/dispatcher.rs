//! Handlers for updates, chosen by filters, as a bot is usually written.
//!
//! ```no_run
//! # async fn example(client: tg_client::Client) -> Result<(), tg_client::Error> {
//! use tg_client::dispatcher::Dispatcher;
//! use tg_client::filters;
//! use tg_client::keyboard::{self, InlineButton};
//! use tg_client::{CallbackAnswer, InputMessage};
//!
//! Dispatcher::new()
//!     .on_message(filters::command(&["start"]) & filters::private(), |ctx, message| async move {
//!         let buttons = keyboard::inline([vec![InlineButton::callback("Press me", "pressed")]]);
//!         let reply = InputMessage::text("Hello!").reply_markup(buttons);
//!         ctx.client.send_message(message.chat().unwrap(), reply).await?;
//!         Ok(())
//!     })
//!     .on_callback_query(filters::data("pressed"), |ctx, query| async move {
//!         query.answer(&ctx.client, CallbackAnswer::text("Pressed")).await?;
//!         Ok(())
//!     })
//!     .run(client)
//!     .await
//! # }
//! ```
//!
//! Handlers are kept in groups, run in order of their number (0 unless
//! [`group`](Dispatcher::group) says otherwise). In each group, the first
//! handler whose filter matches runs; then the next group gets its turn,
//! unless the handler returned [`StopPropagation`]. Updates are handled
//! concurrently, a few at a time; [`sequential`](Dispatcher::sequential)
//! takes them one by one, in order.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use tg_tl::{enums, types};

pub use crate::events::{
    BotStopped, BusinessCallbackQuery, BusinessConnection, BusinessMessage, ChatBoost, ChatMemberUpdate,
    DeletedBusinessMessages, DeletedEphemeralMessages, EphemeralCallbackQuery, GuestQuery, ManagedBot, MessageReaction,
    MessageReactionCount, PaidMediaPurchase, PollAnswer, PollUpdate, StoppedGeneration, UserStatusUpdate, WidgetQuery,
    WidgetSource,
};
use crate::filters::Filter;
use crate::peers::PeerId;
use crate::{
    CallbackAnswer, Client, ConnectionEvent, EphemeralMessage, Error, InlineAnswer, InlineArticle, InputMessage,
    InviteLink, Message, OrderInfo, ShippingAddress, ShippingOption, Story, Update,
};

/// What a handler may fail with.
pub type BoxError = Box<dyn std::error::Error + Send + Sync>;
pub type HandlerResult = Result<(), BoxError>;
type BoxFuture = Pin<Box<dyn Future<Output = HandlerResult> + Send>>;

/// Returned from a handler, as `Err(StopPropagation.into())`, to keep the
/// groups after its own from seeing the update. Not an error.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StopPropagation;

impl fmt::Display for StopPropagation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("stop propagation")
    }
}

impl std::error::Error for StopPropagation {}

/// The signed-in account, as handlers and filters need it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Me {
    pub id: i64,
    pub username: Option<String>,
    pub bot: bool,
}

/// What every handler gets: the client, and who it is signed in as.
#[derive(Clone)]
pub struct Context {
    pub client: Client,
    pub me: Arc<Me>,
}

/// A user's press of a button under a bot's message.
#[derive(Debug, Clone, PartialEq)]
pub struct CallbackQuery {
    pub id: i64,
    pub user: PeerId,
    /// The chat of the message whose button it was; `None` for a message
    /// sent inline, which [`inline_message_id`](Self::inline_message_id) names.
    pub chat: Option<PeerId>,
    pub message_id: Option<i32>,
    pub inline_message_id: Option<enums::InputBotInlineMessageID>,
    pub data: Option<Vec<u8>>,
    /// The game's short name, for a game's button.
    pub game: Option<String>,
    /// The same for presses in the same chat, as for high scores.
    pub chat_instance: i64,
}

impl CallbackQuery {
    /// The data as text, if it is UTF-8.
    pub fn data_str(&self) -> Option<&str> {
        std::str::from_utf8(self.data.as_deref()?).ok()
    }

    /// Answers it. Every query needs an answer, if only an empty one.
    pub async fn answer(&self, client: &Client, answer: CallbackAnswer) -> Result<(), Error> {
        client.answer_callback_query(self.id, answer).await
    }

    /// Edits the message whose button was pressed, wherever it is.
    pub async fn edit_message(&self, client: &Client, message: impl Into<InputMessage>) -> Result<(), Error> {
        match (&self.inline_message_id, self.chat, self.message_id) {
            (Some(id), _, _) => client.edit_inline_message(id, message).await,
            (None, Some(chat), Some(id)) => client.edit_message(chat, id, message).await.map(drop),
            _ => Err(Error::Unexpected("the query names no message")),
        }
    }
}

/// What a user is typing after the bot's username, from any chat.
#[derive(Debug, Clone, PartialEq)]
pub struct InlineQuery {
    pub id: i64,
    pub user: PeerId,
    pub query: String,
    /// What the bot's last answer gave as `next_offset`, for more results.
    pub offset: String,
    /// The kind of chat that the user types in, if known.
    pub chat_type: Option<enums::InlineQueryPeerType>,
    /// Where the user is, for bots that ask for it.
    pub location: Option<(f64, f64)>,
}

impl InlineQuery {
    pub async fn answer(
        &self,
        client: &Client,
        results: Vec<InlineArticle>,
        answer: InlineAnswer,
    ) -> Result<(), Error> {
        client.answer_inline_query(self.id, results, answer).await
    }
}

/// A result of an inline query that a user chose and sent, for bots that
/// asked @BotFather for these.
#[derive(Debug, Clone, PartialEq)]
pub struct ChosenInlineResult {
    pub result_id: String,
    pub user: PeerId,
    pub query: String,
    /// The message that it became, to edit, when it has buttons.
    pub inline_message_id: Option<enums::InputBotInlineMessageID>,
}

/// Someone asked to join a group or channel that the bot is an admin of,
/// by a link that needs approval.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JoinRequest {
    pub chat: PeerId,
    pub user: PeerId,
    /// When they asked, in seconds since 1970.
    pub date: i32,
    /// What they wrote with the request.
    pub about: String,
    /// The link they used.
    pub link: Option<InviteLink>,
}

impl JoinRequest {
    /// Lets them in.
    pub async fn approve(&self, client: &Client) -> Result<(), Error> {
        client.answer_join_request(self.chat, self.user, true).await
    }

    /// Turns them away.
    pub async fn decline(&self, client: &Client) -> Result<(), Error> {
        client.answer_join_request(self.chat, self.user, false).await
    }
}

/// Messages that were deleted. Outside channels and supergroups, the update
/// doesn't say which chat they were in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeletedMessages {
    pub chat: Option<PeerId>,
    pub ids: Vec<i32>,
}

/// A story that was deleted, or that expired for those who can't see it
/// any more.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeletedStory {
    pub chat: PeerId,
    pub id: i32,
}

/// A user is about to pay for an invoice of the bot's. The bot must answer
/// within ten seconds, or the payment is cancelled.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreCheckoutQuery {
    pub id: i64,
    pub user: PeerId,
    /// The invoice's payload.
    pub payload: Vec<u8>,
    pub currency: String,
    /// What is paid, in the currency's smallest units, tip and shipping included.
    pub total_amount: i64,
    pub shipping_option_id: Option<String>,
    pub info: Option<OrderInfo>,
}

impl PreCheckoutQuery {
    /// Lets the payment go ahead.
    pub async fn approve(&self, client: &Client) -> Result<(), Error> {
        client.answer_pre_checkout_query(self.id, None).await
    }

    /// Stops it, telling the user why.
    pub async fn decline(&self, client: &Client, error: &str) -> Result<(), Error> {
        client.answer_pre_checkout_query(self.id, Some(error)).await
    }
}

/// A user gave the address to ship to, for an invoice with a flexible price.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShippingQuery {
    pub id: i64,
    pub user: PeerId,
    pub payload: Vec<u8>,
    pub address: ShippingAddress,
}

impl ShippingQuery {
    /// The ways the order may be shipped there.
    pub async fn answer(&self, client: &Client, options: Vec<ShippingOption>) -> Result<(), Error> {
        client.answer_shipping_query(self.id, Ok(options)).await
    }

    /// It can't be shipped there, and why.
    pub async fn decline(&self, client: &Client, error: impl Into<String>) -> Result<(), Error> {
        client.answer_shipping_query(self.id, Err(error.into())).await
    }
}

/// An update, as handlers see it.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    NewMessage(Message),
    EditedMessage(Message),
    DeletedMessages(DeletedMessages),
    CallbackQuery(CallbackQuery),
    InlineQuery(InlineQuery),
    ChosenInlineResult(ChosenInlineResult),
    JoinRequest(JoinRequest),
    PreCheckoutQuery(PreCheckoutQuery),
    ShippingQuery(ShippingQuery),
    /// A story posted or edited.
    Story(Story),
    DeletedStory(DeletedStory),
    ChatMember(ChatMemberUpdate),
    BotStopped(BotStopped),
    UserStatus(UserStatusUpdate),
    MessageReaction(MessageReaction),
    MessageReactionCount(MessageReactionCount),
    Poll(PollUpdate),
    PollAnswer(PollAnswer),
    BusinessConnection(BusinessConnection),
    BusinessMessage(BusinessMessage),
    EditedBusinessMessage(BusinessMessage),
    DeletedBusinessMessages(DeletedBusinessMessages),
    ChatBoost(ChatBoost),
    PaidMediaPurchase(PaidMediaPurchase),
    /// A message scheduled in a chat, by this account or another session of it.
    ScheduledMessage(Message),
    EphemeralMessage(EphemeralMessage),
    EditedEphemeralMessage(EphemeralMessage),
    DeletedEphemeralMessages(DeletedEphemeralMessages),
    EphemeralCallbackQuery(EphemeralCallbackQuery),
    BusinessCallbackQuery(BusinessCallbackQuery),
    GuestQuery(GuestQuery),
    ManagedBot(ManagedBot),
    WidgetQuery(WidgetQuery),
    /// A query from a copy of a widget that a user shared.
    SharedWidgetQuery(WidgetQuery),
    StoppedGeneration(StoppedGeneration),
    /// Anything else: see [`Dispatcher::on_raw`].
    Other,
}

impl Event {
    /// The chat that the event is about, when there is one.
    pub fn chat(&self) -> Option<PeerId> {
        match self {
            Self::NewMessage(message) | Self::EditedMessage(message) | Self::ScheduledMessage(message) => {
                message.chat()
            }
            Self::DeletedMessages(deleted) => deleted.chat,
            Self::CallbackQuery(query) => query.chat,
            Self::JoinRequest(request) => Some(request.chat),
            Self::Story(story) => Some(story.chat),
            Self::DeletedStory(story) => Some(story.chat),
            Self::ChatMember(update) => Some(update.chat),
            Self::MessageReaction(reaction) => Some(reaction.chat),
            Self::MessageReactionCount(count) => Some(count.chat),
            Self::Poll(poll) => poll.chat,
            Self::BusinessMessage(business) | Self::EditedBusinessMessage(business) => business.message.chat(),
            Self::DeletedBusinessMessages(deleted) => Some(deleted.chat),
            Self::ChatBoost(boost) => Some(boost.chat),
            Self::EphemeralMessage(message) | Self::EditedEphemeralMessage(message) => message.chat,
            Self::DeletedEphemeralMessages(deleted) => Some(deleted.chat),
            Self::EphemeralCallbackQuery(query) => query.chat,
            Self::BusinessCallbackQuery(query) => query.message.chat(),
            Self::GuestQuery(query) => query.message.chat(),
            Self::WidgetQuery(query) | Self::SharedWidgetQuery(query) => match &query.source {
                WidgetSource::Message { chat, .. } => Some(*chat),
                _ => None,
            },
            Self::StoppedGeneration(stopped) => Some(stopped.chat),
            _ => None,
        }
    }

    /// The user (or chat) that the event came from, when there is one.
    pub fn user(&self) -> Option<PeerId> {
        match self {
            Self::NewMessage(message) | Self::EditedMessage(message) | Self::ScheduledMessage(message) => {
                message.sender()
            }
            Self::CallbackQuery(query) => Some(query.user),
            Self::InlineQuery(query) => Some(query.user),
            Self::ChosenInlineResult(chosen) => Some(chosen.user),
            Self::JoinRequest(request) => Some(request.user),
            Self::PreCheckoutQuery(query) => Some(query.user),
            Self::ShippingQuery(query) => Some(query.user),
            Self::Story(story) => story.from,
            Self::ChatMember(update) => Some(update.actor),
            Self::BotStopped(stopped) => Some(stopped.user),
            Self::UserStatus(status) => Some(status.user),
            Self::MessageReaction(reaction) => Some(reaction.actor),
            Self::PollAnswer(answer) => Some(answer.voter),
            Self::BusinessConnection(connection) => Some(connection.user),
            Self::BusinessMessage(business) | Self::EditedBusinessMessage(business) => business.message.sender(),
            Self::ChatBoost(boost) => boost.user,
            Self::PaidMediaPurchase(purchase) => Some(purchase.user),
            Self::EphemeralMessage(message) | Self::EditedEphemeralMessage(message) => Some(message.from),
            Self::EphemeralCallbackQuery(query) => Some(query.user),
            Self::BusinessCallbackQuery(query) => Some(query.user),
            Self::GuestQuery(query) => query.message.sender(),
            Self::ManagedBot(bot) => Some(bot.owner),
            Self::WidgetQuery(query) | Self::SharedWidgetQuery(query) => Some(query.user),
            Self::StoppedGeneration(stopped) => Some(stopped.user),
            _ => None,
        }
    }

    pub fn from_update(update: &enums::Update) -> Self {
        match update {
            enums::Update::NewMessage(update) => message_event(&update.message, false),
            enums::Update::NewChannelMessage(update) => message_event(&update.message, false),
            enums::Update::EditMessage(update) => message_event(&update.message, true),
            enums::Update::EditChannelMessage(update) => message_event(&update.message, true),
            enums::Update::DeleteMessages(update) => Self::DeletedMessages(DeletedMessages {
                chat: None,
                ids: update.messages.clone(),
            }),
            enums::Update::DeleteChannelMessages(update) => Self::DeletedMessages(DeletedMessages {
                chat: Some(PeerId::Channel(update.channel_id)),
                ids: update.messages.clone(),
            }),
            enums::Update::BotCallbackQuery(update) => Self::CallbackQuery(CallbackQuery {
                id: update.query_id,
                user: PeerId::User(update.user_id),
                chat: Some(PeerId::from_peer(&update.peer)),
                message_id: Some(update.msg_id),
                inline_message_id: None,
                data: update.data.clone(),
                game: update.game_short_name.clone(),
                chat_instance: update.chat_instance,
            }),
            enums::Update::InlineBotCallbackQuery(update) => Self::CallbackQuery(CallbackQuery {
                id: update.query_id,
                user: PeerId::User(update.user_id),
                chat: None,
                message_id: None,
                inline_message_id: Some(update.msg_id.clone()),
                data: update.data.clone(),
                game: update.game_short_name.clone(),
                chat_instance: update.chat_instance,
            }),
            enums::Update::BotInlineQuery(update) => Self::InlineQuery(InlineQuery {
                id: update.query_id,
                user: PeerId::User(update.user_id),
                query: update.query.clone(),
                offset: update.offset.clone(),
                chat_type: update.peer_type.clone(),
                location: update.geo.as_ref().and_then(geo_point),
            }),
            enums::Update::BotInlineSend(update) => Self::ChosenInlineResult(ChosenInlineResult {
                result_id: update.id.clone(),
                user: PeerId::User(update.user_id),
                query: update.query.clone(),
                inline_message_id: update.msg_id.clone(),
            }),
            enums::Update::BotChatInviteRequester(update) => Self::JoinRequest(JoinRequest {
                chat: PeerId::from_peer(&update.peer),
                user: PeerId::User(update.user_id),
                date: update.date,
                about: update.about.clone(),
                link: InviteLink::from_raw(&update.invite),
            }),
            enums::Update::BotPrecheckoutQuery(update) => Self::PreCheckoutQuery(PreCheckoutQuery {
                id: update.query_id,
                user: PeerId::User(update.user_id),
                payload: update.payload.clone(),
                currency: update.currency.clone(),
                total_amount: update.total_amount,
                shipping_option_id: update.shipping_option_id.clone(),
                info: update.info.as_ref().map(OrderInfo::from_raw),
            }),
            enums::Update::BotShippingQuery(update) => Self::ShippingQuery(ShippingQuery {
                id: update.query_id,
                user: PeerId::User(update.user_id),
                payload: update.payload.clone(),
                address: ShippingAddress::from_raw(&update.shipping_address),
            }),
            enums::Update::Story(update) => {
                let chat = PeerId::from_peer(&update.peer);
                match (Story::from_raw(chat, &update.story), &update.story) {
                    (Some(story), _) => Self::Story(story),
                    (None, enums::StoryItem::Deleted(deleted)) => {
                        Self::DeletedStory(DeletedStory { chat, id: deleted.id })
                    }
                    (None, _) => Self::Other,
                }
            }
            update => crate::events::event_of(update).unwrap_or(Self::Other),
        }
    }
}

fn message_event(message: &enums::Message, edited: bool) -> Event {
    if matches!(message, enums::Message::Empty(_)) {
        return Event::Other;
    }
    let message = Message::from(message.clone());
    if edited {
        Event::EditedMessage(message)
    } else {
        Event::NewMessage(message)
    }
}

fn geo_point(geo: &enums::GeoPoint) -> Option<(f64, f64)> {
    match geo {
        enums::GeoPoint::GeoPoint(types::GeoPoint { lat, long, .. }) => Some((*lat, *long)),
        enums::GeoPoint::Empty => None,
    }
}

/// One registered handler: it looks at an update and, when its kind and
/// filter match, returns what to run.
type Matcher = Arc<dyn Fn(&Context, &Update, &Event) -> Option<BoxFuture> + Send + Sync>;

/// Runs handlers for a client's updates. See [the module](self).
pub struct Dispatcher {
    table: Arc<Table>,
    group: i32,
    workers: usize,
    by_chat: bool,
    on_error: Arc<dyn Fn(BoxError) + Send + Sync>,
    on_start: Vec<Hook>,
    on_stop: Vec<Hook>,
    on_connect: Vec<ConnectionHook>,
    on_disconnect: Vec<ConnectionHook>,
}

/// The handlers by group, each with the set it came in.
#[derive(Default)]
struct Table {
    groups: std::sync::RwLock<BTreeMap<i32, Vec<(u64, Matcher)>>>,
    /// The id of the last set added through a [`DispatcherHandle`].
    last_set: std::sync::atomic::AtomicU64,
}

/// The set of the handlers that the dispatcher was built with.
const BUILT_IN: u64 = 0;

/// Adds handlers to a dispatcher and takes them away again, while it
/// runs. See [`Dispatcher::handle`].
#[derive(Clone)]
pub struct DispatcherHandle {
    table: Arc<Table>,
}

/// Handlers added together through a [`DispatcherHandle`], to take away
/// together.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct HandlerSet(u64);

impl DispatcherHandle {
    /// Adds the handlers of another dispatcher, in their groups, after
    /// those already in each group. Its hooks and settings are not taken.
    pub fn add(&self, handlers: Dispatcher) -> HandlerSet {
        let set = self.table.last_set.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
        let added = std::mem::take(&mut *handlers.table.groups.write().unwrap_or_else(|e| e.into_inner()));
        let mut groups = self.table.groups.write().unwrap_or_else(|e| e.into_inner());
        for (group, matchers) in added {
            let into = groups.entry(group).or_default();
            into.extend(matchers.into_iter().map(|(_, matcher)| (set, matcher)));
        }
        HandlerSet(set)
    }

    /// Takes away the handlers that were added as `set`. Returns whether
    /// they were there.
    pub fn remove(&self, set: HandlerSet) -> bool {
        let mut groups = self.table.groups.write().unwrap_or_else(|e| e.into_inner());
        let mut found = false;
        for matchers in groups.values_mut() {
            let before = matchers.len();
            matchers.retain(|(of, _)| *of != set.0);
            found |= matchers.len() != before;
        }
        found
    }
}

/// Something to run when the dispatcher starts or stops.
type Hook = Arc<dyn Fn(Context) -> BoxFuture + Send + Sync>;
/// Something to run when a connection to a data centre opens or breaks.
type ConnectionHook = Arc<dyn Fn(Context, i32) -> BoxFuture + Send + Sync>;
/// The updates waiting for their chat's turn, by chat, for chats whose
/// updates are being handled.
type Lanes = Arc<std::sync::Mutex<HashMap<PeerId, VecDeque<(Update, Event, tokio::sync::OwnedSemaphorePermit)>>>>;

impl Default for Dispatcher {
    fn default() -> Self {
        Self::new()
    }
}

/// A handler for one kind of event, chosen by a filter.
macro_rules! filtered_handler {
    ($(#[$doc:meta])* $name:ident, $variant:ident, $item:ty) => {
        $(#[$doc])*
        pub fn $name<H, F>(self, filter: Filter<$item>, handler: H) -> Self
        where
            H: Fn(Context, $item) -> F + Send + Sync + 'static,
            F: Future<Output = HandlerResult> + Send + 'static,
        {
            self.add(Arc::new(move |ctx, _, event| match event {
                Event::$variant(item) if filter.check(item, ctx) => Some(Box::pin(handler(ctx.clone(), item.clone()))),
                _ => None,
            }))
        }
    };
}

/// A handler for every event of one kind.
macro_rules! handler {
    ($(#[$doc:meta])* $name:ident, $variant:ident, $item:ty) => {
        $(#[$doc])*
        pub fn $name<H, F>(self, handler: H) -> Self
        where
            H: Fn(Context, $item) -> F + Send + Sync + 'static,
            F: Future<Output = HandlerResult> + Send + 'static,
        {
            self.add(Arc::new(move |ctx, _, event| match event {
                Event::$variant(item) => Some(Box::pin(handler(ctx.clone(), item.clone()))),
                _ => None,
            }))
        }
    };
}

impl Dispatcher {
    pub fn new() -> Self {
        Self {
            table: Arc::default(),
            group: 0,
            workers: 8,
            by_chat: false,
            on_error: Arc::new(|error| eprintln!("tg-client: a handler failed: {error}")),
            on_start: Vec::new(),
            on_stop: Vec::new(),
            on_connect: Vec::new(),
            on_disconnect: Vec::new(),
        }
    }

    /// Runs once the dispatcher knows who it runs as, before the first
    /// update. The client is connected by then.
    pub fn on_start<H, F>(mut self, hook: H) -> Self
    where
        H: Fn(Context) -> F + Send + Sync + 'static,
        F: Future<Output = HandlerResult> + Send + 'static,
    {
        self.on_start.push(Arc::new(move |ctx| Box::pin(hook(ctx))));
        self
    }

    /// Runs when [`run_until`](Self::run_until) stops, once the handlers
    /// that were running have finished.
    pub fn on_stop<H, F>(mut self, hook: H) -> Self
    where
        H: Fn(Context) -> F + Send + Sync + 'static,
        F: Future<Output = HandlerResult> + Send + 'static,
    {
        self.on_stop.push(Arc::new(move |ctx| Box::pin(hook(ctx))));
        self
    }

    /// Runs when a connection to a data centre opens again after it broke,
    /// or a new one opens, while the dispatcher runs; with the data
    /// centre's id.
    pub fn on_connect<H, F>(mut self, hook: H) -> Self
    where
        H: Fn(Context, i32) -> F + Send + Sync + 'static,
        F: Future<Output = HandlerResult> + Send + 'static,
    {
        self.on_connect
            .push(Arc::new(move |ctx, dc_id| Box::pin(hook(ctx, dc_id))));
        self
    }

    /// Runs when a connection to a data centre breaks, with its id. The
    /// client opens a new one by itself.
    pub fn on_disconnect<H, F>(mut self, hook: H) -> Self
    where
        H: Fn(Context, i32) -> F + Send + Sync + 'static,
        F: Future<Output = HandlerResult> + Send + 'static,
    {
        self.on_disconnect
            .push(Arc::new(move |ctx, dc_id| Box::pin(hook(ctx, dc_id))));
        self
    }

    /// Handlers added from now on go in this group.
    pub fn group(mut self, group: i32) -> Self {
        self.group = group;
        self
    }

    /// How many updates are handled at once.
    pub fn workers(mut self, workers: usize) -> Self {
        self.workers = workers.max(1);
        self
    }

    /// Handles updates one at a time, in the order they came.
    pub fn sequential(self) -> Self {
        self.workers(1)
    }

    /// Handles each chat's updates one at a time, in the order they came,
    /// and different chats' at once, as many as the
    /// [workers](Self::workers). Updates without a chat go by their
    /// [user](Event::user), and those with neither by nothing. The workers
    /// then count the updates taken in, waiting in their chat's turn or
    /// handled.
    pub fn in_order_by_chat(mut self) -> Self {
        self.by_chat = true;
        self
    }

    /// What to do with a handler's error, and with errors fetching updates.
    /// By default they are printed to standard error.
    pub fn on_error(mut self, on_error: impl Fn(BoxError) + Send + Sync + 'static) -> Self {
        self.on_error = Arc::new(on_error);
        self
    }

    fn add(self, matcher: Matcher) -> Self {
        let mut groups = self.table.groups.write().unwrap_or_else(|e| e.into_inner());
        groups.entry(self.group).or_default().push((BUILT_IN, matcher));
        drop(groups);
        self
    }

    /// A handle to add handlers and take them away again while the
    /// dispatcher runs.
    pub fn handle(&self) -> DispatcherHandle {
        DispatcherHandle {
            table: self.table.clone(),
        }
    }

    /// New messages, in any chat, the account's own included.
    pub fn on_message<H, F>(self, filter: Filter<Message>, handler: H) -> Self
    where
        H: Fn(Context, Message) -> F + Send + Sync + 'static,
        F: Future<Output = HandlerResult> + Send + 'static,
    {
        self.add(Arc::new(move |ctx, _, event| match event {
            Event::NewMessage(message) if filter.check(message, ctx) => {
                Some(Box::pin(handler(ctx.clone(), message.clone())))
            }
            _ => None,
        }))
    }

    /// Messages that were edited.
    pub fn on_edited_message<H, F>(self, filter: Filter<Message>, handler: H) -> Self
    where
        H: Fn(Context, Message) -> F + Send + Sync + 'static,
        F: Future<Output = HandlerResult> + Send + 'static,
    {
        self.add(Arc::new(move |ctx, _, event| match event {
            Event::EditedMessage(message) if filter.check(message, ctx) => {
                Some(Box::pin(handler(ctx.clone(), message.clone())))
            }
            _ => None,
        }))
    }

    pub fn on_deleted_messages<H, F>(self, handler: H) -> Self
    where
        H: Fn(Context, DeletedMessages) -> F + Send + Sync + 'static,
        F: Future<Output = HandlerResult> + Send + 'static,
    {
        self.add(Arc::new(move |ctx, _, event| match event {
            Event::DeletedMessages(deleted) => Some(Box::pin(handler(ctx.clone(), deleted.clone()))),
            _ => None,
        }))
    }

    /// Presses of buttons under the bot's messages.
    pub fn on_callback_query<H, F>(self, filter: Filter<CallbackQuery>, handler: H) -> Self
    where
        H: Fn(Context, CallbackQuery) -> F + Send + Sync + 'static,
        F: Future<Output = HandlerResult> + Send + 'static,
    {
        self.add(Arc::new(move |ctx, _, event| match event {
            Event::CallbackQuery(query) if filter.check(query, ctx) => {
                Some(Box::pin(handler(ctx.clone(), query.clone())))
            }
            _ => None,
        }))
    }

    pub fn on_inline_query<H, F>(self, filter: Filter<InlineQuery>, handler: H) -> Self
    where
        H: Fn(Context, InlineQuery) -> F + Send + Sync + 'static,
        F: Future<Output = HandlerResult> + Send + 'static,
    {
        self.add(Arc::new(move |ctx, _, event| match event {
            Event::InlineQuery(query) if filter.check(query, ctx) => {
                Some(Box::pin(handler(ctx.clone(), query.clone())))
            }
            _ => None,
        }))
    }

    pub fn on_chosen_inline_result<H, F>(self, handler: H) -> Self
    where
        H: Fn(Context, ChosenInlineResult) -> F + Send + Sync + 'static,
        F: Future<Output = HandlerResult> + Send + 'static,
    {
        self.add(Arc::new(move |ctx, _, event| match event {
            Event::ChosenInlineResult(chosen) => Some(Box::pin(handler(ctx.clone(), chosen.clone()))),
            _ => None,
        }))
    }

    /// Requests to join chats that the bot is an admin of.
    pub fn on_join_request<H, F>(self, filter: Filter<JoinRequest>, handler: H) -> Self
    where
        H: Fn(Context, JoinRequest) -> F + Send + Sync + 'static,
        F: Future<Output = HandlerResult> + Send + 'static,
    {
        self.add(Arc::new(move |ctx, _, event| match event {
            Event::JoinRequest(request) if filter.check(request, ctx) => {
                Some(Box::pin(handler(ctx.clone(), request.clone())))
            }
            _ => None,
        }))
    }

    /// Users about to pay the bot.
    pub fn on_pre_checkout_query<H, F>(self, filter: Filter<PreCheckoutQuery>, handler: H) -> Self
    where
        H: Fn(Context, PreCheckoutQuery) -> F + Send + Sync + 'static,
        F: Future<Output = HandlerResult> + Send + 'static,
    {
        self.add(Arc::new(move |ctx, _, event| match event {
            Event::PreCheckoutQuery(query) if filter.check(query, ctx) => {
                Some(Box::pin(handler(ctx.clone(), query.clone())))
            }
            _ => None,
        }))
    }

    /// Addresses to price shipping to.
    pub fn on_shipping_query<H, F>(self, filter: Filter<ShippingQuery>, handler: H) -> Self
    where
        H: Fn(Context, ShippingQuery) -> F + Send + Sync + 'static,
        F: Future<Output = HandlerResult> + Send + 'static,
    {
        self.add(Arc::new(move |ctx, _, event| match event {
            Event::ShippingQuery(query) if filter.check(query, ctx) => {
                Some(Box::pin(handler(ctx.clone(), query.clone())))
            }
            _ => None,
        }))
    }

    /// Stories posted or edited by those this account follows, or by itself.
    pub fn on_story<H, F>(self, filter: Filter<Story>, handler: H) -> Self
    where
        H: Fn(Context, Story) -> F + Send + Sync + 'static,
        F: Future<Output = HandlerResult> + Send + 'static,
    {
        self.add(Arc::new(move |ctx, _, event| match event {
            Event::Story(story) if filter.check(story, ctx) => Some(Box::pin(handler(ctx.clone(), story.clone()))),
            _ => None,
        }))
    }

    /// Stories deleted.
    pub fn on_deleted_story<H, F>(self, handler: H) -> Self
    where
        H: Fn(Context, DeletedStory) -> F + Send + Sync + 'static,
        F: Future<Output = HandlerResult> + Send + 'static,
    {
        self.add(Arc::new(move |ctx, _, event| match event {
            Event::DeletedStory(deleted) => Some(Box::pin(handler(ctx.clone(), deleted.clone()))),
            _ => None,
        }))
    }

    filtered_handler!(
        /// Members joining, leaving, promoted, restricted or banned in chats
        /// that the bot is an admin of, and changes to the bot's own membership.
        on_chat_member_updated,
        ChatMember,
        ChatMemberUpdate
    );

    handler!(
        /// Users blocking the bot, or unblocking it.
        on_bot_stopped,
        BotStopped,
        BotStopped
    );

    filtered_handler!(
        /// Users coming online and going offline.
        on_user_status,
        UserStatus,
        UserStatusUpdate
    );

    filtered_handler!(
        /// Someone's reactions to a message changing, for bots that are
        /// admins of the chat.
        on_message_reaction,
        MessageReaction,
        MessageReaction
    );

    filtered_handler!(
        /// The counts of a message's reactions changing.
        on_message_reaction_count,
        MessageReactionCount,
        MessageReactionCount
    );

    handler!(
        /// Polls' results changing, and bots' polls closing.
        on_poll,
        Poll,
        PollUpdate
    );

    handler!(
        /// Votes in the bot's polls that aren't anonymous.
        on_poll_answer,
        PollAnswer,
        PollAnswer
    );

    handler!(
        /// Business accounts connecting the bot, or disconnecting it.
        on_business_connection,
        BusinessConnection,
        BusinessConnection
    );

    filtered_handler!(
        /// New messages in chats of business accounts that the bot manages.
        on_business_message,
        BusinessMessage,
        BusinessMessage
    );

    filtered_handler!(
        /// Edited messages in chats of business accounts that the bot manages.
        on_edited_business_message,
        EditedBusinessMessage,
        BusinessMessage
    );

    handler!(
        /// Deleted messages in chats of business accounts that the bot manages.
        on_deleted_business_messages,
        DeletedBusinessMessages,
        DeletedBusinessMessages
    );

    handler!(
        /// Boosts given to channels that the bot is an admin of.
        on_chat_boost,
        ChatBoost,
        ChatBoost
    );

    handler!(
        /// Users paying for media that the bot sent.
        on_purchased_paid_media,
        PaidMediaPurchase,
        PaidMediaPurchase
    );

    filtered_handler!(
        /// Messages scheduled in chats, by this account or another session of it.
        on_scheduled_message,
        ScheduledMessage,
        Message
    );

    filtered_handler!(
        /// Ephemeral messages: shown to one user only, and not kept in the chat.
        on_ephemeral_message,
        EphemeralMessage,
        EphemeralMessage
    );

    filtered_handler!(
        /// Ephemeral messages that were edited.
        on_edited_ephemeral_message,
        EditedEphemeralMessage,
        EphemeralMessage
    );

    handler!(
        /// Ephemeral messages that were deleted.
        on_deleted_ephemeral_messages,
        DeletedEphemeralMessages,
        DeletedEphemeralMessages
    );

    filtered_handler!(
        /// Buttons pressed under the bot's ephemeral messages.
        on_ephemeral_callback_query,
        EphemeralCallbackQuery,
        EphemeralCallbackQuery
    );

    filtered_handler!(
        /// Buttons pressed under messages in chats of business accounts
        /// that the bot manages.
        on_business_callback_query,
        BusinessCallbackQuery,
        BusinessCallbackQuery
    );

    filtered_handler!(
        /// Messages to the bot in chats that it was asked into as a guest.
        on_guest_message,
        GuestQuery,
        GuestQuery
    );

    handler!(
        /// Users making bots that this bot manages.
        on_managed_bot,
        ManagedBot,
        ManagedBot
    );

    filtered_handler!(
        /// Users acting on the bot's widgets: under its messages, under
        /// inline messages and on its profile.
        on_widget_query,
        WidgetQuery,
        WidgetQuery
    );

    filtered_handler!(
        /// Users acting on copies of the bot's widgets that someone shared.
        on_shared_widget_query,
        SharedWidgetQuery,
        WidgetQuery
    );

    handler!(
        /// Users stopping a draft that the bot was streaming to them.
        on_stopped_message_generation,
        StoppedGeneration,
        StoppedGeneration
    );

    /// Every update, as Telegram sent it.
    pub fn on_raw<H, F>(self, handler: H) -> Self
    where
        H: Fn(Context, Update) -> F + Send + Sync + 'static,
        F: Future<Output = HandlerResult> + Send + 'static,
    {
        self.add(Arc::new(move |ctx, update, _| {
            Some(Box::pin(handler(ctx.clone(), update.clone())))
        }))
    }

    /// Runs the handlers that an update calls for, group by group.
    pub async fn dispatch(&self, ctx: &Context, update: &Update) {
        dispatch(&self.table, &self.on_error, ctx, update).await;
    }

    /// Reads the client's updates and handles them, for good: it returns
    /// only if the account can't be found out.
    ///
    /// To run until Ctrl-C: `dispatcher.run_until(client, tg_client::idle()).await`.
    pub async fn run(self, client: Client) -> Result<(), Error> {
        self.run_until(client, std::future::pending()).await
    }

    /// [`run`](Self::run) until `shutdown` completes. Then no more updates
    /// are read, the handlers that are running finish, and the
    /// [`on_stop`](Self::on_stop) hooks run.
    pub async fn run_until(self, client: Client, shutdown: impl Future<Output = ()>) -> Result<(), Error> {
        let mut connections = client.connection_events();
        let me = client.get_me().await?;
        let me = match &me {
            enums::User::User(user) => Me {
                id: user.id,
                username: user.username.clone(),
                bot: user.bot,
            },
            enums::User::Empty(user) => Me {
                id: user.id,
                username: None,
                bot: false,
            },
        };
        let ctx = Context {
            client: client.clone(),
            me: Arc::new(me),
        };
        for hook in &self.on_start {
            if let Err(error) = hook(ctx.clone()).await {
                (self.on_error)(error);
            }
        }
        // Connection hooks run on a task of their own, so that reading
        // updates is never interrupted for them.
        let watcher = (!self.on_connect.is_empty() || !self.on_disconnect.is_empty()).then(|| {
            let (on_connect, on_disconnect) = (self.on_connect.clone(), self.on_disconnect.clone());
            let (on_error, ctx) = (self.on_error.clone(), ctx.clone());
            AbortOnDrop(tokio::spawn(async move {
                loop {
                    let (hooks, dc_id) = match connections.recv().await {
                        Ok(ConnectionEvent::Connected { dc_id }) => (&on_connect, dc_id),
                        Ok(ConnectionEvent::Disconnected { dc_id }) => (&on_disconnect, dc_id),
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                        Err(tokio::sync::broadcast::error::RecvError::Closed) => return,
                    };
                    for hook in hooks {
                        if let Err(error) = hook(ctx.clone(), dc_id).await {
                            on_error(error);
                        }
                    }
                }
            }))
        });
        let groups = self.table.clone();
        let workers = Arc::new(tokio::sync::Semaphore::new(self.workers));
        let lanes: Lanes = Arc::default();
        let mut shutdown = std::pin::pin!(shutdown);
        loop {
            let update = tokio::select! {
                () = &mut shutdown => break,
                update = client.next_update() => update,
            };
            let update = match update {
                Ok(update) => update,
                Err(error) => {
                    (self.on_error)(Box::new(error));
                    tokio::select! {
                        () = &mut shutdown => break,
                        () = tokio::time::sleep(Duration::from_secs(1)) => continue,
                    }
                }
            };
            // With one worker, the next update waits here for the permit,
            // so they are handled in order.
            let permit = workers.clone().acquire_owned().await.expect("never closed");
            let event = Event::from_update(&update.update);
            let (groups, on_error, ctx) = (groups.clone(), self.on_error.clone(), ctx.clone());
            let lane = if self.by_chat {
                event.chat().or_else(|| event.user())
            } else {
                None
            };
            let Some(lane) = lane else {
                tokio::spawn(async move {
                    dispatch_event(&groups, &on_error, &ctx, &update, &event).await;
                    drop(permit);
                });
                continue;
            };
            {
                let mut lanes = lanes.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(waiting) = lanes.get_mut(&lane) {
                    // Its chat's task takes it after those before it.
                    waiting.push_back((update, event, permit));
                    continue;
                }
                lanes.insert(lane, VecDeque::new());
            }
            let lanes = lanes.clone();
            tokio::spawn(async move {
                let mut next = Some((update, event, permit));
                while let Some((update, event, permit)) = next {
                    dispatch_event(&groups, &on_error, &ctx, &update, &event).await;
                    drop(permit);
                    let mut lanes = lanes.lock().unwrap_or_else(|e| e.into_inner());
                    next = lanes.get_mut(&lane).and_then(VecDeque::pop_front);
                    if next.is_none() {
                        lanes.remove(&lane);
                    }
                }
            });
        }
        drop(watcher);
        // Every permit back means that every handler finished.
        let _all = workers.acquire_many(self.workers as u32).await.expect("never closed");
        for hook in &self.on_stop {
            if let Err(error) = hook(ctx.clone()).await {
                (self.on_error)(error);
            }
        }
        Ok(())
    }
}

/// Stops a task when dropped.
struct AbortOnDrop(tokio::task::JoinHandle<()>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

async fn dispatch(table: &Table, on_error: &Arc<dyn Fn(BoxError) + Send + Sync>, ctx: &Context, update: &Update) {
    dispatch_event(table, on_error, ctx, update, &Event::from_update(&update.update)).await;
}

async fn dispatch_event(
    table: &Table,
    on_error: &Arc<dyn Fn(BoxError) + Send + Sync>,
    ctx: &Context,
    update: &Update,
    event: &Event,
) {
    // The handlers as they are now: they may change while these run.
    let groups: Vec<Vec<Matcher>> = table
        .groups
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .values()
        .map(|handlers| handlers.iter().map(|(_, matcher)| matcher.clone()).collect())
        .collect();
    for handlers in &groups {
        let Some(run) = handlers.iter().find_map(|matcher| matcher(ctx, update, event)) else {
            continue;
        };
        match run.await {
            Ok(()) => {}
            Err(error) if error.is::<StopPropagation>() => return,
            Err(error) => on_error(error),
        }
    }
}

/// Runs several clients' dispatchers at once until `shutdown` completes,
/// as Kurigram's `compose` does, then stops them all, each as
/// [`Dispatcher::run_until`] stops. If one fails as it starts, the others
/// are stopped too and its error is returned.
///
/// ```no_run
/// # async fn example(bot: tg_client::Client, user: tg_client::Client) -> Result<(), tg_client::Error> {
/// use tg_client::dispatcher::{compose, Dispatcher};
///
/// compose(vec![(Dispatcher::new(), bot), (Dispatcher::new(), user)], tg_client::idle()).await
/// # }
/// ```
pub async fn compose(runs: Vec<(Dispatcher, Client)>, shutdown: impl Future<Output = ()>) -> Result<(), Error> {
    let (stop, stopping) = tokio::sync::watch::channel(false);
    let mut running = tokio::task::JoinSet::new();
    for (dispatcher, client) in runs {
        let mut stopping = stopping.clone();
        running.spawn(async move {
            let stopped = async move {
                let _ = stopping.wait_for(|stop| *stop).await;
            };
            dispatcher.run_until(client, stopped).await
        });
    }
    tokio::pin!(shutdown);
    let mut failed = None;
    loop {
        tokio::select! {
            () = &mut shutdown, if failed.is_none() => {
                let _ = stop.send(true);
                break;
            }
            joined = running.join_next() => match joined {
                None => break,
                Some(Ok(Ok(()))) => {}
                Some(Ok(Err(error))) => {
                    let _ = stop.send(true);
                    failed.get_or_insert(error);
                }
                Some(Err(panic)) => std::panic::resume_unwind(panic.into_panic()),
            },
        }
    }
    while let Some(joined) = running.join_next().await {
        match joined {
            Ok(Ok(())) => {}
            Ok(Err(error)) => {
                failed.get_or_insert(error);
            }
            Err(panic) => std::panic::resume_unwind(panic.into_panic()),
        }
    }
    failed.map_or(Ok(()), Err)
}
