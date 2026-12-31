//! The person's own results: which settings worked on which material. They live in a
//! folder of their own, away from the app, so building or replacing the app never
//! touches them. Studio's `.mxs` material files can be read and written too.
use crate::grid::{self, zip, Setting, Source, CUT, FILL, SCORE, SOURCES};
use chrono::Local;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};

/// Goes up when an older app could no longer read the file properly.
const VERSION: u64 = 1;
/// How many daily copies to keep.
const COPIES: usize = 30;
/// The largest file taken in, to stop a bad one filling the memory.
const MOST: u64 = 32 << 20;
/// Written into Studio's files. The files that were known to import said the same.
const STUDIO: &str = "1.9.11";
/// How a setting turned out.
pub const RESULTS: [&str; 3] = ["Works well", "Usable", "Doesn\u{2019}t work"];

/// One setting for one material, with how it went.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Entry {
    /// Studio keeps this too, so bringing a file in again updates it there.
    pub id: Value,
    /// Only for materials that came from Studio. The rest get one from their name.
    pub material_id: Value,
    pub material: String,
    pub category: String,
    pub thickness: Option<f64>,
    pub brand: String,
    pub colour: String,
    /// The setting's own name, if it has one.
    pub name: String,
    pub device: String,
    pub watts: String,
    pub light: String,
    pub mode: String,
    pub job: String,
    /// By Studio's names, such as `repeat` for passes.
    pub settings: Map<String, Value>,
    pub result: String,
    pub notes: String,
    pub changed: i64,
    /// Anything a newer app added, so that it isn't lost.
    #[serde(flatten)]
    pub more: Map<String, Value>,
}

fn text(v: &Value) -> String {
    v.as_str().map_or_else(|| if v.is_null() { String::new() } else { v.to_string() }, str::to_string)
}

/// 2 rather than 2.0.
pub fn plain(n: f64) -> String {
    let n = (n * 1000.).round() / 1000.;
    n.to_string()
}

fn number(n: f64) -> Value {
    if n.fract() == 0. && n.abs() < 1e15 { (n as i64).into() } else { n.into() }
}

pub fn now() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

/// JavaScript, and so Studio, can only hold whole numbers up to 2^53 exactly.
pub fn new_id() -> Result<Value, String> {
    let mut b = [0; 8];
    getrandom::fill(&mut b).map_err(|e| e.to_string())?;
    Ok((1_000_000_000_000_000 + u64::from_le_bytes(b) % 7_000_000_000_000_000).into())
}

impl Entry {
    pub fn key(&self) -> String {
        text(&self.id)
    }

    /// The laser it's for, if this app knows it.
    pub fn source(&self) -> Option<usize> {
        SOURCES.iter().position(|x| x.codes() == (self.device.as_str(), self.watts.as_str(), self.light.as_str()))
    }

    pub fn laser(&self) -> String {
        match self.source() {
            Some(i) => SOURCES[i].title(),
            None => SOURCES.iter().find(|x| x.codes().0 == self.device)
                .map_or_else(|| format!("Machine {}", self.device), |x| format!("{}, other laser", x.machine)),
        }
    }

    pub fn job_name(&self) -> String {
        match self.job.as_str() {
            FILL => "Engrave".into(),
            SCORE => "Score".into(),
            CUT => "Cut".into(),
            "BITMAP_ENGRAVING" => "Photo engrave".into(),
            other => other.replace('_', " ").to_lowercase(),
        }
    }

    pub fn title(&self) -> String {
        let mut t = self.material.clone();
        if let Some(mm) = self.thickness {
            t += &format!(", {} mm", plain(mm));
        }
        t
    }

    /// "30% power, 250 mm/s, 1 pass"
    pub fn summary(&self) -> String {
        let show = |v: &Value| v.as_f64().map(plain);
        let mut out = Vec::new();
        for (key, before, after) in [
            ("power", "", "% power"), ("speed", "", " mm/s"), ("repeat", "", " passes"), ("frequency", "", " kHz"),
            ("mopaFrequency", "", " kHz"), ("density", "", " lines/cm"), ("dpi", "", " DPI"), ("airPump", "", "% air"),
        ] {
            if let Some(v) = self.settings.get(key).and_then(show) {
                out.push(if key == "repeat" && v == "1" { "1 pass".into() } else { format!("{before}{v}{after}") });
            }
        }
        out.join(", ")
    }

