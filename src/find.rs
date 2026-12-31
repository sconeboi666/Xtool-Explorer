//! Finding machines on Wi-Fi, Ethernet and USB. Over USB these machines show
//! up as a small network with a fixed address, so everything else is the same.
use aes::cipher::{block_padding::Pkcs7, BlockDecryptMut, BlockEncryptMut, KeyIvInit};
use serde_json::{json, Value};
use socket2::{Domain, Protocol, Socket, Type};
use std::collections::BTreeMap;
use std::net::{Ipv4Addr, SocketAddrV4};
use std::time::Duration;
use tokio::net::{TcpStream, UdpSocket};
use tokio::sync::mpsc;
use tokio::time::{sleep, timeout};

const USB: [Ipv4Addr; 2] = [Ipv4Addr::new(201, 234, 3, 1), Ipv4Addr::new(172, 25, 3, 1)];
const GROUPS: [(Ipv4Addr, u16, u32); 4] = [
    (Ipv4Addr::new(224, 0, 0, 251), 5353, 1),
    (Ipv4Addr::new(224, 0, 0, 252), 5354, 1),
    (Ipv4Addr::new(239, 0, 1, 251), 25353, 4),
    (Ipv4Addr::new(239, 0, 1, 252), 25354, 4),
];
// Published by the ha-xtool project. They only wrap the "who's there?"
// message, and are the same for every machine.
const ASK_KEY: &[u8; 32] = b"makeblockmakeblockmakeblock-2025";
const REPLY_KEY: &[u8; 32] = b"makeblocsdbfjssjkkejqbcsdjfbqlla";

/// This computer's own address and netmask on one network.
pub type Net = (Ipv4Addr, Ipv4Addr);

pub fn networks() -> Vec<Net> {
    let list = if_addrs::get_if_addrs().unwrap_or_default();
    list.into_iter()
        .filter_map(|i| match i.addr {
            if_addrs::IfAddr::V4(a) if !a.ip.is_loopback() => Some((a.ip, a.netmask)),
            _ => None,
        })
        .collect()
}

fn attached(ip: Ipv4Addr, nets: &[Net]) -> bool {
    nets.iter().any(|(own, mask)| {
        let m = u32::from(*mask);
        m != 0 && u32::from(*own) & m == u32::from(ip) & m
    })
}

fn usb_range(ip: Ipv4Addr) -> bool {
    USB.iter().any(|u| u.octets()[..3] == ip.octets()[..3])
}

pub fn is_usb(ip: Ipv4Addr, nets: &[Net]) -> bool {
    usb_range(ip) && attached(ip, nets)
}

/// Only this computer's own networks. 201.234.3.1 is also a real internet
/// address, so it's allowed only while the USB link is there.
pub fn check(ip: Ipv4Addr, nets: &[Net]) -> Result<(), &'static str> {
    if usb_range(ip) && !attached(ip, nets) {
        Err("No USB link to a machine. Check the cable, that the machine is on, and that xTool Studio shows its RNDIS driver as installed")
    } else if ip.is_loopback() || !(ip.is_private() || ip.is_link_local() || attached(ip, nets)) {
        Err("Enter the machine's local IP address, such as 192.168.1.50")
    } else {
        Ok(())
    }
}

fn seal(message: &Value, key: &[u8; 32]) -> Vec<u8> {
    let mut iv = [0u8; 16];
    getrandom::fill(&mut iv).expect("the system's random source is unavailable");
    let mut out = iv.to_vec();
    out.extend(
        cbc::Encryptor::<aes::Aes256>::new(key.into(), &iv.into())
            .encrypt_padded_vec_mut::<Pkcs7>(message.to_string().as_bytes()),
    );
    out
}

fn unseal(packet: &[u8], key: &[u8; 32]) -> Option<Value> {
    let (iv, body) = packet.split_at_checked(16)?;
    let iv: [u8; 16] = iv.try_into().ok()?;
    let text = cbc::Decryptor::<aes::Aes256>::new(key.into(), &iv.into())
        .decrypt_padded_vec_mut::<Pkcs7>(body)
        .ok()?;
    serde_json::from_slice(&text).ok()
}

fn question(id: u32) -> Value {
    json!({"type": "deviceFind", "method": "request", "data": {
        "version": "1.0", "clientType": "atomnClient", "requestId": id,
        "key": std::str::from_utf8(REPLY_KEY).unwrap_or(""),
    }})
}

/// The machine's name, if this is an answer to our question.
fn answer(v: &Value, id: u32) -> Option<String> {
    let ours = v["type"] == "deviceFind" && v["method"] == "response" && v["data"]["requestId"] == id;
    let name = v["data"]["deviceName"].as_str().filter(|n| !n.is_empty()).unwrap_or("xTool machine");
    ours.then(|| name.replace('_', " "))
}

fn udp(bind: SocketAddrV4) -> std::io::Result<Socket> {
    let s = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
    s.set_reuse_address(true)?;
    #[cfg(unix)]
    s.set_reuse_port(true)?;
    s.bind(&bind.into())?;
    s.set_nonblocking(true)?;
    Ok(s)
}

