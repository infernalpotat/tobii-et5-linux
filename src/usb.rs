//! Narrow synchronous interface to an ET5. No kernel driver detach or reset.
use crate::display::{Area, Geometry, Placement};
use crate::wire::{self, Command, Sample, word};
use std::{
    ffi::c_void,
    io::{Error, Result, Write},
    ptr::null_mut,
    time::{Duration, Instant},
};

type Handle = *mut c_void;
#[link(name = "usb-1.0")]
unsafe extern "C" {
    fn libusb_init_context(context: *mut Handle, options: *const c_void, n: i32) -> i32;
    fn libusb_exit(context: Handle);
    fn libusb_open_device_with_vid_pid(context: Handle, vendor: u16, product: u16) -> Handle;
    fn libusb_claim_interface(device: Handle, interface: i32) -> i32;
    fn libusb_release_interface(device: Handle, interface: i32) -> i32;
    fn libusb_close(device: Handle);
    fn libusb_control_transfer(
        device: Handle,
        kind: u8,
        request: u8,
        value: u16,
        index: u16,
        buf: *mut u8,
        size: u16,
        timeout: u32,
    ) -> i32;
    fn libusb_bulk_transfer(
        device: Handle,
        endpoint: u8,
        buf: *mut u8,
        size: i32,
        count: *mut i32,
        timeout: u32,
    ) -> i32;
}

fn check(code: i32, action: &str) -> Result<()> {
    if code == 0 {
        return Ok(());
    }
    let hint = match code {
        -3 => "permission denied",
        -4 => "tracker disconnected",
        -6 => "another application may be using the tracker",
        -7 => "timeout",
        _ => "check the connection and existing USB access",
    };
    Err(Error::other(format!(
        "{action} failed (libusb {code}), {hint}"
    )))
}

pub struct Device {
    context: Handle,
    device: Handle,
    claimed: bool,
    active: bool,
    next_seq: u32,
    buffer: Vec<u8>,
}

/// Keep the same USB handle across placements. A disconnect must end the
/// worker, even if another tracker with the same vendor/product is present.
#[derive(Default)]
pub struct AlignedTracker(Option<Device>);

impl AlignedTracker {
    /// The live companion verifies its aligned display before subscribing.
    pub fn aligned_session(
        &mut self,
        placement: Placement,
        active: impl Fn() -> bool,
        capture: impl FnOnce(&mut Device) -> Result<()>,
    ) -> Result<()> {
        if !active() {
            return Ok(());
        }
        let d = match &mut self.0 {
            Some(device) => device,
            slot @ None => slot.insert(Device::open_handle()?),
        };
        if !active() {
            return Ok(());
        }
        let result = d.start_session().and_then(|()| {
            if active() {
                subscribe_aligned(d, placement, active, capture)
            } else {
                Ok(())
            }
        });
        // Do not let a subsequent alignment start after an uncertain session close.
        combine(result, d.finish_session())
    }
}

impl Device {
    pub fn open() -> Result<Self> {
        let mut d = Self::connect()?;
        d.exchange(Command::Gaze)?;
        Ok(d)
    }

    pub fn check_display() -> Result<()> {
        let mut d = Self::connect()?;
        crate::display::read_reset(&mut d)?;
        eprintln!("Tracker display area 4 × 4 mm. Reset dimensions confirmed.");
        Ok(())
    }

    fn connect() -> Result<Self> {
        let mut d = Self::open_handle()?;
        d.start_session()?;
        Ok(d)
    }

    fn open_handle() -> Result<Self> {
        let mut ctx = null_mut();
        // SAFETY: libusb initializes the output on success. No options supplied.
        check(
            unsafe { libusb_init_context(&mut ctx, std::ptr::null(), 0) },
            "USB initialization",
        )?;
        // SAFETY: the context lives until Drop and the resulting handle is exclusively owned.
        let device = unsafe { libusb_open_device_with_vid_pid(ctx, 0x2104, 0x0313) };
        let d = Self {
            context: ctx,
            device,
            claimed: false,
            active: false,
            next_seq: 0,
            buffer: vec![0; 65536],
        };
        if device.is_null() {
            return Err(Error::other(
                "ET5 not accessible. Check that one 2104:0313 is connected and your account has USB read/write access.",
            ));
        }
        Ok(d)
    }