    fn setting_name(&self) -> String {
        if !self.name.trim().is_empty() {
            return self.name.trim().into();
        }
        let get = |k: &str| self.settings.get(k).and_then(Value::as_f64).map(plain).unwrap_or_default();
        format!("{} {}% {} mm/s", self.job_name(), get("power"), get("speed"))
    }

    fn remark(&self) -> String {
        [self.result.trim(), self.notes.trim()].into_iter().filter(|t| !t.is_empty()).collect::<Vec<_>>().join(". ")
    }

    fn same_material(&self, o: &Self) -> bool {
        self.studio_material() == o.studio_material()
    }

    /// The same for every setting of one material, so that Studio puts them together.
    fn studio_material(&self) -> Value {
        if !self.material_id.is_null() {
            return self.material_id.clone();
        }
        let name = format!("{}|{}|{}|{}", self.material.trim(), self.thickness.map(plain).unwrap_or_default(), self.brand.trim(), self.colour.trim()).to_lowercase();
        // FNV-1a, because it has to come out the same in every version of the app.
        let hash = name.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3));
        (910_000_000_000_000 + hash % 80_000_000_000_000).into()
    }

    /// Whether two are the same setting, leaving out notes that a Studio file can't hold in full.
    fn same_setting(&self, o: &Self) -> bool {
        (&self.material, &self.device, &self.watts, &self.light, &self.job, &self.settings) == (&o.material, &o.device, &o.watts, &o.light, &o.job, &o.settings)
    }

    pub fn file(&self) -> String {
        // A setting without a name of its own is called after its job already.
        let job = if self.name.trim().is_empty() { String::new() } else { self.job_name() };
        let name = [self.title(), self.laser(), job, self.setting_name()].join(" ");
        let mut out = String::new();
        for c in name.replace('%', "pc").chars() {
            let c = if c.is_alphanumeric() || c == '.' { c } else { '-' };
            if c != '-' || !out.ends_with('-') {
                out.push(c);
            }
        }
        let out: String = out.trim_matches(['-', '.']).chars().take(110).collect();
        format!("{out}.mxs")
    }

    /// A Studio material file with just this setting in it. `all` is for the other
    /// settings' notes, because Studio has one note for the whole material.
    pub fn studio(&self, all: &[Entry]) -> Result<Vec<u8>, String> {
        let (at, material) = (now(), self.studio_material());
        let family: Vec<_> = all.iter().filter(|e| e.same_material(self) && !e.remark().is_empty()).collect();
        let remark = match family.as_slice() {
            [] => self.remark(),
            [one] => one.remark(),
            many => many.iter().map(|e| format!("{}, {}: {}", e.setting_name(), e.laser(), e.remark())).collect::<Vec<_>>().join("\n"),
        };
        let get = |k: &str| self.settings.get(k).cloned().unwrap_or_else(|| 0.into());
        let setting = json!({
            "id": self.id, "createdAt": at / 1000, "updatedAt": at / 1000, "name": self.setting_name(),
            "deviceCode": self.device, "laserPowerCode": self.watts, "laserSourceCode": self.light,
            "processingModeCode": self.mode, "processingTypeCode": self.job, "effectImage": "",
            "xcsFile": {"name": "", "url": "", "size": 0, "selectCanvasId": null, "cloudProjectId": "", "matrixInfo": null, "extra": null},
            "power": get("power"), "speed": get("speed"), "repeat": get("repeat"), "density": get("density"),
            "bitmapModeCode": self.settings.get("bitmapMode").map(text).unwrap_or_default(), "dpi": get("dpi"), "dotTime": get("dotDuration"),
            "processHead": "LASER", "cutPressure": 0, "cutValue": 0, "colorDensity": 0, "brushValue": 0,
            "rawData": self.settings, "source": "editor", "isDefault": false, "relatedId": 0, "localParaId": "",
            "rotaryAttachmentType": "", "matrixInfo": null,
        });
        let doc = json!({"_exportedFrom": "atomm", "_exportedAt": at / 1000, "materials": [{
            "materialId": material, "localMaterialId": "", "createdAt": at / 1000, "updatedAt": at / 1000,
            "name": self.material, "image": "", "category": self.category, "annotations": null, "customCategory": "",
            "thickness": self.thickness.map(number), "paraSettings": [setting], "precautionCodes": self.more.get("precautionCodes").cloned().unwrap_or_else(|| json!([])), "recordId": 0, "channel": "user",
            "relatedXtoolId": 0, "color": self.colour, "brandSupplier": self.brand, "saleUrl": "", "remark": remark,
        }]});
        let manifest = json!({"formatVersion": 1, "minStudioVersion": STUDIO, "studioVersion": STUDIO, "exportedAt": at, "exportSource": [
            {"type": "material", "dir": "materials", "entry": "material.json", "snapshot": [{"materialId": text(&material)}]}
        ]});
        zip(&[("manifest.json".into(), manifest.to_string().into_bytes()), ("materials/material.json".into(), doc.to_string().into_bytes())])
            .map_err(|e| e.to_string())
    }

    /// What Studio needs besides the numbers someone types.
    pub fn choose(&mut self, source: &Source, job: &str) {
        let (device, watts, light) = source.codes();
        (self.device, self.watts, self.light) = (device.into(), watts.into(), light.into());
        (self.mode, self.job) = (source.mode().into(), job.into());
        self.settings = source.choice(job);
    }
}

