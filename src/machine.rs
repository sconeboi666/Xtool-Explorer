//! One live connection to a machine, and the actions the page can ask for.
use crate::catalog::{shares, Catalog, Model};
use crate::job::{self, Alarm, Job, Notice, Phase};
use crate::{camera, find, net, notify, share, studio, wire, xf};
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, HashMap};
use std::net::Ipv4Addr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::sync::{mpsc, oneshot, watch, Notify};
use tokio::time::{sleep, timeout};
use tokio_tungstenite::tungstenite::Message;

const PING_ID: u64 = 65510;
/// The file-transfer channel number.
const CHANNEL: u8 = 1;
const CLOSED: &str = "The connection to the machine closed";

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

pub struct Reply {
    /// None when the machine didn't answer in time.
    pub code: Option<i64>,
    pub msg: String,
    pub data: Value,
}

type Pending = Arc<Mutex<HashMap<u64, oneshot::Sender<Value>>>>;

struct Conn {
    out: mpsc::Sender<Message>,
    pending: Pending,
    session: Mutex<String>,
    counter: AtomicU64,
    stop: watch::Sender<bool>,
    /// The websocket id, shared across this connection's channels.
    id: String,
}

impl Conn {
    async fn ask(&self, method: &str, url: &str, params: &Map<String, Value>, data: &Map<String, Value>, wait: u64) -> Result<Reply, String> {
        let id = if url == "/v1/user/ping" { PING_ID } else { self.counter.fetch_add(1, Ordering::Relaxed) % 65000 + 1 };
        let mut body = json!({
            "type": "request", "method": method, "url": url, "params": params, "data": data,
            "timestamp": now_ms(), "transactionId": id,
        });
        let session = lock(&self.session).clone();
        if !session.is_empty() {
            body["sessionToken"] = session.into();
        }
        if *self.stop.borrow() {
            return Err(CLOSED.into());
        }
        let (tx, rx) = oneshot::channel();
        lock(&self.pending).insert(id, tx);
        self.out.send(Message::Binary(wire::encode(&body).into())).await.map_err(|_| CLOSED)?;
        match timeout(Duration::from_secs(wait), rx).await {
            Ok(Ok(mut v)) => Ok(Reply {
                code: Some(v.get("code").and_then(Value::as_i64).unwrap_or(0)),
                msg: ["msg", "message"].iter().find_map(|k| v.get(*k)?.as_str()).unwrap_or("").to_string(),
                data: v.get_mut("data").map(Value::take).unwrap_or(Value::Null),
            }),
            Ok(Err(_)) => Err(CLOSED.into()),
            Err(_) => {
                lock(&self.pending).remove(&id);
                Ok(Reply { code: None, msg: "No answer".into(), data: Value::Null })
            }
        }
    }

    async fn get(&self, url: &str, wait: u64) -> Result<Reply, String> {
        self.ask("GET", url, &Map::new(), &Map::new(), wait).await
    }
}

#[derive(Default)]
struct State {
    phase: &'static str,
    message: String,
    host: String,
    mode: String,
    model: Option<Model>,
    info: Value,
    pushes: BTreeMap<String, Value>,
    reads: Vec<Value>,
    tests: Vec<Value>,
    scanning: bool,
    total: usize,
    scanned_at: u64,
}

pub struct App {
    pub catalog: Catalog,
    state: Mutex<State>,
    conn: Mutex<Option<Arc<Conn>>>,
    store: Option<PathBuf>,
    /// Whether a search is running, and what the last one found.
    found: Mutex<(bool, Option<Vec<Value>>)>,
    /// Ink levels captured at each scan, oldest first.
    history: Mutex<Vec<Value>>,
    /// The most recent alarm the machine raised, if any.
    alarm: Mutex<Option<Value>>,
    job: Mutex<Job>,
    picture: Mutex<Picture>,
    /// Wakes the watcher early, when a job has just arrived.
    wake: Notify,
    /// Only one file comes off the machine at a time.
    transfer: tokio::sync::Mutex<()>,
    /// Why the last pop-up failed, if it did.
    popup_problem: Mutex<String>,
    /// Pairing tokens imported from xTool Studio at the last connect.
    studio_cache: Mutex<Vec<String>>,
}

/// The picture and time estimate from the job file on the machine.
#[derive(Default)]
struct Picture {
    /// The job it belongs to, and whether it has been fetched yet.
    task: Option<String>,
    tries: u8,
    image: Option<String>,
    total: Option<u64>,
    details: Value,
    problem: String,
}

enum Failure {
    /// Trying again with a different sign-in won't help.
    Final(String),
    Refused(String),
}

/// What to do with the machine's answer to a sign-in request.
#[derive(Debug, PartialEq)]
enum SignIn {
    Ready,
    PressButton,
    Refused(String),
}

fn read_sign_in(code: Option<i64>, msg: &str, data: &Value) -> SignIn {
    let auth = data.get("authState").and_then(Value::as_str).unwrap_or("");
    match code {
        Some(406) => SignIn::PressButton,
        _ if auth == "WAITING_BUTTON_CONFIRM" => SignIn::PressButton,
        Some(0) if auth != "DENIED" => SignIn::Ready,
        None => SignIn::Refused("it didn't answer".into()),
        Some(c) => SignIn::Refused(if msg.is_empty() { format!("code {c}") } else { msg.into() }),
    }
}

/// How a read command turned out.
fn outcome(code: Option<i64>, msg: &str) -> &'static str {
    let msg = msg.to_lowercase();
    match code {
        Some(0) => "yes",
        None => "silent",
        Some(404 | 10) => "no",
        _ if msg.contains("not found") || msg.contains("not support") => "no",
        _ => "refused",
    }
}

fn is_busy(mode: &str) -> bool {
    let m = mode.to_lowercase();
    const EXACT: &[&str] = &["initial", "busy", "measure", "autowork", "upgrade", "leveling", "calibration", "network", "clean", "scan", "motion", "cutting", "knifecut"];
    const PARTS: &[&str] = &["workready", "workplay", "workpause", "workdrying", "workbaking", "workroll", "working", "ready_work", "work_busy", "p_ready", "p_measure", "p_upgrade", "p_boot", "p_init", "bed_leveling", "autofocus", "secureconfirm", "secure_confirm", "processing", "framing", "p_pause"];
    EXACT.contains(&m.as_str()) || PARTS.iter().any(|p| m.contains(p))
}

