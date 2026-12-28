//! From the scopes of a TextMate grammar to a [`Token`].
//!
//! Code is to look as in Marius's Neovim, where tree-sitter names its parts. Scopes say
//! less than a syntax tree. Where they say nothing, a name is read as the queries of
//! nvim-treesitter read it, by how it is written and by what stands beside it in its line:
//! `ALL_CAPS` is a constant, `Capitalised` a type. `assets/AGENTS.md` says what stays
//! different.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Range;
use std::sync::OnceLock;

use syntect::parsing::{Scope, ScopeStack};

use crate::highlight::{Token, TokenRun, push_run};

thread_local! {
    static RULES: RefCell<HashMap<Scope, Rule>> = RefCell::new(HashMap::with_capacity(128));
}

/// Whose habits decide where a scope alone does not. Written code can have several:
/// a page of Svelte has HTML, TypeScript and CSS.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Lang {
    Rust,
    Nix,
    Shell,
    /// JavaScript, TypeScript, and both with tags in them.
    Script,
    Python,
    Kotlin,
    Swift,
    Go,
    Json,
    Css,
    Sql,
    Diff,
    Other,
}

impl Lang {
    /// A scope ends with the grammar that gave it.
    fn of(scope: &str) -> Self {
        match scope.rsplit('.').next().unwrap_or_default() {
            "rust" => Self::Rust,
            "nix" => Self::Nix,
            "shell" | "bash" => Self::Shell,
            "ts" | "tsx" | "js" | "jsx" => Self::Script,
            "python" => Self::Python,
            "kotlin" | "Kotlin" => Self::Kotlin,
            "swift" => Self::Swift,
            "go" => Self::Go,
            "sql" => Self::Sql,
            "diff" => Self::Diff,
            "json" => Self::Json,
            "css" | "scss" => Self::Css,
            _ => Self::Other,
        }
    }
}

/// What one scope says about the code in it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Rule {
    /// Nothing: the scope around it decides.
    Pass,
    Is(Token),
    /// Names and signs, each to be looked at.
    Words(Lang),
    Keyword(Lang),
    Operator(Lang),
    /// `true` and `null`.
    Literal,
    /// The name of what is called.
    Call(Lang),
    /// Also the name of the function that makes one.
    PythonType,
    KotlinType,
    /// A string that is a name if it stands before the colon.
    JsonString,
}

/// Adds the code of `range` in `line`, which all has the scopes of `stack`.
pub(crate) fn push_tokens(
    runs: &mut Vec<TokenRun>,
    stack: &ScopeStack,
    line: &str,
    range: Range<usize>,
    is_first_line: bool,
) {
    let text = &line[range.clone()];
    if text.is_empty() {
        return;
    }
    let rule = stack
        .as_slice()
        .iter()
        .rev()
        .map(|&scope| rule_of(scope))
        .find(|rule| *rule != Rule::Pass)
        .unwrap_or(Rule::Words(Lang::Other));
    let word = text.trim();
    let (before, after) = (&line[..range.start], &line[range.end..]);
    let token = match rule {
        Rule::Pass => Token::Fg,
        // Neovim takes the first line of a script for an instruction.
        // `#![…]` is an attribute in Rust, and what follows it a comment.
        Rule::Is(Token::Comment)
            if is_first_line && line.starts_with("#!") && !line.starts_with("#![") =>
        {
            Token::Decl
        }
        Rule::Is(token) => token,
        Rule::Literal if matches!(word.to_ascii_lowercase().as_str(), "true" | "false") => {
            Token::Meta
        }
        Rule::Literal => Token::Const,
        Rule::Keyword(lang) => keyword(lang, word, after),
        Rule::Operator(lang) => operator(lang, word, before),
        Rule::Call(lang) => called(lang, word, before, after),
        Rule::PythonType if !after.starts_with('(') => Token::Prim,
        Rule::PythonType => called(Lang::Python, word, before, after),
        Rule::KotlinType if is_kotlin_built_in(word) => Token::Prim,
        Rule::KotlinType => Token::Type,
        Rule::JsonString if stack.as_slice().iter().any(|scope| is_json_key(*scope)) => Token::Fg,
        Rule::JsonString => Token::Str,
        Rule::Words(lang) => return push_words(runs, lang, line, range),
    };
    push_run(runs, token, text);
}

fn called(lang: Lang, name: &str, before: &str, after: &str) -> Token {
    match lang {
        // Brackets are commands for the grammar.
        Lang::Shell if !name.starts_with(|c: char| c.is_alphanumeric() || c == '_') => Token::Fg,
        Lang::Shell if name == "unset" => Token::Kw,
        Lang::Nix if name == "import" => Token::Kw,
        Lang::Rust if name.ends_with('!') => {
            if name == "panic!" || name.contains("assert") {
                Token::Kw
            } else {
                Token::Meta
            }
        }
        Lang::Python if name == "__init__" => Token::Const,
        // What makes an object, and `@property`.
        Lang::Python if is_capitalised(name) || before.ends_with('@') => Token::Const,
        Lang::Script if is_capitalised(name) && before.ends_with("new ") => Token::Const,
        Lang::Script if is_capitalised(name) && !after.starts_with('(') => Token::Prim,
        Lang::Sql if !after.starts_with('(') => Token::Type,
        _ => Token::Fn,
    }
}

