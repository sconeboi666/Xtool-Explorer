//! The Materials screen, and what the Test grid screen remembers between visits.
use super::*;
use crate::library::{self, Entry, Found, Library, RESULTS};
use gpui_kit::component::input::{Textarea, TextareaState};

/// Studio only had "Plastic" in the files we've seen, so the others are a guess at its names.
const CATEGORIES: [&str; 10] = ["Wood", "Plastic", "Acrylic", "Leather", "Metal", "Glass", "Paper", "Fabric", "Stone", "Other"];
/// The first boxes on the form. After them come one for each of Setting::ALL, then the air assist.
const BOXES: [&str; 5] = ["Material", "Thickness", "Brand", "Colour", "Setting name"];
const AIR: usize = BOXES.len() + Setting::ALL.len();
/// How many test grids to remember.
const TAGS: usize = 40;

pub struct Materials {
    pub dir: PathBuf,
    library: Library,
    search: Entity<InputState>,
    ticked: HashSet<String>,
    /// What's being added or changed, and whether it's in the list already.
    form: Option<(Entry, bool)>,
    boxes: Vec<Entity<InputState>>,
    notes: Entity<TextareaState>,
    category: Entity<SelectState<Vec<SharedString>>>,
    machine: Entity<SelectState<SearchableVec<SharedString>>>,
    problem: String,
    /// The test grids saved before.
    pub tags: Vec<Value>,
    pub tag: Entity<SelectState<Vec<SharedString>>>,
    pub grid_changed: bool,
    last: Value,
}

fn job_name(cut: bool) -> &'static str {
    if cut { "Cut" } else { "Engrave" }
}

pub fn downloads() -> Result<PathBuf, String> {
    let home = std::env::home_dir().ok_or("Couldn\u{2019}t find your user folder")?;
    Ok(Some(home.join("Downloads")).filter(|d| d.is_dir()).unwrap_or(home))
}

/// A new folder in Downloads, so a batch stays together.
fn new_folder() -> Result<PathBuf, String> {
    let name = format!("xTool materials {}", chrono::Local::now().format("%Y-%m-%d"));
    for n in 1..1000 {
        let dir = downloads()?.join(if n == 1 { name.clone() } else { format!("{name} ({n})") });
        match std::fs::create_dir(&dir) {
            Ok(()) => return Ok(dir),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("Couldn\u{2019}t make a folder in Downloads: {e}")),
        }
    }
    Err("There are too many folders with that name in Downloads".into())
}

impl Materials {
    pub fn new(window: &mut Window, cx: &mut Context<Ui>) -> (Self, Vec<Subscription>) {
        // Without a user folder there's nowhere to keep anything, and saving will say so.
        let dir = library::folder().unwrap_or_default();
        let machines: Vec<SharedString> = super::machines();
        let categories: Vec<SharedString> = CATEGORIES.iter().map(|c| (*c).into()).collect();
        let kept = library::tags(&dir).unwrap_or_else(|_| json!({}));
        let this = Self {
            library: Library::open(dir.clone()), dir, ticked: HashSet::new(), form: None, problem: String::new(),
            search: cx.new(|cx| InputState::new(window, cx).placeholder("Search your results")),
            boxes: (0..=AIR).map(|i| cx.new(|cx| InputState::new(window, cx).placeholder(["Such as birch ply", "", "", "", "Optional"].get(i).copied().unwrap_or("")))).collect(),
            notes: cx.new(|cx| TextareaState::new(window, cx).placeholder("What you noticed, the focus you used, and so on")),
            category: cx.new(|cx| SelectState::new(categories, None, window, cx)),
            machine: cx.new(|cx| SelectState::new(SearchableVec::new(machines), None, window, cx).searchable(true)),
            tag: cx.new(|cx| SelectState::new(Vec::new(), None, window, cx)),
            tags: rows(&kept["saved"]).to_vec(), grid_changed: false, last: kept["last"].clone(),
        };
        let subs = vec![
            cx.subscribe_in(&this.search, window, |_, _, _: &InputEvent, _, cx| cx.notify()),
            cx.subscribe_in(&this.category, window, |this, _, event: &SelectEvent<Vec<SharedString>>, _, _| {
                if let (SelectEvent::Confirm(Some(name)), Some((e, _))) = (event, &mut this.materials.form) {
                    e.category = name.to_string();
                }
            }),
            cx.subscribe_in(&this.machine, window, |this, _, event: &SelectEvent<SearchableVec<SharedString>>, window, cx| {
                let SelectEvent::Confirm(Some(name)) = event else { return };
                if let Some(i) = grid::SOURCES.iter().position(|x| x.machine == name.as_ref()) {
                    this.choose_laser(i, None, window, cx);
                }
            }),
            cx.subscribe_in(&this.tag, window, |this, _, event: &SelectEvent<Vec<SharedString>>, window, cx| {
                let SelectEvent::Confirm(Some(name)) = event else { return };
                if let Some(t) = this.materials.tags.iter().find(|t| s(&t["title"]) == name.as_ref()).cloned() {
                    this.grid_picked = true;
                    this.recall(&t["grid"], window, cx);
                }
            }),
        ];
        (this, subs)
    }
}

