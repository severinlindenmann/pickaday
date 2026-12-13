//! Outgoing mail (personal link, final invite with an .ics) and the calendar file itself.
//! PICKADAY_SMTP_URL set: sent over SMTP (smtps://user:pass@host:465). Not set: written to the log only.

use crate::model::{Choice, Poll, Slot};
use chrono::{Duration, NaiveDateTime, TimeZone, Utc};
use lettre::message::{Attachment, Mailbox, MultiPart, SinglePart, header::ContentType};
use lettre::{Message, SmtpTransport, Transport};

pub enum Mailer {
    Log,
    Smtp { transport: SmtpTransport, from: Mailbox },
}

impl Mailer {
    pub fn from_env() -> Result<Mailer, String> {
        let Ok(url) = std::env::var("PICKADAY_SMTP_URL") else { return Ok(Mailer::Log) };
        if url.trim().is_empty() {
            return Ok(Mailer::Log);
        }
        let transport = SmtpTransport::from_url(&url)
            .map_err(|e| format!("PICKADAY_SMTP_URL: {e}"))?
            .timeout(Some(std::time::Duration::from_secs(20)))
            .build();
        let from = std::env::var("PICKADAY_MAIL_FROM").map_err(|_| "PICKADAY_MAIL_FROM is required with PICKADAY_SMTP_URL")?;
        let from: Mailbox = format!("Pickaday <{from}>").parse().map_err(|e| format!("PICKADAY_MAIL_FROM: {e}"))?;
        Ok(Mailer::Smtp { transport, from })
    }

    pub fn from_address(&self) -> String {
        match self {
            Mailer::Log => std::env::var("PICKADAY_MAIL_FROM").unwrap_or_else(|_| "pickaday@localhost".into()),
            Mailer::Smtp { from, .. } => from.email.to_string(),
        }
    }

    pub fn send(&self, to: &str, subject: &str, text: &str, ics: Option<&str>) -> Result<(), String> {
        match self {
            Mailer::Log => {
                eprintln!("mail (log only, not sent) to {to}: {subject}{}", if ics.is_some() { " [+ invite.ics]" } else { "" });
                Ok(())
            }
            Mailer::Smtp { transport, from } => {
                let to: Mailbox = to.parse().map_err(|e| format!("bad address: {e}"))?;
                let builder = Message::builder().from(from.clone()).to(to).subject(subject);
                let msg = match ics {
                    None => builder.singlepart(SinglePart::plain(text.to_string())),
                    Some(ics) => builder.multipart(
                        MultiPart::mixed()
                            .singlepart(SinglePart::plain(text.to_string()))
                            .singlepart(
                                SinglePart::builder()
                                    .header(ContentType::parse("text/calendar; charset=utf-8; method=REQUEST").unwrap())
                                    .body(ics.to_string()),
                            )
                            .singlepart(Attachment::new("invite.ics".into()).body(ics.to_string(), ContentType::parse("application/ics").unwrap())),
                    ),
                }
                .map_err(|e| e.to_string())?;
                transport.send(&msg).map(|_| ()).map_err(|e| e.to_string())
            }
        }
    }
}

fn esc(s: &str) -> String {
    s.replace('\\', "\\\\").replace(';', "\\;").replace(',', "\\,").replace('\r', "").replace('\n', "\\n")
}

/// Fold lines longer than 75 octets (RFC 5545), never inside a UTF-8 character.
fn fold(line: &str) -> String {
    let mut out = String::new();
    let mut len = 0;
    for ch in line.chars() {
        if len + ch.len_utf8() > 75 {
            out.push_str("\r\n ");
            len = 1;
        }
        out.push(ch);
        len += ch.len_utf8();
    }
    out
}

