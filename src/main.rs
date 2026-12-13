//! pickaday server: listens on $HOST:$PORT, keeps polls in $DATA_DIR, ends polls on time.

use std::time::Duration;

#[tokio::main]
async fn main() {
    if std::env::args().any(|a| a == "--check") {
        // orch publish runs this inside the built image before it switches over.
        let dir = std::path::PathBuf::from(std::env::var("DATA_DIR").unwrap_or_else(|_| std::env::temp_dir().display().to_string())).join(format!("pickaday-check-{}", std::process::id()));
        let app = server::app_at(dir.to_str().unwrap()).expect("app starts");
        let _ = server::web::router(app);
        let _ = std::fs::remove_dir_all(dir);
        println!("check ok");
        return;
    }
    let app = match server::app_from_env() {
        Ok(a) => a,
        Err(e) => {
            eprintln!("cannot start: {e}");
            std::process::exit(1);
        }
    };
    let ticker = app.clone();
    tokio::spawn(async move {
        loop {
            ticker.tick(chrono::Utc::now()).await;
            tokio::time::sleep(Duration::from_secs(60)).await;
        }
    });
    let host = std::env::var("HOST").unwrap_or_else(|_| "127.0.0.1".into());
    let port = std::env::var("PORT").unwrap_or_else(|_| "8000".into());
    let listener = tokio::net::TcpListener::bind(format!("{host}:{port}")).await.expect("cannot listen on $HOST:$PORT");
    eprintln!("pickaday on {host}:{port}, public {}", app.base_url);
    axum::serve(listener, server::web::router(app))
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await
        .expect("server");
}
