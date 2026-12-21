//! Command menus by scope and language, as grammY's commands plugin: each
//! command is written once, with where it is listed and what it is called
//! in other languages, and the group sets every menu Telegram needs and
//! matches every name the command goes by.
//!
//! ```no_run
//! # async fn run(bot: tg_botapi::Bot) -> Result<(), tg_botapi::Error> {
//! use tg_botapi::commands::{CommandGroup, MenuCommand};
//! use tg_botapi::types::BotCommandScopeAllChatAdministrators;
//!
//! let commands = CommandGroup::new()
//!     .command(MenuCommand::new("start", "Start the bot").localize("de", "start", "Bot starten"))
//!     .command(MenuCommand::new("ban", "Ban a member").scope(BotCommandScopeAllChatAdministrators::new()));
//! commands.set(&bot).await?;
//! let start = commands.filter("start");
//! # let _ = start;
//! # Ok(())
//! # }
//! ```

use std::sync::Arc;

use crate::dispatcher::filters::{parse_command, Filter};
use crate::types::{BotCommand, BotCommandScope, BotCommandScopeDefault, ChatId, Message};
use crate::{Bot, Error};

/// How alike a mistyped command must be to one of the group's for
/// [`CommandGroup::suggest`] to offer it, from 0 to 1, as grammY's default.
pub const SIMILARITY: f64 = 0.82;

/// A command as the group lists and matches it.
#[derive(Debug, Clone, PartialEq)]
pub struct MenuCommand {
    name: String,
    description: String,
    /// Where it is listed; the default scope when empty.
    scopes: Vec<BotCommandScope>,
    /// By language: its name and description there.
    translations: Vec<(String, String, String)>,
    ephemeral: bool,
}

impl MenuCommand {
    /// A command, such as `"start"` for `/start`. Telegram takes names of
    /// 1 to 32 lower-case letters, digits and underscores.
    pub fn new(name: impl Into<String>, description: impl Into<String>) -> Self {
        Self {
            name: name.into().to_lowercase(),
            description: description.into(),
            scopes: Vec::new(),
            translations: Vec::new(),
            ephemeral: false,
        }
    }

    /// Lists the command in this scope too, as for one chat or for the
    /// admins of groups. A command with no scope is in the default one.
    pub fn scope(mut self, scope: impl Into<BotCommandScope>) -> Self {
        let scope = scope.into();
        if !self.scopes.contains(&scope) {
            self.scopes.push(scope);
        }
        self
    }

    /// Its name and description for users whose app is in this language,
    /// a two-letter code such as `"de"`. The name is matched for everyone.
    pub fn localize(mut self, language: &str, name: impl Into<String>, description: impl Into<String>) -> Self {
        let language = language.to_lowercase();
        self.translations.retain(|(lang, ..)| *lang != language);
        self.translations
            .push((language, name.into().to_lowercase(), description.into()));
        self
    }

