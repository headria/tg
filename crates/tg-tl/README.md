# tg-tl: Telegram API types for Rust

Every type and function of the Telegram API (**layer 237**), with its binary serialization,
generated from the official schema at build time. Part of
[tg](https://github.com/headria/tg).

| Module | Holds |
|---|---|
| `types` | A struct for each constructor |
| `enums` | An enum for each type, over its constructors |
| `functions` | A struct for each request, with its response type |
| `mtproto` | The protocol's own types |
| `secret` | The end-to-end schema of secret chats (layer 144) |

```rust
use tg_tl::{functions, Serializable};

let bytes = functions::help::GetConfig {}.to_bytes();
assert_eq!(bytes.len(), 4); // a request without parameters is only its id
```

To send requests, use [tg-client](https://github.com/headria/tg/tree/main/crates/tg-client).

## License

MIT or Apache-2.0, at your option. Not affiliated with Telegram.
