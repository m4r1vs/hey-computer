//! Syntax highlighting into token runs, and those into Shiki-compatible `.line`
//! + Flexoki `.tk-*` spans.
//!
//! Uses `two-face`'s extended TextMate grammar bundle (`nix`, `rust`, `svelte`,
//! `typescript`, `toml`, `bash`, etc.) and maps `syntect`'s `ScopeStack` onto
//! semantic Flexoki token classes so CSS themes switch light/dark cleanly via
//! custom properties without re-rendering HTML.

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock, PoisonError};

use serde::Serialize;
use syntect::parsing::{ParseState, Scope, ScopeStack, SyntaxReference, SyntaxSet};
use syntect::util::LinesWithEndings;

static SYNTAX_SET: OnceLock<SyntaxSet> = OnceLock::new();

thread_local! {
    static SCOPE_CLASS_CACHE: RefCell<HashMap<Scope, Option<Token>>> =
        RefCell::new(HashMap::with_capacity(128));
}

fn syntax_set() -> &'static SyntaxSet {
    SYNTAX_SET.get_or_init(two_face::syntax::extra_newlines)
}

/// Escape text for safe inclusion inside HTML elements and attributes.
pub fn escape_html(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    push_escaped_html(&mut out, s);
    out
}

fn push_escaped_html(out: &mut String, s: &str) {
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
}

/// The Flexoki token classes. `viewer.css` names them `.tk-*`, Android has the
/// same colours in its theme.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Token {
    Fg,
    Comment,
    Doc,
    Kw,
    Op,
    Str,
    Fn,
    Entity,
    Type,
    Prop,
    Num,
    Meta,
}

impl Token {
    fn css_class(self) -> &'static str {
        match self {
            Self::Fg => "tk-fg",
            Self::Comment => "tk-comment",
            Self::Doc => "tk-doc",
            Self::Kw => "tk-kw",
            Self::Op => "tk-op",
            Self::Str => "tk-str",
            Self::Fn => "tk-fn",
            Self::Entity => "tk-entity",
            Self::Type => "tk-type",
            Self::Prop => "tk-prop",
            Self::Num => "tk-num",
            Self::Meta => "tk-meta",
        }
    }
}

/// Neighbouring characters of one line that share a token class.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TokenRun {
    pub token: Token,
    pub text: String,
}

/// Highlight `code` for `lang`, wrapping each line in `<span class="line">…</span>`
/// separated by `\n` so CSS `.line::before` counters match Shiki line numbering.
pub(crate) fn highlight_code(code: &str, lang: &str) -> String {
    let mut html = String::with_capacity(code.len() * 2 + 64);
    for (i, line) in highlight_lines(code, lang).iter().enumerate() {
        if i > 0 {
            html.push('\n');
        }
        html.push_str("<span class=\"line\">");
        for run in line {
            html.push_str("<span class=\"");
            html.push_str(run.token.css_class());
            html.push_str("\">");
            push_escaped_html(&mut html, &run.text);
            html.push_str("</span>");
        }
        html.push_str("</span>");
    }
    html
}

/// The code without the one newline a fenced block always ends with, so that an
/// N-line snippet has exactly N lines.
pub(crate) fn strip_final_newline(code: &str) -> &str {
    code.strip_suffix("\r\n")
        .or_else(|| code.strip_suffix('\n'))
        .unwrap_or(code)
}

/// The token runs of each line. Empty code is one empty line.
pub fn highlight_lines(code: &str, lang: &str) -> Vec<Vec<TokenRun>> {
    let code = strip_final_newline(code);
    if code.is_empty() {
        return vec![Vec::new()];
    }
    // Before the grammars are loaded, which takes tens of milliseconds and
    // megabytes that an answer without code never needs.
    if matches!(
        lang.trim().to_ascii_lowercase().as_str(),
        "" | "text" | "txt" | "plain"
    ) {
        return LinesWithEndings::from(code)
            .map(|line| {
                let mut runs = Vec::new();
                push_run(&mut runs, Token::Fg, strip_line_ending(line));
                runs
            })
            .collect();
    }

    let ss = syntax_set();
    let mut parse_state = ParseState::new(resolve_syntax(ss, lang));
    let mut scope_stack = ScopeStack::new();

    let mut lines = Vec::new();
    for raw_line in LinesWithEndings::from(code) {
        let text = strip_line_ending(raw_line);
        // Ensure the grammar sees a trailing newline for line-anchored rules.
        let parse_input = if raw_line.ends_with('\n') {
            Cow::Borrowed(raw_line)
        } else {
            Cow::Owned(format!("{raw_line}\n"))
        };
        let mut runs = Vec::new();
        match parse_state.parse_line(&parse_input, ss) {
            Ok(ops) => {
                let mut pos = 0usize;
                for (offset, op) in ops {
                    let end = offset.min(text.len());
                    if end > pos {
                        push_run(&mut runs, classify_scopes(&scope_stack), &text[pos..end]);
                        pos = end;
                    }
                    let _ = scope_stack.apply(&op);
                }
                push_run(&mut runs, classify_scopes(&scope_stack), &text[pos..]);
            }
            Err(_) => push_run(&mut runs, Token::Fg, text),
        }
        lines.push(runs);
    }
    lines
}

