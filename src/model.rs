//! Polls, votes and results. Pure data and rules: no I/O here.

use chrono::{DateTime, Datelike, NaiveDate, NaiveTime, Utc, Weekday};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Codes and tokens use letters people can read aloud: no 0/O, 1/I/L.
pub const CODE_ALPHABET: &[u8] = b"23456789ABCDEFGHJKMNPQRSTUVWXYZ";
pub const CODE_LEN: usize = 8;
pub const MAX_DATES: usize = 400;
pub const MAX_OPTIONS: usize = 12;
pub const MAX_VOTES: usize = 300;

pub fn random_string(alphabet: &[u8], len: usize) -> String {
    let mut buf = vec![0u8; len];
    getrandom::fill(&mut buf).expect("random source");
    buf.iter().map(|b| alphabet[(*b as usize) % alphabet.len()] as char).collect()
}

pub fn new_code() -> String {
    random_string(CODE_ALPHABET, CODE_LEN)
}

pub fn new_token() -> String {
    random_string(b"abcdefghijkmnpqrstuvwxyz23456789", 20)
}

pub fn valid_code(code: &str) -> bool {
    code.len() == CODE_LEN && code.bytes().all(|b| CODE_ALPHABET.contains(&b))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Answer {
    Yes,
    Maybe,
    No,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Choice {
    pub id: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub what_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub where_url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Slot {
    pub id: String,
    pub date: NaiveDate,
    /// "HH:MM" in the poll's time zone; none = all day.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end: Option<String>,
}

/// An assistant's own webhook: called on the events it asked for ("vote", "closed").
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Watcher {
    pub url: String,
    pub events: Vec<String>,
    pub since: DateTime<Utc>,
}

pub const MAX_WATCHERS: usize = 10;

/// What was settled, as people see it in the invite: the final date with its exact time, the place and a map link.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Event {
    pub slot: Slot,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub what: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub place: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub map_url: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// A Google Maps search for a place name or address.
pub fn maps_link(place: &str) -> String {
    let q: String = place
        .bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => (b as char).to_string(),
            b' ' => "+".to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect();
    format!("https://www.google.com/maps/search/?api=1&query={q}")
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Person {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub email: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Vote {
    pub token: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub email: Option<String>,
    /// Choice ids, favourite first. May be shorter than the list of choices.
    #[serde(default)]
    pub ranking: Vec<String>,
    /// Slot id -> answer. A slot without an answer counts as no answer (not as No).
    #[serde(default)]
    pub answers: BTreeMap<String, Answer>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comment: Option<String>,
    pub at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Poll {
    pub code: String,
    pub title: String,
    #[serde(default)]
    pub description: String,
    /// "de" or "en": the language the page opens in (people can switch).
    pub lang: String,
    /// IANA time zone of the times, e.g. "Europe/Zurich".
    pub timezone: String,
    pub created: DateTime<Utc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deadline: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_voters: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub location: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub location_url: Option<String>,
    /// Who plans it: named on the page; with an address, it gets the invite too.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub organizer: Option<Person>,
    #[serde(default)]
    pub hide_results: bool,
    /// What voters see first for the dates: "list" or "calendar"; none = chosen by the dates.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub view: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub webhook_url: Option<String>,
    #[serde(default)]
    pub expected: Vec<Person>,
    #[serde(default)]
    pub choices: Vec<Choice>,
    #[serde(default)]
    pub slots: Vec<Slot>,
    #[serde(default)]
    pub votes: Vec<Vote>,
    #[serde(default)]
    pub closed: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub final_slot: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub final_choice: Option<String>,
    #[serde(default)]
    pub invites_sent: bool,
    /// The exact time of the final date when it differs from the slot ("HH:MM").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub final_start: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub final_end: Option<String>,
    /// A line for everyone at the end, e.g. "Bring a cake".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub final_note: Option<String>,
    /// Close at the end but send the invites only with close_poll (to add the details first).
    #[serde(default)]
    pub hold_invites: bool,
    /// Webhooks that voters' assistants set for themselves (public https addresses only).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub watchers: Vec<Watcher>,
    /// Days after the end (or the final date) when the poll is deleted.
    #[serde(default = "default_keep")]
    pub keep_days: u32,
}

fn default_keep() -> u32 {
    60
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct SlotResult {
    pub id: String,
    pub yes: u32,
    pub maybe: u32,
    pub no: u32,
    /// yes + maybe/2, the sort key.
    pub score: f32,
    pub yes_names: Vec<String>,
    pub maybe_names: Vec<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct ChoiceResult {
    pub id: String,
    /// Borda points: first place of n choices gets n, the next n-1, ...
    pub points: u32,
    pub first_places: u32,
}

#[derive(Debug, Clone, Serialize)]
pub struct Results {
    pub voters: u32,
    /// Best first.
    pub slots: Vec<SlotResult>,
    /// Best first.
    pub choices: Vec<ChoiceResult>,
    pub best_slot: Option<String>,
    pub best_choice: Option<String>,
    /// Expected people who have not voted yet.
    pub missing: Vec<String>,
}

pub fn same_name(a: &str, b: &str) -> bool {
    a.trim().to_lowercase() == b.trim().to_lowercase()
}

impl Poll {
    pub fn is_open(&self, now: DateTime<Utc>) -> bool {
        self.closed.is_none() && self.deadline.is_none_or(|d| now < d) && !self.full()
    }

    pub fn full(&self) -> bool {
        self.max_voters.is_some_and(|m| self.votes.len() as u32 >= m)
    }

    pub fn slot(&self, id: &str) -> Option<&Slot> {
        self.slots.iter().find(|s| s.id == id)
    }

    pub fn choice(&self, id: &str) -> Option<&Choice> {
        self.choices.iter().find(|c| c.id == id)
    }

    /// The settled event, once there is a final date. The place is the poll's location, else the winning option;
    /// the map link is the given one, else the option's "where" link, else a Google Maps search for the place.
    pub fn event(&self) -> Option<Event> {
        let mut slot = self.final_slot.as_deref().and_then(|id| self.slot(id)).cloned()?;
        if let Some(s) = &self.final_start {
            slot.start = Some(s.clone());
            slot.end = self.final_end.clone();
        }
        let choice = self.final_choice.as_deref().and_then(|id| self.choice(id));
        let place = self.location.clone().or_else(|| choice.map(|c| c.title.clone()));
        let map_url = match (&self.location, &self.location_url) {
            (Some(_), Some(u)) => Some(u.clone()),
            (Some(l), None) => Some(maps_link(l)),
            (None, _) => choice.and_then(|c| c.where_url.clone()).or_else(|| place.as_deref().map(maps_link)),
        };
        Some(Event {
            slot,
            what: choice.map(|c| c.title.clone()),
            place,
            map_url,
            links: choice.and_then(|c| c.what_url.clone()).into_iter().collect(),
            note: self.final_note.clone(),
        })
    }

    pub fn results(&self) -> Results {
        let n = self.choices.len() as u32;
        let mut slots: Vec<SlotResult> = self
            .slots
            .iter()
            .map(|s| {
                let mut r = SlotResult { id: s.id.clone(), yes: 0, maybe: 0, no: 0, score: 0.0, yes_names: vec![], maybe_names: vec![] };
                for v in &self.votes {
                    match v.answers.get(&s.id) {
                        Some(Answer::Yes) => {
                            r.yes += 1;
                            r.yes_names.push(v.name.clone());
                        }
                        Some(Answer::Maybe) => {
                            r.maybe += 1;
                            r.maybe_names.push(v.name.clone());
                        }
                        Some(Answer::No) => r.no += 1,
                        None => {}
                    }
                }
                r.score = r.yes as f32 + r.maybe as f32 / 2.0;
                r
            })
            .collect();
        // Most yes+maybe/2, then most yes, then the earliest (slots keep their date order).
        let order: BTreeMap<&str, usize> = self.slots.iter().enumerate().map(|(i, s)| (s.id.as_str(), i)).collect();
        slots.sort_by(|a, b| {
            b.score
                .partial_cmp(&a.score)
                .unwrap()
                .then(b.yes.cmp(&a.yes))
                .then(order[a.id.as_str()].cmp(&order[b.id.as_str()]))
        });
        let mut choices: Vec<ChoiceResult> =
            self.choices.iter().map(|c| ChoiceResult { id: c.id.clone(), points: 0, first_places: 0 }).collect();
        for v in &self.votes {
            for (pos, id) in v.ranking.iter().enumerate() {
                if let Some(r) = choices.iter_mut().find(|r| &r.id == id) {
                    r.points += n.saturating_sub(pos as u32);
                    if pos == 0 {
                        r.first_places += 1;
                    }
                }
            }
        }
        let corder: BTreeMap<String, usize> = self.choices.iter().enumerate().map(|(i, c)| (c.id.clone(), i)).collect();
        choices.sort_by(|a, b| {
            b.points.cmp(&a.points).then(b.first_places.cmp(&a.first_places)).then(corder[&a.id].cmp(&corder[&b.id]))
        });
        let best_slot = slots.first().filter(|s| s.score > 0.0).map(|s| s.id.clone());
        let best_choice = choices.first().filter(|c| c.points > 0).map(|c| c.id.clone());
        let missing = self
            .expected
            .iter()
            .filter(|p| !self.votes.iter().any(|v| same_name(&v.name, &p.name)))
            .map(|p| p.name.clone())
            .collect();
        Results { voters: self.votes.len() as u32, slots, choices, best_slot, best_choice, missing }
    }

    /// Close the poll and settle what is not set yet from the results.
    pub fn close(&mut self, now: DateTime<Utc>) {
        if self.closed.is_none() {
            self.closed = Some(now);
        }
        let r = self.results();
        if self.final_slot.is_none() {
            self.final_slot = r.best_slot;
        }
        if self.final_choice.is_none() {
            self.final_choice = r.best_choice;
        }
    }

    /// The JSON the voting page gets: no tokens or addresses of others.
    pub fn public_view(&self, me: Option<&Vote>, now: DateTime<Utc>) -> serde_json::Value {
        let open = self.is_open(now);
        let show_results = !self.hide_results || me.is_some() || !open;
        let votes: Vec<serde_json::Value> = if show_results {
            self.votes
                .iter()
                .map(|v| serde_json::json!({"name": v.name, "ranking": v.ranking, "answers": v.answers, "comment": v.comment}))
                .collect()
        } else {
            vec![]
        };
        serde_json::json!({
            "code": self.code,
            "title": self.title,
            "description": self.description,
            "lang": self.lang,
            "timezone": self.timezone,
            "deadline": self.deadline,
            "max_voters": self.max_voters,
            "location": self.location,
            "location_url": self.location_url,
            "organizer": self.organizer.as_ref().map(|o| o.name.clone()),
            "choices": self.choices,
            "slots": self.slots,
            "open": open,
            "closed": self.closed,
            "final_slot": self.final_slot,
            "final_choice": self.final_choice,
            "event": self.event(),
            "voter_count": self.votes.len(),
            "show_results": show_results,
            "view": self.view,
            "votes": votes,
            "results": if show_results { serde_json::to_value(self.results()).unwrap() } else { serde_json::Value::Null },
            "expected": self.expected.iter().map(|p| p.name.clone()).collect::<Vec<_>>(),
            // Who has not voted yet: shown even when results are hidden, so name buttons never offer a taken name.
            "missing": self.expected.iter().filter(|p| !self.votes.iter().any(|v| same_name(&v.name, &p.name))).map(|p| p.name.clone()).collect::<Vec<_>>(),
            "me": me.map(|v| serde_json::json!({"name": v.name, "email": v.email, "ranking": v.ranking, "answers": v.answers, "comment": v.comment, "token": v.token})),
        })
    }
}

pub fn parse_hhmm(s: &str) -> Result<NaiveTime, String> {
    NaiveTime::parse_from_str(s, "%H:%M").map_err(|_| format!("time '{s}' is not HH:MM"))
}

pub fn parse_weekday(s: &str) -> Result<Weekday, String> {
    match s.to_lowercase().get(..3).unwrap_or("") {
        "mon" | "mo" => Ok(Weekday::Mon),
        "tue" => Ok(Weekday::Tue),
        "wed" => Ok(Weekday::Wed),
        "thu" => Ok(Weekday::Thu),
        "fri" => Ok(Weekday::Fri),
        "sat" => Ok(Weekday::Sat),
        "sun" => Ok(Weekday::Sun),
        _ => Err(format!("weekday '{s}' is not one of mon..sun")),
    }
}

/// All days from `from` to `to` (inclusive) on the given weekdays (all when empty), as slots.
pub fn expand_range(
    from: NaiveDate,
    to: NaiveDate,
    weekdays: &[Weekday],
    start: Option<String>,
    end: Option<String>,
) -> Result<Vec<Slot>, String> {
    if to < from {
        return Err("range: 'to' is before 'from'".into());
    }
    let mut out = vec![];
    let mut d = from;
    while d <= to {
        if weekdays.is_empty() || weekdays.contains(&d.weekday()) {
            out.push(Slot { id: String::new(), date: d, start: start.clone(), end: end.clone() });
            if out.len() > MAX_DATES {
                return Err(format!("range gives more than {MAX_DATES} days; pick fewer weekdays or a shorter range"));
            }
        }
        d = d.succ_opt().ok_or("range: date out of bounds")?;
    }
    Ok(out)
}

/// Give slots stable ids ("2027-01-09" or "2027-01-09T14:00") and sort them by date and time.
pub fn settle_slots(slots: &mut Vec<Slot>) -> Result<(), String> {
    for s in slots.iter_mut() {
        if let Some(t) = &s.start {
            parse_hhmm(t)?;
        }
        if let Some(t) = &s.end {
            let end = parse_hhmm(t)?;
            match &s.start {
                None => return Err(format!("{}: an end time needs a start time", s.date)),
                Some(st) if end <= parse_hhmm(st)? => return Err(format!("{}: the end {t} is not after the start {st}", s.date)),
                _ => {}
            }
        }
        s.id = match &s.start {
            Some(t) => format!("{}T{}", s.date, t),
            None => s.date.to_string(),
        };
    }
    slots.sort_by(|a, b| a.id.cmp(&b.id));
    slots.dedup_by(|a, b| a.id == b.id);
    if slots.len() > MAX_DATES {
        return Err(format!("at most {MAX_DATES} dates"));
    }
    Ok(())
}

pub fn valid_url(u: &str) -> bool {
    (u.starts_with("https://") || u.starts_with("http://")) && u.len() < 2000 && !u.chars().any(|c| c.is_whitespace() || c == '"' || c == '<' || c == '>')
}

pub fn valid_email(e: &str) -> bool {
    let e = e.trim();
    let Some((local, domain)) = e.split_once('@') else { return false };
    !local.is_empty()
        && domain.contains('.')
        && !domain.starts_with('.')
        && !domain.ends_with('.')
        && e.len() < 200
        && e.chars().all(|c| c.is_ascii_alphanumeric() || "@.-_+".contains(c))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn poll() -> Poll {
        let mut slots = vec![
            Slot { id: String::new(), date: "2027-01-24".parse().unwrap(), start: Some("10:00".into()), end: Some("13:00".into()) },
            Slot { id: String::new(), date: "2027-01-17".parse().unwrap(), start: None, end: None },
        ];
        settle_slots(&mut slots).unwrap();
        Poll {
            code: "ABCDEFGH".into(),
            title: "t".into(),
            description: String::new(),
            lang: "de".into(),
            timezone: "Europe/Zurich".into(),
            created: Utc::now(),
            deadline: None,
            max_voters: Some(2),
            location: None,
            location_url: None,
            organizer: None,
            hide_results: false,
            view: None,
            webhook_url: None,
            expected: vec![Person { name: "Grosi".into(), email: None }, Person { name: "Hans".into(), email: None }],
            choices: vec![
                Choice { id: "a".into(), title: "A".into(), description: None, image_url: None, what_url: None, where_url: None },
                Choice { id: "b".into(), title: "B".into(), description: None, image_url: None, what_url: None, where_url: None },
                Choice { id: "c".into(), title: "C".into(), description: None, image_url: None, what_url: None, where_url: None },
            ],
            slots,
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
        }
    }

    fn vote(name: &str, ranking: &[&str], answers: &[(&str, Answer)]) -> Vote {
        Vote {
            token: new_token(),
            name: name.into(),
            email: None,
            ranking: ranking.iter().map(|s| s.to_string()).collect(),
            answers: answers.iter().map(|(k, v)| (k.to_string(), *v)).collect(),
            comment: None,
            at: Utc::now(),
        }
    }

    #[test]
    fn slots_get_ids_and_date_order() {
        let p = poll();
        assert_eq!(p.slots[0].id, "2027-01-17");
        assert_eq!(p.slots[1].id, "2027-01-24T10:00");
    }

    #[test]
    fn maybe_counts_half_and_earliest_wins_a_tie() {
        let mut p = poll();
        p.votes.push(vote("Grosi", &[], &[("2027-01-17", Answer::Maybe), ("2027-01-24T10:00", Answer::Maybe)]));
        let r = p.results();
        assert_eq!(r.best_slot.as_deref(), Some("2027-01-17"));
        p.votes.push(vote("Hans", &[], &[("2027-01-24T10:00", Answer::Yes)]));
        let r = p.results();
        assert_eq!(r.slots[0].id, "2027-01-24T10:00");
        assert_eq!(r.slots[0].score, 1.5);
        assert_eq!(r.slots[0].maybe_names, vec!["Grosi"]);
        assert!(r.missing.is_empty());
    }

    #[test]
    fn borda_ranking_with_first_place_tiebreak() {
        let mut p = poll();
        p.votes.push(vote("x", &["a", "b", "c"], &[]));
        p.votes.push(vote("y", &["b", "c", "a"], &[]));
        // a: 3+1=4, b: 2+3=5, c: 1+2=3
        let r = p.results();
        assert_eq!(r.best_choice.as_deref(), Some("b"));
        assert_eq!(r.choices.iter().map(|c| c.points).collect::<Vec<_>>(), vec![5, 4, 3]);
        let mut q = poll();
        q.votes.push(vote("x", &["a", "b"], &[]));
        q.votes.push(vote("y", &["b", "a"], &[]));
        // tie on points and first places: the earlier choice wins
        assert_eq!(q.results().best_choice.as_deref(), Some("a"));
    }

    #[test]
    fn full_poll_is_not_open_and_close_settles_finals() {
        let mut p = poll();
        p.votes.push(vote("Grosi", &["c"], &[("2027-01-17", Answer::Yes)]));
        assert!(p.is_open(Utc::now()));
        p.votes.push(vote("Hans", &["c"], &[]));
        assert!(!p.is_open(Utc::now()));
        p.close(Utc::now());
        assert_eq!(p.final_slot.as_deref(), Some("2027-01-17"));
        assert_eq!(p.final_choice.as_deref(), Some("c"));
    }

    #[test]
    fn hidden_results_stay_hidden_until_you_vote() {
        let mut p = poll();
        p.hide_results = true;
        p.votes.push(vote("Grosi", &["a"], &[]));
        let v = p.public_view(None, Utc::now());
        assert_eq!(v["votes"].as_array().unwrap().len(), 0);
        assert_eq!(v["missing"], serde_json::json!(["Hans"]));
        assert!(v["results"].is_null());
        let me = p.votes[0].clone();
        assert_eq!(p.public_view(Some(&me), Utc::now())["votes"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn range_expands_weekends_of_2027() {
        let d = expand_range(
            "2027-01-01".parse().unwrap(),
            "2027-12-31".parse().unwrap(),
            &[Weekday::Sat, Weekday::Sun],
            Some("14:00".into()),
            None,
        )
        .unwrap();
        assert_eq!(d.len(), 104);
        assert!(expand_range("2027-01-01".parse().unwrap(), "2029-01-01".parse().unwrap(), &[], None, None).is_err());
    }

    #[test]
    fn codes_and_checks() {
        let c = new_code();
        assert!(valid_code(&c));
        assert!(!valid_code("ABCDEFG0"));
        assert!(valid_email("a.b+c@x-y.ch"));
        assert!(!valid_email("a@b"));
        assert!(!valid_email("a b@c.ch"));
        assert!(valid_url("https://x.ch/a?b=1"));
        assert!(!valid_url("javascript:alert(1)"));
    }
}
