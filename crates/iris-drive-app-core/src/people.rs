//! One share-row appearance for all shells. The badge reports a local
//! follow relationship only. Never infer one from a name or an address.
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

use base64::{
    Engine,
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
};
use hmac::{Hmac, KeyInit, Mac};
use iris_drive_core::share_people_search::{cached_person, resolve_social_graph_root};
use iris_drive_core::{AppConfig, RankedShareContact, normalize_app_key_pubkey};
use serde::{Deserialize, Serialize};

use crate::state::UiPerson;

const SIDE: u32 = 64;
const MAX_IMAGES: usize = 128;
static IMAGES: LazyLock<Mutex<HashMap<String, String>>> = LazyLock::new(Mutex::default);

// Native search has a short-lived current-thread runtime. Keep slow thumbnails
// independent so a late response is available for the next search or member row.
static PHOTO_WORKER: LazyLock<Option<tokio::runtime::Runtime>> = LazyLock::new(|| {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .thread_name("drive-avatars")
        .enable_all()
        .build()
        .ok()
});
static LOADING: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(Mutex::default);

fn image(key: &str) -> Option<String> {
    IMAGES.lock().ok()?.get(key).cloned()
}

fn remember(key: String, png: String) {
    if let Ok(mut cache) = IMAGES.lock() {
        if cache.len() >= MAX_IMAGES
            && let Some(old) = cache.keys().next().cloned()
        {
            cache.remove(&old);
        }
        cache.insert(key, png);
    }
}

fn visual(seed: &str, distance: Option<u32>, picture: Option<&str>) -> UiPerson {
    let avatar_png = picture
        .and_then(image)
        .or_else(|| image(seed))
        .unwrap_or_else(|| {
            let png = identicon(seed);
            remember(seed.to_owned(), png.clone());
            png
        });
    let badge = match distance {
        Some(0) => "You",
        Some(1) => "Following",
        Some(2) => "Followed by your network",
        _ => "",
    };
    UiPerson {
        avatar_png,
        badge: badge.to_owned(),
        indirect: distance == Some(2),
    }
}

pub(crate) struct People<'a> {
    dir: &'a Path,
    root: Option<String>,
}

impl<'a> People<'a> {
    pub(crate) fn new(dir: &'a Path, config: &AppConfig) -> Self {
        Self {
            dir,
            root: resolve_social_graph_root(config),
        }
    }

    pub(crate) fn member(&self, hint: &str, profile: &str, is_self: bool) -> UiPerson {
        if is_self {
            return visual(self.root.as_deref().unwrap_or(profile), Some(0), None);
        }
        let Ok(key) = normalize_app_key_pubkey(hint) else {
            return visual(profile, None, None);
        };
        let (distance, person) = self
            .root
            .as_deref()
            .map_or_else(Default::default, |root| cached_person(self.dir, root, &key));
        visual(
            &key,
            distance,
            person.as_ref().and_then(|p| p.picture.as_deref()),
        )
    }
}

#[derive(Serialize, Deserialize)]
pub struct ShareSuggestion {
    #[serde(flatten)]
    pub contact: RankedShareContact,
    pub person: UiPerson,
}

