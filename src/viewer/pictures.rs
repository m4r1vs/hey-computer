//! The pictures of cards, for the app and the overlay.

use std::sync::Arc;
use std::time::Duration;

use gtk4::{gdk, glib};

use super::stream::{CardPictureRequest, CardPictures, viewer_runtime};
use crate::transport::Transport;

const MAX_REMOTE: usize = 15 * 1024 * 1024;

type Loaded = Box<dyn FnOnce(Option<gdk::Texture>)>;

/// One that the daemon keeps.
pub fn load_stored(
    pictures: Arc<CardPictures>,
    transport: Option<Transport>,
    wanted: CardPictureRequest,
    then: Loaded,
) {
    load(then, async move {
        let (_, bytes) = pictures.get(&transport?, wanted).await.ok()?;
        Some(bytes.to_vec())
    });
}

/// One from the web.
pub fn load_remote(url: String, then: Loaded) {
    load(then, async move {
        if !(url.starts_with("https://") || url.starts_with("http://")) {
            return None;
        }
        let client = reqwest::Client::builder().timeout(Duration::from_secs(15));
        let answer = client.build().ok()?.get(&url).send().await.ok()?;
        let answer = answer.error_for_status().ok()?;
        let fits = |size: usize| size <= MAX_REMOTE;
        if !answer
            .content_length()
            .is_none_or(|size| fits(size as usize))
        {
            return None;
        }
        let bytes = answer.bytes().await.ok()?;
        fits(bytes.len()).then(|| bytes.to_vec())
    });
}

fn load(then: Loaded, bytes: impl Future<Output = Option<Vec<u8>>> + Send + 'static) {
    glib::spawn_future_local(async move {
        let bytes = match viewer_runtime() {
            Ok(runtime) => runtime.spawn(bytes).await.ok().flatten(),
            Err(_) => None,
        };
        let bytes = bytes.map(glib::Bytes::from_owned);
        then(bytes.and_then(|bytes| gdk::Texture::from_bytes(&bytes).ok()));
    });
}
