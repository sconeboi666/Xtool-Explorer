//! Makes a branded test tag as an xTool Studio project. It only writes a file: the
//! laser is always started by a person, in Studio. PROTOCOL.md explains the format.
use flate2::{write::DeflateEncoder, Compression, Crc};
use serde_json::{json, Map, Value};
use std::fmt::Write as _;
use std::io::Write as _;
use std::sync::LazyLock;
use ttf_parser::{Face, OutlineBuilder};

const ART: &str = include_str!("grid_art.json");
const TEMPLATE: &str = include_str!("grid_template.json");
/// Each machine's lasers, limits and settings, from its Studio plugin. tools/grid_machines.py makes it.
const MACHINES: &str = include_str!("grid_machines.json");
/// Inter Bold, cut down to European letters. See LICENSE-inter.
const FONT: &[u8] = include_bytes!("../assets/Inter-Bold-subset.otf");
/// The tag's size, in millimetres.
const SIZE: (f64, f64) = (68., 104.);
/// The space for the test shapes: left, top, width and height.
const AREA: (f64, f64, f64, f64) = (16.8, 36., 46.8, 50.3);
const GAP: f64 = 1.2;
/// The logo's height inside a honeycomb cell, as a share of the cell's.
const LOGO: f64 = 0.52;
/// Names and colours of Studio's layers, in the order they should run. On a cut tag, each
/// logo is scored before the cell around it, because the cell can drop out once it's cut.
const LAYERS: [(&str, &str); 4] = [("#00befe", "LABELS"), ("#ff8a00", "LOGOS"), ("#fe0002", "TEST SHAPES"), ("#00b050", "CUT-OUT LINE")];

type Rings = Vec<Vec<(f64, f64)>>;

/// One laser in one machine, with the limits Studio's plugin has for it on flat material.
/// Pairs are for filled engraving, then for cutting.
#[derive(Debug, PartialEq)]
pub struct Source {
    pub machine: String,
    pub name: String,
    /// Whether the machine has other lasers too, so the tag should say which.
    several: bool,
    /// Whether Studio lets it cut. If not, the machine's other laser cuts the outline.
    pub cuts: bool,
    speed: [(u32, u32); 2],
    /// The speeds for scoring, which Studio calls line engraving.
    score: (u32, u32),
    passes: [u32; 2],
    lines: u32,
    /// Only where Studio offers it.
    frequency: [Option<(u32, u32)>; 2],
    frequency_key: String,
    usual: u32,
    /// The air assist's limits, where Studio lets a job set it.
    pub air: Option<(u32, u32)>,
    air_start: [u32; 2],
    /// What the boxes on the screen start with.
    pub start: [Vec<u32>; 2],
    /// Studio's name for working on flat material.
    mode: String,
    /// Where the tag's corner goes on Studio's canvas.
    place: (f64, f64),
    device: Value,
    data: Value,
    /// Studio's usual settings for each way of doing a shape.
    profiles: Value,
}

/// Every laser, with each machine's kept together.
pub static SOURCES: LazyLock<Vec<Source>> = LazyLock::new(|| {
    let all: Value = serde_json::from_str(MACHINES).unwrap_or_default();
    let list = |v: &Value| v.as_array().cloned().unwrap_or_default();
    let number = |v: &Value| v.as_u64().unwrap_or(0) as u32;
    let range = |v: &Value| (number(&v[0]), number(&v[1]));
    let words = |v: &Value| v.as_str().unwrap_or("").to_string();
    let mut out = Vec::new();
    for m in list(&all) {
        let lasers = list(&m["lasers"]);
        for l in &lasers {
            let mut device = m["device"].clone();
            device["power"] = l["power"].clone();
            let two = |name: &str| [l[name][0].clone(), l[name][1].clone()];
            out.push(Source {
                machine: words(&m["name"]),
                name: words(&l["name"]),
                several: lasers.len() > 1,
                cuts: l["cuts"] == true,
                speed: two("speed").each_ref().map(range),
                score: range(&l["score"]),
                passes: two("passes").each_ref().map(number),
                lines: number(&l["lines"]),
                frequency: two("frequency").each_ref().map(|v| v.is_array().then(|| range(v))),
                frequency_key: words(&l["frequencyKey"]),
                usual: number(&l["usual"]),
                air: l["air"].is_array().then(|| range(&l["air"])),
                air_start: two("airStart").each_ref().map(number),
                start: two("start").each_ref().map(|v| list(v).iter().map(number).collect()),
                mode: words(&m["mode"]),
                place: (m["place"][0].as_f64().unwrap_or(0.), m["place"][1].as_f64().unwrap_or(0.)),
                device,
                data: m["data"].clone(),
                profiles: l["profiles"].clone(),
            });
        }
    }
    out
});

pub const FILL: &str = "FILL_VECTOR_ENGRAVING";
pub const CUT: &str = "VECTOR_CUTTING";
/// Marks along a line without going through.
pub const SCORE: &str = "VECTOR_ENGRAVING";

impl Source {
    /// The settings a test can compare with this laser.
    pub fn settings(&self, cut: bool) -> Vec<Setting> {
        // Cutting follows one line, so lines per cm means nothing there.
        Setting::ALL.into_iter().filter(|s| (!cut || *s != Setting::Lines) && (self.frequency[usize::from(cut)].is_some() || *s != Setting::Frequency)).collect()
    }

    /// The lowest and highest that Studio takes. It takes more passes than this on some lasers.
    fn limits(&self, setting: Setting, cut: bool) -> (u32, u32) {
        let job = usize::from(cut);
        match setting {
            Setting::Power => (1, 100),
            Setting::Passes => (1, self.passes[job]),
            Setting::Speed => self.speed[job],
            Setting::Frequency => self.frequency[job].unwrap_or((0, u32::MAX)),
            Setting::Lines => (1, self.lines),
        }
    }

    /// Studio's codes for the machine, and for the laser's watts and colour.
    pub fn codes(&self) -> (&str, &str, &'static str) {
        let (watts, kind) = self.name.split_once("W ").unwrap_or((&self.name, ""));
        let light = match kind {
            "Blue" => "blue",
            "UV" => "uv",
            "CO2" => "co2",
            _ => "red",
        };
        (self.device["deviceCode"].as_str().unwrap_or(""), watts, light)
    }

    pub fn mode(&self) -> &str {
        &self.mode
    }

    /// Studio's name for a setting of this laser, with the lowest and highest it takes.
    /// None where Studio doesn't offer it for the job.
    pub fn offers(&self, setting: Setting, job: &str) -> Option<(&str, (u32, u32))> {
        let cut = usize::from(job == CUT);
        match setting {
            Setting::Power => Some(("power", (1, 100))),
            Setting::Speed => Some(("speed", if job == SCORE { self.score } else { self.speed[cut] })),
            // Studio takes more than this, but not on every laser.
            Setting::Passes => Some(("repeat", (1, self.passes[cut]))),
            Setting::Frequency => self.frequency[cut].map(|f| (self.frequency_key.as_str(), f)),
            Setting::Lines => (job == FILL).then_some(("density", (1, self.lines))),
        }
    }

