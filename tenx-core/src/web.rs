//! Decisions `tenx web` makes about a request, as functions over the request's
//! plain parts: whether it is authorised (token, cookie, `Origin`), how the
//! column is laid out for a page's width, and what a browser tab's grouped
//! session is called. The server (`src/web/`) does the I/O around them; the
//! wire contract is `docs/web-protocol.md`.

/// The cookie a page carries once it has shown the token.
pub const COOKIE: &str = "tenx_web";

/// The prefix of every browser tab's grouped session: `tenx-web-<id>`.
pub const SESSION_PREFIX: &str = "tenx-web-";

/// Equal, in time that depends only on the lengths — a token compared with
/// `==` stops at the first wrong byte, which is measurable from outside.
pub fn token_matches(given: &str, expected: &str) -> bool {
    if expected.is_empty() || given.len() != expected.len() {
        return false;
    }
    given.bytes().zip(expected.bytes()).fold(0u8, |acc, (a, b)| acc | (a ^ b)) == 0
}

/// The value of cookie `name` in a `Cookie` request header
/// (`a=1; tenx_web=…`).
pub fn cookie_value<'a>(header: &'a str, name: &str) -> Option<&'a str> {
    header.split(';').find_map(|pair| {
        let (k, v) = pair.trim().split_once('=')?;
        (k == name).then_some(v)
    })
}

/// Paths served without the cookie: the web app manifest and the icons it
/// names. Browsers fetch a manifest without credentials (unless the page asks
/// otherwise), and an installed PWA's icons the same way, so gating them only
/// breaks installing the page; they are the same bytes as the public logo.
pub fn public_path(path: &str) -> bool {
    matches!(
        path,
        "/manifest.webmanifest"
            | "/favicon.svg"
            | "/favicon-16.png"
            | "/favicon-32.png"
            | "/tenx-mark-256.png"
            | "/icon-192.png"
            | "/icon-512.png"
            | "/icon-maskable-512.png"
            | "/apple-touch-icon.png"
            | "/badge-96.png"
            // The service worker: static code with nothing in it, and an app
            // installed to an iPhone's Home Screen has a cookie jar of its own
            // until its first `?token=`.
            | "/sw.js"
    )
}

/// The manifest as a signed-in page gets it: `start_url` carries the token.
/// An app installed to an iPhone or iPad Home Screen keeps its own cookies,
/// apart from Safari's, so without this its first launch would land on the
/// "open the address tenx web printed" page; with it, the launch is the
/// token swap every browser starts with. Anything that isn't a JSON object
/// comes back as it was.
pub fn manifest_with_token(manifest: &str, token: &str) -> String {
    let Ok(mut v) = serde_json::from_str::<serde_json::Value>(manifest) else { return manifest.to_string() };
    let Some(obj) = v.as_object_mut() else { return manifest.to_string() };
    obj.insert("start_url".into(), serde_json::Value::String(format!("/?token={token}")));
    // The app's identity stays "/", whatever its start URL: rotating the
    // token must not make the installed app a different one.
    obj.entry("id").or_insert_with(|| serde_json::Value::String("/".into()));
    v.to_string()
}

/// The largest image `/paste` takes: a phone camera's full-size JPEG fits;
/// anything bigger is refused before it is written.
pub const PASTE_MAX_BYTES: usize = 25 * 1024 * 1024;

/// The most text `/clipboard/set` takes: far more than anyone copies by
/// hand, small enough that a mistake can't fill the Mac's memory.
pub const CLIPBOARD_MAX_BYTES: usize = 4 * 1024 * 1024;

/// The largest piece of text `/speak/audio` reads aloud: a piece is a few
/// sentences (`tts::pieces`), and Kokoro makes audio for all of it at once.
pub const SPEAK_MAX_BYTES: usize = 64 * 1024;

/// The largest answer `/secrets/answer` takes: a few names, values and a
/// passphrase — a certificate pasted as a value still fits.
pub const SECRETS_MAX_BYTES: usize = 256 * 1024;

