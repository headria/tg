//! Formatted text: a message's text and its entities, from HTML or
//! Markdown and back.
//!
//! Telegram sends plain text with a list of entities, each a kind of
//! formatting over a range. The ranges count UTF-16 code units, so an emoji
//! outside the Basic Multilingual Plane is two units long.
//!
//! The HTML is the Bot API's: `<b>`, `<strong>`, `<i>`, `<em>`, `<u>`,
//! `<ins>`, `<s>`, `<strike>`, `<del>`, `<tg-spoiler>`,
//! `<span class="tg-spoiler">`, `<code>`, `<pre>`,
//! `<pre><code class="language-rust">`, `<a href="...">`, `<blockquote>`,
//! `<blockquote expandable>` and `<tg-emoji emoji-id="...">`. `<br>` is a
//! line break. Other tags are dropped and their text kept.
//!
//! The Markdown marks each kind with a doubled character:
//!
//! | Markdown                      | Formatting      |
//! |-------------------------------|-----------------|
//! | `**bold**`                    | bold            |
//! | `__italic__`                  | italic          |
//! | `--underline--`               | underline       |
//! | `~~strike~~`                  | strikethrough   |
//! | `\|\|spoiler\|\|`             | spoiler         |
//! | `` `code` ``                  | code            |
//! | ```` ```rust\nfn main() {}\n``` ```` | a block of code |
//! | `[text](https://...)`         | a link          |
//! | `![👍](tg://emoji?id=...)`    | a custom emoji  |
//! | `> ` at the start of lines    | a quote         |
//!
//! A mark that is never closed is kept as text, and `\` before a mark keeps
//! it as text too. Nothing is read inside code.
//!
//! In both, a link to `tg://user?id=123` mentions that user by name.

/// How to read a message's text for its formatting, for
/// [`Config::parse_mode`](crate::Config::parse_mode).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParseMode {
    Html,
    Markdown,
}

impl ParseMode {
    /// The text and its entities.
    pub fn parse(self, text: &str) -> (String, Vec<tg_tl::enums::MessageEntity>) {
        match self {
            ParseMode::Html => parse_html(text),
            ParseMode::Markdown => parse_markdown(text),
        }
    }
}

use tg_tl::{enums, types};

/// A string's length as Telegram counts it: in UTF-16 code units.
pub fn utf16_len(text: &str) -> i32 {
    text.encode_utf16().count() as i32
}

/// The kinds of formatting that HTML and Markdown can write.
#[derive(Debug, Clone, PartialEq)]
enum Kind {
    Bold,
    Italic,
    Underline,
    Strike,
    Spoiler,
    Code,
    Pre(String),
    TextUrl(String),
    MentionName(i64),
    CustomEmoji(i64),
    Blockquote { collapsed: bool },
}

impl Kind {
    fn entity(self, offset: i32, length: i32) -> enums::MessageEntity {
        match self {
            Self::Bold => types::MessageEntityBold { offset, length }.into(),
            Self::Italic => types::MessageEntityItalic { offset, length }.into(),
            Self::Underline => types::MessageEntityUnderline { offset, length }.into(),
            Self::Strike => types::MessageEntityStrike { offset, length }.into(),
            Self::Spoiler => types::MessageEntitySpoiler { offset, length }.into(),
            Self::Code => types::MessageEntityCode { offset, length }.into(),
            Self::Pre(language) => types::MessageEntityPre {
                offset,
                length,
                language,
            }
            .into(),
            Self::TextUrl(url) => types::MessageEntityTextUrl { offset, length, url }.into(),
            Self::MentionName(user_id) => types::MessageEntityMentionName {
                offset,
                length,
                user_id,
            }
            .into(),
            Self::CustomEmoji(document_id) => types::MessageEntityCustomEmoji {
                offset,
                length,
                document_id,
            }
            .into(),
            Self::Blockquote { collapsed } => types::MessageEntityBlockquote {
                collapsed,
                offset,
                length,
            }
            .into(),
        }
    }

