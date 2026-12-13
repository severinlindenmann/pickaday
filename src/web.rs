//! HTTP: the voting page, the vote, the calendar file, the link preview and the MCP door.

use crate::{App, VoteIn};
use crate::model;
use axum::Json;
use axum::Router;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post};
use chrono::Utc;
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::Arc;

const PAGE: &str = include_str!("../assets/page.html");
const TOKENS: &str = include_str!("../assets/tokens.css");
const HOME: &str = include_str!("../assets/home.html");
const OG_PNG: &[u8] = include_bytes!("../assets/og.png");
const ICON_PNG: &[u8] = include_bytes!("../assets/icon.png");

pub fn router(app: Arc<App>) -> Router {
    Router::new()
        .route("/health", get(|| async { "ok" }))
        .route("/", get(home))
        .route("/og.png", get(|| async { ([(header::CONTENT_TYPE, "image/png"), (header::CACHE_CONTROL, "public, max-age=86400")], OG_PNG) }))
        .route("/icon.png", get(|| async { ([(header::CONTENT_TYPE, "image/png"), (header::CACHE_CONTROL, "public, max-age=86400")], ICON_PNG) }))
        .route("/mcp", post(mcp).get(|| async { (StatusCode::METHOD_NOT_ALLOWED, "POST JSON-RPC here") }))
        .route("/agent/mcp", post(voter_mcp).get(|| async { (StatusCode::METHOD_NOT_ALLOWED, "POST JSON-RPC here (Pickaday voter MCP, no key)") }))
        .route("/{code}/poll.json", get(poll_json))
        .route("/{code}", get(page))
        .route("/{code}/vote", post(vote))
        .route("/{code}/link", post(link_again))
        .route("/{code}/invite.ics", get(invite))
        .with_state(app)
}

pub fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&#39;")
}

/// Fill {{KEY}} slots in one pass, so a value that contains "{{...}}" is never filled again.
pub fn fill(template: &str, values: &[(&str, &str)]) -> String {
    let mut out = String::with_capacity(template.len() * 2);
    let mut rest = template;
    while let Some(i) = rest.find("{{") {
        out.push_str(&rest[..i]);
        let after = &rest[i + 2..];
        match after.find("}}").and_then(|j| values.iter().find(|(k, _)| *k == &after[..j]).map(|(_, v)| (j, v))) {
            Some((j, v)) => {
                out.push_str(v);
                rest = &after[j + 2..];
            }
            None => {
                out.push_str("{{");
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// JSON inside <script>: no way to close the tag or open a comment.
fn script_json(v: &Value) -> String {
    serde_json::to_string(v).unwrap().replace('<', "\\u003c").replace('>', "\\u003e").replace('&', "\\u0026")
}

#[derive(Deserialize)]
struct PageQuery {
    me: Option<String>,
    lang: Option<String>,
}

fn pick_lang(q: Option<&str>, default: &str) -> String {
    match q {
        Some("de") => "de".into(),
        Some("en") => "en".into(),
        _ => default.into(),
    }
}

async fn home(State(app): State<Arc<App>>, headers: HeaderMap) -> Html<String> {
    let lang = headers
        .get(header::ACCEPT_LANGUAGE)
        .and_then(|v| v.to_str().ok())
        .map(|v| if v.trim_start().starts_with("de") { "de" } else { "en" })
        .unwrap_or("de");
    Html(fill(HOME, &[("TOKENS", TOKENS), ("LANG", lang), ("BASE", &esc(&app.base_url))]))
}

fn not_found(lang: &str) -> Response {
    let (t, m) = if lang == "en" {
        ("Not found", "This poll does not exist (any more). Check the link, or ask the person who sent it.")
    } else {
        ("Nicht gefunden", "Diese Umfrage gibt es nicht (mehr). Prüfe den Link oder frag die Person, die ihn geschickt hat.")
    };
    (
        StatusCode::NOT_FOUND,
        Html(format!(
            "<!doctype html><html lang=\"{lang}\"><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">\
             <title>{t}</title><body style=\"font:18px/1.5 system-ui;max-width:460px;margin:40px auto;padding:0 16px\"><h1>{t}</h1><p>{m}</p></body></html>"
        )),
    )
        .into_response()
}

async fn page(State(app): State<Arc<App>>, Path(code): Path<String>, Query(q): Query<PageQuery>) -> Response {
    let code = code.to_uppercase();
    let st = app.store.lock().await;
    let Some(p) = st.polls.get(&code).filter(|_| model::valid_code(&code)) else {
        return not_found(&pick_lang(q.lang.as_deref(), "de"));
    };
    let me = q.me.as_deref().and_then(|t| p.votes.iter().find(|v| v.token == t));
    let lang = pick_lang(q.lang.as_deref(), &p.lang);
    let data = p.public_view(me, Utc::now());
    let image = p
        .choices
        .iter()
        .find_map(|c| c.image_url.clone())
        .unwrap_or_else(|| format!("{}/og.png", app.base_url));
    let desc = if p.description.is_empty() {
        if lang == "en" { "Pick the dates that suit you. Takes a minute.".to_string() } else { "Wähle die Termine, die dir passen. Dauert eine Minute.".to_string() }
    } else {
        p.description.clone()
    };
    let html = fill(
        PAGE,
        &[
            ("LANG", &lang),
            ("TITLE", &esc(&p.title)),
            ("DESC", &esc(&desc)),
            ("IMAGE", &esc(&image)),
            ("URL", &esc(&app.link(&p.code))),
            ("BASE", &esc(&app.base_url)),
            ("TOKENS", TOKENS),
            ("DATA", &script_json(&data)),
            ("AGENT", &crate::agent::text(&crate::agent::view(&app, p, Utc::now())).lines().map(esc).collect::<Vec<_>>().join("<br>\n")),
            ("JSON", &esc(&format!("{}/poll.json", app.link(&p.code)))),
        ],
    );
    (
        [(header::CACHE_CONTROL, "no-store"), (header::REFERRER_POLICY, "no-referrer")],
        Html(html),
    )
        .into_response()
}


fn err(status: StatusCode, code: &str) -> Response {
    (status, Json(json!({"error": code}))).into_response()
}

async fn vote(State(app): State<Arc<App>>, Path(code): Path<String>, Json(i): Json<VoteIn>) -> Response {
    let code = code.to_uppercase();
    let mut st = app.store.lock().await;
    let Some(p) = st.polls.get_mut(&code) else { return err(StatusCode::NOT_FOUND, "not_found") };
    let v = match app.cast_vote(p, i, Utc::now()) {
        Ok(v) => v,
        Err((status, code)) => return err(StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_REQUEST), code),
    };
    if let Err(e) = st.save(&code) {
        eprintln!("save {code}: {e}");
        return err(StatusCode::INTERNAL_SERVER_ERROR, "not_saved");
    }
    Json(json!({"token": v.token, "link": v.link, "poll": v.view})).into_response()
}

async fn invite(State(app): State<Arc<App>>, Path(code): Path<String>) -> Response {
    let code = code.to_uppercase();
    let st = app.store.lock().await;
    let Some(p) = st.polls.get(&code) else { return err(StatusCode::NOT_FOUND, "not_found") };
    let Some(ev) = p.event() else { return err(StatusCode::NOT_FOUND, "no_final_date") };
    let ics = crate::mail::ics(p, &ev, &app.link(&code), &app.mailer.from_address(), None);
    (
        [
            (header::CONTENT_TYPE, "text/calendar; charset=utf-8".to_string()),
            (header::CONTENT_DISPOSITION, format!("attachment; filename=\"pickaday-{}.ics\"", code.to_lowercase())),
        ],
        ics,
    )
        .into_response()
}

fn constant_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// The voter MCP: no key, like the page itself; every tool needs a poll link or code.
async fn voter_mcp(State(app): State<Arc<App>>, body: String) -> Response {
    let Ok(msg) = serde_json::from_str::<Value>(&body) else {
        return Json(json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32700, "message": "parse error"}})).into_response();
    };
    match msg {
        Value::Array(list) => {
            let mut out = vec![];
            for m in list.into_iter().take(20) {
                if let Some(r) = crate::agent::handle(&app, m).await {
                    out.push(r);
                }
            }
            if out.is_empty() { StatusCode::ACCEPTED.into_response() } else { Json(Value::Array(out)).into_response() }
        }
        m => match crate::agent::handle(&app, m).await {
            Some(r) => Json(r).into_response(),
            None => StatusCode::ACCEPTED.into_response(),
        },
    }
}