/// Messages the machine sends by itself, as (address, content) pairs.
fn pushed(msg: &Value) -> Vec<(String, Value)> {
    match msg.get("data") {
        Some(Value::Object(m)) if msg.get("method").and_then(Value::as_str) == Some("REPORT") => {
            m.iter().map(|(k, v)| (k.clone(), v.clone())).collect()
        }
        Some(Value::Array(a)) => a
            .iter()
            .map(|n| (n.get("name").and_then(Value::as_str).unwrap_or("notice").to_string(), n.clone()))
            .collect(),
        data => vec![(
            msg.get("url").and_then(Value::as_str).unwrap_or("message").to_string(),
            data.cloned().unwrap_or(Value::Null),
        )],
    }
}

/// The working mode, from either style of status message.
fn mode_in(v: &Value) -> Option<String> {
    let at = |p: &str| v.pointer(p).and_then(Value::as_str).filter(|s| !s.is_empty());
    let mode = at("/mode").or_else(|| at("/curMode/mode")).or_else(|| at("/info/mode"))?;
    // The P3 says "Work" and gives the real state in subMode
    let sub = at("/curMode/subMode").or_else(|| at("/info/subMode"));
    Some(match sub {
        Some(s) if mode.eq_ignore_ascii_case("work") => s.to_string(),
        _ => mode.to_string(),
    })
}

impl App {
    pub fn new(catalog: Catalog, store: Option<PathBuf>) -> Arc<Self> {
        let state = State { phase: "off", ..State::default() };
        Arc::new(App { catalog, state: Mutex::new(state), conn: Mutex::new(None), store, found: Mutex::default(), history: Mutex::default(), alarm: Mutex::default(), studio_cache: Mutex::default(), job: Mutex::default(), picture: Mutex::default(), wake: Notify::new(), transfer: Default::default(), popup_problem: Mutex::default() })
    }

    fn say(&self, text: impl Into<String>) {
        lock(&self.state).message = text.into();
    }

    fn message_is_set(&self) -> bool {
        !lock(&self.state).message.is_empty()
    }

    // ---- remembered machines

    fn saved(&self) -> Map<String, Value> {
        let read = || serde_json::from_str(&std::fs::read_to_string(self.store.as_ref()?).ok()?).ok();
        read().unwrap_or_default()
    }

