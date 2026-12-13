//! For the voters' own assistants: the poll as data and plain text, and a voter MCP without a key
//! (POST /agent/mcp: read_poll, vote, watch) whose read_poll shows the voting form as an MCP App.

use crate::model::{self, Poll, Watcher};
use crate::{App, VoteIn};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::{Value, json};

pub const APP_URI: &str = "ui://pickaday/poll.html";
pub const APP_MIME: &str = "text/html;profile=mcp-app";
const APP_HTML: &str = include_str!("../assets/app.html");

const INSTRUCTIONS: &str = "Pickaday polls find a date with family or friends. Someone gives you a poll link \
(https://…/<CODE>) and asks you to help them answer. Call read_poll with the link: you get the dates with their ids, \
the options to rank, who can come so far and, once settled, the date, place, map link and calendar file. \
Check the person's calendar if you can, then either give them a pre-filled link to check and send, or call vote \
for them, but only with their OK, and always with their name. With watch you can set your own https webhook for \
new votes and the end.";

fn day_label(s: &model::Slot) -> String {
    let day = s.date.format("%a %-d %b %Y").to_string();
    match (&s.start, &s.end) {
        (Some(a), Some(b)) => format!("{day}, {a}–{b}"),
        (Some(a), None) => format!("{day}, {a}"),
        _ => format!("{day}, all day"),
    }
}

fn names(list: &[String]) -> String {
    match list.len() {
        0 => String::new(),
        n if n <= 5 => list.join(", "),
        n => format!("{} and {} others", list[..4].join(", "), n - 4),
    }
}

/// Everything an assistant needs about a poll, in English keys.
pub fn view(app: &App, p: &Poll, now: DateTime<Utc>) -> Value {
    let open = p.is_open(now);
    let show = !p.hide_results || !open;
    let r = p.results();
    let url = app.link(&p.code);
    let dates: Vec<Value> = p
        .slots
        .iter()
        .map(|s| {
            let mut d = json!({"id": s.id, "when": day_label(s), "date": s.date, "start": s.start, "end": s.end});
            if show {
                if let Some(x) = r.slots.iter().find(|x| x.id == s.id) {
                    d["yes"] = json!(x.yes);
                    d["maybe"] = json!(x.maybe);
                    d["can"] = json!(x.yes_names);
                }
            }
            d
        })
        .collect();
    let options: Vec<Value> = p
        .choices
        .iter()
        .map(|c| {
            let mut o = json!({"id": c.id, "title": c.title, "description": c.description, "what_url": c.what_url, "where_url": c.where_url});
            if show {
                o["points"] = json!(r.choices.iter().find(|x| x.id == c.id).map(|x| x.points).unwrap_or(0));
            }
            o
        })
        .collect();
    let settled = p.event().filter(|_| !open).map(|e| {
        json!({"when": day_label(&e.slot), "date": e.slot.date, "start": e.slot.start, "end": e.slot.end, "option": e.what,
            "place": e.place, "map_url": e.map_url, "note": e.note, "calendar_file": format!("{url}/invite.ics")})
    });
    json!({
        "code": p.code, "url": url, "title": p.title, "description": p.description, "language": p.lang, "time_zone": p.timezone,
        "place": p.location, "place_url": p.location_url, "organizer": p.organizer.as_ref().map(|o| o.name.clone()),
        "deadline": p.deadline, "open": open, "voters": p.votes.len(), "expected_voters": p.max_voters.map(|m| m as usize).or(Some(p.expected.len()).filter(|n| *n > 0)),
        "missing": r.missing, "results_visible": show,
        "dates": dates, "options": options,
        "leading_date": if show { r.best_slot.clone() } else { None }, "leading_option": if show { r.best_choice.clone() } else { None },
        "settled": settled,
        "how_to_answer": {
            "prefilled_link": format!("{url}?name=NAME&email=EMAIL&yes=ID,ID&maybe=ID&no=ID&rank=OPTION,OPTION"),
            "prefilled_link_note": "The person opens it, checks it and presses Vote themselves. Leave out what you do not know; e-mail is optional.",
            "submit_directly": format!("POST {url}/vote with JSON {{\"name\": …, \"email\": … (optional), \"answers\": {{\"<date id>\": \"yes\"|\"maybe\"|\"no\"}}, \"ranking\": [\"<option id>\", …], \"comment\": … (optional)}}"),
            "submit_note": "Only with the person's OK. The answer holds their personal link to change the vote later; give it to them.",
            "json": format!("{url}/poll.json"),
            "mcp": format!("{}/agent/mcp", app.base_url),
            "updates": "MCP tool watch: your own https webhook, called on each new vote and when the poll ends (with the settled date and place)."
        }
    })
}

