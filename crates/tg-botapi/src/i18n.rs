//! Messages in the user's language, as grammY's i18n plugin gives them:
//! each language a set of messages by key, read from text in Fluent's
//! simple form (`key = text with { $placeholders }`), and the one
//! a user sees picked by the language their app is in, falling back to a
//! default.
//!
//! ```
//! use tg_botapi::i18n::I18n;
//!
//! let i18n = I18n::new("en")
//!     .add_source("en", "greeting = Hello, { $name }!\nitems = { $count ->\n    [one] one item\n   *[other] { $count } items\n}")
//!     .unwrap()
//!     .add_source("de", "greeting = Hallo, { $name }!")
//!     .unwrap();
//! assert_eq!(i18n.t("de-AT", "greeting", &[("name", "Ada")]), "Hallo, Ada!");
//! // Not in German: in the default language.
//! assert_eq!(i18n.t("de", "items", &[("count", "1")]), "one item");
//! assert_eq!(i18n.t("fr", "items", &[("count", "3")]), "3 items");
//! ```
//!
//! A variant is picked by a number's plural category (`zero`, `one`,
//! `two`, `few`, `many`, `other`), for the languages whose rules are here,
//! or by the value itself (`[admin]`); `*` marks the variant to use when
//! no other fits.

use std::collections::HashMap;
use std::fmt;

use crate::types::{Update, User};

/// A source that isn't in the form this reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseError {
    pub line: usize,
    pub reason: &'static str,
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "line {}: {}", self.line, self.reason)
    }
}

impl std::error::Error for ParseError {}

/// A piece of a message.
#[derive(Debug, Clone, PartialEq)]
enum Part {
    Text(String),
    Placeholder(String),
    Select {
        on: String,
        variants: Vec<(String, Vec<Part>)>,
        default: usize,
    },
}

/// The messages of every language. Cloning copies them.
#[derive(Debug, Clone)]
pub struct I18n {
    default: String,
    languages: HashMap<String, HashMap<String, Vec<Part>>>,
}

impl I18n {
    /// With `default` as the language that messages come in when the
    /// user's has none, or none for the key.
    pub fn new(default: impl Into<String>) -> Self {
        Self {
            default: normalize(&default.into()),
            languages: HashMap::new(),
        }
    }

    /// Adds a language's messages, from text like a Fluent file's: one
    /// `key = text` a line, a text going on over lines that start with
    /// spaces, `#` starting a comment.
    pub fn add_source(mut self, language: &str, source: &str) -> Result<Self, ParseError> {
        let messages = parse(source)?;
        self.languages.entry(normalize(language)).or_default().extend(messages);
        Ok(self)
    }

    /// Adds each `*.ftl` file in a directory, named for its language
    /// (`en.ftl`, `pt-BR.ftl`).
    pub fn add_directory(mut self, directory: impl AsRef<std::path::Path>) -> std::io::Result<Self> {
        for entry in std::fs::read_dir(directory)? {
            let path = entry?.path();
            if path.extension().and_then(|e| e.to_str()) != Some("ftl") {
                continue;
            }
            let Some(language) = path.file_stem().and_then(|s| s.to_str()).map(str::to_owned) else {
                continue;
            };
            let source = std::fs::read_to_string(&path)?;
            self = self.add_source(&language, &source).map_err(|error| {
                std::io::Error::new(std::io::ErrorKind::InvalidData, format!("{}: {error}", path.display()))
            })?;
        }
        Ok(self)
    }

    /// The languages that have messages.
    pub fn languages(&self) -> Vec<&str> {
        let mut languages: Vec<&str> = self.languages.keys().map(String::as_str).collect();
        languages.sort_unstable();
        languages
    }

    /// The language that has messages and comes nearest to `wanted`
    /// (`pt-br`, then `pt`), or the default.
    pub fn negotiate(&self, wanted: &str) -> &str {
        let wanted = normalize(wanted);
        let mut candidate = wanted.as_str();
        loop {
            if let Some((language, _)) = self.languages.get_key_value(candidate) {
                return language;
            }
            match candidate.rfind('-') {
                Some(cut) => candidate = &candidate[..cut],
                None => return &self.default,
            }
        }
    }

