//! Turns what the machine answered into readable names and values, and builds the
//! dashboard page and spreadsheet people can save.
use chrono::{Local, TimeZone};
use serde_json::{Map, Value};

const LABELS: &[(&str, &str)] = &[
    ("autoSleepEnable", "Auto-sleep"),
    ("beepEnable", "Beeper"),
    ("flameAlarm", "Flame alarm"),
    ("gapCheck", "Material gap check"),
    ("machineLockCheck", "Safety-key check"),
    ("mdMode", "Material-detect mode"),
    ("purifierTimeout", "Purifier run-on (min)"),
    ("workingMode", "Working mode"),
    ("fillLightBrightFront", "Front light"),
    ("fillLightBrightBack", "Rear light"),
    ("front", "Front light"),
    ("back", "Rear light"),
    ("numOnlineWorking", "Jobs run from the app"),
    ("numOfflineWorking", "Jobs run from the button"),
    ("clickFlashDrive", "USB-drive job starts"),
    ("clickLocalFile", "Local-file job starts"),
    ("flashDriveGoProcessing", "USB-drive jobs run"),
    ("localFileGoProcessing", "Local-file jobs run"),
    ("insertFlashDrive", "USB-drive inserts"),
    ("lastProcessed", "Last job source"),
    ("fireboxV1_5Used", "Fire-box used"),
    ("cpuTemp", "CPU temperature"),
    ("devTime", "Machine clock"),
    ("uv_ready", "UV laser"),
    ("state", "State"),
    ("stateMCU", "Lid (controller)"),
    ("stateRK3562", "Lid (mainboard)"),
    ("fieldLensType", "Field lens"),
    ("CJ_DetValue", "Lens detected"),
    ("CJ_SwitchValue", "Lens switch reading"),
    ("curMode", "Current mode"),
    ("subMode", "Sub-mode"),
    ("desc", "Detail"),
    ("taskId", "Task ID"),
    ("curAlarmInfo", "Current alarms"),
    ("alarmInfo", "Alarm history"),
    ("alarm", "Alarm"),
    ("printType", "Job type"),
    ("pitch", "Pitch"),
    ("roll", "Roll"),
    ("yaw", "Yaw"),
    ("ssid", "Wi-Fi network"),
    ("rssi", "Wi-Fi signal"),
    ("worktime", "Total run time"),
    ("worktimes", "Total jobs"),
    ("standbyTime", "Standby time"),
    ("package_version", "Firmware"),
    ("build_time", "Firmware built"),
    ("sn", "Serial"),
    ("machineType", "Model code"),
    ("laserType", "Laser type"),
    ("laserPower", "Laser power (W)"),
    ("status", "Status"),
    ("time", "Time"),
];

const MODES: &[(&str, &str)] = &[
    ("P_IDLE", "Idle"),
    ("IDLE", "Idle"),
    ("P_SLEEP", "Asleep"),
    ("SLEEP", "Asleep"),
    ("P_WORKING", "Running a job"),
    ("WORKING", "Running a job"),
    ("WORKPLAY", "Running a job"),
    ("P_PAUSE", "Paused"),
    ("WORKPAUSE", "Paused"),
    ("P_WORK", "Ready to start"),
    ("P_AUTOFOCUS", "Focusing"),
    ("P_FINISH", "Job finished"),
    ("P_WORK_DONE", "Job finished"),
    ("P_READY", "Ready"),
    ("WORKREADY", "Ready"),
    ("P_MEASURE", "Measuring"),
    ("MEASURE", "Measuring"),
    ("P_UPGRADE", "Updating firmware"),
    ("UPGRADE", "Updating firmware"),
    ("P_BOOT", "Starting up"),
    ("INITIAL", "Starting up"),
    ("BUSY", "Busy"),
];

const STYLE: &str = include_str!("report.css");

fn find(list: &[(&str, &str)], key: &str) -> Option<String> {
    list.iter().find(|(k, _)| *k == key).map(|(_, v)| v.to_string())
}

