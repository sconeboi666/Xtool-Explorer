//! The job file xTool Studio sends (`tmp.xf`): a tar archive holding, in order,
//! preview.jpg, border.gcode, motion.bgcode (the big one) and description.json.
//! Only the picture and the description are wanted, so `Reader` says which small
//! pieces to fetch and skips over the toolpath, which can be many megabytes.
use serde_json::{json, Value};

const BLOCK: u64 = 512;
const FIRST: u64 = 32 * 1024;
const STEP: u64 = 4 * 1024;
const BIGGEST: u64 = 512 * 1024;

#[derive(Default)]
pub struct Reader {
    file: u64,
    /// Where the next archive entry starts.
    pos: u64,
    need: u64,
    pub picture: Option<Vec<u8>>,
    pub about: Option<Value>,
    done: bool,
}

/// Name and size from a tar header, if its checksum is right.
fn header(b: &[u8]) -> Option<(String, u64)> {
    let text = |r: std::ops::Range<usize>| {
        let s = &b[r];
        String::from_utf8_lossy(&s[..s.iter().position(|c| *c == 0).unwrap_or(s.len())]).trim().to_string()
    };
    let octal = |r| u64::from_str_radix(&text(r), 8).ok();
    let sum: u64 = b[..512].iter().enumerate().map(|(i, c)| if (148..156).contains(&i) { 32 } else { u64::from(*c) }).sum();
    if octal(148..156)? != sum {
        return None;
    }
    // Sizes too big for octal are stored as plain bytes, marked by the top bit.
    let size = if b[124] & 0x80 != 0 {
        b[128..136].iter().fold(0u64, |a, c| a << 8 | u64::from(*c))
    } else {
        octal(124..136)?
    };
    Some((text(0..100), size))
}

impl Reader {
    pub fn new(file: u64) -> Self {
        Reader { file, need: FIRST, ..Reader::default() }
    }

    /// The next (offset, length) to fetch, or None when there's nothing left to read.
    pub fn next(&self) -> Option<(u64, u64)> {
        let found_all = self.picture.is_some() && self.about.is_some();
        (!self.done && !found_all && self.pos + BLOCK <= self.file)
            .then(|| (self.pos, self.need.min(self.file - self.pos)))
    }

    /// Take the bytes asked for by `next`.
    pub fn feed(&mut self, bytes: &[u8]) {
        let (start, have) = (self.pos, bytes.len() as u64);
        self.need = STEP;
        loop {
            let at = self.pos - start;
            if at + BLOCK > have {
                self.done |= at == 0;
                return;
            }
            let Some((name, size)) = header(&bytes[at as usize..]) else {
                self.done = true; // the blank block that ends the archive, or not an archive
                return;
            };
            let wanted = size <= BIGGEST && (name.ends_with("preview.jpg") || name.ends_with("description.json"));
            if wanted {
                if at + BLOCK + size > have {
                    // Cut off part way: ask again for exactly this entry.
                    self.done |= at == 0 && self.pos + BLOCK + size > self.file;
                    self.need = BLOCK + size;
                    return;
                }
                let body = &bytes[(at + BLOCK) as usize..(at + BLOCK + size) as usize];
                if name.ends_with(".jpg") {
                    self.picture = Some(body.to_vec());
                } else {
                    self.about = serde_json::from_slice(body).ok();
                }
            }
            match size.checked_add(BLOCK - 1) {
                Some(s) if s < 1 << 40 => self.pos += BLOCK + s / BLOCK * BLOCK,
                _ => {
                    self.done = true;
                    return;
                }
            }
        }
    }
}

/// The picture's type, judged by its first bytes. Anything else isn't shown.
pub fn image_type(b: &[u8]) -> Option<&'static str> {
    match b {
        [0xFF, 0xD8, 0xFF, ..] => Some("image/jpeg"),
        [0x89, b'P', b'N', b'G', ..] => Some("image/png"),
        _ => None,
    }
}

/// Studio's own time estimate in seconds. It is written as text, such as "840".
pub fn seconds(about: &Value) -> Option<u64> {
    let t = &about["time"];
    let n = t.as_f64().or_else(|| t.as_str()?.trim().parse().ok())?;
    (n >= 1.0 && n < 3e7).then_some(n.round() as u64)
}

/// The parts of the description worth showing.
pub fn details(about: &Value) -> Value {
    json!({"mode": about["mode"].as_str(), "light": about["light"].as_str(), "created": about["create_time"].as_str()})
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str, body: &[u8]) -> Vec<u8> {
        let mut h = vec![0u8; 512];
        h[..name.len()].copy_from_slice(name.as_bytes());
        h[124..135].copy_from_slice(format!("{:011o}", body.len()).as_bytes());
        h[148..156].fill(b' ');
        let sum: u32 = h.iter().map(|c| u32::from(*c)).sum();
        h[148..154].copy_from_slice(format!("{sum:06o}").as_bytes());
        h[154] = 0;
        h.extend(body);
        h.resize(h.len().div_ceil(512) * 512, 0);
        h
    }

    fn read(file: &[u8]) -> (Reader, u64) {
        let (mut r, mut fetched, mut rounds) = (Reader::new(file.len() as u64), 0, 0);
        while let Some((at, len)) = r.next() {
            fetched += len;
            rounds += 1;
            assert!(rounds < 10, "never finishes");
            r.feed(&file[at as usize..(at + len) as usize]);
        }
        (r, fetched)
    }

    fn job(picture: &[u8], motion: usize) -> Vec<u8> {
        let mut f = entry("preview.jpg", picture);
        f.extend(entry("border.gcode", &[b'G'; 446]));
        f.extend(entry("motion.bgcode", &vec![7; motion]));
        f.extend(entry("description.json", br#"{"mode":"LASER_PLANE","light":"uv","time":"840"}"#));
        f.extend([0; 1024]);
        f
    }

    #[test]
    fn layout_matches_the_real_machine() {
        // The F2's log for a real job: a 6250-byte picture, with the toolpath at 8704.
        // A second: 8786 bytes, toolpath at 11264.
        for (picture, offset) in [(6250, 8704), (8786, 11264)] {
            let f = job(&vec![1; picture], 100);
            assert_eq!(f[offset - 512..offset - 499], *b"motion.bgcode");
        }
    }

    #[test]
    fn picture_and_time_are_found_without_reading_the_toolpath() {
        let picture = [&[0xFF, 0xD8, 0xFF][..], &[9; 6247]].concat();
        let (r, fetched) = read(&job(&picture, 10_000_000));
        assert_eq!(r.picture.as_deref(), Some(&picture[..]));
        assert_eq!(seconds(r.about.as_ref().unwrap()), Some(840));
        assert!(fetched < 64 * 1024, "{fetched}");
    }

    #[test]
    fn a_picture_bigger_than_the_first_piece_is_asked_for_again() {
        let (r, _) = read(&job(&vec![5; 100_000], 10));
        assert_eq!(r.picture.unwrap().len(), 100_000);
        assert!(r.about.is_some());
    }

    #[test]
    fn damaged_or_odd_files_end_quietly() {
        for f in [vec![], vec![0; 600], vec![0xFF; 5000], job(&[1; 50], 9)[..700].to_vec(), entry("preview.jpg", &[1; 900])[..1000].to_vec()] {
            read(&f);
        }
        assert_eq!(seconds(&json!({"time": "-1"})), None);
        assert_eq!(seconds(&json!({})), None);
        assert_eq!(image_type(b"<svg"), None);
    }
}