    /// The settings that tell Studio which laser a saved setting is for.
    pub fn choice(&self, job: &str) -> Map<String, Value> {
        let all = self.profiles[job].as_object().cloned().unwrap_or_default();
        let mopa = self.name.ends_with("MOPA");
        all.into_iter().filter(|(k, _)| ["laser", "processingLightSource", "processHead"].contains(&k.as_str()) || mopa && k == "pulseWidth").collect()
    }

    /// The machine, and the laser if it could be more than one.
    pub fn title(&self) -> String {
        if self.several { format!("{} {}", self.machine, self.name) } else { self.machine.clone() }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Laser {
    pub power: u32,
    pub speed: u32,
    pub passes: u32,
    /// In kHz.
    pub frequency: u32,
    /// Lines per cm. Only engraving uses it.
    pub lines: u32,
    /// Air assist, in percent. Only used where Studio offers it.
    pub air: u32,
}

impl Laser {
    /// For the lettering and the outline, with Studio's own starting point for the rest.
    pub fn plain(source: &Source, cut: bool, power: u32, speed: u32, passes: u32) -> Self {
        Self { power, speed, passes, frequency: source.usual, lines: source.lines.min(300), air: source.air_start[usize::from(cut)] }
    }
}

/// What a grid can compare. Studio's own test grid offers the same ones.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Setting {
    Power,
    Speed,
    Passes,
    Frequency,
    Lines,
}

impl Setting {
    pub const ALL: [Self; 5] = [Self::Power, Self::Speed, Self::Passes, Self::Frequency, Self::Lines];

    pub fn name(self) -> &'static str {
        ["Power", "Speed", "Passes", "Frequency", "Lines per cm"][self as usize]
    }

    /// As the heading on the tag.
    fn heading(self) -> &'static str {
        ["POWER %", "SPEED mm/s", "PASSES", "FREQUENCY kHz", "LINES PER CM"][self as usize]
    }

    fn of(self, l: &mut Laser) -> &mut u32 {
        match self {
            Self::Power => &mut l.power,
            Self::Speed => &mut l.speed,
            Self::Passes => &mut l.passes,
            Self::Frequency => &mut l.frequency,
            Self::Lines => &mut l.lines,
        }
    }

    fn read(self, mut l: Laser) -> u32 {
        *self.of(&mut l)
    }

    fn words(self, v: u32) -> String {
        match self {
            Self::Power => format!("{v}% power"),
            Self::Speed => format!("{v} mm/s"),
            Self::Passes => format!("{v} pass{}", if v == 1 { "" } else { "es" }),
            Self::Frequency => format!("{v} kHz"),
            Self::Lines => format!("{v} lines/cm"),
        }
    }
}

/// One side of the grid: what changes along it, and its first and last values.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Axis {
    pub setting: Setting,
    pub range: (u32, u32),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Spec {
    pub source: &'static Source,
    pub cut: bool,
    pub material: String,
    /// From the left column to the right one.
    pub across: Axis,
    /// From the top row to the bottom one.
    pub down: Axis,
    pub columns: u32,
    pub rows: u32,
    /// What every test shape uses for the settings that don't change.
    pub fixed: Laser,
    pub labels: Laser,
    /// For scoring the logo in each cell. Only a cut tag uses it.
    pub logo: Laser,
    /// The cut-out line: the hole and the tag's edge.
    pub outline: Laser,
}

struct Cell {
    laser: Laser,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}

/// Everything on the tag, in millimetres from its top left corner.
pub struct Tag {
    spec: Spec,
    labels: Rings,
    cells: Vec<Cell>,
    hole: Rings,
    edge: Rings,
}

/// Even steps from one value to the other.
fn steps((from, to): (u32, u32), n: u32) -> Vec<u32> {
    let (a, b) = (f64::from(from), f64::from(to));
    (0..n).map(|i| (a + (b - a) * f64::from(i) / f64::from((n - 1).max(1))).round() as u32).collect()
}

impl Spec {
    fn check(&self) -> Result<(), String> {
        let within = |name: &str, v: u32, low: u32, high: u32| {
            if (low..=high).contains(&v) { Ok(()) } else { Err(format!("{name} must be from {low} to {high}")) }
        };
        if self.cut && !self.source.cuts {
            return Err(format!("Studio doesn\u{2019}t let the {} cut. Choose Engrave, or another laser.", self.source.title()));
        }
        let settings = self.source.settings(self.cut);
        if let Some(axis) = [self.across, self.down].iter().find(|a| !settings.contains(&a.setting)) {
            return Err(format!("{} can\u{2019}t be tested with this laser and job.", axis.setting.name()));
        }
        within("Columns", self.columns, 2, 8)?;
        within("Rows", self.rows, 2, 8)?;
        if self.across.setting == self.down.setting {
            return Err("Choose a different setting for across and down.".into());
        }
        for setting in settings {
            let (low, high) = self.source.limits(setting, self.cut);
            let check = |v: u32| within(setting.name(), v, low, high);
            match [(self.across, self.columns), (self.down, self.rows)].into_iter().find(|(a, _)| a.setting == setting) {
                Some((axis, n)) => {
                    check(axis.range.0)?;
                    check(axis.range.1)?;
                    let mut all = steps(axis.range, n);
                    all.dedup();
                    if all.len() < n as usize {
                        return Err(format!("The {} range is too small for {n} different steps. Widen it, or use fewer.", setting.name().to_lowercase()));
                    }
                }
                None => check(setting.read(self.fixed))?,
            }
        }
        // The lettering is always engraved and the outline is always cut, and their speed limits differ.
        for (what, laser, cut) in [("Lettering", self.labels, false), ("Cut-out", self.outline, true)] {
            for setting in [Setting::Power, Setting::Speed, Setting::Passes] {
                let (low, high) = self.source.limits(setting, cut);
                within(&format!("{what} {}", setting.name().to_lowercase()), setting.read(laser), low, high)?;
            }
        }
        if self.cut {
            within("Logo power", self.logo.power, 1, 100)?;
            within("Logo speed", self.logo.speed, self.source.score.0, self.source.score.1)?;
        }
        if let Some((low, high)) = self.source.air {
            within("Air assist", self.fixed.air, low, high)?;
        }
        Ok(())
    }

    fn file(&self) -> String {
        let material: String = self.material.trim().chars().map(|c| if c.is_alphanumeric() { c } else { '-' }).collect();
        let kind = if self.cut { "cut" } else { "engrave" };
        let [a, b] = [self.across, self.down].map(|x| x.setting.name().split(' ').next().unwrap_or("").to_lowercase());
        let laser: String = self.source.title().chars().filter(|c| !"()".contains(*c)).map(|c| if c == ' ' { '-' } else { c }).collect();
        format!("HRBCrafts-{laser}-{kind}-{a}-{b}{}{}.xs", if material.is_empty() { "" } else { "-" }, material)
    }
}