/// "fillLight_level" becomes "Fill Light level".
fn prettify(key: &str) -> String {
    let (mut out, mut last) = (String::new(), ' ');
    for c in key.chars() {
        if c.is_ascii_uppercase() && (last.is_ascii_lowercase() || last.is_ascii_digit()) {
            out.push(' ');
        }
        out.push(if c == '_' || c == '-' { ' ' } else { c });
        last = c;
    }
    let words = out.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut chars = words.chars();
    chars.next().map(|c| c.to_uppercase().chain(chars).collect()).unwrap_or_default()
}

pub fn label(key: &str) -> String {
    find(LABELS, key).unwrap_or_else(|| prettify(key))
}

pub fn mode(m: &str) -> String {
    if m.is_empty() {
        return "\u{2014}".into();
    }
    let short = if m.get(..2).is_some_and(|p| p.eq_ignore_ascii_case("p_")) { &m[2..] } else { m };
    find(MODES, &m.to_uppercase()).unwrap_or_else(|| prettify(short))
}

/// Any value as plain text.
pub fn text(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        Value::Number(n) => match n.as_f64() {
            Some(f) if n.is_f64() && f.fract() == 0.0 && f.abs() < 1e15 => format!("{f:.0}"),
            _ => n.to_string(),
        },
        Value::Array(a) => a.iter().map(text).collect::<Vec<_>>().join(", "),
        _ => v.to_string(),
    }
}

fn degrees(v: f64) -> f64 {
    if v > 1000.0 { v / 1000.0 } else { v }
}

/// A value the way a person would write it.
pub fn value(key: &str, v: &Value) -> String {
    let t = text(v);
    match (key, v) {
        (_, Value::Bool(b)) => if *b { "On" } else { "Off" }.into(),
        ("mode" | "subMode", _) => mode(&t),
        ("uv_ready", _) => if t == "1" { "Ready" } else { "Not ready" }.into(),
        ("cpuTemp", Value::Number(n)) => format!("{:.1} \u{b0}C", degrees(n.as_f64().unwrap_or(0.0))),
        ("worktime" | "standbyTime", Value::Number(n)) => format!("{:.1} h", n.as_f64().unwrap_or(0.0) / 3600.0),
        ("rssi", _) => format!("{t} dBm"),
        ("state" | "stateMCU" | "stateRK3562", _) => {
            if t.eq_ignore_ascii_case("on") { "Closed / on" } else { "Open / off" }.into()
        }
        _ => t,
    }
}

/// The readable fields of one answer, two levels deep. Large nested parts are left out.
pub fn pairs(data: &Value) -> Vec<(String, String)> {
    const SKIP: &[&str] = &["firmware", "ble", "ip", "wlan", "accessories", "accessories_status",
        "accessories_bootloader_status", "version", "hardware"];
    let mut out = Vec::new();
    let empty = |v: &Value| v.is_null() || v == "";
    if let Value::Array(items) = data {
        for (i, v) in items.iter().enumerate().filter(|(_, v)| !empty(v) && !v.is_object()) {
            out.push((i.to_string(), text(v)));
        }
    }
    for (k, v) in data.as_object().into_iter().flatten().filter(|(_, v)| !empty(v)) {
        let Some(inner) = v.as_object() else {
            out.push((label(k), value(k, v)));
            continue;
        };
        if SKIP.contains(&k.as_str()) {
            continue;
        }
        for (k2, v2) in inner.iter().filter(|(_, v)| !empty(v) && !v.is_object() && !v.is_array()) {
            let name = match k2.as_str() {
                "mode" | "state" | "status" | "value" => label(k),
                _ => format!("{} \u{2013} {}", label(k), label(k2)),
            };
            out.push((name, value(k2, v2)));
        }
    }
    out
}

fn list<'a>(r: &'a Value, key: &str) -> &'a [Value] {
    r[key].as_array().map(Vec::as_slice).unwrap_or_default()
}

/// What the machine answered to the first command whose path holds one of `names`.
fn answer(r: &Value, names: &[&str]) -> Value {
    list(r, "reads").iter()
        .find(|x| x["result"] == "yes" && x["path"].as_str().is_some_and(|p| names.iter().any(|n| p.contains(n))))
        .map(|x| x["data"].clone()).unwrap_or_default()
}