/// The boxes for a setting's numbers: Studio's name for it, and what it can be.
/// One that this app can't make itself, such as a photo, keeps just what it came with.
pub fn numbers(entry: &Entry) -> Vec<(Setting, String, (f64, f64))> {
    let known = entry.source().map(|i| &SOURCES[i]).filter(|_| [FILL, SCORE, CUT].contains(&entry.job.as_str()));
    Setting::ALL.into_iter().filter_map(|x| match known {
        Some(source) => source.offers(x, &entry.job).map(|(k, (low, high))| (x, k.to_string(), (f64::from(low), f64::from(high)))),
        None => {
            let keys: &[&str] = match x {
                Setting::Power => &["power"],
                Setting::Speed => &["speed"],
                Setting::Passes => &["repeat"],
                Setting::Frequency => &["frequency", "mopaFrequency"],
                Setting::Lines => &["density"],
            };
            keys.iter().find(|k| entry.settings.contains_key(**k)).map(|k| (x, k.to_string(), (0., if x == Setting::Power { 100. } else { 100_000. })))
        }
    }).collect()
}

/// The air assist's limits, where Studio lets a job set it.
pub fn air(entry: &Entry) -> Option<(f64, f64)> {
    let known = SOURCES[entry.source()?].air?;
    [FILL, SCORE, CUT].contains(&entry.job.as_str()).then_some((f64::from(known.0), f64::from(known.1)))
}

/// Put a typed number in, if it's one that Studio would take.
pub fn put(entry: &mut Entry, name: &str, key: &str, typed: &str, (low, high): (f64, f64)) -> Result<(), String> {
    let v: f64 = typed.trim().parse().map_err(|_| format!("{name} needs a number"))?;
    // Only the power can be part of a percent.
    if !(low..=high).contains(&v) || key != "power" && v.fract() != 0. {
        return Err(format!("{name} must be {}from {} to {}", if key == "power" { "" } else { "a whole number " }, plain(low), plain(high)));
    }
    let old = entry.settings.insert(key.into(), number(v));
    // A photo has its darkest shade's power here as well, and the two should agree.
    if let Some(most) = entry.settings.get_mut("powerMinMaxRange").and_then(|r| r.get_mut(1)).filter(|m| key == "power" && old.as_ref() == Some(*m)) {
        *most = number(v);
    }
    Ok(())
}

// ---- Keeping them ----

/// Where everything of the person's own is kept.
pub fn folder() -> Result<PathBuf, String> {
    Ok(std::env::home_dir().ok_or("Couldn\u{2019}t find your user folder")?.join("xTool Explorer"))
}