    fn remember(&self, host: &str, key: &str, value: &str) {
        let Some(path) = &self.store else { return };
        let mut all = self.saved();
        let entry = all.entry(host).or_insert_with(|| json!({}));
        if let Some(e) = entry.as_object_mut() {
            e.insert(key.into(), value.into());
        }
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create(true).truncate(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
        // If this fails, pairing still works but won't be remembered.
        if let Ok(mut f) = opts.open(path) {
            let _ = std::io::Write::write_all(&mut f, Value::Object(all).to_string().as_bytes());
        }
    }

    /// Take one camera photo and return it as a data: URL (JPEG).
    pub async fn camera_snapshot(&self, name: &str) -> Result<String, String> {
        let (conn, host) = self.ready_target()?;
        let mut p = Map::new();
        p.insert("name".into(), name.into());
        let snap = conn.ask("GET", "/v1/camera/snap", &p, &Map::new(), 8).await?;
        if snap.code != Some(0) {
            return Err(format!("The camera didn't take a photo: {} ({})", snap.msg, snap.code.unwrap_or(0)));
        }
        let filename = snap.data["filename"].as_str().ok_or("The camera returned no file")?.to_string();
        let jpeg = self.download_file(&conn, host, 5, &filename).await?;
        Ok(format!("data:image/jpeg;base64,{}", camera::base64(&jpeg)))
    }

    /// Pull a cached G-code job off the machine. `which`: "job" (the last job
    /// run) or "frame" (the framing path).
    pub async fn download_gcode(&self, which: &str) -> Result<Value, String> {
        let (conn, host) = self.ready_target()?;
        let filename = match which {
            "frame" => "tmpFrame.gcode",
            _ => "tmp.gcode",
        };
        let bytes = match self.download_file(&conn, host, 1, filename).await {
            Ok(b) => b,
            Err(e) if e.contains("(-7)") || e.to_lowercase().contains("not found") || e.contains("empty") => {
                let what = if which == "frame" { "framing path" } else { "current job" };
                return Err(format!(
                    "No {what} is cached on the machine right now. Some machines, including the F2 Ultra UV, keep the job as tmp.xf instead, which has no plain G-code in it. Its picture is on the Live tab."));
            }
            Err(e) => return Err(e),
        };
        let text = String::from_utf8_lossy(&bytes).into_owned();
        let lines = text.lines().count();
        Ok(json!({"name": filename, "bytes": bytes.len(), "lines": lines, "gcode": text}))
    }

    /// Pull the machine's own diagnostic log archive (for xTool support).
    pub async fn download_log(&self) -> Result<Value, String> {
        let (conn, host) = self.ready_target()?;
        let r = conn.ask("GET", "/v1/log", &Map::new(), &Map::new(), 10).await?;
        if r.code != Some(0) {
            return Err(format!("The machine wouldn't make a log: {} ({})", r.msg, r.code.unwrap_or(0)));
        }
        let path = r.data["filename"].as_str().ok_or("The machine returned no log file")?.to_string();
        let name = path.rsplit(['/', '\\']).next().filter(|s| !s.is_empty()).unwrap_or("device-log").to_string();
        let bytes = self.download_file(&conn, host, 5, &path).await?;
        Ok(json!({"name": name, "bytes": bytes.len(), "base64": camera::base64(&bytes)}))
    }

    /// Wake or sleep the front-panel screen. This is the one place the app
    /// writes to the machine; both actions are harmless and reversible.
    pub async fn display_control(&self, action: &str) -> Result<(), String> {
        if !["wake", "sleep"].contains(&action) {
            return Err("Only wake and sleep are allowed".into());
        }
        let (conn, _) = self.ready_target()?;
        let d: Map<String, Value> = json!({"action": action}).as_object().cloned().unwrap_or_default();
        let r = conn.ask("POST", "/v1/display/control", &Map::new(), &d, 6).await?;
        if r.code != Some(0) {
            return Err(format!("The screen didn't respond: {} ({})", r.msg, r.code.unwrap_or(0)));
        }
        Ok(())
    }

    /// Run the machine's own autofocus: set work mode P_AUTOFOCUS, then trigger
    /// focus/control auto_start. The laser measures the material and sets its
    /// focus height itself, then returns to idle. Refused unless connected and
    /// idle (ready_target), matching how Studio gates it. No coordinates are
    /// sent, so this cannot move the head to an arbitrary position.
    pub async fn autofocus(&self) -> Result<(), String> {
        let (conn, _) = self.ready_target()?;
        let mode: Map<String, Value> = json!({"mode": "P_AUTOFOCUS"}).as_object().cloned().unwrap_or_default();
        let m = conn.ask("PUT", "/v1/device/mode", &Map::new(), &mode, 6).await?;
        if m.code != Some(0) {
            return Err(format!("The machine wouldn't enter focus mode: {} ({})", m.msg, m.code.unwrap_or(0)));
        }
        let d: Map<String, Value> = json!({"action": "auto_start"}).as_object().cloned().unwrap_or_default();
        let r = conn.ask("POST", "/v1/laser-head/focus/control", &Map::new(), &d, 8).await?;
        if r.code != Some(0) {
            return Err(format!("Autofocus didn't start: {} ({})", r.msg, r.code.unwrap_or(0)));
        }
        Ok(())
    }

    /// Cancel a running autofocus (focus/control auto_stop). Allowed whenever
    /// connected, since the point is to interrupt a focus in progress.
    pub async fn autofocus_stop(&self) -> Result<(), String> {
        let conn = lock(&self.conn).clone().ok_or("Not connected")?;
        let d: Map<String, Value> = json!({"action": "auto_stop"}).as_object().cloned().unwrap_or_default();
        let r = conn.ask("POST", "/v1/laser-head/focus/control", &Map::new(), &d, 6).await?;
        if r.code != Some(0) {
            return Err(format!("Couldn't stop autofocus: {} ({})", r.msg, r.code.unwrap_or(0)));
        }
        Ok(())
    }

    /// The live connection + address, if the machine is connected and idle.
    fn ready_target(&self) -> Result<(Arc<Conn>, Ipv4Addr), String> {
        let conn = lock(&self.conn).clone().ok_or("Not connected")?;
        let host: Ipv4Addr = lock(&self.state).host.parse().map_err(|_| "No machine address")?;
        if is_busy(&lock(&self.state).mode) {
            return Err("The machine is busy; try again when it's idle".into());
        }
        Ok((conn, host))
    }

    /// Ask the machine to open a file for reading. Returns its size and MD5.
    async fn open_file(&self, conn: &Conn, filetype: u64, filename: &str) -> Result<(u64, String), String> {
        let req: Map<String, Value> = json!({
            "filetype": filetype, "filename": filename, "digesttype": 1, "channel": CHANNEL, "packetsize": 60000
        }).as_object().cloned().unwrap_or_default();
        // The machine works out the MD5 of the whole file first, so big jobs take a while.
        let dl = conn.ask("PUT", "/v1/filetransfer/download", &Map::new(), &req, 20).await?;
        if dl.code != Some(0) {
            return Err(format!("The machine wouldn't send \"{filename}\": {} ({})", dl.msg, dl.code.unwrap_or(0)));
        }
        let filesize = dl.data["filesize"].as_u64().ok_or("No file size given")?;
        if filesize == 0 {
            return Err(format!("\"{filename}\" is empty — nothing cached on the machine"));
        }
        Ok((filesize, dl.data["digestdata"].as_str().unwrap_or("").to_string()))
    }

    async fn close_file(&self, conn: &Conn) {
        let fin: Map<String, Value> = json!({"code": 0, "message": "file transfer finish", "channel": CHANNEL})
            .as_object().cloned().unwrap_or_default();
        let _ = conn.ask("PUT", "/v1/filetransfer/finish", &Map::new(), &fin, 5).await;
    }

    /// Download a file from the machine over the file_stream channel, verify
    /// its MD5, and return the raw bytes. Read-only.
    async fn download_file(&self, conn: &Arc<Conn>, host: Ipv4Addr, filetype: u64, filename: &str) -> Result<Vec<u8>, String> {
        let _turn = self.transfer.lock().await;
        let (filesize, want_md5) = self.open_file(conn, filetype, filename).await?;
        if filesize > 64 * 1024 * 1024 {
            self.close_file(conn).await;
            return Err("That file is too large to pull".into());
        }
        let mut ws = net::open_ws(host, "file_stream", &conn.id).await?;
        let mut buf = Vec::with_capacity(filesize as usize);
        const WINDOW: u64 = 5 * 1024 * 1024;
        while (buf.len() as u64) < filesize {
            let at = buf.len() as u64;
            buf.extend(pull(&mut ws, at, (filesize - at).min(WINDOW)).await?);
        }
        let _ = ws.close(None).await;
        if !want_md5.is_empty() && !camera::md5_hex(&buf).eq_ignore_ascii_case(&want_md5) {
            return Err("The file arrived corrupted (checksum mismatch)".into());
        }
        self.close_file(conn).await;
        Ok(buf)
    }

    // ---- the current job

    /// Read just the picture and description out of the job file on the machine,
    /// skipping the toolpath. The file itself isn't changed or removed.
    async fn read_job_file(&self, conn: &Arc<Conn>, host: Ipv4Addr, filename: &str) -> Result<xf::Reader, String> {
        let _turn = self.transfer.lock().await;
        let (size, _) = self.open_file(conn, 1, filename).await?;
        let mut file = xf::Reader::new(size);
        let read = async {
            let mut ws = net::open_ws(host, "file_stream", &conn.id).await?;
            // A normal file needs two or three reads. The limit is for odd ones.
            for _ in 0..12 {
                let Some((at, len)) = file.next() else { break };
                let bytes = pull(&mut ws, at, len).await?;
                file.feed(&bytes);
            }
            let _ = ws.close(None).await;
            Ok::<_, String>(())
        }
        .await;
        self.close_file(conn).await;
        read.map(|()| file)
    }

    /// Fetch the current (or last) job's picture and time estimate.
    pub async fn fetch_picture(&self) -> Result<(), String> {
        let conn = lock(&self.conn).clone().ok_or("Not connected")?;
        let host: Ipv4Addr = lock(&self.state).host.parse().map_err(|_| "No machine address")?;
        let (task, live) = {
            let j = lock(&self.job);
            (j.task.clone(), j.active() || matches!(j.phase, Phase::Ready | Phase::Framing))
        };
        let mut result = self.read_job_file(&conn, host, "tmp.xf").await;
        if result.is_err() && !live {
            // The machine keeps the last job under this name too.
            result = self.read_job_file(&conn, host, "last.xf").await;
        }
        let mut p = lock(&self.picture);
        let tries = if p.task.as_ref() == Some(&task) { p.tries + 1 } else { 1 };
        *p = Picture { task: Some(task), tries, ..Picture::default() };
        let file = match result {
            Ok(f) => f,
            Err(e) => {
                p.problem = if e.contains("(-7)") || e.to_lowercase().contains("not found") {
                    "There's no job file on the machine right now".into()
                } else {
                    e
                };
                return Err(p.problem.clone());
            }
        };
        p.tries = u8::MAX;
        p.total = file.about.as_ref().and_then(xf::seconds);
        p.details = file.about.as_ref().map_or(Value::Null, xf::details);
        p.image = file.picture.as_ref().and_then(|b| Some(format!("data:{};base64,{}", xf::image_type(b)?, camera::base64(b))));
        if p.image.is_none() {
            p.problem = "This job file has no picture in it".into();
        }
        Ok(())
    }

    /// Whether to fetch the picture without being asked: once per job (with one
    /// more try), and never while the machine is moving.
    fn picture_due(&self) -> bool {
        let mode = lock(&self.state).mode.to_lowercase();
        if is_busy(&mode) || mode.is_empty() || mode.contains("sleep") {
            return false;
        }
        let j = lock(&self.job);
        if j.active() || j.phase == Phase::Framing {
            return false;
        }
        let p = lock(&self.picture);
        p.task.as_ref() != Some(&j.task) || p.tries < 2
    }

    fn popup(&self, title: &str, text: &str, urgent: bool) -> Result<(), String> {
        let r = notify::show(title, text, urgent);
        *lock(&self.popup_problem) = r.clone().err().unwrap_or_default();
        r
    }

    pub fn test_popup(&self) -> Result<(), String> {
        self.popup("xTool Explorer", "Pop-ups are working. You'll get one when a job finishes or an alarm goes off.", false)
    }

    /// Whether the machine is connected and part-way through a job.
    pub fn working(&self) -> bool {
        lock(&self.state).phase == "on" && lock(&self.job).active()
    }

    fn machine_name(&self) -> String {
        lock(&self.state).model.as_ref().map_or("Your xTool machine".into(), |m| format!("xTool {}", m.name))
    }

    fn job_popup(&self, notice: Notice) {
        let name = self.machine_name();
        let _ = match notice {
            Notice::Done(took) => {
                let took = took.map_or(String::new(), |t| format!(" It took {}.", job::spoken(t)));
                self.popup("Job finished", &format!("{name} has finished.{took}"), false)
            }
            Notice::Failed => self.popup("Job failed", &format!("{name} says the job didn't finish."), true),
            Notice::Ended => self.popup("Job is no longer running", &format!("{name} has stopped working on the job."), false),
        };
    }

    /// Record an alarm message, with a pop-up the first time it's seen.
    fn note_alarm(&self, url: &str, value: &Value, polled: bool) {
        let popup = {
            let mut now = lock(&self.alarm);
            match job::alarm(url, value) {
                None => None,
                Some(Alarm::Clear(part)) => {
                    if part.is_empty() || now.as_ref().is_some_and(|a| a["part"] == part) {
                        *now = None;
                    }
                    None
                }
                Some(Alarm::Raise(part, text)) => {
                    let known = now.as_ref().is_some_and(|a| a["part"] == part && a["text"] == text);
                    if known {
                        None
                    } else {
                        *now = Some(json!({"at": now_ms(), "url": url, "part": part, "text": text, "polled": polled,
                            "value": share::tidy(value.clone())}));
                        Some(text)
                    }
                }
            }
        };
        if let Some(text) = popup {
            let _ = self.popup("⚠ xTool alarm", &format!("{}: {text}.", self.machine_name()), true);
        }
    }

    /// The machine's own list of alarms that are on right now.
    fn polled_alarms(&self, list: &Value) {
        let all: Vec<&Value> = match list {
            Value::Array(a) => a.iter().collect(),
            Value::Object(_) => vec![list],
            _ => vec![],
        };
        if all.is_empty() {
            // Only clears what a poll found. One-off messages such as a flame
            // warning may never be on this list, so they stay until cleared.
            let mut now = lock(&self.alarm);
            if now.as_ref().is_some_and(|a| a["polled"] == true) {
                *now = None;
            }
        }
        for a in all {
            self.note_alarm("/v1/device/runtime-infos/alarm", a, true);
        }
    }

    /// Keep the job view fresh. Machines push most changes by themselves, so
    /// this only corrects the clock and catches anything that was missed.
    async fn watch(self: Arc<Self>, conn: Arc<Conn>, classic: bool) {
        while !*conn.stop.borrow() {
            let (scanning, mode) = {
                let s = lock(&self.state);
                (s.scanning, s.mode.to_lowercase())
            };
            if !scanning {
                // A sleeping machine is left alone. It says when it wakes.
                if classic && !mode.contains("sleep") {
                    self.refresh_mode(&conn).await;
                    if lock(&self.job).active() {
                        if let Ok(Reply { code: Some(0), data, .. }) = conn.get("/v1/processing/progress", 4).await {
                            lock(&self.job).progress(&data, now_ms());
                        }
                    }
                }
                if classic && self.picture_due() {
                    let _ = self.fetch_picture().await;
                }
            }
            let _ = timeout(Duration::from_secs(5), self.wake.notified()).await;
        }
    }

    // ---- connecting

    pub async fn find(self: Arc<Self>) {
        if std::mem::replace(&mut lock(&self.found).0, true) {
            return;
        }
        let list = find::machines().await;
        *lock(&self.found) = (false, Some(list));
    }

    pub fn disconnect(&self) {
        if let Some(c) = lock(&self.conn).take() {
            c.stop.send_replace(true);
            lock(&c.pending).clear();
        }
        lock(&self.state).phase = "off";
    }

    pub async fn connect(self: Arc<Self>, host: Ipv4Addr, manual: Option<String>) {
        {
            let s = lock(&self.state);
            if s.phase == "connecting" || s.phase == "button" {
                return;
            }
        }
        self.disconnect();
        let name = host.to_string();
        *lock(&self.state) = State { phase: "connecting", host: name.clone(), ..State::default() };
        (*lock(&self.job), *lock(&self.picture), *lock(&self.alarm)) = Default::default();
        let saved = self.saved().get(&name).and_then(|m| m["token"].as_str().map(String::from)).unwrap_or_default();
        // Tokens to try without the button: our own saved pairing for this
        // machine, then any pairing xTool Studio has already made. Each is
        // (token, allow_button). Only the final fallbacks press the button.
        let mut tries: Vec<(Option<String>, bool)> = Vec::new();
        let manual = manual.map(|t| t.trim().to_string()).filter(|t| !t.is_empty());
        if let Some(t) = &manual {
            tries.push((Some(t.clone()), false));
        }
        if !saved.is_empty() {
            tries.push((Some(saved.clone()), false));
        }
        let studio_toks = studio::imported_tokens();
        *lock(&self.studio_cache) = studio_toks.clone();
        for tok in studio_toks {
            if tok != saved {
                tries.push((Some(tok), false));
            }
        }
        // A fresh pairing (button over the network, silent over USB), then the
        // older style that sends no token at all.
        tries.push((Some(String::new()), true));
        tries.push((None, true));
        let mut problem = String::new();
        let mut used_studio = tries.iter().any(|(_, b)| !b) && saved.is_empty() && manual.is_none();
        for (token, allow_button) in tries {
            match self.sign_in(host, token, allow_button).await {
                Ok(conn) => {
                    if used_studio {
                        self.say("Connected using the pairing from xTool Studio — no button needed.");
                    }
                    return self.ready(conn, &name).await;
                }
                Err(Failure::Refused(e)) => problem = e,
                Err(Failure::Final(e)) => {
                    problem = e;
                    break;
                }
            }
            if allow_button {
                used_studio = false;
            }
            self.disconnect();
            lock(&self.state).phase = "connecting";
        }
        self.disconnect();
        if !self.message_is_set() {
            self.say(problem);
        }
    }

    async fn sign_in(self: &Arc<Self>, host: Ipv4Addr, token: Option<String>, allow_button: bool) -> Result<Arc<Conn>, Failure> {
        let conn = self.open(host).await.map_err(Failure::Final)?;
        let mut data = json!({
            "userID": "mk-guest", "userKey": "bWFrZWJsb2NrLXh0b29s",
            "timezone": iana_time_zone::get_timezone().unwrap_or_default(),
        });
        if let Some(t) = &token {
            data["token"] = t.as_str().into();
        }
        let refused = |e| Failure::Refused(format!("The machine refused the connection: {e}"));
        let mut r = conn
            .ask("GET", "/v1/user/parity", &Map::new(), data.as_object().unwrap(), 10)
            .await
            .map_err(Failure::Refused)?;
        let mut step = read_sign_in(r.code, &r.msg, &r.data);
        if step == SignIn::PressButton {
            if !allow_button {
                // This token isn't for this machine; move on without the button.
                return Err(Failure::Refused("token not accepted".into()));
            }
            lock(&self.state).phase = "button";
            let start = Instant::now();
            while step != SignIn::Ready {
                sleep(Duration::from_secs(1)).await;
                r = conn.get("/v1/user/auth-status", 20).await.map_err(Failure::Final)?;
                step = read_sign_in(r.code, &r.msg, &r.data);
                if matches!(r.code, Some(409 | 503)) {
                    return Err(Failure::Final("The machine is busy pairing with something else. Close xTool Studio and try again".into()));
                }
                if matches!(r.code, Some(410) | None) || (step != SignIn::Ready && start.elapsed().as_secs() > 25) {
                    return Err(Failure::Final("The button wasn't pressed in time. Try again".into()));
                }
            }
        }
        if let SignIn::Refused(e) = step {
            return Err(refused(e));
        }
        *lock(&conn.session) = r.data["sessionToken"].as_str().unwrap_or("").into();
        let issued = r.data["token"].as_str().filter(|t| !t.is_empty());
        if let Some(t) = issued.map(String::from).or(token) {
            if !t.is_empty() {
                self.remember(&host.to_string(), "token", &t);
            }
        }
        Ok(conn)
    }

    async fn open(self: &Arc<Self>, host: Ipv4Addr) -> Result<Arc<Conn>, String> {
        let id = random_id();
        let ws = net::open_ws(host, "instruction", &id).await?;

        let (mut sink, mut source) = ws.split();
        let (out, mut outgoing) = mpsc::channel::<Message>(32);
        let (stop, mut stopped) = watch::channel(false);
        let conn = Arc::new(Conn {
            out, pending: Pending::default(), session: Mutex::default(), counter: AtomicU64::new(0), stop,
            id,
        });
        *lock(&self.conn) = Some(conn.clone());
        let (app, mine) = (self.clone(), conn.clone());
        tokio::spawn(async move {
            let mut buf = Vec::new();
            loop {
                tokio::select! {
                    _ = stopped.changed() => break,
                    Some(m) = outgoing.recv() => if sink.send(m).await.is_err() { break },
                    m = source.next() => match m {
                        Some(Ok(Message::Binary(b))) => {
                            buf.extend_from_slice(&b);
                            for v in wire::decode(&mut buf) { app.receive(&mine, v) }
                        }
                        Some(Ok(Message::Close(_)) | Err(_)) | None => break,
                        Some(Ok(_)) => {}
                    },
                }
            }
            let _ = sink.close().await;
            app.dropped(&mine, CLOSED);
        });
        Ok(conn)
    }

    /// A connection ended. Ignored if it has already been replaced.
    fn dropped(&self, conn: &Arc<Conn>, why: &str) {
        conn.stop.send_replace(true);
        lock(&conn.pending).clear();
        let current = lock(&self.conn).as_ref().is_some_and(|c| Arc::ptr_eq(c, conn));
        if current && lock(&self.state).phase == "on" {
            let working = std::mem::take(&mut *lock(&self.job)).active();
            self.disconnect();
            self.say(why);
            if working {
                let _ = self.popup("Lost touch with the machine", &format!(
                    "{} was still running a job. The job carries on, but this app can't tell you when it finishes.", self.machine_name()), true);
            }
        }
    }

    async fn ready(self: Arc<Self>, conn: Arc<Conn>, host: &str) {
        let (app, mine) = (self.clone(), conn.clone());
        tokio::spawn(async move {
            loop {
                sleep(Duration::from_secs(3)).await;
                match mine.get("/v1/user/ping", 11).await {
                    Ok(Reply { code: None, .. }) => return app.dropped(&mine, "The machine stopped answering"),
                    Ok(_) => {}
                    Err(_) => return,
                }
            }
        });
        // Two command styles exist. Each machine answers its own.
        let mut info = Value::Null;
        for path in ["/v1/platform/device/machine-info", "/v1/device/machineInfo"] {
            if let Ok(Reply { code: Some(0), data: data @ Value::Object(_), .. }) = conn.get(path, 6).await {
                if data.get("deviceCode").is_some() || data.get("deviceName").is_some() {
                    info = data;
                    break;
                }
            }
        }
        let model = self.catalog.identify(&info);
        let platform = model.as_ref().is_some_and(|m| m.sets.iter().any(|s| s == "platform"));
        if let Some(m) = &model {
            self.remember(host, "name", &m.name);
        }
        if *conn.stop.borrow() {
            self.disconnect();
            return self.say(CLOSED);
        }
        {
            let mut s = lock(&self.state);
            (s.model, s.info, s.phase) = (model, share::tidy(info), "on");
        }
        if platform {
            // Asks the machine to report its state, as xTool Studio does.
            let _ = conn.ask("POST", "/v1/platform/device/state/sync", &Map::new(), &Map::new(), 6).await;
        } else {
            self.refresh_mode(&conn).await;
        }
        tokio::spawn(self.watch(conn, !platform));
    }

    /// Machines in the older style only give their state when asked.
    async fn refresh_mode(&self, conn: &Conn) {
        if let Ok(Reply { code: Some(0), data, .. }) = conn.get("/v1/device/runtime-infos", 6).await {
            if let Some(m) = mode_in(&data) {
                lock(&self.state).mode = m.clone();
                let notice = lock(&self.job).mode(&m, &data["curMode"], false, now_ms());
                if let Some(n) = notice {
                    self.job_popup(n);
                }
            }
            if let Some(list) = data.pointer("/curAlarmInfo/alarm") {
                self.polled_alarms(list);
            }
        }
    }

    fn receive(&self, conn: &Conn, msg: Value) {
        if msg.get("type").and_then(Value::as_str) == Some("response") {
            let id = [msg.get("transactionId"), msg.pointer("/data/transactionId")]
                .into_iter()
                .flatten()
                .find_map(|v| v.as_u64().or_else(|| v.as_f64().map(|f| f as u64)).or_else(|| v.as_str()?.parse().ok()));
            if let Some(tx) = id.and_then(|i| lock(&conn.pending).remove(&i)) {
                let _ = tx.send(msg);
            }
            return;
        }
        for (url, value) in pushed(&msg) {
            self.note_alarm(&url, &value, false);
            let notice = {
                let (mut s, mut j) = (lock(&self.state), lock(&self.job));
                let before = j.phase;
                let mut notice = None;
                if matches!(url.as_str(), "/v1/platform/device/state" | "/work/mode" | "/work/mode_change" | "work/mode_change") {
                    if let Some(m) = mode_in(&value) {
                        let info = value.get("info").unwrap_or(&value);
                        notice = j.mode(&m, info, true, now_ms());
                        s.mode = m;
                    }
                }
                if s.pushes.contains_key(&url) || s.pushes.len() < 300 {
                    s.pushes.insert(url, json!({"at": now_ms(), "value": share::tidy(value.clone())}));
                }
                let notice = notice.or_else(|| j.event(&value, now_ms()));
                if j.phase == Phase::Ready && before != Phase::Ready {
                    // A new job is waiting for the button: get its picture now,
                    // before the laser starts and we have to leave it alone.
                    *lock(&self.picture) = Picture::default();
                    self.wake.notify_one();
                }
                notice
            };
            if let Some(n) = notice {
                self.job_popup(n);
            }
        }
    }

    /// The live connection, if the machine is free to be asked things.
    async fn idle_conn(&self) -> Option<Arc<Conn>> {
        let conn = lock(&self.conn).clone()?;
        let classic = {
            let s = lock(&self.state);
            if s.phase != "on" || s.scanning {
                return None;
            }
            !s.model.as_ref().is_some_and(|m| m.sets.iter().any(|x| x == "platform"))
        };
        if classic {
            self.refresh_mode(&conn).await;
        }
        let mode = lock(&self.state).mode.clone();
        if is_busy(&mode) {
            self.say(format!("The machine is busy ({mode}). Try again when it's idle"));
            return None;
        }
        Some(conn)
    }

    /// Pairing tokens xTool Studio has cached on this PC, read on demand (for the Help "Get token" button).
    pub fn studio_tokens(&self) -> Vec<String> {
        studio::imported_tokens()
    }

    /// The command sets of a machine named in the catalogue (for the scan-as dropdown).
    pub fn machine_sets(&self, name: &str) -> Option<Vec<String>> {
        self.catalog.machines.iter().find(|m| m.name == name).map(|m| m.sets.clone())
    }

    // ---- what the buttons do

    pub async fn scan(self: Arc<Self>, everything: bool, as_sets: Option<Vec<String>>) {
        let Some(conn) = self.idle_conn().await else { return };
        let sets = as_sets.or_else(|| lock(&self.state).model.as_ref().map(|m| m.sets.clone()));
        let known = |r: &crate::catalog::Read| sets.as_ref().is_some_and(|s| shares(s, &r.sets));
        let mut list: Vec<_> = self.catalog.reads.iter().filter(|r| known(r)).collect();
        if everything || sets.is_none() {
            list.extend(self.catalog.reads.iter().filter(|r| !known(r)));
        }
        {
            let mut s = lock(&self.state);
            if s.scanning {
                return;
            }
            (s.scanning, s.total, s.scanned_at) = (true, list.len(), 0);
            s.message.clear();
            s.reads.clear();
        }
        let mut stopped = None;
        for r in list {
            if is_busy(&lock(&self.state).mode) {
                stopped = Some("The scan stopped because the machine became busy".to_string());
                break;
            }
            match conn.ask("GET", &r.path, &r.params, &r.data, 4).await {
                Err(e) => {
                    stopped = Some(e);
                    break;
                }
                Ok(mut reply) => {
                    // Several peripheral reads answer "error action type (-3)"
                    // unless asked with an explicit {"action":"get"}. Retry
                    // those once — "get" is read-only.
                    let already_get = r.data.get("action").and_then(Value::as_str) == Some("get");
                    if reply.code == Some(-3) && r.path.contains("/peripheral/param") && !already_get {
                        let mut data = r.data.clone();
                        data.insert("action".into(), "get".into());
                        if let Ok(retry) = conn.ask("GET", &r.path, &r.params, &data, 4).await {
                            if retry.code == Some(0) {
                                reply = retry;
                            }
                        }
                    }
                    let mut result = outcome(reply.code, &reply.msg);
                    let mut note = match reply.code {
                        Some(0) | None => String::new(),
                        Some(c) => format!("{} ({c})", reply.msg).trim().to_string(),
                    };
                    // On /peripheral/param, "error action type (-3)" means this
                    // model has no readable state for that peripheral (it isn't
                    // fitted, or it's a control-only part). Show that as "not on
                    // this machine" rather than an error, like a 404 or code 10.
                    if reply.code == Some(-3) && r.path.contains("/peripheral/param") {
                        result = "no";
                        note = format!("not fitted or not readable on this machine ({note})");
                    }
                    let row = json!({
                        "group": r.group, "label": r.label, "path": r.detail(), "known": known(r),
                        "origin": self.catalog.origin(&r.sets), "result": result, "note": note,
                        "data": if result == "yes" { share::tidy(reply.data) } else { Value::Null },
                    });
                    lock(&self.state).reads.push(row);
                }
            }
            sleep(Duration::from_millis(80)).await;
        }
        let mut s = lock(&self.state);
        s.scanning = false;
        match stopped {
            Some(e) => s.message = e,
            None => {
                s.scanned_at = now_ms();
                let levels = share::ink_levels(&s.reads);
                if !levels.is_empty() {
                    let mut h = lock(&self.history);
                    h.push(json!({"at": s.scanned_at, "values": Value::Object(levels)}));
                    let over = h.len().saturating_sub(300);
                    h.drain(..over);
                }
            }
        }
    }

    /// Reads the buzzer setting, writes the SAME value back, reads it again.
    pub async fn write_test(self: Arc<Self>) {
        let Some(conn) = self.idle_conn().await else { return };
        let (mode, platform) = {
            let s = lock(&self.state);
            (s.mode.clone(), s.model.as_ref().map(|m| m.sets.iter().any(|x| x == "platform")))
        };
        let Some(platform) = platform else {
            return self.say("The write test only runs on machines this app recognises");
        };
        if !matches!(mode.to_lowercase().as_str(), "idle" | "p_idle") {
            let mode = if mode.is_empty() { "nothing yet".to_string() } else { mode };
            return self.say(format!("The write test only runs when the machine says it's idle. It says: {mode}"));
        }
        self.say("");
        let (result, note) = match buzzer_test(&conn, platform).await {
            Ok(r) => r,
            Err(e) => ("refused", e),
        };
        lock(&self.state).tests = vec![json!({"name": "Buzzer setting", "result": result, "note": note})];
    }

    // ---- what the page shows

    pub fn view(&self) -> Value {
        let saved: Vec<_> = self
            .saved()
            .iter()
            .map(|(ip, m)| json!({"ip": ip, "name": m["name"].as_str().unwrap_or("xTool machine")}))
            .collect();
        let (finding, found) = lock(&self.found).clone();
        let history = lock(&self.history).clone();
        let alarm = lock(&self.alarm).clone();
        let job = {
            let (j, p) = (lock(&self.job), lock(&self.picture));
            let mine = p.task.as_ref() == Some(&j.task);
            let mut v = j.view(p.total.filter(|_| mine), now_ms());
            v["picture"] = p.image.clone().filter(|_| mine).into();
            v["pictureNote"] = if mine { p.problem.clone() } else { String::new() }.into();
            v["details"] = if mine { p.details.clone() } else { Value::Null };
            v["popupProblem"] = lock(&self.popup_problem).clone().into();
            v
        };
        let mut tokens: Vec<Value> = self.saved().iter()
            .filter_map(|(host, m)| m["token"].as_str().map(|t|
                json!({"host": host, "token": t, "source": m["name"].as_str().unwrap_or("paired by this app")})))
            .collect();
        for t in lock(&self.studio_cache).iter() {
            if !tokens.iter().any(|x| x["token"] == *t) {
                tokens.push(json!({"host": "xTool Studio", "token": t, "source": "from xTool Studio"}));
            }
        }
        let s = lock(&self.state);
        let usb = s.host.parse().is_ok_and(|ip| find::is_usb(ip, &find::networks()));
        let sets = s.model.as_ref().map(|m| &m.sets);
        let firmware_latest = s.model.as_ref().and_then(|m| m.firmware.clone());
        let writes: Vec<_> = self
            .catalog
            .writes
            .iter()
            .filter(|w| sets.is_some_and(|x| shares(x, &w.sets)))
            .map(|w| json!({"label": w.label, "command": w.command, "origin": self.catalog.origin(&w.sets)}))
            .collect();
        json!({
            "phase": s.phase, "message": s.message, "host": s.host, "mode": s.mode, "saved": saved,
            "usb": usb, "finding": finding, "found": found,
            "history": history, "alarm": alarm, "job": job, "tokens": tokens, "firmwareLatest": firmware_latest,
            "model": s.model.as_ref().map(|m| &m.name), "info": s.info, "scanning": s.scanning,
            "machines": self.catalog.machines.iter().map(|m| &m.name).collect::<Vec<_>>(),
            "total": s.total, "scannedAt": s.scanned_at, "reads": s.reads, "tests": s.tests, "writes": writes,
            "pushes": s.pushes.iter().map(|(u, p)| json!({"url": u, "at": p["at"], "value": p["value"]})).collect::<Vec<_>>(),
        })
    }

    pub fn report(&self) -> Value {
        let v = self.view();
        let keep = ["model", "mode", "scannedAt", "info", "reads", "tests", "pushes", "history", "alarm"];
        share::mask(&keep.iter().map(|k| (k.to_string(), v[*k].clone())).collect::<Map<_, _>>().into())
    }
}

/// Read `len` bytes of the open file, starting at `from`.
async fn pull(ws: &mut net::Ws, from: u64, len: u64) -> Result<Vec<u8>, String> {
    ws.send(Message::Binary(camera::file_request(CHANNEL, from, len as u32).into()))
        .await.map_err(|_| "The transfer connection dropped")?;
    let (mut buf, mut acc, mut got) = (vec![0u8; len as usize], Vec::new(), 0u64);
    while got < len {
        match timeout(Duration::from_secs(10), ws.next()).await.map_err(|_| "The download timed out")? {
            Some(Ok(Message::Binary(b))) => acc.extend_from_slice(&b),
            Some(Ok(_)) => continue,
            _ => return Err("The transfer closed early".into()),
        }
        for (off, content) in camera::parse_file_data(&mut acc) {
            let end = off.checked_sub(from).map(|o| (o, o + content.len() as u64));
            if let Some((start, end)) = end.filter(|(_, e)| *e <= len) {
                buf[start as usize..end as usize].copy_from_slice(&content);
                got = got.max(end);
            }
        }
    }
    Ok(buf)
}

async fn buzzer_test(conn: &Conn, platform: bool) -> Result<(&'static str, String), String> {
    let path = if platform { "/v1/platform/device/config" } else { "/v1/device/configs" };
    let body = |kv: Value| -> Map<String, Value> {
        let v = match (platform, kv.is_array()) {
            (true, false) => kv,
            (true, true) => json!({ "kv": kv }),
            (false, _) => json!({"alias": "config", "type": "user", "kv": kv}),
        };
        v.as_object().cloned().unwrap_or_default()
    };
    let read = || async {
        let r = conn.ask("GET", path, &Map::new(), &body(json!(["beepEnable"])), 6).await?;
        let v = r.data.get("beepEnable").or_else(|| r.data.pointer("/kv/beepEnable")).cloned();
        Ok::<_, String>(v.filter(|v| v.is_boolean() || v.is_number()))
    };
    let Some(before) = read().await? else {
        return Ok(("skipped", "Couldn't read the current value, so nothing was written".into()));
    };
    let r = conn.ask("PUT", path, &Map::new(), &body(json!({"beepEnable": before})), 6).await?;
    let after = read().await?;
    Ok(match (r.code, after) {
        (_, Some(a)) if a != before => {
            ("check", format!("It was {before} and now reads {a}. Check it in xTool Studio"))
        }
        (Some(0), Some(_)) => ("yes", format!("The machine accepted the write. Value before and after: {before}")),
        (Some(0), None) => ("check", "The write was accepted, but the value couldn't be read back".into()),
        (None, _) => ("silent", "The machine didn't answer the write".into()),
        (Some(c), _) => ("refused", format!("The machine answered: {} ({c})", r.msg)),
    })
}

/// A random UUID (version 4).
pub fn random_id() -> String {
    let mut b = [0u8; 16];
    getrandom::fill(&mut b).expect("the system's random source is unavailable");
    b[6] = b[6] & 0x0F | 0x40;
    b[8] = b[8] & 0x3F | 0x80;
    let h: String = b.iter().map(|x| format!("{x:02x}")).collect();
    format!("{}-{}-{}-{}-{}", &h[..8], &h[8..12], &h[12..16], &h[16..20], &h[20..])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sign_in_answers() {
        let wait = json!({"authState": "WAITING_BUTTON_CONFIRM"});
        assert_eq!(read_sign_in(Some(406), "need button confirm", &wait), SignIn::PressButton);
        assert_eq!(read_sign_in(Some(0), "", &wait), SignIn::PressButton);
        assert_eq!(read_sign_in(Some(0), "ok", &json!({"authState": "TOKEN_AUTHORIZED"})), SignIn::Ready);
        assert_eq!(read_sign_in(Some(0), "ok", &Value::Null), SignIn::Ready);
        assert!(matches!(read_sign_in(Some(0), "", &json!({"authState": "DENIED"})), SignIn::Refused(_)));
        assert!(matches!(read_sign_in(None, "", &Value::Null), SignIn::Refused(_)));
    }

    #[test]
    fn read_outcomes() {
        assert_eq!(outcome(Some(0), "ok"), "yes");
        assert_eq!(outcome(Some(404), "API not found"), "no");
        assert_eq!(outcome(Some(10), "device not support"), "no");
        assert_eq!(outcome(Some(-3), "error action type !"), "refused");
        assert_eq!(outcome(None, ""), "silent");
    }

    #[test]
    fn busy_states() {
        for m in ["WorkPlay", "Busy", "P_WORKING", "P_ONLINE_READY_WORK", "SecureConfirm", "P_UPGRADE", "P_MEASURE"] {
            assert!(is_busy(m), "{m}");
        }
        for m in ["Idle", "P_IDLE", "Sleep", "P_SLEEP", "P_FINISH", "P_WORK_DONE", ""] {
            assert!(!is_busy(m), "{m}");
        }
    }

    #[test]
    fn status_messages_in_both_styles() {
        let x1 = json!({"method": "REPORT", "data": {"/v1/platform/device/state": {"mode": "Idle"}}});
        assert_eq!(mode_in(&pushed(&x1)[0].1).as_deref(), Some("Idle"));
        let f2 = json!({"url": "/work/mode", "data": {"type": "MODE_CHANGE", "info": {"mode": "P_WORKING"}}});
        assert_eq!(pushed(&f2)[0].0, "/work/mode");
        assert_eq!(mode_in(&pushed(&f2)[0].1).as_deref(), Some("P_WORKING"));
        assert_eq!(mode_in(&json!({"curMode": {"mode": "Work", "subMode": "workPause"}})).as_deref(), Some("workPause"));
    }

    #[test]
    fn ids_are_uuids() {
        let id = random_id();
        assert_eq!((id.len(), &id[14..15]), (36, "4"));
        assert_ne!(id, random_id());
    }
}
