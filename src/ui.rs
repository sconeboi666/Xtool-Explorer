//! The app's window, drawn with GPUI Kit. There's no web page and nothing listens on
//! the network: the screens read `App::view()` and call the same functions directly.
use crate::machine::App as Machine;
use crate::{find, grid::{self, Setting}, report};
use gpui_kit::assets::IconName;
use gpui_kit::component::{
    alert::Alert,
    button::{Button, ButtonVariant, ButtonVariants as _},
    checkbox::Checkbox,
    h_flex,
    input::{Input, InputEvent, InputState},
    notification::Notification,
    progress::Progress,
    scroll::ScrollableElement as _,
    select::{SearchableVec, Select, SelectEvent, SelectState},
    sidebar::{Sidebar, SidebarMenu, SidebarMenuItem},
    v_flex, ActiveTheme as _, Disableable as _, StyledExt as _, Icon, IndexPath, Sizable as _, Theme, ThemeRegistry,
    TitleBar, WindowExt as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::future::Future;
use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::runtime::Handle;

mod materials;

const NAME: &str = "xTool Explorer";
/// The one look the window has, and the file it's in.
const THEME: (&str, &str) = ("Tokyo Moon", include_str!("themes/tokyonight.json"));
/// Quick searches on the Tools screen: the button, and the words it looks for.
const CHIPS: &[(&str, &str)] = &[
    ("Ink", "ink toner cartridge"),
    ("Serials", "sn serial"),
    ("Temperature", "temp tmp temperature"),
    ("Firmware", "firmware version"),
    ("Counters", "count time worktime total"),
];
/// The boxes on the Test grid screen. From GRID_OWN on, each laser has its own numbers for engraving and cutting.
/// Each setting has three: the value when it stays the same, then the first and last when it's tested.
const GRID: [&str; 26] = [
    "Material name", "Columns", "Rows",
    "Lettering power", "Lettering speed", "Cut-out power", "Cut-out speed", "Cut-out passes",
    "Power", "Power from", "Power to",
    "Speed", "Speed from", "Speed to",
    "Passes", "Passes from", "Passes to",
    "Frequency", "Frequency from", "Frequency to",
    "Lines per cm", "Lines per cm from", "Lines per cm to",
    "Air assist",
    "Logo power", "Logo speed",
];
const GRID_OWN: usize = 3;
const GRID_SETTINGS: usize = 8;
const GRID_AIR: usize = 23;
const GRID_LOGO: usize = 24;
const HELP: &[(&str, &str)] = &[
    ("Can\u{2019}t connect, or stuck on \u{201c}Connecting\u{2026}\u{201d}", "Close xTool Studio first. The machine allows only one control connection at a time, so if Studio holds it, this app can\u{2019}t get in. Check the machine is on and awake (tap its screen), and that this PC is on the same network or joined by USB. If you typed an IP address, double-check it, or use Find machines. A firewall can also block it, so allow the app on your local network."),
    ("\u{201c}Press the button\u{201d} and pairing", "The first time a new computer connects over the network, the machine wants you to press its button within about 15 seconds. That\u{2019}s a safety feature. To skip it, this app reuses the pairing token xTool Studio already saved on this PC: make sure Studio has connected to this machine at least once, then close Studio and connect here. Over USB, pairing needs no button."),
    ("\u{201c}No token\u{201d}, or can\u{2019}t reuse Studio\u{2019}s pairing", "The app looks in %APPDATA% for xTool Studio and xTool Creative Space. If you\u{2019}ve never paired this machine in Studio on this PC, there\u{2019}s nothing to reuse, so use the button once. Close Studio before connecting, because while it\u{2019}s open it locks the files the token is in."),
    ("Scan shows lots of \u{201c}refused\u{201d} or \u{201c}not on this machine\u{201d}", "That\u{2019}s normal. The app tries commands listed for many models, and your machine only answers the ones it has. Tick the boxes on the Dashboard to see them."),
    ("Camera photo won\u{2019}t load", "The F2 Ultra UV has no live video (xTool disabled it in the firmware), so only still photos work. The machine must be connected and idle. Try again after a scan."),
    ("G-code pull finds nothing", "Expected on the F2 Ultra UV. It keeps the job as tmp.xf, not tmp.gcode. The Live screen reads the picture and time from that file."),
    ("No job picture on the Live screen", "The picture is fetched when a job is loaded and waiting for the button, or after it ends. If you connect while a job is already running, the app leaves the machine alone until you press Get picture now. X1 job pictures aren\u{2019}t supported yet."),
    ("No Windows pop-ups", "Press Test pop-up on the Live screen. If nothing shows, open Windows Settings, then System, then Notifications. Check that notifications are on, Do not disturb is off, and Windows PowerShell is allowed (Windows shows the pop-ups under that name). The app must stay open and connected. Minimising it is fine."),
    ("Time left looks wrong", "It\u{2019}s xTool Studio\u{2019}s own estimate minus the time spent so far, the same sum the machine\u{2019}s screen shows. Studio\u{2019}s estimate can be a little off."),
    ("Autofocus does nothing, or \u{201c}machine is busy\u{201d}", "Autofocus only runs when the machine is idle, not during a job, framing or another focus. Wait for it to finish and try again. Keep the lid closed and the bed clear, because the head moves. Use Stop to cancel a focus in progress."),
    ("How do I use a test grid?", "Fill in the Test grid screen, check the preview, then press Save for xTool Studio and open the file from your Downloads folder. In Studio, pick your material, focus, and check the settings of the test shapes, the lettering and the cut-out line (the hole and the tag\u{2019}s edge). Studio should run the lettering first, then any scored logos, then the cells, then the cut-out line. Use its Preview button to check. Never cut or engrave PVC or vinyl, because the fumes are toxic, and stay with the machine."),
    ("What should I compare in a test grid?", "Start with power and speed. Once those look right, keep them the same and compare lines per cm (how close together the engraved lines are) or frequency (how many laser pulses there are each second). More lines per cm take longer and put more heat into the material. Lines per cm is only for engraving."),
    ("Where are my materials kept?", "In a folder called xTool Explorer inside your user folder, away from the app itself. Replacing or rebuilding the app doesn\u{2019}t touch it. On the Materials screen, press Open folder to see it, and Back up to save everything as one file. Keep that file somewhere other than this PC."),
    ("How do I get a result into xTool Studio?", "On the Materials screen, press Export beside a result, or tick several and press Export ticked. Each result is its own .mxs file in Downloads. In Studio, open Materials and press Import. Importing the same result again updates it rather than adding a second one. Check the settings in Studio before you use them."),
    ("Is this safe?", "The app only reads, except for three things it does only when you click: wake or sleep the screen, the safe write test (which writes a value back unchanged), and autofocus. It never fires the laser or moves anything by itself. A test grid is only a file, which you start yourself in Studio. Your pairing token and serial are shown on screen for debugging, but never go into a saved report, spreadsheet or materials backup."),
];

#[derive(Clone, Copy, PartialEq)]
enum Page {
    Live,
    Dashboard,
    Camera,
    Grid,
    Materials,
    Tools,
    Help,
}

struct Kept {
    at: u64,
    model: String,
    fields: BTreeMap<(String, String), (String, String)>,
}

/// One value the machine reported, and where it came from.
struct Field {
    name: String,
    value: String,
    label: String,
    path: String,
}

pub struct Ui {
    app: Arc<Machine>,
    rt: Handle,
    view: Value,
    page: Page,
    ip: Entity<InputState>,
    token: Entity<InputState>,
    query: Entity<InputState>,
    chip: Option<usize>,
    scan_as: Entity<SelectState<Vec<SharedString>>>,
    lens: Entity<SelectState<Vec<SharedString>>>,
    /// Short results shown beside a button, by the button's name.
    notes: HashMap<&'static str, String>,
    job_picture: Option<(String, Arc<Image>)>,
    photo: Option<Arc<Image>>,
    camera_live: bool,
    camera_busy: bool,
    fetching: bool,
    open: HashSet<String>,
    show_no: bool,
    show_refused: bool,
    gcode: String,
    tokens: Vec<String>,
    kept: Option<Kept>,
    title: String,
    grid: Vec<Entity<InputState>>,
    grid_cut: bool,
    /// Which of grid::SOURCES the tag is for, and whether that was picked by hand.
    grid_source: usize,
    grid_picked: bool,
    /// For each laser, engraving and then cutting: what's typed, and what changes across and down.
    grid_typed: Vec<[Vec<String>; 2]>,
    grid_axes: Vec<[[Setting; 2]; 2]>,
    grid_machine: Entity<SelectState<SearchableVec<SharedString>>>,
    /// What the preview was last made from.
    grid_spec: Option<grid::Spec>,
    grid_tag: Result<(grid::Tag, Arc<Image>), String>,
    materials: materials::Materials,
    _subs: Vec<Subscription>,
}

fn s(v: &Value) -> &str {
    v.as_str().unwrap_or("")
}

fn rows(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}

/// 754 seconds becomes "12:34".
fn clock(v: &Value) -> String {
    let Some(t) = v.as_u64() else { return "\u{2014}".into() };
    if t >= 3600 { format!("{}:{:02}:{:02}", t / 3600, t / 60 % 60, t % 60) } else { format!("{}:{:02}", t / 60, t % 60) }
}

fn at_time(ms: i64) -> String {
    use chrono::TimeZone;
    chrono::Local.timestamp_millis_opt(ms).single().map(|t| t.format("%H:%M").to_string()).unwrap_or_default()
}

fn unbase64(text: &str) -> Option<Vec<u8>> {
    let (mut out, mut acc, mut bits) = (Vec::with_capacity(text.len() * 3 / 4), 0u32, 0);
    for c in text.bytes().filter(|c| *c != b'=') {
        let v = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/".iter().position(|x| *x == c)?;
        acc = acc << 6 | v as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    Some(out)
}

/// The app's own functions hand pictures over as `data:image/jpeg;base64,...`.
fn picture(url: &str) -> Option<Arc<Image>> {
    let bytes = unbase64(url.split_once("base64,")?.1)?;
    let format = if bytes.starts_with(b"\x89PNG") { ImageFormat::Png } else { ImageFormat::Jpeg };
    Some(Arc::new(Image::from_bytes(format, bytes)))
}

/// Save into the Downloads folder, without replacing anything that's there.
fn save(name: &str, bytes: &[u8]) -> Result<PathBuf, String> {
    save_in(&materials::downloads()?, name, bytes)
}

fn save_in(dir: &Path, name: &str, bytes: &[u8]) -> Result<PathBuf, String> {
    // The machine names some of these files, so keep only a plain file name.
    let name: String = name.chars().map(|c| if c.is_alphanumeric() || " ._-".contains(c) { c } else { '-' }).collect();
    let (stem, ext) = name.rsplit_once('.').unwrap_or((&name, "txt"));
    for n in 1..1000 {
        let path = dir.join(if n == 1 { format!("{stem}.{ext}") } else { format!("{stem} ({n}).{ext}") });
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut f) => {
                std::io::Write::write_all(&mut f, bytes).map_err(|e| format!("Couldn't save the file: {e}"))?;
                return Ok(path);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("Couldn't save the file: {e}")),
        }
    }
    Err("There are too many files with that name".into())
}