type Lines = Vec<Vec<TokenRun>>;

/// `((lang, code), lines)` of the blocks used last, oldest first.
static LINE_CACHE: Mutex<Vec<((String, String), Lines)>> = Mutex::new(Vec::new());

const LINE_CACHE_BLOCKS: usize = 64;
/// Of code. The runs take several times that.
const LINE_CACHE_BYTES: usize = 256 * 1024;

/// [`highlight_lines`], remembering the last blocks for the whole process. A
/// streamed answer is parsed again every few words, and highlighting costs far
/// more than parsing. The oldest *use* goes first: each parse uses the finished
/// blocks again, so what falls out is the half-written states of the last one.
pub(crate) fn highlight_lines_cached(code: &str, lang: &str) -> Lines {
    // Whole operations only, so what a panicking thread leaves is still valid.
    let lock = || LINE_CACHE.lock().unwrap_or_else(PoisonError::into_inner);
    let hit = {
        let mut cache = lock();
        cache
            .iter()
            .position(|((l, c), _)| l == lang && c == code)
            .map(|i| cache.remove(i))
    };
    let (key, lines) =
        hit.unwrap_or_else(|| ((lang.into(), code.into()), highlight_lines(code, lang)));
    let mut cache = lock();
    cache.push((key, lines.clone()));
    let mut bytes: usize = cache.iter().map(|((_, code), _)| code.len()).sum();
    while cache.len() > LINE_CACHE_BLOCKS || bytes > LINE_CACHE_BYTES {
        bytes -= cache.remove(0).0.1.len();
    }
    lines
}

fn push_run(runs: &mut Vec<TokenRun>, token: Token, text: &str) {
    if text.is_empty() {
        return;
    }
    match runs.last_mut() {
        Some(last) if last.token == token => last.text.push_str(text),
        _ => runs.push(TokenRun {
            token,
            text: text.to_string(),
        }),
    }
}

fn strip_line_ending(s: &str) -> &str {
    s.strip_suffix("\r\n")
        .or_else(|| s.strip_suffix('\n'))
        .or_else(|| s.strip_suffix('\r'))
        .unwrap_or(s)
}

fn resolve_syntax<'a>(ss: &'a SyntaxSet, raw_lang: &str) -> &'a SyntaxReference {
    let token = raw_lang.trim().to_ascii_lowercase();
    let candidates: &[&str] = match token.as_str() {
        "rs" | "rust" => &["rs", "Rust"],
        "nix" => &["nix", "Nix"],
        "sh" | "bash" | "zsh" | "shell" | "console" => &["bash", "sh", "Bourne Again Shell (bash)"],
        "ts" | "typescript" => &["ts", "TypeScript"],
        "tsx" => &["tsx", "TypeScriptReact", "ts"],
        "js" | "javascript" | "mjs" | "cjs" => &["js", "JavaScript"],
        "jsx" => &["jsx", "JavaScript (Babel)", "js"],
        "svelte" => &["svelte", "Svelte", "html"],
        "py" | "python" | "python3" => &["py", "Python"],
        "yml" | "yaml" => &["yaml", "YAML"],
        "toml" => &["toml", "TOML"],
        "json" | "jsonc" | "jsonl" => &["json", "JSON"],
        "html" | "htm" | "xml" | "svg" => &["html", "HTML"],
        "css" => &["css", "CSS"],
        "scss" | "sass" => &["scss", "SCSS", "css"],
        "c" | "h" => &["c", "C"],
        "cpp" | "c++" | "cc" | "cxx" | "hpp" => &["cpp", "C++"],
        "go" | "golang" => &["go", "Go"],
        "sql" | "sqlite" | "postgres" => &["sql", "SQL"],
        "diff" | "patch" => &["diff", "Diff"],
        "md" | "markdown" => &["md", "Markdown"],
        _ => &[],
    };

    for &cand in candidates {
        if let Some(syn) = ss
            .find_syntax_by_token(cand)
            .or_else(|| ss.find_syntax_by_extension(cand))
            .or_else(|| ss.find_syntax_by_name(cand))
        {
            return syn;
        }
    }

    ss.find_syntax_by_token(&token)
        .or_else(|| ss.find_syntax_by_extension(&token))
        .or_else(|| {
            ss.syntaxes()
                .iter()
                .find(|s| s.name.eq_ignore_ascii_case(&token))
        })
        .unwrap_or_else(|| ss.find_syntax_plain_text())
}

