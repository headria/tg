//! Writing a text and its entities back as HTML or MarkdownV2: to send a
//! received message's text again, change it, or keep it.
//!
//! ```
//! use tg_botapi::format;
//! use tg_botapi::types::MessageEntity;
//!
//! let entities = [MessageEntity::new("bold", 0, 5)];
//! assert_eq!(format::html("Hello <world>", &entities), "<b>Hello</b> &lt;world&gt;");
//! assert_eq!(format::markdown_v2("Hello world!", &entities), "*Hello* world\\!");
//! ```
//!
//! Entities are counted in UTF-16 code units, as the Bot API counts them.
//! Those that Telegram finds by itself (mentions, hashtags, links written
//! out and so on) are written as plain text; they are found again.

use crate::types::{Message, MessageEntity};

/// Escapes `&`, `<`, `>` and `"` for HTML.
pub fn escape_html(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for c in text.chars() {
        push_html(&mut escaped, c);
    }
    escaped
}

/// Escapes the characters that MarkdownV2 gives meaning to.
pub fn escape_markdown_v2(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for c in text.chars() {
        push_markdown(&mut escaped, c, false);
    }
    escaped
}

fn push_html(out: &mut String, c: char) {
    match c {
        '&' => out.push_str("&amp;"),
        '<' => out.push_str("&lt;"),
        '>' => out.push_str("&gt;"),
        '"' => out.push_str("&quot;"),
        c => out.push(c),
    }
}