/// Its grammar calls every type a built-in one.
fn is_kotlin_built_in(name: &str) -> bool {
    let of_array = name.strip_suffix("Array").unwrap_or(name);
    matches!(
        of_array.strip_prefix('U').unwrap_or(of_array),
        "Byte" | "Short" | "Int" | "Long"
    ) || matches!(of_array, "Float" | "Double" | "Boolean" | "Char")
        || matches!(
            name.strip_prefix("Mutable").unwrap_or(name),
            "Map" | "Set" | "List"
        )
        || matches!(name, "String" | "Array")
}

fn is_json_key(scope: Scope) -> bool {
    static KEY: OnceLock<Scope> = OnceLock::new();
    KEY.get_or_init(|| Scope::new("meta.mapping.key").expect("a scope"))
        .is_prefix_of(scope)
}

/// Each name by itself, and what stands between them as plain text.
fn push_words(runs: &mut Vec<TokenRun>, lang: Lang, line: &str, range: Range<usize>) {
    let is_name = |c: char| {
        c.is_alphanumeric()
            || c == '_'
            || lang == Lang::Nix && matches!(c, '-' | '\'')
            || lang == Lang::Shell && c == '/'
    };
    if lang == Lang::Diff {
        // Code should come after a space, but Computer often leaves that out.
        let at = range.start;
        let (sign, text) = match line[range.clone()].strip_prefix('\\') {
            Some(text) if at == 0 && line.starts_with(NO_NEWLINE) => ("\\", text),
            _ => ("", &line[range]),
        };
        let token = if is_diff_header(line) {
            Token::Const
        } else {
            Token::Fg
        };
        push_run(runs, Token::Fg, sign);
        return push_run(runs, token, text);
    }
    let mut at = range.start;
    while at < range.end {
        let rest = &line[at..range.end];
        let in_name = rest.starts_with(is_name);
        let len = rest.find(|c| is_name(c) != in_name).unwrap_or(rest.len());
        let token = if in_name {
            name(lang, &rest[..len], &line[..at], &line[at + len..])
        } else {
            Token::Fg
        };
        push_run(runs, token, &rest[..len]);
        at += len;
    }
}

const NO_NEWLINE: &str = "\\ No newline at end of file";

/// The lines with which Git describes a file, next to those with a scope of their own.
fn is_diff_header(line: &str) -> bool {
    [
        "diff --",
        "old mode 1",
        "new mode 1",
        "new file mode 1",
        "deleted file mode 1",
        "similarity index ",
        "dissimilarity index ",
        "rename from ",
        "rename to ",
        "copy from ",
        "copy to ",
        "Binary files ",
        NO_NEWLINE,
    ]
    .iter()
    .any(|start| line.starts_with(start))
        || line.strip_prefix("index ").is_some_and(|hashes| {
            hashes
                .split_once("..")
                .is_some_and(|(from, _)| from.bytes().all(|b| b.is_ascii_hexdigit() || b == b','))
        })
}

fn is_capitalised(name: &str) -> bool {
    name.starts_with(|c: char| c.is_ascii_uppercase())
}

fn is_all_caps(name: &str) -> bool {
    name.len() > 1
        && is_capitalised(name)
        && name
            .chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
}

fn name(lang: Lang, name: &str, before: &str, after: &str) -> Token {
    if name.starts_with(|c: char| c.is_ascii_digit()) {
        let is_number = match lang {
            Lang::Shell => {
                before.ends_with(char::is_whitespace) && !after.starts_with(['.', '-', '/'])
            }
            Lang::Swift => true,
            _ => false,
        };
        return if is_number { Token::Num } else { Token::Fg };
    }
    let is_called = after.starts_with('(');
    let is_capitalised = is_capitalised(name);
    let is_all_caps = is_all_caps(name);
    match lang {
        Lang::Rust if matches!(name, "async" | "await" | "move" | "dyn" | "where") => Token::Kw,
        Lang::Rust if name == "self" => Token::Const,
        Lang::Rust if name == "Self" => Token::Type,
        Lang::Rust if after.starts_with('!') && !after.starts_with("!=") => Token::Meta,
        Lang::Rust if after.starts_with("::") && !is_capitalised => Token::Module,
        Lang::Rust if is_capitalised => {
            let is_import = before.trim_start().starts_with("use ") || before.contains(" use ");
            // `Type::Variant` and `Variant(…)`, but `module::Type`.
            let owner = before.strip_suffix("::").map(|path| {
                path.rsplit(|c: char| !c.is_alphanumeric() && c != '_')
                    .next()
                    .unwrap_or_default()
            });
            match owner {
                _ if is_import => Token::Type,
                Some(owner) if self::is_capitalised(owner) || is_all_caps => Token::Const,
                Some(_) => Token::Type,
                // A name on a line of its own is that of a variant.
                None if is_called
                    || is_all_caps
                    || before.trim().is_empty() && after.trim_end() == ","
                    || matches!(name, "Some" | "None" | "Ok" | "Err") =>
                {
                    Token::Const
                }
                None => Token::Type,
            }
        }
        Lang::Python if matches!(name, "self" | "cls") || is_capitalised && is_called => {
            Token::Const
        }
        Lang::Script if matches!(name, "document" | "window" | "module" | "arguments") => {
            Token::Const
        }
        Lang::Kotlin | Lang::Swift if before.ends_with('@') => Token::Meta,
        Lang::Kotlin | Lang::Swift if is_called => Token::Fn,
        Lang::Kotlin if !is_capitalised && after.starts_with('<') => Token::Fn,
        Lang::Kotlin if is_capitalised && (after.starts_with('.') || before.ends_with('.')) => {
            Token::Fg
        }
        Lang::Swift if matches!(name, "async" | "await" | "throws" | "rethrows") => Token::Kw,
        Lang::Swift if is_capitalised => Token::Type,
        Lang::Nix if is_applied(before, after) || is_function(after) => Token::Fn,
        Lang::Nix | Lang::Css => Token::Fg,
        // Where the shell writes to
        Lang::Shell if is_target(before) => Token::Const,
        Lang::Sql if is_all_caps => Token::Kw,
        _ if is_all_caps => Token::Const,
        Lang::Rust | Lang::Python | Lang::Script | Lang::Kotlin if is_capitalised => Token::Type,
        _ if is_called && lang != Lang::Other => Token::Fn,
        _ => Token::Fg,
    }
}

