//! The MCP server, against an account of its own: the protocol's messages,
//! the tools' arguments and answers, and what writing needs.

use std::sync::Mutex;

use serde_json::{json, Value};
use tg_mcp::{Account, ChatDetails, ChatSummary, ContactInfo, Msg, Person, Server};

#[derive(Default)]
struct Fake {
    calls: Mutex<Vec<String>>,
}

fn msg(id: i32, text: &str) -> Msg {
    Msg {
        id,
        chat_id: 7,
        chat_title: Some("Ada".into()),
        date: 1_700_000_000,
        from_id: Some(7),
        from_name: Some("Ada".into()),
        outgoing: false,
        text: text.into(),
        media: None,
        reply_to: None,
    }
}

fn chat(id: i64, title: &str, unread: i32) -> ChatSummary {
    ChatSummary {
        id,
        title: title.into(),
        kind: "user".into(),
        username: None,
        unread,
        unread_mentions: 0,
        last_message: Some(msg(1, &"x".repeat(300))),
    }
}

impl Fake {
    fn log(&self, call: String) {
        self.calls.lock().unwrap().push(call);
    }
}

impl Account for Fake {
    async fn me(&self) -> Result<Person, String> {
        Ok(Person {
            id: 42,
            name: "Me".into(),
            username: Some("me_me".into()),
        })
    }
    async fn chats(&self, limit: usize, archived: bool) -> Result<Vec<ChatSummary>, String> {
        self.log(format!("chats {limit} {archived}"));
        Ok(vec![chat(7, "Ada", 0), chat(-1001, "Club", 3), chat(8, "Bob", 1)])
    }
    async fn messages(&self, chat: &str, limit: usize, before: Option<i32>) -> Result<Vec<Msg>, String> {
        self.log(format!("messages {chat} {limit} {before:?}"));
        if chat == "@nobody" {
            return Err("nobody has the username nobody".into());
        }
        let mut photo = msg(2, "");
        photo.media = Some("Photo".into());
        photo.reply_to = Some(1);
        Ok(vec![photo, msg(1, "hello")])
    }
    async fn search(&self, chat: Option<&str>, query: &str, limit: usize) -> Result<Vec<Msg>, String> {
        self.log(format!("search {chat:?} {query} {limit}"));
        Ok(vec![msg(1, "hello")])
    }
    async fn chat(&self, chat: &str) -> Result<ChatDetails, String> {
        self.log(format!("chat {chat}"));
        Ok(ChatDetails {
            id: -1001,
            title: "Club".into(),
            kind: "supergroup".into(),
            username: Some("club".into()),
            about: Some("A club".into()),
            members: Some(12),
            pinned_message_id: None,
        })
    }
    async fn contacts(&self) -> Result<Vec<ContactInfo>, String> {
        let contact = |id, name: &str, username: Option<&str>| ContactInfo {
            person: Person {
                id,
                name: name.into(),
                username: username.map(Into::into),
            },
            mutual: true,
            status: "recently".into(),
        };
        Ok(vec![contact(7, "Ada Lovelace", Some("ada")), contact(8, "Bob", None)])
    }
    async fn send(&self, chat: &str, text: &str, reply_to: Option<i32>) -> Result<Msg, String> {
        self.log(format!("send {chat} {text} {reply_to:?}"));
        let mut sent = msg(9, text);
        sent.outgoing = true;
        Ok(sent)
    }
    async fn edit(&self, chat: &str, message_id: i32, text: &str) -> Result<Msg, String> {
        self.log(format!("edit {chat} {message_id} {text}"));
        Ok(msg(message_id, text))
    }
    async fn delete(&self, chat: &str, message_ids: &[i32], for_everyone: bool) -> Result<usize, String> {
        self.log(format!("delete {chat} {message_ids:?} {for_everyone}"));
        Ok(message_ids.len())
    }
    async fn forward(&self, from: &str, to: &str, message_ids: &[i32]) -> Result<Vec<Msg>, String> {
        self.log(format!("forward {from} {to} {message_ids:?}"));
        Ok(message_ids.iter().map(|id| msg(*id + 100, "fwd")).collect())
    }
    async fn mark_read(&self, chat: &str) -> Result<(), String> {
        self.log(format!("mark_read {chat}"));
        Ok(())
    }
}

async fn ask(server: &Server<Fake>, request: Value) -> Value {
    let line = server.handle_line(&request.to_string()).await.expect("an answer");
    serde_json::from_str(&line).unwrap()
}

async fn call(server: &Server<Fake>, name: &str, arguments: Value) -> Value {
    let answer = ask(
        server,
        json!({"jsonrpc": "2.0", "id": 5, "method": "tools/call", "params": {"name": name, "arguments": arguments}}),
    )
    .await;
    answer["result"].clone()
}