fn listen(socket: UdpSocket, id: u32, found: mpsc::Sender<(Ipv4Addr, String)>) {
    tokio::spawn(async move {
        let mut buf = vec![0u8; 8192];
        // Stops when the search ends, because nobody is receiving any more
        while let Some(Ok((n, from))) = tokio::select! {
            r = socket.recv_from(&mut buf) => Some(r),
            _ = found.closed() => None,
        } {
            let name = unseal(&buf[..n], REPLY_KEY).and_then(|v| answer(&v, id));
            // Use the address the answer came from. The one inside it can be
            // the machine's Wi-Fi address even when it answered over USB.
            if let (Some(name), std::net::IpAddr::V4(ip)) = (name, from.ip()) {
                let _ = found.send((ip, name)).await;
            }
        }
    });
}

async fn port_open(ip: Ipv4Addr, port: u16) -> bool {
    matches!(timeout(Duration::from_millis(1500), TcpStream::connect((ip, port))).await, Ok(Ok(_)))
}

/// Ask every network this computer is on. Takes about three seconds.
pub async fn machines() -> Vec<Value> {
    let nets = networks();
    let mut id = [0u8; 4];
    getrandom::fill(&mut id).expect("the system's random source is unavailable");
    let id = u32::from_be_bytes(id);
    let (tx, mut rx) = mpsc::channel(32);

    // Some answers come to the group's own port, so listen there as well.
    for (group, port, _) in GROUPS {
        let Ok(s) = udp(SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, port)) else { continue };
        for (own, _) in &nets {
            let _ = s.join_multicast_v4(&group, own);
        }
        if let Ok(s) = UdpSocket::from_std(s.into()) {
            listen(s, id, tx.clone());
        }
    }
    // One asking socket per network, so USB is asked as well as Wi-Fi.
    for (own, mask) in nets.clone() {
        let Ok(s) = udp(SocketAddrV4::new(own, 0)) else { continue };
        let _ = s.set_multicast_if_v4(&own);
        let Ok(asker) = s.try_clone().and_then(|c| UdpSocket::from_std(c.into())) else { continue };
        if let Ok(s) = UdpSocket::from_std(s.into()) {
            listen(s, id, tx.clone());
        }
        let packet = seal(&question(id), ASK_KEY);
        tokio::spawn(async move {
            for _ in 0..3 {
                for (group, port, ttl) in GROUPS {
                    let _ = asker.set_multicast_ttl_v4(ttl);
                    let _ = asker.send_to(&packet, (group, port)).await;
                }
                for ip in USB.into_iter().filter(|ip| attached(*ip, &[(own, mask)])) {
                    for port in [25353, 25454] {
                        let _ = asker.send_to(&packet, (ip, port)).await;
                    }
                }
                sleep(Duration::from_millis(400)).await;
            }
        });
    }
    drop(tx);

    let mut list = BTreeMap::new();
    let _ = timeout(Duration::from_secs(3), async {
        while let Some((ip, name)) = rx.recv().await {
            if check(ip, &nets).is_ok() {
                list.insert(ip, (name, false));
            }
        }
    })
    .await;
    // A machine on the cable may not answer the question, so try its door.
    for ip in USB.into_iter().filter(|ip| is_usb(*ip, &nets)) {
        if list.contains_key(&ip) {
            continue;
        }
        if port_open(ip, 28900).await {
            list.insert(ip, ("xTool machine".into(), false));
        } else if port_open(ip, 8080).await {
            list.insert(ip, ("Machine with older firmware".into(), true));
        }
    }
    list.into_iter()
        .map(|(ip, (name, old))| json!({"ip": ip.to_string(), "name": name, "old": old, "usb": is_usb(ip, &nets)}))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn questions_and_answers() {
        let q = question(7);
        let packet = seal(&q, ASK_KEY);
        assert_eq!(unseal(&packet, ASK_KEY), Some(q.clone()));
        assert_eq!(unseal(&packet, REPLY_KEY), None);
        assert_eq!(unseal(b"short", ASK_KEY), None);
        assert_eq!(answer(&q, 7), None, "our own question isn't an answer");
        let a = json!({"type": "deviceFind", "method": "response", "data": {"requestId": 7, "deviceName": "xTool_X1_A1"}});
        assert_eq!(answer(&a, 7).as_deref(), Some("xTool X1 A1"));
        assert_eq!(answer(&a, 8), None);
    }

    #[test]
    fn which_addresses_are_allowed() {
        let ip = |s: &str| s.parse::<Ipv4Addr>().unwrap();
        let mask = ip("255.255.255.0");
        let wifi = vec![(ip("192.168.1.20"), mask)];
        let usb = vec![(ip("192.168.1.20"), mask), (ip("201.234.3.2"), mask)];
        assert!(check(ip("192.168.1.50"), &wifi).is_ok());
        assert!(check(ip("201.234.3.1"), &usb).is_ok());
        assert!(check(ip("201.234.3.1"), &wifi).unwrap_err().contains("USB"));
        assert!(check(ip("8.8.8.8"), &usb).is_err());
        assert!(check(ip("127.0.0.1"), &usb).is_err());
        assert!(check(ip("8.8.8.8"), &[(ip("10.0.0.1"), ip("0.0.0.0"))]).is_err());
        assert!(is_usb(ip("201.234.3.1"), &usb));
        assert!(!is_usb(ip("192.168.1.50"), &usb));
    }
}