fn utc(poll: &Poll, date: chrono::NaiveDate, hhmm: &str) -> String {
    let t = crate::model::parse_hhmm(hhmm).unwrap_or_default();
    let local = NaiveDateTime::new(date, t);
    let tz: chrono_tz::Tz = poll.timezone.parse().unwrap_or(chrono_tz::Europe::Zurich);
    let at = tz.from_local_datetime(&local).earliest().map(|d| d.with_timezone(&Utc)).unwrap_or_else(|| Utc.from_utc_datetime(&local));
    at.format("%Y%m%dT%H%M%SZ").to_string()
}

/// One VEVENT for the final date. `attendee` makes it an invite people can accept.
pub fn ics(poll: &Poll, slot: &Slot, choice: Option<&Choice>, link: &str, organizer: &str, attendee: Option<(&str, &str)>) -> String {
    let summary = match choice {
        Some(c) => format!("{} · {}", poll.title, c.title),
        None => poll.title.clone(),
    };
    let mut desc = poll.description.clone();
    if let Some(c) = choice {
        for u in [&c.what_url, &c.where_url].into_iter().flatten() {
            desc.push_str(&format!("\n{u}"));
        }
    }
    desc.push_str(&format!("\n\n{link}"));
    let (start, end) = match &slot.start {
        Some(s) => {
            let dtstart = format!("DTSTART:{}", utc(poll, slot.date, s));
            let end = match &slot.end {
                Some(e) => utc(poll, slot.date, e),
                None => {
                    let t = crate::model::parse_hhmm(s).unwrap_or_default();
                    let e = NaiveDateTime::new(slot.date, t) + Duration::hours(2);
                    utc(poll, e.date(), &e.format("%H:%M").to_string())
                }
            };
            (dtstart, format!("DTEND:{end}"))
        }
        None => (
            format!("DTSTART;VALUE=DATE:{}", slot.date.format("%Y%m%d")),
            format!("DTEND;VALUE=DATE:{}", slot.date.succ_opt().unwrap_or(slot.date).format("%Y%m%d")),
        ),
    };
    let mut lines = vec![
        "BEGIN:VCALENDAR".to_string(),
        "VERSION:2.0".into(),
        "PRODID:-//Pickaday//EN".into(),
        "CALSCALE:GREGORIAN".into(),
        format!("METHOD:{}", if attendee.is_some() { "REQUEST" } else { "PUBLISH" }),
        "BEGIN:VEVENT".into(),
        format!("UID:{}-{}@pickaday", poll.code, slot.id.replace(':', "")),
        format!("DTSTAMP:{}", Utc::now().format("%Y%m%dT%H%M%SZ")),
        start,
        end,
        format!("SUMMARY:{}", esc(&summary)),
        format!("DESCRIPTION:{}", esc(desc.trim())),
        format!("URL:{link}"),
        "SEQUENCE:0".into(),
        "STATUS:CONFIRMED".into(),
        format!("ORGANIZER;CN=Pickaday:mailto:{organizer}"),
    ];
    if let Some(loc) = &poll.location {
        lines.push(format!("LOCATION:{}", esc(loc)));
    }
    if let Some((name, email)) = attendee {
        lines.push(format!("ATTENDEE;CN=\"{}\";ROLE=REQ-PARTICIPANT;PARTSTAT=NEEDS-ACTION;RSVP=TRUE:mailto:{email}", name.replace('"', "'")));
    }
    lines.extend(["END:VEVENT".to_string(), "END:VCALENDAR".into()]);
    lines.iter().map(|l| fold(l)).collect::<Vec<_>>().join("\r\n") + "\r\n"
}

pub fn de(poll: &Poll) -> bool {
    poll.lang == "de"
}

pub fn when_text(poll: &Poll, slot: &Slot) -> String {
    let de = de(poll);
    let days_de = ["Mo", "Di", "Mi", "Do", "Fr", "Sa", "So"];
    let days_en = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
    use chrono::Datelike;
    let wd = slot.date.weekday().num_days_from_monday() as usize;
    let date = if de {
        format!("{}, {}.{}.{}", days_de[wd], slot.date.day(), slot.date.month(), slot.date.year())
    } else {
        format!("{}, {}", days_en[wd], slot.date.format("%-d %b %Y"))
    };
    match (&slot.start, &slot.end) {
        (Some(s), Some(e)) => format!("{date}, {s}–{e}"),
        (Some(s), None) => format!("{date}, {s}"),
        _ => date,
    }
}

