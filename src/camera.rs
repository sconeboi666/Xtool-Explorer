//! xTool's binary file-transfer framing, used here to pull a camera snapshot.
//! The F2 Ultra UV has no live video (disabled in firmware), so a "live" view
//! is a fast poll of still photos. Each photo is: ask /v1/camera/snap for a
//! filename, then download the JPEG over the file_stream channel with this
//! sliding-window protocol, and verify its MD5.
use crate::wire::crc16;

/// Wrap a payload in the BABE envelope. `calc_crc=false` sets bit 7 of the
/// type byte and zeroes the body CRC, as the firmware expects for requests.
fn envelope(body: &[u8], ptype: u8, calc_crc: bool) -> Vec<u8> {
    let len = (body.len() as u32).to_be_bytes();
    let type_byte = if calc_crc { ptype } else { ptype | 0x80 };
    let body_crc = if calc_crc { crc16(body) } else { 0 };
    let mut out = vec![0xBA, 0xBE, len[1], len[2], len[3], type_byte];
    out.extend(body_crc.to_be_bytes());
    out.extend(crc16(&out).to_be_bytes());
    out.extend(body);
    out
}

/// FILE_REQUEST (opcode 1): ask for `window` bytes starting at `offset`.
pub fn file_request(channel: u8, offset: u64, window: u32) -> Vec<u8> {
    let mut b = vec![1u8, channel];
    b.extend_from_slice(&offset.to_be_bytes()[3..8]); // 5-byte big-endian
    b.extend_from_slice(&window.to_be_bytes()[1..4]); // 3-byte big-endian
    envelope(&b, 33, false)
}

/// Pull complete FILE_DATA (opcode 129) frames out of `buf`, returning
/// (offset, content) for each and leaving any partial frame behind.
pub fn parse_file_data(buf: &mut Vec<u8>) -> Vec<(u64, Vec<u8>)> {
    let (mut out, mut pos) = (Vec::new(), 0);
    while pos + 10 <= buf.len() {
        let b = &buf[pos..];
        if b[0] != 0xBA || b[1] != 0xBE || crc16(&b[..8]) != u16::from_be_bytes([b[8], b[9]]) {
            pos += 1;
            continue;
        }
        let end = pos + 10 + u32::from_be_bytes([0, b[2], b[3], b[4]]) as usize;
        if end > buf.len() {
            break;
        }
        let body = &buf[pos + 10..end];
        // FILE_DATA: opcode(1) + channel(1) + offset(5) + content
        if body.len() >= 7 && body[0] == 129 {
            let offset = body[2..7].iter().fold(0u64, |a, &x| (a << 8) | x as u64);
            out.push((offset, body[7..].to_vec()));
        }
        pos = end;
    }
    buf.drain(..pos);
    out
}

pub fn md5_hex(data: &[u8]) -> String {
    use md5::{Digest, Md5};
    let mut h = Md5::new();
    h.update(data);
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

pub fn base64(data: &[u8]) -> String {
    const C: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = (b[0] as u32) << 16 | (b[1] as u32) << 8 | b[2] as u32;
        out.push(C[(n >> 18 & 63) as usize] as char);
        out.push(C[(n >> 12 & 63) as usize] as char);
        out.push(if chunk.len() > 1 { C[(n >> 6 & 63) as usize] as char } else { '=' });
        out.push(if chunk.len() > 2 { C[(n & 63) as usize] as char } else { '=' });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_request_round_trips_as_a_file_data_frame() {
        // Build a FILE_REQUEST, then hand-build the matching FILE_DATA and parse it.
        let req = file_request(1, 4096, 200);
        assert_eq!(req[5], 33 | 0x80); // type byte, crc-suppressed
        assert_eq!(&req[10..12], &[1, 1]); // opcode, channel
        // A FILE_DATA frame carrying "JPEGDATA" at offset 4096
        let mut body = vec![129u8, 1];
        body.extend_from_slice(&4096u64.to_be_bytes()[3..8]);
        body.extend_from_slice(b"JPEGDATA");
        let framed = envelope(&body, 33, true);
        let mut buf = framed.clone();
        buf.extend_from_slice(&framed[..6]); // a trailing partial frame
        let got = parse_file_data(&mut buf);
        assert_eq!(got, vec![(4096u64, b"JPEGDATA".to_vec())]);
        assert_eq!(buf.len(), 6); // partial frame kept
    }

    #[test]
    fn md5_and_base64_match_known_values() {
        assert_eq!(md5_hex(b"abc"), "900150983cd24fb0d6963f7d28e17f72");
        assert_eq!(base64(b"Man"), "TWFu");
        assert_eq!(base64(b"Ma"), "TWE=");
        assert_eq!(base64(b"M"), "TQ==");
    }
}