    /// Marks the command as one that answers with a message only its sender
    /// sees.
    pub fn ephemeral(mut self) -> Self {
        self.ephemeral = true;
        self
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn description(&self) -> &str {
        &self.description
    }

    /// Its name, then its names in other languages, each once.
    pub fn names(&self) -> Vec<&str> {
        let mut names = vec![self.name.as_str()];
        for (_, name, _) in &self.translations {
            if !names.contains(&name.as_str()) {
                names.push(name);
            }
        }
        names
    }

    /// How a menu in this language lists it.
    fn listed(&self, language: Option<&str>) -> BotCommand {
        let translated = language.and_then(|language| self.translations.iter().find(|(lang, ..)| lang == language));
        let (name, description) = match translated {
            Some((_, name, description)) => (name, description),
            None => (&self.name, &self.description),
        };
        let mut command = BotCommand::new(name.clone(), description.clone());
        command.is_ephemeral = self.ephemeral;
        command
    }

    fn scopes(&self) -> Vec<BotCommandScope> {
        if self.scopes.is_empty() {
            vec![BotCommandScopeDefault::new().into()]
        } else {
            self.scopes.clone()
        }
    }

    /// Whether a message is in a chat where the command is listed. Being
    /// an admin is not checked: that needs a request.
    fn listed_for(&self, message: &Message) -> bool {
        let chat = &message.chat;
        let is_chat = |id: &ChatId| match id {
            ChatId::Id(id) => *id == chat.id,
            ChatId::Username(name) => chat
                .username
                .as_deref()
                .is_some_and(|username| username.eq_ignore_ascii_case(name.trim_start_matches('@'))),
        };
        let in_group = chat.kind == "group" || chat.kind == "supergroup";
        self.scopes().iter().any(|scope| match scope {
            BotCommandScope::Default(_) | BotCommandScope::Unknown(_) => true,
            BotCommandScope::AllPrivateChats(_) => chat.kind == "private",
            BotCommandScope::AllGroupChats(_) | BotCommandScope::AllChatAdministrators(_) => in_group,
            BotCommandScope::Chat(scope) => is_chat(&scope.chat_id),
            BotCommandScope::ChatAdministrators(scope) => is_chat(&scope.chat_id),
            BotCommandScope::ChatMember(scope) => {
                is_chat(&scope.chat_id) && message.from.as_ref().is_some_and(|from| from.id == scope.user_id)
            }
        })
    }
}

/// One `setMyCommands` call: the commands that one scope lists for users of
/// one language, or of any language without its own menu.
#[derive(Debug, Clone, PartialEq)]
pub struct CommandMenu {
    pub scope: BotCommandScope,
    pub language: Option<String>,
    pub commands: Vec<BotCommand>,
}

/// Commands, as grammY's `CommandGroup`. See the [module](self).
#[derive(Debug, Clone)]
pub struct CommandGroup {
    commands: Vec<MenuCommand>,
    prefixes: Vec<String>,
}

impl Default for CommandGroup {
    fn default() -> Self {
        Self::new()
    }
}

impl CommandGroup {
    /// A group whose commands start with `/`.
    pub fn new() -> Self {
        Self {
            commands: Vec::new(),
            prefixes: vec!["/".into()],
        }
    }

    /// Matches commands after these prefixes instead, such as `!`. Menus
    /// always use `/`.
    pub fn prefixes(mut self, prefixes: &[&str]) -> Self {
        self.prefixes = prefixes.iter().map(|prefix| (*prefix).to_owned()).collect();
        self
    }

    /// Adds a command, or replaces the one with its name.
    pub fn command(mut self, command: MenuCommand) -> Self {
        match self.commands.iter_mut().find(|known| known.name == command.name) {
            Some(known) => *known = command,
            None => self.commands.push(command),
        }
        self
    }

    pub fn commands(&self) -> &[MenuCommand] {
        &self.commands
    }

    pub fn get(&self, name: &str) -> Option<&MenuCommand> {
        self.commands.iter().find(|command| command.name == name)
    }

    /// Every menu the commands make: for each scope, one for any language,
    /// and one for each language that a command in it is translated into,
    /// listing the others by their own names.
    pub fn menus(&self) -> Vec<CommandMenu> {
        let mut scopes: Vec<BotCommandScope> = Vec::new();
        for command in &self.commands {
            for scope in command.scopes() {
                if !scopes.contains(&scope) {
                    scopes.push(scope);
                }
            }
        }
        let mut menus = Vec::new();
        for scope in scopes {
            let listed: Vec<&MenuCommand> = self
                .commands
                .iter()
                .filter(|command| command.scopes().contains(&scope))
                .collect();
            let mut languages: Vec<Option<&str>> = vec![None];
            for command in &listed {
                for (language, ..) in &command.translations {
                    if !languages.contains(&Some(language.as_str())) {
                        languages.push(Some(language));
                    }
                }
            }
            for language in languages {
                menus.push(CommandMenu {
                    scope: scope.clone(),
                    language: language.map(str::to_owned),
                    commands: listed.iter().map(|command| command.listed(language)).collect(),
                });
            }
        }
        menus
    }

    /// Sets every [menu](Self::menus), one request each, stopping at the
    /// first error.
    pub async fn set(&self, bot: &Bot) -> Result<(), Error> {
        for menu in self.menus() {
            let mut request = bot.set_my_commands(menu.commands).scope(menu.scope);
            if let Some(language) = menu.language {
                request = request.language_code(language);
            }
            request.await?;
        }
        Ok(())
    }

    /// The command of the group that a message starts with, by any of its
    /// names, if it is listed in the message's chat and names no other bot.
    pub fn matching(&self, message: &Message, username: Option<&str>) -> Option<&MenuCommand> {
        let prefixes: Vec<&str> = self.prefixes.iter().map(String::as_str).collect();
        let command = parse_command(message.text.as_deref()?, &prefixes)?;
        let for_us = match (&command.mention, username) {
            (None, _) => true,
            (Some(mention), Some(username)) => mention.eq_ignore_ascii_case(username),
            (Some(_), None) => false,
        };
        if !for_us {
            return None;
        }
        self.commands
            .iter()
            .find(|known| known.names().contains(&command.name.as_str()) && known.listed_for(message))
    }

