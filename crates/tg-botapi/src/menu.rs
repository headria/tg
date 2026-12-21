//! Menus: inline keyboards whose buttons run handlers of their own and
//! lead from one menu to another, in the same message.
//!
//! ```no_run
//! use std::sync::atomic::{AtomicBool, Ordering};
//! use std::sync::Arc;
//! use tg_botapi::dispatcher::{filters, Dispatcher};
//! use tg_botapi::menu::{Menu, Menus};
//! use tg_botapi::types::Message;
//!
//! let alerts = Arc::new(AtomicBool::new(false));
//! let shown = alerts.clone();
//! let menus = Menus::new()
//!     .menu(
//!         Menu::new("main")
//!             .text("Say hello", |press| async move {
//!                 press.answer("Hello!").await?;
//!                 Ok(())
//!             })
//!             .submenu("Settings ›", "settings")
//!             .row()
//!             .url("Website", "https://example.com"),
//!     )
//!     .menu(
//!         Menu::new("settings")
//!             // Labels may change: the menu is drawn again after presses.
//!             .text_with(
//!                 move |_chat| format!("Alerts: {}", if shown.load(Ordering::Relaxed) { "on" } else { "off" }),
//!                 move |press| {
//!                     let alerts = alerts.clone();
//!                     async move {
//!                         alerts.fetch_xor(true, Ordering::Relaxed);
//!                         press.refresh().await?;
//!                         Ok(())
//!                     }
//!                 },
//!             )
//!             .back("‹ Back"),
//!     );
//! let shown = menus.clone();
//! Dispatcher::new()
//!     .menus(&menus)
//!     .on_message(filters::command(&["menu"]), move |ctx, message: Message| {
//!         let markup = shown.markup("main", message.chat.id);
//!         async move {
//!             ctx.bot.send_message(&message, "Menu").reply_markup(markup).await?;
//!             Ok(())
//!         }
//!     });
//! ```
//!
//! Each button that leads back to the bot carries the menu's id and the
//! button's place in it. Presses are answered once the button's handler is
//! done, unless it answered them itself; a press on a button that the menu
//! no longer has draws the menu as it is now.

use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use crate::dispatcher::{BoxError, Context, HandlerResult};
use crate::keyboard::InlineKeyboard;
use crate::types::{CallbackQuery, InlineKeyboardMarkup, Update};
use crate::Error;

type BoxFuture = Pin<Box<dyn Future<Output = HandlerResult> + Send>>;
type Handler = Arc<dyn Fn(MenuPress) -> BoxFuture + Send + Sync>;
type LabelFn = Arc<dyn Fn(i64) -> String + Send + Sync>;

/// What a menu's callback data starts with.
const PREFIX: &str = "menu:";
/// The longest id a menu may have, leaving room in the 64 bytes of
/// callback data for the prefix and the button's place.
pub const MAX_ID: usize = 48;

#[derive(Clone)]
enum Label {
    Fixed(String),
    /// Drawn for a chat, each time the menu is.
    Drawn(LabelFn),
}

impl Label {
    fn draw(&self, chat: i64) -> String {
        match self {
            Self::Fixed(label) => label.clone(),
            Self::Drawn(draw) => draw(chat),
        }
    }
}

#[derive(Clone)]
enum Action {
    Run(Handler),
    Submenu(String),
    Back,
    Url(String),
    WebApp(String),
    CopyText(String),
    SwitchInline(String),
    SwitchInlineCurrent(String),
}

#[derive(Clone)]
struct Button {
    label: Label,
    action: Action,
}

/// One menu: its buttons, row by row. Buttons go in the last row until
/// [`row`](Self::row) starts another.
#[derive(Clone)]
pub struct Menu {
    id: String,
    rows: Vec<Vec<Button>>,
}

