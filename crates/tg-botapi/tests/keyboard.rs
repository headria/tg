use serde_json::{json, to_value};
use tg_botapi::keyboard::{InlineKeyboard, Keyboard};
use tg_botapi::types::{InlineKeyboardButton, InlineKeyboardMarkup, KeyboardButton, ReplyKeyboardMarkup};
use tg_botapi::ReplyMarkup;

#[test]
fn inline_buttons_go_in_rows() {
    let markup = InlineKeyboard::new()
        .text("Yes", "vote:yes")
        .url("Rules", "https://example.com/rules")
        .row()
        .web_app("Open", "https://example.com/app")
        .login("Sign in", "https://example.com/login")
        .row()
        .switch_inline("Share", "q")
        .switch_inline_current("Here", "h")
        .copy_text("Copy", "code")
        .row()
        .button(InlineKeyboardButton::new("Custom").callback_data("c"))
        .row()
        .build();
    assert_eq!(
        to_value(&markup).unwrap(),
        json!({"inline_keyboard": [
            [{"text": "Yes", "callback_data": "vote:yes"}, {"text": "Rules", "url": "https://example.com/rules"}],
            [{"text": "Open", "web_app": {"url": "https://example.com/app"}},
             {"text": "Sign in", "login_url": {"url": "https://example.com/login"}}],
            [{"text": "Share", "switch_inline_query": "q"},
             {"text": "Here", "switch_inline_query_current_chat": "h"},
             {"text": "Copy", "copy_text": {"text": "code"}}],
            [{"text": "Custom", "callback_data": "c"}],
        ]})
    );
}

#[test]
fn games_and_invoices_have_their_buttons() {
    let game = InlineKeyboard::new().game("Play").build();
    assert_eq!(
        to_value(&game).unwrap(),
        json!({"inline_keyboard": [[{"text": "Play", "callback_game": {}}]]})
    );
    let pay = InlineKeyboard::new().pay("Pay").build();
    assert_eq!(
        to_value(&pay).unwrap(),
        json!({"inline_keyboard": [[{"text": "Pay", "pay": true}]]})
    );
}

#[test]
fn empty_rows_are_left_out() {
    let none = InlineKeyboard::new().row().row().build();
    assert_eq!(to_value(&none).unwrap(), json!({"inline_keyboard": []}));
    let one = InlineKeyboard::new()
        .row()
        .text("a", "a")
        .row()
        .row()
        .text("b", "b")
        .row()
        .build();
    assert_eq!(one.inline_keyboard.len(), 2);
    let keys = Keyboard::new().row().text("a").row().row().text("b").row().build();
    assert_eq!(keys.keyboard.len(), 2);
    assert!(Keyboard::new().row().build().keyboard.is_empty());
}

#[test]
fn reply_keyboards_carry_their_options() {
    let markup = Keyboard::new()
        .text("Help")
        .request_contact("Number")
        .row()
        .request_location("Where")
        .request_poll("Poll")
        .web_app("App", "https://example.com/app")
        .row()
        .button(KeyboardButton::new("Custom"))
        .persistent()
        .resized()
        .one_time()
        .placeholder("Pick one")
        .selective()
        .build();
    assert_eq!(
        to_value(&markup).unwrap(),
        json!({
            "keyboard": [
                [{"text": "Help"}, {"text": "Number", "request_contact": true}],
                [{"text": "Where", "request_location": true}, {"text": "Poll", "request_poll": {}},
                 {"text": "App", "web_app": {"url": "https://example.com/app"}}],
                [{"text": "Custom"}],
            ],
            "is_persistent": true,
            "resize_keyboard": true,
            "one_time_keyboard": true,
            "input_field_placeholder": "Pick one",
            "selective": true,
        })
    );
}

#[test]
fn options_are_off_unless_asked_for() {
    let value = to_value(Keyboard::new().text("a").build()).unwrap();
    for option in ["is_persistent", "resize_keyboard", "one_time_keyboard", "selective"] {
        assert!(value.get(option).map_or(true, |v| v == false), "{option}: {value}");
    }
    assert!(value.get("input_field_placeholder").is_none());
    let each = [
        ("is_persistent", Keyboard::new().persistent()),
        ("resize_keyboard", Keyboard::new().resized()),
        ("one_time_keyboard", Keyboard::new().one_time()),
        ("selective", Keyboard::new().selective()),
    ];
    for (option, keyboard) in each {
        let value = to_value(keyboard.text("a").build()).unwrap();
        for other in ["is_persistent", "resize_keyboard", "one_time_keyboard", "selective"] {
            let on = value.get(other) == Some(&json!(true));
            assert_eq!(on, other == option, "{option} turned {other}: {value}");
        }
    }
}

#[test]
fn builders_go_where_markups_go() {
    let inline: InlineKeyboardMarkup = InlineKeyboard::new().text("a", "b").into();
    assert_eq!(inline.inline_keyboard[0][0].callback_data.as_deref(), Some("b"));
    assert!(matches!(ReplyMarkup::from(InlineKeyboard::new().text("a", "b")), ReplyMarkup::Inline(m) if m == inline));
    let keys: ReplyKeyboardMarkup = Keyboard::new().text("a").resized().into();
    assert!(keys.resize_keyboard);
    assert!(matches!(ReplyMarkup::from(Keyboard::new().text("a").resized()), ReplyMarkup::Keyboard(m) if m == keys));
    assert_eq!(
        to_value(ReplyMarkup::from(Keyboard::remove())).unwrap(),
        json!({"remove_keyboard": true})
    );
    assert_eq!(
        to_value(ReplyMarkup::from(Keyboard::force_reply())).unwrap(),
        json!({"force_reply": true})
    );
}
