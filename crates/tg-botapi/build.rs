//! Generates the Bot API's types and methods from `spec/api.json`.
//!
//! The spec lists each type's fields and each method's parameters with
//! their types as the Bot API's documentation writes them ("Integer",
//! "Array of PhotoSize", "Integer or String" as two types). A type with
//! subtypes, such as `ChatMember`, becomes an enum, told apart by the field
//! that each subtype documents as "always “creator”" or "must be photo".

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt::Write as _;
use std::path::Path;

use serde_json::Value;

#[derive(Debug, Clone)]
struct Field {
    name: String,
    types: Vec<String>,
    required: bool,
    description: String,
}

#[derive(Debug, Clone)]
struct Item {
    name: String,
    description: Vec<String>,
    fields: Vec<Field>,
    subtypes: Vec<String>,
    returns: Vec<String>,
}

/// What a field is, in Rust.
#[derive(Debug, Clone, PartialEq)]
enum Ty {
    Int,
    Float,
    Bool,
    Str,
    ChatId,
    InputFile,
    ReplyMarkup,
    MessageOrTrue,
    Named(String),
    Vec(Box<Ty>),
}

/// How an enum's variants are told apart.
#[derive(Debug, Clone)]
enum Kind {
    /// By a string field.
    Tagged(String),
    /// `Message` or `InaccessibleMessage`, by a `date` of 0.
    MaybeInaccessible,
    /// A string, an array, or a tagged object.
    RichText(String),
    /// By which fields are there: the first variant, most required fields
    /// first, that has all of its own.
    Untagged,
}

#[derive(Debug, Clone)]
struct Variant {
    name: String,
    ty: String,
    tag: Option<String>,
    /// For a tag that two variants share: a field only this one has.
    guard: Option<String>,
}

#[derive(Debug, Clone)]
struct Group {
    name: String,
    description: Vec<String>,
    kind: Kind,
    variants: Vec<Variant>,
}

fn items(value: &Value) -> BTreeMap<String, Item> {
    let strings = |value: &Value| -> Vec<String> {
        value
            .as_array()
            .map(|list| list.iter().map(|v| v.as_str().unwrap().to_owned()).collect())
            .unwrap_or_default()
    };
    value
        .as_object()
        .unwrap()
        .iter()
        .map(|(name, item)| {
            let fields = item["fields"]
                .as_array()
                .map(|fields| {
                    fields
                        .iter()
                        .map(|field| Field {
                            name: field["name"].as_str().unwrap().to_owned(),
                            types: strings(&field["types"]),
                            required: field["required"].as_bool().unwrap(),
                            description: field["description"].as_str().unwrap().to_owned(),
                        })
                        .collect()
                })
                .unwrap_or_default();
            let item = Item {
                name: name.clone(),
                description: strings(&item["description"]),
                fields,
                subtypes: strings(&item["subtypes"]),
                returns: strings(&item["returns"]),
            };
            (name.clone(), item)
        })
        .collect()
}

/// The value that "always “x”" or "must be x" names, if the text says one.
fn tag_in(description: &str) -> Option<String> {
    let lower = description.to_lowercase();
    for marker in ["always ", "must be "] {
        let Some(at) = lower.find(marker) else { continue };
        let rest = &description[at + marker.len()..];
        let rest = rest.trim_start_matches(['“', '"', '‘', '\'']);
        let tag: String = rest
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
            .collect();
        if !tag.is_empty() && !tag.chars().all(|c| c.is_ascii_digit()) && tag != "one" {
            return Some(tag);
        }
    }
    None
}

fn pascal(name: &str) -> String {
    let mut out = String::new();
    let mut upper = true;
    for c in name.chars() {
        if c == '_' {
            upper = true;
        } else if upper {
            out.extend(c.to_uppercase());
            upper = false;
        } else {
            out.push(c);
        }
    }
    out
}

fn snake(name: &str) -> String {
    let mut out = String::new();
    for (i, c) in name.chars().enumerate() {
        if c.is_ascii_uppercase() {
            if i > 0 {
                out.push('_');
            }
            out.push(c.to_ascii_lowercase());
        } else {
            out.push(c);
        }
    }
    out
}

fn field_name(name: &str) -> String {
    match name {
        "type" => "kind".into(),
        other => other.into(),
    }
}

/// Splits `PascalCase` into its words.
fn words(name: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for c in name.chars() {
        if c.is_ascii_uppercase() || out.is_empty() {
            out.push(c.to_string());
        } else {
            out.last_mut().unwrap().push(c);
        }
    }
    out
}

