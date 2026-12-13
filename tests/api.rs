//! End to end through the real router: MCP to make polls, the page, votes, closing, the invite and the webhook.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use std::sync::Arc;
use tower::ServiceExt;

/// A fresh MCP key per test run.
static KEY: std::sync::LazyLock<String> = std::sync::LazyLock::new(server::model::new_token);

fn app() -> (Arc<server::App>, tempdir::Dir) {
    let dir = tempdir::Dir::new();
    let app = server::app_at(dir.path()).unwrap();
    // app_at reads the key from the environment; tests set it directly.
    let app = Arc::new(server::App {
        store: tokio::sync::Mutex::new(server::store::Store::open(dir.path()).unwrap()),
        mailer: app.mailer.clone(),
        base_url: "https://example.test/a/pickaday".into(),
        mcp_key: Some(KEY.clone()),
        http: reqwest::Client::new(),
        resent: Default::default(),
    });
    (app, dir)
}

mod tempdir {
    pub struct Dir(std::path::PathBuf);
    impl Dir {
        pub fn new() -> Self {
            let p = std::env::temp_dir().join(format!("pickaday-test-{}", server::model::new_token()));
            std::fs::create_dir_all(&p).unwrap();
            Dir(p)
        }
        pub fn path(&self) -> &str {
            self.0.to_str().unwrap()
        }
    }
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
}

async fn send(app: &Arc<server::App>, req: Request<Body>) -> (StatusCode, String) {
    let res = server::web::router(app.clone()).oneshot(req).await.unwrap();
    let status = res.status();
    let body = res.into_body().collect().await.unwrap().to_bytes();
    (status, String::from_utf8_lossy(&body).to_string())
}

async fn tool(app: &Arc<server::App>, name: &str, args: Value) -> Result<Value, String> {
    let body = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": name, "arguments": args}});
    let req = Request::post("/mcp")
        .header("authorization", format!("Bearer {}", *KEY))
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let (status, text) = send(app, req).await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let v: Value = serde_json::from_str(&text).unwrap();
    let r = &v["result"];
    if r["isError"] == json!(true) {
        return Err(r["content"][0]["text"].as_str().unwrap().to_string());
    }
    Ok(r["structuredContent"].clone())
}

async fn vote(app: &Arc<server::App>, code: &str, body: Value) -> (StatusCode, Value) {
    let req = Request::post(format!("/{code}/vote")).header("content-type", "application/json").body(Body::from(body.to_string())).unwrap();
    let (s, t) = send(app, req).await;
    (s, serde_json::from_str(&t).unwrap_or(Value::Null))
}

fn escape_room() -> Value {
    json!({
        "title": "Escape Room mit der Familie",
        "description": "Zuerst der Raum, dann der Samstag.",
        "deadline": "2099-01-10",
        "max_voters": 3,
        "organizer": {"name": "Severin", "email": "sev@example.com"},
        "expected": [{"name": "Grosi"}, {"name": "Hans", "email": "hans@example.com"}, {"name": "Viki"}],
        "choices": [
            {"title": "Das Labor", "image_url": "https://example.com/labor.jpg", "what_url": "https://example.com/labor", "where_url": "https://maps.example.com/labor"},
            {"title": "Tresor 1929"},
            {"title": "Das Piratenschiff"}
        ],
        "dates": [
            {"date": "2099-01-24", "start": "10:00", "end": "13:00"},
            {"date": "2099-01-17", "start": "14:00", "end": "17:00"}
        ]
    })
}

