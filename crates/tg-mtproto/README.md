# tg-mtproto: MTProto 2.0 for Rust

Telegram's MTProto 2.0 protocol **without IO**: bytes in, bytes out, so it runs under any
async runtime, a blocking socket or a test. Part of [tg](https://github.com/headria/tg); to
just use Telegram, take [tg-client](https://github.com/headria/tg/tree/main/crates/tg-client).

| Module | Does |
|---|---|
| `transport` | Frames packets: abridged, intermediate, padded, full, obfuscated |
| `fake_tls` | The imitation TLS of MTProxy `ee` secrets |
| `authentication` | The key exchange, as four steps |
| `bind` | Temporary keys, for perfect forward secrecy |
| `session` | Encrypts and decrypts messages |
| `mtp` | Containers, acknowledgements, results, salts and recovery |

`cargo run -p tg-mtproto --example handshake` makes a key with Telegram's test servers over
a [blocking socket](https://github.com/headria/tg/blob/main/crates/tg-mtproto/examples/handshake.rs),
without an account.

## License

MIT or Apache-2.0, at your option. Not affiliated with Telegram.