/// Variant names: what is left of each subtype's name after the words
/// that all of them start with.
fn variant_names(subtypes: &[String]) -> Vec<String> {
    let split: Vec<Vec<String>> = subtypes.iter().map(|s| words(s)).collect();
    let mut common = 0;
    'outer: while let Some(word) = split[0].get(common) {
        for other in &split {
            if other.get(common) != Some(word) || other.len() == common + 1 {
                break 'outer;
            }
        }
        common += 1;
    }
    let mut suffix = 0;
    'suffix: while let Some(word) = split[0].len().checked_sub(suffix + 1).map(|i| &split[0][i]) {
        for other in &split {
            // Something must be left of each, between prefix and suffix.
            if other.len() <= common + suffix + 1 || &other[other.len() - suffix - 1] != word {
                break 'suffix;
            }
        }
        suffix += 1;
    }
    let names: Vec<String> = split.iter().map(|w| w[common..w.len() - suffix].concat()).collect();
    let unique: HashSet<&String> = names.iter().collect();
    if subtypes.len() > 1 && unique.len() == names.len() {
        names
    } else {
        subtypes.to_vec()
    }
}

struct Gen {
    types: BTreeMap<String, Item>,
    methods: BTreeMap<String, Item>,
    groups: BTreeMap<String, Group>,
    /// Each tagged struct's tag field and value.
    tags: HashMap<String, (String, String)>,
    /// Edges that put one type inside another without indirection.
    edges: HashMap<String, BTreeSet<String>>,
    /// Types that requests carry, which get setters.
    inputs: HashSet<String>,
    /// Enum variants kept in a box for their size: (enum, struct).
    boxed_variants: HashSet<(String, String)>,
}

/// Fields and variants bigger than this are boxed, so that a `Message`,
/// which has a field for everything a message can be, stays small enough to
/// build on the stack.
const INLINE_LIMIT: usize = 192;

/// Roughly how big a type is in memory, boxing what is too big inside it.
fn shrink(
    name: &str,
    slots: &mut BTreeMap<String, Vec<Slot>>,
    gen: &mut Gen,
    sizes: &mut HashMap<String, usize>,
) -> usize {
    if let Some(size) = sizes.get(name) {
        return *size;
    }
    if let Some(list) = slots.get(name) {
        let fields: Vec<(usize, Ty, bool, bool)> = list
            .iter()
            .enumerate()
            .map(|(i, slot)| {
                (
                    i,
                    slot.ty.clone(),
                    slot.boxed,
                    !slot.required && !slot.plain_optional(false),
                )
            })
            .collect();
        let mut total = 0;
        for (i, ty, boxed, optional) in fields {
            if boxed {
                total += 8;
                continue;
            }
            let mut size = ty_size(&ty, slots, gen, sizes);
            if matches!(ty, Ty::Named(_)) && size > INLINE_LIMIT {
                slots.get_mut(name).unwrap()[i].boxed = true;
                size = 8;
            } else if optional {
                size += 8;
            }
            total += size;
        }
        sizes.insert(name.to_owned(), total);
        return total;
    }
    if let Some(group) = gen.groups.get(name).cloned() {
        let mut largest = 0;
        for variant in &group.variants {
            if variant.ty == "String" || !slots.contains_key(&variant.ty) {
                continue;
            }
            let mut size = shrink(&variant.ty, slots, gen, sizes);
            if size > INLINE_LIMIT {
                gen.boxed_variants.insert((group.name.clone(), variant.ty.clone()));
                size = 8;
            }
            largest = largest.max(size);
        }
        // Room for the Unknown variant's value, and the discriminant.
        let total = largest.max(32) + 8;
        sizes.insert(name.to_owned(), total);
        return total;
    }
    panic!("no type {name}");
}

fn ty_size(
    ty: &Ty,
    slots: &mut BTreeMap<String, Vec<Slot>>,
    gen: &mut Gen,
    sizes: &mut HashMap<String, usize>,
) -> usize {
    match ty {
        Ty::Int | Ty::Float | Ty::Bool => 8,
        Ty::Str | Ty::Vec(_) => 24,
        Ty::ChatId => 32,
        Ty::InputFile => 56,
        Ty::MessageOrTrue => 8,
        Ty::ReplyMarkup => MARKUPS
            .iter()
            .map(|markup| shrink(markup, slots, gen, sizes))
            .max()
            .unwrap(),
        Ty::Named(name) => shrink(name, slots, gen, sizes),
    }
}

const MARKUPS: [&str; 4] = [
    "InlineKeyboardMarkup",
    "ReplyKeyboardMarkup",
    "ReplyKeyboardRemove",
    "ForceReply",
];

