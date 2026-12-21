//! Wizards: conversations as numbered steps whose place is kept in a
//! [session storage](crate::session::Storage), as Telegraf's scenes and
//! `WizardScene`. Where [conversations](crate::conversation) wait inside
//! one handler, and are lost if the bot stops, a wizard's place and data
//! are saved after every step, so it goes on where it was after a restart.
//!
//! ```no_run
//! use tg_botapi::dispatcher::{filters, Dispatcher};
//! use tg_botapi::scenes::{Scenes, Wizard};
//! use tg_botapi::session::MemoryStorage;
//!
//! let order = Wizard::new("order")
//!     .step(|step, update| async move {
//!         step.bot().send_message(step.chat_id(&update).unwrap(), "What would you like?").await?;
//!         step.next();
//!         Ok(())
//!     })
//!     .step(|step, update| async move {
//!         let chat = step.chat_id(&update).unwrap();
//!         let Some(dish) = update.message.and_then(|message| message.text) else {
//!             step.bot().send_message(chat, "Please write it out.").await?;
//!             return Ok(()); // the same step again, with the next update
//!         };
//!         step.set("dish", &dish)?;
//!         step.bot().send_message(chat, format!("One {dish}, coming up")).await?;
//!         step.leave();
//!         Ok(())
//!     });
//! let scenes = Scenes::new(MemoryStorage::new()).wizard(order);
//! let entering = scenes.clone();
//! Dispatcher::new()
//!     .scenes(&scenes)
//!     .on_update(filters::all(), move |ctx, update| {
//!         let scenes = entering.clone();
//!         async move { scenes.enter(&ctx, update, "order").await }
//!     });
//! ```
//!
//! A wizard's steps get the messages and button presses of the user who
//! entered it, in the chat they entered it in, before any other handler;
//! a step that neither moves on nor leaves gets the next one too.

use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::dispatcher::{BoxError, Context, HandlerResult, StopPropagation};
use crate::session::{ByChatAndUser, SessionKey, Sessions, Storage};
use crate::types::Update;
use crate::Bot;

/// How many times one update may enter a wizard from another's step,
/// so that two wizards entering each other don't go on for ever.
const ENTERS: usize = 8;

/// Where a user is in a wizard, as saved.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SceneState {
    /// The wizard's name, if one is going on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scene: Option<String>,
    #[serde(default)]
    pub step: usize,
    /// What the steps kept, by name.
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub data: Map<String, Value>,
}

type StepFn = Arc<dyn Fn(Step, Update) -> Pin<Box<dyn Future<Output = HandlerResult> + Send>> + Send + Sync>;

/// A wizard: its steps, in order.
#[derive(Clone)]
pub struct Wizard {
    name: String,
    steps: Vec<StepFn>,
    on_leave: Option<StepFn>,
}

impl Wizard {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            steps: Vec::new(),
            on_leave: None,
        }
    }

    /// The next step. The first runs as the wizard is entered, with the
    /// update that entered it.
    pub fn step<H, F>(mut self, handler: H) -> Self
    where
        H: Fn(Step, Update) -> F + Send + Sync + 'static,
        F: Future<Output = HandlerResult> + Send + 'static,
    {
        self.steps
            .push(Arc::new(move |step, update| Box::pin(handler(step, update))));
        self
    }

    /// Runs as the wizard is left, by a step or by [`Scenes::leave`], with
    /// its data still there.
    pub fn on_leave<H, F>(mut self, handler: H) -> Self
    where
        H: Fn(Step, Update) -> F + Send + Sync + 'static,
        F: Future<Output = HandlerResult> + Send + 'static,
    {
        self.on_leave = Some(Arc::new(move |step, update| Box::pin(handler(step, update))));
        self
    }

    pub fn name(&self) -> &str {
        &self.name
    }
}

/// What a step does next, as it says.
#[derive(Debug, Clone, PartialEq)]
enum Move {
    Stay,
    To(usize),
    Leave,
    Enter(String),
}

/// What a step is given: the context, and its wizard's data and place.
/// Clones share them.
#[derive(Clone)]
pub struct Step {
    pub ctx: Context,
    state: Arc<Mutex<(SceneState, Move)>>,
}

impl Step {
    pub fn bot(&self) -> &Bot {
        &self.ctx.bot
    }

    /// The chat an update came from, to answer in.
    pub fn chat_id(&self, update: &Update) -> Option<i64> {
        update.chat().map(|chat| chat.id)
    }