impl Ui {
    // ---- The test grid's memory ----

    fn grid_key(source: usize, cut: bool) -> String {
        format!("{} {}", grid::SOURCES[source].title(), job_name(cut))
    }

    /// What's typed on the Test grid screen. Numbers nobody has changed are left out,
    /// so better starting numbers in a later version still show.
    fn grid_state(&self, only_this: bool, cx: &App) -> Value {
        let mut lasers = serde_json::Map::new();
        for (i, source) in grid::SOURCES.iter().enumerate() {
            for cut in [false, true] {
                let now = (i, cut) == (self.grid_source, self.grid_cut);
                if only_this && !now {
                    continue;
                }
                let job = usize::from(cut);
                let typed: Vec<String> = if now { self.grid[GRID_OWN..].iter().map(|b| b.read(cx).value().to_string()).collect() } else { self.grid_typed[i][job].clone() };
                let numbers: serde_json::Map<_, _> = GRID[GRID_OWN..].iter().zip(&typed).zip(&source.start[job])
                    .filter(|((_, t), start)| only_this || **t != start.to_string()).map(|((name, t), _)| (name.to_string(), t.clone().into())).collect();
                let axes = self.grid_axes[i][job];
                if !numbers.is_empty() || axes != [Setting::Power, Setting::Speed] {
                    lasers.insert(Self::grid_key(i, cut), json!({"numbers": numbers, "axes": axes.map(Setting::name)}));
                }
            }
        }
        let text = |i: usize| self.grid[i].read(cx).value().to_string();
        json!({"laser": grid::SOURCES[self.grid_source].title(), "cut": self.grid_cut, "material": text(0), "columns": text(1), "rows": text(2), "lasers": lasers})
    }

    /// Put a remembered test grid back. Anything it doesn't have stays as it is.
    pub fn recall(&mut self, kept: &Value, window: &mut Window, cx: &mut Context<Self>) {
        let Some(source) = grid::SOURCES.iter().position(|x| x.title() == s(&kept["laser"])) else { return };
        for (i, _) in grid::SOURCES.iter().enumerate() {
            for cut in [false, true] {
                let (was, job) = (&kept["lasers"][Self::grid_key(i, cut)], usize::from(cut));
                for (name, slot) in GRID[GRID_OWN..].iter().zip(&mut self.grid_typed[i][job]) {
                    if let Some(t) = was["numbers"][*name].as_str() {
                        *slot = t.into();
                    }
                }
                let axis = |n: usize| grid::SOURCES[i].settings(cut).into_iter().find(|x| x.name() == s(&was["axes"][n]));
                if let (Some(a), Some(b)) = (axis(0), axis(1)) {
                    if a != b {
                        self.grid_axes[i][job] = [a, b];
                    }
                }
            }
        }
        for (i, name) in ["material", "columns", "rows"].iter().enumerate() {
            if let Some(t) = kept[*name].as_str() {
                self.grid[i].update(cx, |b, cx| b.set_value(t.to_string(), window, cx));
            }
        }
        // What's in the boxes now belongs to the old laser, so it mustn't be kept as this one's.
        self.grid_show(source, kept["cut"] == true, window, cx);
        let name = SharedString::from(grid::SOURCES[source].machine.clone());
        self.grid_machine.update(cx, |m, cx| m.set_selected_value(&name, window, cx));
    }