pub(crate) async fn suggestions(contacts: Vec<RankedShareContact>) -> Vec<ShareSuggestion> {
    // Limit photo work to visible results. Never wait for a slow image host
    // or contact a URL supplied by a profile directly.
    let mut tasks = tokio::task::JoinSet::new();
    for contact in contacts.iter().take(8) {
        let Some(source) = contact.picture.as_deref() else {
            continue;
        };
        if image(source).is_some() {
            continue;
        }
        let Some(url) = proxy_url(source) else {
            continue;
        };
        let Some(worker) = PHOTO_WORKER.as_ref() else {
            break;
        };
        let source = source.to_owned();
        {
            let mut active = LOADING
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if active.len() >= 8 || !active.insert(source.clone()) {
                continue;
            }
        }
        let key = contact.pubkey.clone();
        tasks.spawn_on(
            async move {
                if let Some(png) = download(&url).await {
                    remember(key, png.clone());
                    remember(source.clone(), png);
                }
                LOADING
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .remove(&source);
            },
            worker.handle(),
        );
    }
    let _ = tokio::time::timeout(Duration::from_millis(150), async {
        while tasks.join_next().await.is_some() {}
    })
    .await;
    tasks.detach_all();
    contacts
        .into_iter()
        .map(|contact| ShareSuggestion {
            person: visual(
                &contact.pubkey,
                contact.follow_distance,
                contact.picture.as_deref(),
            ),
            contact,
        })
        .collect()
}

// Same public client defaults as @iris/svelte-ui/src/imgproxy.ts. A profile
// supplies only the encoded image source, never our HTTP destination.
fn proxy_url(source: &str) -> Option<String> {
    if source.len() > 2048 || source.chars().any(char::is_control) {
        return None;
    }
    let url = reqwest::Url::parse(source).ok()?;
    let domain = url.domain()?;
    if url.scheme() != "https"
        || !url.username().is_empty()
        || url.password().is_some()
        || !domain.contains('.')
        || domain.ends_with(".localhost")
        || domain == "imgproxy.iris.to"
    {
        return None;
    }
    let path = format!(
        "/rs:fill:{SIDE}:{SIDE}/dpr:1/{}.png",
        URL_SAFE_NO_PAD.encode(url.as_str())
    );
    let mut mac = Hmac::<sha2::Sha256>::new_from_slice(
        &hex::decode("f66233cb160ea07078ff28099bfa3e3e654bc10aa4a745e12176c433d79b8996").ok()?,
    )
    .ok()?;
    mac.update(
        &hex::decode("5e608e60945dcd2a787e8465d76ba34149894765061d39287609fb9d776caa0c").ok()?,
    );
    mac.update(path.as_bytes());
    let signature = URL_SAFE_NO_PAD.encode(mac.finalize().into_bytes());
    Some(format!("https://imgproxy.iris.to/{signature}{path}"))
}

async fn download(url: &str) -> Option<String> {
    static CLIENT: LazyLock<Option<reqwest::Client>> = LazyLock::new(|| {
        reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(3))
            .build()
            .ok()
    });
    let mut response = CLIENT
        .as_ref()?
        .get(url)
        .send()
        .await
        .ok()?
        .error_for_status()
        .ok()?;
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.ok()? {
        if bytes.len() + chunk.len() > 65_536 {
            return None;
        }
        bytes.extend_from_slice(&chunk);
    }
    photo(&bytes)
}

fn photo(bytes: &[u8]) -> Option<String> {
    let mut decoder = png::Decoder::new_with_limits(bytes, png::Limits { bytes: 1024 * 1024 });
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().ok()?;
    if reader.info().width != SIDE || reader.info().height != SIDE {
        return None;
    }
    let mut data = vec![0; reader.output_buffer_size()];
    let info = reader.next_frame(&mut data).ok()?;
    let mut pixels = Vec::with_capacity((SIDE * SIDE * 4) as usize);
    for pixel in data[..info.buffer_size()].chunks_exact(info.color_type.samples()) {
        let rgba = match pixel {
            [r, g, b, a] => [*r, *g, *b, *a],
            [r, g, b] => [*r, *g, *b, 255],
            [gray, a] => [*gray, *gray, *gray, *a],
            [gray] => [*gray, *gray, *gray, 255],
            _ => return None,
        };
        pixels.extend_from_slice(&rgba);
    }
    circle(pixels)
}