/// Every single value in the scan and the live messages.
fn fields(view: &Value, pushes: bool) -> Vec<Field> {
    fn walk(v: &Value, trail: String, label: &str, path: &str, out: &mut Vec<Field>) {
        let join = |k: &str| if trail.is_empty() { k.to_string() } else { format!("{trail} \u{203a} {k}") };
        match v {
            Value::Object(o) if !o.is_empty() => o.iter().for_each(|(k, x)| walk(x, join(k), label, path, out)),
            Value::Array(a) if !a.is_empty() => {
                a.iter().enumerate().for_each(|(i, x)| walk(x, join(&i.to_string()), label, path, out))
            }
            _ => out.push(Field {
                name: if trail.is_empty() { "answer".into() } else { trail },
                value: v.as_str().map_or_else(|| v.to_string(), str::to_string),
                label: label.into(),
                path: path.into(),
            }),
        }
    }
    let mut out = Vec::new();
    for r in rows(&view["reads"]).iter().filter(|r| r["result"] == "yes") {
        walk(&r["data"], String::new(), s(&r["label"]), s(&r["path"]), &mut out);
    }
    for p in rows(&view["pushes"]).iter().filter(|_| pushes) {
        walk(&p["value"], String::new(), "Live message", s(&p["url"]), &mut out);
    }
    out
}

fn words(text: &str) -> Vec<String> {
    let (mut spaced, mut last) = (String::new(), ' ');
    for c in text.chars() {
        if c.is_ascii_uppercase() && last.is_ascii_lowercase() {
            spaced.push(' ');
        }
        spaced.push(c.to_ascii_lowercase());
        last = c;
    }
    spaced.split(|c: char| !c.is_ascii_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_string).collect()
}

/// Typed words must all match. A quick search needs any one of its words.
fn matches(f: &Field, query: &str, any: bool) -> bool {
    let hay = words(&format!("{} {} {} {}", f.label, f.path, f.name, f.value));
    let mut terms = words(query).into_iter();
    let hit = |t: String| hay.iter().any(|h| h.starts_with(&t));
    if any { terms.any(hit) } else { terms.all(hit) }
}

fn machines() -> Vec<SharedString> {
    let mut all: Vec<SharedString> = grid::SOURCES.iter().map(|x| x.machine.clone().into()).collect();
    all.dedup();
    all
}