/// Inside code, only `` ` `` and `\` are escaped.
fn push_markdown(out: &mut String, c: char, code: bool) {
    let special = if code {
        matches!(c, '`' | '\\')
    } else {
        "_*[]()~`>#+-=|{}.!\\".contains(c)
    };
    if special {
        out.push('\\');
    }
    out.push(c);
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Style {
    Html,
    Markdown,
}

/// Whether Telegram's formatting has a mark for this kind of entity.
fn marked(kind: &str) -> bool {
    matches!(
        kind,
        "bold"
            | "italic"
            | "underline"
            | "strikethrough"
            | "spoiler"
            | "code"
            | "pre"
            | "text_link"
            | "text_mention"
            | "custom_emoji"
            | "blockquote"
            | "expandable_blockquote"
            | "date_time"
    )
}

fn open(entity: &MessageEntity, style: Style) -> String {
    let attribute = |value: &str| escape_html(value);
    match (style, entity.kind.as_str()) {
        (Style::Html, "bold") => "<b>".into(),
        (Style::Html, "italic") => "<i>".into(),
        (Style::Html, "underline") => "<u>".into(),
        (Style::Html, "strikethrough") => "<s>".into(),
        (Style::Html, "spoiler") => "<tg-spoiler>".into(),
        (Style::Html, "code") => "<code>".into(),
        (Style::Html, "pre") => match &entity.language {
            Some(language) => format!("<pre><code class=\"language-{}\">", attribute(language)),
            None => "<pre>".into(),
        },
        (Style::Html, "text_link") => format!("<a href=\"{}\">", attribute(entity.url.as_deref().unwrap_or_default())),
        (Style::Html, "text_mention") => {
            format!(
                "<a href=\"tg://user?id={}\">",
                entity.user.as_ref().map_or(0, |user| user.id)
            )
        }
        (Style::Html, "custom_emoji") => {
            format!(
                "<tg-emoji emoji-id=\"{}\">",
                attribute(entity.custom_emoji_id.as_deref().unwrap_or_default())
            )
        }
        (Style::Html, "blockquote") => "<blockquote>".into(),
        (Style::Html, "expandable_blockquote") => "<blockquote expandable>".into(),
        (Style::Html, "date_time") => {
            let mut tag = format!("<tg-time unix=\"{}\"", entity.unix_time.unwrap_or_default());
            if let Some(format) = &entity.date_time_format {
                tag += &format!(" format=\"{}\"", attribute(format));
            }
            tag + ">"
        }
        (Style::Markdown, "bold") => "*".into(),
        (Style::Markdown, "italic") => "_".into(),
        (Style::Markdown, "underline") => "__".into(),
        (Style::Markdown, "strikethrough") => "~".into(),
        (Style::Markdown, "spoiler") => "||".into(),
        (Style::Markdown, "code") => "`".into(),
        (Style::Markdown, "pre") => format!("```{}\n", entity.language.as_deref().unwrap_or_default()),
        (Style::Markdown, "text_link" | "text_mention") => "[".into(),
        (Style::Markdown, "custom_emoji" | "date_time") => "![".into(),
        (Style::Markdown, "blockquote") => ">".into(),
        (Style::Markdown, "expandable_blockquote") => "**>".into(),
        _ => String::new(),
    }
}

fn close(entity: &MessageEntity, style: Style) -> String {
    // In link targets, `)` and `\` are escaped.
    let target = |target: String| target.replace('\\', "\\\\").replace(')', "\\)");
    match (style, entity.kind.as_str()) {
        (Style::Html, "bold") => "</b>".into(),
        (Style::Html, "italic") => "</i>".into(),
        (Style::Html, "underline") => "</u>".into(),
        (Style::Html, "strikethrough") => "</s>".into(),
        (Style::Html, "spoiler") => "</tg-spoiler>".into(),
        (Style::Html, "code") => "</code>".into(),
        (Style::Html, "pre") if entity.language.is_some() => "</code></pre>".into(),
        (Style::Html, "pre") => "</pre>".into(),
        (Style::Html, "text_link" | "text_mention") => "</a>".into(),
        (Style::Html, "custom_emoji") => "</tg-emoji>".into(),
        (Style::Html, "blockquote" | "expandable_blockquote") => "</blockquote>".into(),
        (Style::Html, "date_time") => "</tg-time>".into(),
        (Style::Markdown, "pre") => "\n```".into(),
        (Style::Markdown, "text_link") => format!("]({})", target(entity.url.clone().unwrap_or_default())),
        (Style::Markdown, "text_mention") => {
            format!("](tg://user?id={})", entity.user.as_ref().map_or(0, |user| user.id))
        }
        (Style::Markdown, "custom_emoji") => {
            format!(
                "](tg://emoji?id={})",
                target(entity.custom_emoji_id.clone().unwrap_or_default())
            )
        }
        (Style::Markdown, "date_time") => {
            let mut link = format!("](tg://time?unix={}", entity.unix_time.unwrap_or_default());
            if let Some(format) = &entity.date_time_format {
                link += &format!("&format={}", target(format.clone()));
            }
            link + ")"
        }
        (Style::Markdown, "blockquote") => String::new(),
        (Style::Markdown, "expandable_blockquote") => "||".into(),
        (Style::Markdown, kind) => open(&MessageEntity::new(kind, 0, 0), Style::Markdown),
        _ => String::new(),
    }
}

/// Adds a mark. In MarkdownV2, `_` marks next to each other are kept apart
/// by a carriage return, which Telegram ignores: `___` would be read as an
/// underline's mark first.
fn push_mark(out: &mut String, mark: &str) {
    if mark.starts_with('_') && out.ends_with('_') {
        out.push('\r');
    }
    out.push_str(mark);
}

fn write(text: &str, entities: &[MessageEntity], style: Style) -> String {
    // The entities with marks, outer ones (earlier, then longer) first.
    let mut order: Vec<usize> = (0..entities.len()).filter(|&i| marked(&entities[i].kind)).collect();
    order.sort_by_key(|&i| (entities[i].offset, -entities[i].length, i));
    let end = |i: usize| entities[i].offset + entities[i].length;

    let mut out = String::with_capacity(text.len() * 2);
    // Open entities, outermost first.
    let mut open_now: Vec<usize> = Vec::new();
    let mut next = 0;
    let mut position: i64 = 0;
    let chars: Vec<char> = text.chars().collect();
    for index in 0..=chars.len() {
        // Close those ending here: the ones opened after them are closed
        // first and opened again after.
        while let Some(at) = open_now.iter().rposition(|&i| end(i) <= position) {
            let reopen = open_now.split_off(at + 1);
            for &i in reopen.iter().rev() {
                push_mark(&mut out, &close(&entities[i], style));
            }
            push_mark(&mut out, &close(&entities[open_now.pop().expect("found")], style));
            for i in reopen {
                push_mark(&mut out, &open(&entities[i], style));
                open_now.push(i);
            }
        }
        while next < order.len() && entities[order[next]].offset <= position {
            let i = order[next];
            next += 1;
            if end(i) > position {
                push_mark(&mut out, &open(&entities[i], style));
                open_now.push(i);
            }
        }
        let Some(&c) = chars.get(index) else { break };
        let code = open_now
            .iter()
            .any(|&i| matches!(entities[i].kind.as_str(), "code" | "pre"));
        match style {
            Style::Html => push_html(&mut out, c),
            Style::Markdown => push_markdown(&mut out, c, code),
        }
        position += c.len_utf16() as i64;
        // A quote's lines each start with `>`, in MarkdownV2.
        if style == Style::Markdown
            && c == '\n'
            && open_now
                .iter()
                .any(|&i| entities[i].kind.ends_with("blockquote") && end(i) > position)
        {
            out.push('>');
        }
    }
    // Entities past the text's end.
    for &i in open_now.iter().rev() {
        push_mark(&mut out, &close(&entities[i], style));
    }
    out
}

/// A text with its entities, as HTML.
pub fn html(text: &str, entities: &[MessageEntity]) -> String {
    write(text, entities, Style::Html)
}

/// A text with its entities, as MarkdownV2.
pub fn markdown_v2(text: &str, entities: &[MessageEntity]) -> String {
    write(text, entities, Style::Markdown)
}

impl Message {
    /// The message's text, or else its caption, as HTML with its
    /// formatting, to send with [`ParseMode::Html`](crate::ParseMode::Html).
    pub fn html_text(&self) -> Option<String> {
        let (text, entities) = self.formatted()?;
        Some(html(text, entities))
    }

    /// The message's text, or else its caption, as MarkdownV2.
    pub fn markdown_text(&self) -> Option<String> {
        let (text, entities) = self.formatted()?;
        Some(markdown_v2(text, entities))
    }

    fn formatted(&self) -> Option<(&str, &[MessageEntity])> {
        match (&self.text, &self.caption) {
            (Some(text), _) => Some((text, &self.entities)),
            (None, Some(caption)) => Some((caption, &self.caption_entities)),
            (None, None) => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entity(kind: &str, offset: i64, length: i64) -> MessageEntity {
        MessageEntity::new(kind, offset, length)
    }

    #[test]
    fn marks_are_written_and_text_escaped() {
        let text = "bold italic & <code> link";
        let mut link = entity("text_link", 21, 4);
        link.url = Some("https://example.com/?a=1&b=\"2\")".into());
        let entities = [
            entity("bold", 0, 4),
            entity("italic", 5, 6),
            entity("code", 14, 6),
            link,
        ];
        assert_eq!(
            html(text, &entities),
            "<b>bold</b> <i>italic</i> &amp; <code>&lt;code&gt;</code> \
             <a href=\"https://example.com/?a=1&amp;b=&quot;2&quot;)\">link</a>"
        );
        assert_eq!(
            markdown_v2(text, &entities),
            "*bold* _italic_ & `<code>` [link](https://example.com/?a=1&b=\"2\"\\))"
        );
        assert_eq!(
            escape_markdown_v2("1.5 * (2+3) = x_y!"),
            "1\\.5 \\* \\(2\\+3\\) \\= x\\_y\\!"
        );
        assert_eq!(escape_html("a<b>&\"c\""), "a&lt;b&gt;&amp;&quot;c&quot;");
    }

    #[test]
    fn nested_and_overlapping_entities_stay_well_formed() {
        // Bold over all, italic inside.
        let text = "one two three";
        let nested = [entity("italic", 4, 3), entity("bold", 0, 13)];
        assert_eq!(html(text, &nested), "<b>one <i>two</i> three</b>");
        // Overlapping: bold 0..7, italic 4..13.
        let overlapping = [entity("bold", 0, 7), entity("italic", 4, 9)];
        assert_eq!(html(text, &overlapping), "<b>one <i>two</i></b><i> three</i>");
        assert_eq!(markdown_v2(text, &overlapping), "*one _two_*_ three_");
        // Ending together: closed inner first.
        let together = [entity("bold", 0, 7), entity("underline", 4, 3)];
        assert_eq!(html(text, &together), "<b>one <u>two</u></b> three");
        // Starting together: the longer outside.
        let starting = [entity("italic", 0, 3), entity("bold", 0, 7)];
        assert_eq!(html(text, &starting), "<b><i>one</i> two</b> three");
        // Closing under two others: they close innermost first, and open
        // again in their order.
        let under = [entity("bold", 0, 4), entity("italic", 2, 8), entity("underline", 3, 6)];
        assert_eq!(html(text, &under), "<b>on<i>e<u> </u></i></b><i><u>two t</u>h</i>ree");
        // Ones Telegram finds by itself are plain.
        assert_eq!(
            html("@ada #tag", &[entity("mention", 0, 4), entity("hashtag", 5, 4)]),
            "@ada #tag"
        );
    }

    #[test]
    fn offsets_count_utf16_units() {
        // The emoji is two UTF-16 units.
        let text = "😀 hi é";
        let entities = [entity("bold", 0, 2), entity("italic", 3, 2), entity("underline", 6, 1)];
        assert_eq!(html(text, &entities), "<b>😀</b> <i>hi</i> <u>é</u>");
    }

    #[test]
    fn code_blocks_mentions_emoji_quotes_and_times() {
        let mut pre = entity("pre", 0, 9);
        pre.language = Some("rust".into());
        assert_eq!(
            html("let x=1;\n", &[pre.clone()]),
            "<pre><code class=\"language-rust\">let x=1;\n</code></pre>"
        );
        assert_eq!(markdown_v2("a`b\\c.", &[entity("pre", 0, 6)]), "```\na\\`b\\\\c.\n```");
        assert_eq!(
            markdown_v2(
                "let x=1;",
                &[{
                    let mut pre = entity("pre", 0, 8);
                    pre.language = Some("rust".into());
                    pre
                }]
            ),
            "```rust\nlet x=1;\n```"
        );

        let mut mention = entity("text_mention", 0, 3);
        mention.user =
            Some(serde_json::from_value(serde_json::json!({"id": 7, "is_bot": false, "first_name": "Ada"})).unwrap());
        assert_eq!(html("Ada", &[mention.clone()]), "<a href=\"tg://user?id=7\">Ada</a>");
        assert_eq!(markdown_v2("Ada", &[mention]), "[Ada](tg://user?id=7)");

        let mut emoji = entity("custom_emoji", 0, 2);
        emoji.custom_emoji_id = Some("123".into());
        assert_eq!(html("👍", &[emoji.clone()]), "<tg-emoji emoji-id=\"123\">👍</tg-emoji>");
        assert_eq!(markdown_v2("👍", &[emoji]), "![👍](tg://emoji?id=123)");

        let mut time = entity("date_time", 0, 5);
        time.unix_time = Some(1_647_531_900);
        time.date_time_format = Some("wDT".into());
        assert_eq!(
            html("22:45", &[time.clone()]),
            "<tg-time unix=\"1647531900\" format=\"wDT\">22:45</tg-time>"
        );
        assert_eq!(
            markdown_v2("22:45", &[time]),
            "![22:45](tg://time?unix=1647531900&format=wDT)"
        );

        let text = "one\ntwo\nafter";
        assert_eq!(
            html(text, &[entity("blockquote", 0, 8)]),
            "<blockquote>one\ntwo\n</blockquote>after"
        );
        assert_eq!(markdown_v2("one\ntwo", &[entity("blockquote", 0, 7)]), ">one\n>two");
        assert_eq!(
            markdown_v2("one\ntwo\nafter", &[entity("blockquote", 0, 7)]),
            ">one\n>two\nafter"
        );
        assert_eq!(
            markdown_v2("one\ntwo\nafter", &[entity("blockquote", 0, 8)]),
            ">one\n>two\nafter"
        );
        assert_eq!(
            markdown_v2("one\ntwo", &[entity("expandable_blockquote", 0, 7)]),
            "**>one\n>two||"
        );
        assert_eq!(
            markdown_v2("a b", &[entity("spoiler", 0, 1), entity("strikethrough", 2, 1)]),
            "||a|| ~b~"
        );
        assert_eq!(
            markdown_v2("ab", &[entity("italic", 0, 1), entity("underline", 1, 1)]),
            "_a_\r__b__"
        );
        assert_eq!(html("ab", &[entity("spoiler", 0, 2)]), "<tg-spoiler>ab</tg-spoiler>");
        assert_eq!(
            html("ab", &[entity("expandable_blockquote", 0, 2)]),
            "<blockquote expandable>ab</blockquote>"
        );
    }

    #[test]
    fn entities_past_the_end_are_closed() {
        assert_eq!(html("ab", &[entity("bold", 1, 5)]), "a<b>b</b>");
        assert_eq!(html("", &[entity("bold", 0, 0)]), "");
    }

    #[test]
    fn messages_give_their_text_or_caption() {
        let message: Message = serde_json::from_value(serde_json::json!({
            "message_id": 1, "date": 0, "chat": {"id": 1, "type": "private"},
            "text": "hi there", "entities": [{"type": "bold", "offset": 0, "length": 2}],
        }))
        .unwrap();
        assert_eq!(message.html_text().unwrap(), "<b>hi</b> there");
        assert_eq!(message.markdown_text().unwrap(), "*hi* there");
        let photo: Message = serde_json::from_value(serde_json::json!({
            "message_id": 1, "date": 0, "chat": {"id": 1, "type": "private"}, "photo": [],
            "caption": "a.b", "caption_entities": [{"type": "italic", "offset": 2, "length": 1}],
        }))
        .unwrap();
        assert_eq!(photo.html_text().unwrap(), "a.<i>b</i>");
        assert_eq!(photo.markdown_text().unwrap(), "a\\._b_");
        let plain: Message = serde_json::from_value(serde_json::json!({
            "message_id": 1, "date": 0, "chat": {"id": 1, "type": "private"}, "text": "<x>",
        }))
        .unwrap();
        assert_eq!(plain.html_text().unwrap(), "&lt;x&gt;");
        let empty: Message = serde_json::from_value(serde_json::json!({
            "message_id": 1, "date": 0, "chat": {"id": 1, "type": "private"},
        }))
        .unwrap();
        assert_eq!(empty.html_text(), None);
    }
}