fn names(tools: &Value) -> Vec<String> {
    tools["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tool| tool["name"].as_str().unwrap().to_owned())
        .collect()
}

#[tokio::test]
async fn the_session_starts_and_lists_only_reading_tools() {
    let server = Server::new(Fake::default(), false);
    let hello = ask(
        &server,
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
            "protocolVersion": "2025-03-26", "capabilities": {}, "clientInfo": {"name": "test", "version": "1"}
        }}),
    )
    .await;
    assert_eq!(hello["id"], 1);
    assert_eq!(hello["result"]["protocolVersion"], "2025-03-26");
    assert_eq!(hello["result"]["serverInfo"]["name"], "tg-mcp");
    assert!(hello["result"]["capabilities"]["tools"].is_object());
    assert!(hello["result"]["instructions"]
        .as_str()
        .unwrap()
        .contains("Only reading"));
    // A version it doesn't speak: its newest instead.
    let other = ask(
        &server,
        json!({"jsonrpc": "2.0", "id": "a", "method": "initialize", "params": {"protocolVersion": "1999-01-01"}}),
    )
    .await;
    assert_eq!(other["id"], "a");
    assert_eq!(other["result"]["protocolVersion"], tg_mcp::PROTOCOL_VERSIONS[0]);

    // Notifications are not answered.
    assert_eq!(
        server
            .handle_line(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#)
            .await,
        None
    );
    let pong = ask(&server, json!({"jsonrpc": "2.0", "id": 2, "method": "ping"})).await;
    assert_eq!(pong["result"], json!({}));

    let tools = ask(&server, json!({"jsonrpc": "2.0", "id": 3, "method": "tools/list"})).await;
    assert_eq!(
        names(&tools),
        [
            "get_me",
            "list_chats",
            "read_messages",
            "search_messages",
            "get_chat",
            "list_contacts"
        ]
    );
    for tool in tools["result"]["tools"].as_array().unwrap() {
        assert_eq!(tool["inputSchema"]["type"], "object");
        assert_eq!(tool["annotations"]["readOnlyHint"], true);
    }
    // Writing is refused, and the account isn't asked.
    let refused = ask(
        &server,
        json!({"jsonrpc": "2.0", "id": 4, "method": "tools/call",
               "params": {"name": "send_message", "arguments": {"chat": "me", "text": "hi"}}}),
    )
    .await;
    assert_eq!(refused["error"]["code"], -32602);
    assert!(refused["error"]["message"].as_str().unwrap().contains("--allow-write"));
    assert!(server_calls(&server).is_empty());
}

fn server_calls(server: &Server<Fake>) -> Vec<String> {
    server.account().calls.lock().unwrap().clone()
}