impl Ui {
    fn new(app: Arc<Machine>, rt: Handle, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let field = |hint: &'static str, window: &mut Window, cx: &mut Context<Self>| {
            cx.new(|cx| InputState::new(window, cx).placeholder(hint))
        };
        let ip = field("192.168.1.50", window, cx);
        let token = field("Pairing token (optional)", window, cx);
        let query = field("Search every value", window, cx);
        let view = app.view();
        let mut sets: Vec<SharedString> = vec!["Detected machine".into()];
        sets.extend(rows(&view["machines"]).iter().map(|m| s(m).to_string().into()));
        sets.push("Try everything".into());
        let scan_as = cx.new(|cx| SelectState::new(sets, Some(IndexPath::default()), window, cx));
        let lens = cx.new(|cx| {
            SelectState::new(vec!["Main camera".into(), "Close-up camera".into()], Some(IndexPath::default()), window, cx)
        });
        let first = ["", "6", "6"].map(String::from).into_iter().chain(grid::SOURCES[0].start[0].iter().map(u32::to_string));
        let boxes: Vec<_> = GRID.iter().zip(first).map(|(name, start)| cx.new(|cx| {
            InputState::new(window, cx).placeholder(if name.starts_with("Material") { "Such as birch ply 3 mm" } else { "" }).default_value(start)
        })).collect();
        let grid_machine = cx.new(|cx| SelectState::new(SearchableVec::new(machines()), Some(IndexPath::default()), window, cx).searchable(true));
        let mut subs = vec![
            cx.subscribe_in(&grid_machine, window, |this, _, event: &SelectEvent<SearchableVec<SharedString>>, window, cx| {
                let SelectEvent::Confirm(Some(name)) = event else { return };
                this.grid_picked = true;
                let Some(i) = grid::SOURCES.iter().position(|x| x.machine == name.as_ref()) else { return };
                if grid::SOURCES[this.grid_source].machine != name.as_ref() {
                    this.grid_switch(i, this.grid_cut, window, cx);
                }
            }),
            cx.subscribe_in(&query, window, |this, _, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::Change) {
                    this.chip = None;
                    cx.notify();
                }
            }),
            cx.subscribe_in(&ip, window, Self::enter_connects),
            cx.subscribe_in(&token, window, Self::enter_connects),
        ];
        subs.extend(boxes.iter().map(|b| cx.subscribe_in(b, window, |this, _, event: &InputEvent, window, cx| {
            if matches!(event, InputEvent::Change) {
                this.draw_grid(window, cx);
            }
        })));
        let (materials, more) = materials::Materials::new(window, cx);
        subs.extend(more);
        // The machine talks in the background. Pick up what's new twice a second.
        cx.spawn_in(window, async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_millis(500)).await;
            if this.update_in(cx, |this, window, cx| this.refresh(window, cx)).is_err() {
                break;
            }
        })
        .detach();
        let mut this = Self {
            app, rt, view, page: Page::Live, ip, token, query, chip: None, scan_as, lens,
            notes: HashMap::new(), job_picture: None, photo: None, camera_live: false,
            camera_busy: false, fetching: false, open: HashSet::new(), show_no: false, show_refused: false,
            gcode: String::new(), tokens: Vec::new(), kept: None, title: NAME.into(), grid: boxes, grid_cut: false,
            grid_source: 0, grid_picked: false,
            grid_typed: grid::SOURCES.iter().map(|l| l.start.each_ref().map(|m| m.iter().map(u32::to_string).collect())).collect(),
            grid_axes: vec![[[Setting::Power, Setting::Speed]; 2]; grid::SOURCES.len()], grid_machine, grid_tag: Err(String::new()), grid_spec: None, materials, _subs: subs,
        };
        this.recall_last(window, cx);
        this.draw_grid(window, cx);
        this
    }

    fn refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.keep_grid(cx);
        let view = self.app.view();
        if view == self.view {
            return;
        }
        self.view = view;
        let url = s(&self.view["job"]["picture"]);
        if self.job_picture.as_ref().map_or("", |(u, _)| u) != url {
            self.job_picture = picture(url).map(|p| (url.to_string(), p));
        }
        if !self.on() {
            self.camera_live = false;
        }
        let job = &self.view["job"];
        // Until someone picks a laser by hand, the test grid follows the connected machine.
        let machine = grid::SOURCES.iter().position(|x| self.on() && x.machine == s(&self.view["model"]));
        let title = match s(&job["phase"]) {
            "running" | "paused" if self.on() && job["percent"].is_number() => format!("{}% \u{b7} {NAME}", job["percent"]),
            "done" if self.on() => format!("Finished \u{b7} {NAME}"),
            _ => NAME.into(),
        };
        if title != self.title {
            window.set_window_title(&title);
            self.title = title;
        }
        if let Some(i) = machine.filter(|i| !self.grid_picked && grid::SOURCES[*i].machine != grid::SOURCES[self.grid_source].machine) {
            self.grid_switch(i, self.grid_cut, window, cx);
            let name = SharedString::from(grid::SOURCES[i].machine.clone());
            self.grid_machine.update(cx, |m, cx| m.set_selected_value(&name, window, cx));
        }
        cx.notify();
    }

    fn on(&self) -> bool {
        self.view["phase"] == "on"
    }

    fn scanning(&self) -> bool {
        self.view["scanning"] == true
    }

    /// Run something that talks to the machine, then deal with its result here.
    fn go<T: Send + 'static>(
        &self, window: &Window, cx: &mut Context<Self>, work: impl Future<Output = T> + Send + 'static,
        done: impl FnOnce(&mut Self, T, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let task = self.rt.spawn(work);
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(result) = task.await {
                let _ = this.update_in(cx, |this, window, cx| {
                    done(this, result, window, cx);
                    this.refresh(window, cx);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn note(&mut self, name: &'static str, text: impl Into<String>) {
        self.notes.insert(name, text.into());
    }

    /// Ask first. Only the named button carries on; Cancel and Esc do nothing.
    fn ask(
        &self, title: &'static str, text: &'static str, yes: &'static str, window: &mut Window, cx: &mut Context<Self>,
        then: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let (this, then) = (cx.entity().downgrade(), std::rc::Rc::new(then));
        window.open_alert_dialog(cx, move |alert, _, _| {
            let (this, then) = (this.clone(), then.clone());
            // A plain style keeps the keyboard on Cancel to begin with.
            alert.title(title).description(text).confirm().ok_text(yes).ok_variant(ButtonVariant::Danger)
                .on_ok(move |_, window, cx| {
                    let _ = this.update(cx, |this, cx| then(this, window, cx));
                    true
                })
        });
    }

    fn enter_connects(&mut self, _: &Entity<InputState>, event: &InputEvent, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(event, InputEvent::PressEnter { .. }) {
            self.connect_typed(window, cx);
        }
    }

    fn connect_typed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.view["phase"] != "off" {
            return;
        }
        let (ip, token) = (self.ip.read(cx).value().trim().to_string(), self.token.read(cx).value().trim().to_string());
        self.connect(&ip, Some(token).filter(|t| !t.is_empty()), window, cx);
    }

    fn connect(&mut self, ip: &str, token: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let ip = match ip.parse::<Ipv4Addr>() {
            Ok(ip) => find::check(ip, &find::networks()).map(|()| ip),
            Err(_) => Err("Enter the machine\u{2019}s local IP address, such as 192.168.1.50"),
        };
        match ip {
            Ok(ip) => {
                self.rt.spawn(self.app.clone().connect(ip, token));
            }
            Err(e) => window.push_notification(Notification::error(e), cx),
        }
    }

    fn saved(&self, what: &str, result: Result<PathBuf, String>, window: &mut Window, cx: &mut Context<Self>) {
        let note = match result {
            Ok(p) => Notification::success(format!("Saved to {}", p.display())).title(what.to_string()),
            Err(e) => Notification::error(e),
        };
        window.push_notification(note, cx);
    }

    fn save_report(&mut self, kind: &str, window: &mut Window, cx: &mut Context<Self>) {
        // `report()` hides serials, network details and names.
        let r = self.app.report();
        let model: String = r["model"].as_str().unwrap_or("machine").split(|c: char| !c.is_ascii_alphanumeric())
            .filter(|w| !w.is_empty()).collect::<Vec<_>>().join("-");
        let day = chrono::Local::now().format("%Y-%m-%d");
        let body = match kind {
            "html" => report::html(&r),
            // The mark at the start tells Excel the file is UTF-8.
            "csv" => format!("\u{feff}{}", report::csv(&r)),
            _ => serde_json::to_string_pretty(&r).unwrap_or_default(),
        };
        self.saved("Report saved", save(&format!("xtool-{model}-{day}.{kind}"), body.as_bytes()), window, cx);
    }

    fn get_picture(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.fetching = true;
        cx.notify();
        let app = self.app.clone();
        self.go(window, cx, async move { app.fetch_picture().await }, |this, result, window, cx| {
            this.fetching = false;
            if let Err(e) = result {
                window.push_notification(Notification::error(e), cx);
            }
        });
    }

    fn take_photo(&mut self, name: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        if self.camera_busy {
            return;
        }
        self.camera_busy = true;
        let app = self.app.clone();
        self.go(window, cx, async move { app.camera_snapshot(name).await }, move |this, result, window, cx| {
            this.camera_busy = false;
            match result {
                Ok(url) => {
                    this.photo = picture(&url);
                    this.note("camera", format!("Updated {}", chrono::Local::now().format("%H:%M:%S")));
                }
                Err(e) => {
                    this.camera_live = false;
                    this.note("camera", e);
                }
            }
            if this.camera_live {
                cx.spawn_in(window, async move |this, cx| {
                    cx.background_executor().timer(Duration::from_millis(900)).await;
                    let _ = this.update_in(cx, |this, window, cx| {
                        if this.camera_live {
                            let name = this.lens_name(cx);
                            this.take_photo(name, window, cx);
                        }
                    });
                })
                .detach();
            }
        });
        cx.notify();
    }

    fn lens_name(&self, cx: &App) -> &'static str {
        if self.lens.read(cx).selected_index(cx).is_some_and(|i| i.row == 1) { "deep" } else { "main" }
    }

    fn pull_gcode(&mut self, which: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        self.note("gcode", "Fetching\u{2026}");
        self.gcode.clear();
        let app = self.app.clone();
        self.go(window, cx, async move { app.download_gcode(which).await }, |this, result, window, cx| match result {
            Ok(v) => {
                this.note("gcode", format!("{}: {} lines, {} bytes", s(&v["name"]), v["lines"], v["bytes"]));
                this.gcode = s(&v["gcode"]).lines().take(80).collect::<Vec<_>>().join("\n");
                this.saved("G-code saved", save(s(&v["name"]), s(&v["gcode"]).as_bytes()), window, cx);
            }
            Err(e) => this.note("gcode", e),
        });
        cx.notify();
    }

    fn pull_log(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.note("log", "Fetching\u{2026}");
        let app = self.app.clone();
        self.go(window, cx, async move { app.download_log().await }, |this, result, window, cx| match result {
            Ok(v) => {
                this.note("log", format!("{} ({} bytes)", s(&v["name"]), v["bytes"]));
                let bytes = unbase64(s(&v["base64"])).unwrap_or_default();
                this.saved("Machine log saved", save(s(&v["name"]), &bytes), window, cx);
            }
            Err(e) => this.note("log", e),
        });
        cx.notify();
    }

    fn screen(&mut self, action: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        let app = self.app.clone();
        self.go(window, cx, async move { app.display_control(action).await }, move |this, result, _, _| {
            this.note("screen", result.map_or_else(|e| e, |()| format!("Screen told to {action}")))
        });
    }

    fn autofocus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.note("focus", "Focusing\u{2026}");
        let app = self.app.clone();
        self.go(window, cx, async move { app.autofocus().await }, |this, result, _, _| {
            this.note("focus", result.map_or_else(|e| e, |()| "Started. The machine is measuring and will return to idle.".into()))
        });
    }

    fn scan(&mut self, cx: &mut Context<Self>) {
        let row = self.scan_as.read(cx).selected_index(cx).map_or(0, |i| i.row);
        let machines = rows(&self.view["machines"]);
        let sets = row.checked_sub(1).and_then(|i| machines.get(i)).and_then(|n| self.app.machine_sets(s(n)));
        self.rt.spawn(self.app.clone().scan(row == machines.len() + 1, sets));
    }

    /// Work the tag out again from what's typed.
    fn draw_grid(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.materials.grid_changed = true;
        let text: Vec<String> = self.grid.iter().map(|b| b.read(cx).value().trim().to_string()).collect();
        let n = |i: usize| text[i].parse::<u32>().map_err(|_| format!("{} needs a whole number", GRID[i]));
        let spec = || -> Result<grid::Spec, String> {
            let [across, down] = self.grid_axes[self.grid_source][usize::from(self.grid_cut)];
            let source = &grid::SOURCES[self.grid_source];
            let shown = source.settings(self.grid_cut);
            let at = |x: Setting| GRID_SETTINGS + x as usize * 3;
            let axis = |x: Setting| Ok::<_, String>(grid::Axis { setting: x, range: (n(at(x) + 1)?, n(at(x) + 2)?) });
            // A box that isn't on show can't be put right, so it isn't checked.
            let same = |x: Setting| {
                if x == across || x == down || !shown.contains(&x) { Ok(source.start[usize::from(self.grid_cut)][at(x) - GRID_OWN]) } else { n(at(x)) }
            };
            Ok(grid::Spec {
                source,
                cut: self.grid_cut, material: text[0].clone(), across: axis(across)?, down: axis(down)?, columns: n(1)?, rows: n(2)?,
                fixed: grid::Laser {
                    power: same(Setting::Power)?, speed: same(Setting::Speed)?, passes: same(Setting::Passes)?,
                    frequency: same(Setting::Frequency)?, lines: same(Setting::Lines)?,
                    air: if source.air.is_some() { n(GRID_AIR)? } else { 0 },
                },
                labels: grid::Laser::plain(source, false, n(3)?, n(4)?, 1),
                logo: if self.grid_cut { grid::Laser::plain(source, false, n(GRID_LOGO)?, n(GRID_LOGO + 1)?, 1) } else { grid::Laser::plain(source, false, 1, 1, 1) },
                outline: grid::Laser::plain(source, true, n(5)?, n(6)?, n(7)?),
            })
        };
        let spec = spec();
        // Changing the laser fills many boxes at once, and each one asks for a new picture.
        if spec.is_ok() && self.grid_spec.as_ref() == spec.as_ref().ok() {
            return;
        }
        self.grid_spec = spec.as_ref().ok().cloned();
        let new = spec.and_then(grid::Tag::new)
            .and_then(|tag| tag.picture(10.).map(|png| (tag, Arc::new(Image::from_bytes(ImageFormat::Png, png)))));
        if let Ok((_, old)) = std::mem::replace(&mut self.grid_tag, new) {
            // Each key press makes a new picture, so let go of the last one.
            if let Some(drawn) = old.clone().get_render_image(window, cx) {
                let _ = window.drop_image(drawn);
            }
            old.remove_asset(cx);
        }
        cx.notify();
    }

    /// Change the laser or the job, and bring back what was last typed for it.
    fn grid_switch(&mut self, source: usize, cut: bool, window: &mut Window, cx: &mut Context<Self>) {
        let typed = self.grid[GRID_OWN..].iter().map(|b| b.read(cx).value().to_string()).collect();
        self.grid_typed[self.grid_source][usize::from(self.grid_cut)] = typed;
        self.grid_show(source, cut, window, cx);
    }

    fn grid_show(&mut self, source: usize, cut: bool, window: &mut Window, cx: &mut Context<Self>) {
        let cut = cut && grid::SOURCES[source].cuts;
        (self.grid_source, self.grid_cut) = (source, cut);
        for (i, text) in self.grid_typed[source][usize::from(cut)].clone().into_iter().enumerate() {
            self.grid[GRID_OWN + i].update(cx, |b, cx| b.set_value(text, window, cx));
        }
        self.draw_grid(window, cx);
    }

    /// Choose what changes across (0) or down (1). Picking the other side's setting swaps the two.
    fn grid_axis(&mut self, side: usize, setting: Setting, window: &mut Window, cx: &mut Context<Self>) {
        let axes = &mut self.grid_axes[self.grid_source][usize::from(self.grid_cut)];
        if axes[1 - side] == setting {
            axes.swap(0, 1);
        } else {
            axes[side] = setting;
        }
        self.draw_grid(window, cx);
    }

    fn save_grid(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Ok((tag, _)) = &self.grid_tag else { return };
        let result = tag.project().and_then(|bytes| save(&tag.file(), &bytes));
        let kept = if result.is_ok() { self.keep_tag(window, cx) } else { Ok(()) };
        self.saved("Test tag saved", result, window, cx);
        if let Err(e) = kept {
            window.push_notification(Notification::error(format!("The tag is saved, but the app couldn\u{2019}t remember its numbers. {e}")), cx);
        }
    }

    // ---- Pieces the screens share ----

    fn card(&self, title: &'static str, about: &'static str, cx: &Context<Self>) -> Div {
        v_flex().w_full().gap_3().p_4().rounded(cx.theme().radius_lg).border_1().border_color(cx.theme().border)
            .bg(cx.theme().group_box)
            .when(!title.is_empty(), |d| d.child(
                v_flex().gap_1().child(div().font_semibold().child(title))
                    .when(!about.is_empty(), |d| d.child(self.dim(about, cx)))))
    }

    fn dim(&self, text: impl Into<SharedString>, cx: &Context<Self>) -> Div {
        div().text_sm().text_color(cx.theme().muted_foreground).child(text.into())
    }

    fn noted(&self, name: &'static str, cx: &Context<Self>) -> Div {
        self.dim(self.notes.get(name).cloned().unwrap_or_default(), cx).flex_1().min_w(px(120.))
    }

    fn line(&self) -> Div {
        h_flex().w_full().flex_wrap().gap_2()
    }

    /// A row of name and value that can open to show everything the machine sent.
    fn item(&self, key: String, name: &str, sub: String, tag: String, data: Option<&Value>, cx: &Context<Self>) -> AnyElement {
        let open = data.is_some() && self.open.contains(&key);
        let (id, muted) = (key.clone(), cx.theme().muted_foreground);
        v_flex().w_full().border_t_1().border_color(cx.theme().border).child(
            h_flex().id(SharedString::from(key)).w_full().gap_3().py_2().items_start()
                .when(data.is_some(), |d| d
                    .role(Role::Button).aria_label(name.to_string()).aria_expanded(open)
                    .child(Icon::new(if open { IconName::ChevronDown } else { IconName::ChevronRight }).small().text_color(muted))
                    .hover(|d| d.bg(cx.theme().list_hover))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !this.open.remove(&id) {
                            this.open.insert(id.clone());
                        }
                        cx.notify();
                    })))
                .child(v_flex().flex_1().min_w_0().child(name.to_string())
                    .child(div().text_xs().text_color(muted).child(sub)))
                .child(div().max_w(relative(0.45)).text_sm().font_medium().child(tag)))
            .when_some(data.filter(|_| open), |d, v| d.child(self.code(serde_json::to_string_pretty(v).unwrap_or_default(), cx)))
            .into_any_element()
    }

    fn code(&self, text: String, cx: &Context<Self>) -> Div {
        v_flex().w_full().p_3().mb_2().rounded(cx.theme().radius).bg(cx.theme().muted).text_xs()
            .font_family(cx.theme().mono_font_family.clone())
            // One element per line, and a limit, so a huge answer can't freeze the window.
            .children(text.lines().take(400).map(|l| div().child(l.to_string())))
    }

    fn table(&self, list: Vec<(String, String)>, cx: &Context<Self>) -> Div {
        v_flex().w_full().children(list.into_iter().map(|(k, v)| {
            h_flex().w_full().gap_4().py_1p5().border_b_1().border_color(cx.theme().border).text_sm().items_start()
                .child(div().w(relative(0.4)).flex_none().text_color(cx.theme().muted_foreground).child(k))
                .child(div().flex_1().min_w_0().child(v))
        }))
    }

    // ---- The screens ----

    fn connect_card(&self, cx: &Context<Self>) -> Div {
        let (phase, finding) = (s(&self.view["phase"]), self.view["finding"] == true);
        let busy = phase != "off";
        let pick = |id: String, label: String, ip: String, old: bool| {
            Button::new(SharedString::from(id)).outline().label(label).disabled(busy || old)
                .on_click(cx.listener(move |this, _, window, cx| this.connect(&ip, None, window, cx)))
        };
        let found = &self.view["found"];
        let nothing = found.as_array().is_some_and(Vec::is_empty) && !finding;
        self.card("Connect to your machine", "Close xTool Studio first. Plug the machine in by USB, or put it on the same network as this computer.", cx)
            .child(self.line()
                .child(Button::new("find").primary().icon(IconName::Search).label("Find machines").loading(finding).disabled(finding || busy)
                    .on_click(cx.listener(|this, _, _, _| { this.rt.spawn(this.app.clone().find()); })))
                .when(nothing, |d| d.child(self.dim("Nothing found. Check the machine is on, or enter its IP address.", cx)))
                .children(rows(found).iter().map(|m| {
                    let (old, ip) = (m["old"] == true, s(&m["ip"]).to_string());
                    let place = if m["usb"] == true { "USB".into() } else { ip.clone() };
                    pick(format!("found-{ip}"), format!("{} \u{b7} {place}{}", s(&m["name"]), if old { " (not supported)" } else { "" }), ip, old)
                })))
            .when(!rows(&self.view["saved"]).is_empty(), |d| d.child(self.line().child(self.dim("Used before", cx))
                .children(rows(&self.view["saved"]).iter().map(|m| {
                    let ip = s(&m["ip"]).to_string();
                    pick(format!("saved-{ip}"), format!("{} \u{b7} {ip}", s(&m["name"])), ip, false)
                }))))
            .child(self.line()
                .child(div().w(px(180.)).child(Input::new(&self.ip).id("ip").aria_label("IP address").disabled(busy)))
                .child(div().flex_1().min_w(px(200.)).child(Input::new(&self.token).id("token").aria_label("Pairing token").disabled(busy)))
                .child(Button::new("connect").label("Connect").disabled(busy)
                    .on_click(cx.listener(|this, _, window, cx| this.connect_typed(window, cx)))))
    }

    fn live(&self, cx: &Context<Self>) -> Div {
        let popups = self.line().child(Button::new("popup").outline().label("Test pop-up")
            .on_click(cx.listener(|this, _, _, cx| {
                let sent = this.app.test_popup();
                this.note("popup", sent.map_or_else(|e| e, |()| "Sent. If you didn\u{2019}t see it, look under \u{201c}No Windows pop-ups\u{201d} in Help.".into()));
                cx.notify();
            })))
            .child(match (self.notes.contains_key("popup"), s(&self.view["job"]["popupProblem"])) {
                (true, _) => self.noted("popup", cx),
                (_, "") => self.dim("A Windows pop-up tells you when a job finishes or an alarm goes off. Minimising the app is fine.", cx).flex_1(),
                (_, problem) => self.dim(problem.to_string(), cx).flex_1(),
            });
        if !self.on() {
            return v_flex().w_full().gap_4().child(self.connect_card(cx)).child(self.card("", "", cx).child(popups));
        }
        let job = &self.view["job"];
        let phase = s(&job["phase"]);
        let active = phase == "running" || phase == "paused";
        let percent = job["percent"].as_f64().filter(|_| active);
        let heading = match phase {
            "none" if !s(&self.view["mode"]).is_empty() => report::mode(s(&self.view["mode"])),
            "none" => "No job running".into(),
            "ready" => "Ready. Press the machine\u{2019}s button to start".into(),
            "framing" => "Framing (outline only)".into(),
            "running" => "Running".into(),
            "paused" => "Paused".into(),
            "done" => "Finished".into(),
            "failed" => "Job failed".into(),
            "stopped" => "Job cancelled".into(),
            _ => "No longer running".to_string(),
        };
        let mut facts: Vec<(&str, String)> = Vec::new();
        if active {
            facts.push(("Time spent", clock(&job["elapsed"])));
            if let Some(left) = job["left"].as_u64() {
                facts.push(("Time left", if left == 0 { "Nearly done".into() } else { clock(&job["left"]) }));
                if left > 0 && phase == "running" {
                    facts.push(("Should finish", at_time(chrono::Local::now().timestamp_millis() + left as i64 * 1000)));
                }
            }
        } else if ["done", "failed", "stopped", "ended"].contains(&phase) {
            if job["elapsed"].as_u64().is_some_and(|t| t > 0) {
                facts.push(("Took", clock(&job["elapsed"])));
            }
            if let Some(t) = job["endedAt"].as_i64().filter(|t| *t > 0) {
                facts.push(("Ended at", at_time(t)));
            }
        }
        if job["total"].is_number() {
            facts.push(("Studio\u{2019}s estimate", clock(&job["total"])));
        }
        let details = &job["details"];
        let light = match s(&details["light"]) { "uv" => "UV laser", other => other }.to_string();
        let caption = [
            if self.job_picture.is_none() { String::new() } else if phase == "none" { "Last job".into() } else { "This job".into() },
            light,
            Some(s(&details["created"])).filter(|c| !c.is_empty()).map(|c| format!("made {c}")).unwrap_or_default(),
        ].into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join(" \u{b7} ");
        let why = match s(&job["pictureNote"]) {
            _ if self.fetching => "Getting the picture\u{2026}",
            "" if active => "The picture isn\u{2019}t fetched while the laser is running",
            "" => "No job picture yet",
            note => note,
        }.to_string();
        let frame = div().size(px(260.)).flex_none().rounded(cx.theme().radius_lg).border_1().border_color(cx.theme().border);
        let shot = match &self.job_picture {
            // Job pictures are dark lines on white, whatever the theme.
            Some((_, p)) => frame.bg(gpui_kit::white()).p_1().child(img(p.clone()).id("job-picture").size_full().object_fit(ObjectFit::Contain)),
            None => frame.bg(cx.theme().muted).flex().items_center().justify_center().p_4().child(self.dim(why, cx).text_center()),
        };
        let busy = ["running", "paused", "framing"].contains(&phase);
        v_flex().w_full().gap_4().child(self.card("", "", cx).child(
            h_flex().w_full().items_start().gap_6().flex_wrap()
                .child(v_flex().w(px(260.)).flex_none().gap_2().child(shot).child(self.dim(caption, cx))
                    .when(self.job_picture.is_none() && !self.fetching, |d| d.child(
                        Button::new("get-picture").outline().small().label("Get picture now")
                            .on_click(cx.listener(move |this, _, window, cx| if busy {
                                this.ask("The machine is busy with a job", "Reading the picture sends no movement or laser commands, but it hasn\u{2019}t been tested during a job, and it makes the machine read the whole job file.",
                                    "Get picture", window, cx, |this, window, cx| this.get_picture(window, cx))
                            } else {
                                this.get_picture(window, cx)
                            })))))
                .child(v_flex().flex_1().min_w(px(280.)).gap_4()
                    .child(div().text_3xl().font_semibold().child(match percent {
                        Some(p) => format!("{heading} \u{b7} {p:.0}%"),
                        None => heading,
                    }))
                    .when_some(percent, |d, p| d.child(Progress::new("job-progress").value(p as f32).large()
                        .when(phase == "paused", |b| b.color(cx.theme().warning))))
                    .child(h_flex().flex_wrap().items_start().gap_x_8().gap_y_4().children(facts.into_iter().map(|(k, v)| {
                        v_flex().gap_1().min_w(px(110.)).child(self.dim(k.to_string(), cx)).child(div().text_xl().font_semibold().child(v))
                    })))
                    .when(active && job["total"].is_null(), |d| d.child(self.dim("The time left isn\u{2019}t known until the job\u{2019}s details have been fetched. They come with the picture.", cx))))))
            .child(self.card("", "", cx).child(popups))
    }

    fn dashboard(&self, cx: &Context<Self>) -> Div {
        let v = &self.view;
        let (scanning, reads) = (self.scanning(), rows(&v["reads"]));
        let works = reads.iter().filter(|r| r["result"] == "yes").count();
        let state = if scanning { format!("Checking {} of {}", reads.len(), v["total"]) }
            else if v["scannedAt"].as_u64().is_some_and(|t| t > 0) { format!("{works} of {} commands work. Scanned {}.", reads.len(), report::when(&v["scannedAt"])) }
            else { String::new() };
        let file = |id: &'static str, label: &'static str, kind: &'static str| {
            Button::new(id).outline().label(label).disabled(reads.is_empty() || scanning)
                .on_click(cx.listener(move |this, _, window, cx| this.save_report(kind, window, cx)))
        };
        let page = v_flex().w_full().gap_4().child(
            self.card("Scan", "Sends read commands only, and may wake the machine. Saved files go to your Downloads folder and hide network details, names and most of each serial number.", cx)
                .child(self.line()
                    .child(div().w(px(240.)).child(Select::new(&self.scan_as).accessibility_label("Command set")))
                    .child(Button::new("scan").primary().icon(IconName::RefreshCw).label("Scan").loading(scanning).disabled(!self.on() || scanning)
                        .on_click(cx.listener(|this, _, _, cx| this.scan(cx))))
                    .child(file("save-html", "Save dashboard", "html"))
                    .child(file("save-csv", "Save spreadsheet", "csv"))
                    .child(file("save-json", "Save full report", "json")))
                .when(scanning, |d| d.child(Progress::new("scan-progress")
                    .value(reads.len() as f32 * 100. / v["total"].as_f64().unwrap_or(1.).max(1.) as f32)))
                .when(!state.is_empty(), |d| d.child(self.dim(state, cx))));
        if !self.on() {
            return page.child(self.dim("Connect to a machine on the Live screen, then press Scan.", cx));
        }
        if scanning || reads.is_empty() {
            return page;
        }
        let tiles = h_flex().w_full().flex_wrap().items_stretch().gap_3().children(report::overview(v).into_iter().map(|(k, x)| {
            v_flex().min_w(px(150.)).flex_1().p_3().gap_1().rounded(cx.theme().radius_lg).border_1().border_color(cx.theme().border)
                .bg(cx.theme().group_box).child(self.dim(k, cx)).child(div().text_lg().font_semibold().child(x))
        }));
        let (firmware, verdict) = report::firmware(v);
        let settings = report::setting_rows(v);
        let ink: Vec<_> = rows(&v["history"]).iter().rev().map(|h| (report::when(&h["at"]), report::levels(h))).collect();
        let tokens: Vec<_> = rows(&v["tokens"]).iter()
            .map(|t| (format!("{} ({})", s(&t["host"]), s(&t["source"])), s(&t["token"]).to_string())).collect();
        let group = |want: &dyn Fn(&str) -> bool| reads.iter().filter(|r| want(s(&r["result"]))).collect::<Vec<_>>();
        let (no, refused) = (group(&|r| r == "no"), group(&|r| r != "yes" && r != "no"));
        let mut readings = self.card("Readings", "Open a row to see everything the machine sent.", cx)
            .child(self.line().gap_4()
                .when(!no.is_empty(), |d| d.child(Checkbox::new("show-no").label(format!("Show \u{201c}not on this machine\u{201d} ({})", no.len()))
                    .checked(self.show_no).on_change(cx.listener(|this, on, _, cx| { this.show_no = *on; cx.notify() }))))
                .when(!refused.is_empty(), |d| d.child(Checkbox::new("show-refused").label(format!("Show refused and errors ({})", refused.len()))
                    .checked(self.show_refused).on_change(cx.listener(|this, on, _, cx| { this.show_refused = *on; cx.notify() })))));
        let shown = reads.iter().filter(|r| match s(&r["result"]) { "yes" => true, "no" => self.show_no, _ => self.show_refused });
        let mut last = "";
        for r in shown {
            if s(&r["group"]) != last {
                last = s(&r["group"]);
                readings = readings.child(div().text_sm().font_semibold().pt_2().child(last.to_string()));
            }
            let brief = if r["result"] == "yes" {
                report::pairs(&r["data"]).into_iter().take(4).map(|(k, x)| format!("{k}: {x}")).collect::<Vec<_>>().join("  \u{b7}  ")
            } else {
                [s(&r["path"]), s(&r["note"])].iter().filter(|x| !x.is_empty()).copied().collect::<Vec<_>>().join("  \u{b7}  ")
            };
            let data = Some(&r["data"]).filter(|_| r["result"] == "yes");
            readings = readings.child(self.item(format!("read {} {}", s(&r["path"]), s(&r["label"])), s(&r["label"]), brief,
                report::result(s(&r["result"])).into(), data, cx));
        }
        page.child(tiles)
            .when(!firmware.is_empty(), |d| d.child(self.card("Firmware", "", cx)
                .when_some(verdict, |d, t| d.child(self.dim(t, cx))).child(self.table(firmware, cx))))
            .when(!settings.is_empty(), |d| d.child(self.card("Settings", "", cx).child(self.table(settings, cx))))
            .when(!ink.is_empty(), |d| d.child(self.card("Ink over time", "", cx).child(self.table(ink, cx))))
            .child(readings)
            .when(!tokens.is_empty(), |d| d.child(self.card("Pairing tokens", "These let this computer reconnect without the machine\u{2019}s button. They\u{2019}re only shown here, and never go into a saved file.", cx)
                .child(self.table(tokens, cx))))
    }

    fn camera(&self, cx: &Context<Self>) -> Div {
        let off = !self.on() || self.camera_busy;
        self.card("Camera", "The F2 Ultra UV has no live video (xTool disabled it in the firmware), so this takes still photos.", cx)
            .child(self.line()
                .child(div().w(px(180.)).child(Select::new(&self.lens).accessibility_label("Camera")))
                .child(Button::new("photo").primary().icon(IconName::Camera).label("Take photo").disabled(off)
                    .on_click(cx.listener(|this, _, window, cx| { let n = this.lens_name(cx); this.take_photo(n, window, cx) })))
                .child(Button::new("flame").outline().label("Last flame alarm photo").disabled(off)
                    .on_click(cx.listener(|this, _, window, cx| this.take_photo("fireRecord", window, cx))))
                .child(Checkbox::new("camera-live").label("Keep taking photos").checked(self.camera_live).disabled(!self.on())
                    .on_change(cx.listener(|this, on, window, cx| {
                        this.camera_live = *on;
                        if *on { let n = this.lens_name(cx); this.take_photo(n, window, cx) }
                        cx.notify();
                    })))
                .child(self.noted("camera", cx)))
            .when_some(self.photo.clone(), |d, p| d.child(img(p).id("camera-photo").w_full().max_h(px(620.)).object_fit(ObjectFit::Contain).rounded(cx.theme().radius)))
    }

    fn grid(&self, cx: &Context<Self>) -> Div {
        let boxed = |i: usize, width: f32| div().w(px(width)).child(Input::new(&self.grid[i]).id(GRID[i]).aria_label(GRID[i]));
        let row = |name: &'static str| h_flex().w_full().flex_wrap().gap_2().child(div().w(px(126.)).flex_none().child(name));
        let mode = |id: &'static str, label: &'static str, cut: bool| {
            Button::new(id).label(label).map(|b| if self.grid_cut == cut { b.primary() } else { b.outline() })
                .on_click(cx.listener(move |this, _, window, cx| this.grid_switch(this.grid_source, cut, window, cx)))
        };
        // One button for each laser the machine can have.
        let source = &grid::SOURCES[self.grid_source];
        let mut lasers = h_flex().flex_1().flex_wrap().gap_1();
        for (i, x) in grid::SOURCES.iter().enumerate().filter(|(_, x)| x.machine == source.machine) {
            lasers = lasers.child(Button::new(format!("grid-laser-{i}")).small().label(x.name.clone()).map(|b| if i == self.grid_source { b.primary() } else { b.outline() })
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.grid_picked = true;
                    this.grid_switch(i, this.grid_cut, window, cx);
                })));
        }
        let axes = self.grid_axes[self.grid_source][usize::from(self.grid_cut)];
        let settings = source.settings(self.grid_cut);
        let pick = |side: usize| {
            let mut d = h_flex().flex_1().flex_wrap().gap_1();
            for x in settings.iter().copied() {
                d = d.child(Button::new(format!("grid-{}-{}", ["across", "down"][side], x as usize)).small().label(x.name())
                    .map(|b| if axes[side] == x { b.primary() } else { b.outline() })
                    .on_click(cx.listener(move |this, _, window, cx| this.grid_axis(side, x, window, cx))));
            }
            d
        };
        let values = settings.iter().map(|&x| {
            let at = GRID_SETTINGS + x as usize * 3;
            let r = row(["Power (%)", "Speed (mm/s)", "Passes", "Frequency (kHz)", "Lines per cm"][x as usize]);
            match axes.iter().position(|a| *a == x) {
                Some(side) => r.child(boxed(at + 1, 70.)).child(self.dim("to", cx)).child(boxed(at + 2, 70.)).child(self.dim(["left to right", "top to bottom"][side], cx)),
                None => r.child(boxed(at, 70.)).child(self.dim("for every shape", cx)),
            }
        }).collect::<Vec<_>>();
        let about = if self.grid_cut {
            "Scores the logo in each cell, then cuts round the cell. The ones that drop out show which settings cut through."
        } else {
            "Filled cells with the logo left bare, to compare how dark, deep and sharp each setting is."
        };
        let form = v_flex().flex_1().min_w(px(380.)).gap_4()
            .child(self.card("Test grid", "Makes a tag to hang by your laser, as a project you open in xTool Studio. This app never starts the laser.", cx)
                .when(!self.materials.tags.is_empty(), |d| d.child(row("Earlier tags").child(div().flex_1().min_w(px(200.)).child(Select::new(&self.materials.tag).accessibility_label("Earlier tags").placeholder("Bring back the numbers from one")))))
                .child(row("Machine").child(div().w(px(240.)).child(Select::new(&self.grid_machine).accessibility_label("Machine"))))
                .child(row("Laser").child(lasers))
                .child(self.line().child(mode("grid-engrave", "Engrave", false)).child(mode("grid-cut", "Cut", true).disabled(!source.cuts)))
                .when(!source.cuts, |d| d.child(self.dim(format!("Studio doesn\u{2019}t let the {} laser cut, so the cut-out line uses the machine\u{2019}s other one.", source.name), cx)))
                .child(self.dim(about, cx))
                .child(row("Material").child(div().flex_1().min_w(px(200.)).child(Input::new(&self.grid[0]).id(GRID[0]).aria_label(GRID[0]))))
                .child(row("Grid size").child(boxed(1, 70.)).child(self.dim("across,", cx)).child(boxed(2, 70.)).child(self.dim("down", cx)))
                .child(row("Change across").child(pick(0)))
                .child(row("Change down").child(pick(1)))
                .children(values)
                .when(source.air.is_some(), |d| d.child(row("Air assist (%)").child(boxed(GRID_AIR, 70.)).child(self.dim("for every shape", cx)))))
            .child(self.card(if self.grid_cut { "Lettering and logos" } else { "Lettering" }, "The writing on the tag, which isn\u{2019}t part of the test. It starts at 1% power, which is too low to mark most materials.", cx)
                .child(row("Lettering").child(boxed(3, 70.)).child(self.dim("% power", cx)).child(boxed(4, 70.)).child(self.dim("mm/s", cx)))
                .when(self.grid_cut, |d| d.child(row("Logo (scored)").child(boxed(GRID_LOGO, 70.)).child(self.dim("% power", cx)).child(boxed(GRID_LOGO + 1, 70.)).child(self.dim("mm/s", cx)))))
            .child(self.card("Cut-out line", "Cuts the hole and round the edge, to free the finished tag. It should run last, and isn\u{2019}t part of the test. It starts at 1% power, so set it to something that cuts through your material.", cx)
                .child(row("Power (%)").child(boxed(5, 70.)))
                .child(row("Speed (mm/s)").child(boxed(6, 70.)))
                .child(row("Passes").child(boxed(7, 70.)))
                .when(source.air.is_some(), |d| d.child(self.dim("This line, the lettering and any logos use the air assist that Studio starts with.", cx))));
        let shot = div().w_full().h(px(480.)).flex().items_center().justify_center();
        let preview = self.card("Preview", "", cx).w(px(420.)).flex_none()
            .child(match &self.grid_tag {
                Ok((_, p)) => shot.child(img(p.clone()).id("grid-preview").size_full().object_fit(ObjectFit::Contain)),
                Err(e) => shot.p_4().rounded(cx.theme().radius_lg).bg(cx.theme().muted).child(div().id("grid-problem").role(Role::Status).aria_label(e.clone()).text_center().child(e.clone())),
            })
            .child(self.dim("The tag is 68 \u{d7} 104 mm. The wood and the shading are only for show. Your material will look different.", cx))
            .child(Button::new("grid-save").primary().icon(IconName::Download).label("Save for xTool Studio").disabled(self.grid_tag.is_err())
                .on_click(cx.listener(|this, _, window, cx| this.save_grid(window, cx))))
            .child(self.dim("Goes to your Downloads folder. In Studio, check every setting, your material and the focus before you start.", cx))
            .child(Button::new("grid-result").outline().label("Save a result")
                .on_click(cx.listener(|this, _, window, cx| this.grid_result(window, cx))))
            .child(self.dim("Once the tag is done, keep the best setting in your materials.", cx));
        h_flex().w_full().items_start().flex_wrap().gap_4().child(form).child(preview)
    }

    fn tools(&self, cx: &Context<Self>) -> Div {
        let (off, scanning) = (!self.on(), self.scanning());
        let typed = self.query.read(cx).value().trim().to_string();
        let query = self.chip.map_or(typed, |i| CHIPS[i].1.into());
        let hits: Vec<Field> = if query.is_empty() { Vec::new() } else {
            fields(&self.view, true).into_iter().filter(|f| matches(f, &query, self.chip.is_some())).collect()
        };
        let row = |f: &Field, i: usize| self.item(format!("hit {i}"), &f.name, format!("{} \u{b7} {}", f.label, f.path), f.value.clone(), None, cx);
        let model = self.view["model"].is_string();
        v_flex().w_full().gap_4()
            .child(self.card("Autofocus", "Runs the machine\u{2019}s own autofocus: it measures the material and sets the focus height itself, then returns to idle. The head moves. Only works when the machine is idle.", cx)
                .child(self.line()
                    .child(Button::new("autofocus").label("Run autofocus\u{2026}").disabled(off || scanning).on_click(cx.listener(|this, _, window, cx| {
                        this.ask("Run autofocus?", "The head will move while the machine measures the material and sets its focus. Keep clear, and make sure the lid is closed.",
                            "Run autofocus", window, cx, |this, window, cx| this.autofocus(window, cx))
                    })))
                    .child(Button::new("stop-focus").outline().label("Stop").disabled(off).on_click(cx.listener(|this, _, window, cx| {
                        let app = this.app.clone();
                        this.go(window, cx, async move { app.autofocus_stop().await }, |this, r, _, _| this.note("focus", r.map_or_else(|e| e, |()| "Stopped.".into())));
                    })))
                    .child(self.noted("focus", cx))))
            .child(self.card("Machine screen", "", cx).child(self.line()
                .child(Button::new("wake").outline().label("Wake screen").disabled(off).on_click(cx.listener(|this, _, w, cx| this.screen("wake", w, cx))))
                .child(Button::new("sleep").outline().label("Sleep screen").disabled(off).on_click(cx.listener(|this, _, w, cx| this.screen("sleep", w, cx))))
                .child(self.noted("screen", cx))))
            .child(self.card("Files on the machine", "Saved to your Downloads folder. The log is what xTool support asks for. The F2 Ultra UV has no plain G-code for the current job, so see its picture on the Live screen instead.", cx)
                .child(self.line()
                    .child(Button::new("log").outline().icon(IconName::Download).label("Machine log").disabled(off).on_click(cx.listener(|this, _, w, cx| this.pull_log(w, cx))))
                    .child(self.noted("log", cx)))
                .child(self.line()
                    .child(Button::new("gcode-job").outline().icon(IconName::Download).label("Current job G-code").disabled(off).on_click(cx.listener(|this, _, w, cx| this.pull_gcode("job", w, cx))))
                    .child(Button::new("gcode-frame").outline().icon(IconName::Download).label("Framing G-code").disabled(off).on_click(cx.listener(|this, _, w, cx| this.pull_gcode("frame", w, cx))))
                    .child(self.noted("gcode", cx)))
                .when(!self.gcode.is_empty(), |d| d.child(self.code(self.gcode.clone(), cx))))
            .child(self.card("Find a value", "Searches every answer from the scan, plus the live messages.", cx)
                .child(self.line().child(div().w(px(260.)).child(Input::new(&self.query).id("query").aria_label("Search")))
                    .children(CHIPS.iter().enumerate().map(|(i, (name, _))| Button::new(*name).ghost().small().label(*name)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.query.update(cx, |q, cx| q.set_value("", window, cx));
                            this.chip = Some(i);
                            cx.notify();
                        })))))
                .when(!query.is_empty() && hits.is_empty(), |d| d.child(self.dim(if self.view["scannedAt"].as_u64().unwrap_or(0) > 0 {
                    "Nothing found. The machine didn\u{2019}t return anything matching." } else { "Nothing found. Scan the machine on the Dashboard first." }, cx)))
                .when(!hits.is_empty(), |d| d.child(v_flex().w_full().children(hits.iter().take(200).enumerate().map(|(i, f)| row(f, i)))))
                .when(hits.len() > 200, |d| d.child(self.dim(format!("Showing the first 200 of {}.", hits.len()), cx))))
            .child(self.compare(cx))
            .child(self.card("Safe write test", "Reads the buzzer setting, writes the same value back, then checks it. Nothing should change.", cx)
                .child(div().child(Button::new("write-test").outline().label("Test writing\u{2026}").disabled(off || scanning || !model).on_click(cx.listener(|this, _, window, cx| {
                    this.ask("Test writing?", "This reads the buzzer setting and writes the same value back to the machine.", "Test writing", window, cx,
                        |this, _, _| { this.rt.spawn(this.app.clone().write_test()); })
                }))))
                .children(rows(&self.view["tests"]).iter().map(|t| self.item(format!("test {}", s(&t["name"])), s(&t["name"]), s(&t["note"]).into(), report::result(s(&t["result"])).into(), None, cx))))
            .child(self.card("What can be written", "This app doesn\u{2019}t send these commands, so they\u{2019}re untested on your machine.", cx)
                .when(rows(&self.view["writes"]).is_empty(), |d| d.child(self.dim("Connect to a recognised machine to see its list.", cx)))
                .child(v_flex().w_full().children(rows(&self.view["writes"]).iter().map(|w| self.item(format!("write {}", s(&w["command"])), s(&w["label"]), s(&w["command"]).into(), format!("Listed for: {}", s(&w["origin"])), None, cx)))))
            .child(self.card("Live messages", "The latest of each message the machine sends by itself.", cx)
                .when(rows(&self.view["pushes"]).is_empty(), |d| d.child(self.dim("Nothing yet.", cx)))
                .child(v_flex().w_full().children(rows(&self.view["pushes"]).iter().map(|p| self.item(format!("push {}", s(&p["url"])), s(&p["url"]), format!("Last sent {}", report::when(&p["at"])), String::new(), Some(&p["value"]), cx)))))
            .child(self.card("Pairing token", "You normally never need this, because the app reuses it by itself. If connecting ever fails, close xTool Studio, get the token here, and paste it beside the IP address on the Live screen.", cx)
                .child(self.line().child(Button::new("get-token").outline().label("Get token from xTool Studio").on_click(cx.listener(|this, _, window, cx| {
                    this.note("token", "Reading\u{2026}");
                    let app = this.app.clone();
                    let read = this.rt.spawn_blocking(move || app.studio_tokens());
                    this.go(window, cx, async move { read.await.unwrap_or_default() }, |this, tokens, _, _| {
                        this.note("token", if tokens.is_empty() { "None found. Either xTool Studio hasn\u{2019}t paired a machine on this PC, or Studio is open. Close it and try again." } else { "" });
                        this.tokens = tokens;
                    });
                    cx.notify();
                }))).child(self.noted("token", cx)))
                .children(self.tokens.iter().enumerate().map(|(i, t)| {
                    let copy = t.clone();
                    self.line().child(div().font_family(cx.theme().mono_font_family.clone()).text_sm().child(t.clone()))
                        .child(Button::new(("copy-token", i)).ghost().small().icon(IconName::Copy).label("Copy").on_click(move |_, window, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()));
                            window.push_notification(Notification::success("Token copied"), cx);
                        }))
                })))
    }

    fn compare(&self, cx: &Context<Self>) -> Div {
        let at = self.view["scannedAt"].as_u64().unwrap_or(0);
        let now = |this: &Self| fields(&this.view, false).into_iter().map(|f| ((f.path, f.name), (f.label, f.value))).collect::<BTreeMap<_, _>>();
        let card = self.card("Compare two scans", "Keep a scan, change something such as the ink cartridge, then scan again to see what\u{2019}s different. Clocks, positions and signal strength change by themselves.", cx)
            .child(div().child(Button::new("keep").outline().label("Keep this scan").disabled(at == 0 || self.scanning()).on_click(cx.listener(move |this, _, _, cx| {
                this.kept = Some(Kept { at: this.view["scannedAt"].as_u64().unwrap_or(0), model: this.view["model"].as_str().unwrap_or("Unknown machine").into(), fields: now(this) });
                cx.notify();
            }))));
        let Some(kept) = &self.kept else { return card };
        let card = card.child(self.dim(format!("Kept: {}, {}", kept.model, report::when(&json!(kept.at))), cx));
        if at == 0 || at == kept.at || self.scanning() {
            return card.child(self.dim("Now make your change and scan again.", cx));
        }
        let new = now(self);
        let keys: std::collections::BTreeSet<_> = kept.fields.keys().chain(new.keys()).collect();
        let changed: Vec<_> = keys.into_iter().filter(|k| kept.fields.get(*k).map(|x| &x.1) != new.get(*k).map(|x| &x.1)).collect();
        let side = |m: &BTreeMap<_, (String, String)>, k| m.get(k).map_or("(not there)".to_string(), |x| x.1.clone());
        card.child(self.dim(if changed.is_empty() { "Nothing is different.".into() } else { format!("{} values are different:", changed.len()) }, cx))
            .child(v_flex().w_full().children(changed.iter().take(200).enumerate().map(|(i, k)| {
                let label = new.get(*k).or(kept.fields.get(*k)).map_or("", |x| x.0.as_str());
                self.item(format!("diff {i}"), &k.1, format!("{label} \u{b7} {}", k.0), format!("{} \u{2192} {}", side(&kept.fields, *k), side(&new, *k)), None, cx)
            })))
    }

    fn help(&self, cx: &Context<Self>) -> Div {
        self.card("Help", "", cx).children(HELP.iter().map(|(q, a)| v_flex().gap_1().pb_2().child(div().font_medium().child(*q)).child(self.dim(*a, cx))))
    }

    fn status(&self, cx: &Context<Self>) -> Div {
        let v = &self.view;
        let model = v["model"].as_str().unwrap_or("a machine this app doesn\u{2019}t recognise");
        let (dot, text) = match s(&v["phase"]) {
            "on" => (cx.theme().success, format!("{model}, {}{}", if v["usb"] == true { "by USB" } else { "over the network" },
                if s(&v["mode"]).is_empty() { String::new() } else { format!(". {}", report::mode(s(&v["mode"]))) })),
            "button" => (cx.theme().warning, "Press the button on the machine now. You have about 15 seconds.".into()),
            "connecting" => (cx.theme().warning, "Connecting\u{2026}".into()),
            _ => (cx.theme().muted_foreground, "Not connected".into()),
        };
        h_flex().w_full().flex_none().gap_3().px_6().py_3().border_b_1().border_color(cx.theme().border)
            .child(div().size_2().flex_none().rounded_full().bg(dot))
            .child(div().id("status").role(Role::Status).aria_label(text.clone()).flex_1().min_w_0().font_medium().child(text))
            .when(v["phase"] != "off", |d| d.child(Button::new("disconnect").outline().small().label("Disconnect")
                .on_click(cx.listener(|this, _, window, cx| { this.app.disconnect(); this.refresh(window, cx) }))))
    }
}

