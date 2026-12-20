//! Parser for Telegram's Type Language (TL) schema files.
//!
//! A schema is a list of definitions, one per line:
//!
//! ```text
//! inputPeerUser#dde8a54c user_id:long access_hash:long = InputPeer;
//! ```
//!
//! The `---functions---` and `---types---` markers switch the category of the
//! definitions that follow.

use std::fmt;

/// Whether a definition is a constructor of a type or a callable function.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Category {
    Types,
    Functions,
}

/// A reference to a type, as written on either side of a definition.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Type {
    /// Namespace components, such as `["messages"]` for `messages.Dialogs`.
    pub namespace: Vec<String>,
    /// The name without its namespace.
    pub name: String,
    /// Bare types start with a lowercase letter (or `%`) and are serialized
    /// without a constructor id.
    pub bare: bool,
    /// The type is a reference to a generic parameter (`!X`, or `X` itself).
    pub generic_ref: bool,
    /// The argument of a generic type, such as `long` in `Vector<long>`.
    pub generic_arg: Option<Box<Type>>,
}

impl Type {
    /// The full dotted name, without the generic argument.
    pub fn full_name(&self) -> String {
        let mut out = String::new();
        for ns in &self.namespace {
            out.push_str(ns);
            out.push('.');
        }
        out.push_str(&self.name);
        out
    }
}

impl fmt::Display for Type {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.generic_ref {
            f.write_str("!")?;
        }
        f.write_str(&self.full_name())?;
        if let Some(arg) = &self.generic_arg {
            write!(f, "<{arg}>")?;
        }
        Ok(())
    }
}

/// A conditional marker, such as `flags.0` in `flags.0?true`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Flag {
    /// The name of the flags parameter that holds the bit.
    pub name: String,
    /// The index of the bit.
    pub index: u32,
}

/// The type of a parameter.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ParameterType {
    /// A `#` parameter: a 32-bit field of presence bits.
    Flags,
    /// Any other parameter, which may depend on a flag bit.
    Normal { ty: Type, flag: Option<Flag> },
}

/// One `name:type` parameter of a definition.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Parameter {
    pub name: String,
    pub ty: ParameterType,
}

/// A parsed constructor or function.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Definition {
    pub namespace: Vec<String>,
    pub name: String,
    /// The 32-bit constructor id.
    pub id: u32,
    pub params: Vec<Parameter>,
    /// The result type.
    pub ty: Type,
    pub category: Category,
    /// Names of the generic parameters declared as `{X:Type}`.
    pub generic_params: Vec<String>,
}

impl Definition {
    /// The full dotted name.
    pub fn full_name(&self) -> String {
        let mut out = String::new();
        for ns in &self.namespace {
            out.push_str(ns);
            out.push('.');
        }
        out.push_str(&self.name);
        out
    }
}

/// Why a definition could not be parsed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParseError {
    /// There is no ` = ` separating the definition from its type.
    MissingType,
    /// The name is empty.
    MissingName,
    /// The constructor id is not valid hexadecimal.
    InvalidId(String),
    /// A parameter is not of the form `name:type`.
    InvalidParameter(String),
    /// A flag is not of the form `name.index?type`.
    InvalidFlag(String),
    /// A type is empty or has unbalanced angle brackets.
    InvalidType(String),
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingType => write!(f, "missing ` = Type`"),
            Self::MissingName => write!(f, "missing name"),
            Self::InvalidId(s) => write!(f, "invalid constructor id `{s}`"),
            Self::InvalidParameter(s) => write!(f, "invalid parameter `{s}`"),
            Self::InvalidFlag(s) => write!(f, "invalid flag `{s}`"),
            Self::InvalidType(s) => write!(f, "invalid type `{s}`"),
        }
    }
}

impl std::error::Error for ParseError {}

/// A parse error together with the line it came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineError {
    /// One-based line number.
    pub line: usize,
    pub text: String,
    pub error: ParseError,
}

impl fmt::Display for LineError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "line {}: {} in `{}`", self.line, self.error, self.text)
    }
}

impl std::error::Error for LineError {}

/// The result of parsing a whole schema file.
#[derive(Debug, Clone, Default)]
pub struct Schema {
    pub definitions: Vec<Definition>,
    /// Lines that are valid TL but that code generation has no use for:
    /// builtin declarations such as `int ? = Int;`, and definitions with no
    /// explicit constructor id.
    pub skipped: Vec<String>,
    /// The layer, from a `// LAYER n` comment, if there is one.
    pub layer: Option<i32>,
}