fn settings(r: &Value) -> Map<String, Value> {
    answer(r, &["/device/configs", "/platform/device/config"]).as_object().cloned().unwrap_or_default()
}

pub fn when(ms: &Value) -> String {
    ms.as_i64().filter(|t| *t > 0).and_then(|t| Local.timestamp_millis_opt(t).single())
        .map(|t| t.format("%-d %b %Y, %H:%M").to_string()).unwrap_or_default()
}

/// The facts at the top of the dashboard.
pub fn overview(r: &Value) -> Vec<(&'static str, String)> {
    let info = &r["info"];
    let stats = answer(r, &["/device/statistics"]);
    let yes_no = |v: &Value| {
        let t = text(v).to_lowercase();
        if t.is_empty() { return String::new() }
        if ["on", "1", "true", "install", "closed"].iter().any(|p| t.starts_with(p)) { "Yes" } else { "No" }.to_string()
    };
    let jobs = if info["worktimes"].is_number() { text(&info["worktimes"]) } else {
        stats["numOnlineWorking"].as_i64()
            .map(|n| (n + stats["numOfflineWorking"].as_i64().unwrap_or(0)).to_string()).unwrap_or_default()
    };
    let temp = &answer(r, &["/runtime-infos"])["cpuTemp"];
    let uv = &answer(r, &["/uv-laser"])["uv_ready"];
    let cover = answer(r, &["type=gap"]);
    let size = &info["workSize"];
    vec![
        ("Model", text(&r["model"])),
        ("State", mode(r["mode"].as_str().unwrap_or(""))),
        ("Firmware", text(&info["firmware"]["package_version"])),
        ("Serial", text(&info["sn"])),
        ("Jobs run", jobs),
        ("Run time", info["worktime"].as_f64().map(|s| format!("{:.0} h", s / 3600.0)).unwrap_or_default()),
        ("CPU temp", if temp.is_number() { value("cpuTemp", temp) } else { String::new() }),
        ("UV laser", if uv.is_null() { String::new() } else { value("uv_ready", uv) }),
        ("Lid / cover", yes_no(if text(&cover["stateMCU"]).is_empty() { &cover["state"] } else { &cover["stateMCU"] })),
        ("Safety key", yes_no(&answer(r, &["type=machine_lock"])["state"])),
        ("Work area", match (size["x"].as_f64(), size["y"].as_f64()) {
            (Some(x), Some(y)) => format!("{x:.0} \u{d7} {y:.0} mm"),
            _ => String::new(),
        }),
    ].into_iter().filter(|(_, v)| !v.is_empty()).collect()
}

pub fn setting_rows(r: &Value) -> Vec<(String, String)> {
    settings(r).iter().map(|(k, v)| (label(k), value(k, v))).collect()
}

/// Is version `a` older (-1), the same (0) or newer (1) than `b`?
fn compare(a: &str, b: &str) -> std::cmp::Ordering {
    let parts = |s: &str| {
        let mut n: Vec<u64> = s.split(|c: char| !c.is_ascii_digit()).filter_map(|p| p.parse().ok()).collect();
        while n.last() == Some(&0) { n.pop(); }
        n
    };
    parts(a).cmp(&parts(b))
}

/// The firmware's details, and how it compares with the version in the machine list.
pub fn firmware(r: &Value) -> (Vec<(String, String)>, Option<String>) {
    let fw = &r["info"]["firmware"];
    let now = text(&fw["package_version"]);
    if now.is_empty() {
        return (Vec::new(), None);
    }
    let mut rows = vec![("Installed".to_string(), now.clone()), ("Built".to_string(), text(&fw["build_time"]))];
    rows.extend(fw["version"].as_object().into_iter().flatten().map(|(k, v)| (label(k), text(v))));
    rows.retain(|(_, v)| !v.is_empty());
    let verdict = r["firmwareLatest"].as_str().map(|latest| match compare(&now, latest) {
        std::cmp::Ordering::Less => format!("A newer firmware is listed: {latest}. Update from xTool Studio."),
        std::cmp::Ordering::Equal => "Up to date with the reference build.".to_string(),
        std::cmp::Ordering::Greater => format!("Newer than the reference build ({latest})."),
    });
    (rows, verdict)
}

