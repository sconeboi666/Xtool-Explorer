//! The packet format the machines use inside the WebSocket.
use serde_json::Value;

/// CRC-16/ARC.
pub fn crc16(data: &[u8]) -> u16 {
    data.iter().fold(0u16, |mut crc, b| {
        crc ^= u16::from(*b);
        for _ in 0..8 {
            crc = if crc & 1 == 1 { (crc >> 1) ^ 0xA001 } else { crc >> 1 };
        }
        crc
    })
}

pub fn encode(message: &Value) -> Vec<u8> {
    let body = message.to_string().into_bytes();
    let len = (body.len() as u32).to_be_bytes();
    let mut out = vec![0xBA, 0xBE, len[1], len[2], len[3], 4];
    out.extend(crc16(&body).to_be_bytes());
    let head = crc16(&out);
    out.extend(head.to_be_bytes());
    out.extend(body);
    out
}

/// Take every complete message out of `buf`, leaving any unfinished tail.
pub fn decode(buf: &mut Vec<u8>) -> Vec<Value> {
    let (mut out, mut pos) = (Vec::new(), 0);
    while pos + 10 <= buf.len() {
        let b = &buf[pos..];
        if b[0] != 0xBA || b[1] != 0xBE || crc16(&b[..8]) != u16::from_be_bytes([b[8], b[9]]) {
            pos += 1;
            continue;
        }
        let end = 10 + u32::from_be_bytes([0, b[2], b[3], b[4]]) as usize;
        if b.len() < end {
            break;
        }
        let body = &b[10..end];
        let intact = b[5] & 0x80 != 0 || crc16(body) == u16::from_be_bytes([b[6], b[7]]);
        if intact && b[5] & 0x7F == 4 {
            if let Ok(v @ Value::Object(_)) = serde_json::from_slice(body) {
                out.push(v);
            }
        }
        pos += end;
    }
    buf.drain(..pos);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn crc_matches_the_published_check_value() {
        assert_eq!(crc16(b"123456789"), 0xBB3D);
    }

    #[test]
    fn packets_survive_noise_splits_and_damage() {
        let msg = json!({"type": "response", "data": {"a": "é"}});
        let packet = encode(&msg);
        let mut buf = b"zz".to_vec();
        buf.extend(&packet);
        buf.extend(&packet[..9]);
        assert_eq!(decode(&mut buf), vec![msg.clone()]);
        buf.extend(&packet[9..]);
        assert_eq!(decode(&mut buf), vec![msg]);
        assert!(buf.is_empty());
        let mut bad = packet.clone();
        *bad.last_mut().unwrap() ^= 1;
        assert!(decode(&mut bad).is_empty());
    }
}
