//! HTTP: the voting page, the vote, the calendar file, the link preview and the MCP door.

use crate::App;
use crate::model::{self, Answer, Vote, same_name};
use axum::Json;
use axum::Router;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post};
use chrono::Utc;
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;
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
        .route("/{code}", get(page))
        .route("/{code}/vote", post(vote))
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
        ],
    );
    (
        [(header::CACHE_CONTROL, "no-store"), (header::REFERRER_POLICY, "no-referrer")],
        Html(html),
    )
        .into_response()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct VoteIn {
    name: String,
    email: Option<String>,
    #[serde(default)]
    ranking: Vec<String>,
    #[serde(default)]
    answers: BTreeMap<String, Answer>,
    comment: Option<String>,
    token: Option<String>,
}

fn err(status: StatusCode, code: &str) -> Response {
    (status, Json(json!({"error": code}))).into_response()
}

async fn vote(State(app): State<Arc<App>>, Path(code): Path<String>, Json(i): Json<VoteIn>) -> Response {
    let code = code.to_uppercase();
    let now = Utc::now();
    let mut st = app.store.lock().await;
    let Some(p) = st.polls.get_mut(&code) else { return err(StatusCode::NOT_FOUND, "not_found") };
    let name: String = i.name.trim().chars().filter(|c| !c.is_control()).take(60).collect();
    if name.is_empty() {
        return err(StatusCode::BAD_REQUEST, "name_missing");
    }
    let email = match i.email.as_deref().map(str::trim).filter(|e| !e.is_empty()) {
        None => None,
        Some(e) if model::valid_email(e) => Some(e.to_string()),
        Some(_) => return err(StatusCode::BAD_REQUEST, "email_invalid"),
    };
    if i.answers.keys().any(|k| p.slot(k).is_none()) || i.ranking.iter().any(|k| p.choice(k).is_none()) {
        return err(StatusCode::BAD_REQUEST, "unknown_option");
    }
    let mut ranking = vec![];
    for r in i.ranking {
        if !ranking.contains(&r) {
            ranking.push(r);
        }
    }
    if i.answers.is_empty() && ranking.is_empty() {
        return err(StatusCode::BAD_REQUEST, "nothing_chosen");
    }
    let comment: Option<String> = i
        .comment
        .map(|c| c.trim().chars().filter(|c| !c.is_control() || *c == '\n').take(300).collect::<String>())
        .filter(|c| !c.is_empty());
    let mine = i.token.as_deref().and_then(|t| p.votes.iter().position(|v| v.token == t));
    // A changed vote is fine until the poll is closed; a new one also needs room and time.
    if p.closed.is_some() || (mine.is_none() && !p.is_open(now)) {
        return err(StatusCode::CONFLICT, "closed");
    }
    if p.votes.iter().enumerate().any(|(n, v)| Some(n) != mine && same_name(&v.name, &name)) {
        return err(StatusCode::CONFLICT, "name_taken");
    }
    let (token, new_email) = match mine {
        Some(n) => {
            let v = &mut p.votes[n];
            let new_email = email.is_some() && v.email != email;
            v.name = name.clone();
            v.email = email.clone();
            v.ranking = ranking;
            v.answers = i.answers;
            v.comment = comment;
            v.at = now;
            (v.token.clone(), new_email)
        }
        None => {
            if p.votes.len() >= model::MAX_VOTES {
                return err(StatusCode::CONFLICT, "full");
            }
            let token = model::new_token();
            p.votes.push(Vote { token: token.clone(), name: name.clone(), email: email.clone(), ranking, answers: i.answers, comment, at: now });
            (token, email.is_some())
        }
    };
    let link = app.personal_link(&code, &token);
    if new_email {
        let (s, t) = crate::mail::personal_link_mail(p, &name, &link);
        app.send_mail(email.clone().unwrap(), s, t, None);
    }
    app.webhook(p, "vote");
    if p.closed.is_none() && p.full() {
        app.finalize(p, now, true);
    }
    let me = p.votes.iter().find(|v| v.token == token).cloned();
    let view = p.public_view(me.as_ref(), now);
    if let Err(e) = st.save(&code) {
        eprintln!("save {code}: {e}");
        return err(StatusCode::INTERNAL_SERVER_ERROR, "not_saved");
    }
    Json(json!({"token": token, "link": link, "poll": view})).into_response()
}

async fn invite(State(app): State<Arc<App>>, Path(code): Path<String>) -> Response {
    let code = code.to_uppercase();
    let st = app.store.lock().await;
    let Some(p) = st.polls.get(&code) else { return err(StatusCode::NOT_FOUND, "not_found") };
    let Some(slot) = p.final_slot.as_deref().and_then(|id| p.slot(id)) else { return err(StatusCode::NOT_FOUND, "no_final_date") };
    let choice = p.final_choice.as_deref().and_then(|id| p.choice(id));
    let ics = crate::mail::ics(p, slot, choice, &app.link(&code), &app.mailer.from_address(), None);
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