impl Gen {
    fn resolve(&mut self, owner: &str, field: &Field) -> Ty {
        let types = &field.types;
        if types.iter().any(|t| t == "InputFile") || field.description.contains("attach://") {
            return Ty::InputFile;
        }
        if types.len() == 1 {
            return self.single(&types[0]);
        }
        let set: BTreeSet<&str> = types.iter().map(String::as_str).collect();
        if set == BTreeSet::from(["Integer", "String"]) {
            return Ty::ChatId;
        }
        if set == BTreeSet::from(MARKUPS) {
            return Ty::ReplyMarkup;
        }
        if types.iter().all(|t| t.starts_with("Array of ")) {
            let inner: Vec<String> = types.iter().map(|t| t["Array of ".len()..].to_owned()).collect();
            let inner = Field {
                types: inner,
                ..field.clone()
            };
            return Ty::Vec(Box::new(self.resolve(owner, &inner)));
        }
        // Several types: the enum that has them all, or a new one.
        let parent = self
            .groups
            .values()
            .filter(|group| types.iter().all(|t| group.variants.iter().any(|v| &v.ty == t)))
            .min_by_key(|group| group.variants.len())
            .map(|group| group.name.clone());
        if let Some(parent) = parent {
            return Ty::Named(parent);
        }
        let name = format!("{}{}", owner, pascal(&field.name));
        let group = self.group(
            &name,
            vec![format!("One of the types that `{owner}.{}` takes.", field.name)],
            types,
        );
        self.groups.insert(name.clone(), group);
        Ty::Named(name)
    }

    fn single(&self, name: &str) -> Ty {
        if let Some(inner) = name.strip_prefix("Array of ") {
            return Ty::Vec(Box::new(self.single(inner)));
        }
        match name {
            "Integer" => Ty::Int,
            "Float" => Ty::Float,
            "Boolean" | "True" => Ty::Bool,
            "String" => Ty::Str,
            "InputFile" => Ty::InputFile,
            other => {
                assert!(self.types.contains_key(other), "unknown type {other}");
                Ty::Named(other.to_owned())
            }
        }
    }

    fn group(&self, name: &str, description: Vec<String>, subtypes: &[String]) -> Group {
        let structs: Vec<String> = subtypes
            .iter()
            .filter(|s| self.types.contains_key(*s))
            .cloned()
            .collect();
        let names = variant_names(&structs);
        // The field that every subtype documents a value for.
        let tag_field = self.types[&structs[0]]
            .fields
            .iter()
            .filter(|f| f.types == ["String"])
            .map(|f| f.name.clone())
            .find(|candidate| {
                structs.iter().all(|s| {
                    self.types[s]
                        .fields
                        .iter()
                        .any(|f| &f.name == candidate && tag_in(&f.description).is_some())
                })
            });
        let mut variants: Vec<Variant> = structs
            .iter()
            .zip(&names)
            .map(|(ty, variant)| Variant {
                name: variant.clone(),
                ty: ty.clone(),
                tag: tag_field.as_ref().map(|field| {
                    let field = self.types[ty].fields.iter().find(|f| &f.name == field).unwrap();
                    tag_in(&field.description).unwrap()
                }),
                guard: None,
            })
            .collect();
        // Two variants with one tag: tell them apart by a field.
        for i in 0..variants.len() {
            let shared = variants.iter().filter(|v| v.tag == variants[i].tag).count() > 1;
            if !shared || variants[i].tag.is_none() {
                continue;
            }
            let others: Vec<&Variant> = variants
                .iter()
                .filter(|v| v.tag == variants[i].tag && v.ty != variants[i].ty)
                .collect();
            let guard = self.types[&variants[i].ty]
                .fields
                .iter()
                .filter(|f| f.required)
                .map(|f| f.name.clone())
                .find(|name| {
                    others
                        .iter()
                        .all(|other| !self.types[&other.ty].fields.iter().any(|f| &f.name == name))
                })
                .unwrap_or_else(|| panic!("nothing tells {} apart", variants[i].ty));
            variants[i].guard = Some(guard);
        }
        let kind = if name == "MaybeInaccessibleMessage" {
            Kind::MaybeInaccessible
        } else if name == "RichText" {
            Kind::RichText(tag_field.expect("RichText's tag"))
        } else {
            tag_field.map_or(Kind::Untagged, Kind::Tagged)
        };
        Group {
            name: name.to_owned(),
            description,
            kind,
            variants,
        }
    }

    fn reaches(&self, from: &str, to: &str) -> bool {
        let mut seen = HashSet::new();
        let mut stack = vec![from.to_owned()];
        while let Some(at) = stack.pop() {
            if at == to {
                return true;
            }
            if seen.insert(at.clone()) {
                stack.extend(self.edges.get(&at).into_iter().flatten().cloned());
            }
        }
        false
    }
}

fn render(ty: &Ty) -> String {
    match ty {
        Ty::Int => "i64".into(),
        Ty::Float => "f64".into(),
        Ty::Bool => "bool".into(),
        Ty::Str => "String".into(),
        Ty::ChatId => "ChatId".into(),
        Ty::InputFile => "InputFile".into(),
        Ty::ReplyMarkup => "ReplyMarkup".into(),
        Ty::MessageOrTrue => "MessageOrTrue".into(),
        Ty::Named(name) => name.clone(),
        Ty::Vec(inner) => format!("Vec<{}>", render(inner)),
    }
}