    /// The step this is, from 0.
    pub fn index(&self) -> usize {
        self.state.lock().unwrap().0.step
    }

    /// Goes on to the next step with the next update; past the last, leaves.
    pub fn next(&self) {
        let mut state = self.state.lock().unwrap();
        state.1 = Move::To(state.0.step + 1);
    }

    /// Goes back a step for the next update.
    pub fn back(&self) {
        let mut state = self.state.lock().unwrap();
        state.1 = Move::To(state.0.step.saturating_sub(1));
    }

    /// Goes to this step for the next update.
    pub fn select(&self, step: usize) {
        self.state.lock().unwrap().1 = Move::To(step);
    }

    /// Stays at this step: the next update comes here again, as when the
    /// step says nothing.
    pub fn stay(&self) {
        self.state.lock().unwrap().1 = Move::Stay;
    }

    /// Leaves the wizard once the step is done, forgetting its data.
    pub fn leave(&self) {
        self.state.lock().unwrap().1 = Move::Leave;
    }

    /// Leaves this wizard for another once the step is done; its first step
    /// runs at once, with this update.
    pub fn enter(&self, wizard: impl Into<String>) {
        self.state.lock().unwrap().1 = Move::Enter(wizard.into());
    }

    /// What the steps kept under `key`, if it reads as a `T`.
    pub fn get<T: DeserializeOwned>(&self, key: &str) -> Option<T> {
        let state = self.state.lock().unwrap();
        state.0.data.get(key).and_then(|value| T::deserialize(value).ok())
    }

    /// Keeps a value under `key`, for the steps after.
    pub fn set<T: Serialize + ?Sized>(&self, key: &str, value: &T) -> Result<(), BoxError> {
        let value = serde_json::to_value(value)?;
        self.state.lock().unwrap().0.data.insert(key.to_owned(), value);
        Ok(())
    }

    pub fn remove(&self, key: &str) -> Option<Value> {
        self.state.lock().unwrap().0.data.remove(key)
    }

    /// Everything the steps kept.
    pub fn data(&self) -> Map<String, Value> {
        self.state.lock().unwrap().0.data.clone()
    }
}

/// The wizards, and where each user is in them. Clones share them.
pub struct Scenes<S: Storage<SceneState>> {
    sessions: Sessions<SceneState, S>,
    wizards: Arc<HashMap<String, Wizard>>,
}

impl<S: Storage<SceneState>> Clone for Scenes<S> {
    fn clone(&self) -> Self {
        Self {
            sessions: self.sessions.clone(),
            wizards: self.wizards.clone(),
        }
    }
}

impl<S: Storage<SceneState>> Scenes<S> {
    /// Wizards whose places are kept in `storage`, by chat and user.
    pub fn new(storage: S) -> Self {
        Self {
            sessions: Sessions::new(storage, SceneState::default),
            wizards: Arc::default(),
        }
    }

    /// Adds a wizard, or replaces the one with its name. Add them all
    /// before cloning the scenes.
    pub fn wizard(mut self, wizard: Wizard) -> Self {
        Arc::make_mut(&mut self.wizards).insert(wizard.name.clone(), wizard);
        self
    }

    /// The sessions that places are kept in.
    pub fn sessions(&self) -> &Sessions<SceneState, S> {
        &self.sessions
    }

    /// Where the update's sender is in its chat, if in a wizard: its name
    /// and step.
    pub async fn current(&self, update: impl Into<Update>) -> Result<Option<(String, usize)>, BoxError> {
        let update = update.into();
        let Some(key) = ByChatAndUser(&update).session_key() else {
            return Ok(None);
        };
        let session = self.sessions.get_by(key).await?;
        Ok(session.scene.clone().map(|scene| (scene, session.step)))
    }

    /// Enters a wizard for the update's sender in its chat, leaving the one
    /// they were in, and runs its first step with the update: an
    /// [`Update`], or a [`Message`](crate::types::Message) or
    /// [`CallbackQuery`](crate::types::CallbackQuery) that a handler got.
    pub async fn enter(&self, ctx: &Context, update: impl Into<Update>, wizard: &str) -> HandlerResult {
        let update = &update.into();
        let key = ByChatAndUser(update).session_key().ok_or(NotInAChat)?;
        let mut session = self.sessions.get_by(key).await?;
        let left = self.leave_state(ctx, update, &session).await;
        *session = SceneState {
            scene: Some(wizard.to_owned()),
            step: 0,
            data: Map::new(),
        };
        let ran = match left {
            Ok(()) => self.run(ctx, update, &mut session).await.map(drop),
            Err(error) => Err(error),
        };
        if session.scene.is_none() {
            session.delete().await?;
        } else {
            session.save().await?;
        }
        ran
    }