/// How long a pasted image is kept. It only has to outlive the agent reading
/// it; older ones are swept on the next paste.
pub const PASTE_TTL: std::time::Duration = std::time::Duration::from_secs(24 * 3600);

/// The file extension a pasted image is saved under, by its `Content-Type` —
/// only the formats an agent can read (PNG, JPEG, GIF, WebP); anything else
/// is refused.
pub fn paste_ext(content_type: &str) -> Option<&'static str> {
    let mime = content_type.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    match mime.as_str() {
        "image/png" => Some("png"),
        "image/jpeg" | "image/jpg" => Some("jpg"),
        "image/gif" => Some("gif"),
        "image/webp" => Some("webp"),
        _ => None,
    }
}

/// The pasteboard type an image for `/clipboard/set` is written under, by
/// its `Content-Type` — the formats `/paste` takes; anything else is refused.
pub fn clip_image_uti(content_type: &str) -> Option<&'static str> {
    match paste_ext(content_type)? {
        "png" => Some("public.png"),
        "jpg" => Some("public.jpeg"),
        "gif" => Some("com.compuserve.gif"),
        _ => Some("org.webmproject.webp"),
    }
}

/// Whether a Linux clipboard offering these types holds text. Asked before
/// reading it: with an image alone, `wl-paste` and `xclip` hand over the
/// image's bytes as if they were the text.
pub fn clip_offers_text(offered: &str) -> bool {
    offered.lines().map(str::trim).any(|t| t.starts_with("text/plain") || matches!(t, "UTF8_STRING" | "STRING" | "TEXT"))
}

/// An image's `Content-Type` as the one name the clipboard programs know
/// it by (`image/jpg` is `image/jpeg`); `None` for a format `/paste` refuses.
pub fn clip_image_mime(content_type: &str) -> Option<&'static str> {
    match paste_ext(content_type)? {
        "png" => Some("image/png"),
        "jpg" => Some("image/jpeg"),
        "gif" => Some("image/gif"),
        _ => Some("image/webp"),
    }
}

/// The image format to read from a Linux clipboard, given the types it
/// offers (`wl-paste --list-types`, xclip's `TARGETS`: one per line) — the
/// first of the formats the sync carries.
pub fn clip_image_type(offered: &str) -> Option<&'static str> {
    ["image/png", "image/jpeg", "image/gif", "image/webp"].into_iter().find(|mime| offered.lines().any(|line| line.trim() == *mime))
}

/// How the clipboard sync names an image: the start of its SHA-256, as hex.
/// The page computes the same over the bytes it holds (`lib/clipsync.ts`),
/// so an image that came back from the other side is known and not sent
/// again.
pub fn clip_image_id(bytes: &[u8]) -> String {
    use sha2::Digest;
    hex(&sha2::Sha256::digest(bytes)[..16])
}

/// One word that is a web address or an image's file name: the text a copy
/// puts next to an image (Finder's file name, a browser's address). The
/// page's `namesImage` (`lib/clipboard.ts`) is the same rule.
pub fn names_image(text: &str) -> bool {
    let t = text.trim();
    if t.is_empty() || t.contains(char::is_whitespace) {
        return false;
    }
    let scheme = t.split_once("://").is_some_and(|(s, _)| {
        s.starts_with(|c: char| c.is_ascii_alphabetic()) && s.chars().all(|c| c.is_ascii_alphanumeric() || "_+.-".contains(c))
    });
    let lower = t.to_ascii_lowercase();
    scheme || [".png", ".jpg", ".jpeg", ".gif", ".heic", ".heif", ".webp", ".tif", ".tiff", ".bmp"].iter().any(|ext| lower.ends_with(ext))
}

/// A clipboard with an image and `text` syncs the image: text wins when
/// there is any (cells copied in a spreadsheet come with a picture of
/// them), unless it only names the image.
pub fn clip_prefers_image(text: &str) -> bool {
    text.trim().is_empty() || names_image(text)
}