#[tokio::test]
async fn mcp_needs_the_key() {
    let (app, _d) = app();
    let req = Request::post("/mcp").body(Body::from(r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#)).unwrap();
    assert_eq!(send(&app, req).await.0, StatusCode::UNAUTHORIZED);
    let req = Request::post("/mcp").header("authorization", format!("Bearer {}", server::model::new_token())).body(Body::from("{}")).unwrap();
    assert_eq!(send(&app, req).await.0, StatusCode::UNAUTHORIZED);
    // and the handshake works with it
    let req = Request::post("/mcp")
        .header("authorization", format!("Bearer {}", *KEY))
        .body(Body::from(r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18"}}"#))
        .unwrap();
    let (s, t) = send(&app, req).await;
    assert_eq!(s, StatusCode::OK);
    assert!(t.contains("\"pickaday\""));
    let req = Request::post("/mcp")
        .header("authorization", format!("Bearer {}", *KEY))
        .body(Body::from(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#))
        .unwrap();
    assert_eq!(send(&app, req).await.0, StatusCode::ACCEPTED);
}

#[tokio::test]
async fn the_whole_escape_room_flow() {
    let (app, _d) = app();
    let p = tool(&app, "create_poll", escape_room()).await.unwrap();
    let code = p["code"].as_str().unwrap().to_string();
    assert_eq!(p["url"], format!("https://example.test/a/pickaday/{code}"));

    // the page: link preview tags, the data, lower-case code works too
    let (s, html) = send(&app, Request::get(format!("/{}", code.to_lowercase())).body(Body::empty()).unwrap()).await;
    assert_eq!(s, StatusCode::OK);
    assert!(html.contains(r#"<meta property="og:title" content="Escape Room mit der Familie">"#));
    assert!(html.contains(r#"content="https://example.com/labor.jpg""#));
    assert!(html.contains("Das Piratenschiff"));

    let got = tool(&app, "get_poll", json!({"code": code})).await.unwrap();
    let dates: Vec<String> = got["dates"].as_array().unwrap().iter().map(|d| d["id"].as_str().unwrap().to_string()).collect();
    assert_eq!(dates, vec!["2099-01-17T14:00", "2099-01-24T10:00"]);

    // Grosi votes by name only
    let (s, r) = vote(&app, &code, json!({"name": "Grosi", "ranking": ["c3", "c1"], "answers": {"2099-01-17T14:00": "yes", "2099-01-24T10:00": "maybe"}})).await;
    assert_eq!(s, StatusCode::OK, "{r}");
    let mine = r["token"].as_str().unwrap().to_string();
    assert!(r["link"].as_str().unwrap().ends_with(&format!("{code}?me={mine}")));
    // the same name again without the token is refused
    let (s, r) = vote(&app, &code, json!({"name": " grosi ", "answers": {"2099-01-17T14:00": "no"}})).await;
    assert_eq!((s, r["error"].as_str()), (StatusCode::CONFLICT, Some("name_taken")));
    // with the token Grosi changes her vote
    let mut again = json!({"name": "Grosi", "ranking": ["c3"], "answers": {"2099-01-24T10:00": "yes"}});
    again["token"] = json!(mine);
    let (s, _) = vote(&app, &code, again).await;
    assert_eq!(s, StatusCode::OK);
    // unknown ids and empty votes are refused
    assert_eq!(vote(&app, &code, json!({"name": "X", "answers": {"2000-01-01": "yes"}})).await.0, StatusCode::BAD_REQUEST);
    assert_eq!(vote(&app, &code, json!({"name": "X"})).await.0, StatusCode::BAD_REQUEST);
    assert_eq!(vote(&app, &code, json!({"name": "X", "email": "nope", "ranking": ["c1"]})).await.0, StatusCode::BAD_REQUEST);

    vote(&app, &code, json!({"name": "Hans", "email": "hans@example.com", "ranking": ["c1", "c3"], "answers": {"2099-01-24T10:00": "yes", "2099-01-17T14:00": "yes"}})).await;
    let got = tool(&app, "get_poll", json!({"code": code})).await.unwrap();
    assert_eq!(got["results"]["missing"], json!(["Viki"]));
    assert_eq!(got["open"], json!(true));

    // the third vote fills the poll: it closes, the best date and room win, invites go out (log mode here)
    let (s, r) = vote(&app, &code, json!({"name": "Viki", "ranking": ["c3"], "answers": {"2099-01-24T10:00": "yes"}})).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(r["poll"]["open"], json!(false));
    let got = tool(&app, "get_poll", json!({"code": code})).await.unwrap();
    assert_eq!(got["final_date"], json!("2099-01-24T10:00"));
    assert_eq!(got["final_choice"], json!("c3"));
    assert_eq!(got["invites_sent"], json!(true));
    // a fourth person cannot vote any more
    assert_eq!(vote(&app, &code, json!({"name": "Late", "ranking": ["c1"]})).await.0, StatusCode::CONFLICT);

    // the calendar file
    let (s, ics) = send(&app, Request::get(format!("/{code}/invite.ics")).body(Body::empty()).unwrap()).await;
    assert_eq!(s, StatusCode::OK);
    assert!(ics.contains("DTSTART:20990124T090000Z"), "{ics}");
    assert!(ics.contains("SUMMARY:Escape Room mit der Familie · Das Piratenschiff"));
}

#[tokio::test]
async fn range_for_tea_in_2027_and_close_by_hand() {
    let (app, _d) = app();
    let p = tool(&app, "create_poll", json!({"title": "Zvieri-Tee", "lang": "de", "range": {"from": "2027-01-01", "to": "2027-12-31", "weekdays": ["sat", "sun"], "start": "14:00", "end": "17:00"}}))
        .await
        .unwrap();
    let code = p["code"].as_str().unwrap();
    let got = tool(&app, "get_poll", json!({"code": code})).await.unwrap();
    assert_eq!(got["dates"].as_array().unwrap().len(), 104);
    vote(&app, code, json!({"name": "Viktoria", "answers": {"2027-03-06T14:00": "yes", "2027-01-09T14:00": "maybe"}})).await;
    // nothing chosen by hand: the best date wins
    let r = tool(&app, "close_poll", json!({"code": code})).await.unwrap();
    assert_eq!(r["final_date"], json!("2027-03-06T14:00"));
    // a named date wins over the results; unknown ones are refused
    assert!(tool(&app, "close_poll", json!({"code": code, "final_date": "2030-01-01"})).await.is_err());
    let r = tool(&app, "close_poll", json!({"code": code, "final_date": "2027-01-09T14:00"})).await.unwrap();
    assert_eq!(r["final_date"], json!("2027-01-09T14:00"));
    // reopen, add and remove dates
    let r = tool(&app, "update_poll", json!({"code": code, "reopen": true, "remove_dates": ["2027-01-09T14:00"], "add_dates": [{"date": "2027-01-06", "start": "14:00"}]})).await.unwrap();
    assert_eq!(r["open"], json!(true));
    assert_eq!(r["dates"][0]["id"], json!("2027-01-02T14:00"));
    assert_eq!(r["votes"][0]["answers"], json!({"2027-03-06T14:00": "yes"}));
    assert!(tool(&app, "list_polls", json!({})).await.unwrap()["polls"].as_array().unwrap().len() == 1);
    tool(&app, "delete_poll", json!({"code": code})).await.unwrap();
    let (s, _) = send(&app, Request::get(format!("/{code}")).body(Body::empty()).unwrap()).await;
    assert_eq!(s, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn bad_input_is_refused_with_a_reason() {
    let (app, _d) = app();
    let e = tool(&app, "create_poll", json!({"title": "x"})).await.unwrap_err();
    assert!(e.contains("give dates"), "{e}");
    let e = tool(&app, "create_poll", json!({"title": "x", "dates": [{"date": "2027-01-01", "start": "25:00"}]})).await.unwrap_err();
    assert!(e.contains("HH:MM"), "{e}");
    let e = tool(&app, "create_poll", json!({"title": "x", "choices": [{"title": "a", "image_url": "javascript:alert(1)"}]})).await.unwrap_err();
    assert!(e.contains("not an http"), "{e}");
    let e = tool(&app, "create_poll", json!({"title": "x", "dates": [{"date": "2027-01-01"}], "secret": 1})).await.unwrap_err();
    assert!(e.contains("unknown field"), "{e}");
    let e = tool(&app, "create_poll", json!({"title": "x", "dates": [{"date": "2027-02-30"}]})).await.unwrap_err();
    assert!(e.contains("'2027-02-30' is not a real date"), "{e}");
    let e = tool(&app, "create_poll", json!({"title": "x", "dates": [{"date": "2027-01-01", "start": "18:00", "end": "17:00"}]})).await.unwrap_err();
    assert!(e.contains("not after the start"), "{e}");
    let e = tool(&app, "get_poll", json!({"code": "AAAAAAAA"})).await.unwrap_err();
    assert!(e.contains("no poll"), "{e}");
}

#[tokio::test]
async fn titles_cannot_break_the_page() {
    let (app, _d) = app();
    let evil = r#""><script>alert(1)</script>{{DATA}}"#;
    let p = tool(&app, "create_poll", json!({"title": evil, "description": "</script><b>x</b>", "dates": [{"date": "2027-01-01"}]})).await.unwrap();
    let (_, html) = send(&app, Request::get(format!("/{}", p["code"].as_str().unwrap())).body(Body::empty()).unwrap()).await;
    assert!(!html.contains("<script>alert(1)"));
    assert!(!html.contains("</script><b>"));
    assert!(html.contains("&quot;&gt;&lt;script&gt;alert(1)&lt;/script&gt;{{DATA}}"));
    assert_eq!(html.matches("</script>").count(), 2, "only the page's own two scripts end");
}

#[tokio::test]
async fn hidden_results_and_unknown_pages() {
    let (app, _d) = app();
    let p = tool(&app, "create_poll", json!({"title": "Geheim", "hide_results": true, "dates": [{"date": "2027-01-01"}]})).await.unwrap();
    let code = p["code"].as_str().unwrap();
    vote(&app, code, json!({"name": "Hans", "answers": {"2027-01-01": "yes"}})).await;
    let (_, html) = send(&app, Request::get(format!("/{code}")).body(Body::empty()).unwrap()).await;
    assert!(!html.contains("\"Hans\""));
    let (s, _) = send(&app, Request::get("/NOPE2345").body(Body::empty()).unwrap()).await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    let (s, body) = send(&app, Request::get("/health").body(Body::empty()).unwrap()).await;
    assert_eq!((s, body.as_str()), (StatusCode::OK, "ok"));
    let (s, home) = send(&app, Request::get("/").body(Body::empty()).unwrap()).await;
    assert_eq!(s, StatusCode::OK);
    assert!(!home.contains("/mcp"), "the home page does not advertise making polls");
}

#[tokio::test]
async fn webhook_gets_votes_and_the_end() {
    use axum::routing::post;
    let seen = Arc::new(tokio::sync::Mutex::new(Vec::<Value>::new()));
    let s2 = seen.clone();
    let hook = axum::Router::new().route(
        "/hook",
        post(move |axum::Json(v): axum::Json<Value>| {
            let s = s2.clone();
            async move {
                s.lock().await.push(v);
                "ok"
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, hook).await.unwrap() });

    let (app, _d) = app();
    let p = tool(&app, "create_poll", json!({"title": "Hook", "max_voters": 1, "webhook_url": format!("http://{addr}/hook"), "dates": [{"date": "2027-02-01"}]})).await.unwrap();
    vote(&app, p["code"].as_str().unwrap(), json!({"name": "A", "answers": {"2027-02-01": "yes"}})).await;
    for _ in 0..50 {
        if seen.lock().await.len() >= 2 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    let seen = seen.lock().await;
    let events: Vec<&str> = seen.iter().map(|v| v["event"].as_str().unwrap()).collect();
    assert!(events.contains(&"vote") && events.contains(&"closed"), "{events:?}");
    let closed = seen.iter().find(|v| v["event"] == "closed").unwrap();
    assert_eq!(closed["final_date"], json!("Mo, 1.2.2027"));
    assert_eq!(closed["voters"], json!(["A"]));
}

#[tokio::test]
async fn old_polls_are_deleted_and_deadlines_end_polls() {
    let (app, _d) = app();
    let p = tool(&app, "create_poll", json!({"title": "Alt", "keep_days": 1, "deadline": "2020-01-01T00:00:00Z", "dates": [{"date": "2020-01-05"}]})).await.unwrap();
    let code = p["code"].as_str().unwrap().to_string();
    // the deadline is over: the clock closes it
    app.tick(chrono::Utc::now()).await;
    assert!(app.store.lock().await.polls[&code].closed.is_some());
    // two days after it closed it is gone
    app.tick(chrono::Utc::now() + chrono::Duration::days(2)).await;
    assert!(!app.store.lock().await.polls.contains_key(&code));
}

#[tokio::test]
async fn the_poll_sets_which_view_voters_see_first() {
    let (app, _d) = app();
    let p = tool(&app, "create_poll", json!({"title": "Tee", "view": "calendar", "dates": [{"date": "2027-01-01"}, {"date": "2027-01-02"}]})).await.unwrap();
    let code = p["code"].as_str().unwrap();
    let (_, html) = send(&app, Request::get(format!("/{code}")).body(Body::empty()).unwrap()).await;
    assert!(html.contains("\"view\":\"calendar\""));
    let p = tool(&app, "update_poll", json!({"code": code, "view": "auto"})).await.unwrap();
    assert_eq!(p["view"], "auto");
    let (_, html) = send(&app, Request::get(format!("/{code}")).body(Body::empty()).unwrap()).await;
    assert!(html.contains("\"view\":null"));
    let e = tool(&app, "update_poll", json!({"code": code, "view": "grid"})).await.unwrap_err();
    assert!(e.contains("auto, list or calendar"), "{e}");
}

#[tokio::test]
async fn invites_can_wait_for_the_final_details() {
    let (app, _d) = app();
    let p = tool(&app, "create_poll", json!({"title": "Zvieri", "hold_invites": true, "deadline": "2020-01-01T00:00:00Z",
        "dates": [{"date": "2027-05-15", "start": "15:00", "end": "17:00"}]})).await.unwrap();
    let code = p["code"].as_str().unwrap().to_string();
    app.tick(chrono::Utc::now()).await;
    {
        let st = app.store.lock().await;
        assert!(st.polls[&code].closed.is_some() && !st.polls[&code].invites_sent, "closed, invites held");
    }
    let r = tool(&app, "close_poll", json!({"code": code, "final_date": "2027-05-15T15:00", "start": "15:30", "end": "17:30", "location": "Bahnhofstrasse 1, Zürich", "note": "Bring Kuchen"})).await.unwrap();
    assert_eq!(r["invites_sent"], true);
    assert_eq!(r["event"]["slot"]["start"], "15:30");
    assert_eq!(r["event"]["place"], "Bahnhofstrasse 1, Zürich");
    assert!(r["event"]["map_url"].as_str().unwrap().starts_with("https://www.google.com/maps/search/"));
    let (_, ics) = send(&app, Request::get(format!("/{code}/invite.ics")).body(Body::empty()).unwrap()).await;
    assert!(ics.contains("DTSTART:20270515T133000Z") && ics.contains("Info: Bring Kuchen"), "{ics}");
    let e = tool(&app, "close_poll", json!({"code": code, "start": "25:00"})).await.unwrap_err();
    assert!(e.contains("start"), "{e}");
    // the last vote that fills a poll does not send held invites either
    let p = tool(&app, "create_poll", json!({"title": "Voll", "hold_invites": true, "max_voters": 1, "dates": [{"date": "2027-05-15"}]})).await.unwrap();
    let code = p["code"].as_str().unwrap().to_string();
    vote(&app, &code, json!({"name": "Hans", "email": "hans@example.com", "answers": {"2027-05-15": "yes"}})).await;
    let st = app.store.lock().await;
    assert!(st.polls[&code].closed.is_some() && !st.polls[&code].invites_sent, "full, invites held");
}

async fn voter(app: &Arc<server::App>, method: &str, params: Value) -> Value {
    let body = json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params});
    let req = Request::post("/agent/mcp").header("content-type", "application/json").body(Body::from(body.to_string())).unwrap();
    let (status, text) = send(app, req).await;
    assert_eq!(status, StatusCode::OK, "{text}");
    serde_json::from_str(&text).unwrap()
}

#[tokio::test]
async fn an_assistant_reads_and_answers_from_the_link_alone() {
    let (app, _d) = app();
    let p = tool(&app, "create_poll", json!({"title": "Znacht", "location": "Bei uns", "dates": [{"date": "2027-02-05", "start": "19:00"}, {"date": "2027-02-06", "start": "19:00"}],
        "choices": [{"title": "Fondue"}, {"title": "Raclette"}]})).await.unwrap();
    let code = p["code"].as_str().unwrap().to_string();
    let link = format!("https://example.test/a/pickaday/{code}?me=xyz");
    // the page carries the poll as text and points to the JSON
    let (_, html) = send(&app, Request::get(format!("/{code}")).body(Body::empty()).unwrap()).await;
    assert!(html.contains("For AI assistants") && html.contains("2027-02-05T19:00: Fri 5 Feb 2027, 19:00") && html.contains("c2: Raclette"), "agent text");
    assert!(html.contains(&format!("{code}/poll.json")));
    let (s, j) = send(&app, Request::get(format!("/{code}/poll.json")).body(Body::empty()).unwrap()).await;
    let j: Value = serde_json::from_str(&j).unwrap();
    assert_eq!((s, j["dates"][1]["id"].as_str(), j["place"].as_str()), (StatusCode::OK, Some("2027-02-06T19:00"), Some("Bei uns")));
    // the voter MCP needs no key, takes the whole link, and offers the voting form as an MCP App
    let init = voter(&app, "initialize", json!({"protocolVersion": "2025-06-18", "capabilities": {}})).await;
    assert!(init["result"]["capabilities"]["resources"].is_object());
    let tools = voter(&app, "tools/list", json!({})).await;
    assert_eq!(tools["result"]["tools"][0]["_meta"]["ui"]["resourceUri"], "ui://pickaday/poll.html");
    let res = voter(&app, "resources/read", json!({"uri": "ui://pickaday/poll.html"})).await;
    assert_eq!(res["result"]["contents"][0]["mimeType"], "text/html;profile=mcp-app");
    assert!(res["result"]["contents"][0]["text"].as_str().unwrap().contains("ui/initialize"));
    let r = voter(&app, "tools/call", json!({"name": "read_poll", "arguments": {"poll": link, "name": "Grosi", "answers": {"2027-02-06T19:00": "yes"}}})).await;
    assert_eq!(r["result"]["structuredContent"]["poll"]["code"], code.as_str());
    assert_eq!(r["result"]["structuredContent"]["prefill"]["name"], "Grosi");
    // it votes for the person and gets their personal link
    let r = voter(&app, "tools/call", json!({"name": "vote", "arguments": {"poll": link, "name": "Grosi", "email": "grosi@example.com", "answers": {"2027-02-06T19:00": "yes"}, "ranking": ["c2"]}})).await;
    let sc = &r["result"]["structuredContent"];
    assert_eq!(sc["saved"], true, "{r}");
    assert!(sc["personal_link"].as_str().unwrap().contains("?me="));
    assert_eq!(sc["poll"]["voters"], 1);
    let r = voter(&app, "tools/call", json!({"name": "vote", "arguments": {"poll": code, "name": "grosi", "answers": {"2027-02-05T19:00": "yes"}}})).await;
    assert!(r["result"]["content"][0]["text"].as_str().unwrap().contains("already voted"), "{r}");
    let r = voter(&app, "tools/call", json!({"name": "vote", "arguments": {"poll": code, "name": "Hans", "answers": {"1999-01-01": "yes"}}})).await;
    assert!(r["result"]["content"][0]["text"].as_str().unwrap().contains("not in this poll"), "{r}");
    // webhooks only to public https addresses
    for bad in ["http://example.com/hook", "https://127.0.0.1/hook", "https://localhost/hook", "https://10.1.2.3/x", "https://[::1]/x", "https://169.254.169.254/latest"] {
        let r = voter(&app, "tools/call", json!({"name": "watch", "arguments": {"poll": code, "webhook_url": bad}})).await;
        assert_eq!(r["result"]["isError"], true, "{bad} must be refused");
    }
    let r = voter(&app, "tools/call", json!({"name": "read_poll", "arguments": {"poll": "https://example.test/a/pickaday/NOPE"}})).await;
    assert_eq!(r["result"]["isError"], true);
    // the admin tools are not there
    let r = voter(&app, "tools/call", json!({"name": "delete_poll", "arguments": {"code": code}})).await;
    assert_eq!(r["result"]["isError"], true);
    assert!(tool(&app, "get_poll", json!({"code": code})).await.is_ok());
}

#[test]
fn only_public_addresses_count() {
    use std::net::IpAddr;
    for ip in ["127.0.0.1", "10.0.0.1", "192.168.1.1", "172.16.0.1", "169.254.169.254", "100.64.0.1", "0.0.0.0", "::1", "fd00::1", "fe80::1", "::ffff:127.0.0.1"] {
        assert!(!server::public_ip(ip.parse::<IpAddr>().unwrap()), "{ip}");
    }
    for ip in ["1.1.1.1", "185.199.108.153", "2606:4700:4700::1111"] {
        assert!(server::public_ip(ip.parse::<IpAddr>().unwrap()), "{ip}");
    }
    assert_eq!(server::agent::code_of("https://publish.severin.io/a/pickaday/wdvzucha?me=abc#x").as_deref(), Some("WDVZUCHA"));
    assert_eq!(server::agent::code_of("not a link"), None);
}

#[tokio::test]
async fn the_way_back_to_your_vote() {
    let (app, _d) = app();
    let p = tool(&app, "create_poll", json!({"title": "Zurück", "dates": [{"date": "2027-02-05"}, {"date": "2027-02-06"}]})).await.unwrap();
    let code = p["code"].as_str().unwrap().to_string();
    let (_, a) = vote(&app, &code, json!({"name": "Anna", "email": "Anna@Example.com", "answers": {"2027-02-05": "yes"}})).await;
    let (_, b) = vote(&app, &code, json!({"name": "Ben", "answers": {"2027-02-06": "maybe"}})).await;
    // the personal link shows and keeps the answer
    let link = a["link"].as_str().unwrap().to_string();
    let change = link.split("?me=").nth(1).unwrap().to_string();
    let (_, html) = send(&app, Request::get(format!("/{code}?me={change}")).body(Body::empty()).unwrap()).await;
    assert!(html.contains("\"me\":{") && html.contains("\"2027-02-05\":\"yes\""), "page knows the voter");
    // "send me my link": same answer for a known and an unknown address, one mail per 10 minutes
    let ask = |email: &str| Request::post(format!("/{code}/link")).header("content-type", "application/json").body(Body::from(json!({"email": email}).to_string())).unwrap();
    let (s1, r1) = send(&app, ask("anna@example.com")).await;
    let (s2, r2) = send(&app, ask("nobody@example.com")).await;
    assert_eq!((s1, &r1), (s2, &r2), "no hint who voted");
    assert_eq!(app.resent.lock().unwrap().len(), 1, "only Anna's address got a mail");
    send(&app, ask("anna@example.com")).await;
    assert_eq!(app.resent.lock().unwrap().len(), 1);
    let (s, _) = send(&app, ask("not an address")).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    // without e-mail: the organizer's get_poll has every personal link
    let g = tool(&app, "get_poll", json!({"code": code})).await.unwrap();
    let ben = g["votes"].as_array().unwrap().iter().find(|v| v["name"] == "Ben").unwrap();
    assert_eq!(ben["personal_link"], b["link"]);
    // an assistant with the personal link sees the person's own answer and can change it
    let r = voter(&app, "tools/call", json!({"name": "read_poll", "arguments": {"poll": link}})).await;
    let sc = &r["result"]["structuredContent"];
    assert_eq!(sc["poll"]["your_answer"]["answers"]["2027-02-05"], "yes");
    assert_eq!(sc["prefill"]["token"], change.as_str());
    let r = voter(&app, "tools/call", json!({"name": "vote", "arguments": {"poll": code, "name": "Anna", "answers": {"2027-02-06": "yes"}, "token": change}})).await;
    assert_eq!(r["result"]["structuredContent"]["saved"], true, "{r}");
    let g = tool(&app, "get_poll", json!({"code": code})).await.unwrap();
    assert_eq!(g["votes"].as_array().unwrap().len(), 2);
}