#[tokio::test]
async fn reading_tools_answer_with_text_and_structured_content() {
    let server = Server::new(Fake::default(), false);
    let me = call(&server, "get_me", json!({})).await;
    assert_eq!(me["isError"], false);
    assert_eq!(
        me["structuredContent"]["me"],
        json!({"id": 42, "name": "Me", "username": "me_me"})
    );
    let shown: Value = serde_json::from_str(me["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(shown, me["structuredContent"]);

    let chats = call(&server, "list_chats", json!({"limit": 2})).await;
    let listed = chats["structuredContent"]["chats"].as_array().unwrap();
    assert_eq!(listed.len(), 2);
    assert_eq!(listed[1]["title"], "Club");
    // Long last messages are cut short.
    let last = listed[0]["last_message"]["text"].as_str().unwrap();
    assert_eq!(last.chars().count(), 201);
    assert!(last.ends_with('…'));
    assert_eq!(listed[0]["last_message"]["date"], "2023-11-14T22:13:20Z");

    let unread = call(&server, "list_chats", json!({"unread_only": true})).await;
    let titles: Vec<_> = unread["structuredContent"]["chats"]
        .as_array()
        .unwrap()
        .iter()
        .map(|chat| chat["title"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(titles, ["Club", "Bob"]);
    // Asked for as many as there may be, to find the unread ones.
    assert!(server_calls(&server).contains(&"chats 100 false".to_owned()));

    let messages = call(
        &server,
        "read_messages",
        json!({"chat": "@ada", "limit": 5, "before_id": 10}),
    )
    .await;
    assert!(server_calls(&server).contains(&"messages @ada 5 Some(10)".to_owned()));
    let read = messages["structuredContent"]["messages"].as_array().unwrap();
    assert_eq!(read[0]["media"], "Photo");
    assert_eq!(read[0]["reply_to"], 1);
    assert_eq!(read[0]["from"], json!({"id": 7, "name": "Ada"}));
    assert_eq!(read[1]["text"], "hello");
    assert!(read[1].get("media").is_none());

    let found = call(&server, "search_messages", json!({"query": "hello"})).await;
    assert_eq!(found["structuredContent"]["messages"][0]["chat_title"], "Ada");

    let details = call(&server, "get_chat", json!({"chat": "-1001"})).await;
    assert_eq!(details["structuredContent"]["chat"]["members"], 12);

    let contacts = call(&server, "list_contacts", json!({"query": "@ADA"})).await;
    let contacts = contacts["structuredContent"]["contacts"].as_array().unwrap();
    assert_eq!(contacts.len(), 1);
    assert_eq!(contacts[0]["name"], "Ada Lovelace");
    assert_eq!(contacts[0]["status"], "recently");
}

#[tokio::test]
async fn bad_arguments_and_failures_are_told_apart() {
    let server = Server::new(Fake::default(), false);
    // The account's failure is the tool's answer.
    let failed = call(&server, "read_messages", json!({"chat": "@nobody"})).await;
    assert_eq!(failed["isError"], true);
    assert_eq!(failed["content"][0]["text"], "nobody has the username nobody");

    // Arguments that don't fit are the protocol's errors.
    for (name, arguments, says) in [
        ("read_messages", json!({}), "chat is missing"),
        ("read_messages", json!({"chat": 7}), "put a chat id in quotes"),
        (
            "read_messages",
            json!({"chat": "me", "limit": 0}),
            "limit must be from 1 to 100",
        ),
        (
            "read_messages",
            json!({"chat": "me", "limit": 101}),
            "limit must be from 1 to 100",
        ),
        (
            "list_chats",
            json!({"archived": "yes"}),
            "archived must be true or false",
        ),
        ("search_messages", json!({"chat": "me"}), "query is missing"),
        ("no_such_tool", json!({}), "no tool no_such_tool"),
    ] {
        let answer = ask(
            &server,
            json!({"jsonrpc": "2.0", "id": 9, "method": "tools/call", "params": {"name": name, "arguments": arguments}}),
        )
        .await;
        assert_eq!(answer["error"]["code"], -32602, "{name}");
        assert!(answer["error"]["message"].as_str().unwrap().contains(says), "{answer}");
    }

    let unknown = ask(&server, json!({"jsonrpc": "2.0", "id": 1, "method": "nope"})).await;
    assert_eq!(unknown["error"]["code"], -32601);
    let garbage = server.handle_line("{not json").await.unwrap();
    let garbage: Value = serde_json::from_str(&garbage).unwrap();
    assert_eq!(garbage["error"]["code"], -32700);
    assert_eq!(garbage["id"], Value::Null);
    // A batch is answered as one, its notifications left out.
    let batch = server
        .handle_line(r#"[{"jsonrpc":"2.0","id":1,"method":"ping"},{"jsonrpc":"2.0","method":"notifications/cancelled"},{"jsonrpc":"2.0","id":2,"method":"ping"}]"#)
        .await
        .unwrap();
    let batch: Value = serde_json::from_str(&batch).unwrap();
    assert_eq!(batch.as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn writing_tools_work_once_allowed() {
    let fake = Fake::default();
    let server = Server::new(fake, true);
    let hello = ask(
        &server,
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}}),
    )
    .await;
    assert!(hello["result"]["instructions"]
        .as_str()
        .unwrap()
        .contains("Writing is allowed"));
    let tools = ask(&server, json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"})).await;
    let listed = names(&tools);
    for name in [
        "send_message",
        "edit_message",
        "delete_messages",
        "forward_messages",
        "mark_read",
    ] {
        assert!(listed.iter().any(|tool| tool == name), "{name}");
    }
    let delete = tools["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|tool| tool["name"] == "delete_messages")
        .unwrap();
    assert_eq!(delete["annotations"]["destructiveHint"], true);
    assert_eq!(delete["annotations"]["readOnlyHint"], false);

    let sent = call(
        &server,
        "send_message",
        json!({"chat": "me", "text": "hi", "reply_to": 3}),
    )
    .await;
    assert_eq!(sent["structuredContent"]["sent"]["outgoing"], true);
    assert_eq!(sent["structuredContent"]["sent"]["text"], "hi");
    let empty = ask(
        &server,
        json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call",
               "params": {"name": "send_message", "arguments": {"chat": "me", "text": "  "}}}),
    )
    .await;
    assert_eq!(empty["error"]["message"], "text is empty");

    let edited = call(
        &server,
        "edit_message",
        json!({"chat": "me", "message_id": 9, "text": "hey"}),
    )
    .await;
    assert_eq!(edited["structuredContent"]["edited"]["id"], 9);
    let deleted = call(
        &server,
        "delete_messages",
        json!({"chat": "me", "message_ids": [9, 10]}),
    )
    .await;
    assert_eq!(deleted["structuredContent"], json!({"deleted": 2, "asked": 2}));
    let forwarded = call(
        &server,
        "forward_messages",
        json!({"from_chat": "@ada", "to_chat": "me", "message_ids": [1]}),
    )
    .await;
    assert_eq!(forwarded["structuredContent"]["forwarded"][0]["id"], 101);
    let read = call(&server, "mark_read", json!({"chat": "@ada"})).await;
    assert_eq!(read["structuredContent"], json!({"read": true}));
    assert_eq!(
        server_calls(&server),
        [
            "send me hi Some(3)",
            "edit me 9 hey",
            "delete me [9, 10] true",
            "forward @ada me [1]",
            "mark_read @ada"
        ]
    );
    let no_ids = ask(
        &server,
        json!({"jsonrpc": "2.0", "id": 4, "method": "tools/call",
               "params": {"name": "delete_messages", "arguments": {"chat": "me", "message_ids": []}}}),
    )
    .await;
    assert!(no_ids["error"]["message"].as_str().unwrap().contains("1 to 100"));
}
