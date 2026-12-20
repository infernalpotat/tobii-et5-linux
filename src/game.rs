//! Experimental local-only TTP subset. No requests are relayed to USB.
use crate::wire::{GAZE, HELLO, SUBSCRIBE, Sample, field, number, packet, point, tag, word};
use std::io::{Error, ErrorKind, Read, Result, Write};
use std::net::{TcpListener, TcpStream};

const PRESENCE: u32 = 0x504;
const MODEL: &str = "IS5_Large_Eyetracker_5";
const MAX_BODY: usize = 16384;

fn string(out: &mut Vec<u8>, s: &str) {
    let mut text = (s.len() as u32).to_be_bytes().to_vec();
    text.extend(s.as_bytes());
    field(out, 20, &text);
}
fn properties(out: &mut Vec<u8>, items: &[&str]) {
    for (i, item) in items.iter().enumerate() {
        tag(out, 0x22710);
        number(out, i as u32);
        string(out, item);
    }
}

fn metadata(op: u32) -> Option<Vec<u8>> {
    let mut b = vec![0, 0];
    match op {
        HELLO => number(&mut b, 0x10008),
        0x640 => {
            for _ in 0..3 {
                number(&mut b, 0)
            }
        }
        0x58c => {
            for value in ["IS5FF-000000000001", MODEL, "IS5", "prototype"] {
                string(&mut b, value)
            }
        }
        0x6a4 => string(&mut b, MODEL),
        0x532 => properties(
            &mut b,
            &["Peripheral", "true", "HELLO_NIR", "IS5LEYETRACKER5"],
        ),
        0x5d2 => properties(&mut b, &["false", "false", "false", "false", "", "ok"]),
        0x546 => {
            tag(&mut b, 0xe0100);
            number(&mut b, 10000);
            let enabled = [0, 1, 2, 5, 6, 7, 8, 9, 11, 12];
            let flags: Vec<_> = (0..13)
                .map(|i| {
                    if enabled.contains(&i) {
                        "true"
                    } else {
                        "false"
                    }
                })
                .collect();
            properties(&mut b, &flags);
        }
        0x4b0 => {
            let streams = [(GAZE, "gaze"), (PRESENCE, "user_presence")];
            tag(&mut b, ((streams.len() as u32 + 1) << 16) | 0x100);
            number(&mut b, 5001);
            for (id, name) in streams {
                tag(&mut b, 0x41389);
                number(&mut b, id);
                string(&mut b, name);
                string(&mut b, "");
                number(&mut b, 0);
            }
        }
        crate::wire::READ_DISPLAY => {
            // Virtual metadata only. No USB access from client requests.
            for corner in crate::display::DP2.0 {
                point(&mut b, &corner)
            }
            tag(&mut b, 0x10100);
            number(&mut b, 12345);
        }
        0x5b4 => number(&mut b, 1),
        0x672 | 0xc62 => b.clear(),
        _ => return None,
    }
    Some(b)
}

fn column(b: &mut Vec<u8>, id: u32) {
    tag(b, 0x20bb9);
    number(b, id)
}
pub fn row(sample: Sample, micros: i64, frame: u32, presence: bool) -> Vec<u8> {
    let mut b = vec![0, 0];
    tag(&mut b, if presence { 0x20bb8 } else { 0xe0bb8 });
    column(&mut b, 1);
    field(&mut b, 6, &micros.to_be_bytes());
    if presence {
        column(&mut b, 2);
        field(
            &mut b,
            1,
            &u32::from(sample.eyes.is_some() || sample.gaze.is_some()).to_be_bytes(),
        );
        return b;
    }
    let eyes = sample.eyes.unwrap_or_default();
    for (id, eye) in [(2, eyes[0]), (8, eyes[1])] {
        column(&mut b, id);
        point(&mut b, &eye);
    }
    for id in [0x15, 0x16] {
        column(&mut b, id);
        number(&mut b, sample.eyes.is_some() as u32);
    }
    let gaze = sample
        .gaze
        .filter(|p| p.iter().all(|v| (0.0..=1.0).contains(v)));
    for id in [7, 13, 27, 31] {
        column(&mut b, id);
        number(
            &mut b,
            if id < 14 {
                if gaze.is_some() { 0 } else { 4 }
            } else {
                gaze.is_some() as u32
            },
        );
    }
    for id in [5, 11, 28, 32] {
        column(&mut b, id);
        point(&mut b, &gaze.unwrap_or_default());
    }
    column(&mut b, 0x14);
    number(&mut b, frame);
    b
}