/// Collects a letter's outline, with its curves turned into short straight lines.
struct Pen {
    rings: Rings,
    scale: f64,
    x: f64,
    y: f64,
    last: (f64, f64),
}

impl Pen {
    fn curve(&mut self, points: &[(f64, f64)]) {
        let mut all = vec![self.last];
        all.extend_from_slice(points);
        for i in 1..=8 {
            let (t, mut q) = (f64::from(i) / 8., all.clone());
            while q.len() > 1 {
                q = q.windows(2).map(|w| (w[0].0 + (w[1].0 - w[0].0) * t, w[0].1 + (w[1].1 - w[0].1) * t)).collect();
            }
            self.add(q[0]);
        }
        self.last = points[points.len() - 1];
    }

    fn add(&mut self, (x, y): (f64, f64)) {
        self.last = (x, y);
        let point = (self.x + x * self.scale, self.y - y * self.scale);
        if let Some(ring) = self.rings.last_mut() {
            ring.push(point);
        }
    }
}

fn pt(x: f32, y: f32) -> (f64, f64) {
    (x.into(), y.into())
}

impl OutlineBuilder for Pen {
    fn move_to(&mut self, x: f32, y: f32) {
        self.rings.push(Vec::new());
        self.add(pt(x, y));
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.add(pt(x, y));
    }
    fn quad_to(&mut self, a: f32, b: f32, x: f32, y: f32) {
        self.curve(&[pt(a, b), pt(x, y)]);
    }
    fn curve_to(&mut self, a: f32, b: f32, c: f32, d: f32, x: f32, y: f32) {
        self.curve(&[pt(a, b), pt(c, d), pt(x, y)]);
    }
    fn close(&mut self) {}
}

/// A line of text as outlines, and how wide it is. `y` is the line the letters stand on.
fn text(words: &str, x: f64, y: f64, size: f64) -> Result<(Rings, f64), String> {
    let face = Face::parse(FONT, 0).map_err(|e| e.to_string())?;
    let mut pen = Pen { rings: Vec::new(), scale: size / f64::from(face.units_per_em()), x, y, last: (0., 0.) };
    for c in words.chars() {
        let glyph = face.glyph_index(c).ok_or_else(|| format!("The tag can\u{2019}t show \u{201c}{c}\u{201d}. Use ordinary letters and numbers."))?;
        face.outline_glyph(glyph, &mut pen);
        pen.x += f64::from(face.glyph_hor_advance(glyph).unwrap_or(0)) * pen.scale;
    }
    let width = pen.x - x;
    Ok((pen.rings, width))
}

/// Text placed by its left (0), middle (0.5) or right (1).
fn put(out: &mut Rings, words: &str, x: f64, y: f64, size: f64, side: f64) -> Result<(), String> {
    let (_, width) = text(words, 0., 0., size)?;
    out.extend(text(words, x - width * side, y, size)?.0);
    Ok(())
}

fn block(x: f64, y: f64, w: f64, h: f64) -> Vec<(f64, f64)> {
    vec![(x, y), (x + w, y), (x + w, y + h), (x, y + h)]
}

fn art(name: &str) -> Rings {
    let all: Value = serde_json::from_str(ART).unwrap_or_default();
    all[name].as_str().unwrap_or("").split('Z').filter(|r| !r.is_empty()).map(|ring| {
        ring.trim_start_matches('M').split('L').filter_map(|p| {
            let (x, y) = p.split_once(' ')?;
            Some((x.parse().ok()?, y.parse().ok()?))
        }).collect()
    }).collect()
}

fn path(rings: &Rings, (dx, dy): (f64, f64)) -> String {
    let mut out = String::new();
    for ring in rings {
        for (i, (x, y)) in ring.iter().enumerate() {
            let _ = write!(out, "{}{:.3} {:.3}", if i == 0 { 'M' } else { 'L' }, x + dx, y + dy);
        }
        out.push('Z');
    }
    out
}

/// Left, top, right and bottom.
fn bounds(rings: &Rings) -> (f64, f64, f64, f64) {
    rings.iter().flatten().fold((f64::MAX, f64::MAX, f64::MIN, f64::MIN), |b, p| {
        (b.0.min(p.0), b.1.min(p.1), b.2.max(p.0), b.3.max(p.1))
    })
}

/// The logo at its place in a cell. Art for it is one unit high, round its own middle.
fn logo(c: &Cell) -> Rings {
    let size = c.h * LOGO;
    art("mark").into_iter().map(|r| r.into_iter().map(|(x, y)| (c.x + c.w / 2. + x * size, c.y + c.h / 2. + y * size)).collect()).collect()
}

fn hexagon(c: &Cell) -> Vec<(f64, f64)> {
    let (l, m, r) = (c.x, c.x + c.w / 2., c.x + c.w);
    let (a, b) = (c.y + c.h / 4., c.y + c.h * 0.75);
    vec![(m, c.y), (r, a), (r, b), (m, c.y + c.h), (l, b), (l, a)]
}

fn random<const N: usize>() -> Result<[u8; N], String> {
    let mut b = [0; N];
    getrandom::fill(&mut b).map_err(|e| e.to_string())?;
    Ok(b)
}

fn uuid() -> Result<String, String> {
    let mut b: [u8; 16] = random()?;
    b[6] = b[6] & 0x0f | 0x40;
    b[8] = b[8] & 0x3f | 0x80;
    let h: String = b.iter().map(|x| format!("{x:02x}")).collect();
    Ok(format!("{}-{}-{}-{}-{}", &h[..8], &h[8..12], &h[12..16], &h[16..20], &h[20..]))
}

fn short(kind: &str) -> Result<String, String> {
    const LETTERS: &[u8; 62] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";
    let b: [u8; 12] = random()?;
    Ok(format!("{kind}:{}", b.iter().map(|x| LETTERS[*x as usize % 62] as char).collect::<String>()))
}

