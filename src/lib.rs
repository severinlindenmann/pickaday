//! Pickaday: find a date with family and friends. Agents make polls over MCP (POST /mcp with a key);
//! people open /<CODE>, vote by name (e-mail optional) and get a calendar invite at the end.
//! Env: HOST PORT DATA_DIR BASE_PATH (set by orch publish) + PICKADAY_MCP_KEY PICKADAY_PUBLIC_URL
//! PICKADAY_SMTP_URL PICKADAY_MAIL_FROM.

pub mod agent;
pub mod mail;
pub mod mcp;
pub mod model;
pub mod store;
pub mod web;

use chrono::{DateTime, Duration, Utc};
use model::{Answer, Poll, Vote, same_name};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::net::IpAddr;
use std::sync::Arc;
use tokio::sync::Mutex;

/// A vote as the page and the voters' assistants send it.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VoteIn {
    pub name: String,
    pub email: Option<String>,
    #[serde(default)]
    pub ranking: Vec<String>,
    #[serde(default)]
    pub answers: BTreeMap<String, Answer>,
    pub comment: Option<String>,
    pub token: Option<String>,
}

/// A saved vote: the voter's token, their personal link and the page data as they now see it.
pub struct Voted {
    pub token: String,
    pub link: String,
    pub view: serde_json::Value,
}

pub struct App {
    pub store: Mutex<store::Store>,
    pub mailer: Arc<mail::Mailer>,
    /// Public address of the app without a trailing slash, e.g. https://publish.severin.io/a/pickaday
    pub base_url: String,
    pub mcp_key: Option<String>,
    pub http: reqwest::Client,
    /// When a "send me my link" mail last went out, per poll and address (one per 10 minutes).
    pub resent: std::sync::Mutex<std::collections::HashMap<String, DateTime<Utc>>>,
}

impl App {
    pub fn link(&self, code: &str) -> String {
        format!("{}/{code}", self.base_url)
    }

    pub fn personal_link(&self, code: &str, token: &str) -> String {
        format!("{}/{code}?me={token}", self.base_url)
    }

    /// Send mails on a blocking thread so the server never waits on SMTP.
    pub fn send_mail(&self, to: String, subject: String, text: String, ics: Option<String>) {
        let mailer = self.mailer.clone();
        tokio::task::spawn_blocking(move || {
            if let Err(e) = mailer.send(&to, &subject, &text, ics.as_deref()) {
                eprintln!("mail to {to} failed: {e}");
            }
        });
    }

    pub fn webhook(&self, poll: &Poll, event: &str) {
        let body = webhook_body(poll, event, &self.link(&poll.code));
        if let Some(url) = poll.webhook_url.clone() {
            let http = self.http.clone();
            let body = body.clone();
            tokio::spawn(async move {
                match http.post(&url).json(&body).timeout(std::time::Duration::from_secs(10)).send().await {
                    Ok(r) if !r.status().is_success() => eprintln!("webhook {url}: HTTP {}", r.status()),
                    Err(e) => eprintln!("webhook {url}: {e}"),
                    _ => {}
                }
            });
        }
        // Voters' assistants: checked again at send time and pinned to the checked address.
        for w in poll.watchers.iter().filter(|w| w.events.iter().any(|e| e == event)) {
            let (url, body) = (w.url.clone(), body.clone());
            tokio::spawn(async move {
                let Some((host, addr)) = public_target(&url).await else { return eprintln!("watcher {url}: not a public address") };
                let client = reqwest::Client::builder().resolve(&host, addr).redirect(reqwest::redirect::Policy::none()).timeout(std::time::Duration::from_secs(10)).build();
                if let Ok(c) = client {
                    if let Err(e) = c.post(&url).json(&body).send().await {
                        eprintln!("watcher {url}: {e}");
                    }
                }
            });
        }
    }

    /// Mail the personal links of the votes made with this address. Says nothing about whether there were any.
    pub fn send_links_again(&self, p: &Poll, email: &str, now: DateTime<Utc>) {
        let email = email.trim().to_lowercase();
        let votes: Vec<(String, String)> = p
            .votes
            .iter()
            .filter(|v| v.email.as_deref().is_some_and(|e| e.to_lowercase() == email))
            .map(|v| (v.name.clone(), self.personal_link(&p.code, &v.token)))
            .collect();
        if votes.is_empty() {
            return;
        }
        let key = format!("{} {email}", p.code);
        {
            let mut sent = self.resent.lock().unwrap();
            if sent.get(&key).is_some_and(|t| now - *t < Duration::minutes(10)) {
                return;
            }
            sent.retain(|_, t| now - *t < Duration::minutes(10));
            sent.insert(key, now);
        }
        let (s, t) = mail::links_again_mail(p, &votes);
        self.send_mail(email, s, t, None);
    }