    /// Messages with this command of the group, by any of its names, in
    /// chats where it is listed. No command has that name: none match.
    pub fn filter(&self, name: &str) -> Filter<Message> {
        let group = Arc::new(self.clone());
        let name = name.to_lowercase();
        Filter::new(move |message: &Message, ctx| {
            group
                .matching(message, ctx.me.username.as_deref())
                .is_some_and(|command| command.name == name)
        })
    }

    /// Messages with any of the group's commands.
    pub fn any(&self) -> Filter<Message> {
        let group = Arc::new(self.clone());
        Filter::new(move |message: &Message, ctx| group.matching(message, ctx.me.username.as_deref()).is_some())
    }

    /// Messages that start with a command for this bot that the group
    /// doesn't have, as grammY's `commandNotFound`: answer them with
    /// [`suggest`](Self::suggest).
    pub fn not_found(&self) -> Filter<Message> {
        let group = Arc::new(self.clone());
        Filter::new(move |message: &Message, ctx| {
            let prefixes: Vec<&str> = group.prefixes.iter().map(String::as_str).collect();
            let Some(command) = message.text.as_deref().and_then(|text| parse_command(text, &prefixes)) else {
                return false;
            };
            let username = ctx.me.username.as_deref();
            let for_us = match (&command.mention, username) {
                (None, _) => true,
                (Some(mention), Some(username)) => mention.eq_ignore_ascii_case(username),
                (Some(_), None) => false,
            };
            for_us && group.matching(message, username).is_none()
        })
    }

