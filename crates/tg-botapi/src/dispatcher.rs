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

use std::collections::{BTreeMap, BTreeSet};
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

/// Runs handlers for a bot's updates. See [the module](self).
pub struct Dispatcher {
    groups: BTreeMap<i32, Vec<Matcher>>,
    group: i32,
    workers: usize,
    kinds: BTreeSet<&'static str>,
    on_error: Arc<dyn Fn(BoxError) + Send + Sync>,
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
            kinds: BTreeSet::new(),
            on_error: Arc::new(|error| eprintln!("tg-botapi: a handler failed: {error}")),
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

    /// What to do with a handler's error, and with errors fetching updates.
    /// By default they are printed to standard error.
    pub fn on_error(mut self, on_error: impl Fn(BoxError) + Send + Sync + 'static) -> Self {
        self.on_error = Arc::new(on_error);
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
        let me = bot.get_me().await?;
        let ctx = Context {
            bot: bot.clone(),
            me: Arc::new(me),
        };
        let mut poller = bot.poller().allowed_updates(self.allowed_updates());
        let groups = Arc::new(self.groups);
        let workers = Arc::new(tokio::sync::Semaphore::new(self.workers));
        loop {
            let update = match poller.next().await {
                Ok(update) => update,
                Err(error) => {
                    (self.on_error)(Box::new(error));
                    tokio::time::sleep(Duration::from_secs(1)).await;
                    continue;
                }
            };
            // With one worker, the next update waits here for the permit,
            // so they are handled in order.
            let permit = workers.clone().acquire_owned().await.expect("never closed");
            let (groups, on_error, ctx) = (groups.clone(), self.on_error.clone(), ctx.clone());
            tokio::spawn(async move {
                dispatch(&groups, &on_error, &ctx, &update).await;
                drop(permit);
            });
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
