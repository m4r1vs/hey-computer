//! Syntax highlighting into token runs, and those into `.line` + `.tk-*` spans.
//!
//! `two-face`'s extended TextMate grammars name the scopes of each piece of code
//! (`syntect`), and [`crate::tokens`] turns those into the kinds of [`Token`].

use std::borrow::Cow;
use std::sync::{Mutex, OnceLock, PoisonError};

use serde::Serialize;
use syntect::parsing::{ParseState, ScopeStack, SyntaxReference, SyntaxSet};
use syntect::util::LinesWithEndings;

use crate::tokens::push_tokens;

static SYNTAX_SET: OnceLock<SyntaxSet> = OnceLock::new();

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

/// What a piece of code is. What Neovim colors alike is one kind, so that these are
/// all the looks there are: `assets/code.json` has the look of each by its name here,
/// for every host. Rust itself needs only the names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Token {
    /// Also names without a meaning of their own, brackets and commas.
    Fg,
    Comment,
    Kw,
    /// The keywords that begin a type: `struct`, `class`.
    Decl,
    Num,
    Op,
    Type,
    /// The types a language brings along.
    Prim,
    Str,
    Fn,
    /// Constants, enum variants that are built in, `self`, escapes in strings.
    Const,
    /// Macros, attributes, and `true` and `false`.
    Meta,
    Module,
    /// A line that a diff takes away. One that it adds is a [`Token::Str`].
    Del,
    /// The rest is for Markdown.
    Title,
    Strong,
    Em,
}

impl Token {
    pub const ALL: [Self; 17] = [
        Self::Fg,
        Self::Comment,
        Self::Kw,
        Self::Decl,
        Self::Num,
        Self::Op,
        Self::Type,
        Self::Prim,
        Self::Str,
        Self::Fn,
        Self::Const,
        Self::Meta,
        Self::Module,
        Self::Del,
        Self::Title,
        Self::Strong,
        Self::Em,
    ];

    pub fn css_class(self) -> &'static str {
        match self {
            Self::Fg => "tk-fg",
            Self::Comment => "tk-comment",
            Self::Kw => "tk-kw",
            Self::Decl => "tk-decl",
            Self::Num => "tk-num",
            Self::Op => "tk-op",
            Self::Type => "tk-type",
            Self::Prim => "tk-prim",
            Self::Str => "tk-str",
            Self::Fn => "tk-fn",
            Self::Const => "tk-const",
            Self::Meta => "tk-meta",
            Self::Module => "tk-module",
            Self::Del => "tk-del",
            Self::Title => "tk-title",
            Self::Strong => "tk-strong",
            Self::Em => "tk-em",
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
    let syntax = resolve_syntax(ss, lang);
    let mut parse_state = ParseState::new(syntax);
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
        let parse_input = without_endless_signs(&syntax.name, parse_input);
        let mut runs = Vec::new();
        let is_first_line = lines.is_empty();
        match parse_state.parse_line(&parse_input, ss) {
            Ok(ops) => {
                let mut pos = 0usize;
                for (offset, op) in ops {
                    let end = offset.min(text.len());
                    if end > pos {
                        push_tokens(&mut runs, &scope_stack, text, pos..end, is_first_line);
                        pos = end;
                    }
                    let _ = scope_stack.apply(&op);
                }
                push_tokens(
                    &mut runs,
                    &scope_stack,
                    text,
                    pos..text.len(),
                    is_first_line,
                );
            }
            Err(_) => push_run(&mut runs, Token::Fg, text),
        }
        lines.push(runs);
    }
    lines
}

/// The line as `parse_line` can read it without hanging, as long as it was.
///
/// `syntect` stops a grammar that goes back and forth without reading anything only
/// for `push` and `pop`, not for `set`. Of all grammars in this release of `two-face`
/// only Scala's still does that, at an `@` before a sign, as in `A @+ B`: it looks like
/// an annotation and then is none. Such an `@` is a space for the grammar. The line is
/// still read, since it may end a comment or a string. The other two names are the
/// grammars with Scala in them.
///
/// Look for more such places with each update of `two-face` or `syntect`.
fn without_endless_signs<'a>(syntax: &str, line: Cow<'a, str>) -> Cow<'a, str> {
    // Rust counts letters in circles and squares as letters, the grammar as signs.
    let is_sign = |c: char| {
        matches!(
            c,
            '\u{24b6}'..='\u{24e9}'
                | '\u{1f130}'..='\u{1f149}'
                | '\u{1f150}'..='\u{1f169}'
                | '\u{1f170}'..='\u{1f189}'
        ) || !c.is_whitespace() && !c.is_alphanumeric() && !"[](){}'\";,.`_".contains(c)
    };
    if !line.contains('@') || !matches!(syntax, "Scala" | "MediaWiki" | "Typst") {
        return line;
    }
    let mut chars = line.chars().peekable();
    let mut safe = String::with_capacity(line.len());
    while let Some(c) = chars.next() {
        let is_endless = c == '@' && chars.peek().copied().is_some_and(is_sign);
        safe.push(if is_endless { ' ' } else { c });
    }
    Cow::Owned(safe)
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