impl Menu {
    /// A menu, by an id that other menus lead to it by: at most
    /// [`MAX_ID`] bytes, without `/`.
    ///
    /// # Panics
    ///
    /// If the id is empty, too long, or has a `/` in it.
    pub fn new(id: impl Into<String>) -> Self {
        let id = id.into();
        assert!(
            !id.is_empty() && id.len() <= MAX_ID && !id.contains('/'),
            "a menu id must be 1 to {MAX_ID} bytes, without '/': {id:?}"
        );
        Self { id, rows: Vec::new() }
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    fn push(mut self, label: Label, action: Action) -> Self {
        let button = Button { label, action };
        match self.rows.last_mut() {
            Some(row) => row.push(button),
            None => self.rows.push(vec![button]),
        }
        self
    }

    /// Starts a new row, unless the last one is still empty.
    pub fn row(mut self) -> Self {
        if self.rows.last().is_some_and(|row| !row.is_empty()) {
            self.rows.push(Vec::new());
        }
        self
    }

    /// A button that runs `handler` when pressed.
    pub fn text<H, F>(self, label: impl Into<String>, handler: H) -> Self
    where
        H: Fn(MenuPress) -> F + Send + Sync + 'static,
        F: Future<Output = HandlerResult> + Send + 'static,
    {
        self.push(Label::Fixed(label.into()), Action::Run(handler_of(handler)))
    }

    /// A button whose label is drawn for each chat (or, for inline
    /// messages, each user) each time the menu is.
    pub fn text_with<L, H, F>(self, label: L, handler: H) -> Self
    where
        L: Fn(i64) -> String + Send + Sync + 'static,
        H: Fn(MenuPress) -> F + Send + Sync + 'static,
        F: Future<Output = HandlerResult> + Send + 'static,
    {
        self.push(Label::Drawn(Arc::new(label)), Action::Run(handler_of(handler)))
    }

    /// A button that shows another menu in its place.
    pub fn submenu(self, label: impl Into<String>, menu: impl Into<String>) -> Self {
        self.push(Label::Fixed(label.into()), Action::Submenu(menu.into()))
    }

    /// A button that shows the menu that leads to this one.
    pub fn back(self, label: impl Into<String>) -> Self {
        self.push(Label::Fixed(label.into()), Action::Back)
    }

    pub fn url(self, label: impl Into<String>, url: impl Into<String>) -> Self {
        self.push(Label::Fixed(label.into()), Action::Url(url.into()))
    }

    pub fn web_app(self, label: impl Into<String>, url: impl Into<String>) -> Self {
        self.push(Label::Fixed(label.into()), Action::WebApp(url.into()))
    }

    pub fn copy_text(self, label: impl Into<String>, text: impl Into<String>) -> Self {
        self.push(Label::Fixed(label.into()), Action::CopyText(text.into()))
    }

    pub fn switch_inline(self, label: impl Into<String>, query: impl Into<String>) -> Self {
        self.push(Label::Fixed(label.into()), Action::SwitchInline(query.into()))
    }

    pub fn switch_inline_current(self, label: impl Into<String>, query: impl Into<String>) -> Self {
        self.push(Label::Fixed(label.into()), Action::SwitchInlineCurrent(query.into()))
    }

    fn button(&self, index: usize) -> Option<&Button> {
        self.rows.iter().flatten().nth(index)
    }

    fn leads_to(&self, id: &str) -> bool {
        self.rows
            .iter()
            .flatten()
            .any(|button| matches!(&button.action, Action::Submenu(to) if to == id))
    }

    fn draw(&self, chat: i64) -> InlineKeyboardMarkup {
        let mut keyboard = InlineKeyboard::new();
        let mut index = 0;
        for row in &self.rows {
            for button in row {
                let label = button.label.draw(chat);
                keyboard = match &button.action {
                    Action::Url(url) => keyboard.url(label, url),
                    Action::WebApp(url) => keyboard.web_app(label, url),
                    Action::CopyText(text) => keyboard.copy_text(label, text),
                    Action::SwitchInline(query) => keyboard.switch_inline(label, query),
                    Action::SwitchInlineCurrent(query) => keyboard.switch_inline_current(label, query),
                    Action::Run(_) | Action::Submenu(_) | Action::Back => {
                        keyboard.text(label, format!("{PREFIX}{}/{index}", self.id))
                    }
                };
                index += 1;
            }
            keyboard = keyboard.row();
        }
        keyboard.build()
    }
}

fn handler_of<H, F>(handler: H) -> Handler
where
    H: Fn(MenuPress) -> F + Send + Sync + 'static,
    F: Future<Output = HandlerResult> + Send + 'static,
{
    Arc::new(move |press| Box::pin(handler(press)))
}

/// A bot's menus, by id. Clones share them.
#[derive(Clone, Default)]
pub struct Menus(Arc<HashMap<String, Menu>>, Arc<Vec<String>>);

impl Menus {
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a menu.
    ///
    /// # Panics
    ///
    /// If there is already a menu with its id.
    pub fn menu(self, menu: Menu) -> Self {
        let (mut menus, mut order) = ((*self.0).clone(), (*self.1).clone());
        assert!(!menus.contains_key(&menu.id), "two menus with the id {:?}", menu.id);
        order.push(menu.id.clone());
        menus.insert(menu.id.clone(), menu);
        Self(Arc::new(menus), Arc::new(order))
    }

    /// A menu's keyboard, drawn for a chat, to send with a message.
    ///
    /// # Panics
    ///
    /// If there is no menu with this id.
    pub fn markup(&self, id: &str, chat: i64) -> InlineKeyboardMarkup {
        self.0
            .get(id)
            .unwrap_or_else(|| panic!("no menu with the id {id:?}"))
            .draw(chat)
    }

