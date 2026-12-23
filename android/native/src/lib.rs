//! JNI entry points of `io.github.m4r1vs.heycomputer.markdown.MarkdownNative`.
//!
//! No logic lives here. Text crosses as UTF-8 byte arrays, because JNI strings are modified UTF-8.
//! Every failure is `null`, a panic included, and the app then shows the source text. Nothing is
//! logged, not even by the panic hook: a message can quote the text it is about.

use std::sync::Once;

use jni::objects::{JByteArray, JObject};
use jni::sys::jboolean;
use jni::{EnvUnowned, Outcome};

/// The only place that knows the shared crate.
mod markdown {
    // TODO: `hc_markdown::parse` + serde_json, `plain_text` and `layout_math` + serde_json.
    pub fn parse(_markdown: &str) -> Option<Vec<u8>> {
        Some(br#"{"blocks":[]}"#.to_vec())
    }

    pub fn plain_text(markdown: &str) -> Option<Vec<u8>> {
        Some(markdown.as_bytes().to_vec())
    }

    pub fn layout_math(_tex: &str, _display: bool) -> Option<Vec<u8>> {
        None
    }
}

fn call<'local>(
    mut env: EnvUnowned<'local>,
    input: &JByteArray<'local>,
    render: impl FnOnce(&str) -> Option<Vec<u8>>,
) -> JByteArray<'local> {
    static SILENCE_PANICS: Once = Once::new();
    SILENCE_PANICS.call_once(|| std::panic::set_hook(Box::new(|_| {})));

    let outcome = env
        .with_env(|env| -> jni::errors::Result<_> {
            let bytes = env.convert_byte_array(input)?;
            match std::str::from_utf8(&bytes).ok().and_then(render) {
                Some(output) => env
                    .byte_array_from_slice(&output)
                    // Out of memory in the Java heap: `null` like the rest, not thrown.
                    .inspect_err(|_| env.exception_clear()),
                None => Ok(JByteArray::default()),
            }
        })
        .into_outcome();
    match outcome {
        Outcome::Ok(output) => output,
        Outcome::Err(_) | Outcome::Panic(_) => JByteArray::default(),
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_m4r1vs_heycomputer_markdown_MarkdownNative_parse<'local>(
    env: EnvUnowned<'local>,
    _this: JObject<'local>,
    utf8: JByteArray<'local>,
) -> JByteArray<'local> {
    call(env, &utf8, markdown::parse)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_m4r1vs_heycomputer_markdown_MarkdownNative_plainText<
    'local,
>(
    env: EnvUnowned<'local>,
    _this: JObject<'local>,
    utf8: JByteArray<'local>,
) -> JByteArray<'local> {
    call(env, &utf8, markdown::plain_text)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_m4r1vs_heycomputer_markdown_MarkdownNative_layoutMath<
    'local,
>(
    env: EnvUnowned<'local>,
    _this: JObject<'local>,
    tex_utf8: JByteArray<'local>,
    display: jboolean,
) -> JByteArray<'local> {
    call(env, &tex_utf8, |tex| markdown::layout_math(tex, display))
}