#[derive(Default)]
struct Subscriptions {
    gaze: bool,
    presence: bool,
}

impl Subscriptions {
    fn respond(&mut self, msg: &[u8]) -> Vec<u8> {
        let seq = word(&msg[4..]);
        let op = word(&msg[12..]);
        let body = &msg[24..];
        let result = match op {
            SUBSCRIBE | 0x4ce if body.starts_with(&[0, 0, 2, 0, 0, 0, 4]) && body.len() >= 11 => {
                let on = op == SUBSCRIBE;
                match word(&body[7..]) {
                    GAZE => {
                        self.gaze = on;
                        Some(vec![])
                    }
                    PRESENCE => {
                        self.presence = on;
                        Some(vec![])
                    }
                    _ => None,
                }
            }
            _ => metadata(op),
        };
        match result {
            Some(body) => packet(0x52, seq, op, 0, &body),
            None => packet(0x52, seq, op, 0x20000504, &[]),
        }
    }
}

struct Peer {
    socket: TcpStream,
    requests: Vec<u8>,
    subscriptions: Subscriptions,
}

impl Peer {
    fn tick(&mut self, seq: u32, time: i64, sample: Sample) -> Result<()> {
        let mut buf = [0; 4096];
        match self.socket.read(&mut buf) {
            Ok(0) => return Err(Error::other("client closed")),
            Ok(n) => self.requests.extend(&buf[..n]),
            Err(e) if e.kind() == ErrorKind::WouldBlock => (),
            Err(e) => return Err(e),
        }
        while self.requests.len() >= 24 {
            let size = word(&self.requests[20..]) as usize;
            if size > MAX_BODY || word(&self.requests) != 0x51 {
                return Err(Error::other("invalid TTP request"));
            }
            if self.requests.len() < 24 + size {
                break;
            }
            let response = self.subscriptions.respond(&self.requests[..24 + size]);
            self.requests.drain(..24 + size);
            self.socket.write_all(&response)?;
        }
        for (op, enabled) in [
            (GAZE, self.subscriptions.gaze),
            (PRESENCE, self.subscriptions.presence),
        ] {
            if enabled {
                self.socket.write_all(&packet(
                    0x53,
                    seq,
                    op,
                    0,
                    &row(
                        if op == GAZE {
                            Sample {
                                eyes: None,
                                ..sample
                            }
                        } else {
                            sample
                        },
                        time,
                        seq,
                        op == PRESENCE,
                    ),
                ))?;
            }
        }
        Ok(())
    }
}