/// Whether the shell writes to the word that `before` is the rest of the line to.
fn is_target(before: &str) -> bool {
    // No path is longer. Each name in the word asks, so without an end a long one
    // takes seconds.
    before
        .chars()
        .rev()
        .take(256)
        .skip_while(|c| !c.is_whitespace() && *c != '>')
        .find(|c| !c.is_whitespace())
        == Some('>')
}

/// Whether a name in Nix is a function with something after it, for which the language
/// has no sign. Only within the line, and not in a list, where nothing is applied.
fn is_applied(before: &str, after: &str) -> bool {
    let Some(argument) = after.strip_prefix(' ') else {
        return false;
    };
    let word = argument
        .split(|c: char| !c.is_alphanumeric())
        .next()
        .unwrap_or_default();
    let has_argument = (argument
        .starts_with(|c: char| c.is_alphanumeric() || "_\"'{[(".contains(c))
        || argument.starts_with("./")
        || argument.starts_with("../"))
        && !matches!(word, "then" | "else" | "in" | "or");
    // The path to the name is part of it: `lib.mkIf`.
    let start = before
        .trim_end_matches(|c: char| c.is_alphanumeric() || matches!(c, '_' | '-' | '\'' | '.'));
    let word = before[start.len()..].trim();
    // `then mkIf`: what was cut off is the word before, and not a path.
    let start = if word.is_empty() || before.ends_with('.') {
        start.trim_end()
    } else {
        return false;
    };
    let before = start
        .rsplit(|c: char| !c.is_alphanumeric())
        .next()
        .unwrap_or_default();
    has_argument
        && (start.is_empty()
            || start.ends_with(['=', '(', ':', ';', '+', '/', '{', '&', '|'])
            || matches!(before, "then" | "else" | "in" | "if"))
}

/// Whether a name in Nix is given a function: `name = x: …` or `name = { x, ... }:`.
fn is_function(after: &str) -> bool {
    let Some(value) = after.strip_prefix(" = ") else {
        return false;
    };
    let rest =
        value.trim_start_matches(|c: char| c.is_alphanumeric() || matches!(c, '_' | '-' | '\''));
    if rest.len() < value.len() && !rest.starts_with('@') {
        return rest
            .strip_prefix(':')
            .is_some_and(|body| body.is_empty() || body.starts_with(' '));
    }
    rest.trim_start_matches('@').starts_with('{')
        && rest
            .split_once('}')
            .is_some_and(|(_, body)| body.starts_with(':') || body.starts_with('@'))
}

fn keyword(lang: Lang, word: &str, after: &str) -> Token {
    match (lang, word) {
        (Lang::Rust, "crate" | "super") => Token::Module,
        (Lang::Rust, "self") if after.starts_with("::") => Token::Module,
        (Lang::Rust, "Self") => Token::Type,
        (
            Lang::Rust,
            "bool" | "char" | "str" | "f32" | "f64" | "usize" | "isize" | "u8" | "u16" | "u32"
            | "u64" | "u128" | "i8" | "i16" | "i32" | "i64" | "i128",
        ) => {
            // `usize::MAX`
            if after.starts_with("::") {
                Token::Module
            } else {
                Token::Prim
            }
        }
        (Lang::Script, "constructor") => Token::Const,
        (Lang::Script, "as" | "satisfies") | (Lang::Python, "in") => Token::Op,
        // Commands to a shell, whatever they do.
        (Lang::Shell, "break" | "continue" | "return") => Token::Fn,
        (Lang::Shell, ")") => Token::Fg,
        // Not `type` in TypeScript.
        (Lang::Rust, "type" | "trait" | "union")
        | (
            Lang::Rust
            | Lang::Script
            | Lang::Python
            | Lang::Kotlin
            | Lang::Swift
            | Lang::Go
            | Lang::Other,
            "class" | "struct" | "enum" | "interface" | "object" | "typealias",
        )
        | (Lang::Go | Lang::Other, "type" | "union" | "typedef" | "record") => Token::Decl,
        _ => Token::Kw,
    }
}

fn operator(lang: Lang, sign: &str, before: &str) -> Token {
    match (lang, sign) {
        (Lang::Nix, "...") | (Lang::Rust, "_") => Token::Const,
        (Lang::Nix, "." | "," | ":" | "@" | "?")
        | (Lang::Shell, ":-" | ":=" | ":+" | ":?")
        | (Lang::Rust, "=>")
        | (Lang::Shell, ";")
        | (Lang::Kotlin | Lang::Swift, "." | ":" | "?.")
        | (Lang::Script, ":" | "?.") => Token::Fg,
        (Lang::Script, "of") | (Lang::Rust, "in") => Token::Kw,
        // Of a macro
        (Lang::Rust, "!") if before.ends_with(|c: char| c.is_alphanumeric() || c == '_') => {
            Token::Meta
        }
        _ => Token::Op,
    }
}

