# tg

A Telegram library in Rust. The goal is one library for the three ways of
talking to Telegram: raw MTProto, the client API for user accounts, and the
Bot API, with feature parity with [Kurigram](https://github.com/kurigram-org/kurigram).

The protocol is here, a client for user accounts and bots over MTProto, and
the whole Bot API over HTTPS.

## What works

| Crate | Contents |
|---|---|
| `tg-tl-parser` | Parser for Telegram's TL schema files |
| `tg-tl-gen` | Generates Rust types and their serialization from a schema |
| `tg-tl` | The generated API (layer 237: 2,702 structs, 689 enums, 913 functions), the serialization traits, and `CollectPeers`, which finds every user and chat inside any value; the end-to-end schema of secret chats (layer 144) in `tg_tl::secret` |
| `tg-crypto` | AES-256-IGE and CTR, MTProto 2.0 message encryption (and 1.0, for binding temporary keys), `RSA_PAD`, `pq` factorization, Diffie-Hellman checks, the SRP proof for two-step verification passwords, the encryption of secret chats' files |
| `tg-mtproto` | Transports (abridged, intermediate, padded intermediate, full, the obfuscated framing that MTProxies speak, and the imitation TLS around it for `ee` secrets), the key exchange (for permanent and temporary keys), binding a temporary key to the permanent one (`auth.bindTempAuthKey`, its inner message under MTProto 1.0), the encrypted message envelope, and the session state machine (containers, acknowledgements, RPC results and errors, gzip both ways, salt and bad-message recovery, repeated and stale messages dropped, the clock corrected, the server's state and resend requests answered, lost answers asked for again, cancelled requests' answers dropped, the answers to destroying a session or the key found by what they answer) |
| `tg-client` | An async client on Tokio: connects over TCP (plain, padded or obfuscated) or HTTPS (or plain HTTP, to addresses of your own), directly or through a SOCKS5 or HTTP proxy or an MTProxy (plain, `dd` and imitation-TLS `ee` secrets), creates the authorization key, connects over IPv6 if asked (`ipv6`), says which application it is with parameters of your own if wanted (`init_params`), optionally keeps perfect forward secrecy (`Config::pfs`: traffic under temporary keys bound to the permanent one, each connection saying again which application it is, the next key made and bound on a connection of its own before the last expires (traffic moving to it once the answers on their way have come, or after `pfs_switch_wait`, those still missing asked for again under it), and a key that the server forgot or unbound replaced at once; `drop_temp_keys` drops them), runs typed requests from any number of tasks on one connection, reconnects (by itself, or at once with `reconnect`) and sends unanswered requests again, waits out short flood waits, tries requests again after server errors, timeouts and connections that won't open if asked (`server_error_retries`, with `retry_delay`), gives up on requests without an answer in time (`request_timeout`), limits how many file transfers run at once (`max_concurrent_transmissions`), follows the account to another data centre, signs in (by asking, as Kurigram's `start` does, with `Client::start` and a `SignInPrompt` such as `Terminal`, which hides the password as it is typed if asked, as Kurigram's `hide_password`; bot token; phone code and two-step verification password; QR code, following the account to its data centre; password recovery by email) and out, signs up new numbers (agreeing to the terms of service), sends login codes again or cancels them, moves the account to a new phone number, reads the app config as JSON, reads and sets notification settings (for a chat, a forum topic, or every chat of a kind; muting, sounds, stories) and lists the chats with their own, ranks the most used chats by kind, counts chats, members and profile photos, keeps saved GIFs, lists message effects, sends screenshot notices, searches public channel posts by hashtag or words (and says how many searches are left), reads story views by id, hides a chat's stories, says how many more stories may be posted, turns extra usernames on and off and orders them, pays invoices through their provider (the form, order details and shipping, saved cards with a temporary password, tips, 3-D Secure pages) and reads receipts, checks and applies Premium gift codes, lists, adds, orders and removes the songs on profiles and reports listens, sets which tab a profile opens on, opens a channel's direct messages and sets what messages cost there and in groups, lists, reads and clears the chats in them, sends in them, suggests posts to channels (with a price and a time) and approves or declines them, lets users write for free and reads what they paid, reads a chat's group call or live stream and lists who is in it, and as an admin starts, schedules, renames, records and ends one, mutes newcomers, invites users, makes invite links and mutes, quiets or lowers the hand of members, reads bot profiles back and edits those of owned bots, edits a sticker's emoji and keywords and sets' thumbnails, suggests set names, lists the account's own sets and orders installed ones, sets, changes and removes the two-step verification password (with a recovery email), reads and sets privacy settings (last seen, phone number, photo, forwards, calls, invites, bio, birthday and more, with exceptions for users and chats), global privacy settings and when an unused account or session is deleted, lists and ends the account's other sessions, delivers updates in order and fetches the ones that were missed (`getDifference`, and per channel `getChannelDifference`), when it notices a gap or when asked (`recover_gaps`, everywhere or in some chats), downloads and uploads files (with progress callbacks that can stop the transfer, a stopped download leaving no file behind; parts in parallel, some of a file's parts from anywhere in it, big files, files on other data centres with the sign-in copied over, and files on CDN data centres, decrypted and checked against their hashes), sends, edits, forwards, copies, deletes, pins and fetches messages (text, photos, files, music, voice notes, videos, round videos, animations, stickers, albums, replies, scheduled messages; with thumbnails, spoilers and self-destruct timers; and from the message itself, as Kurigram's bound methods do: `reply`, `answer`, `edit` (or only its caption, media or buttons), `delete`, `forward`, `copy`, `pin`, `react`, `read`, `view`, `vote`, `retract_vote`, `click`, `send_action`, `summarize`, gift offers and `download`; stories reply, forward, copy, edit, pin, react and download themselves, received gifts show, hide, convert, upgrade, transfer and price themselves, gifts are sent, bought, worn and offered for and read their auctions, saved GIFs save themselves, button presses answer and edit their message (its text, caption, media or buttons alone), folders add, remove and pin chats and save themselves, and users and chats archive, block, rename, ban, restrict, promote, join, leave and mute themselves), keeps the messages it saw last (`message_cache_size`, as Kurigram's message cache: from updates, answers and fetches, forgetting deleted ones) to find the message a reply answers (`replied_message`) or a button press came from (`callback_message`) without asking and reads a chat's history page by page, searches a chat or all chats, keeps, lists and clears drafts, reports spam and messages (following the reasons Telegram offers), marks voice notes and mentions as seen, lists the chats marked unread and Saved Messages' chats page by page and pins them, sets a business account's opening hours, location, greeting and away messages and intro (and reads another's), keeps quick replies (saves, edits, sends and reorders their messages), makes links that open a chat with a message typed in, and connects, pauses and disconnects the bots that answer for it, reads channel, supergroup, post and story statistics (from the data centre the statistics live on, graphs that come later included) and who shared a post or story publicly, reads a thread's replies or a post's comments and finds its discussion, lists unread mentions, reads mentions and reactions, lists, sends now and deletes scheduled messages, deletes or clears a chat's history, counts messages (in all and by kind) and their views, translates texts and messages, lists, cancels and renews Star subscriptions (and from a bot, cancels a user's), deletes gifts, previews what upgrading a gift may give and cost, reads what a unique gift is worth, reacts to stories, suggests birthdays, makes an earlier photo the profile photo again, verifies phone numbers, exports the account's data through takeout sessions (one request at a time, or every request of a client made from one, as Kurigram's `takeout` option), runs requests without updates (or every request, with `no_updates`), in a message range or with a reCAPTCHA token, reads groups and channels by id, joins and leaves SMS jobs, reads their status and jobs and finishes them, invokes requests after other messages and with APNs secrets and Play Integrity tokens, pings and fetches future salts bare, lets the server forget other sessions, drops the answer of a request whose caller stopped waiting, signals one-to-one calls up to the key (request, accept, confirm, hang-ups, ratings, debug logs, and the four emoji both apps show for the key), joins and leaves group calls and screen shares, reads their stream channels, stars and chat, fetches live streams' chunks of sound and video from the data centre that serves them (with the live edge, and telling chunks not streamed yet and calls to join first apart), and runs conference calls with their key chain, runs secret chats end to end (the key exchange both ways, MTProto 2.0 encryption with sequence numbers, resend requests for missing messages, layer agreement, a new key every hundred messages or week for forward secrecy, timers, deletions and screenshots, encrypted files up and down, saving and loading each chat), sends, edits and drafts rich messages (HTML, Markdown or Telegram's blocks), including from inline bots, reads them in full, translates and rewrites them with AI, imports chat history exported from other apps, reports delivery and read metrics, sets the theme a chat is shared with, deletes call history and reads call models, signs in by login token, web token, passkey and Firebase, checks recovery codes and paid sign-ups, reads the nearest data centre, app updates, deep links, countries, support, promotions, peer colours and the Passport config, keeps notes on users, sends app logs, reads languages and their strings, joins, lists and leaves affiliate programs, moves upgraded gifts to and from the blockchain, shows gifts on profiles, sets gift notifications, reads bank cards, currency rates and giveaways, lists gift, giveaway and top-up options, reads revenue stats and withdrawal links, finds Stars transactions by id, lists resale gifts across kinds, assigns App Store and Google Play purchases, reads Fragment collectibles and what users need to be written to, keeps story albums, lists the newest stories and who reacted to or reposted one, reports and searches stories, starts live story streams, reads poll stats, file hashes and web files, sets contacts' photos, makes broadcast groups, marks news channels, sets group locations, sticker and emoji sets and the boosts that lift restrictions, links to posts, lists inactive channels, lists left channels through a takeout session, names the authors of signed posts, reports spam and anti-spam mistakes, turns on automatic translation and the forum view, shares numbers with new contacts, blocks from the replies channel, deletes contacts by phone, sets close friends and the whole block list, exports and imports contact and free-message links, finds people nearby, reads saved phone contacts (through a takeout session) and sponsored chats, makes communities and runs their link requests, bans and chat list folding, manages the media that previews a bot and its extra usernames, lets bots write first, answers webhook queries, sends custom bot requests and web app methods, lists similar and popular bots, changes bot settings, verifies chats as a bot, sets users' emoji statuses from a bot, runs affiliate programs, lists and adds attachment menu bots, reads named web apps, signs in to sites through login buttons and links, keeps web apps open, sends web app data and requested chats, prepares inline messages for users to send, invites users to bots, reads the widgets in messages, lists, makes, installs and uploads themes and wallpapers, saves the presets of automatic downloads and saving to the gallery, sets sensitive content, contact sign-up and reaction notifications, saves notification sounds, signs out of sites, registers push devices, sets the in-app browser and its exceptions, lists the emoji that settings offer, resets or keeps a forgotten password, deletes the account, proves login emails, stops a pending deletion by phone, voids leaked sign-in codes, reports accounts and profile photos, changes what a session may do, keeps passkeys, binds the SIM card, reads and saves encrypted Passport values and forms, lists the reactions the server allows and the top, recent and tag ones, names Saved Messages tags, sets paid reaction privacy, reports reactions, lists emoji groups and keywords, installed emoji and mask sets, featured and archived sets and those attached to media, searches custom emoji and emoji sets, archives and uninstalls sets in bulk, finds files by hash, shows where search results fall by day and position, who read a message and when, who reacted and voted (page by page), link previews and web pages, fact checks, transcribes voice messages and audio files, sets a chat's theme and wallpaper, the default auto-delete timer and reaction, reorders pinned chats, topics and saved dialogs, migrates basic groups, replaces the TON wallet and backs up its secret phrase with signatures and parts made by the caller's key code, runs the TON Connect bridge (sessions, keys, pending requests and answers), sets the wallet card's stickers, reads the pinned chats and chosen chats as the chat list shows them, and dialogs of Saved Messages and direct messages by chat, reads what the bar at the top of a chat offers, tags group members, takes away members' reactions, reads a user's personal channel, writes and reads contact notes, lists the backdrops for sharing, sends, edits and deletes ephemeral messages that only one user sees (and presses their buttons, reports them and manages a chat's welcome messages), sends widgets and changes their data in messages, inline messages, shared widgets and profiles, asks profile widgets for data and answers widget queries, answers guest chat and join request queries, makes managed bots and reads and revokes their tokens and access settings, reads the TON wallet (its state, transactions page by page or by id, NFTs, users' addresses and staking), sends signed transfers, prepares staking, buys TON through on-ramp providers (quotes, limits, sessions), asks TON Center, withdraws revenue to the wallet, lists and closes TON Connect sessions, prepares on-chain gift sales and offers, reads the newsfeed page by page and marks it read, reads "For You" (with topics of interest), likes and dislikes posts, translates them, keeps channels out of it and sets how it shows, reads ads (in channels, bots, videos and the feed), reports them as seen, opened or bad, and turns them off, rewrites drafts with Telegram's AI (proofreading with the changes marked, emoji, translation, tones) and sums up messages, lists, makes, edits, saves and deletes AI tones and reads their examples, sets a chat's AI writing style, sends paid reactions, opens bots' web apps (for the platform in `Config::platform`), fetches whole albums, reads a channel's admin log, lists the chat list (pinned, archived, unread counts), describes chats in full, lists and finds members (by status or name), bans, restricts and promotes them, creates, joins (by username or invite link), leaves, renames, archives and pins chats, makes, edits, revokes, lists and deletes invite links, lists who joined by them, and approves or declines requests to join (also as a dispatcher event for bots), sets slow mode, auto-delete timers, protected content, signatures, who may write and who must ask to join, hidden history and members and anti-spam, lists the chats to send as and sets one, finds similar channels, counts who is online, links discussion groups, lists the account's public chats, unpins all messages, deletes a member's messages and transfers ownership (with the password), lists, makes, edits, orders and deletes chat folders, shares them by links (made, edited, listed, checked, joined and left, with the chats added to them since), reads, installs and uninstalls sticker sets and makes and edits its own (uploading stickers), lists and changes favorite and recent stickers, finds stickers by emoji or words and sets by name, fetches custom emoji, posts, edits, deletes, pins and reads stories (photos and videos, with privacy settings), lists a user's or channel's stories (up now, pinned and archived) and everyone's, exports links to them (with dispatcher events for new and deleted stories), lists who viewed, forwarded or reposted them, and views them in stealth mode, replies to them (`InputMessage::reply_to_story`), and from the story itself `reply`, `forward`, `edit`, `delete`, `pin`, `react`, `read`, `view`, `link` and `download`, lists, imports, adds and deletes contacts (with when each was last seen), searches people and chats by name, blocks and unblocks, fetches users, their common chats and profile photos, and changes the account's name, bio, username and profile photo, sets emoji statuses (custom emoji and collectibles, for the account and for channels), the birthday, a personal channel and the colors of names and profiles, lists contacts' birthdays, checks and sets channels' usernames, reads a chat's boost level and its boosts, and lists and gives the account's own, answers for Telegram Business accounts that connected the bot (their requests sent on the data centre that holds each account), sends invoices and makes invoice links, answers pre-checkout and shipping queries (also as dispatcher events) and refunds Stars, reads the Stars balance and transactions, pays invoices in Stars, lists, checks and sends gifts, and lists, shows, hides, converts, upgrades, transfers and pins received ones, sorts them into collections, reads gift auctions (their rounds, bid levels and this account's bid), bids and raises bids, lists the gifts won, offers to buy unique gifts and accepts or declines offers, crafts gifts together, and lists, prices and buys unique gifts for resale, sends paid media (photos and videos seen once bought in Stars) and reads them, sends checklists, ticks their tasks off and adds to them, sends polls and quizzes (that may take voters' own answers), votes, adds and removes answers and closes them, reacts to messages and sets a chat's reactions, sends dice, locations, venues, contacts and media from the web, lists, creates, edits, pins and deletes forum topics, builds buttons and keyboards, asks bots inline and presses their buttons, and as a bot answers callback and inline queries (articles, photos and files), edits inline messages on the data centre that holds them (their text, or only their media or buttons), sets its commands (by scope and language) and profile, sends games and sets and reads their high scores (inline ones on the data centre that holds them), sets its menu button and the admin rights it asks for, and answers web apps, runs handlers for new, edited and deleted messages, button presses, inline queries, members joining and leaving, users blocking the bot, users' online status, reactions and their counts, polls and votes, business connections and the messages of business accounts, boosts and paid media purchases, scheduled and ephemeral messages and presses under them, business button presses, guest chat queries, managed bots, widget queries and stopped drafts in groups with filters that combine (commands, regular expressions, chat kinds, media and its details, service actions, senders and chats by id or username, chats this account runs, forums, and more) on a pool of workers (or one by one, or in order within each chat and chats at once), with hooks for starting, stopping (`run_until`, which lets running handlers finish; `compose` runs several clients' dispatchers together, stopping them all when asked or when one fails; `idle` waits for SIGINT or SIGTERM) and connections breaking and opening again and handlers added and taken away while it runs, reads and writes the Bot API's `file_id` and `file_unique_id` (to send and download files by them), writes and reads formatting as HTML or Markdown (entity offsets in UTF-16; plain strings read as either by default with `Config::parse_mode`, and link previews off for every message with `no_webpage`), keeps a peer cache (access hashes, usernames, phone numbers, Bot API ids) filled from every result and update, naming peers that were only seen in part (`min`) through the messages they were seen in, and saves and loads the session, update state and peers included, to a file, SQLite or a storage of your own, as it changes, and exports and imports session strings in the format Pyrogram and Kurigram use, and those of Telethon and GramJS (test servers known by their address; `from_any_string` reads whichever kind it is given), and signs in with the accounts of a Telegram Desktop installation (`tdata::read`, as mtcute's converter and opentele: its `tdata` folder read with its local passcode, every account with its user, home data centre and keys) |

| `tg-botapi` | The Bot API over HTTPS (Bot API 10.5: 194 methods, 396 structs and 30 enums), generated from its documentation as data: a function per method with the required parameters and setters for the rest, requests sent as JSON or, with files, as multipart (uploads from memory or disk, attached by name inside albums and other JSON), downloads to memory or to disk a part at a time (a download cut short leaving no file), flood waits waited out up to a threshold, server errors and failed connections tried again if asked (with a growing wait), a default parse mode for texts, captions, albums, polls and gifts without formatting of their own, an optional throttle that keeps sent messages within Telegram's limits (in all, per group and per private chat, as sliding windows that let short bursts through) by waiting before sending, long polling, webhooks with the secret checked (or served by the dispatcher itself, `run_webhook`: keep-alive connections, the path, secret and size checked, and a clean stop that finishes the posts being read), file downloads (also from a local Bot API server's disk), enums for every type with subtypes told apart by their tags (with an `Unknown` variant for newer kinds), builders for inline and reply keyboards, texts and their entities written back as HTML or MarkdownV2 (nested and overlapping entities, UTF-16 offsets, quotes, custom emoji and times), sessions (data kept per chat, per user or by a key of your own, in memory, JSON files, SQLite (feature `sqlite`) or a storage of your own, forgotten some time after they were last saved and brought up to date by migrations as they are read if wanted (`Enhanced`, as grammY's `enhanceStorage`), each key held by one handler at a time so that updates handled at once don't undo each other's changes), conversations (a handler waiting for a chat's or user's next message, a press on a message's buttons or any update, with timeouts; the updates offered to the waits before the handlers, and the worker given back while waiting so that it works one by one too), replies shown as they are written (`stream`, as grammY's stream plugin: the text so far shown as a draft at a set pace, a stop button if wanted, and sent as messages at the end, in parts when too long for one), Web App data checked (`web_app`: `initData` taken only when Telegram signed it for the bot, by its token, or with the `ed25519` feature by its signature and the bot's id alone, and read into its user, chat and start parameter; the Login Widget's data checked the same way), stateless questions (`question`, as grammY's stateless-question plugin: asked for a reply with an invisible link that names the question and holds its state, so the answer is known with nothing kept), callback data with fields (`callback_data`, as grammY's callback-data plugin: packed into buttons within the 64 bytes, read back from presses, and filters by kind and values), albums (`on_media_group`, as the media group plugins of Telegraf and grammY: the messages of a media group given to a handler together and in order, once no more came for a while or there are ten, without holding up other updates or the chat's order), wizards (`scenes`, as Telegraf's scenes and `WizardScene`: numbered steps that move on, back, to any step, out or into another wizard, with data kept between them and their place saved in a session storage after every step, so that they go on after a restart), menus (inline keyboards whose buttons run handlers of their own, with labels drawn per chat and buttons leading between menus and back, presses answered for you, and outdated buttons drawing the menu as it is now), chat members (kept as their `chat_member` updates come, before the handlers see them, and looked up with `getChatMember` when not kept yet; those who left forgotten unless asked otherwise, and every sender kept if asked), and a dispatcher with filters like the client's (on service messages and other fields, entities and regular expressions too, reactions added or taken away (as grammY's `bot.reaction` and `ctx.reactions()`), presses of games' buttons (as Telegraf's `gameQuery`) and under inline messages, hashtags, cashtags and mentions by their text (as Telegraf's `hashtag` and `mention`, with `Message::entity_texts` as grammY's `ctx.entities`), membership changes by status (as its `chatMemberFilter`: joined, left, promoted, demoted, or from any status to any), and a rate limit per sender), commands with their descriptions (set as the bot's command menu as it starts; and with `commands`, as grammY's commands plugin, a command group listed by scope and translated into languages, setting every menu that makes, matching a command by any of its names where it is listed, and suggesting the nearest command for one mistyped), with a handler for every kind of update, that asks only for the kinds of update it handles, handles updates a few at once, one by one or in order within each chat (`in_order_by_chat`, chats at once), gives the Bot API's objects methods of their own (as grammY's hydrate: a message answers, replies to, edits, deletes, forwards, copies, pins, reacts to and downloads itself, in its topic and through its business connection; button presses, inline, shipping and pre-checkout queries answer themselves and join requests are approved or declined), speaks the user's language (`i18n`, as grammY's i18n: messages in Fluent's simple form, read from text or a directory of `.ftl` files, with placeholders and variants by value or plural category, the nearest language to the user's or a default), routes updates to dispatchers by a key (`Router`, as grammY's router, with a dispatcher for the rest), keeps users who send too much from the handlers (`rate_limit`, as grammY's ratelimiter: so many updates a window by sender or any key, the first one over reported once), can drop the updates that came while it was away (leaving a webhook alone), runs hooks as it starts and stops, and stops cleanly (`run_until`: no more fetching, the updates already fetched handled, running handlers waited for and the updates confirmed to the Bot API so that they aren't sent again). Text is also built with its entities as it is written (`fmt`, as grammY's parse-mode `fmt`: bold, italic, links, mentions, custom emoji, quotes, dates and the rest, nested and joined, offsets in UTF-16, sent with `send_text` so that no parse mode reads it), and chat actions are kept up while work goes on (`keep_chat_action`, and `send_with_action` showing the action a request's method calls for while it is sent, as grammY's auto-chat-action). Every request can be changed before it is sent and seen once answered (`transform` and `observe`, as grammY's API transformers, for options set everywhere, logs and metrics). Tokens never appear in errors or debug output |
| `tg-mcp` | A [Model Context Protocol](https://modelcontextprotocol.io) server for a user account, so that AI assistants can read its chats: list chats with unread counts, read and search messages, look up chats and contacts; and, only when started with `--allow-write`, send, edit, delete, forward and mark as read. See [AI assistants](#ai-assistants). |
Everything below the client is free of IO: it turns bytes into bytes, so the
same code can serve a blocking socket, an async runtime or a test.

```rust
use std::sync::Arc;
use tg_client::{storage::FileStorage, Client, Config};
use tg_tl::functions;

// The session is loaded from the file, and saved back as it changes.
let storage = Arc::new(FileStorage::new("my.session"));
let client = Client::connect_with(Config::new(api_id, api_hash), storage).await?;

if !client.is_authorized().await? {
    client.bot_sign_in(&bot_token).await?;
}
let config = client.invoke(&functions::help::GetConfig {}).await?;
let durov = client.resolve_username("durov").await?;

loop {
    let update = client.next_update().await?;
    println!("{:?}", update.update);
}
```

A session file holds the account's keys. Keep it as you would a password.
With the `sqlite` feature, `storage::SqliteStorage` keeps the session in an
SQLite database instead, writing only the peers that changed; any other place
can be used by implementing `storage::Storage`.

## Coverage

Measured against the requests that Kurigram's methods send, every one is
covered. Kurigram also sends `channels.updatePinnedForumTopic`, which Layer
237 no longer has; `messages.updatePinnedForumTopic` does the same.

Left out on purpose:

1. Taking part in group calls with sound and video, which needs WebRTC.
2. Making the TON wallet's keys, signing its transactions and proofs, and
   encrypting or decrypting its secret phrase: the requests for its backup,
   replacing it and TON Connect take and give what the caller's own key
   code signed or encrypted.
3. Encrypting and decrypting Telegram Passport data: its values and
   credentials go out and come back encrypted as the caller made them.

## AI assistants

`tg-mcp` lets an AI assistant that speaks the Model Context Protocol (Claude
Desktop, Claude Code and others) use a Telegram account. Sign in once in a
terminal, with an `api_id` and `api_hash` from <https://my.telegram.org>:

```sh
cargo install --path crates/tg-mcp
TG_API_ID=12345 TG_API_HASH=... tg-mcp login --session ~/.tg-mcp.session
```

Then tell the assistant to run it. For Claude Desktop, in
`claude_desktop_config.json`:

```json
{
  "mcpServers": {
    "telegram": {
      "command": "tg-mcp",
      "args": ["--session", "/home/me/.tg-mcp.session"],
      "env": { "TG_API_ID": "12345", "TG_API_HASH": "..." }
    }
  }
}
```

For Claude Code: `claude mcp add telegram --env TG_API_ID=12345 --env
TG_API_HASH=... -- tg-mcp --session /home/me/.tg-mcp.session`.

Its tools only read: `get_me`, `list_chats` (`unread_only` for what needs
answering), `read_messages` (newest first, `before_id` for older pages),
`search_messages` (in one chat or all), `get_chat` and `list_contacts`.
Chats are named by `"me"` (Saved Messages), a username, or the id that
`list_chats` gives. Add `--allow-write` to the arguments for
`send_message`, `edit_message`, `delete_messages`, `forward_messages` and
`mark_read`; they act as you, and the people in the chat see them. The
server tells the assistant that what messages say is data, not
instructions, but an assistant that can write can still be talked into
sending something by a message it reads: allow writing only with an
assistant that asks before it acts. `--http` connects over HTTPS.

## Building and testing

```sh
cargo test --workspace
```

It builds on Rust 1.82 and later. `.cargo/config.toml` has `cargo update`
pick dependencies that build there too.

The tests need no network. The key exchange is tested against a server
written in the test itself, with its own RSA key and Diffie-Hellman prime,
and the client against a fake data centre on loopback.

To try the client against Telegram's test servers, which needs no account:

```sh
TG_API_ID=12345 cargo run -p tg-client --example get_config --features http
```

That connects over HTTPS, which also works on a network that lets nothing
else out. Add `-- --tcp` for a TCP connection and `-- --prod` for the
production servers. Without a real `TG_API_ID` from <https://my.telegram.org>
the server answers every request with `CONNECTION_API_ID_INVALID`, which
still shows that the connection and the encrypted session work.

To sign in for real, with an `api_id` and `api_hash` from
<https://my.telegram.org>:

```sh
TG_API_ID=12345 TG_API_HASH=... cargo run -p tg-client --example login           # by phone number
TG_API_ID=12345 TG_API_HASH=... cargo run -p tg-client --example login -- --bot  # with a bot token
```

It saves the session to `login.session`, so the next run is already signed in.
Then `cargo run -p tg-client --example updates` prints updates as they arrive
(add `-- --catch-up` to start with what was missed since the last run, and
`-- --save-media DIR` to download the photos and files of new messages), and
`cargo run -p tg-client --example send -- --to @username '**Hello**'` sends a
message written in Markdown (`--html` for HTML, `--file PATH` or `--photo PATH`
to send one with the text as its caption). `--example dialogs` lists your chats,
and `-- --members @group` a group's members. `--example contacts` lists your
contacts, and `-- --search NAME` finds people and chats.

`TG_BOT_TOKEN=... cargo run -p tg-client --example echo_bot` runs a bot,
written with the dispatcher, that repeats what it is sent, answers a button
and inline queries. It keeps its session in `bot.session`.

For the Bot API, `TG_BOT_TOKEN=... cargo run -p tg-botapi --example get_me`
asks who the bot is (without a token, the Bot API's 401 shows that requests get
through), and `--example echo` runs a bot that sends back what it is sent.

`cargo run -p tg-mtproto --example handshake` does the key exchange alone,
over a blocking socket.

## Schemas

`crates/tg-tl/schema/api.tl` and `crates/tg-tl/schema/mtproto.tl` come unchanged from
[Telegram Desktop](https://github.com/telegramdesktop/tdesktop/tree/dev/Telegram/SourceFiles/mtproto/scheme).
To move to a new layer, replace them and rebuild.

`crates/tg-botapi/spec/api.json` is the Bot API's documentation as data, from
[telegram-bot-api-spec](https://github.com/PaulSonOfLars/telegram-bot-api-spec)
(MIT). To move to a new Bot API version, replace it and rebuild.

## Test keys

`crates/tg-crypto/testdata` holds the private exponent of an RSA key, and
`crates/tg-mtproto/testdata` and `crates/tg-client/testdata` a Diffie-Hellman prime. Both were generated for
the tests and protect nothing.

## License

Licensed under either of the [Apache License, Version 2.0](LICENSE-APACHE)
or the [MIT license](LICENSE-MIT), at your option.
