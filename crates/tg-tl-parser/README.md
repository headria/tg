# tg-tl-parser: TL schema parser for Rust

Parses Telegram's **Type Language (TL)** schema files into definitions. Part of
[tg](https://github.com/headria/tg).

```text
inputPeerUser#dde8a54c user_id:long access_hash:long = InputPeer;
```

To get Rust code from them, use
[tg-tl-gen](https://github.com/headria/tg/tree/main/crates/tg-tl-gen).

## License

MIT or Apache-2.0, at your option. Not affiliated with Telegram.