    /// Check and save a vote (new, or changed with its token). The caller saves the store.
    pub fn cast_vote(&self, p: &mut Poll, i: VoteIn, now: DateTime<Utc>) -> Result<Voted, (u16, &'static str)> {
        let name: String = i.name.trim().chars().filter(|c| !c.is_control()).take(60).collect();
        if name.is_empty() {
            return Err((400, "name_missing"));
        }
        let email = match i.email.as_deref().map(str::trim).filter(|e| !e.is_empty()) {
            None => None,
            Some(e) if model::valid_email(e) => Some(e.to_string()),
            Some(_) => return Err((400, "email_invalid")),
        };
        if i.answers.keys().any(|k| p.slot(k).is_none()) || i.ranking.iter().any(|k| p.choice(k).is_none()) {
            return Err((400, "unknown_option"));
        }
        let mut ranking = vec![];
        for r in i.ranking {
            if !ranking.contains(&r) {
                ranking.push(r);
            }
        }
        if i.answers.is_empty() && ranking.is_empty() {
            return Err((400, "nothing_chosen"));
        }
        let comment: Option<String> = i
            .comment
            .map(|c| c.trim().chars().filter(|c| !c.is_control() || *c == '\n').take(300).collect::<String>())
            .filter(|c| !c.is_empty());
        let mine = i.token.as_deref().and_then(|t| p.votes.iter().position(|v| v.token == t));
        // A changed vote is fine until the poll is closed; a new one also needs room and time.
        if p.closed.is_some() || (mine.is_none() && !p.is_open(now)) {
            return Err((409, "closed"));
        }
        if p.votes.iter().enumerate().any(|(n, v)| Some(n) != mine && same_name(&v.name, &name)) {
            return Err((409, "name_taken"));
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
                    return Err((409, "full"));
                }
                let token = model::new_token();
                p.votes.push(Vote { token: token.clone(), name: name.clone(), email: email.clone(), ranking, answers: i.answers, comment, at: now });
                (token, email.is_some())
            }
        };
        let link = self.personal_link(&p.code, &token);
        if new_email {
            let (s, t) = crate::mail::personal_link_mail(p, &name, &link);
            self.send_mail(email.clone().unwrap(), s, t, None);
        }
        self.webhook(p, "vote");
        if p.closed.is_none() && p.full() {
            let send = !p.hold_invites;
            self.finalize(p, now, send);
        }
        let me = p.votes.iter().find(|v| v.token == token).cloned();
        let view = p.public_view(me.as_ref(), now);
        Ok(Voted { token, link, view })
    }

    /// Close (if not yet), settle the winner, mail the invites once and call the webhook.
    pub fn finalize(&self, poll: &mut Poll, now: DateTime<Utc>, send_invites: bool) {
        let was_closed = poll.closed.is_some();
        poll.close(now);
        if send_invites && !poll.invites_sent {
            if let Some(ev) = poll.event() {
                let organizer = self.mailer.from_address();
                for (name, email) in invite_list(poll) {
                    let link = match poll.votes.iter().find(|v| v.email.as_deref() == Some(email.as_str())) {
                        Some(v) => self.personal_link(&poll.code, &v.token),
                        None => self.link(&poll.code),
                    };
                    let ics = mail::ics(poll, &ev, &link, &organizer, Some((&name, &email)));
                    let (subject, text) = mail::invite_mail(poll, &name, &ev, &link);
                    self.send_mail(email, subject, text, Some(ics));
                }
                poll.invites_sent = true;
            }
        }
        if !was_closed {
            self.webhook(poll, "closed");
        }
    }

    /// One pass of the clock: end polls past their end, delete old polls.
    pub async fn tick(&self, now: DateTime<Utc>) {
        let mut st = self.store.lock().await;
        let codes: Vec<String> = st.polls.keys().cloned().collect();
        let mut gone = vec![];
        for code in codes {
            let mut changed = false;
            {
                let p = st.polls.get_mut(&code).unwrap();
                if p.closed.is_none() && !p.is_open(now) {
                    let send = !p.hold_invites;
                    self.finalize(p, now, send);
                    changed = true;
                }
                let last = p.slots.iter().map(|s| s.date).max();
                if let Some(closed) = p.closed {
                    let end = last.map(|d| d.and_hms_opt(23, 59, 0).unwrap().and_utc()).filter(|d| *d > closed).unwrap_or(closed);
                    if now > end + Duration::days(p.keep_days as i64) {
                        gone.push(code.clone());
                    }
                }
            }
            if changed {
                let _ = st.save(&code);
            }
        }
        for code in gone {
            eprintln!("deleting poll {code}: past its keep time");
            let _ = st.delete(&code);
        }
    }
}

