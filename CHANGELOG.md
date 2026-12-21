# Changelog

All notable changes to the crates of this workspace. They share one
version.

## 0.1.0 (2026-12-21)

The first release.

- `tg-tl-parser`, `tg-tl-gen` and `tg-tl`: Telegram's TL schemas (layer
  237, MTProto and secret chats) parsed and generated into Rust types
  with their serialization.
- `tg-crypto`: what MTProto 2.0 needs (AES-IGE and CTR, RSA padding,
  Diffie-Hellman checks, SRP for two-step verification).
- `tg-mtproto`: the protocol without IO: transports (abridged,
  intermediate, padded, full, obfuscated, MTProxy fake-TLS), the key
  exchange and encrypted sessions, with perfect forward secrecy.
- `tg-client`: an async client for user accounts and bots, with what
  Kurigram offers and more: sign-in, updates in order with gap recovery,
  peer cache, files, messages, chats, stories, payments, business
  accounts, secret chats, call signalling, a dispatcher with filters,
  bound methods on its types, and session strings of Pyrogram, Telethon
  and GramJS read and written, and Telegram Desktop's accounts read from
  its `tdata` folder.
- `tg-bot`: the Bot API 10.5 over HTTPS, every type and method
  generated from its documentation, with long polling, webhooks, a
  dispatcher, and plugins in the manner of grammY and Telegraf
  (sessions, conversations, menus, scenes, commands, i18n, rate limits,
  throttling, hydration, files, formatting, chat actions, albums,
  callback data, stateless questions, streamed replies, Web App and Login Widget data checks and more).
- `tg-mcp`: a Model Context Protocol server for a user account, for AI
  assistants: chats, messages, search, chat details and contacts to read,
  and sending, editing, deleting, forwarding and marking as read when
  started with `--allow-write`.
- Builds on Rust 1.82 and later.