pub struct Server {
    listener: TcpListener,
    peers: Vec<Peer>,
}
impl Server {
    pub fn bind(port: u16) -> Result<Self> {
        let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, port))?;
        listener.set_nonblocking(true)?;
        Ok(Self {
            listener,
            peers: vec![],
        })
    }
    pub fn publish(&mut self, seq: u32, micros: i64, sample: Sample) -> Result<()> {
        match self.listener.accept() {
            Ok((socket, _)) if self.peers.len() < 8 => {
                socket.set_nonblocking(true)?;
                socket.set_nodelay(true)?;
                self.peers.push(Peer {
                    socket,
                    requests: vec![],
                    subscriptions: Subscriptions::default(),
                })
            }
            Ok(_) => (),
            Err(e) if e.kind() == ErrorKind::WouldBlock => (),
            Err(e) => return Err(e),
        }
        self.peers
            .retain_mut(|peer| match peer.tick(seq, micros, sample) {
                Ok(()) => true,
                Err(e) => {
                    eprintln!("TTP connection ended. {e}");
                    false
                }
            });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wire::{Command, decode, request};
    #[test]
    fn game_display_matches_the_verified_dp2_corners() {
        let mut s = Subscriptions::default();
        let reply = s.respond(&packet(0x51, 7, 0x596, 0, &[]));
        assert_eq!(word(&reply[16..]), 0);
        let area = crate::wire::display_area(&reply[24..]).unwrap();
        assert_eq!(area.size(), [597., 336.]);
        assert_eq!(
            area.0,
            [[-298.5, 346., 0.], [298.5, 346., 0.], [-298.5, 10., 0.]]
        );
        assert!(!s.gaze && !s.presence);
    }

    #[test]
    fn no_client_control_of_tracker_or_unsupported_streams() {
        let mut s = Subscriptions::default();
        for op in [0x5a0, 0x456, 0x3f2, 0x4c4] {
            let msg = packet(81, 3, op, 0, &[0, 0, 2, 0, 0, 0, 4, 0, 0, 5, 14]);
            let reply = s.respond(&msg);
            assert_ne!(word(&reply[16..]), 0);
            assert!(!s.gaze && !s.presence);
        }
    }
    #[test]
    fn presence_uses_tracking_state_and_has_its_own_subscription() {
        let mut s = Subscriptions::default();
        let mut msg = request(1, Command::Gaze);
        msg[42] = 4;
        assert_eq!(word(&s.respond(&msg[8..])[16..]), 0);
        assert!(s.presence && !s.gaze);
        for (sample, expected) in [
            (Sample::default(), 0),
            (
                Sample {
                    eyes: None,
                    gaze: Some([0.5, 0.5]),
                },
                1,
            ),
        ] {
            let body = row(sample, 100, 7, true);
            assert_eq!(word(&body[body.len() - 4..]), expected);
        }
    }
    #[test]
    fn lost_and_offscreen_samples_never_become_center_gaze() {
        for gaze in [None, Some([-0.2, 0.4])] {
            let s = Sample { gaze, eyes: None };
            let d = decode(&row(s, 0, 0, false)).unwrap();
            assert!(d.gaze.is_none() && d.eyes.is_none());
        }
    }
    #[test]
    fn local_client_can_subscribe_receive_and_stop() {
        let mut server = Server::bind(0).unwrap();
        let mut client = TcpStream::connect(server.listener.local_addr().unwrap()).unwrap();
        client
            .set_read_timeout(Some(std::time::Duration::from_secs(1)))
            .unwrap();
        let s = Sample {
            eyes: Some([[-30., 0., 600.], [30., 0., 600.]]),
            gaze: Some([0.25, 0.5]),
        };
        let req = request(5, Command::Gaze);
        client.write_all(&req[8..20]).unwrap();
        server.publish(1, 0, s).unwrap();
        client.write_all(&req[20..]).unwrap();
        server.publish(2, 30000, s).unwrap();
        let mut header = [0; 24];
        client.read_exact(&mut header).unwrap();
        assert_eq!(header, packet(0x52, 5, 0x4c4, 0, &[])[..]);
        client.read_exact(&mut header).unwrap();
        assert_eq!((word(&header), word(&header[12..])), (83, 1280));
        let mut data = vec![0; word(&header[20..]) as usize];
        client.read_exact(&mut data).unwrap();
        let actual = decode(&data).unwrap();
        assert_eq!(actual.gaze, s.gaze);
        assert_eq!(actual.eyes, None);
        assert_eq!(word(&data[data.len() - 4..]), 2);
        let stop = packet(0x51, 6, 0x4ce, 0, &req[32..]);
        client.write_all(&stop).unwrap();
        server.publish(3, 60000, s).unwrap();
        assert!(!server.peers[0].subscriptions.gaze);
    }
}
