//! Follows the machine's current job from the messages it sends by itself, with
//! a slow poll as backup, and decides when something deserves a pop-up.
use serde_json::{json, Value};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Phase {
    #[default]
    None,
    /// Sent to the machine, waiting for its button.
    Ready,
    Framing,
    Running,
    Paused,
    Done,
    Failed,
    /// Cancelled at the machine or in Studio.
    Stopped,
    /// It was running, and now isn't, and the machine never said why.
    Ended,
}

#[derive(Debug, PartialEq)]
pub enum Notice {
    Done(Option<u64>),
    Failed,
    Ended,
}

#[derive(Default)]
pub struct Job {
    pub phase: Phase,
    pub task: String,
    /// Seconds counted so far, and when counting last resumed (in ms).
    counted: Option<u64>,
    since: Option<u64>,
    saw_start: bool,
    took: Option<u64>,
    ended_at: Option<u64>,
}

enum Kind {
    Ready,
    Run,
    Pause,
    Done,
    Idle,
    Error,
}

fn kind(mode: &str) -> Option<Kind> {
    Some(match mode.to_uppercase().as_str() {
        "P_WORK" | "P_READY" | "P_ONLINE_READY_WORK" | "P_OFFLINE_READY_WORK" | "WORKREADY" => Kind::Ready,
        "P_WORKING" | "WORKING" | "WORKPLAY" | "AUTOWORK" => Kind::Run,
        "P_PAUSE" | "WORKPAUSE" => Kind::Pause,
        "P_WORK_DONE" | "P_FINISH" => Kind::Done,
        "P_IDLE" | "IDLE" | "P_SLEEP" | "SLEEP" => Kind::Idle,
        "P_ERROR" | "ERROR" | "P_EMERGENCY_STOP" => Kind::Error,
        _ => return None,
    })
}

fn whole(v: &Value) -> Option<u64> {
    let n = v.as_f64().or_else(|| v.as_str()?.trim().parse().ok())?;
    (n > 0.0).then_some(n as u64)
}

impl Job {
    pub fn active(&self) -> bool {
        matches!(self.phase, Phase::Running | Phase::Paused)
    }

    pub fn elapsed(&self, now: u64) -> Option<u64> {
        Some(self.counted? + self.since.map_or(0, |s| now.saturating_sub(s) / 1000))
    }

    fn start(&mut self, now: u64) {
        match self.phase {
            Phase::Running if self.saw_start => {}
            Phase::Paused => (self.phase, self.since) = (Phase::Running, Some(now)),
            _ => {
                *self = Job {
                    phase: Phase::Running, task: std::mem::take(&mut self.task),
                    counted: Some(0), since: Some(now), saw_start: true, ..Job::default()
                }
            }
        }
    }

    fn pause(&mut self, now: u64) {
        self.counted = self.elapsed(now);
        (self.since, self.phase) = (None, Phase::Paused);
    }

    /// Move to a finished phase. True if the job was still live until now.
    fn end(&mut self, phase: Phase, now: u64) -> bool {
        let fresh = !matches!(self.phase, Phase::Done | Phase::Failed | Phase::Stopped | Phase::Ended);
        if fresh {
            self.counted = self.elapsed(now);
            (self.since, self.phase, self.ended_at) = (None, phase, Some(now));
        }
        fresh
    }

    /// The working mode, either sent by the machine (`pushed`) or read by us.
    pub fn mode(&mut self, mode: &str, info: &Value, pushed: bool, now: u64) -> Option<Notice> {
        let task = info["taskId"].as_str().unwrap_or("");
        let new_task = !task.is_empty() && task != self.task;
        let was_active = self.active();
        match kind(mode)? {
            // Some machines may report a paused job as "ready", so only a new job counts.
            Kind::Ready if !was_active || new_task => {
                *self = Job { phase: Phase::Ready, ..Job::default() }
            }
            Kind::Ready => {}
            // The F2 says P_WORKING with no task while it traces the frame outline.
            Kind::Run if pushed && task.is_empty() && mode.eq_ignore_ascii_case("P_WORKING") => {
                if !was_active {
                    self.phase = Phase::Framing;
                }
            }
            Kind::Run if pushed => self.start(now),
            // Found running when we connected: the start was missed, so the clock
            // stays unknown until the machine gives its own time.
            Kind::Run => {
                if !was_active && self.phase != Phase::Framing {
                    *self = Job { phase: Phase::Running, task: std::mem::take(&mut self.task), ..Job::default() };
                }
            }
            Kind::Pause => {
                if self.phase != Phase::Paused {
                    self.pause(now);
                }
            }
            Kind::Done => {
                let fresh = self.end(Phase::Done, now);
                self.took = whole(&info["timeUse"]).or(self.took);
                if fresh && was_active {
                    return Some(Notice::Done(self.took));
                }
            }
            Kind::Idle if was_active => {
                self.end(Phase::Ended, now);
                return Some(Notice::Ended);
            }
            Kind::Idle => {
                if matches!(self.phase, Phase::Ready | Phase::Framing) {
                    self.phase = Phase::None;
                }
            }
            Kind::Error if was_active => {
                self.end(Phase::Failed, now);
                return Some(Notice::Failed);
            }
            Kind::Error => {}
        }
        if !task.is_empty() {
            self.task = task.into();
        }
        None
    }

