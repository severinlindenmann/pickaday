//! Pickaday: find a date with family and friends. Agents make polls over MCP (POST /mcp with a key);
//! people open /<CODE>, vote by name (e-mail optional) and get a calendar invite at the end.
//! Env: HOST PORT DATA_DIR BASE_PATH (set by orch publish) + PICKADAY_MCP_KEY PICKADAY_PUBLIC_URL
//! PICKADAY_SMTP_URL PICKADAY_MAIL_FROM.

pub mod mail;
pub mod mcp;
pub mod model;
pub mod store;
pub mod web;

use chrono::{DateTime, Duration, Utc};
use model::Poll;
use std::sync::Arc;
use tokio::sync::Mutex;

pub struct App {
    pub store: Mutex<store::Store>,
    pub mailer: Arc<mail::Mailer>,
    /// Public address of the app without a trailing slash, e.g. https://publish.severin.io/a/pickaday
    pub base_url: String,
    pub mcp_key: Option<String>,
    pub http: reqwest::Client,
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
        let Some(url) = poll.webhook_url.clone() else { return };
        let body = webhook_body(poll, event, &self.link(&poll.code));
        let http = self.http.clone();
        tokio::spawn(async move {
            match http.post(&url).json(&body).timeout(std::time::Duration::from_secs(10)).send().await {
                Ok(r) if !r.status().is_success() => eprintln!("webhook {url}: HTTP {}", r.status()),
                Err(e) => eprintln!("webhook {url}: {e}"),
                _ => {}
            }
        });
    }

    /// Close (if not yet), settle the winner, mail the invites once and call the webhook.
    pub fn finalize(&self, poll: &mut Poll, now: DateTime<Utc>, send_invites: bool) {
        let was_closed = poll.closed.is_some();
        poll.close(now);
        if send_invites && !poll.invites_sent {
            if let Some(slot) = poll.final_slot.as_deref().and_then(|id| poll.slot(id)).cloned() {
                let choice = poll.final_choice.as_deref().and_then(|id| poll.choice(id)).cloned();
                let organizer = self.mailer.from_address();
                for (name, email) in invite_list(poll) {
                    let link = match poll.votes.iter().find(|v| v.email.as_deref() == Some(email.as_str())) {
                        Some(v) => self.personal_link(&poll.code, &v.token),
                        None => self.link(&poll.code),
                    };
                    let ics = mail::ics(poll, &slot, choice.as_ref(), &link, &organizer, Some((&name, &email)));
                    let (subject, text) = mail::invite_mail(poll, &name, &slot, choice.as_ref(), &link);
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
                    self.finalize(p, now, true);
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
    }))
}
