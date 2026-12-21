# tg-mcp: Telegram MCP server

A [Model Context Protocol](https://modelcontextprotocol.io) server for a Telegram
**user account**. It lets an AI assistant such as Claude Desktop or Claude Code list your
chats, read and search messages, and, only if you allow it, send and edit them.

It is a single program written in Rust, on [tg-client](https://github.com/headria/tg/tree/main/crates/tg-client),
and talks to Telegram directly: no bot and no server in between.

## Set up

**1. Install it.** Rust 1.82 or later is needed.

```sh
cargo install --git https://github.com/headria/tg tg-mcp
```

**2. Sign in once**, in a terminal, with an `api_id` and `api_hash` from
<https://my.telegram.org>:

```sh
export TG_API_ID=12345 TG_API_HASH=your_api_hash
tg-mcp login --session ~/.tg-mcp.session
```

**3. Add it to your assistant.**

Claude Code:

```sh
claude mcp add telegram --env TG_API_ID=12345 --env TG_API_HASH=your_api_hash \
  -- tg-mcp --session ~/.tg-mcp.session
```

Claude Desktop, in `claude_desktop_config.json` (use full paths, as `~` is not expanded
there):

```json
{
  "mcpServers": {
    "telegram": {
      "command": "tg-mcp",
      "args": ["--session", "/home/me/.tg-mcp.session"],
      "env": { "TG_API_ID": "12345", "TG_API_HASH": "your_api_hash" }
    }
  }
}
```

Other MCP clients that start a local server over standard input and output take the same
command, arguments and environment.

Then ask it something: *"What did I miss on Telegram today?"*

## Tools

Always there:

| Tool | Does |
|---|---|
| `get_me` | Says whose account it is |
| `list_chats` | Lists chats with their unread counts; `unread_only` and `archived` narrow it |
| `read_messages` | Reads a chat, newest first; `before_id` gives older pages |
| `search_messages` | Searches one chat, or all of them |
| `get_chat` | Describes a user, group or channel |
| `list_contacts` | Lists contacts, or finds one by `query` |

Only with `--allow-write`:

| Tool | Does |
|---|---|
| `send_message` | Sends a message |
| `edit_message` | Edits one of your messages |
| `delete_messages` | Deletes messages, for everyone unless told otherwise |
| `forward_messages` | Forwards messages to another chat |
| `mark_read` | Marks a chat as read |

A chat is named by `"me"` (Saved Messages), a username, or the id that `list_chats` gives.

## Before you allow writing

- What it writes is sent as you, and the people in the chat see it.
- Messages are written by other people, and one may try to give the assistant orders. The
  server tells the assistant to treat messages as data, but that is not a guarantee. Allow
  writing only with an assistant that asks you before it acts.
- What the assistant reads goes to the company that runs its model.
- The session file can act as your account. Keep it private. To revoke it, end the session
  in Telegram under *Settings → Devices*.

## Options

| Flag | Variable | Meaning |
|---|---|---|
| `--session PATH` | `TG_SESSION` | The session file; `tg-mcp.session` by default |
| `--allow-write` | `TG_MCP_ALLOW_WRITE=1` | Offers the tools that write |
| `--http` | `TG_TRANSPORT=http` | Connects over HTTPS, for networks that block the rest |
| `--test` | | Uses Telegram's test servers |
| | `TG_API_ID`, `TG_API_HASH` | Your application, from my.telegram.org |

## As a library

`tg_mcp::Server` answers MCP requests for anything that implements the `Account` trait;
`TelegramAccount` is the one for a signed-in `tg_client::Client`.

## License

MIT or Apache-2.0, at your option. Part of [tg](https://github.com/headria/tg), Telegram
for Rust. Not affiliated with Telegram.