    /// Job messages other than the working mode.
    pub fn event(&mut self, msg: &Value, now: u64) -> Option<Notice> {
        let (module, kind, info) = (msg["module"].as_str()?, msg["type"].as_str()?, &msg["info"]);
        let framing = info == "framing";
        match (module, kind) {
            ("WORK_RESULT", "WORK_FINISHED") => {
                let failed = info["result"] == "failed";
                if let Some(t) = info["taskId"].as_str().filter(|t| !t.is_empty()) {
                    self.task = t.into();
                }
                let fresh = self.end(if failed { Phase::Failed } else { Phase::Done }, now);
                self.took = whole(&info["timeUse"]).or(self.took);
                fresh.then(|| if failed { Notice::Failed } else { Notice::Done(self.took) })
            }
            ("STATUS_CONTROLLER", "WORK_STARTED") if !framing => {
                self.start(now);
                None
            }
            ("STATUS_CONTROLLER", "WORK_PAUSED") if !framing && self.phase == Phase::Running => {
                self.pause(now);
                None
            }
            ("STATUS_CONTROLLER", "WORK_STOPED" | "WORK_STOPPED") if !framing => {
                self.end(Phase::Stopped, now);
                None
            }
            ("STATUS_CONTROLLER", "WORK_FINISHED") if !framing => {
                let fresh = self.active() && self.end(Phase::Done, now);
                fresh.then(|| Notice::Done(self.took))
            }
            _ => None,
        }
    }

    /// The machine's own running time, from /v1/processing/progress.
    pub fn progress(&mut self, data: &Value, now: u64) {
        let Some(mut t) = ["time", "workingTime"].iter().find_map(|k| whole(&data[*k])) else { return };
        // Seconds on every machine seen so far. If our own clock says otherwise, trust it.
        let ms = match self.elapsed(now) {
            Some(ours) => (t / 1000).abs_diff(ours) < t.abs_diff(ours),
            None => t > 30 * 86400,
        };
        if ms {
            t /= 1000;
        }
        if self.active() {
            self.counted = Some(t);
            self.since = (self.phase == Phase::Running).then_some(now);
        }
    }

    pub fn view(&self, total: Option<u64>, now: u64) -> Value {
        let spent = self.elapsed(now);
        // The same sum the machine's own screen does: time spent against Studio's estimate.
        let live = self.active().then_some(()).and(spent).zip(total);
        json!({
            "phase": format!("{:?}", self.phase).to_lowercase(),
            "elapsed": self.took.filter(|_| !self.active()).or(spent), "total": total,
            "percent": live.map(|(s, t)| (s * 100 / t.max(1)).min(99)),
            "left": live.map(|(s, t)| t.saturating_sub(s)),
            "endedAt": self.ended_at,
        })
    }
}

/// "14 min 42 s", for pop-ups.
pub fn spoken(s: u64) -> String {
    match (s / 3600, s / 60 % 60, s % 60) {
        (0, 0, s) => format!("{s} s"),
        (0, m, s) => format!("{m} min {s} s"),
        (h, m, _) => format!("{h} h {m} min"),
    }
}

#[derive(Debug, PartialEq)]
pub enum Alarm {
    /// (which part raised it, what to tell the person)
    Raise(String, String),
    /// The part that recovered. Empty means everything.
    Clear(String),
}