fn docs(out: &mut String, indent: &str, lines: &[String]) {
    for (i, line) in lines.iter().enumerate() {
        if i > 0 {
            writeln!(out, "{indent}///").unwrap();
        }
        for part in line.lines() {
            let part = part.replace('\t', " ");
            writeln!(out, "{indent}/// {}", part.trim_end()).unwrap();
        }
    }
}

/// How a constructor or setter takes a value of this type, and how it is
/// turned into the field's.
fn param(ty: &Ty, boxed: bool) -> (String, &'static str) {
    let group = matches!(ty, Ty::Named(name) if ENUMS.get().is_some_and(|enums| enums.contains(name)));
    match ty {
        Ty::Str | Ty::ChatId | Ty::InputFile | Ty::ReplyMarkup => (format!("impl Into<{}>", render(ty)), "into"),
        // Any of an enum's variants.
        _ if group && boxed => (format!("impl Into<{}>", render(ty)), "box into"),
        _ if group => (format!("impl Into<{}>", render(ty)), "into"),
        _ if boxed => (render(ty), "box"),
        _ => (render(ty), ""),
    }
}

/// The names of the enums, for [`param`].
static ENUMS: std::sync::OnceLock<HashSet<String>> = std::sync::OnceLock::new();

fn convert(value: &str, how: &str) -> String {
    match how {
        "into" => format!("{value}.into()"),
        "box" => format!("Box::new({value})"),
        "box into" => format!("Box::new({value}.into())"),
        _ => value.to_owned(),
    }
}

struct Slot {
    name: String,
    wire: String,
    ty: Ty,
    boxed: bool,
    required: bool,
    /// Positional although the spec makes it optional.
    positional: bool,
    description: String,
    /// `True` fields that must be sent: always true.
    always_true: bool,
}

impl Slot {
    /// The field's type in the struct. For response types, optional bools
    /// and lists are plain, defaulting to false and empty.
    fn rendered(&self, request: bool) -> String {
        let inner = if self.boxed {
            format!("Box<{}>", render(&self.ty))
        } else {
            render(&self.ty)
        };
        if self.required || self.plain_optional(request) {
            inner
        } else {
            format!("Option<{inner}>")
        }
    }

    fn plain_optional(&self, request: bool) -> bool {
        !self.required && !request && matches!(self.ty, Ty::Bool | Ty::Vec(_))
    }
}