    fn start_session(&mut self) -> Result<()> {
        self.next_seq = 0;
        // SAFETY: initialized ET5 handle, no automatic kernel detach.
        check(
            unsafe { libusb_claim_interface(self.device, 0) },
            "claiming interface 0",
        )?;
        self.claimed = true;
        self.session(0x41)?;
        self.active = true;
        self.exchange(Command::Hello)?;
        Ok(())
    }

    fn session(&self, request: u8) -> Result<()> {
        // SAFETY: the vendor session commands transfer zero data.
        check(
            unsafe {
                libusb_control_transfer(self.device, 0x41, request, 0, 0, null_mut(), 0, 750)
            },
            "USB session",
        )
    }

    fn bulk(device: Handle, ep: u8, data: &mut [u8]) -> Result<usize> {
        let mut n = 0;
        // SAFETY: caller owns the live claimed handle. The full slice remains
        // writable until this synchronous transfer completes. No async callbacks.
        let size = i32::try_from(data.len()).map_err(Error::other)?;
        check(
            unsafe { libusb_bulk_transfer(device, ep, data.as_mut_ptr(), size, &mut n, 750) },
            "USB transfer",
        )?;
        if n < 0 || n > size {
            return Err(Error::other("bad USB transfer length"));
        }
        Ok(n as usize)
    }
}

impl CommandIo for Device {
    fn receive(&mut self, stage: &str) -> Result<&[u8]> {
        let context = |e: Error| Error::new(e.kind(), format!("{stage}: {e}"));
        let n = Self::bulk(self.device, 0x83, &mut self.buffer).map_err(context)?;
        envelope(&self.buffer[..n]).map_err(context)
    }

    fn send(&mut self, cmd: Command) -> Result<(u32, u32)> {
        let seq = self.next_seq;
        self.next_seq += 1;
        let mut out = wire::request(seq, cmd);
        let op = word(&out[20..]);
        if Self::bulk(self.device, 5, &mut out)? != out.len() {
            return Err(Error::other("short USB write"));
        }
        Ok((seq, op))
    }
}

trait CommandIo {
    fn send(&mut self, cmd: Command) -> Result<(u32, u32)>;
    fn receive(&mut self, stage: &str) -> Result<&[u8]>;

    fn exchange(&mut self, cmd: Command) -> Result<Vec<u8>> {
        self.query(cmd, None)
    }

    fn query(&mut self, cmd: Command, mut change: Option<&mut Result<()>>) -> Result<Vec<u8>> {
        let stage = match cmd {
            Command::Hello => "version handshake",
            Command::Gaze => "gaze subscription",
            Command::ReadDisplay => "display query",
            Command::SetDisplay(_) => "display change",
        };
        let (seq, op) = self.send(cmd)?;
        let end = Instant::now() + Duration::from_secs(2);
        let mut reported_notice = false;
        while Instant::now() < end {
            let reply = self.receive(stage)?;
            if display_notice(reply, op) {
                if !reported_notice {
                    let _ = writeln!(
                        std::io::stderr(),
                        "ET5 display notification 0x5aa during {stage} (seq={seq}). Still waiting for the reply."
                    );
                    reported_notice = true;
                }
                continue;
            }
            if query_reply(reply, seq, op, &mut change)? {
                return Ok(reply[24..].to_vec());
            }
        }
        Err(Error::other(format!(
            "No {stage} acknowledgement (seq={seq} op={op:#x})"
        )))
    }
}

impl Device {
    /// One diagnostic read after the probe. No display changes or retries.
    pub fn display_size(&mut self) -> Result<[f64; 2]> {
        Ok(self.read()?.size())
    }

    pub fn sample(&mut self) -> Result<(Sample, wire::Observation)> {
        let end = Instant::now() + Duration::from_secs(1);
        while Instant::now() < end {
            let p = self.receive("gaze stream")?;
            if word(p) == 0x53 && word(&p[12..]) == wire::GAZE {
                if word(&p[16..]) != 0 {
                    return Err(Error::other("device reported a gaze stream error"));
                }
                return wire::decode_observed(&p[24..]);
            }
        }
        Err(Error::other("no ET5 gaze notifications"))
    }
}

fn subscribe_aligned<T: CommandIo>(
    d: &mut T,
    placement: Placement,
    active: impl Fn() -> bool,
    capture: impl FnOnce(&mut T) -> Result<()>,
) -> Result<()> {
    crate::display::temporary_aligned(d, placement, &active, |device| {
        device.exchange(Command::Gaze)?;
        if !active() {
            return Ok(());
        }
        capture(device)
    })
}

impl<T: CommandIo> Geometry for T {
    fn read(&mut self) -> Result<Area> {
        wire::display_area(&self.exchange(Command::ReadDisplay)?)
    }

