//! The HTTP side of `tenx web` (`docs/web-protocol.md`): the page behind
//! the token cookie, and `/ws`, one WebSocket per browser tab carrying its
//! terminal (binary frames) and its column (JSON text frames) to and from
//! the tab's driver thread (`tab`).

use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Query, State};
use axum::http::{header, HeaderMap, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::extract::DefaultBodyLimit;
use axum::routing::{get, post};
use axum::Router;
use serde::Deserialize;
use tenx_core::web;

use super::clipboard::Clip;
use super::tab::{Input, Output, Tabs};

pub(super) struct App {
    pub(super) token: String,
    /// `/mcp`'s bearer token (`mcp.rs`), never the page's.
    pub(super) mcp_token: String,
    pub(super) dev_origins: Vec<String>,
    pub(super) tabs: Arc<Tabs>,
    pub(super) push: Arc<crate::push::Push>,
    /// `/mcp`'s sessions and their event streams.
    pub(super) hub: Arc<super::events::Hub>,
}

pub(super) async fn serve(listener: std::net::TcpListener, app: Arc<App>) -> Result<()> {
    let tabs = app.tabs.clone();
    let router = Router::new()
        .route("/ws", get(ws))
        .route("/speech", get(speech))
        .route("/paste", post(paste).layer(DefaultBodyLimit::max(web::PASTE_MAX_BYTES)))
        .route("/clipboard/get", post(clipboard_get))
        .route("/clipboard/image", post(clipboard_image))
        .route("/clipboard/set", post(clipboard_set).layer(DefaultBodyLimit::max(web::PASTE_MAX_BYTES)))
        .route("/secrets", post(secrets_sitting))
        .route("/secrets/answer", post(secrets_answer).layer(DefaultBodyLimit::max(web::SECRETS_MAX_BYTES)))
        .route("/schedules/answer", post(schedule_answer).layer(DefaultBodyLimit::max(4096)))
        .route("/speak", post(speak))
        .route("/speak/audio", post(speak_audio).layer(DefaultBodyLimit::max(web::SPEAK_MAX_BYTES)))
        .route("/transcribe", post(transcribe).layer(DefaultBodyLimit::max(web::STT_MAX_BYTES)))
        .route("/push/key", get(push_key))
        .route("/push/subscribe", post(push_subscribe))
        .route("/push/unsubscribe", post(push_unsubscribe))
        .route("/push/test", post(push_test))
        .route("/push/apns/subscribe", post(apns_subscribe))
        .route("/push/apns/unsubscribe", post(apns_unsubscribe))
        .route(
            "/mcp",
            post(super::mcp::post).get(super::mcp::get).delete(super::mcp::delete).layer(DefaultBodyLimit::max(tenx_core::mcp::MAX_BYTES)),
        )
        .fallback(get(page))
        .with_state(app);
    let listener = tokio::net::TcpListener::from_std(listener)?;
    // Not axum's graceful shutdown: it would wait for every open WebSocket,
    // and a browser tab never closes its own.
    let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    tokio::select! {
        served = axum::serve(listener, router) => served?,
        _ = tokio::signal::ctrl_c() => {}
        _ = term.recv() => {}
    }
    // Every tab's grouped session goes with the server; give the drivers a
    // moment to kill them, so none is left behind for the next run to sweep.
    let ended = tabs.close_all();
    let deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < deadline && !ended.iter().all(|t| t.dead.load(std::sync::atomic::Ordering::SeqCst)) {
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    Ok(())
}

/// Anything but `/ws`: the page, once the browser has the cookie. `?token=`
/// is swapped for it and dropped from the address bar.
async fn page(State(app): State<Arc<App>>, uri: Uri, headers: HeaderMap) -> Response {
    if let Some(given) = uri.query().and_then(|q| query_param(q, "token")) {
        let signed_in = web::cookie_ok(header_str(&headers, header::COOKIE), &app.token);
        let mut redirect = Response::builder()
            .status(StatusCode::SEE_OTHER)
            .header(header::LOCATION, uri.path())
            .header(header::REFERRER_POLICY, "no-referrer");
        match web::token_query(given, &app.token, signed_in) {
            web::TokenQuery::Refuse => return unauthorized("That token isn't this server's (rotated?)."),
            web::TokenQuery::SignIn => redirect = redirect.header(header::SET_COOKIE, web::set_cookie(&app.token)),
            web::TokenQuery::Ignore => {}
        }
        return redirect.body(axum::body::Body::empty()).unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response());
    }
    if !web::public_path(uri.path()) && !web::cookie_ok(header_str(&headers, header::COOKIE), &app.token) {
        return unauthorized("Open the address <code>tenx web</code> printed (the one with <code>?token=</code>).");
    }
    if uri.path() == "/manifest.webmanifest"
        && web::cookie_ok(header_str(&headers, header::COOKIE), &app.token)
        && let Some(text) = super::assets::text(uri.path())
    {
        let body = web::manifest_with_token(&text, &app.token);
        return ([(header::CONTENT_TYPE, "application/manifest+json"), (header::CACHE_CONTROL, "no-store")], body).into_response();
    }
    let mut response = super::assets::get(uri.path()).unwrap_or_else(|| StatusCode::NOT_FOUND.into_response());
    let h = response.headers_mut();
    h.insert(header::X_CONTENT_TYPE_OPTIONS, header::HeaderValue::from_static("nosniff"));
    h.insert(header::REFERRER_POLICY, header::HeaderValue::from_static("no-referrer"));
    // Every visit to the page starts the cookie's year again, so a page (or a
    // Home Screen app) in use never signs out; the token itself is the same
    // across restarts (`token::load_or_create`).
    if web::renews_cookie(uri.path())
        && web::cookie_ok(header_str(&headers, header::COOKIE), &app.token)
        && let Ok(v) = header::HeaderValue::from_str(&web::set_cookie(&app.token))
    {
        h.insert(header::SET_COOKIE, v);
    }
    response
}

fn unauthorized(why: &str) -> Response {
    // A form too: an app on a phone's Home Screen that lost its cookie has no
    // address bar to paste the `?token=` address into.
    let body = format!(
        "<!doctype html><meta charset=utf-8><meta name=viewport content=\"width=device-width,initial-scale=1\"><title>tenx</title>\
         <body style=\"background:#171820;color:#d6dbe3;font:14px/1.6 ui-monospace,Menlo,monospace;padding:2em\">\
         <p>{why}</p>\
         <form method=get action=/><p>or paste its token:</p>\
         <input name=token autocomplete=off autocapitalize=off spellcheck=false \
         style=\"width:100%;max-width:36em;font:inherit;padding:.5em;background:#101117;color:inherit;border:1px solid #343a46;border-radius:6px\">\
         <p><button style=\"font:inherit;padding:.4em 1em\">open</button></p></form></body>"
    );
    (StatusCode::UNAUTHORIZED, [(header::CONTENT_TYPE, "text/html; charset=utf-8"), (header::CACHE_CONTROL, "no-store")], body)
        .into_response()
}

#[derive(Deserialize)]
struct WsQuery {
    session: Option<String>,
    token: Option<String>,
    /// `/transcribe`: the language spoken (a Whisper code or `auto`).
    language: Option<String>,
    /// `/speak`, `/secrets`: the task (a column row's id).
    task: Option<String>,
    /// `/clipboard/image`: the image, as `/clipboard/get` named it.
    id: Option<String>,
    /// `/ws`: `1` when the page applies `patch` messages; else it gets every
    /// view whole.
    patch: Option<String>,
}

async fn ws(State(app): State<Arc<App>>, Query(q): Query<WsQuery>, headers: HeaderMap, upgrade: WebSocketUpgrade) -> Response {
    let origin = header_str(&headers, header::ORIGIN);
    let allowed = web::origin_allowed(origin, header_str(&headers, header::HOST), &app.dev_origins);
    let dev = web::is_dev_origin(origin, &app.dev_origins);
    let cookie = web::cookie_ok(header_str(&headers, header::COOKIE), &app.token);
    let query_token = q.token.as_deref().is_some_and(|t| web::token_matches(t, &app.token));
    if !web::ws_authorized(cookie, query_token, allowed, dev) {
        return if allowed { StatusCode::UNAUTHORIZED } else { StatusCode::FORBIDDEN }.into_response();
    }
    let patch = q.patch.as_deref() == Some("1");
    upgrade.on_upgrade(move |socket| connection(app, socket, q.session, patch))
}

/// `/speech[?language=]`: live dictation, one socket per recording
/// (`dictate.rs`). Guarded like `/ws`.
async fn speech(State(app): State<Arc<App>>, Query(q): Query<WsQuery>, headers: HeaderMap, upgrade: WebSocketUpgrade) -> Response {
    if let Err(refused) = authorize(&app, &q, &headers) {
        return *refused;
    }
    let language = q.language.as_deref().and_then(web::stt_language).map(str::to_string);
    upgrade.on_upgrade(move |socket| super::dictate::session(socket, language))
}

/// `POST /paste[?token=]`: an image for the agent (`paste.rs`). Guarded like
/// `/ws` — the cookie (or a dev origin's token) and an allowed `Origin` — so
/// another site can't write files here. Answers `{"path": …}`.
async fn paste(State(app): State<Arc<App>>, Query(q): Query<WsQuery>, headers: HeaderMap, body: axum::body::Bytes) -> Response {
    if let Err(refused) = authorize(&app, &q, &headers) {
        return *refused;
    }
    let content_type = header_str(&headers, header::CONTENT_TYPE).unwrap_or("").to_string();
    let saved = tokio::task::spawn_blocking(move || super::paste::save(&content_type, &body)).await;
    match saved {
        Ok(Ok(path)) => {
            ([(header::CONTENT_TYPE, "application/json")], serde_json::json!({ "path": path }).to_string()).into_response()
        }
        Ok(Err(e)) => (StatusCode::UNSUPPORTED_MEDIA_TYPE, format!("{e:#}")).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

/// `POST /clipboard/get`: what is on this machine's clipboard
/// (`clipboard.rs`): `{"text": …}`, or `{"text": "", "image": {id, type,
/// bytes}}` for an image, whose bytes `/clipboard/image` hands over. A POST,
/// guarded like `/paste`, so a same-origin request still carries its
/// `Origin` — a clipboard holds passwords. `502` when there is no clipboard
/// program.
async fn clipboard_get(State(app): State<Arc<App>>, Query(q): Query<WsQuery>, headers: HeaderMap) -> Response {
    if let Err(refused) = authorize(&app, &q, &headers) {
        return *refused;
    }
    match tokio::task::spawn_blocking(super::clipboard::get).await {
        Ok(Ok(Clip::Text(text))) => json(serde_json::json!({ "text": text })),
        Ok(Ok(Clip::Image(image))) => {
            json(serde_json::json!({ "text": "", "image": { "id": image.id, "type": image.mime, "bytes": image.bytes.len() } }))
        }
        Ok(Err(e)) => (StatusCode::BAD_GATEWAY, format!("{e:#}")).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

/// `POST /clipboard/image?id=`: the image `/clipboard/get` named `id`.
/// `404` when the clipboard holds something else by now.
async fn clipboard_image(State(app): State<Arc<App>>, Query(q): Query<WsQuery>, headers: HeaderMap) -> Response {
    if let Err(refused) = authorize(&app, &q, &headers) {
        return *refused;
    }
    let id = q.id.unwrap_or_default();
    match tokio::task::spawn_blocking(move || super::clipboard::image(&id)).await {
        Ok(Ok(Some(image))) => ([(header::CONTENT_TYPE, image.mime.clone())], image.bytes).into_response(),
        Ok(Ok(None)) => (StatusCode::NOT_FOUND, "the clipboard holds something else now").into_response(),
        Ok(Err(e)) => (StatusCode::BAD_GATEWAY, format!("{e:#}")).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

/// `POST /clipboard/set`: the body onto this machine's clipboard — an image
/// by its `Content-Type` (answered with the `id` `/clipboard/get` names it
/// by), else UTF-8 text. `400` for text that isn't UTF-8, `413` for too
/// much of it, `415` for an image format the clipboard doesn't take, `502`
/// when there is no clipboard program.
async fn clipboard_set(State(app): State<Arc<App>>, Query(q): Query<WsQuery>, headers: HeaderMap, body: axum::body::Bytes) -> Response {
    if let Err(refused) = authorize(&app, &q, &headers) {
        return *refused;
    }
    let content_type = header_str(&headers, header::CONTENT_TYPE).unwrap_or("").to_string();
    let image = content_type.trim_start().to_ascii_lowercase().starts_with("image/");
    if image && web::clip_image_uti(&content_type).is_none() {
        return (StatusCode::UNSUPPORTED_MEDIA_TYPE, format!("not an image the clipboard takes: {content_type:?}")).into_response();
    }
    let set = if image {
        tokio::task::spawn_blocking(move || super::clipboard::set_image(&content_type, &body).map(Some)).await
    } else {
        if body.len() > web::CLIPBOARD_MAX_BYTES {
            return (StatusCode::PAYLOAD_TOO_LARGE, "too much text").into_response();
        }
        let Ok(text) = String::from_utf8(body.to_vec()) else {
            return (StatusCode::BAD_REQUEST, "not UTF-8 text").into_response();
        };
        tokio::task::spawn_blocking(move || super::clipboard::set(&text).map(|()| None)).await
    };
    match set {
        Ok(Ok(Some(id))) => json(serde_json::json!({ "ok": true, "id": id })),
        Ok(Ok(None)) => json(serde_json::json!({ "ok": true })),
        Ok(Err(e)) => (StatusCode::BAD_GATEWAY, format!("{e:#}")).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

/// `POST /transcribe[?language=]`: a recording (the body, its
/// `Content-Type`) → `{"text": …}`, from the speech server on this machine
/// (`transcribe.rs`). Guarded like `/paste`. `502` when the server is missing
/// or fails.
async fn transcribe(State(app): State<Arc<App>>, Query(q): Query<WsQuery>, headers: HeaderMap, body: axum::body::Bytes) -> Response {
    if let Err(refused) = authorize(&app, &q, &headers) {
        return *refused;
    }
    let content_type = header_str(&headers, header::CONTENT_TYPE).unwrap_or("").to_string();
    let language = q.language.as_deref().and_then(web::stt_language).map(str::to_string);
    let done =
        tokio::task::spawn_blocking(move || super::transcribe::transcribe(&content_type, &body, language.as_deref())).await;
    match done {
        Ok(Ok(text)) => json(serde_json::json!({ "text": text })),
        Ok(Err(e)) => (StatusCode::BAD_GATEWAY, format!("{e:#}")).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

/// `POST /speak?task=<id>`: the last reply of the task's agent, as
/// `{"pieces": [...]}` to read aloud one after the other (`speak.rs`).
/// Guarded like `/paste` — it reads what the agent said. `422` with the
/// reason when there is nothing to read or no voice model is set.
async fn speak(State(app): State<Arc<App>>, Query(q): Query<WsQuery>, headers: HeaderMap) -> Response {
    if let Err(refused) = authorize(&app, &q, &headers) {
        return *refused;
    }
    let Some(task) = q.task else {
        return (StatusCode::BAD_REQUEST, "no task").into_response();
    };
    match tokio::task::spawn_blocking(move || super::speak::pieces(&task)).await {
        Ok(Ok(pieces)) => json(serde_json::json!({ "pieces": pieces })),
        Ok(Err(e)) => (StatusCode::UNPROCESSABLE_ENTITY, format!("{e:#}")).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

/// `POST /secrets?task=<id>`: the task's pending secrets requests, for the
/// page's form. A POST, like the clipboard's, so a same-origin request
/// carries its `Origin`. `422` with the reason for an unknown task.
async fn secrets_sitting(State(app): State<Arc<App>>, Query(q): Query<WsQuery>, headers: HeaderMap) -> Response {
    if let Err(refused) = authorize(&app, &q, &headers) {
        return *refused;
    }
    let Some(task) = q.task else {
        return (StatusCode::BAD_REQUEST, "no task").into_response();
    };
    match tokio::task::spawn_blocking(move || super::secrets::sitting(&task)).await {
        Ok(Ok(sitting)) => json(serde_json::to_value(sitting).unwrap_or_default()),
        Ok(Err(e)) => (StatusCode::UNPROCESSABLE_ENTITY, format!("{e:#}")).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

/// `POST /secrets/answer?task=<id>`: the form's answers (JSON, see
/// `secrets.rs`) → `{denied, released, skipped}`. `422` with the reason —
/// a wrong passphrase among them — when nothing was changed.
async fn secrets_answer(State(app): State<Arc<App>>, Query(q): Query<WsQuery>, headers: HeaderMap, body: axum::body::Bytes) -> Response {
    if let Err(refused) = authorize(&app, &q, &headers) {
        return *refused;
    }
    let Some(task) = q.task else {
        return (StatusCode::BAD_REQUEST, "no task").into_response();
    };
    let Ok(answer) = serde_json::from_slice::<super::secrets::Answer>(&body) else {
        return (StatusCode::BAD_REQUEST, "not an answer").into_response();
    };
    match tokio::task::spawn_blocking(move || super::secrets::answer(&task, answer)).await {
        Ok(Ok(answered)) => json(serde_json::to_value(answered).unwrap_or_default()),
        Ok(Err(e)) => (StatusCode::UNPROCESSABLE_ENTITY, format!("{e:#}")).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

/// `POST /schedules/answer`: a person's answer to a schedule waiting for
/// approval, JSON `{id, answer: "approve" | "deny", hash}` — `id` is
/// `<workspace>/<schedule>`, `hash` the `hash` of the text the page showed.
/// `{"ok": true}`; `409` with the reason when it was answered already or the
/// file changed since. The cookie and the page's `Origin`, never the MCP
/// token: an agent must not approve its own schedule.
async fn schedule_answer(
    State(app): State<Arc<App>>,
    Query(q): Query<WsQuery>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    if let Err(refused) = authorize(&app, &q, &headers) {
        return *refused;
    }
    #[derive(serde::Deserialize)]
    struct Answer {
        id: String,
        answer: tenx_core::schedule::ApprovalAnswer,
        hash: String,
    }
    let Ok(a) = serde_json::from_slice::<Answer>(&body) else {
        return (StatusCode::BAD_REQUEST, "not an answer").into_response();
    };
    let Some((ws_name, name)) =
        a.id.split_once('/')
            .map(|(w, n)| (w.to_string(), n.to_string()))
    else {
        return (StatusCode::BAD_REQUEST, "id is <workspace>/<schedule>").into_response();
    };
    // A schedule's name is a slug (`tenx schedule add`): anything else, a
    // `..` included, names no schedule and never becomes a path.
    if name.is_empty() || crate::workspace::slugify(&name) != name {
        return (StatusCode::BAD_REQUEST, "no such schedule").into_response();
    }
    let done = tokio::task::spawn_blocking(move || -> Result<Result<(), String>> {
        let ws = crate::workspace::registered_workspaces()
            .into_iter()
            .find(|w| w.config.name == ws_name)
            .with_context(|| format!("no workspace {ws_name:?}"))?;
        Ok(crate::cli::schedule::answer_approval(&ws, &name, a.answer, &a.hash)?.map_err(|e| e.to_string()))
    })
    .await;
    match done {
        Ok(Ok(Ok(()))) => json(serde_json::json!({ "ok": true })),
        Ok(Ok(Err(refused))) => (StatusCode::CONFLICT, refused).into_response(),
        Ok(Err(e)) => (StatusCode::UNPROCESSABLE_ENTITY, format!("{e:#}")).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

/// `POST /speak/audio`: the body (UTF-8 text, one piece) read aloud by
/// `tenx-tts`, as `audio/wav`. `400` for a body that isn't UTF-8 or is
/// empty, `502` when there is no voice model or the program fails.
async fn speak_audio(State(app): State<Arc<App>>, Query(q): Query<WsQuery>, headers: HeaderMap, body: axum::body::Bytes) -> Response {
    if let Err(refused) = authorize(&app, &q, &headers) {
        return *refused;
    }
    let Ok(text) = String::from_utf8(body.to_vec()) else {
        return (StatusCode::BAD_REQUEST, "not UTF-8 text").into_response();
    };
    if text.trim().is_empty() {
        return (StatusCode::BAD_REQUEST, "no text").into_response();
    }
    match tokio::task::spawn_blocking(move || super::speak::audio(&text)).await {
        Ok(Ok(wav)) => ([(header::CONTENT_TYPE, "audio/wav"), (header::CACHE_CONTROL, "no-store")], wav).into_response(),
        Ok(Err(e)) => (StatusCode::BAD_GATEWAY, format!("{e:#}")).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

/// A request that changes something or reads content (`/paste`, `/push/*`, `/transcribe`, `/speak*`, `/clipboard/*`): the cookie (or a
/// dev origin's token) and an allowed `Origin`, as for `/ws` — so another
/// site can't make this server write files or send pushes.
fn authorize(app: &App, q: &WsQuery, headers: &HeaderMap) -> Result<(), Box<Response>> {
    let origin = header_str(headers, header::ORIGIN);
    let allowed = web::origin_allowed(origin, header_str(headers, header::HOST), &app.dev_origins);
    let dev = web::is_dev_origin(origin, &app.dev_origins);
    let cookie = web::cookie_ok(header_str(headers, header::COOKIE), &app.token);
    let query_token = q.token.as_deref().is_some_and(|t| web::token_matches(t, &app.token));
    if web::ws_authorized(cookie, query_token, allowed, dev) {
        Ok(())
    } else {
        Err(Box::new(if allowed { StatusCode::UNAUTHORIZED } else { StatusCode::FORBIDDEN }.into_response()))
    }
}

fn json(value: serde_json::Value) -> Response {
    ([(header::CONTENT_TYPE, "application/json")], value.to_string()).into_response()
}

/// `GET /push/key`: the key a browser subscribes with. Public by nature,
/// but only for a page that has the cookie; a same-origin GET carries no
/// `Origin`, so the cookie alone (or a dev token) is checked.
async fn push_key(State(app): State<Arc<App>>, Query(q): Query<WsQuery>, headers: HeaderMap) -> Response {
    let cookie = web::cookie_ok(header_str(&headers, header::COOKIE), &app.token);
    let query_token = q.token.as_deref().is_some_and(|t| web::token_matches(t, &app.token));
    if !cookie && !query_token {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    json(serde_json::json!({ "key": app.push.public_key() }))
}

/// `POST /push/subscribe`: a `PushSubscription` as the browser serializes it.
async fn push_subscribe(State(app): State<Arc<App>>, Query(q): Query<WsQuery>, headers: HeaderMap, body: axum::body::Bytes) -> Response {
    if let Err(refused) = authorize(&app, &q, &headers) {
        return *refused;
    }
    let sub: crate::push::Subscription = match serde_json::from_slice(&body) {
        Ok(s) => s,
        Err(e) => return (StatusCode::BAD_REQUEST, format!("not a push subscription: {e}")).into_response(),
    };
    let push = app.push.clone();
    match tokio::task::spawn_blocking(move || push.subscribe(sub)).await {
        Ok(Ok(())) => json(serde_json::json!({ "ok": true })),
        Ok(Err(e)) => (StatusCode::BAD_REQUEST, format!("{e:#}")).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

/// `POST /push/unsubscribe`: `{endpoint}`.
async fn push_unsubscribe(State(app): State<Arc<App>>, Query(q): Query<WsQuery>, headers: HeaderMap, body: axum::body::Bytes) -> Response {
    if let Err(refused) = authorize(&app, &q, &headers) {
        return *refused;
    }
    #[derive(Deserialize)]
    struct Unsub {
        endpoint: String,
    }
    let Ok(u) = serde_json::from_slice::<Unsub>(&body) else { return StatusCode::BAD_REQUEST.into_response() };
    let push = app.push.clone();
    match tokio::task::spawn_blocking(move || push.unsubscribe(&u.endpoint)).await {
        Ok(Ok(())) => json(serde_json::json!({ "ok": true })),
        Ok(Err(e)) => (StatusCode::INTERNAL_SERVER_ERROR, format!("{e:#}")).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

/// `POST /push/apns/subscribe`: `{token, env}`, the tenx iOS app's device
/// token and its APNs environment (`sandbox` or `production`), handed to
/// the page by the app (web/src/lib/native.ts).
async fn apns_subscribe(State(app): State<Arc<App>>, Query(q): Query<WsQuery>, headers: HeaderMap, body: axum::body::Bytes) -> Response {
    if let Err(refused) = authorize(&app, &q, &headers) {
        return *refused;
    }
    let device: crate::push::apns::Device = match serde_json::from_slice(&body) {
        Ok(d) => d,
        Err(e) => return (StatusCode::BAD_REQUEST, format!("not a device: {e}")).into_response(),
    };
    let push = app.push.clone();
    match tokio::task::spawn_blocking(move || push.apns.subscribe(device).map(|()| push.apns.configured().is_some())).await {
        Ok(Ok(key)) => json(serde_json::json!({ "ok": true, "key": key })),
        Ok(Err(e)) => (StatusCode::BAD_REQUEST, format!("{e:#}")).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

/// `POST /push/apns/unsubscribe`: `{token}`.
async fn apns_unsubscribe(State(app): State<Arc<App>>, Query(q): Query<WsQuery>, headers: HeaderMap, body: axum::body::Bytes) -> Response {
    if let Err(refused) = authorize(&app, &q, &headers) {
        return *refused;
    }
    #[derive(Deserialize)]
    struct Unsub {
        token: String,
    }
    let Ok(u) = serde_json::from_slice::<Unsub>(&body) else { return StatusCode::BAD_REQUEST.into_response() };
    let push = app.push.clone();
    match tokio::task::spawn_blocking(move || push.apns.unsubscribe(&u.token)).await {
        Ok(Ok(())) => json(serde_json::json!({ "ok": true })),
        Ok(Err(e)) => (StatusCode::INTERNAL_SERVER_ERROR, format!("{e:#}")).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

/// `POST /push/test`: a test notification to every subscription —
/// `{sent, subscriptions}`.
async fn push_test(State(app): State<Arc<App>>, Query(q): Query<WsQuery>, headers: HeaderMap) -> Response {
    if let Err(refused) = authorize(&app, &q, &headers) {
        return *refused;
    }
    let push = app.push.clone();
    let msg = crate::push::Message {
        title: "tenx".into(),
        body: format!("Notifications from {} work.", host_name()),
        tag: "tenx-test".into(),
        url: "/".into(),
    };
    match tokio::task::spawn_blocking(move || push.send_all(&msg)).await {
        Ok((sent, total)) => json(serde_json::json!({ "sent": sent, "subscriptions": total })),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

/// One socket, for as long as it lasts: attach to the tab it asks for (or a
/// new one), then shuttle messages both ways.
async fn connection(app: Arc<App>, mut socket: WebSocket, want: Option<String>, patch: bool) {
    let tabs = app.tabs.clone();
    // Making a tab runs tmux and reads every workspace: off the runtime.
    let attached = tokio::task::spawn_blocking(move || tabs.attach(want.as_deref())).await;
    let (tab, mut rx) = match attached {
        Ok(Ok(t)) => t,
        Ok(Err(e)) => return close_with_error(socket, format!("{e:#}")).await,
        Err(e) => return close_with_error(socket, e.to_string()).await,
    };
    // What the tab printed while no socket was attached is stale: the page
    // is new and gets a full redraw (`Input::Attached`).
    while rx.try_recv().is_ok() {}
    let hello = serde_json::json!({
        "type": "hello",
        "session": tab.id,
        "host": host_name(),
        "version": env!("CARGO_PKG_VERSION"),
        "build": super::assets::build_id(),
    });
    if socket.send(Message::Text(hello.to_string().into())).await.is_ok() {
        let _ = tab.input.send(Input::Attached { patch });
        loop {
            tokio::select! {
                msg = socket.recv() => match msg {
                    Some(Ok(Message::Text(text))) => match super::tab::parse_page(&text) {
                        Ok((msg, seq)) => { let _ = tab.input.send(Input::Page(msg, seq)); }
                        Err(e) => {
                            let err = serde_json::json!({ "type": "error", "message": format!("bad message: {e}") });
                            if socket.send(Message::Text(err.to_string().into())).await.is_err() { break; }
                        }
                    },
                    Some(Ok(Message::Binary(bytes))) => { let _ = tab.input.send(Input::Term(bytes.to_vec())); }
                    Some(Ok(Message::Close(_))) | Some(Err(_)) | None => break,
                    Some(Ok(_)) => {}
                },
                out = rx.recv() => {
                    let sent = match out {
                        Some(Output::Text(text)) => socket.send(Message::Text(text.into())).await,
                        Some(Output::Binary(bytes)) => socket.send(Message::Binary(bytes.into())).await,
                        None => break,
                    };
                    if sent.is_err() {
                        break;
                    }
                }
            }
        }
    }
    drop(rx);
    app.tabs.detach(tab);
}

async fn close_with_error(mut socket: WebSocket, message: String) {
    let err = serde_json::json!({ "type": "error", "message": message });
    let _ = socket.send(Message::Text(err.to_string().into())).await;
    let _ = socket.send(Message::Close(None)).await;
}

fn header_str(headers: &HeaderMap, name: header::HeaderName) -> Option<&str> {
    headers.get(name).and_then(|v| v.to_str().ok())
}

/// `name`'s value in a query string. Tokens and session ids are hex, so no
/// percent-decoding is needed — a value that would need it is wrong anyway.
fn query_param<'a>(query: &'a str, name: &str) -> Option<&'a str> {
    query.split('&').find_map(|pair| {
        let (k, v) = pair.split_once('=')?;
        (k == name).then_some(v)
    })
}

/// This machine's short name, for the page's header.
fn host_name() -> String {
    let mut buf = [0u8; 256];
    // SAFETY: the buffer outlives the call and its length is passed.
    let ok = unsafe { libc::gethostname(buf.as_mut_ptr().cast(), buf.len()) } == 0;
    if !ok {
        return String::new();
    }
    let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
    let name = String::from_utf8_lossy(&buf[..end]).into_owned();
    name.split('.').next().unwrap_or_default().to_string()
}
