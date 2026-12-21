//! Handlers for a bot's updates, chosen by filters.
//!
//! ```no_run
//! use tg_botapi::dispatcher::{filters, Dispatcher};
//! use tg_botapi::types::Message;
//! use tg_botapi::Bot;
//!
//! # async fn example() -> Result<(), tg_botapi::Error> {
//! Dispatcher::new()
//!     .on_message(filters::command(&["start"]), |ctx, message: Message| async move {
//!         ctx.bot.send_message(&message, "Hello!").await?;
//!         Ok(())
//!     })
//!     .on_message(filters::text() & filters::private(), |ctx, message: Message| async move {
//!         let text = message.text.clone().unwrap_or_default();
//!         ctx.bot.send_message(&message, text).reply_parameters(message.reply()).await?;
//!         Ok(())
//!     })
//!     .on_callback_query(filters::data_prefix("vote:"), |ctx, query| async move {
//!         ctx.bot.answer_callback_query(query.id).text("Counted").await?;
//!         Ok(())
//!     })
//!     .run(Bot::new(std::env::var("TG_BOT_TOKEN").unwrap()))
//!     .await
//! # }
//! ```
//!
//! As in `tg-client`: handlers are kept in groups, run in order of their
//! number. In each group, the first handler whose filter matches runs; then
//! the next group gets its turn, unless the handler returned
//! [`StopPropagation`]. Updates are handled a few at a time, or one by one
//! with [`sequential`](Dispatcher::sequential). Only the kinds of update
//! that some handler takes are asked for.

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use crate::conversation::Conversations;
use crate::media_group::{Albums, Joined};
use crate::members::ChatMembers;
use crate::menu::Menus;
use crate::ratelimit::RateLimiter;
use crate::session::Storage;
use crate::types::*;
use crate::webhook::WebhookConfig;
use crate::{Bot, Error};

pub mod filters;

pub use filters::Filter;

pub type BoxError = Box<dyn std::error::Error + Send + Sync>;
pub type HandlerResult = Result<(), BoxError>;
pub(crate) type BoxFuture = Pin<Box<dyn Future<Output = HandlerResult> + Send>>;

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

/// A handler's error that also keeps the groups after it from seeing the
/// update: the error is reported, and the update goes no further.
#[derive(Debug)]
pub(crate) struct Stopped(pub(crate) BoxError);

impl fmt::Display for Stopped {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl std::error::Error for Stopped {}

/// What every handler gets: the bot, and who it is.
#[derive(Debug, Clone)]
pub struct Context {
    pub bot: Bot,
    pub me: Arc<BotFullInfo>,
}

type Matcher = Arc<dyn Fn(&Context, &Update) -> Option<BoxFuture> + Send + Sync>;
type Hook = Arc<dyn Fn(Context) -> BoxFuture + Send + Sync>;
/// The updates waiting for their chat's turn, by chat, for chats whose
/// updates are being handled.
type Lanes = Arc<std::sync::Mutex<HashMap<i64, VecDeque<(Update, tokio::sync::OwnedSemaphorePermit, Taken)>>>>;

/// Counts an update as taken in until it is handled.
struct Taken(Arc<tokio::sync::watch::Sender<usize>>);

impl Taken {
    fn new(taken: &Arc<tokio::sync::watch::Sender<usize>>) -> Self {
        taken.send_modify(|taken| *taken += 1);
        Self(taken.clone())
    }
}

impl Drop for Taken {
    fn drop(&mut self) {
        self.0.send_modify(|taken| *taken -= 1);
    }
}

/// The worker that a handler runs on: given back while the handler waits
/// in a [conversation](crate::conversation), so that other updates (the
/// one waited for among them) aren't held up by it.
pub(crate) struct Worker {
    workers: Arc<tokio::sync::Semaphore>,
    permit: std::sync::Mutex<Option<tokio::sync::OwnedSemaphorePermit>>,
    /// Whether updates waiting for their chat's turn hold workers: then
    /// the handler they wait for can't wait for one.
    by_chat: bool,
}

/// The workers that a handler gave back, to take one from again.
pub(crate) struct Released {
    workers: Arc<tokio::sync::Semaphore>,
    by_chat: bool,
}

impl Worker {
    fn new(workers: Arc<tokio::sync::Semaphore>, permit: tokio::sync::OwnedSemaphorePermit, by_chat: bool) -> Self {
        Self {
            workers,
            permit: std::sync::Mutex::new(Some(permit)),
            by_chat,
        }
    }