pub fn personal_link_mail(poll: &Poll, name: &str, link: &str) -> (String, String) {
    if de(poll) {
        (
            format!("Deine Stimme: {}", poll.title),
            format!("Hallo {name}\n\nDanke fürs Abstimmen bei «{}». Mit diesem Link kannst du deine Stimme später ändern:\n{link}\n\nAm Schluss bekommst du die Einladung für den Kalender.\n\nPickaday", poll.title),
        )
    } else {
        (
            format!("Your vote: {}", poll.title),
            format!("Hi {name}\n\nThanks for voting on “{}”. Use this link to change your vote later:\n{link}\n\nWhen it is decided you get the calendar invite.\n\nPickaday", poll.title),
        )
    }
}

pub fn invite_mail(poll: &Poll, name: &str, slot: &Slot, choice: Option<&Choice>, link: &str) -> (String, String) {
    let when = when_text(poll, slot);
    let what = choice.map(|c| format!("\n{}", c.title)).unwrap_or_default();
    let place = poll.location.as_ref().map(|l| format!("\n{l}")).unwrap_or_default();
    if de(poll) {
        (
            format!("Es steht fest: {} am {when}", poll.title),
            format!("Hallo {name}\n\n«{}» findet statt:\n{when}{what}{place}\n\nDie Einladung hängt an: einmal antippen, dann ist sie in deinem Kalender.\n{link}\n\nPickaday", poll.title),
        )
    } else {
        (
            format!("It's settled: {} on {when}", poll.title),
            format!("Hi {name}\n\n“{}” is on:\n{when}{what}{place}\n\nThe invite is attached: tap it once to add it to your calendar.\n{link}\n\nPickaday", poll.title),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ics_timed_in_utc_and_folded() {
        let mut p: Poll = serde_json::from_value(serde_json::json!({
            "code": "ABCDEFGH", "title": "Escape Room, mit der Familie; lang lang lang lang lang lang lang lang",
            "lang": "de", "timezone": "Europe/Zurich", "created": "2026-12-13T00:00:00Z", "location": "Zürich"
        }))
        .unwrap();
        p.description = "Zeile 1\nZeile 2".into();
        let slot = Slot { id: "2027-01-24T10:00".into(), date: "2027-01-24".parse().unwrap(), start: Some("10:00".into()), end: None };
        let s = ics(&p, &slot, None, "https://x/ABCDEFGH", "agent@severin.io", Some(("Grosi", "g@x.ch")));
        assert!(s.contains("DTSTART:20270124T090000Z"));
        assert!(s.contains("DTEND:20270124T110000Z"));
        assert!(s.contains("METHOD:REQUEST"));
        assert!(s.contains("Escape Room\\, mit der Familie\\; lang"));
        assert!(s.contains("Zeile 1\\nZeile 2"));
        assert!(s.lines().all(|l| l.len() <= 76));
    }

    #[test]
    fn ics_all_day() {
        let p: Poll = serde_json::from_value(serde_json::json!({
            "code": "ABCDEFGH", "title": "Tee", "lang": "en", "timezone": "Europe/Zurich", "created": "2026-12-13T00:00:00Z"
        }))
        .unwrap();
        let slot = Slot { id: "2027-12-31".into(), date: "2027-12-31".parse().unwrap(), start: None, end: None };
        let s = ics(&p, &slot, None, "https://x", "a@b.ch", None);
        assert!(s.contains("DTSTART;VALUE=DATE:20271231"));
        assert!(s.contains("DTEND;VALUE=DATE:20280101"));
        assert!(s.contains("METHOD:PUBLISH"));
        assert_eq!(when_text(&p, &slot), "Fri, 31 Dec 2027");
    }
}