impl Tag {
    pub fn new(mut spec: Spec) -> Result<Self, String> {
        spec.material = spec.material.trim().to_string();
        spec.check()?;
        let mut l = [art("frame"), art("logo")].concat();
        put(&mut l, if spec.cut { "CUT" } else { "ENGRAVE" }, 12.8, 31.2, 2.4, 0.5)?;
        // Sideways: turn it round its own middle.
        let mut side = Vec::new();
        put(&mut side, spec.down.setting.heading(), 0., 0., 2.4, 0.5)?;
        l.extend(side.into_iter().map(|r| r.into_iter().map(|(x, y)| (6.4 + y, 59.6 - x)).collect()));

        let (across, down_by) = (steps(spec.across.range, spec.columns), steps(spec.down.range, spec.rows));
        let fit = |space: f64, n: u32| (space - GAP * f64::from(n - 1)) / f64::from(n);
        // A regular hexagon standing on its point.
        const TALL: f64 = 1.154_700_538;
        let h = fit(AREA.3, spec.rows).min(fit(AREA.2, spec.columns) * TALL).min(7.8);
        let w = h / TALL;
        let (step, down) = (w + GAP, h + GAP);
        // Fewer columns sit in the middle of the space.
        let left = AREA.0 + (AREA.2 - step * f64::from(spec.columns) + GAP) / 2.;
        put(&mut l, spec.across.setting.heading(), left + (step * f64::from(spec.columns) - GAP) / 2., 31.2, 2.4, 0.5)?;
        // Long numbers get smaller, so that neighbours don't touch.
        let mut size = 2.6_f64.min(step * 0.42);
        for v in &across {
            size = size.min((step - 0.8) / text(&v.to_string(), 0., 0., 1.)?.1);
        }
        for (c, v) in across.iter().enumerate() {
            put(&mut l, &v.to_string(), left + step * c as f64 + w / 2., 34.4, size, 0.5)?;
        }
        let mut cells = Vec::new();
        for (r, v) in down_by.iter().enumerate() {
            let y = AREA.1 + down * r as f64;
            put(&mut l, &v.to_string(), left - 1.4, y + h / 2. + 0.95, 2.6, 1.)?;
            cells.extend(across.iter().enumerate().map(|(c, u)| {
                let mut laser = spec.fixed;
                *spec.across.setting.of(&mut laser) = *u;
                *spec.down.setting.of(&mut laser) = *v;
                Cell { laser, x: left + step * c as f64, y, w, h }
            }));
        }

        l.push(block(6., 88.24, 56., 0.32));
        put(&mut l, "Material", 6., 92.6, 2.4, 0.)?;
        if spec.material.is_empty() {
            // Left as a line to write on.
            l.push(block(17.2, 92.6, 44.8, 0.24));
        } else {
            let (_, width) = text(&spec.material, 0., 0., 2.4)?;
            let fit = 2.4 * (44.8 / width).min(1.);
            if fit < 1.5 {
                return Err("The material name is too long for the tag. Try a shorter one.".into());
            }
            put(&mut l, &spec.material, 17.2, 92.6, fit, 0.)?;
        }
        // Everything that stays the same, so the tag still makes sense years later.
        let mut same = spec.source.title();
        for setting in spec.source.settings(spec.cut).into_iter().filter(|x| ![spec.across.setting, spec.down.setting].contains(x)) {
            same += "  ";
            same += &setting.words(setting.read(spec.fixed));
        }
        if spec.source.air.is_some() {
            same += &format!("  {}% air", spec.fixed.air);
        }
        let (_, width) = text(&same, 0., 0., 2.4)?;
        put(&mut l, &same, 6., 96.6, 2.4 * (56. / width).min(1.), 0.)?;
        put(&mut l, "github.com/sconeboi666", 62., 99.8, 2.2, 1.)?;
        Ok(Self { spec, labels: l, cells, hole: art("hole"), edge: art("tag") })
    }

    /// A name for the saved file.
    pub fn file(&self) -> String {
        self.spec.file()
    }