    pub fn recall_last(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let last = self.materials.last.clone();
        self.recall(&last, window, cx);
        self.list_tags(window, cx);
    }

    /// Twice a second, keep what's typed if it has changed.
    pub fn keep_grid(&mut self, cx: &mut Context<Self>) {
        if !std::mem::take(&mut self.materials.grid_changed) {
            return;
        }
        let now = self.grid_state(false, cx);
        if now != self.materials.last {
            // It's only a convenience, so not being able to save it isn't worth a message.
            if let Ok(mut all) = library::tags(&self.materials.dir) {
                all["last"] = now.clone();
                let _ = library::save_tags(&self.materials.dir, &all);
            }
            self.materials.last = now;
        }
    }

    /// Remember a test grid that was saved for Studio, one for each material, laser and job.
    pub fn keep_tag(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        let material = self.grid[0].read(cx).value().trim().to_string();
        let title = format!("{}: {}", if material.is_empty() { "No material" } else { &material }, Self::grid_key(self.grid_source, self.grid_cut));
        let grid = self.grid_state(true, cx);
        self.change_tags(window, cx, |all| {
            all.retain(|t| s(&t["title"]) != title);
            all.insert(0, json!({"title": title, "grid": grid}));
        })
    }

    fn change_tags(&mut self, window: &mut Window, cx: &mut Context<Self>, f: impl FnOnce(&mut Vec<Value>)) -> Result<(), String> {
        let mut kept = library::tags(&self.materials.dir)?;
        let mut all = rows(&kept["saved"]).to_vec();
        f(&mut all);
        all.truncate(TAGS);
        kept["saved"] = all.clone().into();
        library::save_tags(&self.materials.dir, &kept)?;
        self.materials.tags = all;
        self.list_tags(window, cx);
        Ok(())
    }

    fn list_tags(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let names = self.materials.tags.iter().map(|t| SharedString::from(s(&t["title"]).to_string())).collect();
        self.materials.tag.update(cx, |t, cx| t.set_items(names, window, cx));
    }

    /// Start a result from the test grid. The two settings that were tested are left to fill in.
    pub fn grid_result(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (material, thickness) = library::split_thickness(&self.grid[0].read(cx).value());
        let job = if self.grid_cut { grid::CUT } else { grid::FILL };
        let mut e = Entry { material, thickness, ..Entry::default() };
        e.choose(&grid::SOURCES[self.grid_source], job);
        let axes = self.grid_axes[self.grid_source][usize::from(self.grid_cut)];
        self.page = Page::Materials;
        self.edit(e, false, window, cx);
        for x in Setting::ALL {
            let v = if axes.contains(&x) { SharedString::default() } else { self.grid[GRID_SETTINGS + x as usize * 3].read(cx).value() };
            self.materials.boxes[BOXES.len() + x as usize].update(cx, |b, cx| b.set_value(v, window, cx));
        }
        let air = self.grid[GRID_AIR].read(cx).value();
        self.materials.boxes[AIR].update(cx, |b, cx| b.set_value(air, window, cx));
    }

    // ---- The form ----