/// Everyone with an address: voters, expected people and the organizer, once each.
pub fn invite_list(poll: &Poll) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = vec![];
    let people = poll
        .votes
        .iter()
        .filter_map(|v| v.email.as_ref().map(|e| (v.name.clone(), e.clone())))
        .chain(poll.expected.iter().filter_map(|p| p.email.as_ref().map(|e| (p.name.clone(), e.clone()))))
        .chain(poll.organizer.iter().filter_map(|p| p.email.as_ref().map(|e| (p.name.clone(), e.clone()))));
    for (n, e) in people {
        if !out.iter().any(|(_, x)| x.eq_ignore_ascii_case(&e)) {
            out.push((n, e));
        }
    }
    out
}

/// Not loopback, private, link-local, shared (100.64/10), multicast or unspecified.
pub fn public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(a) => {
            let o = a.octets();
            !(a.is_private() || a.is_loopback() || a.is_link_local() || a.is_broadcast() || a.is_documentation() || a.is_unspecified() || a.is_multicast() || o[0] == 0 || (o[0] == 100 && (o[1] & 0xc0) == 64))
        }
        IpAddr::V6(a) => {
            let s = a.segments();
            if let Some(v4) = a.to_ipv4_mapped() {
                return public_ip(IpAddr::V4(v4));
            }
            !(a.is_loopback() || a.is_unspecified() || a.is_multicast() || (s[0] & 0xfe00) == 0xfc00 || (s[0] & 0xffc0) == 0xfe80)
        }
    }
}

/// An https URL whose host resolves only to public addresses: the host and the address to connect to.
pub async fn public_target(url: &str) -> Option<(String, std::net::SocketAddr)> {
    let u = reqwest::Url::parse(url).ok()?;
    if u.scheme() != "https" || !u.username().is_empty() || u.password().is_some() {
        return None;
    }
    let host = u.host_str()?.to_string();
    let addrs: Vec<_> = tokio::net::lookup_host((host.as_str(), u.port_or_known_default()?)).await.ok()?.collect();
    if addrs.is_empty() || !addrs.iter().all(|a| public_ip(a.ip())) {
        return None;
    }
    Some((host, addrs[0]))
}

pub fn webhook_body(poll: &Poll, event: &str, link: &str) -> serde_json::Value {
    let r = poll.results();
    let label = |id: &Option<String>| -> Option<String> {
        let id = id.as_deref()?;
        poll.slot(id).map(|s| mail::when_text(poll, s)).or_else(|| poll.choice(id).map(|c| c.title.clone()))
    };
    serde_json::json!({
        "event": event,
        "summary": format!("Pickaday: {} ({} voted{})", poll.title, r.voters,
            label(&poll.final_slot).map(|w| format!(", final: {w}")).unwrap_or_default()),
        "code": poll.code,
        "title": poll.title,
        "url": link,
        "voters": poll.votes.iter().map(|v| v.name.clone()).collect::<Vec<_>>(),
        "missing": r.missing,
        "best_date": label(&r.best_slot),
        "best_choice": label(&r.best_choice),
        "final_date": label(&poll.final_slot),
        "final_choice": label(&poll.final_choice),
        "closed": poll.closed.is_some(),
        "dates": r.slots.iter().take(5).map(|s| serde_json::json!({"date": label(&Some(s.id.clone())), "yes": s.yes, "maybe": s.maybe, "no": s.no})).collect::<Vec<_>>(),
        "choices": r.choices.iter().map(|c| serde_json::json!({"choice": label(&Some(c.id.clone())), "points": c.points})).collect::<Vec<_>>(),
    })
}

pub fn app_from_env() -> Result<Arc<App>, String> {
    app_at(&std::env::var("DATA_DIR").unwrap_or_else(|_| ".data".into()))
}

pub fn app_at(data: &str) -> Result<Arc<App>, String> {
    let base_url = std::env::var("PICKADAY_PUBLIC_URL").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| {
        let host = std::env::var("HOST").unwrap_or_else(|_| "127.0.0.1".into());
        let port = std::env::var("PORT").unwrap_or_else(|_| "8000".into());
        format!("http://{host}:{port}{}", std::env::var("BASE_PATH").unwrap_or_default())
    });
    let mcp_key = std::env::var("PICKADAY_MCP_KEY").ok().filter(|k| k.len() >= 16);
    if mcp_key.is_none() {
        eprintln!("PICKADAY_MCP_KEY not set (or shorter than 16): the MCP endpoint refuses every call");
    }
    let mailer = mail::Mailer::from_env()?;
    if matches!(mailer, mail::Mailer::Log) {
        eprintln!("PICKADAY_SMTP_URL not set: mails are written to this log, not sent");
    }
    Ok(Arc::new(App {
        store: Mutex::new(store::Store::open(data).map_err(|e| format!("DATA_DIR {data}: {e}"))?),
        mailer: Arc::new(mailer),
        base_url: base_url.trim_end_matches('/').to_string(),
        mcp_key,
        http: reqwest::Client::new(),
        resent: Default::default(),
    }))
}