    fn change(&mut self, area: Area) -> (Result<()>, Result<Area>) {
        // GET can overtake SET and return the previous corners. Wait for
        // the exact SET reply before querying, including during restoration.
        let mut acknowledged = self.exchange(Command::SetDisplay(area)).map(|_| ());
        // After a failed exchange, use one read for recovery only. A late
        // reply must never turn the failed exchange into a successful one.
        let pending = if acknowledged.is_err() {
            Some(&mut acknowledged)
        } else {
            None
        };
        let current = self
            .query(Command::ReadDisplay, pending)
            .and_then(|body| wire::display_area(&body));
        (acknowledged, current)
    }
}

// A display event can arrive before the response to the command. It has
// its own message type and never establishes that a write succeeded.
fn display_notice(reply: &[u8], op: u32) -> bool {
    matches!(op, wire::SET_DISPLAY | wire::READ_DISPLAY)
        && reply.len() >= 24
        && word(reply) == 0x4e
        && word(&reply[12..]) == 0x5aa
        && word(&reply[16..]) == 0
}

fn query_reply(
    reply: &[u8],
    seq: u32,
    op: u32,
    change: &mut Option<&mut Result<()>>,
) -> Result<bool> {
    // receive() has already validated the envelope and full header.
    if word(reply) == 0x53 {
        return Ok(false);
    }
    if op == wire::READ_DISPLAY
        && word(reply) == 0x52
        && word(&reply[12..]) == wire::SET_DISPLAY
        && word(&reply[4..]).checked_add(1) == Some(seq)
        && let Some(sent) = change.take()
    {
        if let Err(e) = acknowledge(reply, seq - 1, wire::SET_DISPLAY) {
            *sent = Err(e);
        }
        return Ok(false);
    }
    acknowledge(reply, seq, op)?;
    Ok(true)
}

fn acknowledge(reply: &[u8], seq: u32, op: u32) -> Result<()> {
    if reply.len() < 24 {
        return Err(Error::other(format!(
            "Short ET5 reply for seq={seq} op={op:#x} ({} bytes)",
            reply.len()
        )));
    }
    if word(reply) != 0x52 || word(&reply[4..]) != seq || word(&reply[12..]) != op {
        return Err(Error::other(format!(
            "Unexpected ET5 reply. Expected type=0x52 seq={seq} op={op:#x}. Received type={:#x} seq={} op={:#x} status={:#x} payload bytes={}",
            word(reply),
            word(&reply[4..]),
            word(&reply[12..]),
            word(&reply[16..]),
            reply.len() - 24
        )));
    }
    let status = word(&reply[16..]);
    if status != 0 {
        return Err(Error::other(format!(
            "ET5 rejected {op:#x} with status {status:#x}"
        )));
    }
    Ok(())
}

fn envelope(data: &[u8]) -> Result<&[u8]> {
    let received = data.len();
    let Some((header, ttp)) = data.split_at_checked(8) else {
        return Err(Error::other(format!(
            "short USB header, received {received} bytes, need 8"
        )));
    };
    let direction = u32::from_le_bytes(header[..4].try_into().unwrap());
    let declared = u32::from_le_bytes(header[4..].try_into().unwrap()) as usize;
    if direction != 1 || ttp.len() < 24 {
        return Err(Error::other(format!(
            "invalid USB header or short TTP header (received={received}, direction={direction}, declared={declared})"
        )));
    }
    // Inbound transfers can count the USB header, unlike our outbound requests.
    // Require an exact TTP payload length independently of the outer convention.
    let payload = word(&ttp[20..]) as usize;
    if (declared != received && declared != ttp.len()) || payload != ttp.len() - 24 {
        return Err(Error::other(format!(
            "USB length mismatch (received={received}, declared={declared}, TTP payload={payload}, available={})",
            ttp.len() - 24
        )));
    }
    Ok(ttp)
}

fn combine(first: Result<()>, cleanup: Result<()>) -> Result<()> {
    match (first, cleanup) {
        (Err(a), Err(b)) => Err(Error::other(format!("{a}. {b}"))),
        (outcome, Ok(())) | (Ok(()), outcome) => outcome,
    }
}

