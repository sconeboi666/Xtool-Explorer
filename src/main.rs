//! xTool Explorer: see everything an xTool machine reports over USB or your network.
// No console window behind the app on Windows.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
mod camera;
mod catalog;
mod find;
mod grid;
mod job;
mod library;
mod machine;
mod net;
mod notify;
mod report;
mod studio;
mod share;
mod ui;
mod wire;
mod xf;

use axum::extract::{Request, State};
use axum::http::{header, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use machine::App;
use serde_json::{json, Value};
use std::net::Ipv4Addr;
use std::sync::Arc;

const BUILT_IN: &str = include_str!("../machines.json");
const PAGE: &str = include_str!("page.html");

#[derive(Clone)]
struct Web {
    app: Arc<App>,
    key: Arc<str>,
    port: u16,
}

/// For `--browser` only: only this computer's own page may use the app. Checking Host stops other
/// websites reaching it, and the key stops anything that hasn't loaded the page.
async fn guard(State(w): State<Web>, req: Request, next: Next) -> Response {
    let allowed = {
        let head = |k: &str| req.headers().get(k).and_then(|v| v.to_str().ok()).unwrap_or("");
        let host = head("host");
        (host == format!("127.0.0.1:{}", w.port) || host == format!("localhost:{}", w.port))
            && (req.uri().path() == "/" || head("x-key") == &*w.key)
    };
    if !allowed {
        return (StatusCode::FORBIDDEN, Json(json!({"error": "Reload the page"}))).into_response();
    }
    let mut res = next.run(req).await;
    res.headers_mut().insert(header::CACHE_CONTROL, "no-store".parse().unwrap());
    res.headers_mut().insert(header::X_FRAME_OPTIONS, "DENY".parse().unwrap());
    res
}

fn router(w: Web) -> Router {
    Router::new()
        .route("/", get(|State(w): State<Web>| async move { Html(PAGE.replace("__KEY__", &w.key)) }))
        .route("/api/view", get(|State(w): State<Web>| async move { Json(w.app.view()) }))
        .route("/api/report", get(|State(w): State<Web>| async move { Json(w.app.report()) }))
        .route("/api/connect", post(connect))
        .route("/api/camera", post(camera_shot))
        .route("/api/gcode", post(gcode_pull))
        .route("/api/picture", post(|State(w): State<Web>| async move {
            match w.app.fetch_picture().await { Ok(()) => Json(json!({})).into_response(), Err(e) => bad(&e) }
        }))
        .route("/api/popup", post(|State(w): State<Web>| async move {
            match w.app.test_popup() { Ok(()) => Json(json!({})).into_response(), Err(e) => bad(&e) }
        }))
        .route("/api/log", post(|State(w): State<Web>| async move {
            match w.app.download_log().await { Ok(v)=>Json(v).into_response(), Err(e)=>(StatusCode::OK, Json(json!({"error":e}))).into_response() }
        }))
        .route("/api/display", post(|State(w): State<Web>, Json(b): Json<Value>| async move {
            let action = b["action"].as_str().unwrap_or("").to_string();
            match w.app.display_control(&action).await { Ok(())=>Json(json!({"ok":true})).into_response(), Err(e)=>(StatusCode::OK, Json(json!({"error":e}))).into_response() }
        }))
        .route("/api/autofocus", post(|State(w): State<Web>| async move {
            match w.app.autofocus().await { Ok(_) => Json(json!({})).into_response(), Err(e) => (StatusCode::BAD_REQUEST, Json(json!({"error": e}))).into_response() }
        }))
        .route("/api/autofocus/stop", post(|State(w): State<Web>| async move {
            match w.app.autofocus_stop().await { Ok(_) => Json(json!({})).into_response(), Err(e) => (StatusCode::BAD_REQUEST, Json(json!({"error": e}))).into_response() }
        }))
        .route("/api/find", post(|State(w): State<Web>| async move {
            tokio::spawn(w.app.find());
            Json(json!({}))
        }))
        .route("/api/disconnect", post(|State(w): State<Web>| async move {
            w.app.disconnect();
            Json(json!({}))
        }))
        .route("/api/scan", post(|State(w): State<Web>, Json(b): Json<Value>| async move {
            let as_sets = b["as"].as_str().and_then(|n| w.app.machine_sets(n));
            tokio::spawn(w.app.scan(b["everything"] == true, as_sets));
            Json(json!({}))
        }))
        .route("/api/test", post(|State(w): State<Web>| async move {
            tokio::spawn(w.app.write_test());
            Json(json!({}))
        }))
        .route("/api/studio-tokens", get(|State(w): State<Web>| async move {
            Json(json!({"tokens": w.app.studio_tokens()}))
        }))
        .with_state(w)
}

/// The same pages for `--browser`, behind the local-only check.
fn guarded(w: Web) -> Router {
    router(w.clone()).layer(middleware::from_fn_with_state(w, guard))
}

fn bad(error: &str) -> Response {
    (StatusCode::BAD_REQUEST, Json(json!({ "error": error }))).into_response()
}

async fn gcode_pull(State(w): State<Web>, Json(b): Json<Value>) -> Response {
    let which = b["which"].as_str().unwrap_or("job").to_string();
    match w.app.download_gcode(&which).await {
        Ok(v) => Json(v).into_response(),
        Err(e) => (StatusCode::OK, Json(json!({ "error": e }))).into_response(),
    }
}

async fn camera_shot(State(w): State<Web>, Json(b): Json<Value>) -> Response {
    let name = b["name"].as_str().unwrap_or("main").to_string();
    match w.app.camera_snapshot(&name).await {
        Ok(url) => Json(json!({ "image": url })).into_response(),
        Err(e) => (StatusCode::OK, Json(json!({ "error": e }))).into_response(),
    }
}

async fn connect(State(w): State<Web>, Json(b): Json<Value>) -> Response {
    match b["ip"].as_str().and_then(|s| s.trim().parse::<Ipv4Addr>().ok()) {
        Some(ip) => match find::check(ip, &find::networks()) {
            Ok(()) => {
                tokio::spawn(w.app.connect(ip, b["token"].as_str().map(str::to_string)));
                Json(json!({})).into_response()
            }
            Err(e) => bad(e),
        },
        None => bad("Enter the machine's local IP address, such as 192.168.1.50"),
    }
}

const HELP: &str = "xTool Explorer

  --machines <file>    use your own machine list instead of the built-in one
  --export <file>      save the built-in machine list so you can edit it
  --browser            backup: use a web browser instead of the app's window
  --port <number>      with --browser, the port for the page (default 8766)";

type Failed = Box<dyn std::error::Error>;

fn main() {
    if let Err(e) = start() {
        ui::problem(&format!("xTool Explorer couldn't start.\n\n{e}"));
        std::process::exit(1);
    }
}

fn start() -> Result<(), Failed> {
    let (mut port, mut browser, mut list) = (8766u16, false, BUILT_IN.to_string());
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        let mut value = || args.next().ok_or(format!("{a} needs a value"));
        match a.as_str() {
            "--port" => port = value()?.parse()?,
            "--machines" => list = std::fs::read_to_string(value()?)?,
            "--export" => {
                let path = value()?;
                std::fs::OpenOptions::new().write(true).create_new(true).open(&path)
                    .and_then(|mut f| std::io::Write::write_all(&mut f, BUILT_IN.as_bytes()))
                    .map_err(|e| format!("Couldn't save {path}: {e}"))?;
                println!("Saved to {path}");
                return Ok(());
            }
            "--browser" => browser = true,
            _ => {
                println!("{HELP}");
                return Ok(());
            }
        }
    }
    let catalog = catalog::Catalog::parse(&list).map_err(|e| format!("Problem in the machine list: {e}"))?;
    let home = std::env::home_dir();
    let app = App::new(catalog, home.map(|h| h.join(".xtool-explorer.json")));
    let rt = tokio::runtime::Runtime::new()?;
    if browser {
        return rt.block_on(serve(app, port));
    }
    // The runtime stays alive in here for as long as the window is open.
    ui::run(app, rt.handle().clone());
    Ok(())
}