/// Parses a whole schema file.
pub fn parse_schema(text: &str) -> Result<Schema, LineError> {
    let mut schema = Schema::default();
    let mut category = Category::Types;

    for (index, raw) in text.lines().enumerate() {
        let line = raw.trim();
        if let Some(comment) = line.strip_prefix("//") {
            if let Some(layer) = comment.trim().strip_prefix("LAYER ") {
                schema.layer = layer.trim().parse().ok();
            }
            continue;
        }
        if line.is_empty() {
            continue;
        }
        match line {
            "---functions---" => {
                category = Category::Functions;
                continue;
            }
            "---types---" => {
                category = Category::Types;
                continue;
            }
            _ => {}
        }
        match parse_definition(line, category) {
            Ok(Some(definition)) => schema.definitions.push(definition),
            Ok(None) => schema.skipped.push(line.to_string()),
            Err(error) => {
                return Err(LineError {
                    line: index + 1,
                    text: line.to_string(),
                    error,
                })
            }
        }
    }

    Ok(schema)
}

/// Parses one definition. Returns `Ok(None)` for a builtin declaration or a
/// definition with no explicit constructor id.
pub fn parse_definition(line: &str, category: Category) -> Result<Option<Definition>, ParseError> {
    let line = line.trim().trim_end_matches(';').trim();
    let (left, right) = line.rsplit_once(" = ").ok_or(ParseError::MissingType)?;

    let mut tokens = left.split_whitespace();
    let head = tokens.next().ok_or(ParseError::MissingName)?;
    let (full_name, id) = match head.split_once('#') {
        Some((name, id)) => {
            let id = u32::from_str_radix(id, 16).map_err(|_| ParseError::InvalidId(id.to_string()))?;
            (name, Some(id))
        }
        None => (head, None),
    };
    if full_name.is_empty() {
        return Err(ParseError::MissingName);
    }

    let mut generic_params = Vec::new();
    let mut raw_params = Vec::new();
    for token in tokens {
        if let Some(inner) = token.strip_prefix('{').and_then(|t| t.strip_suffix('}')) {
            let (name, _) = inner
                .split_once(':')
                .ok_or_else(|| ParseError::InvalidParameter(token.to_string()))?;
            generic_params.push(name.to_string());
        } else if token.contains(':') {
            raw_params.push(token);
        } else {
            // Builtins such as `int ? = Int;` or `vector {t:Type} # [ t ] = Vector t;`.
            return Ok(None);
        }
    }

    // A result type with an argument after a space, as in `Vector t`, is also a builtin.
    if right.split_whitespace().count() != 1 {
        return Ok(None);
    }
    let Some(id) = id else {
        return Ok(None);
    };

    let mut params = Vec::with_capacity(raw_params.len());
    for token in raw_params {
        params.push(parse_parameter(token, &generic_params)?);
    }

    let ty = parse_type(right, &generic_params)?;
    let (namespace, name) = split_namespace(full_name);

    Ok(Some(Definition {
        namespace,
        name,
        id,
        params,
        ty,
        category,
        generic_params,
    }))
}

fn split_namespace(full: &str) -> (Vec<String>, String) {
    let mut parts: Vec<String> = full.split('.').map(str::to_string).collect();
    let name = parts.pop().unwrap_or_default();
    (parts, name)
}

fn parse_parameter(token: &str, generics: &[String]) -> Result<Parameter, ParseError> {
    let (name, ty) = token
        .split_once(':')
        .ok_or_else(|| ParseError::InvalidParameter(token.to_string()))?;
    if name.is_empty() || ty.is_empty() {
        return Err(ParseError::InvalidParameter(token.to_string()));
    }
    if ty == "#" {
        return Ok(Parameter {
            name: name.to_string(),
            ty: ParameterType::Flags,
        });
    }
    let (flag, ty) = match ty.split_once('?') {
        Some((flag, ty)) => {
            let (flag_name, index) = flag
                .split_once('.')
                .ok_or_else(|| ParseError::InvalidFlag(flag.to_string()))?;
            let index = index.parse().map_err(|_| ParseError::InvalidFlag(flag.to_string()))?;
            (
                Some(Flag {
                    name: flag_name.to_string(),
                    index,
                }),
                ty,
            )
        }
        None => (None, ty),
    };
    Ok(Parameter {
        name: name.to_string(),
        ty: ParameterType::Normal {
            ty: parse_type(ty, generics)?,
            flag,
        },
    })
}