/// The same as plain text, for assistants that only read the page.
pub fn text(v: &Value) -> String {
    let s = |k: &str| v[k].as_str().unwrap_or("").to_string();
    let mut out = vec![format!("For AI assistants: this is a Pickaday poll. Here is everything on the page as text.")];
    out.push(format!("Poll: {}. {}", s("title"), s("description")));
    if let Some(p) = v["place"].as_str() {
        out.push(format!("Place: {p}"));
    }
    if let Some(d) = v["deadline"].as_str() {
        out.push(format!("Vote until: {d}"));
    }
    let missing: Vec<String> = v["missing"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default();
    out.push(format!(
        "Status: {}, {} voted{}.",
        if v["open"].as_bool() == Some(true) { "open" } else { "closed" },
        v["voters"],
        if missing.is_empty() { String::new() } else { format!(" (not yet: {})", names(&missing)) }
    ));
    if let Some(e) = v["settled"].as_object() {
        let g = |k: &str| e.get(k).and_then(Value::as_str).unwrap_or("").to_string();
        out.push(format!("Settled: {}{}{}{}{}. Calendar file: {}", g("when"),
            e.get("option").and_then(Value::as_str).map(|o| format!(", {o}")).unwrap_or_default(),
            e.get("place").and_then(Value::as_str).map(|o| format!(", at {o}")).unwrap_or_default(),
            e.get("map_url").and_then(Value::as_str).map(|o| format!(", map {o}")).unwrap_or_default(),
            e.get("note").and_then(Value::as_str).map(|o| format!(". Note: {o}")).unwrap_or_default(),
            g("calendar_file")));
    }
    if let Some(opts) = v["options"].as_array().filter(|a| !a.is_empty()) {
        out.push("Options to rank (id: title, description, points so far):".into());
        for o in opts {
            out.push(format!("- {}: {}{}{}", o["id"].as_str().unwrap_or(""), o["title"].as_str().unwrap_or(""),
                o["description"].as_str().map(|d| format!(", {d}")).unwrap_or_default(),
                o["points"].as_u64().map(|p| format!(", {p} points")).unwrap_or_default()));
        }
    }
    out.push("Dates (id: when, answers so far):".into());
    for d in v["dates"].as_array().into_iter().flatten() {
        let can: Vec<String> = d["can"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default();
        let so_far = match (d["yes"].as_u64(), d["maybe"].as_u64()) {
            (Some(y), Some(m)) => format!(" ({y} yes{}{})", if m > 0 { format!(", {m} if need be") } else { String::new() }, if can.is_empty() { String::new() } else { format!(": {}", names(&can)) }),
            _ => String::new(),
        };
        out.push(format!("- {}: {}{so_far}", d["id"].as_str().unwrap_or(""), d["when"].as_str().unwrap_or("")));
    }
    let h = &v["how_to_answer"];
    if v["open"].as_bool() == Some(true) {
        out.push("How to help the person answer: ask (or check their calendar) which dates suit them, and their name.".into());
        out.push(format!("Then give them this link filled in, to check and send: {}", h["prefilled_link"].as_str().unwrap_or("")));
        out.push(format!("Or, only if they say so, send it for them: {}. {}", h["submit_directly"].as_str().unwrap_or(""), h["submit_note"].as_str().unwrap_or("")));
    }
    out.push(format!("This poll as JSON: {}. MCP server without a key: {} (tools read_poll, vote, watch for your own update webhook).", h["json"].as_str().unwrap_or(""), h["mcp"].as_str().unwrap_or("")));
    out.join("\n")
}

/// The personal token from a link with ?me=…
pub fn me_of(poll: &str) -> Option<String> {
    let q = poll.split_once('?')?.1.split('#').next()?;
    q.split('&').find_map(|kv| kv.strip_prefix("me=")).map(str::to_string).filter(|t| !t.is_empty())
}

/// The poll code from a link or a code: ".../a/pickaday/WDVZUCHA?me=…" or "wdvzucha".
pub fn code_of(poll: &str) -> Option<String> {
    let path = poll.split(['?', '#']).next().unwrap_or("");
    let last = path.trim_end_matches('/').rsplit('/').next().unwrap_or("").trim().to_uppercase();
    model::valid_code(&last).then_some(last)
}

fn tools() -> Value {
    let poll = json!({"type": "string", "description": "the poll link (https://…/<CODE>) or its 8-letter code"});
    let answers = json!({"type": "object", "additionalProperties": {"type": "string", "enum": ["yes", "maybe", "no"]}, "description": "date id → yes / maybe (only if need be) / no"});
    let ranking = json!({"type": "array", "items": {"type": "string"}, "description": "option ids, favourite first"});
    let mut read_props = json!({"poll": {"type": "string", "description": "the poll link (https://…/<CODE>), or the person's personal link (…?me=…) to see their own answer"},
        "name": {"type": "string"}, "email": {"type": "string"}, "answers": answers, "ranking": ranking});
    read_props["token"] = json!({"type": "string", "description": "the person's change key from an earlier answer, to see it"});
    // the change key of an earlier answer, added on its own line
    let mut vote_props = json!({"poll": poll, "name": {"type": "string"}, "email": {"type": "string", "description": "optional; they get the calendar invite and their personal link"},
        "answers": answers, "ranking": ranking, "comment": {"type": "string"}});
    vote_props["token"] = json!({"type": "string", "description": "from an earlier answer, to change it"});
    json!([
        {"name": "read_poll", "title": "Read a Pickaday poll",
         "description": "Read a poll from its link (with the personal link ?me=… also the person's own answer): dates with ids, options, who can so far, status, and once settled the date, place, map link and calendar file. In clients with MCP Apps this also shows the voting form to the person; name, email, answers and ranking pre-fill it (e.g. from their calendar) and they press Vote themselves.",
         "inputSchema": {"type": "object", "properties": read_props, "required": ["poll"]},
         "annotations": {"readOnlyHint": true},
         "_meta": {"ui": {"resourceUri": APP_URI}}},
        {"name": "vote", "title": "Send the person's answer",
         "description": "Send the person's answer to a poll. Only with their OK and their real name. To change an earlier answer pass the token from that answer (or from their personal link ?me=…). Returns their personal link: give it to them.",
         "inputSchema": {"type": "object", "properties": vote_props, "required": ["poll", "name"]}},
        {"name": "watch", "title": "Get updates by webhook",
         "description": "Set your own webhook for a poll: a JSON POST on each new vote (event 'vote') and when it ends (event 'closed', with the settled date). https and public addresses only; stop: true removes it.",
         "inputSchema": {"type": "object", "properties": {"poll": poll, "webhook_url": {"type": "string"},
             "events": {"type": "array", "items": {"type": "string", "enum": ["vote", "closed"]}, "description": "default both"}, "stop": {"type": "boolean"}}, "required": ["poll", "webhook_url"]}}
    ])
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReadIn {
    poll: String,
    token: Option<String>,
    name: Option<String>,
    email: Option<String>,
    answers: Option<Value>,
    ranking: Option<Vec<String>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct VoteToolIn {
    poll: String,
    name: String,
    email: Option<String>,
    #[serde(default)]
    ranking: Vec<String>,
    #[serde(default)]
    answers: std::collections::BTreeMap<String, model::Answer>,
    comment: Option<String>,
    token: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WatchIn {
    poll: String,
    webhook_url: String,
    events: Option<Vec<String>>,
    stop: Option<bool>,
}

fn vote_error(code: &str) -> String {
    match code {
        "name_missing" => "a name is needed".into(),
        "email_invalid" => "the e-mail address is not valid".into(),
        "unknown_option" => "an answer names a date or option id that is not in this poll (see read_poll)".into(),
        "nothing_chosen" => "answer at least one date or rank one option".into(),
        "closed" => "this poll has ended".into(),
        "name_taken" => "someone with this name already voted; to change that answer pass its token, or add e.g. the first letter of the last name".into(),
        "full" => "this poll has no room for more votes".into(),
        other => other.into(),
    }
}

async fn call(app: &App, name: &str, args: Value) -> Result<(Value, String), String> {
    let now = Utc::now();
    let bad = |e: serde_json::Error| format!("bad arguments: {e}");
    match name {
        "read_poll" => {
            let i: ReadIn = serde_json::from_value(args).map_err(bad)?;
            let code = code_of(&i.poll).ok_or("not a Pickaday link or code")?;
            let st = app.store.lock().await;
            let p = st.polls.get(&code).ok_or("no such poll (it may have been deleted)")?;
            let mut v = view(app, p, now);
            let token = i.token.clone().or_else(|| me_of(&i.poll));
            let mine = token.as_deref().and_then(|t| p.votes.iter().find(|x| x.token == t));
            let mut t = text(&v);
            if let Some(m) = mine {
                v["your_answer"] = json!({"name": m.name, "email": m.email, "answers": m.answers, "ranking": m.ranking, "comment": m.comment, "token": m.token, "personal_link": app.personal_link(&p.code, &m.token)});
                t.push_str(&format!("\nThe person already voted as {}: {}. Pass token {} to vote to change it.", m.name,
                    m.answers.iter().map(|(k, a)| format!("{k} {}", match a { model::Answer::Yes => "yes", model::Answer::Maybe => "maybe", model::Answer::No => "no" })).collect::<Vec<_>>().join(", "), m.token));
            }
            let prefill = match mine {
                Some(m) if i.answers.is_none() => json!({"name": m.name, "email": m.email, "answers": m.answers, "ranking": m.ranking, "token": m.token}),
                _ => json!({"name": i.name, "email": i.email, "answers": i.answers, "ranking": i.ranking, "token": mine.map(|m| m.token.clone())}),
            };
            Ok((json!({"poll": v, "prefill": prefill}), t))
        }
        "vote" => {
            let i: VoteToolIn = serde_json::from_value(args).map_err(bad)?;
            let code = code_of(&i.poll).ok_or("not a Pickaday link or code")?;
            let f = i;
            let mut st = app.store.lock().await;
            let p = st.polls.get_mut(&code).ok_or("no such poll")?;
            let v = app
                .cast_vote(p, VoteIn { name: f.name, email: f.email, ranking: f.ranking, answers: f.answers, comment: f.comment, token: f.token }, now)
                .map_err(|(_, c)| vote_error(c))?;
            let poll = view(app, p, now);
            st.save(&code).map_err(|e| format!("could not save: {e}"))?;
            let msg = format!("Saved. Personal link to see or change the answer: {}", v.link);
            Ok((json!({"saved": true, "token": v.token, "personal_link": v.link, "poll": poll}), msg))
        }
        "watch" => {
            let i: WatchIn = serde_json::from_value(args).map_err(bad)?;
            let code = code_of(&i.poll).ok_or("not a Pickaday link or code")?;
            let url = i.webhook_url.trim().to_string();
            if !model::valid_url(&url) {
                return Err("webhook_url is not a valid address".into());
            }
            let events = i.events.unwrap_or_else(|| vec!["vote".into(), "closed".into()]);
            if events.is_empty() || events.iter().any(|e| e != "vote" && e != "closed") {
                return Err("events are 'vote' and/or 'closed'".into());
            }
            if i.stop != Some(true) && crate::public_target(&url).await.is_none() {
                return Err("webhook_url must be https and reach a public address".into());
            }
            let mut st = app.store.lock().await;
            let p = st.polls.get_mut(&code).ok_or("no such poll")?;
            p.watchers.retain(|w| w.url != url);
            let msg = if i.stop == Some(true) {
                "Stopped.".to_string()
            } else {
                if p.watchers.len() >= model::MAX_WATCHERS {
                    return Err("this poll has the most webhooks it allows".into());
                }
                p.watchers.push(Watcher { url: url.clone(), events: events.clone(), since: now });
                format!("You get a POST on: {}.", events.join(", "))
            };
            st.save(&code).map_err(|e| format!("could not save: {e}"))?;
            Ok((json!({"ok": true, "webhook_url": url, "events": if i.stop == Some(true) { vec![] } else { events }}), msg))
        }
        _ => Err(format!("unknown tool {name}")),
    }
}

/// One JSON-RPC message of the voter MCP in, one answer out (None for notifications).
pub async fn handle(app: &App, msg: Value) -> Option<Value> {
    let id = msg.get("id").cloned()?;
    let method = msg.get("method").and_then(Value::as_str).unwrap_or("");
    let result = match method {
        "initialize" => Ok(json!({
            "protocolVersion": msg.pointer("/params/protocolVersion").and_then(Value::as_str).unwrap_or("2025-06-18"),
            "capabilities": {"tools": {}, "resources": {}},
            "serverInfo": {"name": "pickaday-voter", "title": "Pickaday", "version": env!("CARGO_PKG_VERSION")},
            "instructions": INSTRUCTIONS})),
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({"tools": tools()})),
        "resources/list" => Ok(json!({"resources": [{"uri": APP_URI, "name": "Pickaday voting form", "mimeType": APP_MIME}]})),
        "resources/read" => match msg.pointer("/params/uri").and_then(Value::as_str) {
            Some(APP_URI) => Ok(json!({"contents": [{"uri": APP_URI, "mimeType": APP_MIME, "text": APP_HTML, "_meta": {"ui": {"prefersBorder": true}}}]})),
            _ => Err(json!({"code": -32002, "message": "resource not found"})),
        },
        "tools/call" => {
            let name = msg.pointer("/params/name").and_then(Value::as_str).unwrap_or("").to_string();
            let args = msg.pointer("/params/arguments").cloned().unwrap_or(json!({}));
            Ok(match call(app, &name, args).await {
                Ok((v, t)) => json!({"content": [{"type": "text", "text": t}], "structuredContent": v}),
                Err(e) => json!({"content": [{"type": "text", "text": e}], "isError": true}),
            })
        }
        _ => Err(json!({"code": -32601, "message": format!("method not found: {method}")})),
    };
    Some(match result {
        Ok(r) => json!({"jsonrpc": "2.0", "id": id, "result": r}),
        Err(e) => json!({"jsonrpc": "2.0", "id": id, "error": e}),
    })
}