fn main() {
    let spec_path = Path::new("spec/api.json");
    println!("cargo:rerun-if-changed=spec/api.json");
    println!("cargo:rerun-if-changed=build.rs");
    let spec: Value = serde_json::from_str(&std::fs::read_to_string(spec_path).unwrap()).unwrap();
    let mut gen = Gen {
        types: items(&spec["types"]),
        methods: items(&spec["methods"]),
        groups: BTreeMap::new(),
        tags: HashMap::new(),
        edges: HashMap::new(),
        inputs: HashSet::new(),
        boxed_variants: HashSet::new(),
    };

    // Enums for the types with subtypes.
    let parents: Vec<Item> = gen.types.values().filter(|t| !t.subtypes.is_empty()).cloned().collect();
    for parent in &parents {
        let group = gen.group(&parent.name, parent.description.clone(), &parent.subtypes);
        gen.groups.insert(parent.name.clone(), group);
    }

    // Every field's type; this adds enums for unnamed unions.
    let mut slots: BTreeMap<String, Vec<Slot>> = BTreeMap::new();
    let mut method_slots: BTreeMap<String, Vec<Slot>> = BTreeMap::new();
    let structs: Vec<Item> = gen
        .types
        .values()
        .filter(|t| t.subtypes.is_empty() && t.name != "InputFile")
        .cloned()
        .collect();
    for item in &structs {
        let mut list = Vec::new();
        for field in &item.fields {
            let ty = gen.resolve(&item.name, field);
            list.push(Slot {
                name: field_name(&field.name),
                wire: field.name.clone(),
                ty,
                boxed: false,
                required: field.required,
                positional: false,
                description: field.description.clone(),
                always_true: always_true(field),
            });
        }
        slots.insert(item.name.clone(), list);
    }
    let methods: Vec<Item> = gen.methods.values().cloned().collect();
    for method in &methods {
        let mut list = Vec::new();
        for field in &method.fields {
            let ty = gen.resolve(&pascal(&method.name), field);
            // Optional only for a rarer kind of call: ephemeral replies, and
            // rich messages in place of text.
            let positional = !field.required
                && ((field.name == "chat_id"
                    && field
                        .description
                        .contains("required unless the message is sent as an ephemeral reply"))
                    || (field.name == "text" && field.description.contains("required if rich_message")));
            list.push(Slot {
                name: field_name(&field.name),
                wire: field.name.clone(),
                ty,
                boxed: false,
                required: field.required,
                positional,
                description: field.description.clone(),
                always_true: always_true(field),
            });
        }
        method_slots.insert(method.name.clone(), list);
    }

    // Tags, taken out of the structs and written by the enums.
    for group in gen.groups.values() {
        let field = match &group.kind {
            Kind::Tagged(field) | Kind::RichText(field) => field,
            Kind::MaybeInaccessible | Kind::Untagged => continue,
        };
        for variant in &group.variants {
            let tag = (field.clone(), variant.tag.clone().unwrap());
            if let Some(old) = gen.tags.insert(variant.ty.clone(), tag.clone()) {
                assert_eq!(old, tag, "{} has two tags", variant.ty);
            }
        }
    }

    // What sits inside what, to box what would be infinitely large.
    let named = |ty: &Ty| match ty {
        Ty::Named(name) => Some(name.clone()),
        _ => None,
    };
    for (owner, list) in &slots {
        let edges = list.iter().filter_map(|slot| named(&slot.ty)).collect();
        gen.edges.insert(owner.clone(), edges);
    }
    for group in gen.groups.values() {
        let mut edges: BTreeSet<String> = group.variants.iter().map(|v| v.ty.clone()).collect();
        if matches!(group.kind, Kind::RichText(_)) {
            edges.remove("String");
        }
        gen.edges.insert(group.name.clone(), edges);
    }
    for (owner, list) in slots.iter_mut() {
        for slot in list.iter_mut() {
            if let Ty::Named(target) = &slot.ty {
                slot.boxed = gen.reaches(target, owner);
            }
        }
    }
    let mut sizes = HashMap::new();
    let names: Vec<String> = slots.keys().chain(gen.groups.keys()).cloned().collect();
    for name in names {
        shrink(&name, &mut slots, &mut gen, &mut sizes);
    }

    // The types that requests carry.
    let mut stack: Vec<String> = method_slots
        .values()
        .flatten()
        .flat_map(|slot| names_in(&slot.ty))
        .collect();
    while let Some(name) = stack.pop() {
        if !gen.inputs.insert(name.clone()) {
            continue;
        }
        if let Some(list) = slots.get(&name) {
            stack.extend(list.iter().flat_map(|slot| names_in(&slot.ty)));
        }
        if let Some(group) = gen.groups.get(&name) {
            stack.extend(group.variants.iter().map(|v| v.ty.clone()));
        }
    }

    ENUMS.set(gen.groups.keys().cloned().collect()).unwrap();
    let out_dir = std::env::var("OUT_DIR").unwrap();
    let version = spec["version"].as_str().unwrap_or("unknown");
    std::fs::write(Path::new(&out_dir).join("types.rs"), types_rs(&gen, &slots)).unwrap();
    std::fs::write(
        Path::new(&out_dir).join("methods.rs"),
        methods_rs(&gen, &method_slots, version),
    )
    .unwrap();
}

/// A field that can only be `True`, which the spec writes as Boolean.
fn always_true(field: &Field) -> bool {
    field.required && matches!(field.name.as_str(), "remove_keyboard" | "force_reply")
}

fn names_in(ty: &Ty) -> Vec<String> {
    match ty {
        Ty::Named(name) => vec![name.clone()],
        Ty::Vec(inner) => names_in(inner),
        Ty::ReplyMarkup => MARKUPS.iter().map(|name| (*name).to_owned()).collect(),
        _ => Vec::new(),
    }
}