/// Ink levels as one line, such as "Black: 80,  Cyan: 71".
pub fn levels(h: &Value) -> String {
    h["values"].as_object().into_iter().flatten()
        .map(|(k, v)| format!("{}: {}", k.rsplit(" > ").next().unwrap_or(k), text(v)))
        .collect::<Vec<_>>().join(",  ")
}

pub fn result(r: &str) -> &str {
    match r {
        "yes" => "Works",
        "no" => "Not on this machine",
        "refused" => "Refused",
        "silent" => "No answer",
        "check" => "Check this",
        "skipped" => "Not run",
        other => other,
    }
}

/// A spreadsheet of the whole report.
pub fn csv(r: &Value) -> String {
    let info = &r["info"];
    let mut rows = vec![["Section".to_string(), "Item".to_string(), "Value".to_string()]];
    let mut add = |section: &str, name: &str, v: String| {
        if !v.is_empty() {
            rows.push([section.to_string(), name.to_string(), v]);
        }
    };
    add("Overview", "Model", text(&r["model"]));
    add("Overview", "State", mode(r["mode"].as_str().unwrap_or("")));
    add("Overview", "Firmware", text(&info["firmware"]["package_version"]));
    add("Overview", "Serial", text(&info["sn"]));
    if let Some(s) = info["worktime"].as_f64() {
        add("Overview", "Total run time (h)", format!("{:.1}", s / 3600.0));
    }
    add("Overview", "Total jobs", text(&info["worktimes"]));
    if let Some(t) = answer(r, &["/runtime-infos"])["cpuTemp"].as_f64() {
        add("Overview", "CPU temperature (C)", format!("{:.1}", degrees(t)));
    }
    for (k, v) in answer(r, &["/device/statistics"]).as_object().into_iter().flatten() {
        add("Job totals", &label(k), value(k, v));
    }
    for (k, v) in &settings(r) {
        add("Settings", &label(k), value(k, v));
    }
    for x in list(r, "reads") {
        let note = text(&x["note"]);
        let res = result(x["result"].as_str().unwrap_or(""));
        add(&format!("Readings: {}", text(&x["group"])), &text(&x["label"]),
            if note.is_empty() { res.to_string() } else { format!("{res} \u{2014} {note}") });
    }
    // A cell starting with one of these could run as a formula in a spreadsheet.
    let cell = |s: &String| {
        let risky = s.starts_with(['=', '+', '@', '\t', '\r']) || (s.starts_with('-') && s.parse::<f64>().is_err());
        format!("\"{}{}\"", if risky { "'" } else { "" }, s.replace('"', "\"\""))
    };
    rows.iter().map(|r| r.iter().map(cell).collect::<Vec<_>>().join(",")).collect::<Vec<_>>().join("\r\n")
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn table(rows: &[(String, String)]) -> String {
    let rows: String = rows.iter().map(|(k, v)| format!("<tr><td>{}</td><td>{}</td></tr>", esc(k), esc(v))).collect();
    format!("<table class=\"db-kv\">{rows}</table>")
}

/// The dashboard as one web page file, for sharing.
pub fn html(r: &Value) -> String {
    let part = |title: &str, body: String| if body.is_empty() { body } else { format!("<h2>{title}</h2>{body}") };
    let rows = |rows: Vec<(String, String)>| if rows.is_empty() { String::new() } else { table(&rows) };
    let tiles: String = overview(r).iter()
        .map(|(k, v)| format!("<div class=\"db-tile\"><div class=\"db-k\">{}</div><div class=\"db-v\">{}</div></div>", esc(k), esc(v)))
        .collect();
    let (fw, verdict) = firmware(r);
    let verdict = verdict.map(|v| format!("<div class=\"db-find\"><div class=\"db-fd\">{}</div></div>", esc(&v))).unwrap_or_default();
    let history: Vec<_> = list(r, "history").iter().rev().map(|h| (when(&h["at"]), levels(h))).collect();
    let alarm = if r["alarm"].is_object() {
        format!("<div class=\"db-banner\">\u{26a0} {} at {}</div>", esc(&text(&r["alarm"]["text"])), esc(&when(&r["alarm"]["at"])))
    } else { String::new() };
    let reads = list(r, "reads");
    let (mut works, mut group) = (String::new(), String::new());
    let yes: Vec<_> = reads.iter().filter(|x| x["result"] == "yes").collect();
    for x in &yes {
        if group != text(&x["group"]) {
            group = text(&x["group"]);
            works += &format!("<h3>{}</h3>", esc(&group));
        }
        let fields: String = pairs(&x["data"]).iter()
            .map(|(k, v)| format!("<div class=\"db-field\"><span>{}</span><b>{}</b></div>", esc(k), esc(v))).collect();
        works += &format!("<div class=\"db-read\"><div class=\"db-rrow\"><span class=\"db-rl\">{}</span>\
            <span class=\"db-chip db-ok\">Works</span></div><div class=\"db-fields\">{fields}</div></div>", esc(&text(&x["label"])));
    }
    let others = |title: &str, want: &dyn Fn(&str) -> bool| {
        let rows: Vec<_> = reads.iter().filter(|x| want(x["result"].as_str().unwrap_or(""))).collect();
        if rows.is_empty() { return String::new() }
        let body: String = rows.iter().map(|x| format!("<div class=\"db-lite\"><span>{}<small>{} \u{b7} {}</small></span><span class=\"db-rn2\">{}</span></div>",
            esc(&text(&x["label"])), esc(&text(&x["group"])), esc(&text(&x["path"])), esc(&text(&x["note"])))).collect();
        format!("<details class=\"db-bucket\"><summary>{title} ({})</summary>{body}</details>", rows.len())
    };
    let model = r["model"].as_str().unwrap_or("xTool machine");
    format!("<!doctype html><html lang=\"en\"><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">\
<title>{} \u{2014} report</title><style>{STYLE}</style><div class=\"db-wrap\"><header class=\"db-head\"><h1>{}</h1>\
<span class=\"db-sub\">scanned {}</span><span class=\"db-badge\">{}</span></header>{alarm}\
<h2>Overview</h2><div class=\"db-grid\">{tiles}</div>{}{}{}\
<h2>Readings: {} of {} returned data</h2><div>{works}{}{}</div>\
<p class=\"db-foot\">Serials, network details and tokens are masked, so this is safe to share with xTool.</p></div></html>",
        esc(model), esc(model), esc(&when(&r["scannedAt"])), esc(&mode(r["mode"].as_str().unwrap_or(""))),
        part("Firmware", if fw.is_empty() { String::new() } else { verdict + &table(&fw) }),
        part("Settings", rows(setting_rows(r))), part("Ink over time", rows(history)), yes.len(), reads.len(),
        others("Not on this machine", &|s| s == "no"), others("Refused / errors", &|s| s != "yes" && s != "no"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn names_and_values_are_readable() {
        assert_eq!(label("beepEnable"), "Beeper");
        assert_eq!(label("some_newThing"), "Some new Thing");
        assert_eq!(mode("P_WORKING"), "Running a job");
        assert_eq!(mode("P_ODD_STATE"), "ODD STATE");
        assert_eq!(value("cpuTemp", &json!(48500)), "48.5 \u{b0}C");
        assert_eq!(value("x", &json!(true)), "On");
        assert_eq!(value("x", &json!(2.0)), "2");
        assert_eq!(compare("40.31.6.1", "40.31.6.01"), std::cmp::Ordering::Equal);
        assert_eq!(compare("40.31.10", "40.31.9"), std::cmp::Ordering::Greater);
    }

    #[test]
    fn saved_files_cant_carry_code() {
        let r = json!({"model": "<script>x</script>", "reads": [{"result": "yes", "label": "=1+1", "group": "a\"b", "path": "/p", "data": {"k": "<img>"}}]});
        let page = html(&r);
        assert!(!page.contains("<script>") && !page.contains("<img>"));
        assert!(csv(&r).contains("\"'=1+1\"") && csv(&r).contains("a\"\"b"));
    }
}