    /// The message `key` in `language` (or the nearest to it), with its
    /// placeholders filled in from `args`. A key that no language has
    /// comes back as itself.
    pub fn t(&self, language: &str, key: &str, args: &[(&str, &str)]) -> String {
        let language = self.negotiate(language);
        let message = self
            .languages
            .get(language)
            .and_then(|messages| messages.get(key))
            .map(|message| (language, message))
            .or_else(|| {
                let default = self.languages.get(&self.default)?.get(key)?;
                Some((self.default.as_str(), default))
            });
        match message {
            Some((language, parts)) => {
                let mut out = String::new();
                render(parts, args, language, &mut out);
                out
            }
            None => key.to_owned(),
        }
    }

    /// Messages for a user, in the language that their app is in.
    pub fn for_user(&self, user: Option<&User>) -> Translator<'_> {
        let wanted = user.and_then(|user| user.language_code.as_deref()).unwrap_or("");
        Translator {
            i18n: self,
            language: self.negotiate(wanted).to_owned(),
        }
    }

    /// Messages for whoever sent an update.
    pub fn for_update(&self, update: &Update) -> Translator<'_> {
        self.for_user(update.from())
    }
}

/// [`I18n`]'s messages in one language.
#[derive(Debug, Clone)]
pub struct Translator<'a> {
    i18n: &'a I18n,
    language: String,
}

impl Translator<'_> {
    pub fn language(&self) -> &str {
        &self.language
    }

    pub fn t(&self, key: &str, args: &[(&str, &str)]) -> String {
        self.i18n.t(&self.language, key, args)
    }
}

/// `pt_BR` and `PT-br` as `pt-br`.
fn normalize(language: &str) -> String {
    language.trim().replace('_', "-").to_ascii_lowercase()
}

fn parse(source: &str) -> Result<HashMap<String, Vec<Part>>, ParseError> {
    let mut messages = HashMap::new();
    // Each message's lines, continuation lines joined to their first.
    let mut entries: Vec<(usize, String, String)> = Vec::new();
    for (n, line) in source.lines().enumerate() {
        let number = n + 1;
        // A choice's closing brace may start its line, as in Fluent.
        let starts_indented = line.starts_with(' ') || line.starts_with('\t') || line.starts_with('}');
        let trimmed = line.trim();
        if trimmed.is_empty() || (!starts_indented && trimmed.starts_with('#')) {
            continue;
        }
        if starts_indented {
            let Some((_, _, text)) = entries.last_mut() else {
                return Err(ParseError {
                    line: number,
                    reason: "an indented line with no message before it",
                });
            };
            text.push('\n');
            text.push_str(trimmed);
            continue;
        }
        let Some((key, text)) = line.split_once('=') else {
            return Err(ParseError {
                line: number,
                reason: "a line without `=`",
            });
        };
        let key = key.trim();
        if key.is_empty() || !key.chars().all(|c| c.is_alphanumeric() || c == '-' || c == '_') {
            return Err(ParseError {
                line: number,
                reason: "a key with characters other than letters, digits, `-` and `_`",
            });
        }
        entries.push((number, key.to_owned(), text.trim().to_owned()));
    }
    for (line, key, text) in entries {
        let mut chars = text.chars().peekable();
        let parts = parse_parts(&mut chars, false).map_err(|reason| ParseError { line, reason })?;
        messages.insert(key, parts);
    }
    Ok(messages)
}

type Chars<'a> = std::iter::Peekable<std::str::Chars<'a>>;