impl Render for Ui {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let item = |page: Page, name: &'static str, icon: IconName| {
            SidebarMenuItem::new(name).icon(icon).active(self.page == page).on_click(cx.listener(move |this, _, _, cx| {
                this.page = page;
                if page != Page::Camera {
                    this.camera_live = false;
                }
                cx.notify();
            }))
        };
        let menu = SidebarMenu::new()
            .child(item(Page::Live, "Live", IconName::Activity))
            .child(item(Page::Dashboard, "Dashboard", IconName::LayoutDashboard))
            .child(item(Page::Camera, "Camera", IconName::Camera))
            .child(item(Page::Grid, "Test grid", IconName::Grid3x3))
            .child(item(Page::Materials, "Materials", IconName::Layers))
            .child(item(Page::Tools, "Tools", IconName::Wrench))
            .child(item(Page::Help, "Help", IconName::CircleQuestionMark));
        let (page, body) = match self.page {
            Page::Live => ("page-live", self.live(cx)),
            Page::Dashboard => ("page-dashboard", self.dashboard(cx)),
            Page::Camera => ("page-camera", self.camera(cx)),
            Page::Grid => ("page-grid", self.grid(cx)),
            Page::Materials => ("page-materials", self.materials_page(cx)),
            Page::Tools => ("page-tools", self.tools(cx)),
            Page::Help => ("page-help", self.help(cx)),
        };
        let (message, alarm) = (s(&self.view["message"]).to_string(), &self.view["alarm"]);
        let alarm = alarm.is_object().then(|| {
            let text = Some(s(&alarm["text"])).filter(|t| !t.is_empty()).unwrap_or("Alarm from the machine");
            format!("{text} ({})", report::when(&alarm["at"]))
        });
        v_flex().size_full().bg(cx.theme().background).text_color(cx.theme().foreground)
            .child(TitleBar::new().child(div().text_sm().child(self.title.clone())))
            .child(h_flex().flex_1().min_h_0().w_full().items_stretch()
                .child(Sidebar::new("pages").w(px(190.)).collapsible(false).child(menu))
                .child(v_flex().flex_1().min_w_0().h_full().child(self.status(cx))
                    .child(div().id(page).flex_1().min_h_0().child(v_flex().size_full().overflow_y_scrollbar().child(
                        v_flex().w_full().p_6().gap_4()
                            .when_some(alarm, |d, t| d.child(Alert::error("alarm", t).title("Machine alarm")))
                            .when(!message.is_empty(), |d| d.child(Alert::warning("message", message)))
                            .child(body))))))
    }
}

