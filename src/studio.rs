//! Reusing xTool Studio's own pairing, so the app doesn't need the button on
//! a machine Studio has already paired. Studio keeps, per machine, the
//! permanent token the machine issued. We read those tokens from Studio's
//! local database (read-only) and present them at sign-in. The tokens stay on
//! this computer; they are never sent anywhere but to the machine itself.
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

/// Folders where xTool Studio keeps its data, newest-named first.
fn studio_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Ok(dir) = std::env::var("XTOOL_STUDIO_DIR") {
        dirs.push(PathBuf::from(dir)); // for testing
    }
    if let Ok(appdata) = std::env::var("APPDATA") {
        // Windows
        for name in ["xTool Studio", "xcs", "xTool Creative Space"] {
            dirs.push(PathBuf::from(&appdata).join(name));
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        // macOS and Linux
        for name in ["xTool Studio", "xcs", "xTool Creative Space"] {
            dirs.push(PathBuf::from(&home).join("Library/Application Support").join(name));
            dirs.push(PathBuf::from(&home).join(".config").join(name));
        }
    }
    dirs.into_iter().filter(|d| d.is_dir()).collect()
}

/// Every database file under a Studio folder's IndexedDB and Local Storage.
fn db_files(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![dir.join("IndexedDB"), dir.join("Local Storage")];
    while let Some(d) = stack.pop() {
        let Ok(entries) = fs::read_dir(&d) else { continue };
        for e in entries.flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else if matches!(p.extension().and_then(|x| x.to_str()), Some("ldb" | "log")) {
                out.push(p);
            }
        }
    }
    out
}

fn is_hex_upper(b: u8) -> bool {
    b.is_ascii_digit() || (b'A'..=b'F').contains(&b)
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|w| w == needle)
}

/// Pull candidate pairing tokens out of a database file. A token is a 32-char
/// uppercase hex string stored right before the word "timestamp" — the shape
/// of Studio's per-machine pairing records. Asset-cache hashes are lowercase,
/// so this filter skips them.
fn tokens_in(bytes: &[u8], out: &mut Vec<String>, seen: &mut HashSet<String>) {
    let n = bytes.len();
    let mut i = 0;
    while i + 32 <= n {
        if !is_hex_upper(bytes[i]) {
            i += 1;
            continue;
        }
        let mut j = i;
        while j < n && is_hex_upper(bytes[j]) {
            j += 1;
        }
        if j - i == 32 && contains(&bytes[j..(j + 16).min(n)], b"timestamp") {
            let tok = String::from_utf8_lossy(&bytes[i..j]).into_owned();
            if seen.insert(tok.clone()) {
                out.push(tok);
            }
        }
        i = j.max(i + 1);
    }
}

/// Pairing tokens found in xTool Studio's data, to try at sign-in. Each is
/// valid for exactly one machine; the wrong ones are simply refused.
pub fn imported_tokens() -> Vec<String> {
    let (mut out, mut seen) = (Vec::new(), HashSet::new());
    for dir in studio_dirs() {
        for file in db_files(&dir) {
            if let Ok(bytes) = fs::read(&file) {
                tokens_in(&bytes, &mut out, &mut seen);
            }
        }
        if !out.is_empty() {
            break; // the first folder that has any is the live one
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    // Every token in these tests is made up.
    #[test]
    fn reads_tokens_from_a_studio_folder_on_disk() {
        let base = std::env::temp_dir().join(format!("studio-test-{}", std::process::id()));
        let leveldb = base.join("IndexedDB/atomm_renderer_0.indexeddb.leveldb");
        fs::create_dir_all(&leveldb).unwrap();
        fs::write(leveldb.join("000123.ldb"),
            b"x\x00\".token\" 0123456789ABCDEF0123456789ABCDEF\".timestampN\x00 junk").unwrap();
        std::env::set_var("XTOOL_STUDIO_DIR", &base);
        let toks = imported_tokens();
        std::env::remove_var("XTOOL_STUDIO_DIR");
        let _ = fs::remove_dir_all(&base);
        assert_eq!(toks, vec!["0123456789ABCDEF0123456789ABCDEF".to_string()], "found: {toks:?}");
    }

    #[test]
    fn finds_uppercase_tokens_next_to_timestamp_only() {
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        let blob = b"junk\".token\" 0123456789ABCDEF0123456789ABCDEF\".timestampN...\
                     \".token\" FEDCBA9876543210FEDCBA9876543210\".timestamp\
                     asset 0123456789abcdef0123456789abcdef\".md5\
                     deadbeefDEADBEEFdeadbeefDEADBEEF nope";
        tokens_in(blob, &mut out, &mut seen);
        assert_eq!(out, vec![
            "0123456789ABCDEF0123456789ABCDEF".to_string(),
            "FEDCBA9876543210FEDCBA9876543210".to_string(),
        ]);
    }

    #[test]
    fn duplicates_are_collapsed() {
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        let blob = b"AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA\"timestamp xx AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA\"timestamp";
        tokens_in(blob, &mut out, &mut seen);
        assert_eq!(out.len(), 1);
    }
}