pub(crate) fn push_run(runs: &mut Vec<TokenRun>, token: Token, text: &str) {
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

#[cfg(test)]
mod tests {
    use std::sync::mpsc::RecvTimeoutError;

    use super::*;

    #[test]
    fn every_line_is_a_line_and_every_run_has_its_class() {
        assert_eq!(
            highlight_code("/// Doc\nfn one() {\n\n}\n", "rust"),
            "<span class=\"line\"><span class=\"tk-comment\">/// Doc</span></span>\n\
             <span class=\"line\"><span class=\"tk-kw\">fn</span><span class=\"tk-fg\"> </span>\
             <span class=\"tk-fn\">one</span><span class=\"tk-fg\">() {</span></span>\n\
             <span class=\"line\"></span>\n\
             <span class=\"line\"><span class=\"tk-fg\">}</span></span>"
        );
    }

    /// In a process of its own: a thread that hangs cannot be stopped, and a test that
    /// hangs says nothing.
    #[test]
    fn no_grammar_hangs() {
        const CHILD: &str = "HC_TEST_GRAMMARS";
        if std::env::var_os(CHILD).is_some() {
            let langs = "js jsx ts tsx html svelte vue php md rust nix bash python json yaml toml css scss c cpp \
                go sql diff kotlin swift lua java ruby fish gdscript scala typst mediawiki";
            for lang in langs.split(' ') {
                for code in [
                    "foo /* c */",
                    "a = b /*",
                    "return x /*\n y */",
                    "export default foo /* b",
                    "<script>\nfoo /* a",
                    "```js\nfoo /* a\n```\n```scala\nclass A @- b\n```",
                    "class A @- b",
                    "type A = B @+ C",
                    "type A = (B @@ C)",
                    "type A = B @Ⓐ C",
                    "class A @🅰 b",
                    "```scala\nclass A @🅰 b\n```",
                    "<syntaxhighlight lang=\"scala\">class A @- b",
                    "def f() -> : x",
                    "x = { : = , }",
                    "echo \"$(a $( \"$(",
                ] {
                    eprintln!("{lang}: {code:?}");
                    highlight_lines(code, lang);
                }
            }
            return;
        }
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "highlight::tests::no_grammar_hangs",
                "--exact",
                "--nocapture",
            ])
            .env(CHILD, "1")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let stderr = std::io::BufReader::new(child.stderr.take().unwrap());
        let (tell, told) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for line in std::io::BufRead::lines(stderr).map_while(Result::ok) {
                let _ = tell.send(line);
            }
        });
        let mut said: Vec<String> = Vec::new();
        loop {
            // For one snippet, so that a slow machine is not taken for a hang.
            match told.recv_timeout(std::time::Duration::from_secs(60)) {
                Ok(line) => said.push(line),
                Err(RecvTimeoutError::Disconnected) => break,
                Err(RecvTimeoutError::Timeout) => {
                    child.kill().unwrap();
                    child.wait().unwrap();
                    panic!("hangs at {:?}", said.last());
                }
            }
        }
        assert!(child.wait().unwrap().success(), "{said:#?}");
        assert!(
            said.last()
                .is_some_and(|last| last.starts_with("mediawiki")),
            "{said:#?}"
        );
    }

    /// Among them lines that end a comment or a string.
    #[test]
    fn what_follows_a_line_that_would_hang_keeps_its_colors() {
        let val = highlight_lines("val a = 1", "scala");
        for before in [
            "type A = B @+ C",
            "type A = B @Ⓐ C",
            "/** a\n * b@*/",
            "val q = \"\"\"\n a\n @-x\"\"\"",
        ] {
            let lines = highlight_lines(&format!("{before}\nval a = 1"), "scala");
            assert_eq!(lines.last(), val.first(), "after {before:?}");
            let text: String = lines[..lines.len() - 1]
                .iter()
                .map(|runs| runs.iter().map(|run| run.text.as_str()).collect::<String>())
                .collect::<Vec<_>>()
                .join("\n");
            assert_eq!(text, before);
        }
        let lines = highlight_lines("type A = B @+ C", "scala");
        assert_eq!(lines[0][0].token, Token::Decl);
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