    /// The kind of an entity, and its range, for those that HTML and
    /// Markdown write. The rest (mentions, hashtags, plain links and so
    /// on) the server finds in the text by itself.
    fn of(entity: &enums::MessageEntity) -> Option<(Self, i32, i32)> {
        use enums::MessageEntity as E;
        Some(match entity {
            E::Bold(e) => (Self::Bold, e.offset, e.length),
            E::Italic(e) => (Self::Italic, e.offset, e.length),
            E::Underline(e) => (Self::Underline, e.offset, e.length),
            E::Strike(e) => (Self::Strike, e.offset, e.length),
            E::Spoiler(e) => (Self::Spoiler, e.offset, e.length),
            E::Code(e) => (Self::Code, e.offset, e.length),
            E::Pre(e) => (Self::Pre(e.language.clone()), e.offset, e.length),
            E::TextUrl(e) => (Self::TextUrl(e.url.clone()), e.offset, e.length),
            E::MentionName(e) => (Self::MentionName(e.user_id), e.offset, e.length),
            E::InputMessageEntityMentionName(e) => match &e.user_id {
                enums::InputUser::InputUser(user) => (Self::MentionName(user.user_id), e.offset, e.length),
                _ => return None,
            },
            E::CustomEmoji(e) => (Self::CustomEmoji(e.document_id), e.offset, e.length),
            E::Blockquote(e) => (Self::Blockquote { collapsed: e.collapsed }, e.offset, e.length),
            _ => return None,
        })
    }
}

/// What a link's address stands for.
fn link_kind(url: &str) -> Kind {
    let id = |prefix: &str| url.strip_prefix(prefix).and_then(|id| id.parse().ok());
    if let Some(id) = id("tg://user?id=") {
        Kind::MentionName(id)
    } else if let Some(id) = id("tg://emoji?id=") {
        Kind::CustomEmoji(id)
    } else {
        Kind::TextUrl(url.to_owned())
    }
}

/// The text so far, its length in UTF-16, and the entities over it.
#[derive(Default)]
struct Builder {
    text: String,
    len: i32,
    /// Each entity with its offset and length.
    entities: Vec<(i32, i32, enums::MessageEntity)>,
}

impl Builder {
    fn push(&mut self, c: char) {
        self.text.push(c);
        self.len += c.len_utf16() as i32;
    }

    fn push_str(&mut self, s: &str) {
        self.text.push_str(s);
        self.len += utf16_len(s);
    }

    /// Ends an entity that started at `start`. An empty one is dropped.
    fn end(&mut self, kind: Kind, start: i32) {
        if self.len > start {
            let length = self.len - start;
            self.entities.push((start, length, kind.entity(start, length)));
        }
    }

    /// The entities in order of where they start, outer ones first.
    fn finish(mut self) -> (String, Vec<enums::MessageEntity>) {
        self.entities.sort_by_key(|(offset, length, _)| (*offset, -*length));
        (
            self.text,
            self.entities.into_iter().map(|(_, _, entity)| entity).collect(),
        )
    }
}

// HTML.

/// Text and entities from HTML.
pub fn parse_html(html: &str) -> (String, Vec<enums::MessageEntity>) {
    struct Open {
        name: String,
        kind: Option<Kind>,
        start: i32,
    }

    let mut out = Builder::default();
    let mut open: Vec<Open> = Vec::new();
    let mut rest = html;
    while let Some(c) = rest.chars().next() {
        match c {
            '<' => {
                let Some((tag, used)) = Tag::parse(rest) else {
                    out.push('<');
                    rest = &rest[1..];
                    continue;
                };
                rest = &rest[used..];
                if tag.closing {
                    // Closing an outer tag closes those inside it as well.
                    if let Some(at) = open.iter().rposition(|o| o.name == tag.name) {
                        while open.len() > at {
                            let o = open.pop().expect("at least one");
                            if let Some(kind) = o.kind {
                                out.end(kind, o.start);
                            }
                        }
                    }
                    continue;
                }
                if tag.name == "br" {
                    out.push('\n');
                    continue;
                }
                if tag.self_closing {
                    continue;
                }
                let kind = match tag.name.as_str() {
                    "b" | "strong" => Some(Kind::Bold),
                    "i" | "em" => Some(Kind::Italic),
                    "u" | "ins" => Some(Kind::Underline),
                    "s" | "strike" | "del" => Some(Kind::Strike),
                    "tg-spoiler" => Some(Kind::Spoiler),
                    "span" if tag.attr("class") == Some("tg-spoiler") => Some(Kind::Spoiler),
                    "code" => match open.last_mut() {
                        // `<pre><code class="language-x">` is one block, in that language.
                        Some(Open {
                            kind: Some(Kind::Pre(language)),
                            ..
                        }) => {
                            if let Some(class) = tag.attr("class").and_then(|c| c.strip_prefix("language-")) {
                                *language = class.to_owned();
                            }
                            None
                        }
                        _ => Some(Kind::Code),
                    },
                    "pre" => Some(Kind::Pre(String::new())),
                    "a" => tag.attr("href").map(link_kind),
                    "blockquote" => Some(Kind::Blockquote {
                        collapsed: tag.attr("expandable").is_some(),
                    }),
                    "tg-emoji" => tag
                        .attr("emoji-id")
                        .and_then(|id| id.parse().ok())
                        .map(Kind::CustomEmoji),
                    _ => None,
                };
                open.push(Open {
                    name: tag.name,
                    kind,
                    start: out.len,
                });
            }
            '&' => {
                let (decoded, used) = decode_entity(rest);
                out.push(decoded);
                rest = &rest[used..];
            }
            _ => {
                let end = rest.find(['<', '&']).unwrap_or(rest.len());
                out.push_str(&rest[..end]);
                rest = &rest[end..];
            }
        }
    }
    // Tags left open end with the text.
    while let Some(o) = open.pop() {
        if let Some(kind) = o.kind {
            out.end(kind, o.start);
        }
    }
    out.finish()
}