// Same mirrored five-by-five grid and HSL palette as Drive Web's
// minidenticons (50% saturation and lightness), from the canonical hex key.
fn identicon(seed: &str) -> String {
    let bits = seed.encode_utf16().fold(5_u32, |hash, ch| {
        (hash ^ u32::from(ch)).wrapping_mul(5).wrapping_neg()
    }) >> 2;
    let palette = [
        [191, 64, 64, 255],
        [191, 149, 64, 255],
        [149, 191, 64, 255],
        [64, 191, 64, 255],
        [64, 191, 149, 255],
        [64, 149, 191, 255],
        [64, 64, 191, 255],
        [149, 64, 191, 255],
        [191, 64, 149, 255],
    ];
    let mut pixels = [230, 234, 240, 255].repeat((SIDE * SIDE) as usize);
    for x in 0..5 {
        for y in 0..5 {
            if bits & (1 << (x.min(4 - x) * 5 + y)) == 0 {
                continue;
            }
            for dy in 0..8 {
                for dx in 0..8 {
                    let i = ((12 + y * 8 + dy) * 64 + 12 + x * 8 + dx) * 4;
                    pixels[i..i + 4].copy_from_slice(&palette[(bits % 9) as usize]);
                }
            }
        }
    }
    circle(pixels).unwrap_or_default()
}

fn circle(mut pixels: Vec<u8>) -> Option<String> {
    for (index, p) in pixels.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let index = u16::try_from(index).ok()?;
        let x = f32::from(index % 64) - 31.5;
        let y = f32::from(index / 64) - 31.5;
        let coverage = (32.5 - x.hypot(y)).clamp(0.0, 1.0);
        // Coverage can only reduce the original byte's opacity.
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let alpha = (f32::from(p[3]) * coverage).round() as u8;
        p[3] = alpha;
    }
    let mut png = Vec::new();
    let mut encoder = png::Encoder::new(&mut png, SIDE, SIDE);
    encoder.set_compression(png::Compression::Default);
    encoder.set_filter(png::FilterType::NoFilter);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder
        .write_header()
        .ok()?
        .write_image_data(&pixels)
        .ok()?;
    Some(STANDARD.encode(png))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_known_relationships_have_a_badge() {
        for (distance, label) in [
            (Some(0), "You"),
            (Some(1), "Following"),
            (Some(2), "Followed by your network"),
            (Some(3), ""),
            (None, ""),
        ] {
            let item = visual("test", distance, None);
            assert_eq!(item.badge, label);
            assert_eq!(item.indirect, distance == Some(2));
            assert!(photo(&STANDARD.decode(item.avatar_png).unwrap()).is_some());
        }
    }

    #[test]
    fn slow_photo_survives_the_end_of_a_native_search() {
        let (send, receive) = tokio::sync::oneshot::channel();
        let (notify, done) = std::sync::mpsc::channel();
        let search = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        search.block_on(async {
            let mut tasks = tokio::task::JoinSet::new();
            tasks.spawn_on(
                async move {
                    receive.await.unwrap();
                    let png = identicon("cached photo");
                    remember("test-photo-source".into(), png.clone());
                    notify.send(png).unwrap();
                },
                PHOTO_WORKER.as_ref().unwrap().handle(),
            );
            tasks.detach_all();
        });
        drop(search);
        send.send(()).unwrap();
        let png = done.recv_timeout(Duration::from_secs(3)).unwrap();
        assert_eq!(
            visual("another name", None, Some("test-photo-source")).avatar_png,
            png
        );
    }

    #[test]
    fn photos_use_only_the_iris_proxy() {
        for url in [
            "file:///etc/hosts",
            "http://localhost",
            "https://127.0.0.1/x",
            "https://user@example.com",
            "data:image/svg+xml,test",
        ] {
            assert!(proxy_url(url).is_none());
        }
        let url = proxy_url("https://example.com/photo.jpg").unwrap();
        assert!(url.starts_with("https://imgproxy.iris.to/"));
        assert!(!url.contains("example.com"));
        assert!(photo(b"not a photo").is_none());
    }
}