fn read(path: &Path) -> Result<Option<Vec<u8>>, String> {
    let file = match std::fs::File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("Couldn\u{2019}t open {}: {e}", path.display())),
    };
    let mut bytes = Vec::new();
    file.take(MOST + 1).read_to_end(&mut bytes).map_err(|e| format!("Couldn\u{2019}t read {}: {e}", path.display()))?;
    if bytes.len() as u64 > MOST {
        return Err(format!("{} is too big", path.display()));
    }
    Ok(Some(bytes))
}

/// Write beside the old file and then swap them, so a crash can't leave half a file.
fn write(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let go = || {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let new = path.with_extension("new");
        let mut f = std::fs::File::create(&new)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        drop(f);
        std::fs::rename(&new, path)
    };
    go().map_err(|e: std::io::Error| format!("Couldn\u{2019}t save {}: {e}", path.display()))
}

/// A list kept in a file. Each change starts from what's on the disk, in case the app is open twice.
#[derive(Default)]
pub struct Library {
    dir: PathBuf,
    pub entries: Vec<Entry>,
    /// Why the file can't be used. Nothing is written over it while this is set.
    pub problem: Option<String>,
}

impl Library {
    pub fn open(dir: PathBuf) -> Self {
        let mut this = Self { dir, ..Self::default() };
        match this.load() {
            Ok(e) => this.entries = e,
            Err(e) => this.problem = Some(e),
        }
        this
    }

    fn file(&self) -> PathBuf {
        self.dir.join("materials.json")
    }

    fn load(&self) -> Result<Vec<Entry>, String> {
        let Some(bytes) = read(&self.file())? else { return Ok(Vec::new()) };
        let v: Value = serde_json::from_slice(&bytes).map_err(|_| "Your materials file is damaged, so the app is leaving it alone. Restore a backup to carry on.")?;
        if v["version"].as_u64().unwrap_or(0) > VERSION {
            return Err("Your materials were saved by a newer version of this app, so this one is leaving them alone. Use the newer version.".into());
        }
        serde_json::from_value(v["materials"].clone()).map_err(|_| "Your materials file is damaged, so the app is leaving it alone. Restore a backup to carry on.".into())
    }

    /// The first change each day keeps a copy of how things were before it.
    fn copy(&self) -> Result<(), String> {
        let dir = self.dir.join("backups");
        let copy = dir.join(format!("materials-{}.json", Local::now().format("%Y-%m-%d")));
        if copy.exists() || !self.file().exists() {
            return Ok(());
        }
        if let Some(bytes) = read(&self.file())? {
            write(&copy, &bytes)?;
        }
        let mut old: Vec<_> = std::fs::read_dir(&dir).into_iter().flatten().flatten().map(|f| f.path())
            .filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.len() == 25 && n.starts_with("materials-") && n.ends_with(".json"))).collect();
        old.sort();
        for p in old.iter().take(old.len().saturating_sub(COPIES)) {
            let _ = std::fs::remove_file(p);
        }
        Ok(())
    }

    pub fn change<T>(&mut self, f: impl FnOnce(&mut Vec<Entry>) -> T) -> Result<T, String> {
        let mut entries = self.load()?;
        self.copy()?;
        let out = f(&mut entries);
        let text = serde_json::to_string_pretty(&json!({"version": VERSION, "materials": entries})).map_err(|e| e.to_string())?;
        write(&self.file(), text.as_bytes())?;
        (self.entries, self.problem) = (entries, None);
        Ok(out)
    }

    /// Add what a file holds. Nothing already here is changed or removed.
    pub fn add(&mut self, new: Vec<Entry>, restoring: bool) -> Result<(usize, usize), String> {
        if restoring && self.load().is_err() {
            // Only a damaged file is moved out of the way, and it's kept.
            let newer = read(&self.file())?.and_then(|b| serde_json::from_slice::<Value>(&b).ok()).is_some_and(|v| v["version"].as_u64().unwrap_or(0) > VERSION);
            if !newer {
                let to = self.dir.join("backups").join(format!("damaged-{}.json", Local::now().format("%Y-%m-%d-%H%M%S")));
                std::fs::create_dir_all(self.dir.join("backups")).and_then(|()| std::fs::rename(self.file(), to)).map_err(|e| e.to_string())?;
            }
        }
        let mut fresh = Vec::new();
        for _ in &new {
            fresh.push(new_id()?);
        }
        self.change(|all| {
            let before = all.len();
            for (mut e, id) in new.iter().cloned().zip(fresh) {
                // A backup holds everything, so there any difference counts.
                let same = |x: &Entry| if restoring { Entry { changed: 0, ..x.clone() } == Entry { changed: 0, ..e.clone() } } else { x.same_setting(&e) };
                if all.iter().any(|x| x.key() == e.key() && same(x)) {
                    continue;
                }
                if e.key().is_empty() || all.iter().any(|x| x.key() == e.key()) {
                    if all.iter().any(|x| Entry { id: Value::Null, changed: 0, ..x.clone() } == Entry { id: Value::Null, changed: 0, ..e.clone() }) {
                        continue;
                    }
                    e.id = id;
                }
                all.push(e);
            }
            (all.len() - before, new.len() + before - all.len())
        })
    }

    pub fn backup(&self, tags: &Value) -> Result<Vec<u8>, String> {
        if let Some(p) = &self.problem {
            return Err(p.clone());
        }
        serde_json::to_vec_pretty(&json!({"app": "xTool Explorer", "backup": VERSION, "made": Local::now().to_rfc3339(), "materials": self.entries, "tags": tags})).map_err(|e| e.to_string())
    }
}