struct Tag {
    closing: bool,
    self_closing: bool,
    /// In lower case.
    name: String,
    attrs: Vec<(String, String)>,
}

impl Tag {
    /// A tag at the start of `s`, and how many bytes it takes.
    fn parse(s: &str) -> Option<(Self, usize)> {
        let bytes = s.as_bytes();
        let mut i = 1;
        let closing = bytes.get(i) == Some(&b'/');
        if closing {
            i += 1;
        }
        let name_start = i;
        while bytes.get(i).is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'-') {
            i += 1;
        }
        if i == name_start {
            return None;
        }
        let name = s[name_start..i].to_ascii_lowercase();
        let mut attrs = Vec::new();
        let mut self_closing = false;
        loop {
            while bytes.get(i).is_some_and(u8::is_ascii_whitespace) {
                i += 1;
            }
            match *bytes.get(i)? {
                b'>' => {
                    return Some((
                        Self {
                            closing,
                            self_closing,
                            name,
                            attrs,
                        },
                        i + 1,
                    ))
                }
                b'/' => {
                    self_closing = true;
                    i += 1;
                }
                _ => {
                    let attr_start = i;
                    while bytes
                        .get(i)
                        .is_some_and(|b| !b.is_ascii_whitespace() && !matches!(b, b'=' | b'>' | b'/'))
                    {
                        i += 1;
                    }
                    let attr = s[attr_start..i].to_ascii_lowercase();
                    let mut value = String::new();
                    if bytes.get(i) == Some(&b'=') {
                        i += 1;
                        let raw = match *bytes.get(i)? {
                            quote @ (b'"' | b'\'') => {
                                let end = i + 1 + s[i + 1..].find(quote as char)?;
                                let raw = &s[i + 1..end];
                                i = end + 1;
                                raw
                            }
                            _ => {
                                let start = i;
                                while bytes.get(i).is_some_and(|b| !b.is_ascii_whitespace() && *b != b'>') {
                                    i += 1;
                                }
                                &s[start..i]
                            }
                        };
                        value = decode_entities(raw);
                    }
                    self_closing = false;
                    attrs.push((attr, value));
                }
            }
        }
    }

    fn attr(&self, name: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(attr, _)| attr == name)
            .map(|(_, value)| value.as_str())
    }
}

/// The character that an HTML entity at the start of `s` stands for, and
/// how many bytes it takes. One that isn't known is a plain `&`.
fn decode_entity(s: &str) -> (char, usize) {
    let named = [
        ("&lt;", '<'),
        ("&gt;", '>'),
        ("&amp;", '&'),
        ("&quot;", '"'),
        ("&apos;", '\''),
        ("&nbsp;", '\u{a0}'),
    ];
    for (name, c) in named {
        if s.starts_with(name) {
            return (c, name.len());
        }
    }
    if let Some(number) = s.strip_prefix("&#") {
        if let Some(end) = number.find(';').filter(|end| *end <= 8) {
            let digits = &number[..end];
            let value = match digits.strip_prefix(['x', 'X']) {
                Some(hex) => u32::from_str_radix(hex, 16).ok(),
                None => digits.parse().ok(),
            };
            if let Some(c) = value.and_then(char::from_u32) {
                return (c, 2 + end + 1);
            }
        }
    }
    ('&', 1)
}