#[derive(Deserialize)]
struct LinkIn {
    email: String,
}

/// "Already voted? Send me my link": always the same answer, so nobody learns who voted with which address.
async fn link_again(State(app): State<Arc<App>>, Path(code): Path<String>, Json(i): Json<LinkIn>) -> Response {
    let code = code.to_uppercase();
    if !model::valid_email(i.email.trim()) {
        return err(StatusCode::BAD_REQUEST, "email_invalid");
    }
    let st = app.store.lock().await;
    let Some(p) = st.polls.get(&code) else { return err(StatusCode::NOT_FOUND, "not_found") };
    app.send_links_again(p, &i.email, Utc::now());
    Json(json!({"sent": true})).into_response()
}

async fn poll_json(State(app): State<Arc<App>>, Path(code): Path<String>) -> Response {
    let code = code.to_uppercase();
    let st = app.store.lock().await;
    let Some(p) = st.polls.get(&code) else { return err(StatusCode::NOT_FOUND, "not_found") };
    ([(header::CACHE_CONTROL, "no-store"), (header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")], Json(crate::agent::view(&app, p, Utc::now()))).into_response()
}

async fn mcp(State(app): State<Arc<App>>, headers: HeaderMap, body: String) -> Response {
    let given = headers.get(header::AUTHORIZATION).and_then(|v| v.to_str().ok()).and_then(|v| v.strip_prefix("Bearer "));
    match (&app.mcp_key, given) {
        (Some(key), Some(g)) if constant_eq(key.as_bytes(), g.trim().as_bytes()) => {}
        _ => return (StatusCode::UNAUTHORIZED, [(header::WWW_AUTHENTICATE, "Bearer")], "a valid key is needed").into_response(),
    }
    let Ok(msg) = serde_json::from_str::<Value>(&body) else {
        return Json(json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32700, "message": "parse error"}})).into_response();
    };
    match msg {
        Value::Array(list) => {
            let mut out = vec![];
            for m in list {
                if let Some(r) = crate::mcp::handle(&app, m).await {
                    out.push(r);
                }
            }
            if out.is_empty() { StatusCode::ACCEPTED.into_response() } else { Json(Value::Array(out)).into_response() }
        }
        m => match crate::mcp::handle(&app, m).await {
            Some(r) => Json(r).into_response(),
            None => StatusCode::ACCEPTED.into_response(),
        },
    }
}