/// The test grid's numbers, which are only a convenience, so a bad file just starts again.
pub fn tags(dir: &Path) -> Result<Value, String> {
    let kept = read(&dir.join("test-grids.json"))?.and_then(|b| serde_json::from_slice(&b).ok());
    Ok(kept.filter(Value::is_object).unwrap_or_else(|| json!({})))
}

pub fn save_tags(dir: &Path, v: &Value) -> Result<(), String> {
    write(&dir.join("test-grids.json"), v.to_string().as_bytes())
}

// ---- Files that come in ----

/// What a chosen file turned out to be.
#[derive(Debug, PartialEq)]
pub enum Found {
    Materials(Vec<Entry>),
    Backup(Vec<Entry>, Value),
}

pub fn open(path: &Path) -> Result<Found, String> {
    let bytes = read(path)?.ok_or("That file isn\u{2019}t there any more")?;
    understand(&bytes)
}

fn understand(bytes: &[u8]) -> Result<Found, String> {
    let wrong = || "That isn\u{2019}t a material file from xTool Studio, or a backup from this app".to_string();
    if bytes.starts_with(b"PK") {
        let manifest: Value = serde_json::from_slice(&unzip(bytes, "manifest.json").ok_or_else(wrong)?).map_err(|_| wrong())?;
        let mut out = Vec::new();
        for part in manifest["exportSource"].as_array().into_iter().flatten().filter(|p| p["type"] == "material") {
            let name = format!("{}/{}", text(&part["dir"]), text(&part["entry"]));
            let doc = unzip(bytes, &name).ok_or_else(wrong)?;
            out.extend(from_studio(&serde_json::from_slice(&doc).map_err(|_| wrong())?));
        }
        return if out.is_empty() { Err("There are no material settings in that file".into()) } else { Ok(Found::Materials(out)) };
    }
    let v: Value = serde_json::from_slice(bytes).map_err(|_| wrong())?;
    let kept = v["backup"].as_u64().or_else(|| v["version"].as_u64().filter(|_| v["materials"].is_array()));
    if let Some(n) = kept {
        if n > VERSION {
            return Err("That backup is from a newer version of this app".into());
        }
        return Ok(Found::Backup(serde_json::from_value(v["materials"].clone()).map_err(|_| wrong())?, v["tags"].clone()));
    }
    if v["_exportedFrom"].is_string() && v["materials"].is_array() {
        let out = from_studio(&v);
        return if out.is_empty() { Err("There are no material settings in that file".into()) } else { Ok(Found::Materials(out)) };
    }
    Err(wrong())
}