    /// The tag on a piece of wood. How dark each cell looks is only a guess.
    fn svg(&self) -> String {
        let (w, h) = (SIZE.0 + 8., SIZE.1 + 8.);
        let outline = path(&self.edge, (4., 4.)) + &path(&self.hole, (4., 4.));
        let mut o = format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {w} {h}\" width=\"{w}\" height=\"{h}\"><defs>\
             <linearGradient id=\"w\" x1=\"0\" y1=\"0\" x2=\"1\" y2=\".12\"><stop offset=\"0\" stop-color=\"#ecd2a4\"/>\
             <stop offset=\".45\" stop-color=\"#e2c18a\"/><stop offset=\".7\" stop-color=\"#e8cb99\"/><stop offset=\"1\" stop-color=\"#dfbd86\"/></linearGradient>\
             <clipPath id=\"c\"><path clip-rule=\"evenodd\" d=\"{outline}\"/></clipPath></defs>");
        for (i, alpha) in [0.05, 0.07, 0.1].iter().enumerate() {
            let d = 1.5 - i as f64 * 0.5;
            let shade = path(&self.edge, (4. + d * 0.3, 4. + d)) + &path(&self.hole, (4. + d * 0.3, 4. + d));
            let _ = write!(o, "<path fill=\"#000\" fill-opacity=\"{alpha}\" fill-rule=\"evenodd\" d=\"{shade}\"/>");
        }
        let _ = write!(o, "<path fill=\"url(#w)\" fill-rule=\"evenodd\" d=\"{outline}\"/><g clip-path=\"url(#c)\" fill=\"none\" stroke=\"#9a6a35\">");
        // Long wavy lines for the grain, bending round one knot.
        for i in 0..46 {
            let n = f64::from(i);
            let base = n * 1.7 + (n * 2.3).sin() * 0.6;
            let mut d = String::new();
            for j in 0..=28 {
                let y = f64::from(j) * 4.;
                let away = base - 58.;
                let knot = 2.6 * away.signum() * (-(away / 7.).powi(2) - ((y - 84.) / 11.).powi(2)).exp();
                let _ = write!(d, "{}{:.2} {:.2}", if j == 0 { 'M' } else { 'L' }, base + (y / 19. + n * 0.35).sin() * 0.9 + knot, y);
            }
            let _ = write!(o, "<path d=\"{d}\" stroke-width=\"{:.2}\" stroke-opacity=\"{:.2}\"/>",
                0.16 + 0.22 * (n * 1.9).sin().abs(), 0.12 + 0.16 * (n * 3.1).sin().abs());
        }
        o.push_str("</g>");
        let ink = "#33241a";
        let _ = write!(o, "<path fill=\"none\" stroke=\"{ink}\" stroke-width=\".25\" d=\"{outline}\"/>\
            <path fill=\"{ink}\" fill-rule=\"evenodd\" d=\"{}\"/>", path(&self.labels, (4., 4.)));
        let heat = |c: &Cell| {
            let l = c.laser;
            let pulses = if self.spec.source.frequency[usize::from(self.spec.cut)].is_some() { f64::from(l.frequency) } else { 1. };
            let lines = if self.spec.cut { 1. } else { f64::from(l.lines) };
            f64::from(l.power) * f64::from(l.passes) * lines / f64::from(l.speed).powf(0.55) / pulses.powf(0.3)
        };
        let (low, high) = self.cells.iter().fold((f64::MAX, f64::MIN), |b, c| (b.0.min(heat(c)), b.1.max(heat(c))));
        for c in &self.cells {
            let (cell, mark) = (path(&vec![hexagon(c)], (4., 4.)), path(&logo(c), (4., 4.)));
            let _ = if self.spec.cut {
                write!(o, "<path d=\"{cell}\" fill=\"none\" stroke=\"{ink}\" stroke-width=\".25\"/>\
                    <path d=\"{mark}\" fill=\"none\" stroke=\"{ink}\" stroke-width=\".12\" stroke-opacity=\".6\"/>")
            } else {
                let dark = 0.14 + 0.82 * (heat(c) - low) / (high - low).max(1e-9);
                write!(o, "<path d=\"{cell}{mark}\" fill=\"{ink}\" fill-rule=\"evenodd\" fill-opacity=\"{dark:.2}\"/>")
            };
        }
        o + "</svg>"
    }

    /// A PNG picture, with this many dots to each millimetre.
    pub fn picture(&self, dots: f32) -> Result<Vec<u8>, String> {
        use resvg::{render, tiny_skia, usvg};
        let tree = usvg::Tree::from_str(&self.svg(), &usvg::Options::default()).map_err(|e| e.to_string())?;
        let size = tree.size().to_int_size().scale_by(dots).ok_or("The picture has no size")?;
        let mut map = tiny_skia::Pixmap::new(size.width(), size.height()).ok_or("The picture has no size")?;
        render(&tree, tiny_skia::Transform::from_scale(dots, dots), &mut map.as_mut());
        map.encode_png().map_err(|e| e.to_string())
    }

    /// The whole xTool Studio project file.
    pub fn project(&self) -> Result<Vec<u8>, String> {
        self.pack(self.picture(6.)?)
    }

    fn pack(&self, cover: Vec<u8>) -> Result<Vec<u8>, String> {
        let source = self.spec.source;
        let t: Value = serde_json::from_str(TEMPLATE).map_err(|e| e.to_string())?;
        let place = source.place;
        let (canvas, project) = (uuid()?, uuid()?);
        let now = chrono::Utc::now().timestamp_millis();

        let (mut profiles, mut kinds) = (Map::new(), Vec::new());
        for (kind, values) in source.profiles.as_object().into_iter().flatten() {
            let id = short("profile")?;
            kinds.push((kind.clone(), id.clone()));
            profiles.insert(id.clone(), json!({"id": id, "processingType": kind, "values": values}));
        }

        let (mut shapes, mut patches, mut bindings) = (Vec::new(), Map::new(), Vec::new());
        let mut add = |kind: &str, layer: usize, laser: Laser, (x, y): (f64, f64), more: Value| -> Result<(), String> {
            let name = if kind == FILL { "fill" } else { "cut" };
            let (id, colour) = (uuid()?, LAYERS[layer].0);
            let mut shape = t[name].clone();
            let about = json!({"id": id, "groupTag": uuid()?, "zOrder": shapes.len() + 1, "layerTag": colour, "layerColor": colour,
                "x": x, "y": y, "offsetX": x, "offsetY": y, "transform": [1, 0, 0, 1, x, y]});
            if let Some(o) = shape.as_object_mut() {
                o.retain(|k, _| !["radius", "maxRadius", "primitiveCornerData"].contains(&k.as_str()));
                for part in [about, more] {
                    o.extend(part.as_object().cloned().unwrap_or_default());
                }
            }
            shapes.push(shape);
            let mut settings = source.profiles[kind].clone();
            settings["power"] = laser.power.into();
            settings["speed"] = laser.speed.into();
            settings["repeat"] = laser.passes.into();
            if kind != SCORE && source.frequency[usize::from(kind == CUT)].is_some() {
                settings[&source.frequency_key] = laser.frequency.into();
            }
            if source.air.is_some() {
                settings["airPump"] = laser.air.into();
            }
            if kind == FILL {
                settings["density"] = laser.lines.into();
            }
            let (patch, binding) = (short("patch")?, short("binding")?);
            // Studio also keeps an empty entry for each other way of doing the shape.
            for (_, profile) in kinds.iter().filter(|k| k.0 != kind) {
                bindings.push(json!({"bindingId": short("binding")?, "canvasId": canvas, "mode": source.mode, "baseProfileId": profile, "displayIds": [], "shadowOf": binding}));
            }
            let profile = kinds.iter().find(|k| k.0 == kind).map(|k| k.1.clone()).ok_or("The project template is damaged")?;
            patches.insert(patch.clone(), json!({"id": patch, "profileId": profile, "source": "custom", "overrides": settings}));
            bindings.push(json!({"bindingId": binding, "canvasId": canvas, "mode": source.mode, "baseProfileId": profile, "patchIds": [patch], "displayIds": [id]}));
            Ok(())
        };
        // Studio puts a path's top left corner at x and y, so its own points start at 0, 0.
        let shape = |rings: &Rings| {
            let b = bounds(rings);
            let (x, y) = (b.0 + place.0, b.1 + place.1);
            ((x, y), json!({"type": "PATH", "dPath": path(rings, (-b.0, -b.1)), "fillRule": "evenodd", "graphicX": x, "graphicY": y,
                "isCompoundPath": rings.len() > 1, "pathCornerData": null, "width": b.2 - b.0, "height": b.3 - b.1}))
        };
        let (at, labels) = shape(&self.labels);
        add(FILL, 0, self.spec.labels, at, labels)?;
        for c in self.cells.iter().filter(|_| self.spec.cut) {
            let (at, mark) = shape(&logo(c));
            add(SCORE, 1, self.spec.logo, at, mark)?;
        }
        for c in &self.cells {
            let mut rings = vec![hexagon(c)];
            if !self.spec.cut {
                // The logo is left bare, so it shows against the engraving.
                rings.extend(logo(c));
            }
            let (at, cell) = shape(&rings);
            add(if self.spec.cut { CUT } else { FILL }, 2, c.laser, at, cell)?;
        }
        for rings in [&self.hole, &self.edge] {
            let (at, cut) = shape(rings);
            add(CUT, 3, self.spec.outline, at, cut)?;
        }

        let mut head = t["project"].clone();
        head["projectId"] = project.clone().into();
        head["projectTraceID"] = project.clone().into();
        head["customProjectData"]["projectTraceID"] = project.into();
        head["projectName"] = self.spec.file().trim_end_matches(".xs").into();
        head["activeCanvasId"] = canvas.clone().into();
        head["modules"] = json!({"canvases": [canvas], "devices": [source.device["id"]]});
        head["activeDeviceId"] = source.device["id"].clone();
        head["schemaMeta"]["migratedAt"] = now.into();
        head["versionInfo"]["savedAt"] = now.into();
        head["created"] = now.into();
        head["modify"] = now.into();
        let mut sheet = t["canvas"].clone();
        sheet["id"] = canvas.clone().into();
        sheet["chunkLayout"]["displayCount"] = shapes.len().into();
        let used: Vec<_> = LAYERS.iter().filter(|l| self.spec.cut || l.1 != "LOGOS").collect();
        for (i, (colour, name)) in used.iter().enumerate() {
            // Studio's list has the highest order at the top.
            sheet["layerData"][*colour] = json!({"name": format!("{} {name}", i + 1), "order": used.len() - i, "visible": true});
        }
        let mut data = source.data.clone();
        // Run the layers one after another, not in whatever order is quickest.
        data["pathPlanning"] = "custom".into();
        data["isProcessByLayer"] = true.into();
        let mut device = source.device.clone();
        for (key, value) in t["device"].as_object().into_iter().flatten() {
            device[key] = value.clone();
        }
        device["processing"][&canvas] = json!({"id": canvas, "activeMode": source.mode, "modes": {&source.mode: {
            "ignoredDisplayIds": [], "data": data, "profileRefs": kinds.iter().map(|k| &k.1).collect::<Vec<_>>(), "patches": patches, "bindings": bindings}}});

        let page = |v: &Value| serde_json::to_vec_pretty(v).unwrap_or_default();
        zip(&[
            ("meta/persistence-meta.json".into(), page(&t["meta"])),
            ("project.json".into(), page(&head)),
            ("profiles.json".into(), page(&json!({"profiles": profiles}))),
            (format!("canvases/{canvas}.json"), page(&sheet)),
            (format!("canvases/{canvas}/displays-0.json"), page(&json!({"canvasId": canvas, "chunkIndex": 0, "displays": shapes}))),
            (format!("devices/device-{}.json", source.device["id"].as_str().unwrap_or("")), page(&device)),
            ("resources/project-cover.png.meta.json".into(), page(&t["cover"])),
            ("resources/project-cover.png".into(), cover),
            (".format".into(), t["format"].as_str().unwrap_or("v2").as_bytes().to_vec()),
        ])
        .map_err(|e| e.to_string())
    }
}

