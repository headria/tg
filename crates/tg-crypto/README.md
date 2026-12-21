# tg-crypto: MTProto cryptography for Rust

The cryptography that Telegram's MTProto needs, without IO. Part of
[tg](https://github.com/headria/tg).

- AES-256 in IGE and CTR modes
- MTProto 2.0 message encryption, and 1.0 for binding temporary keys
- `RSA_PAD`, `pq` factorization and Diffie-Hellman checks
- SRP proofs for two-step verification passwords
- The file encryption of secret chats

It implements Telegram's protocol, and is not a general cryptography library. It has not
been audited.

## License

MIT or Apache-2.0, at your option. Not affiliated with Telegram.