fn rule_of(scope: Scope) -> Rule {
    RULES.with(|rules| {
        *rules
            .borrow_mut()
            .entry(scope)
            .or_insert_with(|| rule(&scope.build_string()))
    })
}

/// The first that fits counts, so what is special stands above what is general.
fn rule(scope: &str) -> Rule {
    use Rule::{
        Call, Is, JsonString, Keyword, KotlinType, Literal, Operator, Pass, PythonType, Words,
    };
    let lang = Lang::of(scope);
    let is = |starts: &[&str]| starts.iter().any(|start| scope.starts_with(start));

    if is(&["support.macro.rust"]) {
        return Call(lang);
    }
    if is(&["comment", "punctuation.definition.comment", "markup.quote"]) {
        return Is(Token::Comment);
    }
    if scope.contains("regexp") && lang != Lang::Shell {
        return Is(Token::Const);
    }
    if is(&[
        "markup.deleted",
        "punctuation.definition.deleted",
        "punctuation.definition.from-file",
    ]) {
        return Is(Token::Del);
    }
    if is(&[
        "markup.inserted",
        "punctuation.definition.inserted",
        "punctuation.definition.to-file",
    ]) {
        return Is(Token::Str);
    }
    if is(&[
        "meta.diff.range",
        "meta.range",
        "punctuation.definition.range",
    ]) {
        return Is(Token::Meta);
    }
    if is(&["meta.diff.header", "meta.header"]) {
        return Is(Token::Const);
    }
    if is(&["markup.heading", "entity.name.section.markdown"]) {
        return Is(Token::Title);
    }
    if is(&["markup.bold"]) {
        return Is(Token::Strong);
    }
    if is(&["markup.italic.markdown"]) {
        return Is(Token::Em);
    }
    if is(&[
        "markup.raw",
        "markup.list.numbered.bullet",
        "markup.list.unnumbered.bullet",
        "punctuation.definition.raw",
    ]) {
        return Is(Token::Const);
    }
    if is(&[
        "markup.underline.link",
        "punctuation.definition.link",
        "punctuation.definition.image",
        "punctuation.definition.metadata",
    ]) {
        return Is(Token::Fn);
    }
    if is(&[
        "meta.link.inline.description",
        "meta.image.inline.description",
        "string.other.link",
    ]) {
        return Is(Token::Meta);
    }

    if scope.starts_with("punctuation.definition.entity.css")
        || scope.starts_with("meta.jsx.children")
    {
        return Is(Token::Fg);
    }

    // Quotes belong to the string, and most of the rest is as plain as a comma.
    if is(&[
        "punctuation.definition.string",
        "punctuation.definition.parameter.shell",
        "punctuation.definition.keyword",
        "punctuation.definition.entity",
        "punctuation.terminator.entity",
        "punctuation.separator.decimal",
        "punctuation.definition.bold",
        "punctuation.definition.italic",
        "punctuation.definition.heading",
        "punctuation.definition.list_item",
        "punctuation.definition.blockquote",
    ]) {
        return Pass;
    }
    if is(&[
        "punctuation.definition.annotation.python",
        "punctuation.definition.annotation.kotlin",
        "variable.language.annotation-target",
        "entity.name.annotation",
        "punctuation.definition.attribute",
    ]) {
        return Is(Token::Meta);
    }
    if is(&[
        "punctuation.separator.annotation.return",
        "punctuation.separator.combinator",
        "punctuation.separator.when.kotlin",
        "punctuation.separator.return-type.kotlin",
        "punctuation.definition.key-value",
    ]) || is(&["punctuation.separator.key-value"])
        && lang == Lang::Other
        && !scope.ends_with("yaml")
    {
        return Is(Token::Op);
    }
    if is(&[
        "punctuation.section.expansion.brace",
        "meta.group.expansion.brace",
    ]) {
        return Is(Token::Str);
    }
    if is(&["punctuation"]) {
        return Is(Token::Fg);
    }

    // What a string takes from the code around it is code.
    if is(&[
        "meta.interpolation",
        "meta.embedded",
        "meta.template.expression",
        "markup.italic",
        "meta.group.expansion",
    ]) {
        return Words(lang);
    }
    if is(&["constant.other.placeholder", "storage.type.string"]) {
        return Is(Token::Str);
    }
    if is(&["constant.character.escape"]) {
        return Is(if lang == Lang::Css {
            Token::Str
        } else {
            Token::Const
        });
    }
    if is(&["string.unquoted"]) && lang == Lang::Shell && !scope.contains("heredoc") {
        return Words(lang);
    }
    // What a name is bound to says what it is.
    if is(&["entity.other.attribute-name.multipart.nix"]) {
        return Words(lang);
    }
    // Paths
    if is(&["string.unquoted"]) && lang == Lang::Nix {
        return Is(Token::Const);
    }
    if is(&["string.unquoted.key"]) {
        return Is(Token::Fg);
    }
    if is(&["string"]) {
        return if lang == Lang::Json {
            JsonString
        } else {
            Is(Token::Str)
        };
    }

    if is(&["constant.numeric"]) {
        return Is(Token::Num);
    }
    if is(&["constant.language.sql", "constant.language.null.sql"]) {
        return Is(Token::Prim);
    }
    if is(&["constant.language.merge"]) {
        return Is(Token::Fg);
    }
    if is(&["constant.language", "constant.boolean"]) {
        return Literal;
    }
    if is(&["constant.other.color", "keyword.other.unit"]) {
        return Is(Token::Str);
    }
    if is(&["constant.other.table-name"]) {
        return Is(Token::Fg);
    }
    if is(&["constant.other.database-name"]) {
        return Is(Token::Type);
    }
    if is(&["constant.other.language-name"]) {
        return Is(Token::Kw);
    }
    if is(&["constant.other.datetime"]) {
        return Is(Token::Const);
    }
    if is(&["variable.other.constant.declaration.go"]) {
        return Is(Token::Const);
    }
    if is(&[
        "constant.other",
        "variable.other.constant",
        "entity.name.constant",
    ]) {
        return Words(lang);
    }
    if is(&[
        "support.constant.property-value",
        "support.constant.font-name",
    ]) {
        return Is(Token::Fg);
    }
    if is(&["constant", "support.constant", "variable.language"]) {
        return Is(Token::Const);
    }

    if is(&[
        "support.macro",
        "entity.name.function.macro",
        "entity.name.macro",
        "variable.annotation",
        "storage.modifier.attribute",
        "storage.modifier.conversion",
        "storage.modifier.lifetime",
        "entity.other.pseudo",
    ]) {
        return Is(Token::Meta);
    }
    if is(&["keyword.operator.type", "keyword.operator.optional"]) && lang == Lang::Script {
        return Is(Token::Fg);
    }
    if is(&[
        "keyword.operator.ternary",
        "keyword.operator.assignment.alias",
    ]) {
        return Is(Token::Kw);
    }
    if is(&["keyword.operator.quantifier", "keyword.operator.regexp"]) {
        return Pass;
    }
    if is(&["keyword.operator.expansion", "keyword.operator.nullable"]) {
        return Is(Token::Fg);
    }
    if is(&[
        "keyword.operator",
        "storage.type.function.arrow",
        "keyword.declaration.function.arrow.kotlin",
    ]) {
        return Operator(lang);
    }
    if is(&[
        "storage.type.buildin",
        "storage.type.keyword.map",
        "support.type.builtin.go",
    ]) || is(&["storage.type"]) && scope.ends_with(".sql")
    {
        return Is(Token::Prim);
    }
    if is(&["storage.type.keyword"]) {
        return Keyword(lang);
    }
    if scope == "storage.type.go" {
        return Is(Token::Type);
    }
    if is(&["keyword.declaration.doctype"]) {
        return Is(Token::Const);
    }
    // The letters after a regular expression
    if is(&["keyword.other.ts", "keyword.other.js"]) {
        return Is(Token::Const);
    }
    if is(&["keyword", "storage"]) {
        return Keyword(lang);
    }

    if is(&[
        "support.type.property-name",
        "support.type.custom-property",
        "support.type.module.import",
    ]) {
        return Is(Token::Fg);
    }
    if is(&["support.type.object"]) {
        return Is(Token::Const);
    }
    if is(&["support.type.builtin"]) && lang == Lang::Script {
        return Literal;
    }
    if lang == Lang::Python && is(&["support.type"]) {
        return PythonType;
    }
    if is(&["support.variable.magic"]) {
        return Is(Token::Const);
    }
    if is(&["support.type.primitive", "support.type.builtin"]) {
        return Is(Token::Prim);
    }
    if scope == "support.type.rust" || is(&["support.variable.dom"]) {
        return Words(lang);
    }
    if scope == "support.type.kotlin" {
        return KotlinType;
    }
    if is(&["support.type"]) {
        return Is(Token::Type);
    }
    if is(&[
        "entity.name.function",
        "entity.type.function",
        "support.function",
        "variable.function",
        "support.class.builtin",
    ]) {
        return Call(lang);
    }
    if is(&["support.class.component"]) {
        return Is(Token::Kw);
    }
    if is(&["support.class"]) {
        return Is(Token::Const);
    }
    if is(&[
        "entity.name.namespace",
        "entity.name.module",
        "entity.name.package",
        "variable.namespace",
        "meta.import-name",
    ]) {
        return Is(Token::Module);
    }
    if is(&[
        "entity.name.tag.yaml",
        "entity.name.tag.toml",
        "entity.name.table",
    ]) {
        return Is(Token::Fg);
    }
    if scope.starts_with("entity.name.tag") && scope.ends_with("sx") {
        return Is(Token::Const);
    }
    if is(&["entity.name.tag.wildcard"]) {
        return Is(Token::Op);
    }
    if is(&[
        "entity.name.tag",
        "entity.name.other.anchor",
        "variable.other.alias",
    ]) {
        return Is(Token::Kw);
    }
    if is(&["entity.name.section"]) {
        return Is(Token::Meta);
    }
    if is(&["entity.other.attribute-name.class.css"]) {
        return Is(Token::Type);
    }
    if is(&["entity.other.attribute-name.id.css"]) {
        return Is(Token::Const);
    }
    if is(&["entity.name.variable"]) {
        return Words(lang);
    }
    if is(&["entity.name", "entity.other.inherited-class"]) {
        return Is(Token::Type);
    }
    if is(&[
        "entity.other",
        "support.variable",
        "variable.object.property",
        "variable.other.property",
        "variable.other.member",
        "variable.other.object.property",
        "variable.parameter.option",
        "meta.object-literal.key",
    ]) {
        return Is(Token::Fg);
    }
    if is(&["text"]) {
        return Is(Token::Fg);
    }
    if is(&["variable", "source"]) {
        return Words(lang);
    }
    Pass
}