fn blank(v: &Value) -> bool {
    match v {
        Value::Null => true,
        Value::Array(a) => a.is_empty(),
        Value::Object(m) => m.values().all(blank),
        Value::String(s) => s.is_empty(),
        _ => false,
    }
}

/// Whether a message is an alarm. Levels, parts and types are the ones in xTool
/// Studio's F2 Ultra UV plugin; the wording is ours.
pub fn alarm(url: &str, v: &Value) -> Option<Alarm> {
    let low = url.to_lowercase();
    let by_name = low.contains("alarm") || low.contains("/fire") || low.contains("emergency");
    let (module, kind) = (v["module"].as_str().unwrap_or(""), v["type"].as_str().unwrap_or(""));
    if module.is_empty() {
        return by_name.then(|| if blank(v) {
            Alarm::Clear(String::new())
        } else {
            Alarm::Raise(url.into(), "The machine raised an alarm".into())
        });
    }
    if kind.contains("RECOVER") || (module == "EMERGENCY_STOP" && kind == "RESUME") {
        return Some(Alarm::Clear(module.into()));
    }
    if module == "DISPLAY" && v["info"]["action"] == "flameClear" {
        return Some(Alarm::Clear("FIRE_RECOGNITION".into()));
    }
    let serious = match v["level"].as_str() {
        Some("fatal" | "error" | "warning") => true,
        Some(_) => module == "EMERGENCY_STOP",
        None => by_name,
    };
    serious.then(|| {
        let text = match (module, kind) {
            ("FIRE_RECOGNITION", _) => "Possible flame detected. Check the machine now".into(),
            ("EMERGENCY_STOP", _) => "The emergency stop was pressed".into(),
            ("LASER_HEAD", "TMP_HIGH") => "The laser is too hot".into(),
            ("LASER_HEAD", _) => "Laser head fault".into(),
            ("GYRO_SENSOR", _) => "The machine was moved or tilted".into(),
            ("MOTOR_DRIVER" | "MOTOR_ALL", _) => "Motor fault".into(),
            ("CAMERA", _) => "Camera fault".into(),
            _ => format!("{module}: {kind}"),
        };
        Alarm::Raise(module.into(), text)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mode(j: &mut Job, m: &str, task: &str, took: u64, now: u64) -> Option<Notice> {
        j.mode(m, &json!({"mode": m, "taskId": task, "timeUse": took}), true, now)
    }
    fn status(j: &mut Job, t: &str, info: &str, now: u64) -> Option<Notice> {
        j.event(&json!({"info": info, "level": "notice", "module": "STATUS_CONTROLLER", "type": t}), now)
    }

    /// The messages a real F2 Ultra UV sent for one job, copied from its own log.
    #[test]
    fn a_real_job_from_start_to_finish() {
        let mut j = Job::default();
        assert_eq!(mode(&mut j, "P_WORK", "474f", 0, 0), None);
        status(&mut j, "WORK_PREPARED", "working", 0);
        assert_eq!(j.phase, Phase::Ready);
        mode(&mut j, "P_WORKING", "474f", 0, 10_000);
        status(&mut j, "WORK_STARTED", "working", 10_001);
        assert_eq!(j.phase, Phase::Running);
        let v = j.view(Some(840), 520_000);
        assert_eq!((v["elapsed"].as_u64(), v["percent"].as_u64(), v["left"].as_u64()), (Some(510), Some(60), Some(330)));
        let done = json!({"info": {"result": "success", "taskId": "474f", "timeUse": 882}, "module": "WORK_RESULT", "type": "WORK_FINISHED"});
        assert_eq!(j.event(&done, 892_000), Some(Notice::Done(Some(882))));
        // The machine then says the same thing twice more. One pop-up is enough.
        assert_eq!(status(&mut j, "WORK_FINISHED", "working", 892_001), None);
        assert_eq!(mode(&mut j, "P_WORK_DONE", "474f", 882, 892_002), None);
        assert_eq!(mode(&mut j, "P_IDLE", "474f", 882, 900_000), None);
        assert_eq!((j.phase, j.view(Some(840), 0)["elapsed"].as_u64()), (Phase::Done, Some(882)));
    }

    #[test]
    fn framing_is_not_a_job() {
        let mut j = Job::default();
        mode(&mut j, "P_WORKING", "", 0, 0);
        status(&mut j, "WORK_STARTED", "framing", 1);
        assert_eq!(j.phase, Phase::Framing);
        assert_eq!(j.mode("P_WORKING", &json!({"taskId": "last"}), false, 2), None);
        assert_eq!(j.phase, Phase::Framing);
        assert_eq!(status(&mut j, "WORK_FINISHED", "framing", 3), None);
        assert_eq!(mode(&mut j, "P_IDLE", "", 40, 4), None);
        assert_eq!(j.phase, Phase::None);
    }

    #[test]
    fn a_job_started_at_the_machine_may_have_no_task() {
        let mut j = Job::default();
        mode(&mut j, "P_WORKING", "", 0, 0);
        status(&mut j, "WORK_STARTED", "working", 1);
        assert_eq!(j.phase, Phase::Running);
    }

    #[test]
    fn pausing_stops_the_clock() {
        let mut j = Job::default();
        mode(&mut j, "P_WORKING", "a", 0, 0);
        status(&mut j, "WORK_PAUSED", "working", 60_000);
        mode(&mut j, "P_WORK", "a", 0, 61_000);
        assert_eq!((j.phase, j.elapsed(500_000)), (Phase::Paused, Some(60)));
        status(&mut j, "WORK_STARTED", "working", 600_000);
        assert_eq!((j.phase, j.elapsed(610_000)), (Phase::Running, Some(70)));
        assert_eq!(status(&mut j, "WORK_STOPED", "working", 610_000), None);
        assert_eq!(mode(&mut j, "P_IDLE", "a", 0, 611_000), None);
        assert_eq!(j.phase, Phase::Stopped);
    }

    #[test]
    fn joining_part_way_uses_the_machines_clock() {
        let mut j = Job::default();
        j.mode("P_WORKING", &json!({"taskId": "a"}), false, 0);
        assert_eq!((j.phase, j.elapsed(5_000)), (Phase::Running, None));
        j.progress(&json!({"time": 0}), 5_000);
        assert_eq!(j.elapsed(5_000), None);
        j.progress(&json!({"time": 300}), 5_000);
        assert_eq!(j.elapsed(15_000), Some(310));
        // Milliseconds would be spotted once we have a clock of our own.
        j.progress(&json!({"time": 320_000}), 25_000);
        assert_eq!(j.elapsed(25_000), Some(320));
        assert_eq!(j.mode("P_IDLE", &json!({}), false, 30_000), Some(Notice::Ended));
    }

    #[test]
    fn the_x1_is_followed_by_mode_alone() {
        let mut j = Job::default();
        for (m, phase) in [("WorkReady", Phase::Ready), ("WorkPlay", Phase::Running), ("WorkPause", Phase::Paused), ("WorkPlay", Phase::Running)] {
            j.mode(m, &json!({"mode": m}), true, 0);
            assert_eq!(j.phase, phase, "{m}");
        }
        assert_eq!(j.mode("Idle", &json!({}), true, 9), Some(Notice::Ended));
    }

    #[test]
    fn alarms_and_recoveries() {
        let raise = |u: &str, v: Value| matches!(alarm(u, &v), Some(Alarm::Raise(..)));
        assert!(raise("/fire/alarm", json!({"level": "warning", "module": "FIRE_RECOGNITION", "type": "FIND_EXCEPTION"})));
        assert!(raise("/emergency_stop/status", json!({"level": "notice", "module": "EMERGENCY_STOP", "type": "VOLTAGE_TRIGGER"})));
        assert!(raise("/v1/platform/device/alarm", json!([{"code": 3}])));
        // Sent by the real F2 every time it starts up.
        let ok = json!({"level": "notice", "module": "LASER_HEAD", "type": "TMP_RECOVER"});
        assert_eq!(alarm("/laser_head/alarm", &ok), Some(Alarm::Clear("LASER_HEAD".into())));
        assert_eq!(alarm("/laser_head/alarm", &json!({"level": "notice", "module": "LASER_HEAD", "type": "UV_READY"})), None);
        assert_eq!(alarm("/work/mode", &json!({"level": "notice", "module": "STATUS_CONTROLLER", "type": "MODE_CHANGE"})), None);
        assert_eq!(alarm("/v1/platform/device/alarm", &json!({"alarms": []})), Some(Alarm::Clear(String::new())));
        assert_eq!(alarm("/device/config", &json!({"info": {"flameAlarm": true}, "module": "DEVICE_CONFIG", "type": "INFO", "level": "notice"})), None);
    }
}
