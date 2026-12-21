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

use crate::types::*;
use crate::{Bot, Error};

pub mod filters;

pub use filters::Filter;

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
type Lanes = Arc<std::sync::Mutex<HashMap<i64, VecDeque<(Update, tokio::sync::OwnedSemaphorePermit)>>>>;

/// Runs handlers for a bot's updates. See [the module](self).
pub struct Dispatcher {
    groups: BTreeMap<i32, Vec<Matcher>>,
    group: i32,
    workers: usize,
    by_chat: bool,
    drop_pending: bool,
    kinds: BTreeSet<&'static str>,
    on_error: Arc<dyn Fn(BoxError) + Send + Sync>,
    start_hooks: Vec<Hook>,
    stop_hooks: Vec<Hook>,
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
            groups: BTreeMap::new(),
            group: 0,
            workers: 8,
            by_chat: false,
            drop_pending: false,
            kinds: BTreeSet::new(),
            on_error: Arc::new(|error| eprintln!("tg-botapi: a handler failed: {error}")),
            start_hooks: Vec::new(),
            stop_hooks: Vec::new(),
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
        self.groups.entry(self.group).or_default().push(matcher);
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
        dispatch(&self.groups, &self.on_error, ctx, update).await;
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
        let me = bot.get_me().await?;
        let ctx = Context {
            bot: bot.clone(),
            me: Arc::new(me),
        };
        let mut poller = bot.poller().allowed_updates(self.allowed_updates());
        if self.drop_pending {
            poller.drop_pending().await?;
        }
        run_hooks(&self.start_hooks, &self.on_error, &ctx).await;
        let groups = Arc::new(self.groups);
        let workers = Arc::new(tokio::sync::Semaphore::new(self.workers));
        let lanes: Lanes = Arc::default();
        let by_chat = self.by_chat;
        let handle = |update: Update| {
            let (groups, workers, on_error, ctx, lanes) = (
                groups.clone(),
                workers.clone(),
                self.on_error.clone(),
                ctx.clone(),
                lanes.clone(),
            );
            async move {
                // With one worker, the next update waits here for the
                // permit, so they are handled in order.
                let permit = workers.acquire_owned().await.expect("never closed");
                let lane = by_chat.then(|| update.chat().map(|chat| chat.id).or(update.from().map(|user| user.id)));
                let Some(Some(lane)) = lane else {
                    tokio::spawn(async move {
                        dispatch(&groups, &on_error, &ctx, &update).await;
                        drop(permit);
                    });
                    return;
                };
                {
                    let mut lanes = lanes.lock().unwrap();
                    if let Some(waiting) = lanes.get_mut(&lane) {
                        // Its chat's task takes it after those before it.
                        waiting.push_back((update, permit));
                        return;
                    }
                    lanes.insert(lane, VecDeque::new());
                }
                tokio::spawn(async move {
                    let mut next = Some((update, permit));
                    while let Some((update, permit)) = next {
                        dispatch(&groups, &on_error, &ctx, &update).await;
                        drop(permit);
                        let mut lanes = lanes.lock().unwrap();
                        next = lanes.get_mut(&lane).and_then(VecDeque::pop_front);
                        if next.is_none() {
                            lanes.remove(&lane);
                        }
                    }
                });
            }
        };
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
                Ok(update) => handle(update).await,
                Err(error) => {
                    (self.on_error)(Box::new(error));
                    tokio::select! {
                        biased;
                        () = &mut shutdown => break,
                        () = tokio::time::sleep(Duration::from_secs(1)) => {}
                    }
                }
            }
        }
        for update in poller.take_fetched() {
            handle(update).await;
        }
        let all = u32::try_from(self.workers).unwrap_or(u32::MAX);
        drop(workers.acquire_many(all).await.expect("never closed"));
        if let Err(error) = poller.confirm().await {
            (self.on_error)(Box::new(error));
        }
        run_hooks(&self.stop_hooks, &self.on_error, &ctx).await;
        Ok(())
    }
}

async fn run_hooks(hooks: &[Hook], on_error: &Arc<dyn Fn(BoxError) + Send + Sync>, ctx: &Context) {
    for hook in hooks {
        if let Err(error) = hook(ctx.clone()).await {
            on_error(error);
        }
    }
}

async fn dispatch(
    groups: &BTreeMap<i32, Vec<Matcher>>,
    on_error: &Arc<dyn Fn(BoxError) + Send + Sync>,
    ctx: &Context,
    update: &Update,
) {
    for handlers in groups.values() {
        let Some(run) = handlers.iter().find_map(|matcher| matcher(ctx, update)) else {
            continue;
        };
        match run.await {
            Ok(()) => {}
            Err(error) if error.is::<StopPropagation>() => return,
            Err(error) => on_error(error),
        }
    }
}

impl Message {
    /// Reply parameters that answer this message.
    pub fn reply(&self) -> ReplyParameters {
        ReplyParameters::new().message_id(self.message_id)
    }
}