    /// Open the form. `listed` is whether it's in the list already.
    fn edit(&mut self, e: Entry, listed: bool, window: &mut Window, cx: &mut Context<Self>) {
        let number = |key: &str| e.settings.get(key).and_then(Value::as_f64).map(library::plain).unwrap_or_default();
        let mut text = vec![e.material.clone(), e.thickness.map(library::plain).unwrap_or_default(), e.brand.clone(), e.colour.clone(), e.name.clone()];
        text.resize(AIR, String::new());
        for (x, key, _) in library::numbers(&e) {
            text[BOXES.len() + x as usize] = number(&key);
        }
        text.push(number("airPump"));
        let m = &mut self.materials;
        for (b, t) in m.boxes.iter().zip(text) {
            b.update(cx, |b, cx| b.set_value(t, window, cx));
        }
        m.notes.update(cx, |n, cx| n.set_value(e.notes.clone(), window, cx));
        let at = CATEGORIES.iter().position(|c| *c == e.category).map(|i| IndexPath::default().row(i));
        m.category.update(cx, |c, cx| c.set_selected_index(at, window, cx));
        if let Some(i) = e.source() {
            let name = SharedString::from(grid::SOURCES[i].machine.clone());
            m.machine.update(cx, |c, cx| c.set_selected_value(&name, window, cx));
        }
        m.problem.clear();
        m.form = Some((e, listed));
        cx.notify();
    }

    fn choose_laser(&mut self, source: usize, job: Option<&'static str>, window: &mut Window, cx: &mut Context<Self>) {
        let Some((e, _)) = &mut self.materials.form else { return };
        let job = job.unwrap_or(&e.job).to_string();
        let job = if library::jobs(source).contains(&job.as_str()) { job } else { grid::FILL.into() };
        // A photo's other settings mean nothing for a plain engrave, so this starts afresh.
        if e.source() != Some(source) || e.job != job {
            e.choose(&grid::SOURCES[source], &job);
        }
        let start = grid::SOURCES[source].air.map(|_| grid::SOURCES[source].start[usize::from(job == grid::CUT)][GRID_AIR - GRID_OWN].to_string());
        let air = &self.materials.boxes[AIR];
        if let Some(start) = start.filter(|_| air.read(cx).value().is_empty()) {
            air.update(cx, |b, cx| b.set_value(start, window, cx));
        }
        cx.notify();
    }

    /// What's on the form, once it's checked.
    fn typed(&self, cx: &App) -> Result<Entry, String> {
        let m = &self.materials;
        let (mut e, listed) = m.form.clone().ok_or("Nothing is open")?;
        let text = |i: usize| m.boxes[i].read(cx).value().trim().to_string();
        let before = (e.material.clone(), e.thickness);
        e.material = text(0);
        if e.material.is_empty() {
            return Err("Give the material a name".into());
        }
        e.thickness = match text(1).as_str() {
            "" => None,
            t => Some(t.trim_end_matches("mm").trim().parse::<f64>().ok().filter(|v| (0. ..=1000.).contains(v)).ok_or("Thickness needs a number of millimetres, or leave it empty")?),
        };
        (e.brand, e.colour, e.name) = (text(2), text(3), text(4));
        // Another name or thickness makes it another material, so it mustn't replace the old one in Studio.
        if (&e.material, e.thickness) != (&before.0, before.1) {
            e.material_id = Value::Null;
        }
        let mut wanted: Vec<_> = library::numbers(&e).into_iter().map(|(x, key, range)| (x.name(), BOXES.len() + x as usize, key, range)).collect();
        wanted.extend(library::air(&e).map(|range| ("Air assist", AIR, "airPump".to_string(), range)));
        for (name, at, key, range) in wanted {
            let t = text(at);
            // Studio didn't say what this one was, so it can stay that way.
            if t.is_empty() && listed && !e.settings.contains_key(&key) {
                continue;
            }
            // An old number that hasn't been touched stays, whatever the limits are now.
            if e.settings.get(&key).and_then(Value::as_f64).is_some_and(|v| library::plain(v) == t) {
                continue;
            }
            library::put(&mut e, name, &key, &t, range)?;
        }
        e.notes = m.notes.read(cx).value().trim().to_string();
        if e.category.is_empty() {
            e.category = "Other".into();
        }
        e.changed = library::now();
        Ok(e)
    }

    fn keep_result(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let listed = self.materials.form.as_ref().is_some_and(|f| f.1);
        let done = self.typed(cx).and_then(|mut e| {
            if !listed {
                e.id = library::new_id()?;
            }
            self.materials.library.change(|all| match all.iter_mut().find(|x| x.key() == e.key()) {
                Some(old) => *old = e,
                None => all.push(e),
            })
        });
        match done {
            Ok(()) => {
                self.materials.form = None;
                window.push_notification(Notification::success("Kept in your materials"), cx);
            }
            Err(e) => self.materials.problem = e,
        }
        cx.notify();
    }