fn decode_entities(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        let (c, used) = decode_entity(&rest[at..]);
        out.push(c);
        rest = &rest[at + used..];
    }
    out.push_str(rest);
    out
}

fn escape_html(s: &str, out: &mut String) {
    for c in s.chars() {
        match c {
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '&' => out.push_str("&amp;"),
            '"' => out.push_str("&quot;"),
            c => out.push(c),
        }
    }
}

/// HTML for text and its entities, which [`parse_html`] reads back the same.
pub fn to_html(text: &str, entities: &[enums::MessageEntity]) -> String {
    unparse(text, entities, Style::Html)
}

// Markdown.

/// The doubled marks, and what they stand for.
const MARKS: [(char, Kind); 5] = [
    ('*', Kind::Bold),
    ('_', Kind::Italic),
    ('-', Kind::Underline),
    ('~', Kind::Strike),
    ('|', Kind::Spoiler),
];

#[derive(Debug)]
enum Token {
    Text(String),
    /// A doubled mark, by its character.
    Mark(char),
    Code(String),
    Pre {
        language: String,
        code: String,
    },
    /// `[`, or `![` for a custom emoji.
    LinkStart(&'static str),
    /// `](url)`.
    LinkEnd(String),
    QuoteStart,
    QuoteEnd,
}

/// Text and entities from Markdown, as described in the [module](self) docs.
pub fn parse_markdown(markdown: &str) -> (String, Vec<enums::MessageEntity>) {
    let tokens = tokenize(markdown);

    // Each mark and link start, and the token that closes it. The rest are text.
    let mut partner = vec![None; tokens.len()];
    let mut open_marks: [Option<usize>; MARKS.len()] = [None; MARKS.len()];
    let mut open_links = Vec::new();
    for (i, token) in tokens.iter().enumerate() {
        match token {
            Token::Mark(c) => {
                let slot = MARKS.iter().position(|(mark, _)| mark == c).expect("a known mark");
                match open_marks[slot].take() {
                    Some(start) => {
                        partner[start] = Some(i);
                        partner[i] = Some(start);
                    }
                    None => open_marks[slot] = Some(i),
                }
            }
            Token::LinkStart(_) => open_links.push(i),
            Token::LinkEnd(_) => {
                if let Some(start) = open_links.pop() {
                    partner[start] = Some(i);
                    partner[i] = Some(start);
                }
            }
            _ => {}
        }
    }

    let mut out = Builder::default();
    let mut starts = vec![0; tokens.len()];
    let mut quote_start = 0;
    for (i, token) in tokens.into_iter().enumerate() {
        match (token, partner[i]) {
            (Token::Text(text), _) => out.push_str(&text),
            (Token::Mark(_) | Token::LinkStart(_), Some(end)) if end > i => starts[i] = out.len,
            (Token::Mark(c), Some(start)) => {
                let kind = MARKS
                    .iter()
                    .find(|(mark, _)| *mark == c)
                    .expect("a known mark")
                    .1
                    .clone();
                out.end(kind, starts[start]);
            }
            (Token::Mark(c), None) => {
                out.push(c);
                out.push(c);
            }
            (Token::LinkStart(text), None) => out.push_str(text),
            (Token::LinkEnd(url), Some(start)) => out.end(link_kind(&url), starts[start]),
            (Token::LinkEnd(url), None) => {
                out.push_str("](");
                out.push_str(&url);
                out.push(')');
            }
            (Token::LinkStart(_), Some(_)) => unreachable!("a link's end comes after its start"),
            (Token::Code(code), _) => {
                let start = out.len;
                out.push_str(&code);
                out.end(Kind::Code, start);
            }
            (Token::Pre { language, code }, _) => {
                let start = out.len;
                out.push_str(&code);
                out.end(Kind::Pre(language), start);
            }
            (Token::QuoteStart, _) => quote_start = out.len,
            (Token::QuoteEnd, _) => out.end(Kind::Blockquote { collapsed: false }, quote_start),
        }
    }
    out.finish()
}

fn tokenize(markdown: &str) -> Vec<Token> {
    let chars: Vec<char> = markdown.chars().collect();
    let mut tokens = Vec::new();
    let mut text = String::new();
    let flush = |text: &mut String, tokens: &mut Vec<Token>| {
        if !text.is_empty() {
            tokens.push(Token::Text(std::mem::take(text)));
        }
    };
    let find = |from: usize, what: &[char]| -> Option<usize> {
        (from..=chars.len().saturating_sub(what.len())).find(|at| chars[*at..].starts_with(what))
    };

    let mut i = 0;
    let mut line_start = true;
    let mut in_quote = false;
    while i < chars.len() {
        if std::mem::take(&mut line_start) && chars[i] == '>' {
            if !in_quote {
                flush(&mut text, &mut tokens);
                tokens.push(Token::QuoteStart);
                in_quote = true;
            }
            i += 1;
            if chars.get(i) == Some(&' ') {
                i += 1;
            }
            continue;
        }
        let c = chars[i];
        let next = chars.get(i + 1).copied();
        match c {
            '\\' if next.is_some_and(|next| next.is_ascii_punctuation()) => {
                text.push(next.expect("checked"));
                i += 2;
            }
            '\n' => {
                if in_quote && chars.get(i + 1) != Some(&'>') {
                    flush(&mut text, &mut tokens);
                    tokens.push(Token::QuoteEnd);
                    in_quote = false;
                }
                text.push('\n');
                line_start = true;
                i += 1;
            }
            '`' if chars[i..].starts_with(&['`'; 3]) => match find(i + 3, &['`'; 3]) {
                Some(end) => {
                    flush(&mut text, &mut tokens);
                    let inside: String = chars[i + 3..end].iter().collect();
                    tokens.push(pre_block(&inside));
                    i = end + 3;
                }
                None => {
                    text.push_str("```");
                    i += 3;
                }
            },
            '`' => match find(i + 1, &['`']) {
                Some(end) => {
                    flush(&mut text, &mut tokens);
                    tokens.push(Token::Code(chars[i + 1..end].iter().collect()));
                    i = end + 1;
                }
                None => {
                    text.push('`');
                    i += 1;
                }
            },
            c if next == Some(c) && MARKS.iter().any(|(mark, _)| *mark == c) => {
                flush(&mut text, &mut tokens);
                tokens.push(Token::Mark(c));
                i += 2;
            }
            '!' if next == Some('[') => {
                flush(&mut text, &mut tokens);
                tokens.push(Token::LinkStart("!["));
                i += 2;
            }
            '[' => {
                flush(&mut text, &mut tokens);
                tokens.push(Token::LinkStart("["));
                i += 1;
            }
            ']' if next == Some('(') => match link_address(&chars[i + 2..]) {
                Some((url, used)) => {
                    flush(&mut text, &mut tokens);
                    tokens.push(Token::LinkEnd(url));
                    i += 2 + used;
                }
                None => {
                    text.push(']');
                    i += 1;
                }
            },
            c => {
                text.push(c);
                i += 1;
            }
        }
    }
    flush(&mut text, &mut tokens);
    if in_quote {
        tokens.push(Token::QuoteEnd);
    }
    tokens
}

/// A link's address up to its `)`, where `\` keeps a `)` in it, and how
/// many characters it takes with the `)`.
fn link_address(chars: &[char]) -> Option<(String, usize)> {
    let mut url = String::new();
    let mut i = 0;
    loop {
        match *chars.get(i)? {
            ')' => return Some((url, i + 1)),
            '\\' if chars.get(i + 1).is_some_and(char::is_ascii_punctuation) => {
                url.push(chars[i + 1]);
                i += 2;
            }
            c => {
                url.push(c);
                i += 1;
            }
        }
    }
}

/// What is between ```` ``` ````: a language on the first line, if that
/// line is one word, then the code, without the line breaks around it.
fn pre_block(inside: &str) -> Token {
    match inside.split_once('\n') {
        Some((language, code)) if !language.contains(char::is_whitespace) => Token::Pre {
            language: language.to_owned(),
            code: code.strip_suffix('\n').unwrap_or(code).to_owned(),
        },
        _ => Token::Pre {
            language: String::new(),
            code: inside.to_owned(),
        },
    }
}

/// Markdown for text and its entities, which [`parse_markdown`] reads back
/// the same. Expandable quotes come back as plain quotes.
pub fn to_markdown(text: &str, entities: &[enums::MessageEntity]) -> String {
    unparse(text, entities, Style::Markdown)
}

// Writing.

#[derive(Clone, Copy, PartialEq)]
enum Style {
    Html,
    Markdown,
}

struct Span {
    start: i32,
    end: i32,
    open: String,
    close: String,
    /// Code, whose text is written as it is.
    verbatim: bool,
    quote: bool,
}

fn span(kind: Kind, start: i32, end: i32, style: Style) -> Span {
    let html_attr = |out: &mut String, s: &str| escape_html(s, out);
    let (open, close) = match style {
        Style::Html => {
            let pair = |tag: &str| (format!("<{tag}>"), format!("</{tag}>"));
            match &kind {
                Kind::Bold => pair("b"),
                Kind::Italic => pair("i"),
                Kind::Underline => pair("u"),
                Kind::Strike => pair("s"),
                Kind::Spoiler => pair("tg-spoiler"),
                Kind::Code => pair("code"),
                Kind::Pre(language) if language.is_empty() => pair("pre"),
                Kind::Pre(language) => {
                    let mut open = "<pre><code class=\"language-".to_owned();
                    html_attr(&mut open, language);
                    open.push_str("\">");
                    (open, "</code></pre>".to_owned())
                }
                Kind::TextUrl(url) => {
                    let mut open = "<a href=\"".to_owned();
                    html_attr(&mut open, url);
                    open.push_str("\">");
                    (open, "</a>".to_owned())
                }
                Kind::MentionName(id) => (format!("<a href=\"tg://user?id={id}\">"), "</a>".to_owned()),
                Kind::CustomEmoji(id) => (format!("<tg-emoji emoji-id=\"{id}\">"), "</tg-emoji>".to_owned()),
                Kind::Blockquote { collapsed: false } => pair("blockquote"),
                Kind::Blockquote { collapsed: true } => {
                    ("<blockquote expandable>".to_owned(), "</blockquote>".to_owned())
                }
            }
        }
        Style::Markdown => {
            let both = |mark: &str| (mark.to_owned(), mark.to_owned());
            // A `)` would end the address early.
            let link = |url: &str| format!("]({})", url.replace('\\', "\\\\").replace(')', "\\)"));
            match &kind {
                Kind::Bold => both("**"),
                Kind::Italic => both("__"),
                Kind::Underline => both("--"),
                Kind::Strike => both("~~"),
                Kind::Spoiler => both("||"),
                Kind::Code => both("`"),
                Kind::Pre(language) => (format!("```{language}\n"), "\n```".to_owned()),
                Kind::TextUrl(url) => ("[".to_owned(), link(url)),
                Kind::MentionName(id) => ("[".to_owned(), link(&format!("tg://user?id={id}"))),
                Kind::CustomEmoji(id) => ("![".to_owned(), link(&format!("tg://emoji?id={id}"))),
                Kind::Blockquote { .. } => ("> ".to_owned(), String::new()),
            }
        }
    };
    Span {
        start,
        end,
        open,
        close,
        verbatim: matches!(kind, Kind::Code | Kind::Pre(_)),
        quote: matches!(kind, Kind::Blockquote { .. }),
    }
}

fn unparse(text: &str, entities: &[enums::MessageEntity], style: Style) -> String {
    let mut spans: Vec<Span> = entities
        .iter()
        .filter_map(Kind::of)
        .filter(|(_, _, length)| *length > 0)
        .map(|(kind, offset, length)| span(kind, offset, offset + length, style))
        .collect();
    spans.sort_by_key(|span| (span.start, -span.end));
    let boundaries: std::collections::HashSet<i32> = spans.iter().flat_map(|span| [span.start, span.end]).collect();

    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len() * 2);
    let mut stack: Vec<usize> = Vec::new();
    let mut next = 0;
    let mut pos = 0;
    for (k, &c) in chars.iter().enumerate() {
        close_ended(&spans, &mut stack, pos, &mut out);
        while next < spans.len() && spans[next].start <= pos {
            if spans[next].end > pos {
                out.push_str(&spans[next].open);
                stack.push(next);
            }
            next += 1;
        }
        let verbatim = stack.iter().any(|i| spans[*i].verbatim);
        match style {
            Style::Html => escape_html(c.encode_utf8(&mut [0; 4]), &mut out),
            Style::Markdown if verbatim => out.push(c),
            Style::Markdown => {
                let line_start = k == 0 || chars[k - 1] == '\n';
                let doubled = MARKS.iter().any(|(mark, _)| *mark == c)
                    && (k > 0 && chars[k - 1] == c
                        || chars.get(k + 1) == Some(&c)
                        || boundaries.contains(&pos)
                        || boundaries.contains(&(pos + c.len_utf16() as i32)));
                if matches!(c, '\\' | '`' | '[' | ']') || doubled || c == '>' && line_start {
                    out.push('\\');
                }
                out.push(c);
            }
        }
        pos += c.len_utf16() as i32;
        let quoted = stack.iter().any(|i| spans[*i].quote && spans[*i].end > pos);
        if style == Style::Markdown && c == '\n' && quoted {
            out.push_str("> ");
        }
    }
    while let Some(i) = stack.pop() {
        out.push_str(&spans[i].close);
    }
    out
}