gpui_kit::assets::icon_assets!(Extra, [Activity, Camera, CircleQuestionMark, Copy, Download, Grid3x3, Layers, LayoutDashboard, RefreshCw, Wrench]);

/// GPUI Kit's usual icons, plus the ones only this app uses.
struct Icons;

impl AssetSource for Icons {
    fn load(&self, path: &str) -> Result<Option<std::borrow::Cow<'static, [u8]>>> {
        match Extra.load(path)? {
            Some(icon) => Ok(Some(icon)),
            None => gpui_kit::assets::Assets.load(path),
        }
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut all = gpui_kit::assets::Assets.list(path)?;
        all.extend(Extra.list(path)?);
        Ok(all)
    }
}

/// Open the window and stay in it until it's closed.
pub fn run(app: Arc<Machine>, rt: Handle) {
    gpui_kit::application().with_assets(Icons).run(move |cx| {
        gpui_kit::init(cx);
        let _ = ThemeRegistry::global_mut(cx).load_themes_from_str(THEME.1);
        if let Some(theme) = ThemeRegistry::global(cx).themes().get(THEME.0).cloned() {
            Theme::update(cx, |t| t.apply_config(&theme));
        }
        cx.on_window_closed(|cx, _| if cx.windows().is_empty() { cx.quit() }).detach();
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::centered(None, size(px(1120.), px(820.)), cx)),
            window_min_size: Some(size(px(720.), px(480.))),
            ..TitleBar::window_options()
        };
        let opening = gpui_kit::open_window(options, cx, move |window, cx| {
            window.set_window_title(NAME);
            let live = app.clone();
            window.on_window_should_close(cx, move |window, cx| {
                // Closing stops the pop-ups, so check first if a job is running.
                // Closing again while the question is up always closes.
                if !live.working() || window.has_active_dialog(cx) {
                    live.disconnect();
                    return true;
                }
                let live = live.clone();
                window.open_alert_dialog(cx, move |alert, _, _| {
                    let live = live.clone();
                    alert.title("Close while a job is running?")
                        .description("The job will carry on, but you won\u{2019}t get a pop-up when it finishes. To keep pop-ups, press Cancel and minimise the window instead.")
                        .confirm().ok_text("Close anyway").ok_variant(ButtonVariant::Danger)
                        .on_ok(move |_, _, cx| {
                            live.disconnect();
                            cx.quit();
                            true
                        })
                });
                false
            });
            cx.new(|cx| Ui::new(app, rt, window, cx))
        });
        cx.spawn(async move |cx| {
            if let Err(e) = opening.await {
                problem(&format!("The window couldn't open.\n\n{e}\n\nYou can run xtool-explorer --browser instead."));
                let _ = cx.update(|cx| cx.quit());
            }
        })
        .detach();
    });
}