/// Whether a signed-in request for `path` renews the cookie: loading the page
/// itself (`/`, an `.html` page) does, so a page or an installed app that is
/// used keeps its year-long sign-in for good — only `--rotate-token` ends it.
/// Assets and API calls don't: once per visit is enough.
pub fn renews_cookie(path: &str) -> bool {
    path == "/" || path.ends_with(".html")
}

/// Whether a request's cookie header carries the token.
pub fn cookie_ok(cookie_header: Option<&str>, token: &str) -> bool {
    cookie_header.and_then(|h| cookie_value(h, COOKIE)).is_some_and(|v| token_matches(v, token))
}

/// The `Set-Cookie` that hands the page the token: never readable by script
/// (`HttpOnly`), for the whole site, for a year that every visit renews.
/// `SameSite=Lax`, not `Strict`: a `Strict` cookie is left off a page load
/// that starts on another site or app (a link in a chat, a bookmark app), so
/// the page said "signed out" with the cookie still there. `Lax` still keeps
/// it off other sites' requests and form posts; the WebSocket has its own
/// `Origin` check (`origin_allowed`).
pub fn set_cookie(token: &str) -> String {
    format!("{COOKIE}={token}; Path=/; HttpOnly; SameSite=Lax; Max-Age=31536000")
}

/// What a page load carrying `?token=` gets.
#[derive(Debug, PartialEq, Eq)]
pub enum TokenQuery {
    /// The right token: set the cookie, drop the query.
    SignIn,
    /// A wrong token (an old address, a Home Screen app installed before
    /// `--rotate-token`) from a browser that is signed in anyway: drop the
    /// query and carry on, rather than refuse a working sign-in.
    Ignore,
    /// A wrong token and no sign-in: refused.
    Refuse,
}

pub fn token_query(given: &str, token: &str, cookie_ok: bool) -> TokenQuery {
    if token_matches(given, token) {
        TokenQuery::SignIn
    } else if cookie_ok {
        TokenQuery::Ignore
    } else {
        TokenQuery::Refuse
    }
}

/// The `Origin` a WebSocket upgrade must come from: the page this server
/// served (`http(s)://<Host>`), or one of the `--dev-origin`s (`next dev` on
/// another port). No `Origin` at all is refused — every browser sends one on
/// a WebSocket, so its absence means something that isn't a page of ours,
/// and any other page could otherwise drive your terminal through your
/// cookie (cross-site WebSocket hijacking; `SameSite` doesn't cover
/// WebSockets in every browser).
pub fn origin_allowed(origin: Option<&str>, host: Option<&str>, dev_origins: &[String]) -> bool {
    let Some(origin) = origin else { return false };
    let origin = origin.trim_end_matches('/');
    if dev_origins.iter().any(|d| d.trim_end_matches('/') == origin) {
        return true;
    }
    let Some(host) = host else { return false };
    origin == format!("http://{host}") || origin == format!("https://{host}")
}

/// Whether `origin` is one of the `--dev-origin`s.
pub fn is_dev_origin(origin: Option<&str>, dev_origins: &[String]) -> bool {
    origin.is_some_and(|o| dev_origins.iter().any(|d| d.trim_end_matches('/') == o.trim_end_matches('/')))
}

/// Whether a WebSocket upgrade may proceed: from an allowed origin, and
/// either with the cookie or — only from a dev origin, whose page can't have
/// the cookie of another port's server — with the token as `?token=`.
pub fn ws_authorized(cookie_ok: bool, query_token_ok: bool, origin_allowed: bool, dev_origin: bool) -> bool {
    origin_allowed && (cookie_ok || (dev_origin && query_token_ok))
}

/// Whether `host` (an address to listen on) only takes connections from this
/// machine — anything else gets a warning, since the page is a shell.
pub fn is_loopback(host: &str) -> bool {
    let h = host.trim_start_matches('[').trim_end_matches(']');
    h == "localhost" || h == "::1" || h.starts_with("127.")
}

/// What a tab does when its `tmux attach` ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AttachEnded {
    /// `tenx tmux restart` is rebuilding the server: wait for it, then attach.
    Wait,
    /// A different server runs now — a restart that finished before the tab
    /// noticed its attach had ended: attach to it.
    Reattach,
    /// The server is gone, or it is the same one (the tab's own session went
    /// away): the tab ends.
    End,
}

