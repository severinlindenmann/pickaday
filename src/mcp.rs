//! MCP over Streamable HTTP (JSON answers, no sessions): the only way to make, change or close a poll.
//! POST /mcp with `Authorization: Bearer $PICKADAY_MCP_KEY`.

use crate::App;
use crate::model::{self, Choice, Person, Poll, Slot};
use chrono::{DateTime, NaiveDate, NaiveTime, TimeZone, Utc};
use serde::Deserialize;
use serde_json::{Value, json};

const INSTRUCTIONS: &str = "Pickaday finds a date (and optionally an activity) with family or friends. \
Make a poll with create_poll and give people the link it returns; they vote on their phone with just a name. \
Use `dates` for a few concrete dates (a Doodle), `range` for 'some afternoon in 2027' (people tap days in a calendar), \
and `choices` when people should rank options such as places or activities (each can have a picture and two links). \
At the end (deadline, max_voters reached, or close_poll) the best date wins and everyone with an e-mail gets a calendar invite. \
close_poll can add the exact time, the place (a Google Maps link is made from it) and a note; they go into the invite and the mail. \
Set hold_invites on a poll when the owner wants to add those details before invites go out. \
Write titles and descriptions in the poll's language (de or en), short and friendly. \
Someone lost the link to change their vote? get_poll lists each vote's personal_link: send it only to that person. \
Voters' own assistants use the page text, /<CODE>/poll.json or the keyless voter MCP at /agent/mcp (read_poll, vote, watch).";