/// Text and placeholders, up to the end or, in a variant, up to the line
/// that starts the next one.
fn parse_parts(chars: &mut Chars<'_>, in_variant: bool) -> Result<Vec<Part>, &'static str> {
    let mut parts = Vec::new();
    let mut text = String::new();
    while let Some(&c) = chars.peek() {
        match c {
            '{' => {
                chars.next();
                if !text.is_empty() {
                    parts.push(Part::Text(std::mem::take(&mut text)));
                }
                parts.push(parse_placeable(chars)?);
            }
            '}' if in_variant => break,
            '\n' if in_variant => {
                // The next variant, or the select's end, starts a line.
                let mut ahead = chars.clone();
                ahead.next();
                while ahead.peek() == Some(&' ') {
                    ahead.next();
                }
                if matches!(ahead.peek(), Some('[' | '*' | '}')) {
                    break;
                }
                chars.next();
                text.push('\n');
            }
            _ => {
                chars.next();
                text.push(c);
            }
        }
    }
    if !text.is_empty() {
        parts.push(Part::Text(text));
    }
    Ok(parts)
}

fn skip_blanks(chars: &mut Chars<'_>) {
    while chars.peek().is_some_and(|c| c.is_whitespace()) {
        chars.next();
    }
}

fn parse_name(chars: &mut Chars<'_>) -> String {
    let mut name = String::new();
    while let Some(&c) = chars.peek() {
        if c.is_alphanumeric() || c == '-' || c == '_' {
            name.push(c);
            chars.next();
        } else {
            break;
        }
    }
    name
}

/// After `{`: `$name }` or `$name -> variants }`, or a literal `"text" }`.
fn parse_placeable(chars: &mut Chars<'_>) -> Result<Part, &'static str> {
    skip_blanks(chars);
    match chars.next() {
        Some('$') => {}
        Some('"') => {
            let mut literal = String::new();
            loop {
                match chars.next() {
                    Some('"') => break,
                    Some(c) => literal.push(c),
                    None => return Err("a quoted text that doesn't end"),
                }
            }
            skip_blanks(chars);
            return match chars.next() {
                Some('}') => Ok(Part::Text(literal)),
                _ => Err("a `{` without its `}`"),
            };
        }
        _ => return Err("a `{` without `$` and a name after it"),
    }
    let name = parse_name(chars);
    if name.is_empty() {
        return Err("a `$` without a name");
    }
    skip_blanks(chars);
    match chars.next() {
        Some('}') => Ok(Part::Placeholder(name)),
        Some('-') if chars.next() == Some('>') => {
            let mut variants = Vec::new();
            let mut default = None;
            loop {
                skip_blanks(chars);
                match chars.next() {
                    Some('}') => break,
                    Some('*') if default.is_none() => {
                        default = Some(variants.len());
                        if chars.next() != Some('[') {
                            return Err("a `*` without `[` after it");
                        }
                    }
                    Some('[') => {}
                    _ => return Err("a variant that doesn't start with `[`"),
                }
                skip_blanks(chars);
                let key = parse_name(chars);
                skip_blanks(chars);
                if key.is_empty() || chars.next() != Some(']') {
                    return Err("a variant's name without its `]`");
                }
                while chars.peek() == Some(&' ') {
                    chars.next();
                }
                let parts = parse_parts(chars, true)?;
                variants.push((key, parts));
            }
            match default {
                Some(default) => Ok(Part::Select {
                    on: name,
                    variants,
                    default,
                }),
                _ => Err("a choice without a `*` default variant"),
            }
        }
        _ => Err("a `{` without its `}`"),
    }
}

fn render(parts: &[Part], args: &[(&str, &str)], language: &str, out: &mut String) {
    let value = |name: &str| args.iter().find(|(key, _)| *key == name).map(|(_, value)| *value);
    for part in parts {
        match part {
            Part::Text(text) => out.push_str(text),
            Part::Placeholder(name) => match value(name) {
                Some(value) => out.push_str(value),
                None => {
                    out.push_str("{$");
                    out.push_str(name);
                    out.push('}');
                }
            },
            Part::Select { on, variants, default } => {
                let value = value(on).unwrap_or("");
                let category = value.parse::<f64>().ok().map(|n| plural_category(language, n));
                let chosen = variants
                    .iter()
                    .find(|(key, _)| key == value)
                    .or_else(|| variants.iter().find(|(key, _)| Some(key.as_str()) == category))
                    .unwrap_or(&variants[*default]);
                render(&chosen.1, args, language, out);
            }
        }
    }
}

/// The plural category of a number in a language, by the CLDR's rules
/// for whole numbers; `other` for languages not here and for fractions.
pub fn plural_category(language: &str, n: f64) -> &'static str {
    if n.fract() != 0.0 || n < 0.0 {
        return "other";
    }
    let n = n as u64;
    let base = language.split('-').next().unwrap_or(language);
    let (ten, hundred) = (n % 10, n % 100);
    match base {
        "ja" | "zh" | "ko" | "vi" | "th" | "id" | "ms" | "tr" | "fa" => "other",
        "fr" | "pt" => {
            if n <= 1 {
                "one"
            } else {
                "other"
            }
        }
        "ru" | "uk" | "be" | "sr" | "hr" | "bs" => {
            if ten == 1 && hundred != 11 {
                "one"
            } else if (2..=4).contains(&ten) && !(12..=14).contains(&hundred) {
                "few"
            } else {
                "many"
            }
        }
        "pl" => {
            if n == 1 {
                "one"
            } else if (2..=4).contains(&ten) && !(12..=14).contains(&hundred) {
                "few"
            } else {
                "many"
            }
        }
        "cs" | "sk" => match n {
            1 => "one",
            2..=4 => "few",
            _ => "other",
        },
        "ar" => match n {
            0 => "zero",
            1 => "one",
            2 => "two",
            _ if (3..=10).contains(&hundred) => "few",
            _ if (11..=99).contains(&hundred) => "many",
            _ => "other",
        },
        "he" => match n {
            1 => "one",
            2 => "two",
            _ => "other",
        },
        _ => {
            if n == 1 {
                "one"
            } else {
                "other"
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn i18n() -> I18n {
        I18n::new("en")
            .add_source(
                "en",
                "# A comment\n\
                 hello = Hello, { $name }!\n\
                 \n\
                 apples = { $count ->\n    [0] no apples\n    [one] one apple\n   *[other] { $count } apples\n}\n\
                 role = { $role ->\n   *[member] Member\n    [admin] Admin of { $chat }\n}\n\
                 lines = First line\n    second line\n\
                 braces = Use {\"{\"} and {\"}\"}\n",
            )
            .unwrap()
            .add_source(
                "ru",
                "apples = { $count ->\n    [one] { $count } яблоко\n    [few] { $count } яблока\n   *[many] { $count } яблок\n}",
            )
            .unwrap()
            .add_source("pt_BR", "hello = Olá, { $name }!")
            .unwrap()
    }

    #[test]
    fn messages_are_filled_in() {
        let i18n = i18n();
        assert_eq!(i18n.t("en", "hello", &[("name", "Ada")]), "Hello, Ada!");
        assert_eq!(i18n.t("en", "hello", &[]), "Hello, {$name}!");
        assert_eq!(i18n.t("en", "lines", &[]), "First line\nsecond line");
        assert_eq!(i18n.t("en", "braces", &[]), "Use { and }");
        let more = I18n::new("en")
            .add_source("en", "snake_key = Tags:\n    #rust\n\tand tabs")
            .unwrap();
        assert_eq!(more.t("en", "snake_key", &[]), "Tags:\n#rust\nand tabs");
        assert_eq!(i18n.t("en", "nothing", &[]), "nothing");
        assert_eq!(i18n.languages(), ["en", "pt-br", "ru"]);
    }

    #[test]
    fn variants_by_value_and_by_plural() {
        let i18n = i18n();
        assert_eq!(i18n.t("en", "apples", &[("count", "0")]), "no apples");
        assert_eq!(i18n.t("en", "apples", &[("count", "1")]), "one apple");
        assert_eq!(i18n.t("en", "apples", &[("count", "5")]), "5 apples");
        assert_eq!(i18n.t("en", "apples", &[("count", "lots")]), "lots apples");
        assert_eq!(i18n.t("en", "apples", &[]), "{$count} apples");
        assert_eq!(i18n.t("ru", "apples", &[("count", "21")]), "21 яблоко");
        assert_eq!(i18n.t("ru", "apples", &[("count", "3")]), "3 яблока");
        assert_eq!(i18n.t("ru", "apples", &[("count", "11")]), "11 яблок");
        assert_eq!(
            i18n.t("en", "role", &[("role", "admin"), ("chat", "Club")]),
            "Admin of Club"
        );
        assert_eq!(i18n.t("en", "role", &[("role", "owner")]), "Member");
    }

    #[test]
    fn the_nearest_language_or_the_default() {
        let i18n = i18n();
        assert_eq!(i18n.negotiate("pt-BR"), "pt-br");
        assert_eq!(i18n.negotiate("ru-RU"), "ru");
        assert_eq!(i18n.negotiate("pt"), "en");
        assert_eq!(i18n.negotiate(""), "en");
        assert_eq!(i18n.t("PT_br", "hello", &[("name", "Ada")]), "Olá, Ada!");
        // Not in Russian: in English.
        assert_eq!(i18n.t("ru", "hello", &[("name", "Ada")]), "Hello, Ada!");
        // Russian rules for the Russian message, English for the English one.
        assert_eq!(i18n.t("ru", "apples", &[("count", "2")]), "2 яблока");
        assert_eq!(i18n.t("pt-br", "apples", &[("count", "1")]), "one apple");

        let user: User = serde_json::from_value(
            serde_json::json!({"id": 1, "is_bot": false, "first_name": "A", "language_code": "ru"}),
        )
        .unwrap();
        let ru = i18n.for_user(Some(&user));
        assert_eq!(ru.language(), "ru");
        assert_eq!(ru.t("apples", &[("count", "5")]), "5 яблок");
        assert_eq!(i18n.for_user(None).language(), "en");
    }

    #[test]
    fn plural_rules() {
        let cases = [
            ("en", 1.0, "one"),
            ("en", 0.0, "other"),
            ("en", 1.5, "other"),
            ("fr", 0.0, "one"),
            ("fr", 2.0, "other"),
            ("pt-br", 1.0, "one"),
            ("ru", 1.0, "one"),
            ("ru", 11.0, "many"),
            ("ru", 22.0, "few"),
            ("ru", 12.0, "many"),
            ("ru", 25.0, "many"),
            ("pl", 1.0, "one"),
            ("pl", 21.0, "many"),
            ("pl", 24.0, "few"),
            ("cs", 3.0, "few"),
            ("cs", 5.0, "other"),
            ("ar", 0.0, "zero"),
            ("ar", 2.0, "two"),
            ("ar", 103.0, "few"),
            ("ar", 111.0, "many"),
            ("ar", 100.0, "other"),
            ("he", 2.0, "two"),
            ("ja", 1.0, "other"),
            ("en", -1.0, "other"),
            ("fr", -1.0, "other"),
        ];
        for (language, n, category) in cases {
            assert_eq!(plural_category(language, n), category, "{language} {n}");
        }
    }

    #[test]
    fn bad_sources_say_where() {
        let error = |source: &str| I18n::new("en").add_source("en", source).unwrap_err();
        assert_eq!(error("ok = fine\nno equals").line, 2);
        assert_eq!(error("  indented = first").line, 1);
        assert_eq!(error("bad key = x").line, 1);
        assert_eq!(error("x = { name }").reason, "a `{` without `$` and a name after it");
        assert_eq!(error("x = { $ }").reason, "a `$` without a name");
        assert_eq!(error("x = { $name").reason, "a `{` without its `}`");
        assert_eq!(
            error("x = { $n ->\n [one] a\n}").reason,
            "a choice without a `*` default variant"
        );
        assert_eq!(
            error("x = { $n ->\n one\n}").reason,
            "a variant that doesn't start with `[`"
        );
        assert_eq!(error("x = { $n ->\n *one] a\n}").reason, "a `*` without `[` after it");
        assert_eq!(
            error("x = { $n ->\n *[one a\n}").reason,
            "a variant's name without its `]`"
        );
        assert_eq!(error("x = {\"open }").reason, "a quoted text that doesn't end");
        assert_eq!(
            error("x = { $n ->\n *[a] a\n *[b] b\n}").reason,
            "a variant that doesn't start with `[`"
        );
        assert_eq!(error("ok = a\n\n# c\nx = { $a").line, 4);
    }

    #[test]
    fn files_in_a_directory() {
        let dir = std::env::temp_dir().join(format!("tg-botapi-i18n-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("en.ftl"), "hi = Hi").unwrap();
        std::fs::write(dir.join("pt-BR.ftl"), "hi = Oi").unwrap();
        std::fs::write(dir.join("notes.txt"), "not = read").unwrap();
        let i18n = I18n::new("en").add_directory(&dir).unwrap();
        assert_eq!(i18n.languages(), ["en", "pt-br"]);
        assert_eq!(i18n.t("pt-br", "hi", &[]), "Oi");
        std::fs::write(dir.join("de.ftl"), "kaputt").unwrap();
        let error = I18n::new("en").add_directory(&dir).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
        assert!(error.to_string().contains("de.ftl: line 1"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