    /// Gives the handler's worker back, if it runs on one.
    pub(crate) fn release() -> Option<Released> {
        WORKER
            .try_with(|worker| {
                worker.permit.lock().unwrap().take();
                Released {
                    workers: worker.workers.clone(),
                    by_chat: worker.by_chat,
                }
            })
            .ok()
    }

    /// Takes a worker for the handler again: waits for one, but with
    /// [`in_order_by_chat`](Dispatcher::in_order_by_chat) only takes one
    /// that is free, as the updates that hold the others may be waiting
    /// for this handler, in its chat's turn.
    pub(crate) async fn rejoin(released: Option<Released>) {
        let Some(Released { workers, by_chat }) = released else {
            return;
        };
        let permit = if by_chat {
            workers.try_acquire_owned().ok()
        } else {
            Some(workers.acquire_owned().await.expect("never closed"))
        };
        let _ = WORKER.try_with(|worker| *worker.permit.lock().unwrap() = permit);
    }
}

tokio::task_local! {
    static WORKER: Worker;
}

/// The handlers by group, and the watchers that see each update first.
#[derive(Default)]
struct Table {
    /// Each runs on every update it matches, whatever the handlers do,
    /// as [chat members](crate::members) are recorded.
    watchers: Vec<Matcher>,
    /// Keeps the updates of those who send too much from the groups.
    limiter: Option<RateLimiter>,
    groups: BTreeMap<i32, Vec<Matcher>>,
    /// The albums being put together, whose later messages go to them
    /// before anything else, routes' included.
    albums: Vec<Albums>,
}

type Route = Arc<(Table, Arc<dyn Fn(BoxError) + Send + Sync>)>;
type RouteKey = Arc<dyn Fn(&Context, &Update) -> Option<String> + Send + Sync>;

/// Picks a dispatcher for each update by a key, as grammY's router
/// plugin: a dispatcher per key, and one for the rest if wanted. Given to
/// [`Dispatcher::router`], it is a handler in the current group that
/// takes the updates that have a route; those without go on to the
/// group's other handlers.
///
/// A route's handlers, watchers, groups, rate limit and `on_error` are
/// its own; its kinds of update and commands are asked for by the
/// dispatcher it is in. Its workers, hooks and conversations are not
/// used.
///
/// ```no_run
/// # fn example() -> tg_botapi::dispatcher::Dispatcher {
/// use tg_botapi::dispatcher::{filters, Dispatcher, Router};
///
/// let router = Router::new(|_, update| Some(update.chat()?.kind.clone()))
///     .route(
///         "private",
///         Dispatcher::new().on_message(filters::all(), |ctx, message| async move {
///             ctx.bot.send_message(message.chat.id, "Just us here").await?;
///             Ok(())
///         }),
///     )
///     .otherwise(Dispatcher::new().on_message(filters::all(), |_, _| async { Ok(()) }));
/// Dispatcher::new().router(router)
/// # }
/// ```
pub struct Router {
    key: RouteKey,
    routes: HashMap<String, Dispatcher>,
    otherwise: Option<Dispatcher>,
}

impl Router {
    /// Routes by `key`: `None`, or a key with no route of its own, goes
    /// to [`otherwise`](Self::otherwise).
    pub fn new(key: impl Fn(&Context, &Update) -> Option<String> + Send + Sync + 'static) -> Self {
        Self {
            key: Arc::new(key),
            routes: HashMap::new(),
            otherwise: None,
        }
    }

    pub fn route(mut self, key: impl Into<String>, dispatcher: Dispatcher) -> Self {
        self.routes.insert(key.into(), dispatcher);
        self
    }