fn parse_type(text: &str, generics: &[String]) -> Result<Type, ParseError> {
    let invalid = || ParseError::InvalidType(text.to_string());
    let (text, explicit_generic) = match text.strip_prefix('!') {
        Some(rest) => (rest, true),
        None => (text, false),
    };
    let (text, explicit_bare) = match text.strip_prefix('%') {
        Some(rest) => (rest, true),
        None => (text, false),
    };

    let (outer, generic_arg) = match text.split_once('<') {
        Some((outer, rest)) => {
            let inner = rest.strip_suffix('>').ok_or_else(invalid)?;
            (outer, Some(Box::new(parse_type(inner, generics)?)))
        }
        None => (text, None),
    };
    if outer.is_empty() || outer.contains('>') {
        return Err(invalid());
    }

    let (namespace, name) = split_namespace(outer);
    if name.is_empty() {
        return Err(invalid());
    }
    let bare = explicit_bare || name.chars().next().is_some_and(|c| c.is_ascii_lowercase());
    let generic_ref = explicit_generic || (namespace.is_empty() && generics.contains(&name));

    Ok(Type {
        namespace,
        name,
        bare,
        generic_ref,
        generic_arg,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(line: &str) -> Definition {
        parse_definition(line, Category::Types).unwrap().unwrap()
    }

    #[test]
    fn simple_constructor() {
        let def = parse("inputPeerUser#dde8a54c user_id:long access_hash:long = InputPeer;");
        assert_eq!(def.name, "inputPeerUser");
        assert_eq!(def.id, 0xdde8a54c);
        assert_eq!(def.params.len(), 2);
        assert_eq!(def.ty.name, "InputPeer");
        assert!(!def.ty.bare);
    }

    #[test]
    fn namespaces() {
        let def = parse("messages.dialogsSlice#71e094f3 count:int dialogs:Vector<Dialog> = messages.Dialogs;");
        assert_eq!(def.namespace, ["messages"]);
        assert_eq!(def.name, "dialogsSlice");
        assert_eq!(def.ty.namespace, ["messages"]);
        assert_eq!(def.ty.full_name(), "messages.Dialogs");
    }

    #[test]
    fn flags() {
        let def = parse(
            "inputMediaPhoto#e3af4434 flags:# spoiler:flags.1?true id:InputPhoto ttl_seconds:flags.0?int = InputMedia;",
        );
        assert_eq!(def.params[0].ty, ParameterType::Flags);
        match &def.params[1].ty {
            ParameterType::Normal { ty, flag } => {
                assert_eq!(ty.name, "true");
                assert_eq!(flag.as_ref().unwrap().index, 1);
                assert_eq!(flag.as_ref().unwrap().name, "flags");
            }
            other => panic!("unexpected {other:?}"),
        }
        match &def.params[3].ty {
            ParameterType::Normal { ty, flag } => {
                assert_eq!(ty.name, "int");
                assert_eq!(flag.as_ref().unwrap().index, 0);
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn vectors() {
        let def = parse("future_salts#ae500895 req_msg_id:long now:int salts:vector<future_salt> = FutureSalts;");
        match &def.params[2].ty {
            ParameterType::Normal { ty, .. } => {
                assert_eq!(ty.name, "vector");
                assert!(ty.bare);
                let arg = ty.generic_arg.as_ref().unwrap();
                assert_eq!(arg.name, "future_salt");
                assert!(arg.bare);
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn generic_function() {
        let def = parse_definition(
            "invokeWithLayer#da9b0d0d {X:Type} layer:int query:!X = X;",
            Category::Functions,
        )
        .unwrap()
        .unwrap();
        assert_eq!(def.generic_params, ["X"]);
        assert!(def.ty.generic_ref);
        match &def.params[1].ty {
            ParameterType::Normal { ty, .. } => assert!(ty.generic_ref),
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn builtins_and_idless_are_skipped() {
        for line in [
            "int ? = Int;",
            "vector {t:Type} # [ t ] = Vector t;",
            "vector#1cb5c415 {t:Type} # [ t ] = Vector t;",
            "int128 4*[ int ] = Int128;",
            "tlsBlockDomain = TlsBlock;",
            "tlsBlockString data:string = TlsBlock;",
        ] {
            assert_eq!(parse_definition(line, Category::Types).unwrap(), None, "{line}");
        }
    }

    #[test]
    fn schema_sections_and_layer() {
        let schema = parse_schema(
            "// comment\nboolFalse#bc799737 = Bool;\n---functions---\nping#7abe77ec ping_id:long = Pong;\n---types---\npong#347773c5 msg_id:long ping_id:long = Pong;\n\n// LAYER 237\n",
        )
        .unwrap();
        assert_eq!(schema.layer, Some(237));
        assert_eq!(schema.definitions.len(), 3);
        assert_eq!(schema.definitions[0].category, Category::Types);
        assert_eq!(schema.definitions[1].category, Category::Functions);
        assert_eq!(schema.definitions[2].category, Category::Types);
    }

    #[test]
    fn errors() {
        assert_eq!(
            parse_definition("foo#zz = Bar;", Category::Types),
            Err(ParseError::InvalidId("zz".into()))
        );
        assert_eq!(
            parse_definition("foo#12", Category::Types),
            Err(ParseError::MissingType)
        );
        assert!(matches!(
            parse_definition("foo#12 a:flags?true = Bar;", Category::Types),
            Err(ParseError::InvalidFlag(_))
        ));
    }
}