fn types_rs(gen: &Gen, slots: &BTreeMap<String, Vec<Slot>>) -> String {
    let mut out = String::new();
    for (name, list) in slots {
        let item = &gen.types[name];
        let tag = gen.tags.get(name);
        let list: Vec<&Slot> = list
            .iter()
            .filter(|slot| tag.map_or(true, |(field, _)| &slot.wire != field))
            .collect();
        docs(&mut out, "", &item.description);
        let derives = if tag.is_some() {
            "Debug, Clone, PartialEq, Deserialize"
        } else {
            "Debug, Clone, PartialEq, Serialize, Deserialize"
        };
        writeln!(out, "#[derive({derives})]").unwrap();
        writeln!(out, "pub struct {name} {{").unwrap();
        for slot in &list {
            docs(&mut out, "    ", std::slice::from_ref(&slot.description));
            let mut attrs = Vec::new();
            if slot.name != slot.wire {
                attrs.push(format!("rename = \"{}\"", slot.wire));
            }
            if slot.plain_optional(false) {
                attrs.push("default".into());
                let skip = if slot.ty == Ty::Bool {
                    "crate::types::is_false"
                } else {
                    "Vec::is_empty"
                };
                attrs.push(format!("skip_serializing_if = \"{skip}\""));
            } else if !slot.required {
                attrs.push("skip_serializing_if = \"Option::is_none\"".into());
            } else if slot.ty == Ty::Bool {
                // A flag that is false may be left out.
                attrs.push("default".into());
            }
            if !attrs.is_empty() {
                writeln!(out, "    #[serde({})]", attrs.join(", ")).unwrap();
            }
            writeln!(out, "    pub {}: {},", slot.name, slot.rendered(false)).unwrap();
        }
        writeln!(out, "}}\n").unwrap();
        constructor(&mut out, name, &list, false, gen.inputs.contains(name));

        if name == "Update" {
            let kinds: Vec<String> = list
                .iter()
                .filter(|slot| slot.wire != "update_id")
                .map(|slot| format!("\"{}\"", slot.wire))
                .collect();
            writeln!(
                out,
                "impl Update {{\n    /// Every kind of update, as `allowed_updates` names them.\n    pub const KINDS: &'static [&'static str] = &[{}];\n}}\n",
                kinds.join(", ")
            )
            .unwrap();
        }
        if let Some((field, value)) = tag {
            writeln!(out, "impl Serialize for {name} {{").unwrap();
            writeln!(
                out,
                "    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {{"
            )
            .unwrap();
            writeln!(out, "        use serde::ser::SerializeMap;").unwrap();
            writeln!(out, "        let mut map = serializer.serialize_map(None)?;").unwrap();
            writeln!(out, "        map.serialize_entry(\"{field}\", \"{value}\")?;").unwrap();
            for slot in &list {
                let (n, w) = (&slot.name, &slot.wire);
                if slot.required {
                    writeln!(out, "        map.serialize_entry(\"{w}\", &self.{n})?;").unwrap();
                } else if slot.plain_optional(false) {
                    let test = if slot.ty == Ty::Bool {
                        format!("self.{n}")
                    } else {
                        format!("!self.{n}.is_empty()")
                    };
                    writeln!(out, "        if {test} {{ map.serialize_entry(\"{w}\", &self.{n})?; }}").unwrap();
                } else {
                    writeln!(
                        out,
                        "        if let Some(value) = &self.{n} {{ map.serialize_entry(\"{w}\", value)?; }}"
                    )
                    .unwrap();
                }
            }
            writeln!(out, "        map.end()\n    }}\n}}\n").unwrap();
        }
    }

    for group in gen.groups.values() {
        group_rs(&mut out, gen, group);
    }
    out
}

fn constructor(out: &mut String, name: &str, list: &[&Slot], request: bool, setters: bool) {
    let positional: Vec<&&Slot> = list
        .iter()
        .filter(|s| (s.required && !s.always_true) || s.positional)
        .collect();
    writeln!(out, "impl {name} {{").unwrap();
    let params: Vec<String> = positional
        .iter()
        .map(|s| format!("{}: {}", s.name, param(&s.ty, s.boxed).0))
        .collect();
    writeln!(
        out,
        "    #[allow(clippy::new_without_default, clippy::too_many_arguments)]"
    )
    .unwrap();
    writeln!(out, "    pub fn new({}) -> Self {{", params.join(", ")).unwrap();
    writeln!(out, "        Self {{").unwrap();
    for slot in list {
        let value = if slot.always_true {
            "true".to_owned()
        } else if slot.required {
            convert(&slot.name, param(&slot.ty, slot.boxed).1)
        } else if slot.positional {
            format!("Some({})", convert(&slot.name, param(&slot.ty, slot.boxed).1))
        } else if slot.plain_optional(request) {
            "Default::default()".to_owned()
        } else {
            "None".to_owned()
        };
        writeln!(out, "            {}: {value},", slot.name).unwrap();
    }
    writeln!(out, "        }}\n    }}").unwrap();
    if setters {
        for slot in list.iter().filter(|s| !s.required) {
            let (ty, how) = param(&slot.ty, slot.boxed);
            let value = convert("value", how);
            let value = if slot.plain_optional(request) {
                value
            } else {
                format!("Some({value})")
            };
            docs(out, "    ", std::slice::from_ref(&slot.description));
            writeln!(
                out,
                "    pub fn {}(mut self, value: {ty}) -> Self {{\n        self.{} = {value};\n        self\n    }}",
                setter_name(&slot.name),
                slot.name
            )
            .unwrap();
        }
    }
    writeln!(out, "}}\n").unwrap();
}

/// Setters are named after their fields, except where that would be a
/// method of `Request` too.
fn setter_name(field: &str) -> String {
    match field {
        "new" | "send" => format!("{field}_"),
        other => other.to_owned(),
    }
}