#[cfg(test)]
mod tests {
    use super::Token::{self, *};
    use super::{Scope, ScopeStack, push_tokens};
    use crate::highlight::highlight_lines;

    /// Each part of `code`, in order, with what it has to be. Other code may stand between.
    fn check(lang: &str, code: &str, expected: &[(&str, Token)]) {
        let runs: Vec<_> = highlight_lines(code, lang).into_iter().flatten().collect();
        let mut all = String::new();
        let mut kinds = Vec::new();
        for run in &runs {
            all.push_str(&run.text);
            kinds.extend(std::iter::repeat_n(run.token, run.text.len()));
        }
        let mut from = 0;
        for (part, token) in expected {
            let at = from
                + all[from..]
                    .find(part)
                    .unwrap_or_else(|| panic!("no {part:?} after {from} in {all:?}"));
            from = at + part.len();
            assert!(
                kinds[at..from].iter().all(|kind| kind == token),
                "{lang}: {part:?} is {:?} and not {token:?}",
                &kinds[at..from]
            );
        }
    }

    // What is expected is what Neovim showed for these lines.

    #[test]
    fn rust_is_colored_as_in_neovim() {
        check(
            "rust",
            "use std::sync::{Arc, MAX};\nuse super::Store;\n\
             #[derive(Debug)]\n\
             /// Doc\n\
             pub struct Reading<'a> {\n    name: &'a str,\n}\n\
             const MAX_SIZE: usize = 1_024;\n\
             pub async fn store(db: Arc<Vec<f64>>) -> anyhow::Result<Outcome> {\n    \
             let reason = format!(\"{} sent\\n\", self.name);\n    \
             if !list.is_empty() && list.len() > MAX_SIZE { return Ok(Outcome::Stored(1)); }\n    \
             match db.lock().await { Some(x) => true, _ => tracing::warn!(\"x\") }\n}\n\
             enum Level {\n    High,\n}\n\
             impl Level {\n    \
             pub(crate) fn top(&self) -> Self {\n        \
             assert!(self.a < usize::MAX);\n        \
             for x in Self::ALL { y(x); }\n    }\n}\n",
            &[
                ("use", Kw),
                ("std", Module),
                ("::", Fg),
                ("sync", Module),
                ("Arc", Type),
                ("MAX", Type),
                ("super", Module),
                ("Store", Type),
                ("derive", Meta),
                ("Debug", Type),
                ("/// Doc", Comment),
                ("pub", Kw),
                ("struct", Decl),
                ("Reading", Type),
                ("name", Fg),
                ("&", Op),
                ("str", Prim),
                ("const", Kw),
                ("MAX_SIZE", Const),
                ("usize", Prim),
                ("=", Op),
                ("1_024", Num),
                ("async", Kw),
                ("fn", Kw),
                ("store", Fn),
                ("db", Fg),
                ("Arc", Type),
                ("f64", Prim),
                ("->", Fg),
                ("anyhow", Module),
                ("Result", Type),
                ("let", Kw),
                ("reason", Fg),
                ("format!", Meta),
                ("\"{} sent", Str),
                ("\\n", Const),
                ("self", Const),
                ("!", Op),
                ("is_empty", Fn),
                (">", Op),
                ("MAX_SIZE", Const),
                ("return", Kw),
                ("Ok", Const),
                ("Outcome", Type),
                ("Stored", Const),
                ("1", Num),
                ("match", Kw),
                ("lock", Fn),
                ("await", Kw),
                ("Some", Const),
                ("=>", Fg),
                ("true", Meta),
                ("_", Const),
                ("tracing", Module),
                ("warn!", Meta),
                ("enum", Decl),
                ("High", Const),
                ("impl", Kw),
                ("crate", Module),
                ("top", Fn),
                ("&", Op),
                ("self", Const),
                ("Self", Type),
                ("assert!", Kw),
                ("self", Const),
                ("usize", Module),
                ("MAX", Const),
                ("for", Kw),
                ("in", Kw),
                ("Self", Type),
                ("ALL", Const),
            ],
        );
    }

