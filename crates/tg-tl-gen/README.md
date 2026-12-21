# tg-tl-gen: TL to Rust code generator

Generates Rust types and their serialization from a Telegram **Type Language (TL)** schema.
[tg-tl](https://github.com/headria/tg/tree/main/crates/tg-tl) runs it from its build script.
Part of [tg](https://github.com/headria/tg).

The output has three modules: `types` (a struct for each constructor), `enums` (an enum for
each type) and `functions` (a struct for each request, implementing `RemoteCall`).

## License

MIT or Apache-2.0, at your option. Not affiliated with Telegram.