/// The tab's attach ended. `restarting`: a rebuild's marker is live;
/// `server_now`: the running server's pid, if any; `server_at_attach`: the
/// one the attach was made to. A restart is recognised by the new server,
/// not only by the marker, which is gone again once the rebuild is done — a
/// tab that noticed late (a busy machine) used to end there.
pub fn attach_ended(restarting: bool, server_now: Option<&str>, server_at_attach: Option<&str>) -> AttachEnded {
    if restarting {
        return AttachEnded::Wait;
    }
    match (server_now, server_at_attach) {
        (Some(now), Some(then)) if now != then => AttachEnded::Reattach,
        _ => AttachEnded::End,
    }
}

/// The column's layout for a page `page_cols` cells wide: its width
/// (`column::width`, the TUI's rule) and whether the page is narrow — under
/// `small_cols`, where the column is an overlay over the terminal rather
/// than beside it.
pub fn layout(page_cols: u16, configured: u16, small_cols: u16) -> (u16, bool) {
    let narrow = page_cols < small_cols;
    (crate::column::width(page_cols, configured), narrow)
}

/// The pane a narrow page (a phone) shows of a task window, zoomed: the
/// agent's — the first of `panes` (in window order) `is_agent` says runs one
/// — else the first pane, which is the agent's in the default layout. `None`
/// for a window of one pane, where zooming changes nothing. The other panes
/// stay a tmux key away (`prefix z`, `prefix o`).
pub fn zoom_pane(panes: &[String], is_agent: impl Fn(&str) -> bool) -> Option<&str> {
    if panes.len() < 2 {
        return None;
    }
    panes.iter().find(|p| is_agent(p)).or(panes.first()).map(String::as_str)
}

/// Whether `id` can name a tab's session: lowercase hex, 8–64 long. It comes
/// from the page (`?session=`), so it is checked before it reaches a tmux
/// target, where `:`/`.` and the like mean something.
pub fn valid_session_id(id: &str) -> bool {
    (8..=64).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// A column row's id (`<workspace>/<slug>`, as the page sends it) split into
/// the workspace's name and the task's slug. A slug never holds a `/`; a
/// workspace name might.
pub fn task_id(id: &str) -> Option<(&str, &str)> {
    let (ws, slug) = id.rsplit_once('/')?;
    let ok = !ws.is_empty() && !slug.is_empty() && slug != "." && slug != "..";
    ok.then_some((ws, slug))
}

/// The grouped session a tab with session id `id` attaches to.
pub fn session_name(id: &str) -> String {
    format!("{SESSION_PREFIX}{id}")
}

/// Lowercase hex of `bytes` — tokens and session ids.
pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The page's build id, sent in the socket's `hello`: a page that loaded with
/// one id and later hears another runs old code and reloads itself.
///
/// It is a digest of the embedded page — every file's path and content hash —
/// not the version: a test build (`make install`) carries the release's
/// version but may carry another page. A build that changed only the binary
/// keeps the id, and no open page reloads for nothing. The order the files
/// come in doesn't matter, and hidden and backup files don't count.
pub fn build_id<'a>(files: impl IntoIterator<Item = (&'a str, [u8; 32])>) -> String {
    use sha2::{Digest, Sha256};
    // A hidden or backup file (`.DS_Store`, `sw.js~`, copied from `public/`)
    // is no part of the page — the rule web/next.config.mjs's build name
    // follows too.
    let hidden = |path: &str| path.rsplit('/').next().is_some_and(|name| name.starts_with('.') || name.ends_with('~'));
    let mut files: Vec<_> = files.into_iter().filter(|(path, _)| !hidden(path)).collect();
    files.sort_unstable_by(|a, b| a.0.cmp(b.0));
    let mut digest = Sha256::new();
    for (path, hash) in files {
        // The length first, so no two lists of paths run together the same.
        digest.update((path.len() as u64).to_le_bytes());
        digest.update(path.as_bytes());
        digest.update(hash);
    }
    hex(&digest.finalize()[..8])
}

