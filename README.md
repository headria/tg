# tg

A Telegram library in Rust. The goal is one library for the three ways of
talking to Telegram: raw MTProto, the client API for user accounts, and the
Bot API, with feature parity with [Kurigram](https://github.com/kurigram-org/kurigram).

It is at an early stage. The protocol foundation is here, and there is no
client yet.

## What works

| Crate | Contents |
|---|---|
| `tg-tl-parser` | Parser for Telegram's TL schema files |
| `tg-tl-gen` | Generates Rust types and their serialization from a schema |
| `tg-tl` | The generated API (layer 237: 2,702 structs, 689 enums, 913 functions) and the serialization traits |
| `tg-crypto` | AES-256-IGE, MTProto 2.0 message encryption, `RSA_PAD`, `pq` factorization, Diffie-Hellman checks |
| `tg-mtproto` | Transports (abridged, intermediate, full), the key exchange, the encrypted message envelope, and the session state machine (containers, acknowledgements, RPC results and errors, gzip, salt and bad-message recovery) |

Everything below the client is free of IO: it turns bytes into bytes, so the
same code can serve a blocking socket, an async runtime or a test.

## What is next

1. The rest of the session layer: the time window on message ids, answers to
   the server's state requests, keep-alive pings, gzip for large requests.
2. An async client: connections per data centre, `invokeWithLayer` and
   `initConnection`, migration between data centres, flood waits.
3. Login for users and bots, 2FA (SRP), session storage.
4. Updates with gap recovery, files, then the high-level methods and types.
5. The Bot API surface, over MTProto and over HTTPS.

## Building and testing

```sh
cargo test --workspace
```

The tests need no network. The key exchange is tested against a server
written in the test itself, with its own RSA key and Diffie-Hellman prime.

To try the key exchange and a few encrypted requests against Telegram's test
server, which needs no account:

```sh
cargo run -p tg-mtproto --example handshake
```

Add `-- --https` on a network that only lets HTTPS out.

## Schemas

`schema/api.tl` and `schema/mtproto.tl` come unchanged from
[Telegram Desktop](https://github.com/telegramdesktop/tdesktop/tree/dev/Telegram/SourceFiles/mtproto/scheme).
To move to a new layer, replace them and rebuild.

## Test keys

`crates/tg-crypto/testdata` holds the private exponent of an RSA key, and
`crates/tg-mtproto/testdata` a Diffie-Hellman prime. Both were generated for
the tests and protect nothing.