impl Device {
    fn finish_session(&mut self) -> Result<()> {
        let closed = if std::mem::take(&mut self.active) {
            self.session(0x42)
                .map_err(|e| Error::other(format!("Closing ET5 session failed. {e}")))
        } else {
            Ok(())
        };
        let released = if std::mem::take(&mut self.claimed) {
            // SAFETY: only the owner releases its successfully claimed interface.
            check(
                unsafe { libusb_release_interface(self.device, 0) },
                "release",
            )
        } else {
            Ok(())
        };
        combine(closed, released)
    }
}

impl Drop for Device {
    fn drop(&mut self) {
        if let Err(e) = self.finish_session() {
            eprintln!("{e}");
        }
        // SAFETY: every successful acquisition is undone once, in reverse order.
        unsafe {
            if !self.device.is_null() {
                libusb_close(self.device)
            }
            libusb_exit(self.context);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cancelled_placement_never_acquires_a_handle() {
        let mut tracker = AlignedTracker::default();
        tracker
            .aligned_session(
                Placement::default(),
                || false,
                |_| panic!("unexpected capture"),
            )
            .unwrap();
        assert!(tracker.0.is_none());
    }

    #[test]
    fn session_errors_include_cleanup_even_when_capture_fails() {
        let failed = |message: &'static str| Err(Error::other(message));
        assert!(combine(Ok(()), Ok(())).is_ok());
        assert_eq!(
            combine(failed("capture"), Ok(())).unwrap_err().to_string(),
            "capture"
        );
        assert_eq!(
            combine(Ok(()), failed("release")).unwrap_err().to_string(),
            "release"
        );
        assert_eq!(
            combine(failed("restore"), failed("close"))
                .unwrap_err()
                .to_string(),
            "restore. close"
        );
    }
    const RESET: Area = Area([[-2., 4., 0.], [2., 4., 0.], [-2., 0., 0.]]);

    // A GET overtakes any unfinished SET. The tracker changes state only
    // when the SET completes, with a gaze notification arriving first.
    struct Delayed {
        current: Area,
        pending: Option<(u32, Area)>,
        response: Option<Vec<u8>>,
        frame: Vec<u8>,
        commands: Vec<u32>,
        status: Option<u32>,
        subscription: Option<u32>,
        notice_for: Option<u32>,
        notice: Option<Vec<u8>>,
    }

    impl Delayed {
        fn new(status: Option<u32>) -> Self {
            Self {
                current: RESET,
                pending: None,
                response: None,
                frame: vec![],
                commands: vec![],
                status,
                subscription: Some(0),
                notice_for: None,
                notice: None,
            }
        }
    }

    impl CommandIo for Delayed {
        fn send(&mut self, cmd: Command) -> Result<(u32, u32)> {
            let seq = self.commands.len() as u32 + 2;
            let op = match cmd {
                Command::Gaze => {
                    self.response = Some(wire::packet(
                        82,
                        seq,
                        wire::SUBSCRIBE,
                        self.subscription.unwrap_or(0),
                        &[],
                    ));
                    wire::SUBSCRIBE
                }
                Command::SetDisplay(area) => {
                    assert!(self.pending.is_none());
                    self.pending = Some((seq, area));
                    self.response = Some(wire::packet(83, 0, wire::GAZE, 0, &[]));
                    wire::SET_DISPLAY
                }
                Command::ReadDisplay => {
                    let mut body = vec![0, 0];
                    for corner in self.current.0 {
                        wire::point(&mut body, &corner);
                    }
                    self.response = Some(wire::packet(82, seq, wire::READ_DISPLAY, 0, &body));
                    wire::READ_DISPLAY
                }
                _ => panic!("unexpected command"),
            };
            if self.notice_for == Some(op) && !self.commands.is_empty() {
                self.notice = Some(wire::packet(0x4e, 0, 0x5aa, 0, &[]));
            }
            self.commands.push(op);
            Ok((seq, op))
        }

        fn receive(&mut self, stage: &str) -> Result<&[u8]> {
            if stage == "gaze subscription" && self.subscription.is_none() {
                self.notice = self.response.take();
                return Err(Error::other("subscription timeout"));
            }
            self.frame = if let Some(frame) = self.notice.take().or_else(|| self.response.take()) {
                frame
            } else {
                let (seq, area) = self.pending.take().expect("no pending command");
                let status = self.status.ok_or_else(|| Error::other("ack timeout"))?;
                if status == 0 {
                    self.current = area;
                }
                wire::packet(82, seq, wire::SET_DISPLAY, status, &[])
            };
            Ok(&self.frame)
        }
    }

    #[test]
    fn display_notice_is_narrowly_scoped() {
        let event = wire::packet(0x4e, 0, 0x5aa, 0, &[]);
        assert!(!display_notice(&event, wire::HELLO));
        assert!(!display_notice(&event, wire::SUBSCRIBE));
        assert!(!display_notice(&event[..23], wire::READ_DISPLAY));
        for (kind, op, status) in [(0x52, 0x5aa, 0), (0x4e, 0x5aa, 1), (0x4e, 0x5ab, 0)] {
            let other = wire::packet(kind, 0, op, status, &[]);
            assert!(!display_notice(&other, wire::SET_DISPLAY));
            assert!(query_reply(&other, 3, wire::SET_DISPLAY, &mut None).is_err());
        }
    }

    #[test]
    fn failed_subscription_attempts_restore_and_reports_unconfirmed_cleanup() {
        for status in [Some(1), None] {
            let mut d = Delayed::new(Some(0));
            d.subscription = status;
            let err = subscribe_aligned(
                &mut d,
                Placement::new(-8.).unwrap(),
                || true,
                |_| panic!("no capture"),
            )
            .unwrap_err()
            .to_string();
            assert_eq!(d.commands, [0x596, 0x5a0, 0x596, 0x4c4, 0x5a0, 0x596]);
            if status.is_some() {
                assert_eq!(d.current, RESET);
                assert!(err.contains("rejected"));
                assert!(!err.contains("unverified"));
            } else {
                assert!(err.contains("subscription timeout"));
                assert!(err.contains("power-cycle"));
            }
        }
    }

    #[test]
    fn aligned_subscription_follows_verification_and_precedes_restore() {
        let mut d = Delayed::new(Some(0));
        let placement = Placement::new(12.5).unwrap();
        subscribe_aligned(
            &mut d,
            placement,
            || true,
            |d| {
                assert_eq!(d.current.0[0][0], -311.);
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(d.commands, [0x596, 0x5a0, 0x596, 0x4c4, 0x5a0, 0x596]);
        assert_eq!(d.current, RESET);
        let mut refused = Delayed::new(Some(1));
        assert!(
            subscribe_aligned(&mut refused, placement, || true, |_| panic!("no capture")).is_err()
        );
        assert!(!refused.commands.contains(&wire::SUBSCRIBE));
    }

    #[test]
    fn recovery_check_only_queries_the_display() {
        let mut device = Delayed::new(Some(0));
        assert_eq!(crate::display::read_reset(&mut device).unwrap(), RESET);
        assert_eq!(device.commands, [wire::READ_DISPLAY]);
        device.current.0[1][0] += 593.;
        assert!(crate::display::read_reset(&mut device).is_err());
        assert_eq!(device.commands, [wire::READ_DISPLAY, wire::READ_DISPLAY]);
    }

    #[test]
    fn display_notice_during_readback_or_change_does_not_derail_restore() {
        for op in [wire::READ_DISPLAY, wire::SET_DISPLAY] {
            let mut d = Delayed::new(Some(0));
            d.notice_for = Some(op);
            crate::display::temporary(&mut d, |d| {
                assert_eq!(d.current.size(), [597., 336.]);
                Ok(())
            })
            .unwrap();
            assert_eq!(d.current, RESET);
            assert_eq!(d.commands, [0x596, 0x5a0, 0x596, 0x5a0, 0x596]);
        }
    }

    #[test]
    fn display_notice_cannot_replace_the_write_reply() {
        let mut d = Delayed::new(None);
        d.notice_for = Some(wire::SET_DISPLAY);
        let err = crate::display::temporary(&mut d, |_| panic!("no capture")).unwrap_err();
        assert!(err.to_string().contains("ack timeout"), "{err}");
        assert!(err.to_string().contains("power-cycle"));
    }

    #[test]
    fn unexpected_reply_reports_only_header_metadata() {
        let reply = wire::packet(0x52, 4, 0x596, 0, b"private data");
        let error = acknowledge(&reply, 5, 0x5a0).unwrap_err().to_string();
        for part in [
            "seq=5",
            "op=0x5a0",
            "type=0x52",
            "seq=4",
            "op=0x596",
            "status=0x0",
            "bytes=12",
        ] {
            assert!(error.contains(part), "{error}");
        }
        assert!(!error.contains("private"));
    }

    #[test]
    fn both_changes_wait_for_completion_before_readback() {
        let mut device = Delayed::new(Some(0));
        let mut sampled = false;
        crate::display::temporary(&mut device, |device| {
            assert_eq!(device.current.size(), [597., 336.]);
            assert!(device.pending.is_none());
            sampled = true;
            Ok(())
        })
        .unwrap();
        assert!(sampled);
        assert_eq!(device.current, RESET);
        assert!(device.pending.is_none());
        assert_eq!(device.commands, [0x596, 0x5a0, 0x596, 0x5a0, 0x596]);
    }

    #[test]
    fn stale_read_cannot_hide_refusal_or_timeout() {
        for (status, reason) in [(Some(9), "status 0x9"), (None, "power-cycle")] {
            let mut device = Delayed::new(status);
            let err = crate::display::temporary(&mut device, |_| panic!("no capture")).unwrap_err();
            assert!(err.to_string().contains(reason), "{err}");
            assert_eq!(device.commands, [0x596, 0x5a0, 0x596]);
        }
    }
    #[test]
    fn display_query_requires_its_own_reply_with_or_without_a_set_reply() {
        let get = wire::packet(82, 4, wire::READ_DISPLAY, 0, &[]);
        let set = wire::packet(82, 3, wire::SET_DISPLAY, 0, &[]);
        let rejected = wire::packet(82, 3, wire::SET_DISPLAY, 9, &[]);
        let other = wire::packet(82, 2, wire::SET_DISPLAY, 0, &[]);
        let gaze = wire::packet(83, 0, wire::GAZE, 0, &[]);
        for prior in [None, Some(&set), Some(&rejected)] {
            let mut result = Ok(());
            let mut pending = Some(&mut result);
            let mut accept = |p: &[u8]| query_reply(p, 4, wire::READ_DISPLAY, &mut pending);
            assert!(!accept(&gaze).unwrap());
            assert!(accept(&other).is_err());
            if let Some(packet) = prior {
                assert!(!accept(packet).unwrap());
                assert!(accept(packet).is_err());
            }
            assert!(accept(&get).unwrap());
            assert_eq!(result.is_err(), prior == Some(&rejected));
        }
        assert!(query_reply(&set, 4, wire::READ_DISPLAY, &mut None).is_err());
    }
    #[test]
    fn stop_on_refusal_or_unmatched_response() {
        let ack = wire::packet(82, 1, 1220, 0, &[]);
        assert!(acknowledge(&ack, 1, wire::SUBSCRIBE).is_ok());
        assert!(acknowledge(&ack, 0, wire::SUBSCRIBE).is_err());
        assert!(acknowledge(&ack, 1, wire::HELLO).is_err());
        let rejected = wire::packet(82, 1, 1220, 0x20000504, &[]);
        assert!(acknowledge(&rejected, 1, wire::SUBSCRIBE).is_err());
    }
    #[test]
    fn hello_reply_can_count_the_eight_byte_usb_header() {
        // Independently constructed version 1.8 reply, 8 USB + 24 TTP + 11 payload.
        let frame = [
            1, 0, 0, 0, 43, 0, 0, 0, 0, 0, 0, 82, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 3, 232, 0, 0, 0, 0,
            0, 0, 0, 11, 0, 0, 2, 0, 0, 0, 4, 0, 1, 0, 8,
        ];
        let reply = envelope(&frame).unwrap();
        acknowledge(reply, 0, wire::HELLO).unwrap();
        assert_eq!(&reply[24..], &frame[32..]);
        for i in 0..frame.len() {
            assert!(envelope(&frame[..i]).is_err());
        }
    }

    #[test]
    fn total_length_still_requires_matching_payload_and_direction() {
        let mut frame = vec![1, 0, 0, 0, 32, 0, 0, 0];
        frame.extend(wire::packet(0x52, 1, wire::SUBSCRIBE, 0, &[]));
        acknowledge(envelope(&frame).unwrap(), 1, wire::SUBSCRIBE).unwrap();
        for i in [0, 4, 31] {
            frame[i] ^= 1;
            assert!(envelope(&frame).is_err());
            frame[i] ^= 1;
        }
    }

    #[test]
    fn length_excluding_header_still_rejects_truncation_and_inconsistent_headers() {
        let mut buf = vec![1, 0, 0, 0, 25, 0, 0, 0];
        buf.extend(wire::packet(0x53, 1, wire::GAZE, 0, &[42]));
        assert_eq!(envelope(&buf).unwrap()[24], 42);
        for i in 0..buf.len() {
            assert!(envelope(&buf[..i]).is_err())
        }
        for i in [0, 4, 31] {
            buf[i] ^= 1;
            assert!(envelope(&buf).is_err());
            buf[i] ^= 1;
        }
    }
}