    /// The first menu added that leads to this one.
    fn parent(&self, id: &str) -> Option<&str> {
        self.1
            .iter()
            .find(|other| self.0[*other].leads_to(id))
            .map(String::as_str)
    }

    /// Runs what a press on one of the menus calls for: `None` for presses
    /// on other buttons.
    pub(crate) fn matcher(&self) -> impl Fn(&Context, &Update) -> Option<BoxFuture> + Send + Sync + 'static {
        let menus = self.clone();
        move |ctx, update| {
            let query = update.callback_query.as_ref()?;
            let (id, index) = query.data.as_deref()?.strip_prefix(PREFIX)?.split_once('/')?;
            let menu = menus.0.get(id)?;
            let index: usize = index.parse().ok()?;
            let press = MenuPress(Arc::new(PressState {
                ctx: ctx.clone(),
                query: (**query).clone(),
                menus: menus.clone(),
                menu: menu.id.clone(),
                answered: AtomicBool::new(false),
            }));
            let action = menu.button(index).map(|button| button.action.clone());
            Some(Box::pin(async move { press.run(action).await }))
        }
    }
}

struct PressState {
    ctx: Context,
    query: CallbackQuery,
    menus: Menus,
    menu: String,
    answered: AtomicBool,
}

/// A press of a menu's button, given to its handler.
#[derive(Clone)]
pub struct MenuPress(Arc<PressState>);

impl MenuPress {
    pub fn ctx(&self) -> &Context {
        &self.0.ctx
    }

    pub fn query(&self) -> &CallbackQuery {
        &self.0.query
    }

    /// The menu whose button was pressed.
    pub fn menu(&self) -> &str {
        &self.0.menu
    }

    /// What labels are drawn for: the chat of the message, or for inline
    /// messages, the user who pressed.
    pub fn chat(&self) -> i64 {
        let message = self.0.query.message.as_deref();
        message.map_or(self.0.query.from.id, |message| message.chat().id)
    }

    /// Answers the press with a notice at the top of the chat.
    pub async fn answer(&self, text: impl Into<String>) -> Result<(), Error> {
        self.answer_with(text.into(), false).await
    }

    /// Answers the press with an alert that the user must close.
    pub async fn alert(&self, text: impl Into<String>) -> Result<(), Error> {
        self.answer_with(text.into(), true).await
    }

    async fn answer_with(&self, text: String, alert: bool) -> Result<(), Error> {
        self.0.answered.store(true, Ordering::SeqCst);
        let bot = &self.0.ctx.bot;
        bot.answer_callback_query(&self.0.query.id)
            .text(text)
            .show_alert(alert)
            .await?;
        Ok(())
    }

    /// Shows another menu in this one's place.
    pub async fn navigate(&self, menu: &str) -> Result<(), Error> {
        let markup = self.0.menus.markup(menu, self.chat());
        self.edit(markup).await
    }

    /// Shows the menu that leads to this one, if there is one.
    pub async fn back(&self) -> Result<(), Error> {
        match self.0.menus.parent(&self.0.menu) {
            Some(parent) => self.navigate(parent).await,
            None => Ok(()),
        }
    }

    /// Draws this menu again, for labels that changed.
    pub async fn refresh(&self) -> Result<(), Error> {
        self.navigate(&self.0.menu).await
    }

    /// Takes the menu off the message.
    pub async fn close(&self) -> Result<(), Error> {
        self.edit(InlineKeyboardMarkup::new(Vec::new())).await
    }

    async fn edit(&self, markup: InlineKeyboardMarkup) -> Result<(), Error> {
        let query = &self.0.query;
        let mut request = self.0.ctx.bot.edit_message_reply_markup().reply_markup(markup);
        if let Some(message) = query.message.as_deref() {
            request = request.chat_id(message.chat().id).message_id(message.message_id());
        } else if let Some(id) = &query.inline_message_id {
            request = request.inline_message_id(id);
        }
        match request.await {
            // Drawn the same as before.
            Err(Error::Api(error)) if error.is("message is not modified") => Ok(()),
            result => result.map(drop),
        }
    }

    async fn run(self, action: Option<Action>) -> HandlerResult {
        let result: HandlerResult = match action {
            Some(Action::Run(handler)) => handler(self.clone()).await,
            Some(Action::Submenu(menu)) if self.0.menus.0.contains_key(&menu) => {
                self.navigate(&menu).await.map_err(BoxError::from)
            }
            Some(Action::Back) => self.back().await.map_err(BoxError::from),
            // A button that is gone, or leads nowhere: the menu as it is.
            _ => self.refresh().await.map_err(BoxError::from),
        };
        if !self.0.answered.load(Ordering::SeqCst) {
            let answered = self.0.ctx.bot.answer_callback_query(&self.0.query.id).await;
            if let (Ok(()), Err(error)) = (&result, answered) {
                return Err(error.into());
            }
        }
        result
    }
}
