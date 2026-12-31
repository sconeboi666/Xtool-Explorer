//! Machines and their commands, loaded from machines.json.
use serde::Deserialize;
use serde_json::{Map, Value};
use std::collections::HashMap;

#[derive(Deserialize, Clone)]
pub struct Read {
    pub group: String,
    pub label: String,
    pub path: String,
    pub sets: Vec<String>,
    #[serde(default)]
    pub params: Map<String, Value>,
    #[serde(default)]
    pub data: Map<String, Value>,
}

#[derive(Deserialize, Clone)]
pub struct Write {
    pub label: String,
    pub command: String,
    pub sets: Vec<String>,
}

#[derive(Deserialize, Clone)]
pub struct Model {
    pub name: String,
    pub codes: Vec<String>,
    pub sets: Vec<String>,
    /// Latest firmware this app knows of, as a local reference to flag updates.
    #[serde(default)]
    pub firmware: Option<String>,
}

#[derive(Deserialize)]
pub struct Catalog {
    pub sets: HashMap<String, String>,
    pub machines: Vec<Model>,
    pub reads: Vec<Read>,
    pub writes: Vec<Write>,
}

/// Parts of a path that could make a "read" do something. These are refused
/// even if someone adds them to machines.json.
const BLOCKED: &[&str] = &[
    "usb-", "upgrade", "debug", "/control", "reset", "restore", "wakeup", "signaling", "token",
    "/snap", "/image", "go-home", "/api/", "/move", "delete", "clear", "restart", "/log", "ap-list",
    "bind", "sign", "/start", "/stop", "/clean", "credentials", "filetransfer", "backup",
];

fn plain(s: &str) -> String {
    s.chars().filter(char::is_ascii_alphanumeric).collect::<String>().to_uppercase()
}

pub fn shares(a: &[String], b: &[String]) -> bool {
    a.iter().any(|x| b.contains(x))
}

impl Read {
    fn check(&self) -> Result<(), String> {
        let path = self.path.to_lowercase();
        let tidy = path.starts_with("/v1/")
            && path.chars().all(|c| c.is_ascii_alphanumeric() || "/_-".contains(c));
        let blocked = BLOCKED.iter().any(|w| path.contains(w));
        let action_ok = [&self.params, &self.data].iter().all(|m| {
            m.get("action").is_none_or(|a| matches!(a.as_str(), Some("get" | "get_coord" | "query")))
        });
        if tidy && !blocked && action_ok {
            Ok(())
        } else {
            Err(format!("\"{}\" ({}) isn't a plain read command", self.label, self.path))
        }
    }

    pub fn detail(&self) -> String {
        match self.params.iter().next() {
            Some((k, v)) => format!("{}?{k}={}", self.path, v.as_str().unwrap_or("")),
            None => self.path.clone(),
        }
    }
}

impl Catalog {
    pub fn parse(text: &str) -> Result<Self, String> {
        let c: Catalog = serde_json::from_str(text).map_err(|e| e.to_string())?;
        c.reads.iter().try_for_each(Read::check)?;
        Ok(c)
    }

    /// Match on the model code first, then on the name the machine reports.
    pub fn identify(&self, info: &Value) -> Option<Model> {
        let get = |k: &str| plain(info.get(k).and_then(Value::as_str).unwrap_or(""));
        let (code, name) = (get("deviceCode"), get("deviceName"));
        let best = |test: &dyn Fn(&str) -> bool| {
            self.machines
                .iter()
                .flat_map(|m| m.codes.iter().map(move |c| (plain(c), m)))
                .filter(|(c, _)| test(c))
                .max_by_key(|(c, _)| c.len())
                .map(|(_, m)| m.clone())
        };
        let factory = |c: &str| c.len() == 5 && c[2..].bytes().all(|b| b.is_ascii_digit());
        best(&|c| code == c || (factory(c) && code.starts_with(c)))
            .or_else(|| best(&|c| name.contains(&format!("XTOOL{c}"))))
    }

    pub fn origin(&self, sets: &[String]) -> String {
        let names: Vec<_> = sets.iter().map(|s| self.sets.get(s).unwrap_or(s).as_str()).collect();
        names.join("; ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn catalog() -> Catalog {
        Catalog::parse(include_str!("../machines.json")).unwrap()
    }

    #[test]
    fn built_in_list_is_complete() {
        let c = catalog();
        for s in c.reads.iter().flat_map(|r| &r.sets).chain(c.writes.iter().flat_map(|w| &w.sets)) {
            assert!(c.sets.contains_key(s), "no description for {s}");
        }
        let mut seen: Vec<_> = c.reads.iter().map(Read::detail).collect();
        let total = seen.len();
        seen.sort();
        seen.dedup();
        assert_eq!(seen.len(), total, "a command is listed twice");
    }

    #[test]
    fn machines_are_recognised() {
        let c = catalog();
        let name = |v| c.identify(&v).map(|m| m.name);
        assert_eq!(name(json!({"deviceCode": "JS001"})).as_deref(), Some("X1"));
        assert_eq!(name(json!({"deviceCode": "GS009-CLASS-4"})).as_deref(), Some("F2 Ultra UV"));
        assert_eq!(name(json!({"deviceCode": "GS009-CLASS-1"})).as_deref(), Some("F2 Ultra UV"));
        assert_eq!(name(json!({"deviceCode": "F2"})).as_deref(), Some("F2"));
        assert_eq!(name(json!({"deviceName": "xTool_F2_Ultra_UV"})).as_deref(), Some("F2 Ultra UV"));
        assert_eq!(name(json!({"deviceName": "xTool_X1_A1B2C3"})).as_deref(), Some("X1"));
        assert_eq!(name(json!({"deviceCode": "ZZ123", "deviceName": "Shed"})), None);
        assert_eq!(name(json!(null)), None);
    }

    #[test]
    fn unsafe_commands_are_refused() {
        for (path, data) in [
            ("/v1/project/inkjet/usb-write", json!({})),
            ("/v1/project/sleep-wakeup", json!({})),
            ("/v1/device/upgrade-mode", json!({})),
            ("/v1/peripheral/param", json!({"action": "on"})),
            ("/other", json!({})),
        ] {
            let text = json!({"sets": {}, "machines": [], "writes": [], "reads": [
                {"group": "g", "label": "l", "path": path, "sets": [], "data": data}]});
            assert!(Catalog::parse(&text.to_string()).is_err(), "{path}");
        }
    }
}