    /// Where the updates without a route of their own go.
    pub fn otherwise(mut self, dispatcher: Dispatcher) -> Self {
        self.otherwise = Some(dispatcher);
        self
    }
}

/// Runs handlers for a bot's updates. See [the module](self).
pub struct Dispatcher {
    table: Table,
    group: i32,
    workers: usize,
    by_chat: bool,
    drop_pending: bool,
    kinds: BTreeSet<&'static str>,
    on_error: Arc<dyn Fn(BoxError) + Send + Sync>,
    start_hooks: Vec<Hook>,
    stop_hooks: Vec<Hook>,
    conversations: Option<Conversations>,
    commands: Vec<BotCommand>,
    set_commands: bool,
    command_groups: Vec<crate::commands::CommandGroup>,
    media_group_wait: Duration,
}

impl Default for Dispatcher {
    fn default() -> Self {
        Self::new()
    }
}

macro_rules! handlers {
    ($($(#[$doc:meta])* $name:ident, $field:ident, $ty:ty;)*) => {
        $(
            $(#[$doc])*
            pub fn $name<H, F>(self, filter: Filter<$ty>, handler: H) -> Self
            where
                H: Fn(Context, $ty) -> F + Send + Sync + 'static,
                F: Future<Output = HandlerResult> + Send + 'static,
            {
                self.add(stringify!($field), Arc::new(move |ctx, update| {
                    let item: &$ty = update.$field.as_ref()?;
                    filter.check(item, ctx).then(|| Box::pin(handler(ctx.clone(), item.clone())) as BoxFuture)
                }))
            }
        )*
    };
}

impl Dispatcher {
    pub fn new() -> Self {
        Self {
            table: Table::default(),
            group: 0,
            workers: 8,
            by_chat: false,
            drop_pending: false,
            kinds: BTreeSet::new(),
            on_error: Arc::new(|error| eprintln!("tg-botapi: a handler failed: {error}")),
            start_hooks: Vec::new(),
            stop_hooks: Vec::new(),
            conversations: None,
            commands: Vec::new(),
            set_commands: false,
            command_groups: Vec::new(),
            media_group_wait: crate::media_group::WAIT,
        }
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
    /// [workers](Self::workers). Updates without a chat go by the user
    /// they came from, and those with neither by nothing. The workers then
    /// count the updates taken in, waiting in their chat's turn or handled.
    pub fn in_order_by_chat(mut self) -> Self {
        self.by_chat = true;
        self
    }

    /// Offers the updates to handlers' [waits](crate::conversation) before
    /// the handlers, and asks for messages and button presses, the kinds
    /// its waits take (other kinds waited for need a handler, or
    /// [`allow`](Self::allow)).
    pub fn conversations(mut self, conversations: &Conversations) -> Self {
        self.kinds.extend(["message", "callback_query"]);
        self.conversations = Some(conversations.clone());
        self
    }

    /// Asks for a kind of update, such as `"poll_answer"`, that no handler
    /// takes: for waits.
    pub fn allow(mut self, kind: &'static str) -> Self {
        self.kinds.insert(kind);
        self
    }

    /// Keeps [chat members](crate::members) as their updates come, before
    /// any handler sees them. It asks for `chat_member` updates, which
    /// come only for chats where the bot is an admin.
    pub fn chat_members<S: Storage<ChatMember>>(mut self, members: &ChatMembers<S>) -> Self {
        self.kinds.extend(["chat_member", "my_chat_member"]);
        let members = members.clone();
        self.table
            .watchers
            .push(Arc::new(move |ctx, update| members.watch(ctx, update)));
        self
    }

    /// Drops the updates of those who send more than a
    /// [`RateLimiter`] allows, before any group sees them. See
    /// [`ratelimit`](crate::ratelimit).
    pub fn rate_limit(mut self, limiter: RateLimiter) -> Self {
        self.table.limiter = Some(limiter);
        self
    }

    /// Sends each update to the dispatcher of its route, as grammY's
    /// router plugin, as a handler in the current group. See [`Router`].
    pub fn router(mut self, router: Router) -> Self {
        let mut routes = HashMap::new();
        for (key, route) in router.routes {
            routes.insert(key, self.take_route(route));
        }
        let otherwise = router.otherwise.map(|route| self.take_route(route));
        let key = router.key;
        let routes = Arc::new(routes);
        let matcher: Matcher = Arc::new(move |ctx, update| {
            let route = match key(ctx, update) {
                Some(key) => routes.get(&key).or(otherwise.as_ref()),
                None => otherwise.as_ref(),
            }?
            .clone();
            let (ctx, update) = (ctx.clone(), update.clone());
            Some(Box::pin(async move {
                dispatch(&route.0, &route.1, &ctx, &update).await;
                Ok(())
            }) as BoxFuture)
        });
        self.table.groups.entry(self.group).or_default().push(matcher);
        self
    }

    /// What a route keeps of its dispatcher; what it asks for goes to this one.
    fn take_route(&mut self, route: Dispatcher) -> Route {
        self.kinds.extend(route.kinds);
        self.commands.extend(route.commands);
        self.command_groups.extend(route.command_groups);
        self.table.albums.extend(route.table.albums.iter().cloned());
        Arc::new((route.table, route.on_error))
    }

    /// Runs the buttons of [menus](crate::menu), as a handler of button
    /// presses in the current group.
    pub fn menus(self, menus: &Menus) -> Self {
        self.add("callback_query", Arc::new(menus.matcher()))
    }

    /// Drops the updates that came while the bot wasn't running, before
    /// the [start hooks](Self::on_start) run. See
    /// [`Poller::drop_pending`](crate::Poller::drop_pending).
    pub fn drop_pending_updates(mut self) -> Self {
        self.drop_pending = true;
        self
    }

    /// What to do with a handler's error, and with errors fetching updates.
    /// By default they are printed to standard error.
    pub fn on_error(mut self, on_error: impl Fn(BoxError) + Send + Sync + 'static) -> Self {
        self.on_error = Arc::new(on_error);
        self
    }

    /// Runs once the bot knows who it is, before the first update is
    /// fetched. Hooks run in the order they were added.
    pub fn on_start<H, F>(mut self, hook: H) -> Self
    where
        H: Fn(Context) -> F + Send + Sync + 'static,
        F: Future<Output = HandlerResult> + Send + 'static,
    {
        self.start_hooks.push(Arc::new(move |ctx| Box::pin(hook(ctx))));
        self
    }

    /// Runs as [`run_until`](Self::run_until) stops, once every handler
    /// has finished.
    pub fn on_stop<H, F>(mut self, hook: H) -> Self
    where
        H: Fn(Context) -> F + Send + Sync + 'static,
        F: Future<Output = HandlerResult> + Send + 'static,
    {
        self.stop_hooks.push(Arc::new(move |ctx| Box::pin(hook(ctx))));
        self
    }

    fn add(mut self, kind: &'static str, matcher: Matcher) -> Self {
        self.kinds.insert(kind);
        self.table.groups.entry(self.group).or_default().push(matcher);
        self
    }

    handlers! {
        /// New messages in private chats and groups.
        on_message, message, Message;
        on_edited_message, edited_message, Message;
        /// New posts in channels that the bot is in.
        on_channel_post, channel_post, Message;
        on_edited_channel_post, edited_channel_post, Message;
        /// Messages in business accounts that the bot is connected to.
        on_business_message, business_message, Message;
        /// Presses of the bot's buttons.
        on_callback_query, callback_query, CallbackQuery;
        on_inline_query, inline_query, InlineQuery;
        /// Inline results that users chose, for bots that asked @BotFather
        /// for this.
        on_chosen_inline_result, chosen_inline_result, ChosenInlineResult;
        /// The bot was added, removed, promoted or blocked.
        on_my_chat_member, my_chat_member, ChatMemberUpdated;
        /// Someone else's membership changed; needs the bot to be an admin.
        on_chat_member, chat_member, ChatMemberUpdated;
        on_chat_join_request, chat_join_request, ChatJoinRequest;
        on_message_reaction, message_reaction, MessageReactionUpdated;
        on_shipping_query, shipping_query, ShippingQuery;
        /// Payments about to be made, to confirm within 10 seconds.
        on_pre_checkout_query, pre_checkout_query, PreCheckoutQuery;
        on_poll, poll, Poll;
        on_poll_answer, poll_answer, PollAnswer;
        /// Business accounts connecting the bot, changing what it may do,
        /// or disconnecting it.
        on_business_connection, business_connection, BusinessConnection;
        on_edited_business_message, edited_business_message, Message;
        on_deleted_business_messages, deleted_business_messages, BusinessMessagesDeleted;
        /// Messages to the bot in chats that it was asked into as a guest.
        on_guest_message, guest_message, Message;
        /// The counts of a message's anonymous reactions changing.
        on_message_reaction_count, message_reaction_count, MessageReactionCountUpdated;
        /// Users acting on the bot's widgets.
        on_widget_query, widget_query, WidgetQuery;
        /// Users acting on copies of the bot's widgets that someone shared.
        on_shared_widget_query, shared_widget_query, SharedWidgetQuery;
        /// Users paying for paid media that the bot sent.
        on_purchased_paid_media, purchased_paid_media, PaidMediaPurchased;
        /// Boosts added to chats that the bot is an admin of, or changed.
        on_chat_boost, chat_boost, ChatBoostUpdated;
        on_removed_chat_boost, removed_chat_boost, ChatBoostRemoved;
        /// Bots that the bot manages being made or changed.
        on_managed_bot, managed_bot, ManagedBotUpdated;
        /// Users' subscriptions to the bot changing.
        on_subscription, subscription, BotSubscriptionUpdated;
        /// Users stopping a draft that the bot was streaming to them.
        on_stopped_message_generation, stopped_message_generation, MessageGenerationStopped;
    }

    /// A command, such as `"start"` for `/start`, with the description
    /// that Telegram's command menu shows for it: a handler of messages,
    /// as with [`filters::command`], listed in [`commands`](Self::commands).
    pub fn on_command<H, F>(mut self, name: &str, description: &str, handler: H) -> Self
    where
        H: Fn(Context, Message) -> F + Send + Sync + 'static,
        F: Future<Output = HandlerResult> + Send + 'static,
    {
        self.commands.push(BotCommand::new(name, description));
        self.on_message(filters::command(&[name]), handler)
    }

    /// The commands added with [`on_command`](Self::on_command), in order,
    /// for `setMyCommands`.
    pub fn commands(&self) -> &[BotCommand] {
        &self.commands
    }

    /// Sets the bot's commands to [`commands`](Self::commands) as it
    /// starts, before the [start hooks](Self::on_start); an error goes to
    /// [`on_error`](Self::on_error).
    pub fn set_commands(mut self) -> Self {
        self.set_commands = true;
        self
    }

    /// Sets a [group of commands](crate::commands::CommandGroup)'s menus,
    /// every scope and language of them, as the bot starts, after
    /// [`set_commands`](Self::set_commands); an error goes to
    /// [`on_error`](Self::on_error). Match its commands with
    /// [`CommandGroup::filter`](crate::commands::CommandGroup::filter).
    pub fn command_group(mut self, group: crate::commands::CommandGroup) -> Self {
        self.command_groups.push(group);
        self
    }

    /// Gives messages and button presses to the [wizards](crate::scenes)
    /// that their senders are in, in group `i32::MIN + 1`: before every
    /// other handler but those of group `i32::MIN`, where a command that
    /// leaves a wizard goes. An update a wizard took goes no further, even
    /// if its step failed.
    pub fn scenes<S: crate::session::Storage<crate::scenes::SceneState>>(
        mut self,
        scenes: &crate::scenes::Scenes<S>,
    ) -> Self {
        let scenes = scenes.clone();
        let group = std::mem::replace(&mut self.group, i32::MIN + 1);
        self.kinds.insert("callback_query");
        self = self.add(
            "message",
            Arc::new(move |ctx, update| {
                (update.message.is_some() || update.callback_query.is_some())
                    .then(|| Box::pin(scenes.clone().dispatch(ctx.clone(), update.clone())) as BoxFuture)
            }),
        );
        self.group = group;
        self
    }

    /// [Albums](crate::media_group): the messages of a media group, in
    /// chats, channels and business accounts, given to the handler
    /// together, in order, once they have all come. The filter decides by
    /// the album's first message to come; the others go only to the
    /// album. Messages that aren't in a media group go on to the group's
    /// other handlers.
    pub fn on_media_group<H, F>(mut self, filter: Filter<Message>, handler: H) -> Self
    where
        H: Fn(Context, Vec<Message>) -> F + Send + Sync + 'static,
        F: Future<Output = HandlerResult> + Send + 'static,
    {
        let albums = Albums::new(self.media_group_wait);
        self.table.albums.push(albums.clone());
        self.kinds.extend(["channel_post", "business_message"]);
        let handler = Arc::new(handler);
        let taken = || Some(Box::pin(async { Err(StopPropagation.into()) }) as BoxFuture);
        self.add(
            "message",
            Arc::new(move |ctx, update| {
                let message = crate::media_group::messages(update).next()?;
                message.media_group_id.as_ref()?;
                if let Some(Joined::Added) = albums.join(message, false) {
                    return taken();
                }
                if !filter.check(message, ctx) {
                    return None;
                }
                let Some(Joined::Started(key)) = albums.join(message, true) else {
                    // Another of its messages started it just now.
                    return taken();
                };
                let (albums, handler, ctx) = (albums.clone(), handler.clone(), ctx.clone());
                Some(Box::pin(async move {
                    // The rest of the album is handled meanwhile, even one
                    // by one.
                    let workers = Worker::release();
                    let album = albums.whole(&key).await;
                    Worker::rejoin(workers).await;
                    handler(ctx, album).await
                }) as BoxFuture)
            }),
        )
    }

    /// How long [albums](Self::on_media_group) added from now on wait for
    /// more of their messages, since the last came:
    /// [a second](crate::media_group::WAIT) unless set.
    pub fn media_group_wait(mut self, wait: Duration) -> Self {
        self.media_group_wait = wait;
        self
    }

    /// Every update, of every kind.
    pub fn on_update<H, F>(mut self, filter: Filter<Update>, handler: H) -> Self
    where
        H: Fn(Context, Update) -> F + Send + Sync + 'static,
        F: Future<Output = HandlerResult> + Send + 'static,
    {
        self.kinds.extend(Update::KINDS);
        self.add(
            "message",
            Arc::new(move |ctx, update| {
                filter
                    .check(update, ctx)
                    .then(|| Box::pin(handler(ctx.clone(), update.clone())) as BoxFuture)
            }),
        )
    }

    /// The kinds of update that the handlers take, for `allowed_updates`.
    pub fn allowed_updates(&self) -> Vec<String> {
        self.kinds.iter().map(|kind| (*kind).to_owned()).collect()
    }

    /// Runs the handlers that an update calls for, group by group.
    pub async fn dispatch(&self, ctx: &Context, update: &Update) {
        if let Some(conversations) = &self.conversations {
            if conversations.offer(update.clone(), ctx).is_none() {
                return;
            }
        }
        dispatch(&self.table, &self.on_error, ctx, update).await;
    }

    /// Fetches updates by long polling and handles them. It returns only if
    /// the bot can't find out who it is, with that error.
    pub async fn run(self, bot: Bot) -> Result<(), Error> {
        self.run_until(bot, std::future::pending()).await
    }

    /// As [`run`](Self::run) does, until `shutdown` completes. Then it
    /// fetches no more updates, handles those already fetched, waits for
    /// the handlers that are running, tells the Bot API that the updates
    /// were handled (so that they aren't sent again), runs the
    /// [stop hooks](Self::on_stop) and returns.
    ///
    /// ```no_run
    /// # async fn example(dispatcher: tg_botapi::dispatcher::Dispatcher, bot: tg_botapi::Bot) -> Result<(), tg_botapi::Error> {
    /// dispatcher.run_until(bot, async { tokio::signal::ctrl_c().await.unwrap() }).await
    /// # }
    /// ```
    pub async fn run_until(self, bot: Bot, shutdown: impl Future<Output = ()>) -> Result<(), Error> {
        let mut poller = bot.poller().allowed_updates(self.allowed_updates());
        let ctx = context(&bot).await?;
        if self.drop_pending {
            poller.drop_pending().await?;
        }
        let (intake, on_error, stop_hooks) = self.start(&ctx).await;
        tokio::pin!(shutdown);
        loop {
            // A request cut short loses nothing: updates are only handed
            // out once fetched, and confirmed by the request after.
            let update = tokio::select! {
                biased;
                () = &mut shutdown => break,
                update = poller.next() => update,
            };
            match update {
                Ok(update) => intake.take(update).await,
                Err(error) => {
                    on_error(Box::new(error));
                    tokio::select! {
                        biased;
                        () = &mut shutdown => break,
                        () = tokio::time::sleep(Duration::from_secs(1)) => {}
                    }
                }
            }
        }
        for update in poller.take_fetched() {
            intake.take(update).await;
        }
        intake.finish().await;
        if let Err(error) = poller.confirm().await {
            on_error(Box::new(error));
        }
        run_hooks(&stop_hooks, &on_error, &ctx).await;
        Ok(())
    }

    /// Takes the updates that the Bot API posts to a webhook, on a server
    /// of its own, until `shutdown` completes; then, as
    /// [`run_until`](Self::run_until) does, it waits for the handlers and
    /// runs the [stop hooks](Self::on_stop).
    ///
    /// The server speaks plain HTTP: the Bot API posts only to HTTPS
    /// URLs, so put a reverse proxy that holds the certificate in front of
    /// it. Each post is answered once its update is taken in. Set the
    /// webhook first, with the same secret and the kinds of update that
    /// the handlers take:
    ///
    /// ```no_run
    /// # async fn example(dispatcher: tg_botapi::dispatcher::Dispatcher, bot: tg_botapi::Bot) -> Result<(), Box<dyn std::error::Error>> {
    /// use tg_botapi::webhook::WebhookConfig;
    ///
    /// bot.set_webhook("https://example.com/bot")
    ///     .secret_token("a-long-random-secret")
    ///     .allowed_updates(dispatcher.allowed_updates())
    ///     .await?;
    /// let listener = tokio::net::TcpListener::bind("127.0.0.1:8080").await?;
    /// let config = WebhookConfig::new("/bot", "a-long-random-secret");
    /// dispatcher.run_webhook(bot, listener, config, async { tokio::signal::ctrl_c().await.unwrap() }).await?;
    /// # Ok(())
    /// # }
    /// ```
    pub async fn run_webhook(
        self,
        bot: Bot,
        listener: tokio::net::TcpListener,
        config: WebhookConfig,
        shutdown: impl Future<Output = ()>,
    ) -> Result<(), Error> {
        let ctx = context(&bot).await?;
        let (intake, on_error, stop_hooks) = self.start(&ctx).await;
        let config = Arc::new(config);
        let (stop, stopping) = tokio::sync::watch::channel(false);
        let mut connections = tokio::task::JoinSet::new();
        tokio::pin!(shutdown);
        loop {
            let accepted = tokio::select! {
                biased;
                () = &mut shutdown => break,
                accepted = listener.accept() => accepted,
            };
            match accepted {
                Ok((stream, _)) => {
                    let (intake, config, stopping) = (intake.clone(), config.clone(), stopping.clone());
                    connections.spawn(crate::webhook::serve(stream, intake, config, stopping));
                }
                Err(error) => {
                    on_error(Box::new(error));
                    tokio::select! {
                        biased;
                        () = &mut shutdown => break,
                        () = tokio::time::sleep(Duration::from_millis(100)) => {}
                    }
                }
            }
            // Those that finished.
            while connections.try_join_next().is_some() {}
        }
        // Connections finish the post they are reading, and close.
        let _ = stop.send(true);
        while connections.join_next().await.is_some() {}
        intake.finish().await;
        run_hooks(&stop_hooks, &on_error, &ctx).await;
        Ok(())
    }

    /// Runs the start hooks, and sets up the workers.
    async fn start(self, ctx: &Context) -> (Intake, OnError, Vec<Hook>) {
        if let Some(conversations) = &self.conversations {
            conversations.start();
        }
        if self.set_commands {
            if let Err(error) = ctx.bot.set_my_commands(self.commands.clone()).await {
                (self.on_error)(Box::new(error));
            }
        }
        for group in &self.command_groups {
            if let Err(error) = group.set(&ctx.bot).await {
                (self.on_error)(Box::new(error));
            }
        }
        run_hooks(&self.start_hooks, &self.on_error, ctx).await;
        let intake = Intake {
            table: Arc::new(self.table),
            workers: Arc::new(tokio::sync::Semaphore::new(self.workers)),
            taken: Arc::new(tokio::sync::watch::channel(0).0),
            lanes: Arc::default(),
            by_chat: self.by_chat,
            on_error: self.on_error.clone(),
            ctx: ctx.clone(),
            conversations: self.conversations,
        };
        (intake, self.on_error, self.stop_hooks)
    }
}

async fn context(bot: &Bot) -> Result<Context, Error> {
    let me = bot.get_me().await?;
    Ok(Context {
        bot: bot.clone(),
        me: Arc::new(me),
    })
}

type OnError = Arc<dyn Fn(BoxError) + Send + Sync>;

/// Takes updates in, and hands them to the workers.
#[derive(Clone)]
pub(crate) struct Intake {
    table: Arc<Table>,
    workers: Arc<tokio::sync::Semaphore>,
    /// How many updates were taken in and not yet handled.
    taken: Arc<tokio::sync::watch::Sender<usize>>,
    lanes: Lanes,
    by_chat: bool,
    on_error: OnError,
    ctx: Context,
    conversations: Option<Conversations>,
}

impl Intake {
    /// Waits for a worker, then hands the update over: to a task of its
    /// own, or to its chat's turn.
    pub(crate) async fn take(&self, update: Update) {
        // Before waiting for a worker: the handler waiting may hold it.
        let update = match &self.conversations {
            Some(conversations) => match conversations.offer(update, &self.ctx) {
                Some(update) => update,
                None => return,
            },
            None => update,
        };
        // Before its chat's turn too: the album's first message waits there.
        if self.table.albums.iter().any(|albums| albums.take(&update)) {
            return;
        }
        // With one worker, the next update waits here for the permit, so
        // they are handled in order.
        let permit = self.workers.clone().acquire_owned().await.expect("never closed");
        let taken = Taken::new(&self.taken);
        let (table, on_error, ctx) = (self.table.clone(), self.on_error.clone(), self.ctx.clone());
        let lane = self
            .by_chat
            .then(|| update.chat().map(|chat| chat.id).or(update.from().map(|user| user.id)));
        let Some(Some(lane)) = lane else {
            let workers = self.workers.clone();
            tokio::spawn(async move {
                let worker = Worker::new(workers, permit, false);
                WORKER.scope(worker, dispatch(&table, &on_error, &ctx, &update)).await;
                drop(taken);
            });
            return;
        };
        {
            let mut lanes = self.lanes.lock().unwrap();
            if let Some(waiting) = lanes.get_mut(&lane) {
                // Its chat's task takes it after those before it.
                waiting.push_back((update, permit, taken));
                return;
            }
            lanes.insert(lane, VecDeque::new());
        }
        let (lanes, workers) = (self.lanes.clone(), self.workers.clone());
        tokio::spawn(async move {
            let mut next = Some((update, permit, taken));
            while let Some((update, permit, taken)) = next {
                let worker = Worker::new(workers.clone(), permit, true);
                WORKER.scope(worker, dispatch(&table, &on_error, &ctx, &update)).await;
                drop(taken);
                let mut lanes = lanes.lock().unwrap();
                next = lanes.get_mut(&lane).and_then(VecDeque::pop_front);
                if next.is_none() {
                    lanes.remove(&lane);
                }
            }
        });
    }

    /// Waits until every update taken in was handled.
    async fn finish(&self) {
        // Handlers still waiting for updates won't get them.
        if let Some(conversations) = &self.conversations {
            conversations.stop();
        }
        let mut taken = self.taken.subscribe();
        let _ = taken.wait_for(|taken| *taken == 0).await;
    }
}

async fn run_hooks(hooks: &[Hook], on_error: &Arc<dyn Fn(BoxError) + Send + Sync>, ctx: &Context) {
    for hook in hooks {
        if let Err(error) = hook(ctx.clone()).await {
            on_error(error);
        }
    }
}

async fn dispatch(table: &Table, on_error: &Arc<dyn Fn(BoxError) + Send + Sync>, ctx: &Context, update: &Update) {
    for run in table.watchers.iter().filter_map(|watcher| watcher(ctx, update)) {
        if let Err(error) = run.await {
            on_error(error);
        }
    }
    if let Some(limiter) = &table.limiter {
        if let Err(exceeded) = limiter.admit(ctx, update) {
            if let Some(Err(error)) = match exceeded {
                Some(run) => Some(run.await),
                None => None,
            } {
                on_error(error);
            }
            return;
        }
    }
    for handlers in table.groups.values() {
        let Some(run) = handlers.iter().find_map(|matcher| matcher(ctx, update)) else {
            continue;
        };
        match run.await {
            Ok(()) => {}
            Err(error) if error.is::<StopPropagation>() => return,
            Err(error) => match error.downcast::<Stopped>() {
                Ok(stopped) => {
                    on_error(stopped.0);
                    return;
                }
                Err(error) => on_error(error),
            },
        }
    }
}

impl Message {
    /// Reply parameters that answer this message.
    pub fn reply(&self) -> ReplyParameters {
        ReplyParameters::new().message_id(self.message_id)
    }
}