/// Closes the spans that end at `pos`. Those opened inside one of them that
/// go on are closed with it and opened again, so that tags nest.
fn close_ended(spans: &[Span], stack: &mut Vec<usize>, pos: i32, out: &mut String) {
    let Some(first) = stack.iter().position(|i| spans[*i].end <= pos) else {
        return;
    };
    let closed: Vec<usize> = stack.drain(first..).collect();
    for i in closed.iter().rev() {
        out.push_str(&spans[*i].close);
    }
    for i in closed {
        if spans[i].end > pos {
            out.push_str(&spans[i].open);
            stack.push(i);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bold(offset: i32, length: i32) -> enums::MessageEntity {
        types::MessageEntityBold { offset, length }.into()
    }
    fn italic(offset: i32, length: i32) -> enums::MessageEntity {
        types::MessageEntityItalic { offset, length }.into()
    }
    fn pre(offset: i32, length: i32, language: &str) -> enums::MessageEntity {
        types::MessageEntityPre {
            offset,
            length,
            language: language.into(),
        }
        .into()
    }
    fn url(offset: i32, length: i32, url: &str) -> enums::MessageEntity {
        types::MessageEntityTextUrl {
            offset,
            length,
            url: url.into(),
        }
        .into()
    }

    #[test]
    fn html_tags_become_entities() {
        let (text, entities) =
            parse_html("<b>bold <i>both</i></b> and <a href=\"https://x.org/?a=1&amp;b=2\">a link</a>");
        assert_eq!(text, "bold both and a link");
        assert_eq!(
            entities,
            vec![bold(0, 9), italic(5, 4), url(14, 6, "https://x.org/?a=1&b=2")]
        );
    }

    #[test]
    fn offsets_count_utf16() {
        // 😀 is two units, é one.
        let (text, entities) = parse_html("😀é <b>x</b>");
        assert_eq!(text, "😀é x");
        assert_eq!(entities, vec![bold(4, 1)]);
        assert_eq!(utf16_len("😀é"), 3);
        let (_, entities) = parse_markdown("😀 **x**");
        assert_eq!(entities, vec![bold(3, 1)]);
    }

    #[test]
    fn html_is_read_leniently() {
        let (text, entities) = parse_html("a &lt; b &amp; &#x1F600; &unknown; <unknown>c</unknown> <b>open");
        assert_eq!(text, "a < b & 😀 &unknown; c open");
        assert_eq!(entities, vec![bold(23, 4)]);
        // A stray `<` is text, and a closing tag with no opening is dropped.
        assert_eq!(parse_html("1 < 2</b>").0, "1 < 2");
        assert_eq!(parse_html("line<br>next<br/>").0, "line\nnext\n");
        // Closing an outer tag closes the inner.
        assert_eq!(parse_html("<b>x<i>y</b>z").1, vec![bold(0, 2), italic(1, 1)]);
    }

    #[test]
    fn html_code_blocks_quotes_mentions_and_emoji() {
        let (text, entities) = parse_html(
            "<pre><code class=\"language-rust\">fn x() {}</code></pre><pre>plain</pre><code>c</code>\
             <blockquote expandable>q</blockquote><a href=\"tg://user?id=42\">Ada</a>\
             <tg-emoji emoji-id=\"5368324170671202286\">👍</tg-emoji><span class=\"tg-spoiler\">s</span>",
        );
        assert_eq!(text, "fn x() {}plaincqAda👍s");
        assert_eq!(
            entities,
            vec![
                pre(0, 9, "rust"),
                pre(9, 5, ""),
                types::MessageEntityCode { offset: 14, length: 1 }.into(),
                types::MessageEntityBlockquote {
                    collapsed: true,
                    offset: 15,
                    length: 1
                }
                .into(),
                types::MessageEntityMentionName {
                    offset: 16,
                    length: 3,
                    user_id: 42
                }
                .into(),
                types::MessageEntityCustomEmoji {
                    offset: 19,
                    length: 2,
                    document_id: 5368324170671202286
                }
                .into(),
                types::MessageEntitySpoiler { offset: 21, length: 1 }.into(),
            ]
        );
    }

    #[test]
    fn markdown_marks_become_entities() {
        let (text, entities) = parse_markdown(
            "**bold __both__** --u-- ~~s~~ ||sp|| `co**de` [link](https://x.org) ![👍](tg://emoji?id=7)",
        );
        assert_eq!(text, "bold both u s sp co**de link 👍");
        assert_eq!(
            entities,
            vec![
                bold(0, 9),
                italic(5, 4),
                types::MessageEntityUnderline { offset: 10, length: 1 }.into(),
                types::MessageEntityStrike { offset: 12, length: 1 }.into(),
                types::MessageEntitySpoiler { offset: 14, length: 2 }.into(),
                types::MessageEntityCode { offset: 17, length: 6 }.into(),
                url(24, 4, "https://x.org"),
                types::MessageEntityCustomEmoji {
                    offset: 29,
                    length: 2,
                    document_id: 7
                }
                .into(),
            ]
        );
    }

    #[test]
    fn markdown_that_is_not_closed_is_text() {
        assert_eq!(
            parse_markdown("2**3 and [x] y](z and `q"),
            ("2**3 and [x] y](z and `q".into(), vec![])
        );
        assert_eq!(
            parse_markdown(r"\*\*not bold\*\* a\_b \\"),
            ("**not bold** a_b \\".into(), vec![])
        );
        assert_eq!(
            parse_markdown("a single * or _ or - stays"),
            ("a single * or _ or - stays".into(), vec![])
        );
    }

    #[test]
    fn markdown_code_blocks_and_quotes() {
        let (text, entities) = parse_markdown("```rust\nfn x() {}\n```\n> one\n>two\nafter\n```inline```");
        assert_eq!(text, "fn x() {}\none\ntwo\nafter\ninline");
        assert_eq!(
            entities,
            vec![
                pre(0, 9, "rust"),
                types::MessageEntityBlockquote {
                    collapsed: false,
                    offset: 10,
                    length: 7
                }
                .into(),
                pre(24, 6, ""),
            ]
        );
    }

    #[test]
    fn html_is_written_back() {
        let entities = vec![bold(0, 9), italic(5, 4), url(10, 3, "https://x.org/?a=\"1\"&b")];
        assert_eq!(
            to_html("bold both a<b", &entities),
            "<b>bold <i>both</i></b> <a href=\"https://x.org/?a=&quot;1&quot;&amp;b\">a&lt;b</a>"
        );
        // Overlapping entities still nest.
        assert_eq!(to_html("abc", &[bold(0, 2), italic(1, 2)]), "<b>a<i>b</i></b><i>c</i>");
    }

    #[test]
    fn what_is_written_reads_back_the_same() {
        let samples = [
            "<b>bold <i>both</i></b> <u>u</u> <s>s</s> <tg-spoiler>sp</tg-spoiler> <code>a<b</code>",
            "<pre><code class=\"language-rust\">fn main() {\n    x\n}</code></pre>\n<pre>plain\n</pre>",
            "<a href=\"https://x.org/(a)\">x</a> <a href=\"tg://user?id=42\">Ada</a> <tg-emoji emoji-id=\"7\">👍</tg-emoji>",
            "<blockquote>one\ntwo</blockquote>\nafter <b>**__--~~||</b> a*b _x_ -- \\ [x](y) > not a quote",
            "> not a quote\n<blockquote>> in one</blockquote>\n😀 <i>é😀</i>",
            "<b>ab<i>cd</b>ef</i>",
        ];
        for sample in samples {
            let parsed = parse_html(sample);
            assert_eq!(parse_html(&to_html(&parsed.0, &parsed.1)), parsed, "html: {sample}");
            let markdown = to_markdown(&parsed.0, &parsed.1);
            assert_eq!(parse_markdown(&markdown), parsed, "markdown {markdown:?} from {sample}");
        }
    }
}
