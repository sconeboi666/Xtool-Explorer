//! Tidying replies, and hiding private details in saved reports.
use serde_json::{Map, Value};

fn plain(key: &str) -> String {
    key.chars().filter(char::is_ascii_alphabetic).collect::<String>().to_lowercase()
}

/// Open up JSON stored inside text, and drop pairing tokens.
pub fn tidy(v: Value) -> Value {
    match v {
        Value::Object(m) => Value::Object(
            m.into_iter()
                .map(|(k, v)| {
                    let v = if plain(&k).contains("token") { "hidden".into() } else { tidy(v) };
                    (k, v)
                })
                .collect(),
        ),
        Value::Array(a) => a.into_iter().map(tidy).collect(),
        Value::String(s) if s.starts_with(['{', '[']) => match serde_json::from_str::<Value>(&s) {
            Ok(inner) => tidy(inner),
            Err(_) => Value::String(s),
        },
        v => v,
    }
}

const PRIVATE: &[&str] = &[
    "ip", "mac", "macaddr", "macaddress", "ssid", "bssid", "uuid", "deviceid", "devicename", "devid",
    "userid", "useruuid", "email", "password", "psk", "deviceip",
];

fn is_serial(key: &str) -> bool {
    matches!(key, "sn" | "serial" | "devicesn" | "tonersn" | "sncode" | "serialnumber") || key.ends_with("sn")
}

/// Replace MAC and IPv4 addresses wherever they appear in text.
fn hide_addresses(text: &str) -> String {
    let is_address = |w: &str| {
        let mac = |sep| {
            let p: Vec<_> = w.split(sep).collect();
            p.len() == 6 && p.iter().all(|x| x.len() == 2 && x.bytes().all(|b| b.is_ascii_hexdigit()))
        };
        mac(':') || mac('-') || w.parse::<std::net::Ipv4Addr>().is_ok()
    };
    let (mut out, mut word) = (String::new(), String::new());
    for c in text.chars().chain(['\0']) {
        if c.is_ascii_alphanumeric() || ".:-".contains(c) {
            word.push(c);
            continue;
        }
        let bare = word.trim_matches(['.', ':', '-']);
        // Catches "1.2.3.4:80" as well as a bare address
        let host = bare.split(':').next().unwrap_or("");
        if is_address(bare) || is_address(host) {
            out.push_str("hidden");
        } else {
            out.push_str(&word);
        }
        word.clear();
        if c != '\0' {
            out.push(c);
        }
    }
    out
}

/// A copy that's safe to share. Serials keep their last four characters, so
/// two cartridges can still be told apart.
pub fn mask(v: &Value) -> Value {
    match v {
        Value::Object(m) => {
            let mut out = Map::new();
            for (k, v) in m {
                let key = plain(k);
                let simple = !v.is_object() && !v.is_array();
                let hidden = if simple && is_serial(&key) {
                    let s: Vec<char> = v.as_str().unwrap_or("").chars().collect();
                    if s.len() > 8 {
                        format!("...{}", s[s.len() - 4..].iter().collect::<String>()).into()
                    } else {
                        "hidden".into()
                    }
                } else if simple && PRIVATE.contains(&key.as_str()) || key.starts_with("wlan") && simple {
                    "hidden".into()
                } else {
                    mask(v)
                };
                out.insert(hide_addresses(k), hidden);
            }
            Value::Object(out)
        }
        Value::Array(a) => a.iter().map(mask).collect(),
        Value::String(s) => hide_addresses(s).into(),
        v => v.clone(),
    }
}

/// Every ink-related value in a scan's answers, as a path -> value map.
pub fn ink_levels(reads: &[Value]) -> Map<String, Value> {
    fn ink_word(key: &str) -> bool {
        let p: String = key.chars().filter(char::is_ascii_alphabetic).collect::<String>().to_lowercase();
        ["ink", "toner", "cartridge", "remain"].iter().any(|w| p.contains(w)) || p == "level"
    }
    fn walk(v: &Value, trail: &str, out: &mut Map<String, Value>) {
        match v {
            Value::Object(m) => {
                let cmyk: Vec<_> = ["C", "M", "Y", "K"]
                    .iter()
                    .filter_map(|c| m.iter().find(|(k, _)| k.eq_ignore_ascii_case(c)))
                    .collect();
                if cmyk.len() == 4 {
                    for (k, val) in cmyk {
                        out.insert(format!("{trail} > {}", k.to_uppercase()), val.clone());
                    }
                    return;
                }
                for (k, val) in m {
                    let t = if trail.is_empty() { k.clone() } else { format!("{trail} > {k}") };
                    if ink_word(k) && !val.is_object() && !val.is_array() {
                        out.insert(t, val.clone());
                    } else {
                        walk(val, &t, out);
                    }
                }
            }
            Value::Array(a) => a.iter().enumerate().for_each(|(i, x)| walk(x, &format!("{trail}[{i}]"), out)),
            _ => {}
        }
    }
    let mut out = Map::new();
    for r in reads.iter().filter(|r| r["result"] == "yes") {
        walk(&r["data"], r["path"].as_str().unwrap_or(""), &mut out);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reports_hide_private_details() {
        let m = mask(&json!({
            "TonerSN": "CART987654321", "sn": "SHORT", "mac_addr": "AA:BB:CC:DD:EE:FF", "ssid": "Home",
            "note": "at 192.168.1.9, or 192.168.1.9:80", "AA:BB:CC:DD:EE:FF": [{"deviceName": "Shed"}],
            "version": "40.130.021.02", "level": 42
        }));
        assert_eq!(m, json!({
            "TonerSN": "...4321", "sn": "hidden", "mac_addr": "hidden", "ssid": "hidden",
            "note": "at hidden, or hidden", "hidden": [{"deviceName": "hidden"}],
            "version": "40.130.021.02", "level": 42
        }));
    }

    #[test]
    fn ink_fields_are_gathered_from_anywhere() {
        let reads = json!([
            {"result": "yes", "path": "ink-volume", "data": {"C": 0, "M": 42, "Y": 38, "K": 51}},
            {"result": "yes", "path": "info", "data": {"TonerSN": "X", "nested": {"inkLevel": 7}}},
            {"result": "no", "path": "skip", "data": {"ink": 1}}
        ]);
        let got = ink_levels(reads.as_array().unwrap());
        assert_eq!(got.get("ink-volume > M"), Some(&json!(42)));
        assert_eq!(got.get("info > nested > inkLevel"), Some(&json!(7)));
        assert!(got.contains_key("info > TonerSN"));
        assert!(!got.keys().any(|k| k.starts_with("skip")));
    }

    #[test]
    fn nested_text_is_opened_and_tokens_dropped() {
        let v = tidy(json!({"custom": "{\"inkUsed\":{\"C\":1}}", "sessionToken": "secret", "bad": "{oops"}));
        assert_eq!(v, json!({"custom": {"inkUsed": {"C": 1}}, "sessionToken": "hidden", "bad": "{oops"}));
    }
}