fn from_studio(doc: &Value) -> Vec<Entry> {
    let mut out = Vec::new();
    for m in doc["materials"].as_array().into_iter().flatten() {
        // Studio's safety advice for the material. It isn't shown here, but goes back out with it.
        let advice = m["precautionCodes"].as_array().filter(|a| !a.is_empty());
        let more: Map<_, _> = advice.map(|a| ("precautionCodes".to_string(), a.clone().into())).into_iter().collect();
        for p in m["paraSettings"].as_array().into_iter().flatten() {
            let mut settings = p["rawData"].as_object().cloned().unwrap_or_default();
            if settings.is_empty() {
                settings = ["power", "speed", "repeat", "density"].iter().filter(|k| p[**k].as_f64().is_some_and(|v| v > 0.)).map(|k| (k.to_string(), p[*k].clone())).collect();
            }
            out.push(Entry {
                id: p["id"].clone(), material_id: m["materialId"].clone(), material: text(&m["name"]), category: text(&m["category"]),
                thickness: m["thickness"].as_f64(), brand: text(&m["brandSupplier"]), colour: text(&m["color"]), name: text(&p["name"]),
                device: text(&p["deviceCode"]), watts: text(&p["laserPowerCode"]), light: text(&p["laserSourceCode"]),
                mode: text(&p["processingModeCode"]), job: text(&p["processingTypeCode"]), settings, notes: text(&m["remark"]), changed: now(), more: more.clone(),
                ..Entry::default()
            });
        }
    }
    out
}

/// One file out of a zip, found through the list at its end.
fn unzip(z: &[u8], want: &str) -> Option<Vec<u8>> {
    let n = |i: usize, l: usize| z.get(i..i.checked_add(l)?).map(|b| b.iter().rev().fold(0usize, |a, b| a << 8 | usize::from(*b)));
    let end = (0..=z.len().checked_sub(22)?).rev().take(66_000).find(|i| z[*i..].starts_with(b"PK\x05\x06"))?;
    let mut at = n(end + 16, 4)?;
    for _ in 0..n(end + 10, 2)? {
        if !z.get(at..)?.starts_with(b"PK\x01\x02") {
            return None;
        }
        let (how, packed, name, more, note, start) = (n(at + 10, 2)?, n(at + 20, 4)?, n(at + 28, 2)?, n(at + 30, 2)?, n(at + 32, 2)?, n(at + 42, 4)?);
        let found = std::str::from_utf8(z.get(at + 46..at + 46 + name)?).unwrap_or("").replace('\\', "/");
        // Someone may have zipped the folder rather than what's in it.
        if found == want || found.ends_with(&format!("/{want}")) {
            let from = start.checked_add(30)? + n(start.checked_add(26)?, 2)? + n(start.checked_add(28)?, 2)?;
            let body = z.get(from..from.checked_add(packed)?)?;
            let mut out = Vec::new();
            match how {
                0 => out.extend(body),
                8 => { flate2::read::DeflateDecoder::new(body).take(MOST).read_to_end(&mut out).ok()?; }
                _ => return None,
            }
            return Some(out);
        }
        at += 46 + name + more + note;
    }
    None
}

/// "Birch ply 3 mm" is the material's name and its thickness.
pub fn split_thickness(name: &str) -> (String, Option<f64>) {
    let low = name.trim().to_lowercase();
    let whole = (name.trim().to_string(), None);
    let Some(rest) = low.strip_suffix("mm").map(str::trim_end) else { return whole };
    let at = rest.rfind(|c: char| !c.is_ascii_digit() && c != '.').map_or(0, |i| i + rest[i..].chars().next().map_or(1, char::len_utf8));
    match (rest[at..].parse::<f64>(), name.trim().get(..at)) {
        (Ok(mm), Some(head)) if mm > 0. && !head.trim().is_empty() && low.len() == name.trim().len() => (head.trim().trim_end_matches(',').to_string(), Some(mm)),
        _ => whole,
    }
}