    /// The name of the command most like `typed` (without its prefix),
    /// preferring names in the user's language, if one is at least
    /// [`SIMILARITY`] alike.
    pub fn suggest(&self, typed: &str, language: Option<&str>) -> Option<&str> {
        let typed = self
            .prefixes
            .iter()
            .find_map(|prefix| typed.strip_prefix(prefix.as_str()))
            .unwrap_or(typed);
        let typed = typed.split('@').next().unwrap_or(typed).to_lowercase();
        let mut best: Option<(f64, &str)> = None;
        for command in &self.commands {
            let shown = match language.and_then(|language| command.translations.iter().find(|(l, ..)| l == language)) {
                Some((_, name, _)) => name.as_str(),
                None => command.name.as_str(),
            };
            for name in command.names() {
                let score = jaro_winkler(&typed, name);
                if score >= SIMILARITY && best.map_or(true, |(top, _)| score > top) {
                    best = Some((score, shown));
                }
            }
        }
        best.map(|(_, name)| name)
    }
}

/// How alike two words are, from 0 to 1, by Jaro–Winkler: the share of
/// letters they have in common near the same places, more for a common
/// start.
pub fn jaro_winkler(a: &str, b: &str) -> f64 {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    if a.is_empty() && b.is_empty() {
        return 1.0;
    }
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    let reach = (a.len().max(b.len()) / 2).saturating_sub(1);
    let mut a_matched = vec![false; a.len()];
    let mut b_matched = vec![false; b.len()];
    let mut matches = 0usize;
    for (i, ch) in a.iter().enumerate() {
        let start = i.saturating_sub(reach);
        let end = (i + reach + 1).min(b.len());
        for j in start..end {
            if !b_matched[j] && b[j] == *ch {
                a_matched[i] = true;
                b_matched[j] = true;
                matches += 1;
                break;
            }
        }
    }
    if matches == 0 {
        return 0.0;
    }
    let a_order = a.iter().zip(&a_matched).filter(|(_, m)| **m).map(|(ch, _)| ch);
    let b_order = b.iter().zip(&b_matched).filter(|(_, m)| **m).map(|(ch, _)| ch);
    let transpositions = a_order.zip(b_order).filter(|(x, y)| x != y).count() / 2;
    let m = matches as f64;
    let jaro = (m / a.len() as f64 + m / b.len() as f64 + (m - transpositions as f64) / m) / 3.0;
    let prefix = a.iter().zip(&b).take(4).take_while(|(x, y)| x == y).count();
    jaro + prefix as f64 * 0.1 * (1.0 - jaro)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{BotCommandScopeAllPrivateChats, BotCommandScopeChat};

    #[test]
    fn jaro_winkler_scores_known_pairs() {
        let close = |a, b, want: f64| {
            let got = jaro_winkler(a, b);
            assert!((got - want).abs() < 0.001, "{a} {b}: {got}");
        };
        close("martha", "marhta", 0.961);
        close("dwayne", "duane", 0.840);
        close("dixon", "dicksonx", 0.813);
        close("same", "same", 1.0);
        close("abc", "xyz", 0.0);
        close("", "", 1.0);
        close("a", "", 0.0);
        // Letters further apart than half the longer word, less one, are
        // not matched.
        close("abcdefgh", "ehabcdfg", 0.833);
        close("abcdef", "defabc", 0.0);
        // At most four letters of a common start count.
        close("abcdefx", "abcdefy", 0.943);
    }

    #[test]
    fn menus_are_made_for_each_scope_and_language() {
        let group = CommandGroup::new()
            .command(MenuCommand::new("start", "Start").localize("de", "starten", "Starten"))
            .command(MenuCommand::new("help", "Help").scope(BotCommandScopeAllPrivateChats::new()))
            .command(
                MenuCommand::new("settings", "Settings")
                    .scope(BotCommandScopeAllPrivateChats::new())
                    .localize("fr", "reglages", "Réglages")
                    .ephemeral(),
            );
        let menus = group.menus();
        let shape: Vec<(bool, Option<&str>, Vec<&str>)> = menus
            .iter()
            .map(|menu| {
                (
                    matches!(menu.scope, BotCommandScope::Default(_)),
                    menu.language.as_deref(),
                    menu.commands.iter().map(|c| c.command.as_str()).collect(),
                )
            })
            .collect();
        assert_eq!(
            shape,
            [
                (true, None, vec!["start"]),
                (true, Some("de"), vec!["starten"]),
                (false, None, vec!["help", "settings"]),
                (false, Some("fr"), vec!["help", "reglages"]),
            ]
        );
        assert_eq!(menus[3].commands[1].description, "Réglages");
        assert!(menus[3].commands[1].is_ephemeral && !menus[3].commands[0].is_ephemeral);
    }

    #[test]
    fn a_command_is_replaced_and_its_translations_too() {
        let group = CommandGroup::new().command(MenuCommand::new("Start", "Old")).command(
            MenuCommand::new("start", "New")
                .localize("DE", "a", "A")
                .localize("de", "b", "B")
                .scope(BotCommandScopeChat::new(ChatId::Id(1)))
                .scope(BotCommandScopeChat::new(ChatId::Id(1))),
        );
        assert_eq!(group.commands().len(), 1);
        let start = group.get("start").unwrap();
        assert_eq!((start.name(), start.description()), ("start", "New"));
        assert_eq!(start.names(), ["start", "b"]);
        assert_eq!(group.menus().len(), 2);
        let once = MenuCommand::new("x", "X").scope(BotCommandScopeAllPrivateChats::new());
        assert_eq!(once.clone().scope(BotCommandScopeAllPrivateChats::new()), once);
        assert_eq!(MenuCommand::new("a", "A").localize("de", "a", "A").names(), ["a"]);

        // Two commands translated into one language make one menu for it.
        let both = CommandGroup::new()
            .command(MenuCommand::new("a", "A").localize("de", "a_de", "A"))
            .command(MenuCommand::new("b", "B").localize("de", "b_de", "B"));
        let languages: Vec<_> = both.menus().into_iter().map(|menu| menu.language).collect();
        assert_eq!(languages, [None, Some("de".to_owned())]);
    }

    #[test]
    fn mistyped_commands_find_the_nearest() {
        let group = CommandGroup::new()
            .command(MenuCommand::new("start", "Start").localize("es", "iniciar", "Iniciar"))
            .command(MenuCommand::new("settings", "Settings"));
        assert_eq!(group.suggest("/strat", None), Some("start"));
        assert_eq!(group.suggest("settigns@bot", None), Some("settings"));
        assert_eq!(group.suggest("inciar", Some("es")), Some("iniciar"));
        // A name matched in another language is shown in the user's.
        assert_eq!(group.suggest("inicar", None), Some("start"));
        assert_eq!(group.suggest("strat", Some("es")), Some("iniciar"));
        assert_eq!(group.suggest("weather", None), None);
        // Equally alike: the first one added.
        let twins = CommandGroup::new()
            .command(MenuCommand::new("abcd1", "1"))
            .command(MenuCommand::new("abcd2", "2"));
        assert_eq!(twins.suggest("abcd", None), Some("abcd1"));
    }
}