/// Map the active TextMate `ScopeStack` (from innermost to outermost) to one of
/// the 12 Flexoki token classes. Individual interned [`Scope`] IDs are cached
/// per thread so `Scope::build_string` only runs once per unique scope.
fn classify_scopes(stack: &ScopeStack) -> Token {
    for &scope in stack.as_slice().iter().rev() {
        if let Some(cls) = classify_single_scope(scope) {
            return cls;
        }
    }
    Token::Fg
}

fn classify_single_scope(scope: Scope) -> Option<Token> {
    SCOPE_CLASS_CACHE.with(|cache| {
        if let Some(&cached) = cache.borrow().get(&scope) {
            return cached;
        }
        let s = scope.build_string();
        let resolved = classify_scope_str(s.as_str());
        cache.borrow_mut().insert(scope, resolved);
        resolved
    })
}

fn classify_scope_str(s: &str) -> Option<Token> {
    if s.starts_with("comment.block.documentation")
        || s.starts_with("comment.line.documentation")
        || s.starts_with("string.quoted.docstring")
        || (s.starts_with("comment") && s.contains("documentation"))
    {
        return Some(Token::Doc);
    }
    if s.starts_with("comment") || s.starts_with("punctuation.definition.comment") {
        return Some(Token::Comment);
    }

    if s.starts_with("meta.annotation")
        || s.starts_with("meta.attribute")
        || s.starts_with("meta.preprocessor")
        || s.starts_with("punctuation.definition.annotation")
        || s.starts_with("entity.name.function.macro")
        || s.starts_with("support.macro")
        || s.starts_with("keyword.control.directive")
        || s.starts_with("keyword.other.at-rule")
        || s.starts_with("meta.diff.header")
        || s.starts_with("meta.diff.range")
    {
        return Some(Token::Meta);
    }

    if s.starts_with("keyword.operator")
        || s.starts_with("storage.type.function.arrow")
        || s.starts_with("punctuation.accessor")
        || s.starts_with("punctuation.separator.key-value")
        || s.starts_with("punctuation.section.interpolation")
        || s.starts_with("punctuation.definition.interpolation")
        || s.starts_with("constant.character.escape")
    {
        return Some(Token::Op);
    }

    if s.starts_with("keyword")
        || s.starts_with("storage.type")
        || s.starts_with("storage.modifier")
        || s.starts_with("markup.deleted")
    {
        return Some(Token::Kw);
    }

    if s.starts_with("constant.numeric")
        || s.starts_with("constant.language")
        || s.starts_with("constant.character")
        || s.starts_with("constant.other.color")
    {
        return Some(Token::Num);
    }

    if s.starts_with("entity.name.function")
        || s.starts_with("support.function")
        || s.starts_with("variable.function")
        || s.starts_with("meta.function-call.generic")
    {
        return Some(Token::Fn);
    }

    if s.starts_with("entity.name.type")
        || s.starts_with("entity.name.struct")
        || s.starts_with("entity.name.enum")
        || s.starts_with("entity.name.trait")
        || s.starts_with("entity.name.interface")
        || s.starts_with("entity.name.class")
        || s.starts_with("entity.name.impl")
        || s.starts_with("support.type.primitive")
        || s.starts_with("support.type.builtin")
    {
        return Some(Token::Type);
    }

    if s.starts_with("support.type.property-name")
        || s.starts_with("punctuation.support.type.property-name")
        || s.starts_with("entity.other.attribute-name")
        || s.starts_with("variable.other.property")
        || s.starts_with("variable.other.member")
        || s.starts_with("variable.other.readwrite.member")
        || s.starts_with("variable.parameter")
        || s.starts_with("meta.object-literal.key")
        || s.starts_with("entity.name.tag.yaml")
    {
        return Some(Token::Prop);
    }

    if s.starts_with("entity.name.tag")
        || s.starts_with("entity.name.section")
        || s.starts_with("entity.name.namespace")
        || s.starts_with("entity.name.module")
        || s.starts_with("entity.other.inherited-class")
        || s.starts_with("support.class")
    {
        return Some(Token::Entity);
    }

    if s.starts_with("support.type") {
        return Some(Token::Type);
    }

    // Stop before an outer `string` scope when inside `${...}` interpolation.
    if s.starts_with("variable")
        || s.starts_with("meta.interpolation")
        || s.starts_with("meta.template.expression")
        || s.starts_with("meta.embedded")
    {
        return Some(Token::Fg);
    }

    if s.starts_with("string")
        || s.starts_with("constant.other.symbol")
        || s.starts_with("markup.inserted")
        || s.starts_with("markup.inline.raw")
    {
        return Some(Token::Str);
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn highlights_rust_and_nix_with_flexoki_classes_and_lines() {
        let rs = "/// Doc line\npub fn greet(name: &str) -> usize {\n    42\n}\n";
        let rs_html = highlight_code(rs, "rust");
        assert_eq!(rs_html.matches("<span class=\"line\">").count(), 4);
        assert!(rs_html.contains("tk-doc") || rs_html.contains("tk-comment"));
        assert!(rs_html.contains("tk-kw"));
        assert!(rs_html.contains("tk-fn"));
        assert!(rs_html.contains("tk-num"));

        let nix =
            "{ pkgs, ... }:\n{\n  services.viewer.enable = true;\n  package = \"hc-viewer\";\n}\n";
        let nix_html = highlight_code(nix, "nix");
        assert_eq!(nix_html.matches("<span class=\"line\">").count(), 5);
        assert!(nix_html.contains("tk-str"));
        assert!(nix_html.contains("tk-num") || nix_html.contains("tk-kw"));
    }

    #[test]
    fn the_line_cache_keeps_no_more_than_its_bytes() {
        let cached = || {
            let cache = LINE_CACHE.lock().unwrap_or_else(PoisonError::into_inner);
            cache.iter().map(|((_, c), _)| c.len()).sum::<usize>()
        };
        for i in 0..5 {
            let code = format!("{i}{}", "x".repeat(LINE_CACHE_BYTES / 3));
            assert_eq!(highlight_lines_cached(&code, "text")[0][0].text, code);
            assert!(cached() <= LINE_CACHE_BYTES);
        }
        let too_long = "x".repeat(LINE_CACHE_BYTES + 1);
        assert_eq!(
            highlight_lines_cached(&too_long, "text")[0][0].text,
            too_long
        );
        assert!(cached() <= LINE_CACHE_BYTES);
    }

    #[test]
    fn escapes_html_special_chars_inside_tokens() {
        let sh = "if [[ \"$a\" < \"$b\" && -n \"$c\" ]]; then echo '<ok>'; fi";
        let html = highlight_code(sh, "bash");
        assert!(!html.contains("<ok>"));
        assert!(html.contains("&lt;ok&gt;"));
        assert!(html.contains("&amp;&amp;"));
    }

    #[test]
    fn scope_cache_matches_repeated_highlights_across_languages() {
        let samples = [
            (
                "rust",
                "#[derive(Debug)]\npub fn add(a: i32, b: i32) -> i32 { a + b }\n",
            ),
            (
                "nix",
                "{ lib, pkgs }: pkgs.writeShellScriptBin \"hi\" ''echo ${pkgs.hello}''\n",
            ),
            (
                "typescript",
                "export const greet = (n: string) => `hi ${n}`;\n",
            ),
            ("yaml", "services:\n  viewer:\n    enable: true # comment\n"),
        ];
        for (lang, code) in samples {
            let first = highlight_code(code, lang);
            let second = highlight_code(code, lang);
            assert_eq!(first, second, "cached highlight mismatch for {lang}");
        }
    }
}
