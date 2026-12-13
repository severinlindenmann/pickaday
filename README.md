# Pickaday

Find a date with family and friends. An agent makes the poll, everyone votes on their phone with just their name,
and at the end the invite lands in their calendar.

![Pickaday on a phone: pick your name, rank the options, answer each date, see the settled event](docs/phone.png)

| Desktop: everyone's answers in one table | Desktop: a whole year of dates at once |
|---|---|
| ![Table of all answers with your own row to click through](docs/desktop-table.png) | ![Twelve months of a 2027 poll side by side](docs/desktop-calendar.png) |

- **Phone first, for old and young**: large text, numbered steps, big ✓ Yes / ? If need be / ✕ No buttons per date; each
  date takes the colour of its answer. On a desktop it is compact: options in a grid, a table of everyone's answers
  with your row to fill in, and every month of a calendar at once.
- **List or calendar**: voters switch between them; the poll sets which one they see first.
- **Clear for big groups**: "Ruth, Hans and 3 others can" under each date, a count on each calendar day, a name field
  with suggestions instead of 100 buttons, long tables and comments fold. The leading option is marked while people
  vote, the winner at the end.
- **Two kinds of questions in one poll**: options to rank (an escape room, a restaurant; each with a picture, a
  "what" link and a "where" link; ranked by Borda count) and dates (a list, or a month calendar for long ranges
  such as "some afternoon in 2027").
- **No accounts**: vote with a name, optionally an e-mail. After voting you get a personal link to change your vote.
- **Ends by itself**: at the deadline or when the expected number of people voted. The best date wins
  (yes counts 1, if need be ½, ties go to the earlier date), or the agent picks one.
- **Calendar invite**: everyone with an e-mail gets an `.ics` invite they can accept, with a short summary in the mail:
  what, when, where, a map link and a note. The agent can set the exact time, the place and the note when it closes
  the poll (`hold_invites` keeps an automatic end from sending before that). The page offers "Add to calendar" too.
- **Your assistant can fill it in**: the page offers a prompt for the voter's own AI assistant, which checks their
  calendar and returns a pre-filled link; the person checks it and votes.
- **German and English**, link previews for WhatsApp and co., optional webhook on every vote and at the end.
- **Polls are made only over MCP** with a secret key. There is no page to create or edit polls.

Rust (axum), one binary, polls as JSON files. MIT licensed.

## Run

```sh
cargo run   # http://127.0.0.1:8000
```

| Variable | What |
|---|---|
| `HOST`, `PORT` | Where it listens (default 127.0.0.1:8000) |
| `DATA_DIR` | Where polls are stored (default `.data`) |
| `PICKADAY_PUBLIC_URL` | The public address, e.g. `https://example.com/a/pickaday` (links, previews, mails) |
| `PICKADAY_MCP_KEY` | Secret for the MCP endpoint (at least 16 characters). Without it every MCP call is refused |
| `PICKADAY_SMTP_URL` | `smtps://user:pass@host:465`; without it mails are only written to the log |
| `PICKADAY_MAIL_FROM` | Sender address of invites |

`Dockerfile` builds a small image; `/health` answers `ok`; `server --check` is a self-test.

## MCP

`POST /mcp` with `Authorization: Bearer <PICKADAY_MCP_KEY>` (Streamable HTTP, JSON answers). Tools:

| Tool | What |
|---|---|
| `create_poll` | Title, description, `lang` (de/en), `timezone`, `deadline`, `max_voters`, `location`, `organizer`, `expected` people, `hide_results`, `hold_invites` (wait for close_poll before invites go out), `view` (`auto`, `list` or `calendar`: what voters see first), `webhook_url`, and `dates`, a `range` and/or `choices` |
| `get_poll` | Everything incl. votes and results (best first) |
| `list_polls` | All polls |
| `update_poll` | Change fields, `add_dates`/`remove_dates`, `add_choices`/`remove_choices`, `reopen` |
| `close_poll` | End now, optionally name `final_date`/`final_choice`, the exact `start`/`end`, the `location` (a Google Maps link is made from it, or give `location_url`) and a `note`; sends the invites with all of it |
| `delete_poll` | Gone for good |

Add it to your agent as an HTTP MCP server with that header (in Claude Code: `claude mcp add --transport http pickaday <url>/mcp --header ...`).

## Privacy

No tracking, no cookies, no ads. Names and answers are visible to people with the link. A poll is deleted 60 days
after its last date (`keep_days`).

## Test

```sh
cargo test
```

## License

MIT, see `LICENSE`.