async fn serve(app: Arc<App>, port: u16) -> Result<(), Failed> {
    let listener = match tokio::net::TcpListener::bind(("127.0.0.1", port)).await {
        Ok(l) => l,
        Err(_) => tokio::net::TcpListener::bind(("127.0.0.1", 0)).await?,
    };
    let port = listener.local_addr()?.port();
    let url = format!("http://127.0.0.1:{port}/");
    println!("xTool Explorer is running at {url}\nPress Ctrl+C to stop.");
    let _ = open::that_detached(&url);
    let web = Web { app: app.clone(), key: machine::random_id().into(), port };
    tokio::select! {
        r = axum::serve(listener, guarded(web)) => r?,
        _ = tokio::signal::ctrl_c() => app.disconnect(),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use tower::ServiceExt;

    async fn call(method: &str, path: &str, host: &str, key: &str, body: &str) -> StatusCode {
        let app = App::new(catalog::Catalog::parse(BUILT_IN).unwrap(), None);
        let req = Request::builder().method(method).uri(path).header("host", host).header("x-key", key)
            .header("content-type", "application/json").body(Body::from(body.to_string())).unwrap();
        guarded(Web { app, key: "k".into(), port: 1 }).oneshot(req).await.unwrap().status()
    }

    #[tokio::test]
    async fn only_the_local_page_gets_in() {
        let me = "127.0.0.1:1";
        assert_eq!(call("GET", "/", me, "", "").await, 200);
        assert_eq!(call("GET", "/api/view", me, "k", "").await, 200);
        assert_eq!(call("GET", "/api/report", me, "k", "").await, 200);
        assert_eq!(call("GET", "/api/view", me, "wrong", "").await, 403);
        assert_eq!(call("GET", "/", "evil.example:1", "", "").await, 403);
    }

    #[tokio::test]
    async fn only_local_addresses_are_accepted() {
        for ip in ["8.8.8.8", "example.com", "201.234.3.1", "127.0.0.1", ""] {
            let body = json!({ "ip": ip }).to_string();
            assert_eq!(call("POST", "/api/connect", "127.0.0.1:1", "k", &body).await, 400, "{ip}");
        }
    }
}