fn group_rs(out: &mut String, gen: &Gen, group: &Group) {
    let required = |ty: &str| -> Vec<String> {
        gen.types[ty]
            .fields
            .iter()
            .filter(|f| f.required)
            .map(|f| f.name.clone())
            .collect()
    };
    let name = &group.name;
    // Cycles are broken at struct fields, so variants hold their structs.
    let boxed = |variant: &Variant| gen.boxed_variants.contains(&(name.clone(), variant.ty.clone()));
    docs(out, "", &group.description);
    writeln!(out, "#[derive(Debug, Clone, PartialEq)]").unwrap();
    writeln!(out, "pub enum {name} {{").unwrap();
    for variant in &group.variants {
        let ty = if boxed(variant) {
            format!("Box<{}>", variant.ty)
        } else {
            variant.ty.clone()
        };
        writeln!(out, "    {}({ty}),", variant.name).unwrap();
    }
    if let Kind::RichText(_) = group.kind {
        writeln!(out, "    /// Plain text.\n    Text(String),").unwrap();
        writeln!(
            out,
            "    /// Pieces of text, one after another.\n    Concat(Vec<{name}>),"
        )
        .unwrap();
    }
    let unknown = !matches!(group.kind, Kind::MaybeInaccessible);
    if unknown {
        writeln!(
            out,
            "    /// A kind that this version of the library doesn't know, as it came.\n    Unknown(serde_json::Value),"
        )
        .unwrap();
    }
    writeln!(out, "}}\n").unwrap();

    // Serialize: each variant writes its own tag.
    writeln!(out, "impl Serialize for {name} {{").unwrap();
    writeln!(
        out,
        "    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {{"
    )
    .unwrap();
    writeln!(out, "        match self {{").unwrap();
    for variant in &group.variants {
        writeln!(
            out,
            "            Self::{}(value) => value.serialize(serializer),",
            variant.name
        )
        .unwrap();
    }
    if let Kind::RichText(_) = group.kind {
        writeln!(out, "            Self::Text(value) => value.serialize(serializer),").unwrap();
        writeln!(out, "            Self::Concat(value) => value.serialize(serializer),").unwrap();
    }
    if unknown {
        writeln!(out, "            Self::Unknown(value) => value.serialize(serializer),").unwrap();
    }
    writeln!(out, "        }}\n    }}\n}}\n").unwrap();

    // Deserialize: by the tag, or as unknown.
    writeln!(out, "impl<'de> Deserialize<'de> for {name} {{").unwrap();
    writeln!(
        out,
        "    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {{"
    )
    .unwrap();
    writeln!(
        out,
        "        let value = serde_json::Value::deserialize(deserializer)?;"
    )
    .unwrap();
    let wrap = |variant: &Variant| {
        if boxed(variant) {
            format!("Self::{}(Box::new(crate::types::from_value(value)?))", variant.name)
        } else {
            format!("Self::{}(crate::types::from_value(value)?)", variant.name)
        }
    };
    match &group.kind {
        Kind::MaybeInaccessible => {
            let message = group.variants.iter().find(|v| v.ty == "Message").unwrap();
            let other = group.variants.iter().find(|v| v.ty != "Message").unwrap();
            writeln!(
                out,
                "        Ok(if value.get(\"date\").and_then(serde_json::Value::as_i64) == Some(0) {{ {} }} else {{ {} }})",
                wrap(other),
                wrap(message)
            )
            .unwrap();
        }
        Kind::Untagged => {
            let mut ordered: Vec<&Variant> = group.variants.iter().collect();
            ordered.sort_by_key(|v| std::cmp::Reverse(required(&v.ty).len()));
            for variant in ordered {
                let test: Vec<String> = required(&variant.ty)
                    .iter()
                    .map(|f| format!("value.get(\"{f}\").is_some()"))
                    .collect();
                let test = if test.is_empty() {
                    "true".to_owned()
                } else {
                    test.join(" && ")
                };
                writeln!(out, "        if {test} {{ return Ok({}); }}", wrap(variant)).unwrap();
            }
            writeln!(out, "        Ok(Self::Unknown(value))").unwrap();
        }
        Kind::Tagged(field) | Kind::RichText(field) => {
            if let Kind::RichText(_) = group.kind {
                writeln!(
                    out,
                    "        if let serde_json::Value::String(text) = value {{ return Ok(Self::Text(text)); }}"
                )
                .unwrap();
                writeln!(
                    out,
                    "        if value.is_array() {{ return Ok(Self::Concat(crate::types::from_value(value)?)); }}"
                )
                .unwrap();
            }
            writeln!(
                out,
                "        let tag = value.get(\"{field}\").and_then(serde_json::Value::as_str).unwrap_or_default().to_owned();"
            )
            .unwrap();
            writeln!(out, "        Ok(match tag.as_str() {{").unwrap();
            // Variants that share a tag each have a guard, so the order of
            // the arms doesn't matter.
            for variant in &group.variants {
                let tag = variant.tag.as_ref().unwrap();
                match &variant.guard {
                    Some(guard) => writeln!(
                        out,
                        "            \"{tag}\" if value.get(\"{guard}\").is_some() => {},",
                        wrap(variant)
                    )
                    .unwrap(),
                    None => writeln!(out, "            \"{tag}\" => {},", wrap(variant)).unwrap(),
                }
            }
            writeln!(out, "            _ => Self::Unknown(value),").unwrap();
            writeln!(out, "        }})").unwrap();
        }
    }
    writeln!(out, "    }}\n}}\n").unwrap();

    for variant in &group.variants {
        let value = if boxed(variant) { "Box::new(value)" } else { "value" };
        writeln!(
            out,
            "impl From<{}> for {name} {{\n    fn from(value: {}) -> Self {{\n        Self::{}({value})\n    }}\n}}\n",
            variant.ty, variant.ty, variant.name
        )
        .unwrap();
    }
}