    #[test]
    fn nix_is_colored_as_in_neovim() {
        check(
            "nix",
            "{ lib, pkgs, ... }:\nlet\n  port = 8080; # Local\n  inherit (lib) mkIf mkOption;\nin\n{\n  \
             enable = mkEnableOption \"the ${cfg.name} server\";\n  \
             port = lib.mkOption { default = null; };\n  \
             config = mkIf cfg.enable (toString cfg.port);\n  \
             path = with pkgs; [ curl jq ] ++ lib.optional cfg.enable x;\n  \
             on = if cfg.port == port then true else false;\n  \
             twice = x: import ./twice.nix x;\n  \
             both = { a, b }: callPackage ./both.nix { };\n}\n",
            &[
                ("lib", Fg),
                ("...", Const),
                ("let", Kw),
                ("port", Fg),
                ("=", Op),
                ("8080", Num),
                ("# Local", Comment),
                ("inherit", Kw),
                ("mkIf", Fg),
                ("mkOption", Fg),
                ("in", Kw),
                ("enable", Fg),
                ("mkEnableOption", Fn),
                ("\"the ", Str),
                ("${", Fg),
                ("cfg.name", Fg),
                (" server\"", Str),
                ("lib.", Fg),
                ("mkOption", Fn),
                ("null", Const),
                ("mkIf", Fn),
                ("cfg.enable", Fg),
                ("toString", Fn),
                ("with", Kw),
                ("curl jq", Fg),
                ("++", Op),
                ("lib.", Fg),
                ("optional", Fn),
                ("cfg.enable x", Fg),
                ("if", Kw),
                ("cfg.port", Fg),
                ("==", Op),
                ("then", Kw),
                ("true", Meta),
                ("twice", Fn),
                ("import", Kw),
                ("./twice.nix", Const),
                ("both", Fn),
                ("callPackage", Fn),
                ("./both.nix", Const),
            ],
        );
    }