    /// Leaves the wizard that the update's sender is in, if any, running
    /// its [leave handler](Wizard::on_leave).
    pub async fn leave(&self, ctx: &Context, update: impl Into<Update>) -> HandlerResult {
        let update = &update.into();
        let Some(key) = ByChatAndUser(update).session_key() else {
            return Ok(());
        };
        let session = self.sessions.get_by(key).await?;
        if session.scene.is_none() {
            return Ok(());
        }
        let left = self.leave_state(ctx, update, &session).await;
        session.delete().await?;
        left
    }

    async fn leave_state(&self, ctx: &Context, update: &Update, state: &SceneState) -> HandlerResult {
        let Some(on_leave) = state
            .scene
            .as_deref()
            .and_then(|name| self.wizards.get(name))
            .and_then(|wizard| wizard.on_leave.clone())
        else {
            return Ok(());
        };
        let step = Step {
            ctx: ctx.clone(),
            state: Arc::new(Mutex::new((state.clone(), Move::Stay))),
        };
        on_leave(step, update.clone()).await
    }

    /// Runs the step the session is at, and the first steps of wizards it
    /// enters, then moves the session as they said: `Ok(false)` if there
    /// was no step to run.
    async fn run(&self, ctx: &Context, update: &Update, state: &mut SceneState) -> Result<bool, BoxError> {
        // A leave handler's error, reported once the steps are done: the
        // wizard is left all the same.
        let mut leaving: HandlerResult = Ok(());
        for entered in 0..ENTERS {
            let wizard = state.scene.as_deref().and_then(|name| self.wizards.get(name));
            let Some(handler) = wizard.and_then(|wizard| wizard.steps.get(state.step)) else {
                // A wizard that is gone, or a step past its last: out.
                *state = SceneState::default();
                return leaving.map(|()| entered > 0);
            };
            let step = Step {
                ctx: ctx.clone(),
                state: Arc::new(Mutex::new((state.clone(), Move::Stay))),
            };
            let ran = handler(step.clone(), update.clone()).await;
            let (after, moved) = step.state.lock().unwrap().clone();
            *state = after;
            match moved {
                Move::Stay => {}
                Move::To(next) => {
                    state.step = next;
                    if wizard.is_some_and(|wizard| next >= wizard.steps.len()) {
                        leaving = leaving.and(self.leave_state(ctx, update, state).await);
                        *state = SceneState::default();
                    }
                }
                Move::Leave => {
                    leaving = leaving.and(self.leave_state(ctx, update, state).await);
                    *state = SceneState::default();
                }
                Move::Enter(next) => {
                    ran?;
                    leaving = leaving.and(self.leave_state(ctx, update, state).await);
                    *state = SceneState {
                        scene: Some(next),
                        step: 0,
                        data: Map::new(),
                    };
                    continue;
                }
            }
            return ran.and(leaving).map(|()| true);
        }
        Err("wizards entered each other too many times for one update".into())
    }

    /// Runs the step that the update's sender is at, if they are in a
    /// wizard: `Ok(false)` if they aren't.
    pub async fn handle(&self, ctx: &Context, update: &Update) -> Result<bool, BoxError> {
        let Some(key) = ByChatAndUser(update).session_key() else {
            return Ok(false);
        };
        let mut session = self.sessions.get_by(key).await?;
        if session.scene.is_none() {
            return Ok(false);
        }
        let ran = self.run(ctx, update, &mut session).await;
        if session.scene.is_none() {
            session.delete().await?;
        } else {
            session.save().await?;
        }
        ran
    }

    /// For the dispatcher: the handler that gives updates to wizards, and
    /// stops them from going further when a wizard took them, even if its
    /// step failed.
    pub(crate) async fn dispatch(self, ctx: Context, update: Update) -> HandlerResult {
        match self.handle(&ctx, &update).await {
            Ok(false) => Ok(()),
            Ok(true) => Err(StopPropagation.into()),
            Err(error) => Err(Box::new(crate::dispatcher::Stopped(error))),
        }
    }
}

/// The update had no chat and sender to keep a wizard's place by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NotInAChat;

impl std::fmt::Display for NotInAChat {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("a wizard needs an update with a chat and a sender")
    }
}

impl std::error::Error for NotInAChat {}
