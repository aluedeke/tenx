//! The page: `web/out` (the static Next.js export) embedded at build time,
//! or the stub build.rs writes when it wasn't built (`TENX_WEB_DIR`).

use axum::body::Body;
use axum::http::{header, StatusCode};
use axum::response::Response;

#[derive(rust_embed::RustEmbed)]
#[folder = "$TENX_WEB_DIR"]
struct Page;

/// The embedded file for a request path: `/` is `index.html`, and a
/// directory-style route of the export (`/foo`) is `foo.html` or
/// `foo/index.html`.
pub fn get(path: &str) -> Option<Response> {
    let path = path.trim_start_matches('/');
    let candidates = if path.is_empty() {
        vec!["index.html".to_string()]
    } else {
        vec![path.to_string(), format!("{path}.html"), format!("{}/index.html", path.trim_end_matches('/'))]
    };
    candidates.iter().find_map(|p| {
        let file = Page::get(p)?;
        let mime = file.metadata.mimetype().to_string();
        // A page says which build it is (`tenx_core::web::with_build_meta`).
        let body = if mime.starts_with("text/html") {
            Body::from(tenx_core::web::with_build_meta(&file.data, build_id()))
        } else {
            Body::from(file.data.into_owned())
        };
        let cache = if tenx_core::web::immutable_asset(p) { "public, max-age=31536000, immutable" } else { "no-cache" };
        Response::builder()
            .status(StatusCode::OK)
            .header(header::CONTENT_TYPE, mime)
            .header(header::CACHE_CONTROL, cache)
            .body(body)
            .ok()
    })
}

/// An embedded file's text, for the few the server rewrites (the manifest).
pub fn text(path: &str) -> Option<String> {
    let file = Page::get(path.trim_start_matches('/'))?;
    String::from_utf8(file.data.into_owned()).ok()
}

/// The embedded page's build id (`tenx_core::web::build_id`), worked out
/// once: the socket's `hello` carries it, and an open page that loaded
/// another reloads itself.
pub fn build_id() -> &'static str {
    static ID: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    ID.get_or_init(|| {
        let files: Vec<(String, [u8; 32])> = Page::iter()
            .filter_map(|p| Page::get(&p).map(|f| (p.to_string(), f.metadata.sha256_hash())))
            .collect();
        tenx_core::web::build_id(files.iter().map(|(p, h)| (p.as_str(), *h)))
    })
}