fn methods_rs(gen: &Gen, method_slots: &BTreeMap<String, Vec<Slot>>, version: &str) -> String {
    let mut out = String::new();
    writeln!(out, "/// The Bot API version that these methods follow.").unwrap();
    writeln!(out, "pub const VERSION: &str = \"{version}\";\n").unwrap();
    let mut bot = String::new();
    for (name, list) in method_slots {
        let method = &gen.methods[name];
        let ty = pascal(name);
        let list: Vec<&Slot> = list.iter().collect();
        docs(&mut out, "", &method.description);
        writeln!(
            out,
            "///\n/// See <https://core.telegram.org/bots/api#{}>.",
            name.to_lowercase()
        )
        .unwrap();
        writeln!(out, "#[derive(Debug, Clone, PartialEq, Serialize)]").unwrap();
        writeln!(out, "pub struct {ty} {{").unwrap();
        for slot in &list {
            docs(&mut out, "    ", std::slice::from_ref(&slot.description));
            let mut attrs = Vec::new();
            if slot.name != slot.wire {
                attrs.push(format!("rename = \"{}\"", slot.wire));
            }
            if !slot.required {
                attrs.push("skip_serializing_if = \"Option::is_none\"".into());
            }
            if !attrs.is_empty() {
                writeln!(out, "    #[serde({})]", attrs.join(", ")).unwrap();
            }
            writeln!(out, "    pub {}: {},", slot.name, slot.rendered(true)).unwrap();
        }
        writeln!(out, "}}\n").unwrap();
        constructor(&mut out, &ty, &list, true, true);

        let output = output_type(gen, &method.returns);
        writeln!(
            out,
            "impl Method for {ty} {{\n    const NAME: &'static str = \"{name}\";\n    type Output = {output};\n}}\n"
        )
        .unwrap();

        // The same setters on a request that is about to be sent.
        writeln!(out, "impl Request<{ty}> {{").unwrap();
        for slot in list.iter().filter(|s| !s.required) {
            let (param_ty, _) = param(&slot.ty, slot.boxed);
            let setter = setter_name(&slot.name);
            docs(&mut out, "    ", std::slice::from_ref(&slot.description));
            writeln!(
                out,
                "    pub fn {setter}(mut self, value: {param_ty}) -> Self {{\n        self.method = self.method.{setter}(value);\n        self\n    }}"
            )
            .unwrap();
        }
        writeln!(out, "}}\n").unwrap();

        // And a method on the bot.
        let positional: Vec<&&Slot> = list
            .iter()
            .filter(|s| (s.required && !s.always_true) || s.positional)
            .collect();
        let params: Vec<String> = positional
            .iter()
            .map(|s| format!(", {}: {}", s.name, param(&s.ty, s.boxed).0))
            .collect();
        let args: Vec<String> = positional.iter().map(|s| s.name.clone()).collect();
        docs(&mut bot, "    ", &method.description);
        writeln!(
            bot,
            "    ///\n    /// See [`{ty}`](crate::methods::{ty}) for what else it takes."
        )
        .unwrap();
        writeln!(bot, "    #[allow(clippy::too_many_arguments)]").unwrap();
        writeln!(
            bot,
            "    pub fn {}(&self{}) -> Request<{ty}> {{\n        Request::new(self.clone(), {ty}::new({}))\n    }}",
            snake(name),
            params.join(""),
            args.join(", ")
        )
        .unwrap();
    }
    writeln!(out, "impl crate::Bot {{\n{bot}}}").unwrap();
    out
}

fn output_type(gen: &Gen, returns: &[String]) -> String {
    let set: BTreeSet<&str> = returns.iter().map(String::as_str).collect();
    if set == BTreeSet::from(["Message", "Boolean"]) || set == BTreeSet::from(["Message", "True"]) {
        return render(&Ty::MessageOrTrue);
    }
    assert_eq!(returns.len(), 1, "a method returns {returns:?}");
    render(&gen.single(&returns[0]))
}