/// Say why the app couldn't start. There's no console window to print it in.
#[cfg(windows)]
pub fn problem(text: &str) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR};
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let (text, name) = (wide(text), wide(NAME));
    // Both strings end in a zero and outlive the call.
    unsafe { MessageBoxW(std::ptr::null_mut(), text.as_ptr(), name.as_ptr(), MB_ICONERROR) };
}

#[cfg(not(windows))]
pub fn problem(text: &str) {
    eprintln!("{NAME}: {text}");
}

#[cfg(test)]
mod tests {
    use super::{clock, fields, matches, unbase64, words, THEME};
    use serde_json::json;

    #[test]
    fn times_and_pictures_decode() {
        assert_eq!(clock(&json!(754)), "12:34");
        assert_eq!(clock(&json!(3661)), "1:01:01");
        for data in [&b"\xff\xd8abc"[..], b"ab", b"", b"abcdef"] {
            assert_eq!(unbase64(&crate::camera::base64(data)).unwrap(), data);
        }
    }

    #[test]
    fn search_finds_values() {
        let v = json!({"reads": [{"result": "yes", "label": "Info", "path": "/info", "data": {"cpuTemp": 41, "a": {"inkLevel": 80}}}], "pushes": []});
        let all = fields(&v, true);
        assert_eq!(all.len(), 2);
        assert_eq!(all.iter().filter(|f| matches(f, "ink level", false)).count(), 1);
        assert_eq!(all.iter().filter(|f| matches(f, "ink missing", false)).count(), 0);
        assert_eq!(all.iter().filter(|f| matches(f, "temp tmp temperature", true)).count(), 1);
        assert_eq!(words("cpuTemp/v1"), ["cpu", "temp", "v1"]);
    }

    #[test]
    fn the_theme_is_there() {
        let set = serde_json::from_str::<gpui_kit::component::ThemeSet>(THEME.1).unwrap();
        assert!(set.themes.iter().any(|t| t.name == THEME.0));
    }
}