/// An HTML page as served: `<meta name="tenx-build" content="<id>">` right
/// after `<head>`, so the page knows the build it was loaded from — and not
/// merely the first one a socket names, which may be a server that restarted
/// after the page was fetched. A page without `<head>` is left as it is.
pub fn with_build_meta(html: &[u8], id: &str) -> Vec<u8> {
    const HEAD: &[u8] = b"<head>";
    let Some(at) = html.windows(HEAD.len()).position(|w| w == HEAD) else {
        return html.to_vec();
    };
    let at = at + HEAD.len();
    let meta = format!(r#"<meta name="tenx-build" content="{id}"/>"#);
    let mut out = Vec::with_capacity(html.len() + meta.len());
    out.extend_from_slice(&html[..at]);
    out.extend_from_slice(meta.as_bytes());
    out.extend_from_slice(&html[at..]);
    out
}

/// Whether a file of the page may be cached for good: Next's files under
/// `_next/static/` are named after their content — all but the build's
/// manifests (`<build id>/_buildManifest.js`, `_ssgManifest.js`, …), which
/// keep their name for as long as the source does (web/next.config.mjs),
/// while a build of the same source elsewhere may still write them
/// differently.
pub fn immutable_asset(path: &str) -> bool {
    path.starts_with("_next/static/") && !path.ends_with("Manifest.js")
}

/// The largest recording `/transcribe` takes: some 13 minutes of the page's
/// 16 kHz WAV.
pub const STT_MAX_BYTES: usize = 25 * 1024 * 1024;

/// A language the page may ask for: a Whisper code (`en`, `de`, `haw`) or
/// `auto`. Anything else is dropped rather than passed to the server.
pub fn stt_language(lang: &str) -> Option<&str> {
    let ok = lang == "auto" || ((2..=3).contains(&lang.len()) && lang.bytes().all(|b| b.is_ascii_lowercase()));
    ok.then_some(lang)
}

/// The text in a `whisper-server` answer (`response_format=json`:
/// `{"text": " …"}`), trimmed; or the server's `error`.
pub fn stt_text(body: &str) -> Result<String, String> {
    let v: serde_json::Value = serde_json::from_str(body).map_err(|_| format!("not JSON: {}", body.chars().take(200).collect::<String>()))?;
    if let Some(text) = v.get("text").and_then(|t| t.as_str()) {
        return Ok(text.trim().to_string());
    }
    Err(v.get("error").and_then(|e| e.as_str()).unwrap_or("no text in the answer").to_string())
}

/// `s` as a URL query value: everything but RFC 3986's unreserved
/// characters and `/` percent-encoded, so a workspace named `a&b` stays one
/// value (`URLSearchParams` decodes it).
pub fn query_value(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~' | b'/') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_query_value_keeps_its_ampersand_inside() {
        assert_eq!(query_value("acme/nightly-deps"), "acme/nightly-deps");
        assert_eq!(query_value("a&b c#d/x+y"), "a%26b%20c%23d/x%2By");
        assert_eq!(query_value("ü"), "%C3%BC");
    }

    use super::*;

    #[test]
    fn an_ended_attach_follows_a_restart_however_late_it_is_noticed() {
        use AttachEnded::*;
        // Noticed during the rebuild: wait for it.
        assert_eq!(attach_ended(true, None, Some("100")), Wait);
        assert_eq!(attach_ended(true, Some("100"), Some("100")), Wait);
        // Noticed after it: the marker is gone, a new server runs.
        assert_eq!(attach_ended(false, Some("200"), Some("100")), Reattach);
        // No server, or the same one: the tab ends.
        assert_eq!(attach_ended(false, None, Some("100")), End);
        assert_eq!(attach_ended(false, Some("100"), Some("100")), End);
        // The server the attach was made to is unknown: only a live
        // rebuild brings the tab back.
        assert_eq!(attach_ended(false, Some("200"), None), End);
    }

    #[test]
    fn token_matches_only_the_same_token() {
        assert!(token_matches("abc123", "abc123"));
        assert!(!token_matches("abc124", "abc123"));
        assert!(!token_matches("abc12", "abc123"));
        assert!(!token_matches("", ""), "an empty token never authorises");
    }

    #[test]
    fn cookie_is_found_among_others() {
        let h = "theme=dark; tenx_web=s3cret; other=1";
        assert_eq!(cookie_value(h, COOKIE), Some("s3cret"));
        assert!(cookie_ok(Some(h), "s3cret"));
        assert!(!cookie_ok(Some(h), "other"));
        assert!(!cookie_ok(Some("tenx_webx=s3cret"), "s3cret"));
        assert!(!cookie_ok(None, "s3cret"));
    }

    #[test]
    fn set_cookie_is_strict_and_http_only() {
        let c = set_cookie("t");
        assert!(c.starts_with("tenx_web=t;"));
        assert!(c.contains("HttpOnly") && c.contains("SameSite=Lax") && c.contains("Path=/"));
    }

    #[test]
    fn a_page_opened_from_another_site_keeps_its_cookie() {
        // Strict drops the cookie on a load that starts elsewhere.
        assert!(!set_cookie("t").contains("Strict"));
        assert!(set_cookie("t").contains("Max-Age=31536000"));
    }

    #[test]
    fn an_old_token_in_the_address_does_not_sign_a_signed_in_browser_out() {
        assert_eq!(token_query("good", "good", false), TokenQuery::SignIn);
        assert_eq!(token_query("good", "good", true), TokenQuery::SignIn);
        assert_eq!(token_query("old", "good", true), TokenQuery::Ignore);
        assert_eq!(token_query("old", "good", false), TokenQuery::Refuse);
    }

    #[test]
    fn origin_must_be_the_page_or_a_dev_origin() {
        let dev = vec!["http://localhost:3000".to_string()];
        assert!(origin_allowed(Some("http://127.0.0.1:7070"), Some("127.0.0.1:7070"), &[]));
        assert!(origin_allowed(Some("https://mbal.tail.ts.net"), Some("mbal.tail.ts.net"), &[]));
        assert!(origin_allowed(Some("http://localhost:3000/"), Some("127.0.0.1:7070"), &dev));
        assert!(!origin_allowed(Some("http://evil.example"), Some("127.0.0.1:7070"), &dev));
        assert!(!origin_allowed(None, Some("127.0.0.1:7070"), &dev), "no Origin is refused");
        assert!(!origin_allowed(Some("http://127.0.0.1:7070"), None, &[]));
    }

    #[test]
    fn query_token_only_counts_from_a_dev_origin() {
        assert!(ws_authorized(true, false, true, false));
        assert!(ws_authorized(false, true, true, true));
        assert!(!ws_authorized(false, true, true, false), "a ?token= from the page itself needs the cookie");
        assert!(!ws_authorized(true, true, false, true), "the origin check comes first");
    }

    #[test]
    fn loopback_hosts() {
        for h in ["127.0.0.1", "127.1.2.3", "localhost", "::1", "[::1]"] {
            assert!(is_loopback(h), "{h}");
        }
        for h in ["0.0.0.0", "100.64.0.1", "::", "mbal"] {
            assert!(!is_loopback(h), "{h}");
        }
    }

    #[test]
    fn layout_follows_the_tui() {
        assert_eq!(layout(200, 0, 100), (crate::column::width(200, 0), false));
        assert!(layout(60, 0, 100).1, "under 100 cells the column is an overlay");
    }

    #[test]
    fn a_phone_zooms_the_agent_pane() {
        let panes: Vec<String> = ["%1", "%2", "%3"].map(String::from).to_vec();
        assert_eq!(zoom_pane(&panes, |p| p == "%2"), Some("%2"), "a layout script put the agent second");
        assert_eq!(zoom_pane(&panes, |_| false), Some("%1"), "no session reported: the default layout's first pane");
        assert_eq!(zoom_pane(&panes[..1], |_| true), None, "an agent-only window has nothing to hide");
        assert_eq!(zoom_pane(&[], |_| true), None);
    }

    #[test]
    fn task_ids_split_on_the_last_slash() {
        assert_eq!(task_id("work/fix-login"), Some(("work", "fix-login")));
        assert_eq!(task_id("a/b/fix"), Some(("a/b", "fix")));
        for bad in ["fix", "/fix", "work/", "work/..", "work/."] {
            assert_eq!(task_id(bad), None, "{bad}");
        }
    }

    #[test]
    fn session_ids_are_short_hex() {
        assert!(valid_session_id("0123abcd"));
        assert!(!valid_session_id("0123abc"));
        assert!(!valid_session_id("0123ABCD"));
        assert!(!valid_session_id("tenx:1.0"));
        assert_eq!(session_name("0123abcd"), "tenx-web-0123abcd");
        assert_eq!(hex(&[0, 15, 255]), "000fff");
    }

    #[test]
    fn only_the_install_bits_skip_the_cookie() {
        assert!(public_path("/manifest.webmanifest"));
        assert!(public_path("/tenx-mark-256.png"));
        assert!(!public_path("/"));
        assert!(!public_path("/index.html"));
        assert!(!public_path("/_next/static/chunks/main.js"));
        assert!(!public_path("/manifest.webmanifest/../index.html"));
    }

    #[test]
    fn only_images_an_agent_reads_can_be_pasted() {
        assert_eq!(paste_ext("image/png"), Some("png"));
        assert_eq!(paste_ext("image/JPEG; charset=binary"), Some("jpg"));
        assert_eq!(paste_ext("image/webp"), Some("webp"));
        assert_eq!(paste_ext("image/svg+xml"), None, "a script can hide in an SVG");
        assert_eq!(paste_ext("text/plain"), None);
        assert_eq!(paste_ext(""), None);
    }

    #[test]
    fn a_clipboard_image_is_named_by_its_content_and_wins_over_its_own_name() {
        assert_eq!(clip_image_uti("image/png"), Some("public.png"));
        assert_eq!(clip_image_uti("image/jpeg"), Some("public.jpeg"));
        assert_eq!(clip_image_uti("image/gif"), Some("com.compuserve.gif"));
        assert_eq!(clip_image_uti("image/webp"), Some("org.webmproject.webp"));
        assert_eq!(clip_image_uti("image/svg+xml"), None);
        assert_eq!(clip_image_mime("image/JPG; q=1"), Some("image/jpeg"));
        assert!(clip_offers_text("TARGETS\nUTF8_STRING\n"));
        assert!(clip_offers_text("text/plain;charset=utf-8\nimage/png\n"));
        assert!(!clip_offers_text("TARGETS\nimage/png\n"));
        assert!(!clip_offers_text("text/html\n"));
        assert_eq!(clip_image_mime("image/tiff"), None);
        assert_eq!(clip_image_type("TARGETS\nimage/jpeg\nimage/png\n"), Some("image/png"));
        assert_eq!(clip_image_type("text/html\n image/webp \n"), Some("image/webp"));
        assert_eq!(clip_image_type("text/plain\nimage/svg+xml\nimage/pngx\n"), None);
        // SHA-256("abc"), its first 16 bytes.
        assert_eq!(clip_image_id(b"abc"), "ba7816bf8f01cfea414140de5dae2223");
        assert!(clip_prefers_image(""));
        assert!(clip_prefers_image(" \n"));
        assert!(clip_prefers_image("Screenshot.PNG"), "Finder's file name");
        assert!(clip_prefers_image("https://example.com/cat"), "a browser's address of the image");
        assert!(!clip_prefers_image("Q1\t12\nQ2\t14"), "spreadsheet cells come with a picture of them");
        assert!(!clip_prefers_image("see shot.png"));
        assert!(!names_image("://x"));
    }

    #[test]
    fn a_signed_in_manifest_starts_with_the_token() {
        let m = manifest_with_token(r#"{"name":"tenx","start_url":"/","id":"/"}"#, "abc");
        let v: serde_json::Value = serde_json::from_str(&m).unwrap();
        assert_eq!(v["start_url"], "/?token=abc");
        assert_eq!(v["id"], "/", "the app's identity doesn't change with the token");
        assert_eq!(manifest_with_token("not json", "abc"), "not json");
        assert!(public_path("/sw.js"));
        assert!(public_path("/icon-maskable-512.png"));
    }

    #[test]
    fn loading_the_page_renews_the_sign_in() {
        assert!(renews_cookie("/"));
        assert!(renews_cookie("/index.html"));
        assert!(!renews_cookie("/_next/static/chunks/app.js"));
        assert!(!renews_cookie("/manifest.webmanifest"));
        assert!(!renews_cookie("/push/key"));
    }

    #[test]
    fn stt_language_takes_codes_and_auto_only() {
        assert_eq!(stt_language("de"), Some("de"));
        assert_eq!(stt_language("haw"), Some("haw"));
        assert_eq!(stt_language("auto"), Some("auto"));
        assert_eq!(stt_language("DE"), None);
        assert_eq!(stt_language("en-US"), None);
        assert_eq!(stt_language("x"), None);
        assert_eq!(stt_language("de;rm"), None);
    }

    #[test]
    fn stt_text_trims_whisper_servers_leading_space() {
        assert_eq!(stt_text(r#"{"text":" Fix the login timeout.\n"}"#), Ok("Fix the login timeout.".into()));
        assert_eq!(stt_text(r#"{"error":"failed to read audio"}"#), Err("failed to read audio".into()));
        assert!(stt_text("<html>").unwrap_err().starts_with("not JSON"));
    }

    #[test]
    fn build_id_follows_the_page_and_ignores_the_order() {
        let a = [1u8; 32];
        let b = [2u8; 32];
        let id = build_id([("index.html", a), ("sw.js", b)]);
        assert_eq!(id.len(), 16);
        assert!(id.chars().all(|c| c.is_ascii_hexdigit()));
        // Same files in another order: the same build.
        assert_eq!(build_id([("sw.js", b), ("index.html", a)]), id);
        // A file's content changed, a file was added, or one renamed: another build.
        assert_ne!(build_id([("index.html", b), ("sw.js", b)]), id);
        assert_ne!(build_id([("index.html", a), ("sw.js", b), ("x.js", a)]), id);
        assert_ne!(build_id([("index.htm", a), ("sw.js", b)]), id);
        // Paths can't run together: "ab" + "c" is not "a" + "bc".
        assert_ne!(build_id([("ab", a), ("c", a)]), build_id([("a", a), ("bc", a)]));
        // A hidden file is no part of the page.
        assert_eq!(build_id([("index.html", a), ("sw.js", b), (".DS_Store", a), ("icons/.DS_Store", b), ("sw.js~", a)]), id);
        // No page at all still has an id.
        assert_eq!(build_id(std::iter::empty()).len(), 16);
    }

    #[test]
    fn build_meta_goes_first_in_the_head() {
        assert_eq!(
            with_build_meta(b"<!DOCTYPE html><html><head><title>t</title></head></html>", "ab12"),
            br#"<!DOCTYPE html><html><head><meta name="tenx-build" content="ab12"/><title>t</title></head></html>"#
        );
        assert_eq!(with_build_meta(b"<p>no head</p>", "ab12"), b"<p>no head</p>");
    }

    #[test]
    fn only_content_named_files_are_cached_for_good() {
        assert!(immutable_asset("_next/static/chunks/0cz1d0mv5g_q7.js"));
        assert!(immutable_asset("_next/static/media/font.4a1b.woff2"));
        assert!(immutable_asset("_next/static/css/2f3a.css"));
        assert!(!immutable_asset("_next/static/5df66dbae54534904071/_buildManifest.js"));
        assert!(!immutable_asset("_next/static/5df66dbae54534904071/_ssgManifest.js"));
        assert!(!immutable_asset("index.html"));
        assert!(!immutable_asset("sw.js"));
    }
}