/// The jobs a laser can do.
pub fn jobs(source: usize) -> Vec<&'static str> {
    if grid::SOURCES[source].cuts { vec![FILL, SCORE, CUT] } else { vec![FILL, SCORE] }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("xte-{name}-{}", text(&new_id().unwrap())));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn entry(source: usize, job: &str) -> Entry {
        let mut e = Entry { id: new_id().unwrap(), material: "Birch ply".into(), thickness: Some(3.), category: "Wood".into(), result: RESULTS[0].into(), notes: "Clean edge".into(), ..Entry::default() };
        e.choose(&SOURCES[source], job);
        for (x, key, (low, high)) in numbers(&e) {
            let v = low.max(high.min(20.));
            put(&mut e, x.name(), &key, &plain(v), (low, high)).unwrap();
        }
        e
    }

    /// Every laser and job goes out to a Studio file and comes back the same.
    #[test]
    fn studio_files_come_back_the_same() {
        for i in 0..SOURCES.len() {
            for job in jobs(i) {
                let e = entry(i, job);
                assert_eq!(e.source(), Some(i), "{}", SOURCES[i].title());
                let Found::Materials(back) = understand(&e.studio(&[e.clone()]).unwrap()).unwrap() else { panic!() };
                assert_eq!(back.len(), 1);
                assert!(back[0].same_setting(&e) && back[0].key() == e.key() && back[0].thickness == Some(3.));
                assert_eq!(back[0].notes, "Works well. Clean edge");
            }
        }
    }

    /// The names and codes match a file that Studio is known to take.
    #[test]
    fn the_file_has_what_studio_reads() {
        let i = SOURCES.iter().position(|x| x.machine == "F2 Ultra UV").unwrap();
        let e = entry(i, FILL);
        let doc: Value = serde_json::from_slice(&unzip(&e.studio(&[]).unwrap(), "materials/material.json").unwrap()).unwrap();
        let (m, p) = (&doc["materials"][0], &doc["materials"][0]["paraSettings"][0]);
        assert_eq!((&p["deviceCode"], &p["laserPowerCode"], &p["laserSourceCode"]), (&"GS009-CLASS-4".into(), &"5".into(), &"uv".into()));
        assert_eq!(p["rawData"], json!({"power": 20, "speed": 20, "repeat": 20, "frequency": 40, "density": 20}));
        assert_eq!(m["thickness"], 3);
        // Studio joins settings by this, so it must be the same for one material and stay a safe number.
        let other = Entry { notes: "x".into(), ..entry(i, CUT) };
        assert_eq!(e.studio_material(), other.studio_material());
        assert_ne!(e.studio_material(), Entry { thickness: Some(4.), ..e.clone() }.studio_material());
        assert!(m["materialId"].as_u64().unwrap() < 1 << 53 && p["id"].as_u64().unwrap() < 1 << 53);
    }

    #[test]
    fn a_photo_setting_keeps_everything() {
        let doc = json!({"_exportedFrom": "atomm", "materials": [{"materialId": "local_a", "name": "Slate", "thickness": null, "precautionCodes": ["a"], "paraSettings": [
            {"id": "local_p", "deviceCode": "GS009-CLASS-4", "laserPowerCode": "5", "laserSourceCode": "uv", "processingModeCode": "LASER_PLANE",
             "processingTypeCode": "BITMAP_ENGRAVING", "rawData": {"power": 75, "powerMinMaxRange": [0, 75], "dpi": 300, "speed": 80, "bitmapMode": "Grayscale"}}]}]});
        let Found::Materials(mut got) = understand(doc.to_string().as_bytes()).unwrap() else { panic!() };
        let mut e = got.remove(0);
        assert_eq!(numbers(&e).iter().map(|n| n.0).collect::<Vec<_>>(), [Setting::Power, Setting::Speed]);
        put(&mut e, "Power", "power", "60.5", (0., 100.)).unwrap();
        assert_eq!((&e.settings["power"], &e.settings["bitmapMode"], &e.settings["powerMinMaxRange"]), (&json!(60.5), &json!("Grayscale"), &json!([0, 60.5])));
        assert_eq!(e.more["precautionCodes"], json!(["a"]));
        let Found::Materials(back) = understand(&e.studio(&[]).unwrap()).unwrap() else { panic!() };
        assert_eq!((&back[0].more, &back[0].settings), (&e.more, &e.settings));
        assert!(put(&mut e, "Speed", "speed", "80.5", (0., 100.)).is_err() && put(&mut e, "Power", "power", "101", (0., 100.)).is_err());
    }

    #[test]
    fn nothing_is_lost_or_doubled() {
        let d = dir("keep");
        let mut lib = Library::open(d.clone());
        let (a, b) = (entry(0, FILL), entry(0, CUT));
        lib.change(|all| all.push(a.clone())).unwrap();
        // A second copy of the app adds another.
        Library::open(d.clone()).change(|all| all.push(b.clone())).unwrap();
        let backup = { let l = Library::open(d.clone()); assert_eq!(l.entries.len(), 2); l.backup(&json!([1])).unwrap() };
        lib.change(|all| all[0].notes = "Changed since".into()).unwrap();
        assert_eq!(lib.entries.len(), 2);
        let Found::Backup(old, tags) = understand(&backup).unwrap() else { panic!() };
        assert_eq!(tags, json!([1]));
        // The one that changed comes back beside the new one. The other is already there.
        assert_eq!(lib.add(old.clone(), true).unwrap(), (1, 1));
        assert_eq!(lib.add(old, true).unwrap(), (0, 2));
        assert!(lib.entries.iter().any(|e| e.notes == "Changed since") && lib.entries.iter().any(|e| e.notes == "Clean edge" && e.job == FILL));
        // A Studio file that has already been brought in isn't added twice.
        let Found::Materials(file) = understand(&b.studio(&[]).unwrap()).unwrap() else { panic!() };
        assert_eq!(lib.add(file, false).unwrap(), (0, 1));
        assert_eq!(std::fs::read_dir(d.join("backups")).unwrap().count(), 1);
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn a_file_it_cannot_read_is_left_alone() {
        let d = dir("bad");
        for (text, restores) in [("{\"version\": 1, \"mat", true), ("{\"version\": 2, \"materials\": []}", false)] {
            std::fs::write(d.join("materials.json"), text).unwrap();
            let mut lib = Library::open(d.clone());
            assert!(lib.problem.is_some() && lib.backup(&Value::Null).is_err());
            assert!(lib.change(Vec::clear).is_err() && lib.add(vec![entry(0, FILL)], false).is_err());
            assert_eq!(std::fs::read_to_string(d.join("materials.json")).unwrap(), text);
            assert_eq!(lib.add(vec![entry(0, FILL)], true).is_ok(), restores);
        }
        // The damaged one is still there to look at.
        assert!(std::fs::read_dir(d.join("backups")).unwrap().flatten().any(|f| f.file_name().to_string_lossy().starts_with("damaged-")));
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn a_newer_apps_extras_survive() {
        let e: Entry = serde_json::from_value(json!({"id": 5, "material": "Oak", "photo": "oak.jpg"})).unwrap();
        assert_eq!(serde_json::to_value(&e).unwrap()["photo"], "oak.jpg");
    }

    #[test]
    fn bad_files_are_refused() {
        let good = entry(0, FILL).studio(&[]).unwrap();
        for bytes in [&b""[..], b"PK", b"{}", b"[]", b"hello", &good[..good.len() / 2], &good[good.len() - 30..]] {
            assert!(understand(bytes).is_err());
        }
        for i in 0..good.len() {
            let mut b = good.clone();
            b[i] ^= 0xff;
            let _ = understand(&b);
        }
    }

    #[test]
    fn thickness_comes_off_the_name() {
        assert_eq!(split_thickness("Birch ply 3 mm"), ("Birch ply".into(), Some(3.)));
        assert_eq!(split_thickness("Slate, 4.5MM"), ("Slate".into(), Some(4.5)));
        for name in ["Slate", "3 mm", "", "comm", "\u{130}mm 3 mm"] {
            assert_eq!(split_thickness(name).1, None, "{name}");
        }
    }
}