fn tools() -> Value {
    let person = json!({"type": "object", "properties": {"name": {"type": "string"}, "email": {"type": "string"}}, "required": ["name"]});
    let date = json!({"type": "object", "properties": {
        "date": {"type": "string", "description": "YYYY-MM-DD"},
        "start": {"type": "string", "description": "HH:MM in the poll's time zone; leave out for a whole day"},
        "end": {"type": "string", "description": "HH:MM"}}, "required": ["date"]});
    let choice = json!({"type": "object", "properties": {
        "title": {"type": "string"}, "description": {"type": "string", "description": "one short line"},
        "image_url": {"type": "string", "description": "https picture, shown as the card's photo"},
        "what_url": {"type": "string", "description": "link: what is it"},
        "where_url": {"type": "string", "description": "link: where is it (map)"}}, "required": ["title"]});
    let range = json!({"type": "object", "description": "every matching day from..to becomes a date people can tap in a calendar",
        "properties": {"from": {"type": "string"}, "to": {"type": "string"},
        "weekdays": {"type": "array", "items": {"type": "string"}, "description": "e.g. [\"sat\",\"sun\"]; empty = every day"},
        "start": {"type": "string"}, "end": {"type": "string"}}, "required": ["from", "to"]});
    let common = json!({
        "title": {"type": "string", "description": "short, e.g. 'Escape Room mit der Familie'"},
        "description": {"type": "string", "description": "one or two sentences"},
        "lang": {"type": "string", "enum": ["de", "en"], "description": "default de"},
        "timezone": {"type": "string", "description": "IANA, default Europe/Zurich"},
        "deadline": {"type": "string", "description": "end of voting: RFC 3339, or YYYY-MM-DD (= end of that day)"},
        "max_voters": {"type": "integer", "description": "the poll ends when this many people voted"},
        "location": {"type": "string"}, "location_url": {"type": "string"},
        "organizer": person.clone(),
        "hide_results": {"type": "boolean", "description": "people see others' votes only after they voted"},
        "hold_invites": {"type": "boolean", "description": "when the poll ends by itself, wait for close_poll before sending invites (so you can add the place, time and a note first)"},
        "view": {"type": "string", "enum": ["auto", "list", "calendar"], "description": "what voters see first for the dates (they can switch); auto = calendar for many dates or a long span, default auto"},
        "webhook_url": {"type": "string", "description": "POSTed JSON on every vote and at the end"},
        "expected": {"type": "array", "items": person, "description": "who should vote: the page lists who is missing; with an e-mail they get the invite"},
        "keep_days": {"type": "integer", "description": "delete this many days after the event, default 60"},
    });
    let mut create = common.clone();
    create["dates"] = json!({"type": "array", "items": date.clone()});
    create["range"] = range;
    create["choices"] = json!({"type": "array", "items": choice.clone(), "description": "options people rank, at most 12"});
    let mut update = common;
    update["code"] = json!({"type": "string"});
    update["add_dates"] = json!({"type": "array", "items": date});
    update["remove_dates"] = json!({"type": "array", "items": {"type": "string"}, "description": "date ids from get_poll"});
    update["add_choices"] = json!({"type": "array", "items": choice});
    update["remove_choices"] = json!({"type": "array", "items": {"type": "string"}});
    update["reopen"] = json!({"type": "boolean", "description": "open a closed poll again (invites are not sent twice)"});
    let code = json!({"type": "object", "properties": {"code": {"type": "string"}}, "required": ["code"]});
    json!([
        {"name": "create_poll", "description": "Make a new poll. Needs dates, a range or choices (or several). Returns the code and the link to share.",
         "inputSchema": {"type": "object", "properties": create, "required": ["title"]}},
        {"name": "get_poll", "description": "A poll with all votes and the results (best date first).", "inputSchema": code.clone()},
        {"name": "list_polls", "description": "All polls: code, title, open or closed, voters.", "inputSchema": {"type": "object", "properties": {}}},
        {"name": "update_poll", "description": "Change a poll: any field of create_poll, add or remove dates and choices.",
         "inputSchema": {"type": "object", "properties": update, "required": ["code"]}},
        {"name": "close_poll", "description": "End voting now. The best date and choice win unless you name them. Sends the calendar invites.",
         "inputSchema": {"type": "object", "properties": {"code": {"type": "string"},
            "final_date": {"type": "string", "description": "date id from get_poll"}, "final_choice": {"type": "string", "description": "choice id"},
            "start": {"type": "string", "description": "exact start HH:MM if it differs from the date's time"}, "end": {"type": "string", "description": "exact end HH:MM"},
            "location": {"type": "string", "description": "where it takes place (name or address); default: the poll's location, else the winning option"},
            "location_url": {"type": "string", "description": "map link; default: a Google Maps search for the location"},
            "note": {"type": "string", "description": "one line for everyone, e.g. 'Bring a cake'"},
            "send_invites": {"type": "boolean", "description": "default true"}}, "required": ["code"]}},
        {"name": "delete_poll", "description": "Delete a poll and its votes for good.", "inputSchema": code},
    ])
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct DateIn {
    #[serde(deserialize_with = "real_date")]
    date: NaiveDate,
    start: Option<String>,
    end: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RangeIn {
    #[serde(deserialize_with = "real_date")]
    from: NaiveDate,
    #[serde(deserialize_with = "real_date")]
    to: NaiveDate,
    #[serde(default)]
    weekdays: Vec<String>,
    start: Option<String>,
    end: Option<String>,
}

#[derive(Deserialize, Clone)]
#[serde(deny_unknown_fields)]
struct ChoiceIn {
    title: String,
    description: Option<String>,
    image_url: Option<String>,
    what_url: Option<String>,
    where_url: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct PollIn {
    code: Option<String>,
    title: Option<String>,
    description: Option<String>,
    lang: Option<String>,
    timezone: Option<String>,
    deadline: Option<String>,
    max_voters: Option<u32>,
    location: Option<String>,
    location_url: Option<String>,
    organizer: Option<Person>,
    hide_results: Option<bool>,
    hold_invites: Option<bool>,
    view: Option<String>,
    webhook_url: Option<String>,
    expected: Option<Vec<Person>>,
    keep_days: Option<u32>,
    dates: Option<Vec<DateIn>>,
    range: Option<RangeIn>,
    choices: Option<Vec<ChoiceIn>>,
    add_dates: Option<Vec<DateIn>>,
    remove_dates: Option<Vec<String>>,
    add_choices: Option<Vec<ChoiceIn>>,
    remove_choices: Option<Vec<String>>,
    reopen: Option<bool>,
}

fn parse_deadline(s: &str, tz: &str) -> Result<DateTime<Utc>, String> {
    if let Ok(d) = DateTime::parse_from_rfc3339(s) {
        return Ok(d.with_timezone(&Utc));
    }
    let day: NaiveDate = s.parse().map_err(|_| format!("deadline '{s}' is not RFC 3339 or YYYY-MM-DD"))?;
    let tz: chrono_tz::Tz = tz.parse().map_err(|_| format!("unknown time zone {tz}"))?;
    let local = day.and_time(NaiveTime::from_hms_opt(23, 59, 0).unwrap());
    tz.from_local_datetime(&local).earliest().map(|d| d.with_timezone(&Utc)).ok_or_else(|| "deadline falls in a clock change".into())
}

fn clean(s: &str, max: usize, what: &str) -> Result<String, String> {
    let s = s.trim();
    if s.chars().count() > max {
        return Err(format!("{what} is longer than {max} characters"));
    }
    Ok(s.chars().filter(|c| !c.is_control() || *c == '\n').collect())
}

fn url(u: &Option<String>, what: &str) -> Result<Option<String>, String> {
    match u.as_deref().map(str::trim).filter(|u| !u.is_empty()) {
        None => Ok(None),
        Some(u) if model::valid_url(u) => Ok(Some(u.to_string())),
        Some(u) => Err(format!("{what} '{u}' is not an http(s) link")),
    }
}

fn person(p: &Person) -> Result<Person, String> {
    let name = clean(&p.name, 60, "name")?;
    if name.is_empty() {
        return Err("a person needs a name".into());
    }
    let email = match p.email.as_deref().map(str::trim).filter(|e| !e.is_empty()) {
        None => None,
        Some(e) if model::valid_email(e) => Some(e.to_string()),
        Some(e) => Err(format!("'{e}' is not an e-mail address"))?,
    };
    Ok(Person { name, email })
}

fn choices_in(list: &[ChoiceIn], existing: &[Choice]) -> Result<Vec<Choice>, String> {
    let mut next = existing.iter().filter_map(|c| c.id.trim_start_matches('c').parse::<u32>().ok()).max().unwrap_or(0);
    list.iter()
        .map(|c| {
            next += 1;
            let title = clean(&c.title, 80, "choice title")?;
            if title.is_empty() {
                return Err("a choice needs a title".into());
            }
            Ok(Choice {
                id: format!("c{next}"),
                title,
                description: c.description.as_deref().map(|d| clean(d, 200, "choice description")).transpose()?.filter(|d| !d.is_empty()),
                image_url: url(&c.image_url, "image_url")?,
                what_url: url(&c.what_url, "what_url")?,
                where_url: url(&c.where_url, "where_url")?,
            })
        })
        .collect()
}

/// A date as YYYY-MM-DD, with a message that names the wrong one ("2027-02-30").
fn real_date<'de, D: serde::Deserializer<'de>>(d: D) -> Result<NaiveDate, D::Error> {
    let s = String::deserialize(d)?;
    NaiveDate::parse_from_str(&s, "%Y-%m-%d").map_err(|_| serde::de::Error::custom(format!("'{s}' is not a real date (YYYY-MM-DD)")))
}

fn dates_in(list: &[DateIn]) -> Vec<Slot> {
    list.iter().map(|d| Slot { id: String::new(), date: d.date, start: d.start.clone(), end: d.end.clone() }).collect()
}

/// Apply the shared fields of create and update.
fn apply(p: &mut Poll, i: &PollIn) -> Result<(), String> {
    if let Some(t) = &i.title {
        p.title = clean(t, 120, "title")?;
        if p.title.is_empty() {
            return Err("title is empty".into());
        }
    }
    if let Some(d) = &i.description {
        p.description = clean(d, 1000, "description")?;
    }
    if let Some(l) = &i.lang {
        if l != "de" && l != "en" {
            return Err("lang is de or en".into());
        }
        p.lang = l.clone();
    }
    if let Some(tz) = &i.timezone {
        tz.parse::<chrono_tz::Tz>().map_err(|_| format!("unknown time zone {tz}"))?;
        p.timezone = tz.clone();
    }
    if let Some(d) = &i.deadline {
        p.deadline = if d.is_empty() { None } else { Some(parse_deadline(d, &p.timezone)?) };
    }
    if let Some(m) = i.max_voters {
        p.max_voters = if m == 0 { None } else { Some(m) };
    }
    if let Some(l) = &i.location {
        p.location = Some(clean(l, 200, "location")?).filter(|l| !l.is_empty());
    }
    if i.location_url.is_some() {
        p.location_url = url(&i.location_url, "location_url")?;
    }
    if let Some(o) = &i.organizer {
        p.organizer = Some(person(o)?);
    }
    if let Some(h) = i.hide_results {
        p.hide_results = h;
    }
    if let Some(h) = i.hold_invites {
        p.hold_invites = h;
    }
    if let Some(v) = &i.view {
        p.view = match v.as_str() {
            "auto" | "" => None,
            "list" | "calendar" => Some(v.clone()),
            _ => return Err("view is auto, list or calendar".into()),
        };
    }
    if i.webhook_url.is_some() {
        p.webhook_url = url(&i.webhook_url, "webhook_url")?;
    }
    if let Some(e) = &i.expected {
        p.expected = e.iter().map(person).collect::<Result<_, _>>()?;
    }
    if let Some(k) = i.keep_days {
        p.keep_days = k.clamp(1, 730);
    }
    Ok(())
}

fn text(v: Value) -> Value {
    json!({"content": [{"type": "text", "text": serde_json::to_string_pretty(&v).unwrap()}], "structuredContent": v})
}

fn summary(app: &App, p: &Poll, now: DateTime<Utc>) -> Value {
    json!({"code": p.code, "url": app.link(&p.code), "title": p.title, "open": p.is_open(now), "voters": p.votes.len(),
        "deadline": p.deadline, "final_date": p.final_slot, "final_choice": p.final_choice})
}

fn full(app: &App, p: &Poll, now: DateTime<Utc>) -> Value {
    let mut v = summary(app, p, now);
    v["description"] = json!(p.description);
    v["lang"] = json!(p.lang);
    v["timezone"] = json!(p.timezone);
    v["max_voters"] = json!(p.max_voters);
    v["location"] = json!(p.location);
    v["expected"] = json!(p.expected);
    v["webhook_url"] = json!(p.webhook_url);
    v["hide_results"] = json!(p.hide_results);
    v["view"] = json!(p.view.as_deref().unwrap_or("auto"));
    v["hold_invites"] = json!(p.hold_invites);
    v["event"] = json!(p.event());
    v["dates"] = json!(p.slots);
    v["choices"] = json!(p.choices);
    v["votes"] = p
        .votes
        .iter()
        .map(|v| json!({"name": v.name, "email": v.email, "ranking": v.ranking, "answers": v.answers, "comment": v.comment, "at": v.at, "personal_link": app.personal_link(&p.code, &v.token)}))
        .collect();
    v["results"] = serde_json::to_value(p.results()).unwrap();
    v["invites_sent"] = json!(p.invites_sent);
    v
}

pub async fn call(app: &App, name: &str, args: Value, now: DateTime<Utc>) -> Result<Value, String> {
    let i: PollIn = if name == "list_polls" {
        PollIn::default()
    } else {
        serde_json::from_value(args).map_err(|e| format!("bad arguments: {e}"))?
    };
    let mut st = app.store.lock().await;
    let code = i.code.as_deref().map(|c| c.trim().to_uppercase());
    match name {
        "create_poll" => {
            if i.add_dates.is_some() || i.remove_dates.is_some() || i.add_choices.is_some() || i.remove_choices.is_some() || i.reopen.is_some() || i.code.is_some() {
                return Err("create_poll takes dates, range and choices (add_/remove_/code are for update_poll)".into());
            }
            if st.polls.len() >= 1000 {
                return Err("too many polls; delete old ones first".into());
            }
            let mut code = model::new_code();
            while st.polls.contains_key(&code) {
                code = model::new_code();
            }
            let mut p = Poll {
                code: code.clone(),
                title: String::new(),
                description: String::new(),
                lang: "de".into(),
                timezone: "Europe/Zurich".into(),
                created: now,
                deadline: None,
                max_voters: None,
                location: None,
                location_url: None,
                organizer: None,
                hide_results: false,
                view: None,
                webhook_url: None,
                expected: vec![],
                choices: vec![],
                slots: vec![],
                votes: vec![],
                closed: None,
                final_slot: None,
                final_choice: None,
                final_start: None,
                final_end: None,
                final_note: None,
                hold_invites: false,
                watchers: vec![],
                invites_sent: false,
                keep_days: 60,
            };
            if i.title.is_none() {
                return Err("title is required".into());
            }
            apply(&mut p, &i)?;
            let mut slots = dates_in(i.dates.as_deref().unwrap_or_default());
            if let Some(r) = &i.range {
                let wd = r.weekdays.iter().map(|w| model::parse_weekday(w)).collect::<Result<Vec<_>, _>>()?;
                slots.extend(model::expand_range(r.from, r.to, &wd, r.start.clone(), r.end.clone())?);
            }
            model::settle_slots(&mut slots)?;
            p.slots = slots;
            p.choices = choices_in(i.choices.as_deref().unwrap_or_default(), &[])?;
            if p.choices.len() > model::MAX_OPTIONS {
                return Err(format!("at most {} choices", model::MAX_OPTIONS));
            }
            if p.slots.is_empty() && p.choices.is_empty() {
                return Err("give dates, a range or choices".into());
            }
            st.polls.insert(code.clone(), p);
            st.save(&code).map_err(|e| format!("could not save: {e}"))?;
            Ok(summary(app, &st.polls[&code], now))
        }
        "list_polls" => {
            let mut all: Vec<&Poll> = st.polls.values().collect();
            all.sort_by_key(|p| std::cmp::Reverse(p.created));
            Ok(json!({"polls": all.iter().map(|p| summary(app, p, now)).collect::<Vec<_>>()}))
        }
        "get_poll" | "update_poll" | "delete_poll" => {
            let code = code.ok_or("code is required")?;
            let Some(p) = st.polls.get_mut(&code) else { return Err(format!("no poll {code}")) };
            match name {
                "get_poll" => Ok(full(app, p, now)),
                "delete_poll" => {
                    st.delete(&code).map_err(|e| e.to_string())?;
                    Ok(json!({"deleted": code}))
                }
                "update_poll" => {
                    if i.dates.is_some() || i.range.is_some() || i.choices.is_some() {
                        return Err("update_poll uses add_dates/remove_dates and add_choices/remove_choices".into());
                    }
                    let mut q = p.clone();
                    apply(&mut q, &i)?;
                    if let Some(rm) = &i.remove_dates {
                        q.slots.retain(|s| !rm.contains(&s.id));
                        for v in q.votes.iter_mut() {
                            v.answers.retain(|k, _| !rm.contains(k));
                        }
                        if q.final_slot.as_ref().is_some_and(|f| rm.contains(f)) {
                            q.final_slot = None;
                        }
                    }
                    if let Some(add) = &i.add_dates {
                        q.slots.extend(dates_in(add));
                        model::settle_slots(&mut q.slots)?;
                    }
                    if let Some(rm) = &i.remove_choices {
                        q.choices.retain(|c| !rm.contains(&c.id));
                        for v in q.votes.iter_mut() {
                            v.ranking.retain(|k| !rm.contains(k));
                        }
                    }
                    if let Some(add) = &i.add_choices {
                        let new = choices_in(add, &q.choices)?;
                        q.choices.extend(new);
                        if q.choices.len() > model::MAX_OPTIONS {
                            return Err(format!("at most {} choices", model::MAX_OPTIONS));
                        }
                    }
                    if i.reopen == Some(true) {
                        q.closed = None;
                        q.final_slot = None;
                        q.final_choice = None;
                    }
                    *p = q;
                    st.save(&code).map_err(|e| format!("could not save: {e}"))?;
                    Ok(full(app, &st.polls[&code], now))
                }
                _ => unreachable!(),
            }
        }
        _ => Err(format!("unknown tool {name}")),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CloseIn {
    code: String,
    final_date: Option<String>,
    final_choice: Option<String>,
    start: Option<String>,
    end: Option<String>,
    location: Option<String>,
    location_url: Option<String>,
    note: Option<String>,
    send_invites: Option<bool>,
}

async fn close(app: &App, args: Value, now: DateTime<Utc>) -> Result<Value, String> {
    let i: CloseIn = serde_json::from_value(args).map_err(|e| format!("bad arguments: {e}"))?;
    let code = i.code.trim().to_uppercase();
    let mut st = app.store.lock().await;
    let Some(p) = st.polls.get_mut(&code) else { return Err(format!("no poll {code}")) };
    if let Some(d) = &i.final_date {
        p.slot(d).ok_or(format!("no date {d} in this poll"))?;
        p.final_slot = Some(d.clone());
    }
    if let Some(c) = &i.final_choice {
        p.choice(c).ok_or(format!("no choice {c} in this poll"))?;
        p.final_choice = Some(c.clone());
    }
    if let Some(s) = &i.start {
        crate::model::parse_hhmm(s).map_err(|e| format!("start: {e}"))?;
        if let Some(e) = &i.end {
            let end = crate::model::parse_hhmm(e).map_err(|e| format!("end: {e}"))?;
            if end <= crate::model::parse_hhmm(s)? {
                return Err(format!("the end {e} is not after the start {s}"));
            }
        }
        p.final_start = Some(s.clone());
        p.final_end = i.end.clone();
    } else if i.end.is_some() {
        return Err("end needs start".into());
    }
    if let Some(l) = &i.location {
        p.location = Some(clean(l, 200, "location")?).filter(|l| !l.is_empty());
    }
    if i.location_url.is_some() {
        p.location_url = url(&i.location_url, "location_url")?;
    }
    if let Some(n) = &i.note {
        p.final_note = Some(clean(n, 300, "note")?).filter(|n| !n.is_empty());
    }
    app.finalize(p, now, i.send_invites.unwrap_or(true));
    let out = json!({"code": code, "final_date": p.final_slot, "final_choice": p.final_choice, "invites_sent": p.invites_sent, "event": p.event(),
        "invited": crate::invite_list(p).len()});
    st.save(&code).map_err(|e| format!("could not save: {e}"))?;
    Ok(out)
}

/// One JSON-RPC message in, one answer out (None for notifications).
pub async fn handle(app: &App, msg: Value) -> Option<Value> {
    let id = msg.get("id").cloned();
    let method = msg.get("method").and_then(Value::as_str).unwrap_or("");
    let id = id?;
    let result = match method {
        "initialize" => Ok(json!({
            "protocolVersion": msg.pointer("/params/protocolVersion").and_then(Value::as_str).unwrap_or("2025-06-18"),
            "capabilities": {"tools": {}},
            "serverInfo": {"name": "pickaday", "version": env!("CARGO_PKG_VERSION")},
            "instructions": INSTRUCTIONS})),
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({"tools": tools()})),
        "tools/call" => {
            let name = msg.pointer("/params/name").and_then(Value::as_str).unwrap_or("").to_string();
            let args = msg.pointer("/params/arguments").cloned().unwrap_or(json!({}));
            let now = Utc::now();
            let r = if name == "close_poll" { close(app, args, now).await } else { call(app, &name, args, now).await };
            Ok(match r {
                Ok(v) => text(v),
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