    #[test]
    fn typescript_is_colored_as_in_neovim() {
        check(
            "ts",
            "import type { Station } from \"./types\";\n\
             export class Queue<T extends Reading> {\n  \
             constructor(private readonly handler: Handler<T>) {}\n  \
             async load(path: string): Promise<number> {\n    \
             const raw = await readFile(path);\n    \
             for (const line of raw) throw new Error(`queue ${line}: ${LIMIT}`);\n    \
             return this.items.map((x) => x as T, Number(\"1\"), null, true);\n  }\n}\n",
            &[
                ("import", Kw),
                ("Station", Type),
                ("from", Kw),
                ("\"./types\"", Str),
                ("export", Kw),
                ("class", Decl),
                ("Queue", Type),
                ("extends", Kw),
                ("constructor", Const),
                ("private", Kw),
                ("readonly", Kw),
                ("handler", Fg),
                (":", Fg),
                ("Handler", Type),
                ("async", Kw),
                ("load", Fn),
                ("path", Fg),
                ("string", Prim),
                ("Promise", Type),
                ("number", Prim),
                ("const", Kw),
                ("raw", Fg),
                ("=", Op),
                ("await", Kw),
                ("readFile", Fn),
                ("of", Kw),
                ("throw", Kw),
                ("new", Op),
                ("Error", Const),
                ("`queue ", Str),
                ("line", Fg),
                ("LIMIT", Const),
                ("return", Kw),
                ("this", Const),
                ("items", Fg),
                ("map", Fn),
                ("=>", Op),
                ("as", Op),
                ("Number", Fn),
                ("null", Const),
                ("true", Meta),
            ],
        );
    }

    #[test]
    fn python_is_colored_as_in_neovim() {
        check(
            "python",
            "\"\"\"Counts words.\"\"\"\nfrom pathlib import Path\n\n@dataclass(frozen=True)\nclass Report:\n    \
             @property\n    def total(self) -> int:\n        return len(self.words)\n\n\
             async def read(folder: Path) -> list[str]:\n    \
             report = Report(folder)\n    \
             if not report and folder is not None:\n        raise ValueError(\"no %s\\n\" % MAX_SIZE)\n    \
             return sorted(x for x in str(1.5).split())\n",
            &[
                ("\"\"\"Counts words.\"\"\"", Comment),
                ("from", Kw),
                ("pathlib", Module),
                ("import", Kw),
                ("Path", Type),
                ("@dataclass", Meta),
                ("frozen", Fg),
                ("=", Op),
                ("True", Meta),
                ("class", Decl),
                ("Report", Type),
                ("@", Meta),
                ("property", Const),
                ("def", Kw),
                ("total", Fn),
                ("self", Const),
                ("->", Op),
                ("int", Prim),
                ("return", Kw),
                ("len", Fn),
                ("self", Const),
                ("words", Fg),
                ("async", Kw),
                ("def", Kw),
                ("read", Fn),
                ("Path", Type),
                ("list", Prim),
                ("report", Fg),
                ("Report", Const),
                ("not", Op),
                ("and", Op),
                ("is", Op),
                ("None", Const),
                ("raise", Kw),
                ("ValueError", Const),
                ("\"no ", Str),
                ("\\n", Const),
                ("%", Op),
                ("MAX_SIZE", Const),
                ("sorted", Fn),
                ("in", Op),
                ("str", Fn),
                ("1.5", Num),
                ("split", Fn),
            ],
        );
    }

    #[test]
    fn a_shell_script_is_colored_as_in_neovim() {
        check(
            "bash",
            "#!/usr/bin/env bash\n# Copies\nset -euo pipefail\nreadonly HOST=\"a.org\"\n\
             day=\"${1:-$(date +%F)}\"\n\
             if [[ \"$day\" == \"-h\" ]]; then\n  exit 1\nfi\n\
             for f in \"$HOME\"; do continue; done\ncurl -s \"$HOST/x\" | jq . > /dev/null\n",
            &[
                ("#!/usr/bin/env bash", Decl),
                ("# Copies", Comment),
                ("set", Fn),
                ("-euo pipefail", Fg),
                ("readonly", Kw),
                ("HOST", Const),
                ("=", Op),
                ("\"a.org\"", Str),
                ("day", Fg),
                ("\"", Str),
                ("date", Fn),
                ("if", Kw),
                ("[[", Fg),
                ("day", Fg),
                ("==", Op),
                ("\"-h\"", Str),
                ("]]", Fg),
                ("then", Kw),
                ("exit", Fn),
                ("1", Num),
                ("fi", Kw),
                ("for", Kw),
                ("f", Fg),
                ("in", Kw),
                ("HOME", Const),
                ("do", Kw),
                ("continue", Fn),
                ("done", Kw),
                ("curl", Fn),
                ("HOST", Const),
                ("/x\"", Str),
                ("|", Op),
                ("jq", Fn),
                (">", Op),
                ("/dev/null", Const),
            ],
        );
    }