    // ---- Files ----

    fn export(&mut self, keys: &[String], window: &mut Window, cx: &mut Context<Self>) {
        let all = &self.materials.library.entries;
        let chosen: Vec<_> = all.iter().filter(|e| keys.contains(&e.key())).collect();
        let go = || -> Result<PathBuf, String> {
            if let [one] = chosen.as_slice() {
                return save(&one.file(), &one.studio(all)?);
            }
            let dir = new_folder()?;
            for e in &chosen {
                save_in(&dir, &e.file(), &e.studio(all)?)?;
            }
            Ok(dir)
        };
        let title = if chosen.len() == 1 { "Exported for xTool Studio".into() } else { format!("Exported {} files for xTool Studio", chosen.len()) };
        self.saved(&title, go(), window, cx);
    }

    fn back_up(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = format!("xTool Explorer backup {}.json", chrono::Local::now().format("%Y-%m-%d"));
        let result = self.materials.library.backup(&Value::from(self.materials.tags.clone())).and_then(|b| save(&name, &b));
        self.saved("Backup saved. Keep a copy somewhere other than this PC", result, window, cx);
    }

    fn pick_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // A script can't click through the system's own file window.
        #[cfg(feature = "driver")]
        if let Some(paths) = std::env::var_os("XTOOL_EXPLORER_PICK") {
            return self.bring_in(&std::env::split_paths(&paths).collect::<Vec<_>>(), window, cx);
        }
        let picked = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: true, prompt: Some("Open".into()) });
        cx.spawn_in(window, async move |this, cx| {
            let result = picked.await;
            let _ = this.update_in(cx, |this, window, cx| match result {
                Ok(Ok(Some(paths))) => this.bring_in(&paths, window, cx),
                Ok(Err(e)) => window.push_notification(Notification::error(format!("Couldn\u{2019}t choose a file: {e}")), cx),
                _ => {}
            });
        })
        .detach();
    }

    fn bring_in(&mut self, paths: &[PathBuf], window: &mut Window, cx: &mut Context<Self>) {
        let (mut added, mut had, mut wrong) = (0, 0, Vec::new());
        // Studio's files go in together, so that a batch is only saved once.
        let mut found = Vec::new();
        for path in paths {
            let done = library::open(path).and_then(|f| match f {
                Found::Materials(list) => {
                    found.extend(list);
                    Ok((0, 0))
                }
                Found::Backup(list, tags) => {
                    let n = self.materials.library.add(list, true)?;
                    let tags = rows(&tags).to_vec();
                    self.change_tags(window, cx, |all| {
                        for t in tags {
                            if !all.iter().any(|x| x["title"] == t["title"]) {
                                all.push(t);
                            }
                        }
                    })?;
                    Ok(n)
                }
            });
            match done {
                Ok((a, h)) => (added, had) = (added + a, had + h),
                Err(e) => wrong.push(format!("{}: {e}", path.file_name().unwrap_or_default().to_string_lossy())),
            }
        }
        if !found.is_empty() {
            match self.materials.library.add(found, false) {
                Ok((a, h)) => (added, had) = (added + a, had + h),
                Err(e) => wrong.push(e),
            }
        }
        if added + had > 0 || wrong.is_empty() {
            let more = if had > 0 { format!(" {had} already here.") } else { String::new() };
            window.push_notification(Notification::success(format!("{added} added.{more}")).title("Brought in"), cx);
        }
        if !wrong.is_empty() {
            let more = if wrong.len() > 3 { format!("\nand {} more", wrong.len() - 3) } else { String::new() };
            window.push_notification(Notification::error(format!("{}{more}", wrong[..wrong.len().min(3)].join("\n"))), cx);
        }
        cx.notify();
    }

    fn open_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let dir = &self.materials.dir;
        let done = std::fs::create_dir_all(dir).and_then(|()| open::that_detached(dir));
        if let Err(e) = done {
            window.push_notification(Notification::error(format!("Couldn\u{2019}t open the folder: {e}")), cx);
        }
    }

    // ---- The screen ----

    pub fn materials_page(&self, cx: &Context<Self>) -> Div {
        let m = &self.materials;
        if let Some((e, listed)) = &m.form {
            return self.materials_form(e, *listed, cx);
        }
        let all = &m.library.entries;
        let query = words(&m.search.read(cx).value());
        let mut shown: Vec<&Entry> = all.iter().filter(|e| {
            let hay = words(&[&e.title(), &e.category, &e.brand, &e.colour, &e.name, &e.laser(), &e.job_name(), &e.result, &e.notes].map(String::as_str).join(" "));
            query.iter().all(|q| hay.iter().any(|h| h.starts_with(q)))
        }).collect();
        shown.sort_by_key(|e| (e.material.to_lowercase(), e.thickness.map(|t| (t * 1000.) as i64), std::cmp::Reverse(e.changed)));
        let keys: Vec<String> = shown.iter().map(|e| e.key()).collect();
        // Only what's on show counts, so nothing hidden by a search is exported by surprise.
        let ticked: Vec<String> = keys.iter().filter(|k| m.ticked.contains(*k)).cloned().collect();
        let (every, n) = (!keys.is_empty() && ticked.len() == keys.len(), ticked.len());
        let stuck = m.library.problem.is_some();
        let top = self.card("Materials", "Keep the settings that worked, and how they turned out. You can swap them with xTool Studio\u{2019}s own materials list.", cx)
            .child(self.line()
                .child(Button::new("mat-add").primary().icon(IconName::Plus).label("Add a result").disabled(stuck)
                    .on_click(cx.listener(|this, _, window, cx| {
                        let mut e = Entry::default();
                        e.choose(&grid::SOURCES[this.grid_source], grid::FILL);
                        this.edit(e, false, window, cx);
                        this.choose_laser(this.grid_source, None, window, cx);
                    })))
                .child(Button::new("mat-import").outline().label("Import").disabled(stuck)
                    .on_click(cx.listener(|this, _, window, cx| this.pick_files(window, cx))))
                .child(Button::new("mat-export").outline().icon(IconName::Download).label(if n == 0 { "Export ticked".into() } else { format!("Export ticked ({n})") }).disabled(n == 0)
                    .on_click(cx.listener(move |this, _, window, cx| this.export(&ticked, window, cx)))))
            .when_some(m.library.problem.clone(), |d, p| d.child(Alert::error("mat-problem", p)))
            .child(self.dim("Import takes .mxs files from Studio. Exporting makes one .mxs file for each result, in your Downloads folder. In Studio, open Materials and press Import.", cx));
        let mut list = self.card("", "", cx);
        if all.is_empty() {
            list = list.child(self.dim("Nothing here yet. Add a result, import from Studio, or press Save a result on the Test grid screen.", cx));
        } else {
            let these = keys.clone();
            list = list.child(self.line().items_center().gap_4()
                .child(Checkbox::new("mat-all").label("Tick all").checked(every).on_change(cx.listener(move |this, on, _, cx| {
                    for k in &these {
                        if *on { this.materials.ticked.insert(k.clone()); } else { this.materials.ticked.remove(k); }
                    }
                    cx.notify();
                })))
                .child(div().flex_1().min_w(px(200.)).child(Input::new(&m.search).id("mat-search").aria_label("Search your results"))));
            if shown.is_empty() {
                list = list.child(self.dim("Nothing matches that search.", cx));
            }
            list = list.children(shown.iter().map(|e| self.materials_row(e, cx)));
        }
        let safe = self.card("Keep them safe", "Your results are kept in their own folder, away from the app, so updating or replacing the app doesn\u{2019}t touch them. A copy is also made there on each day that you change something.", cx)
            .child(self.dim(m.dir.display().to_string(), cx))
            .child(self.line()
                .child(Button::new("mat-backup").outline().label("Back up").disabled(stuck).on_click(cx.listener(|this, _, window, cx| this.back_up(window, cx))))
                .child(Button::new("mat-restore").outline().label("Restore a backup").on_click(cx.listener(|this, _, window, cx| this.pick_files(window, cx))))
                .child(Button::new("mat-folder").outline().label("Open folder").on_click(cx.listener(|this, _, window, cx| this.open_folder(window, cx)))))
            .child(self.dim("A backup is one file with everything in it, saved to Downloads. Restoring adds what\u{2019}s missing, and never removes or replaces anything.", cx));
        v_flex().w_full().gap_4().child(top).child(list).child(safe)
    }

    fn materials_row(&self, e: &Entry, cx: &Context<Self>) -> Div {
        let (key, title) = (e.key(), e.title());
        let id = |what: &str| SharedString::from(format!("mat-{what}-{key}"));
        let colour = match RESULTS.iter().position(|r| *r == e.result) {
            Some(0) => cx.theme().success,
            Some(1) => cx.theme().warning,
            Some(_) => cx.theme().danger,
            None => cx.theme().muted_foreground,
        };
        let more: Vec<_> = [&e.name, &e.category, &e.brand, &e.colour].into_iter().filter(|t| !t.is_empty()).cloned().collect();
        let (a, b, c, d) = (e.clone(), e.clone(), key.clone(), key.clone());
        let tick = key.clone();
        h_flex().w_full().items_start().gap_3().py_3().border_t_1().border_color(cx.theme().border)
            .child(Checkbox::new(id("tick")).accessibility_label(format!("Tick {title}")).checked(self.materials.ticked.contains(&key))
                .on_change(cx.listener(move |this, on, _, cx| {
                    if *on { this.materials.ticked.insert(tick.clone()); } else { this.materials.ticked.remove(&tick); }
                    cx.notify();
                })))
            .child(v_flex().flex_1().min_w_0().gap_1()
                .child(h_flex().flex_wrap().gap_x_3().child(div().font_medium().child(title.clone())).child(div().text_sm().text_color(colour).child(e.result.clone())))
                .child(div().text_sm().child(format!("{}, {}: {}", e.laser(), e.job_name().to_lowercase(), e.summary())))
                .when(!more.is_empty(), |d| d.child(self.dim(more.join(", "), cx)))
                .when(!e.notes.is_empty(), |d| d.child(self.dim(e.notes.clone(), cx))))
            .child(h_flex().flex_none().gap_1()
                .child(Button::new(id("edit")).outline().small().label("Edit").accessibility_label(format!("Edit {title}"))
                    .on_click(cx.listener(move |this, _, window, cx| this.edit(a.clone(), true, window, cx))))
                .child(Button::new(id("copy")).outline().small().label("Copy").accessibility_label(format!("Copy {title}"))
                    .on_click(cx.listener(move |this, _, window, cx| this.edit(Entry { id: Value::Null, result: String::new(), ..b.clone() }, false, window, cx))))
                .child(Button::new(id("export")).outline().small().label("Export").accessibility_label(format!("Export {title}"))
                    .on_click(cx.listener(move |this, _, window, cx| this.export(std::slice::from_ref(&c), window, cx))))
                .child(Button::new(id("delete")).outline().small().label("Delete").accessibility_label(format!("Delete {title}"))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let key = d.clone();
                        this.ask("Delete this result?", "It goes from this app only. Anything you already imported into xTool Studio stays there.", "Delete", window, cx, move |this, window, cx| {
                            let done = this.materials.library.change(|all| all.retain(|e| e.key() != key));
                            if let Err(e) = done {
                                window.push_notification(Notification::error(e), cx);
                            }
                            this.materials.ticked.remove(&key);
                            cx.notify();
                        });
                    }))))
    }

    fn materials_form(&self, e: &Entry, listed: bool, cx: &Context<Self>) -> Div {
        let m = &self.materials;
        let boxed = |i: usize, name: &'static str| Input::new(&m.boxes[i]).id(name).aria_label(name);
        let row = |name: &'static str| h_flex().w_full().flex_wrap().gap_2().child(div().w(px(150.)).flex_none().child(name));
        let wide = |i: usize| row(BOXES[i]).child(div().flex_1().min_w(px(200.)).max_w(px(420.)).child(boxed(i, BOXES[i])));
        let about = self.card(if listed { "Change a result" } else { "Add a result" }, "", cx)
            .child(wide(0))
            .child(row("Kind").child(div().w(px(200.)).child(Select::new(&m.category).accessibility_label("Kind").placeholder(if e.category.is_empty() { "Choose one".to_string() } else { e.category.clone() }))))
            .child(row("Thickness (mm)").child(div().w(px(90.)).child(boxed(1, BOXES[1]))).child(self.dim("optional", cx)))
            .child(wide(2)).child(wide(3)).child(wide(4));
        let known = e.source().filter(|i| library::jobs(*i).contains(&e.job.as_str()));
        let mut laser = self.card("Settings", "", cx);
        if let Some(at) = known {
            let mut lasers = h_flex().flex_1().flex_wrap().gap_1();
            for (i, x) in grid::SOURCES.iter().enumerate().filter(|(_, x)| x.machine == grid::SOURCES[at].machine) {
                lasers = lasers.child(Button::new(format!("mat-laser-{i}")).small().label(x.name.clone()).map(|b| if i == at { b.primary() } else { b.outline() })
                    .on_click(cx.listener(move |this, _, window, cx| this.choose_laser(i, None, window, cx))));
            }
            let mut jobs = self.line();
            for job in library::jobs(at) {
                let label = Entry { job: job.into(), ..Entry::default() }.job_name();
                jobs = jobs.child(Button::new(format!("mat-job-{job}")).label(label).map(|b| if e.job == job { b.primary() } else { b.outline() })
                    .on_click(cx.listener(move |this, _, window, cx| this.choose_laser(at, Some(job), window, cx))));
            }
            laser = laser.child(row("Machine").child(div().w(px(240.)).child(Select::new(&m.machine).accessibility_label("Machine"))))
                .child(row("Laser").child(lasers)).child(jobs);
        } else {
            laser = laser.child(self.dim(format!("{} on {}. This came from xTool Studio, so the settings not shown here are kept just as they are.", e.job_name(), e.laser()), cx));
        }
        for (x, _, (low, high)) in library::numbers(e) {
            let name = ["Power (%)", "Speed (mm/s)", "Passes", "Frequency (kHz)", "Lines per cm"][x as usize];
            laser = laser.child(row(name).child(div().w(px(90.)).child(boxed(BOXES.len() + x as usize, x.name())))
                .when(known.is_some(), |d| d.child(self.dim(format!("{} to {}", library::plain(low), library::plain(high)), cx))));
        }
        if let Some((low, high)) = library::air(e) {
            laser = laser.child(row("Air assist (%)").child(div().w(px(90.)).child(boxed(AIR, "Air assist"))).child(self.dim(format!("{} to {}", library::plain(low), library::plain(high)), cx)));
        }
        let mut results = self.line();
        for (i, r) in RESULTS.into_iter().enumerate() {
            results = results.child(Button::new(format!("mat-result-{i}")).label(r).map(|b| if e.result == r { b.primary() } else { b.outline() })
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some((e, _)) = &mut this.materials.form {
                        // Pressing it again takes it off.
                        e.result = if e.result == r { String::new() } else { r.into() };
                    }
                    cx.notify();
                })));
        }
        v_flex().w_full().gap_4().child(about).child(laser)
            .child(self.card("How did it go?", "", cx).child(results)
                .child(Textarea::new(&m.notes).aria_label("Notes").h(px(110.))))
            .when(!m.problem.is_empty(), |d| d.child(Alert::error("mat-form-problem", m.problem.clone())))
            .child(self.line()
                .child(Button::new("mat-keep").primary().label("Save result").on_click(cx.listener(|this, _, window, cx| this.keep_result(window, cx))))
                .child(Button::new("mat-cancel").outline().label("Cancel").on_click(cx.listener(|this, _, _, cx| {
                    this.materials.form = None;
                    cx.notify();
                }))))
    }
}