/// A plain zip file, which is what a Studio project is.
pub fn zip(files: &[(String, Vec<u8>)]) -> std::io::Result<Vec<u8>> {
    let (mut out, mut index) = (Vec::new(), Vec::new());
    for (name, bytes) in files {
        let mut crc = Crc::new();
        crc.update(bytes);
        let mut packed = DeflateEncoder::new(Vec::new(), Compression::default());
        packed.write_all(bytes)?;
        let packed = packed.finish()?;
        // Version, flags (names are UTF-8), deflate, then a fixed date of 1 January 2026.
        let mut about = Vec::new();
        for v in [20u16, 0x800, 8, 0, 0x5c21] {
            about.extend(v.to_le_bytes());
        }
        for v in [crc.sum(), packed.len() as u32, bytes.len() as u32] {
            about.extend(v.to_le_bytes());
        }
        about.extend((name.len() as u16).to_le_bytes());
        about.extend([0, 0]);
        index.extend(b"PK\x01\x02\x14\0");
        index.extend(&about);
        index.extend([0; 10]);
        index.extend((out.len() as u32).to_le_bytes());
        index.extend(name.as_bytes());
        out.extend(b"PK\x03\x04");
        out.extend(about);
        out.extend(name.as_bytes());
        out.extend(packed);
    }
    let (start, count) = (out.len() as u32, files.len() as u16);
    out.extend(&index);
    out.extend(b"PK\x05\x06\0\0\0\0");
    out.extend(count.to_le_bytes());
    out.extend(count.to_le_bytes());
    out.extend((index.len() as u32).to_le_bytes());
    out.extend(start.to_le_bytes());
    out.extend([0, 0]);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn axis(setting: Setting, from: u32, to: u32) -> Axis {
        Axis { setting, range: (from, to) }
    }

    fn spec(cut: bool) -> Spec {
        let low = Laser::plain(&SOURCES[0], false, 1, 3000, 1);
        Spec { source: &SOURCES[0], cut, material: "Birch ply 3 mm".into(), across: axis(Setting::Power, 10, 60), down: axis(Setting::Speed, 3000, 500), columns: 6, rows: 6, fixed: Laser::plain(&SOURCES[0], false, 30, 1000, 1), labels: low, logo: Laser { power: 7, ..low }, outline: low }
    }

    #[test]
    fn steps_are_even_and_keep_their_ends() {
        assert_eq!(steps((10, 60), 6), [10, 20, 30, 40, 50, 60]);
        assert_eq!(steps((3000, 500), 6), [3000, 2500, 2000, 1500, 1000, 500]);
    }

    #[test]
    fn bad_settings_are_refused() {
        for change in [
            (|s| s.columns = 9) as fn(&mut Spec), |s| s.rows = 1, |s| s.across.range.1 = 101, |s| s.across.range.0 = 0, |s| s.down.range.0 = 15001,
            |s| s.across.range = (10, 12), |s| s.fixed.passes = 0, |s| s.fixed.frequency = 39, |s| s.fixed.frequency = 151, |s| s.fixed.lines = 801,
            |s| s.down = s.across, |s| s.across = axis(Setting::Lines, 100, 801), |s| { s.cut = true; s.across = axis(Setting::Lines, 100, 600) }, |s| s.material = "\u{6728}".into(), |s| s.material = "W".repeat(60), |s| s.outline.power = 0,
        ] {
            let mut s = spec(false);
            change(&mut s);
            assert!(Tag::new(s.clone()).is_err(), "{s:?}");
        }
    }

    /// Whatever the grid's size, nothing overlaps or leaves the tag's frame.
    #[test]
    fn everything_fits() {
        let pairs = [(axis(Setting::Power, 30, 100), axis(Setting::Speed, 15000, 10000)), (axis(Setting::Speed, 15000, 10000), axis(Setting::Frequency, 40, 150)), (axis(Setting::Lines, 100, 800), axis(Setting::Passes, 1, 100))];
        for (columns, rows) in (2..=8).flat_map(|c| (2..=8).map(move |r| (c, r))) {
            let (across, down) = pairs[(columns + rows) as usize % 3];
            let tag = Tag::new(Spec { columns, rows, across, down, ..spec(false) }).unwrap();
            assert_eq!(tag.cells.len() as u32, columns * rows);
            let badge = bounds(&art("logo"));
            assert!(badge.0 > 25. && badge.2 < 43. && badge.1 > 12. && badge.3 < 28.);
            // Past the frame and the logo, every ring is a letter or a line.
            let words = &tag.labels[art("frame").len() + art("logo").len()..];
            for ring in words {
                let b = bounds(&vec![ring.clone()]);
                assert!(b.0 > 3. && b.2 < 65. && b.1 > 10. && b.3 < 101., "{columns}x{rows} {b:?}");
                for c in &tag.cells {
                    assert!(b.2 < c.x || b.0 > c.x + c.w || b.3 < c.y || b.1 > c.y + c.h, "{columns}x{rows} {b:?}");
                }
            }
            for c in &tag.cells {
                assert!(c.x > 3. && c.x + c.w < 65. && c.y + c.h < 88.);
                assert!((c.h / c.w - 1.1547).abs() < 0.001);
                // The logo stays inside the hexagon's sloping sides.
                for (x, y) in logo(c).into_iter().flatten() {
                    let (dx, dy) = ((x - c.x - c.w / 2.).abs(), (y - c.y - c.h / 2.).abs());
                    assert!(dx < c.w * 0.46 && dy + dx * 0.577 < c.h * 0.47, "{dx} {dy}");
                }
            }
        }
    }

    #[test]
    fn each_cell_keeps_its_own_settings() {
        for cut in [false, true] {
            let bytes = Tag::new(spec(cut)).unwrap().project().unwrap();
            let files = unzip(&bytes);
            let read = |end: &str| serde_json::from_slice::<Value>(&files.iter().find(|f| f.0.ends_with(end)).unwrap().1).unwrap();
            let (shapes, device, head, profiles) = (read("displays-0.json"), read("CLASS-4-1.json"), read("project.json"), read("profiles.json"));
            let shapes = shapes["displays"].as_array().unwrap();
            // A cut tag has a scored logo for each cell too, before all the cells.
            let logos = if cut { 36 } else { 0 };
            assert_eq!(shapes.len(), 39 + logos);
            let mode = &device["processing"][head["activeCanvasId"].as_str().unwrap()]["modes"]["LASER_PLANE"];
            let look = |shape: &Value| {
                let b = mode["bindings"].as_array().unwrap().iter().find(|b| b["displayIds"][0] == shape["id"]).unwrap();
                let p = &mode["patches"][b["patchIds"][0].as_str().unwrap()];
                (p["overrides"]["power"].as_u64().unwrap(), p["overrides"]["speed"].as_u64().unwrap(),
                    profiles["profiles"][b["baseProfileId"].as_str().unwrap()]["processingType"].as_str().unwrap().to_string())
            };
            let kind = if cut { "VECTOR_CUTTING" } else { "FILL_VECTOR_ENGRAVING" };
            assert_eq!(look(&shapes[logos + 1]), (10, 3000, kind.into()));
            assert_eq!(look(&shapes[logos + 36]), (60, 500, kind.into()));
            assert_eq!(look(&shapes[0]), (1, 3000, "FILL_VECTOR_ENGRAVING".into()));
            assert_eq!(look(&shapes[logos + 38]), (1, 3000, "VECTOR_CUTTING".into()));
            // Every logo is scored the same way, whatever its cell is testing.
            assert!(shapes[1..=logos].iter().all(|s| look(s) == (7, 3000, "VECTOR_ENGRAVING".into())));
            // The mistake from the first try: a path has to say where its corner goes.
            assert_eq!((shapes[logos + 38]["x"].as_f64(), shapes[logos + 38]["y"].as_f64()), (Some(66.), Some(48.)));
        }
    }

    /// Any two settings can be compared, and the rest stay as they were set.
    #[test]
    fn every_pair_reaches_the_file() {
        let range = |x: Setting| [(10, 60), (3000, 500), (1, 6), (40, 140), (100, 600)][x as usize];
        for (cut, a, b) in [false, true].into_iter().flat_map(|c| Setting::ALL.into_iter().flat_map(move |a| Setting::ALL.map(|b| (c, a, b)))) {
            let wrong = a == b || cut && (a == Setting::Lines || b == Setting::Lines);
            let fixed = Laser { power: 33, speed: 777, passes: 9, frequency: 55, lines: 222, air: 0 };
            let tag = Tag::new(Spec { across: Axis { setting: a, range: range(a) }, down: Axis { setting: b, range: range(b) }, fixed, ..spec(cut) });
            assert_eq!(tag.is_err(), wrong, "{cut} {a:?} {b:?}");
            let Ok(tag) = tag else { continue };
            let files = unzip(&tag.pack(Vec::new()).unwrap());
            let device: Value = serde_json::from_slice(&files.iter().find(|f| f.0.contains("CLASS-4-1")).unwrap().1).unwrap();
            // The top right shape: the end of one range and the start of the other.
            let mut want = fixed;
            *a.of(&mut want) = range(a).1;
            *b.of(&mut want) = range(b).0;
            let mode = device["processing"].as_object().unwrap().values().next().unwrap()["modes"]["LASER_PLANE"].clone();
            let hits = mode["patches"].as_object().unwrap().values().map(|p| &p["overrides"]).filter(|o| {
                o["power"] == want.power && o["speed"] == want.speed && o["repeat"] == want.passes && o["frequency"] == want.frequency && (cut || o["density"] == want.lines)
            }).count();
            assert_eq!(hits, 1, "{cut} {a:?} {b:?}");
        }
    }

    /// A project for any laser, using values near its limits.
    fn project_for(source: &'static Source, cut: bool) -> (Value, Value, Value) {
        let plain = |cut| Laser::plain(source, cut, 1, if cut { 20 } else { 100 }, 1);
        let spec = Spec { source, across: axis(Setting::Power, 10, 60), down: axis(Setting::Speed, 20, 10), fixed: Laser { air: 66, ..plain(cut) }, labels: plain(false), logo: Laser { speed: 20, ..plain(false) }, outline: plain(true), ..spec(cut) };
        let files = unzip(&Tag::new(spec).unwrap().pack(Vec::new()).unwrap());
        let read = |part: &str| serde_json::from_slice::<Value>(&files.iter().find(|f| f.0.starts_with(part)).unwrap().1).unwrap();
        (read("devices/"), read("project.json"), read("profiles.json"))
    }

    fn laser(machine: &str, name: &str) -> &'static Source {
        SOURCES.iter().find(|s| s.machine == machine && s.name == name).unwrap()
    }

    #[test]
    fn each_laser_gets_its_own_project() {
        assert_eq!(SOURCES.len(), 52);
        for source in SOURCES.iter() {
            for cut in [false, true] {
                if cut && !source.cuts {
                    continue;
                }
                let (device, head, profiles) = project_for(source, cut);
                assert_eq!(device["extId"], source.device["extId"]);
                assert_eq!(head["activeDeviceId"], device["id"]);
                assert_eq!(head["modules"]["devices"][0], device["id"]);
                let work = device["processing"].as_object().unwrap().values().next().unwrap();
                assert_eq!(work["activeMode"], source.mode);
                let mode = &work["modes"][&source.mode];
                let patches: Vec<_> = mode["patches"].as_object().unwrap().values().collect();
                assert_eq!(patches.len(), if cut { 75 } else { 39 });
                for p in &patches {
                    // A shape has exactly the settings that Studio keeps for that way of doing it.
                    let profile = &profiles["profiles"][p["profileId"].as_str().unwrap()];
                    let names = |v: &Value| v.as_object().unwrap().keys().cloned().collect::<std::collections::BTreeSet<_>>();
                    assert_eq!(names(&p["overrides"]), names(&profile["values"]), "{}", source.title());
                    for which in ["laser", "processingLightSource"] {
                        assert_eq!(p["overrides"][which], profile["values"][which]);
                    }
                }
                if source.air.is_some() {
                    // 36 test shapes. The lettering, logos, hole and outline keep their usual air.
                    let with = |air: u32| patches.iter().filter(|p| p["overrides"]["airPump"] == air).count();
                    assert_eq!(with(66), 36);
                    assert_eq!(with(100), if source.machine != "P2" { 2 } else if cut { 39 } else { 3 });
                }
            }
        }
    }

    /// The numbers the screen starts with have to make a tag.
    #[test]
    fn every_start_works() {
        for source in SOURCES.iter() {
            for cut in [false, true] {
                let v = &source.start[usize::from(cut)];
                assert_eq!(v.len(), 23);
                let fixed = Laser { power: v[5], speed: v[8], passes: v[11], frequency: v[14], lines: v[17], air: v[20] };
                let settings = source.settings(cut);
                for a in &settings {
                    for b in settings.iter().filter(|b| *b != a) {
                        let on = |x: Setting| axis(x, v[6 + x as usize * 3], v[7 + x as usize * 3]);
                        let tag = Tag::new(Spec { source, across: on(*a), down: on(*b), fixed, labels: Laser::plain(source, false, v[0], v[1], 1), logo: Laser::plain(source, false, v[21], v[22], 1), outline: Laser::plain(source, true, v[2], v[3], v[4]), ..spec(cut) });
                        assert_eq!(tag.is_ok(), source.cuts || !cut, "{} {cut} {a:?} {b:?} {:?}", source.title(), tag.err());
                    }
                }
            }
        }
    }

    /// The F1 can't cut with its infrared laser, so its blue one does the outline.
    #[test]
    fn a_laser_that_cannot_cut_leaves_the_outline_to_another() {
        let (device, _, _) = project_for(laser("F1", "2W IR"), false);
        let work = device["processing"].as_object().unwrap().values().next().unwrap();
        let count = |light: &str| work["modes"]["LASER_PLANE"]["patches"].as_object().unwrap().values().filter(|p| p["overrides"]["processingLightSource"] == light).count();
        assert_eq!((count("red"), count("blue")), (37, 2));
    }

    #[test]
    fn mopa_frequency_has_its_own_name() {
        let (device, _, _) = project_for(laser("F2 Ultra", "60W MOPA"), true);
        assert!(device.to_string().contains("\"mopaFrequency\":65") && !device.to_string().contains("\"frequency\""));
    }

    #[test]
    fn each_laser_has_its_own_limits() {
        let co2 = laser("X1", "55W CO2");
        let try_it = |source: &'static Source, cut: bool, speed: u32, change: fn(&mut Spec)| {
            let plain = |cut| Laser::plain(source, cut, 1, 100, 1);
            let mut s = Spec { source, across: axis(Setting::Power, 10, 60), down: axis(Setting::Speed, speed, 10), fixed: plain(cut), labels: plain(false), logo: plain(false), outline: plain(true), ..spec(cut) };
            change(&mut s);
            Tag::new(s).is_ok()
        };
        // The preview still goes from light to dark when the laser has no frequency setting.
        let plain = |cut| Laser { frequency: 0, ..Laser::plain(co2, cut, 1, 100, 1) };
        let tag = Tag::new(Spec { source: co2, down: axis(Setting::Speed, 500, 100), fixed: plain(false), labels: plain(false), outline: plain(true), ..spec(false) }).unwrap();
        assert!(tag.svg().contains("fill-opacity=\"0.14\"") && tag.svg().contains("fill-opacity=\"0.96\""));
        assert!(try_it(co2, false, 600, |_| ()) && !try_it(co2, false, 601, |_| ()));
        assert!(try_it(co2, true, 300, |_| ()) && !try_it(co2, true, 301, |_| ()));
        assert!(!try_it(co2, false, 600, |s| s.fixed.lines = 301) && !try_it(co2, false, 600, |s| s.fixed.air = 101));
        assert!(!try_it(co2, false, 600, |s| s.across = axis(Setting::Frequency, 40, 60)));
        assert!(!try_it(co2, true, 300, |s| s.logo.speed = 601) && !try_it(co2, true, 300, |s| s.logo.power = 0) && try_it(co2, false, 600, |s| s.logo.power = 0));
        assert!(!try_it(co2, false, 600, |s| s.labels.speed = 601) && !try_it(co2, false, 600, |s| s.outline.speed = 301));
        assert!(try_it(laser("X1", "20W Blue"), false, 6000, |_| ()) && !try_it(laser("X1", "20W Blue"), true, 601, |_| ()));
        assert!(try_it(laser("X1", "30W Fiber"), false, 600, |s| s.fixed.frequency = 60) && !try_it(laser("X1", "30W Fiber"), false, 600, |s| s.fixed.frequency = 61));
    }

    /// A scored logo comes before its cell is cut, because the cell can drop out.
    #[test]
    fn honeycomb_cells_carry_the_logo() {
        for cut in [false, true] {
            let files = unzip(&Tag::new(spec(cut)).unwrap().project().unwrap());
            let read = |end: &str| serde_json::from_slice::<Value>(&files.iter().find(|f| f.0.ends_with(end)).unwrap().1).unwrap();
            let shapes = read("displays-0.json")["displays"].as_array().unwrap().clone();
            let layers = |v: &Value| v["layerTag"].as_str().unwrap().to_string();
            assert_eq!(shapes.len(), if cut { 75 } else { 39 });
            assert!(shapes.iter().all(|s| s["type"] == "PATH"));
            assert_eq!(layers(&shapes[1]), if cut { "#ff8a00" } else { "#fe0002" });
            assert_eq!(layers(&shapes[shapes.len() - 3]), "#fe0002");
            let name = format!("{}.json", read("project.json")["activeCanvasId"].as_str().unwrap());
            let order = |c: &str| read(&name)["layerData"][c]["order"].as_u64();
            assert_eq!(order("#ff8a00"), cut.then_some(3));
            assert!(order("#00befe") > order("#fe0002") && order("#fe0002") > order("#00b050"));
        }
    }

    fn unzip(z: &[u8]) -> Vec<(String, Vec<u8>)> {
        let (mut at, mut out) = (0, Vec::new());
        let n = |i: usize, l: usize| z[i..i + l].iter().rev().fold(0usize, |a, b| a << 8 | *b as usize);
        while z[at..].starts_with(b"PK\x03\x04") {
            let (packed, name) = (n(at + 18, 4), n(at + 26, 2));
            let start = at + 30 + name;
            let mut bytes = Vec::new();
            std::io::Read::read_to_end(&mut flate2::read::DeflateDecoder::new(&z[start..start + packed]), &mut bytes).unwrap();
            out.push((String::from_utf8(z[at + 30..start].to_vec()).unwrap(), bytes));
            at = start + packed;
        }
        out
    }
}