    #[test]
    fn kotlin_tells_built_in_types_from_others() {
        check(
            "kotlin",
            "package org.example.station\n@Serializable\nclass A(val x: Map<String, Reading>?, val y: UIntArray) {\n  fun f(g: (Int) -> B) = when (g) { 1 -> run { it } }\n  val h = l.map { a -> a.b }\n}\n",
            &[
                ("package", Kw),
                ("org", Module),
                (".", Fg),
                ("example", Module),
                ("station", Module),
                ("@Serializable", Meta),
                ("class", Decl),
                ("Map", Prim),
                ("String", Prim),
                ("Reading", Type),
                (">?,", Fg),
                ("UIntArray", Prim),
                ("Int", Prim),
                ("->", Op),
                ("B", Type),
                ("->", Op),
                ("run", Fn),
                ("it", Const),
                ("->", Op),
            ],
        );
    }

    #[test]
    fn json_keys_are_plain_and_values_are_not() {
        check(
            "json",
            "{\n  \"name\": \"a \\\"b\\\"\",\n  \"on\": true,\n  \"in\": [null, -1.5]\n}\n",
            &[
                ("\"name\"", Fg),
                (":", Fg),
                ("\"a ", Str),
                ("\\\"", Const),
                ("\"on\"", Fg),
                ("true", Meta),
                ("null", Const),
                ("-1.5", Num),
            ],
        );
    }

    #[test]
    fn a_diff_has_the_colors_of_its_signs() {
        check(
            "diff",
            "diff --git a/x.rs b/x.rs\n--- a/x.rs\n+++ b/x.rs\n@@ -1,2 +1,2 @@ impl X {\n fn a() {}\n-let old = 1;\n+let new = 2;\n",
            &[
                ("diff --git", Const),
                ("---", Del),
                ("a/x.rs", Const),
                ("+++", Str),
                ("@@ -1,2 +1,2 @@", Meta),
                (" fn a() {}", Fg),
                ("-let old = 1;", Del),
                ("+let new = 2;", Str),
            ],
        );
    }

    #[test]
    fn a_diff_without_its_spaces_is_code_and_not_a_header() {
        check(
            "diff",
            "@@ -1,3 +1,3 @@\nfn main() {\n-    let a = 1;\n+    let a = 2;\n    f(a);\nindex of a\n}\n",
            &[
                ("fn main() {", Fg),
                ("-    let a = 1;", Del),
                ("+    let a = 2;", Str),
                ("    f(a);", Fg),
                ("index of a", Fg),
                ("}", Fg),
            ],
        );
        check(
            "diff",
            "diff --git a/x b/y\nsimilarity index 90%\nrename from x\nrename to y\nindex 3f1c2aa..9b04e7d 100644\n--- a/x\n+++ b/y\n@@ -1 +1 @@\n-a\n\\ No newline at end of file\n+b\n",
            &[
                ("diff --git a/x b/y", Const),
                ("similarity index 90%", Const),
                ("rename from x", Const),
                ("rename to y", Const),
                ("index 3f1c2aa..9b04e7d 100644", Const),
                ("-a", Del),
                ("\\", Fg),
                (" No newline at end of file", Const),
                ("+b", Str),
            ],
        );
    }

    #[test]
    fn only_the_first_line_is_an_instruction() {
        check(
            "bash",
            "#!/bin/sh\n#!not one\n",
            &[("#!/bin/sh", Decl), ("#!not one", Comment)],
        );
        check("python", "#! /usr/bin/python3\n", &[("#! /usr", Decl)]);
        check(
            "rust",
            "#![allow(dead_code)] // why\nfn a() {}\n",
            &[("// why", Comment)],
        );
    }

    /// The last names of a long word, each of which asks what stands before the word.
    #[test]
    fn a_long_word_does_not_take_long() {
        let mut stack = ScopeStack::new();
        stack.push(Scope::new("source.shell.bash").unwrap());
        let line = format!("echo > {}", "ab-".repeat(1_000_000));
        let mut runs = Vec::new();
        let begin = std::time::Instant::now();
        push_tokens(
            &mut runs,
            &stack,
            &line,
            line.len() - 3_000..line.len(),
            true,
        );
        assert!(begin.elapsed() < std::time::Duration::from_secs(1));
        push_tokens(&mut runs, &stack, "echo > /tmp/a-b", 0..15, true);
        assert_eq!(runs.last().unwrap().token, Const);
    }

    #[test]
    fn markdown_has_bold_and_italic() {
        check(
            "md",
            "# Title\n\nSome **bold** and *slanted* with `code`.\n",
            &[
                ("# Title", Title),
                ("Some", Fg),
                ("**bold**", Strong),
                ("*slanted*", Em),
                ("`code`", Const),
            ],
        );
    }

    /// Half of an answer is on the screen too, and code may hold any character.
    #[test]
    fn code_that_is_cut_anywhere_keeps_its_text() {
        let samples = [
            (
                "nix",
                "x = lib.mkIf cfg.ü (it's ${a ''\n  echo → ${b} > /tmp/ü\n'')",
            ),
            ("rust", "fn é() { Ünit::Á(\"→\\n\") } // ü\nuse x::{Y"),
            ("bash", "#!/bin/sh\necho \"${x:-ü}\" > ./ü/→ && f() { :; }"),
            ("python", "@é\ndef ü(self): return f\"{é!r}→\""),
            ("tsx", "const x = <Ü a=\"→\">é {y}</Ü>;"),
        ];
        for (lang, code) in samples {
            for (end, _) in code.char_indices() {
                let lines = highlight_lines(&code[..end], lang);
                let text: Vec<String> = lines
                    .iter()
                    .map(|runs| runs.iter().map(|run| run.text.as_str()).collect())
                    .collect();
                assert_eq!(
                    text.join("\n"),
                    code[..end].strip_suffix('\n').unwrap_or(&code[..end])
                );
            }
        }
    }
}
