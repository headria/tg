//! Generates the API and protocol types from the schema files in `schema/`.

use std::path::{Path, PathBuf};
use std::{env, fs};

use tg_tl_gen::{generate, Config};
use tg_tl_parser::parse_schema;

fn main() {
    let manifest = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap());
    let schema_dir = manifest.join("../../schema");
    let out_dir = PathBuf::from(env::var_os("OUT_DIR").unwrap());

    build(
        &schema_dir.join("api.tl"),
        &out_dir.join("api.rs"),
        "crate",
        false,
        true,
    );
    build(
        &schema_dir.join("mtproto.tl"),
        &out_dir.join("mtproto.rs"),
        "crate::mtproto",
        true,
        false,
    );
    build(
        &schema_dir.join("secret.tl"),
        &out_dir.join("secret.rs"),
        "crate::secret",
        false,
        false,
    );
}

fn build(input: &Path, output: &Path, root: &str, string_as_bytes: bool, with_layer: bool) {
    println!("cargo:rerun-if-changed={}", input.display());
    let text = fs::read_to_string(input).unwrap_or_else(|e| panic!("cannot read {}: {e}", input.display()));
    let schema = parse_schema(&text).unwrap_or_else(|e| panic!("{}: {e}", input.display()));
    let config = Config {
        root: root.to_string(),
        string_as_bytes,
        layer: if with_layer {
            Some(
                schema
                    .layer
                    .unwrap_or_else(|| panic!("{} has no `// LAYER n` comment", input.display())),
            )
        } else {
            None
        },
        // The protocol's own types hold no peers.
        peers: if with_layer {
            vec![("User".into(), "user".into()), ("Chat".into(), "chat".into())]
        } else {
            Vec::new()
        },
        // Messages name the peers they mention, which `min` peers are
        // reached through.
        watched: if with_layer {
            vec![("Message".into(), "message".into())]
        } else {
            Vec::new()
        },
    };
    fs::write(output, generate(&schema.definitions, &config)).unwrap();
}
