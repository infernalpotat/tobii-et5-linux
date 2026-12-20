//! One reversible geometry experiment. No automatic setup on ordinary startup.
use std::io::{Error, Result, Write};
use std::sync::atomic::{AtomicBool, Ordering};

/// Top left, top right and bottom left in tracker coordinates (millimetres).
#[derive(Debug, Copy, Clone, PartialEq)]
pub struct Area(pub [[f64; 3]; 3]);

pub const DP2: Area = Area([[-298.5, 346., 0.], [298.5, 346., 0.], [-298.5, 10., 0.]]);

/// Tracker center relative to DP-2, positive to the right. Sixteenths of
/// a millimetre round-trip exactly through both supported fixed-point formats.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Placement(i16);

impl Placement {
    pub fn new(offset_mm: f64) -> Option<Self> {
        // Keep the entire 285 mm housing beneath the 597 mm screen.
        (offset_mm.abs() <= (597. - 285.) / 2.).then(|| Self((offset_mm * 16.).round() as i16))
    }

    fn area(self) -> Area {
        let mut area = DP2;
        for corner in &mut area.0 {
            corner[0] -= f64::from(self.0) / 16.;
        }
        area
    }
}

impl Area {
    pub fn size(self) -> [f64; 2] {
        let [a, b, c] = self.0;
        let distance = |end: [f64; 3]| (end[0] - a[0]).hypot(end[1] - a[1]).hypot(end[2] - a[2]);
        [distance(b), distance(c)]
    }

    fn is_reset(self) -> bool {
        let [a, b, c] = self.0;
        let dot: f64 = (0..3).map(|i| (b[i] - a[i]) * (c[i] - a[i])).sum();
        // Keep the snapshot within the exact Q42 round-trip range. Require
        // orthogonal edges, not merely a rounded "4.0" diagnostic.
        self.0.into_iter().flatten().all(|v| v.abs() < 1024.)
            && self.size().iter().all(|v| (v - 4.).abs() < 1e-8)
            && dot.abs() < 1e-7
    }
}

pub trait Geometry {
    fn read(&mut self) -> Result<Area>;
    fn change(&mut self, area: Area) -> (Result<()>, Result<Area>);
}

static CANCELLED: AtomicBool = AtomicBool::new(false);
extern "C" fn stop(_: i32) {
    CANCELLED.store(true, Ordering::Relaxed);
}

pub fn handle_interrupts() -> Result<()> {
    unsafe extern "C" {
        fn signal(sig: i32, handler: extern "C" fn(i32)) -> usize;
    }
    // SAFETY: Linux x86-64 glibc uses a pointer-sized return value and
    // SIG_ERR is all ones. Handler only sets a lock-free cancellation flag.
    for sig in [1, 2, 15] {
        if unsafe { signal(sig, stop) } == usize::MAX {
            return Err(Error::last_os_error());
        }
    }
    Ok(())
}

pub fn check_cancelled() -> Result<()> {
    if CANCELLED.load(Ordering::Relaxed) {
        return Err(Error::other("display test cancelled"));
    }
    Ok(())
}

fn restore(d: &mut impl Geometry, original: Area) -> Result<()> {
    // An acknowledgement alone is not evidence of restoration.
    let (response, current) = d.change(original);
    if response.is_ok() && current.as_ref().is_ok_and(|v| *v == original) {
        let _ = writeln!(
            std::io::stderr(),
            "Original tracker display verified (4 × 4 mm)."
        );
        return Ok(());
    }
    let failure = match (response, current) {
        (Err(write), Err(read)) => {
            format!("restore command failed ({write}), readback failed ({read})")
        }
        (Err(write), Ok(area)) => format!(
            "restore command failed ({write}), {}",
            if area == original {
                "corners match but acknowledgement missing or rejected"
            } else {
                "corners differ"
            }
        ),
        (Ok(()), Err(read)) => format!("restore readback failed ({read})"),
        (Ok(()), Ok(_)) => "restore corner mismatch".to_string(),
    };
    Err(Error::other(format!(
        "Original display unverified ({failure}). Stop and power-cycle the ET5."
    )))
}

pub fn read_reset(d: &mut impl Geometry) -> Result<Area> {
    let original = d.read()?;
    if !original.is_reset() {
        let [w, h] = original.size();
        return Err(Error::other(format!(
            "Expected a rectangular 4 × 4 mm reset area. Found {w:.3} × {h:.3} mm. No display change."
        )));
    }
    Ok(original)
}

pub fn temporary<D: Geometry>(d: &mut D, capture: impl FnOnce(&mut D) -> Result<()>) -> Result<()> {
    temporary_while(d, || true, capture)
}

/// Recheck liveness after the blocking display read, before changing state.
/// Once a change is issued, cancellation must never bypass restoration.
pub fn temporary_while<D: Geometry>(
    d: &mut D,
    active: impl Fn() -> bool,
    capture: impl FnOnce(&mut D) -> Result<()>,
) -> Result<()> {
    temporary_aligned(d, Placement::default(), active, capture)
}

pub(crate) fn temporary_aligned<D: Geometry>(
    d: &mut D,
    placement: Placement,
    active: impl Fn() -> bool,
    capture: impl FnOnce(&mut D) -> Result<()>,
) -> Result<()> {
    let target = placement.area();
    let original = read_reset(d)?;
    check_cancelled()?;
    if !active() {
        return Ok(());
    }
    let (write, readback) = d.change(target);
    // The previous geometry may still be visible while a write is pending.
    // Without a successful acknowledgement only a known DP-2 change can
    // be safely undone. Never claim a stale read proves cleanup.
    if let Err(ref e) = write
        && !readback.as_ref().is_ok_and(|v| *v == target)
    {
        return Err(Error::other(format!(
            "Display change not confirmed ({e}). Final state uncertain. Stop and power-cycle the ET5."
        )));
    }
    if readback.as_ref().is_ok_and(|v| *v == original) {
        let _ = writeln!(
            std::io::stderr(),
            "Original tracker display verified unchanged (4 × 4 mm)."
        );
        return Err(Error::other(
            "ET5 acknowledged the change but still reported 4 × 4 mm. Stopped before sampling.",
        ));
    }
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        write?;
        if readback? != target {
            return Err(Error::other("DP-2 corner verification failed"));
        }
        check_cancelled()?;
        if !active() {
            return Ok(());
        }
        eprintln!("Verified temporary DP-2 area 597 × 336 mm. Face forward now.");
        capture(d)
    }));
    let restored = restore(d, original);
    let result = match outcome {
        Ok(r) => r,
        Err(panic) => {
            if let Err(e) = restored {
                let _ = writeln!(std::io::stderr(), "{e}");
            }
            std::panic::resume_unwind(panic)
        }
    };
    match (result, restored) {
        (Err(a), Err(b)) => Err(Error::other(format!("{a}. {b}"))),
        (r, Ok(())) | (Ok(()), r) => r,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const OLD: Area = Area([[-2., 6., 1.], [2., 6., 1.], [-2., 2., 1.]]);
    struct Fake {
        current: Area,
        writes: Vec<Area>,
        fail: Option<&'static str>,
    }
    impl Fake {
        fn new() -> Self {
            Self {
                current: OLD,
                writes: vec![],
                fail: None,
            }
        }
    }
    impl Geometry for Fake {
        fn read(&mut self) -> Result<Area> {
            if (matches!(self.fail, Some("readback" | "uncertain")) && self.writes.len() == 1)
                || (matches!(self.fail, Some("verify restore" | "both restore errors"))
                    && self.writes.len() == 2)
            {
                return Err(Error::other("query timed out"));
            }
            Ok(self.current)
        }
        fn change(&mut self, value: Area) -> (Result<()>, Result<Area>) {
            let result = self.write(value);
            (result, self.read())
        }
    }
    impl Fake {
        fn write(&mut self, value: Area) -> Result<()> {
            self.writes.push(value);
            match (self.writes.len(), self.fail) {
                (1, Some("ignored")) => return Ok(()),
                (1, Some("refused")) => return Err(Error::other("refused")),
                (1, Some("uncertain")) => return Err(Error::other("transfer interrupted")),
                (1, Some("wrong corners")) => {
                    self.current = value;
                    self.current.0[1][0] += 1.;
                    return Ok(());
                }
                (2, Some("restore" | "both restore errors")) => {
                    return Err(Error::other("cannot restore"));
                }
                (2, Some("stuck")) => return Ok(()),
                _ => (),
            }
            self.current = value;
            if (self.writes.len() == 1 && self.fail == Some("lost ack"))
                || (self.writes.len() == 2 && self.fail == Some("lost restore ack"))
            {
                return Err(Error::other("lost ack"));
            }
            Ok(())
        }
    }

    #[test]
    fn cancellation_after_read_prevents_write_and_after_change_restores() {
        for allowed in [0, 1] {
            let checks = std::cell::Cell::new(0);
            let mut d = Fake::new();
            temporary_while(
                &mut d,
                || {
                    checks.set(checks.get() + 1);
                    checks.get() <= allowed
                },
                |_| panic!("cancelled before capture"),
            )
            .unwrap();
            assert_eq!(d.current, OLD);
            assert_eq!(d.writes.len(), 2 * allowed);
        }
    }

    #[test]
    fn refuses_non_reset_and_degenerate_geometry_without_writing() {
        for current in [
            DP2,
            Area([[0.; 3]; 3]),
            Area([[0.; 3], [4., 0., 0.], [4., 0., 0.]]),
            Area([[0.; 3], [4.01, 0., 0.], [0., 4., 0.]]),
        ] {
            let mut device = Fake {
                current,
                ..Fake::new()
            };
            assert!(temporary(&mut device, |_| panic!("should not sample")).is_err());
            assert!(device.writes.is_empty());
        }
    }

    #[test]
    fn tracker_right_shifts_all_display_corners_left_and_restores() {
        let mut device = Fake::new();
        for offset in [23.3203125, -23.3203125, 0., 156., -156.] {
            let position = Placement::new(offset).unwrap();
            temporary_aligned(
                &mut device,
                position,
                || true,
                |d| {
                    let shift = (offset * 16.).round() / 16.;
                    assert_eq!(
                        d.current.0,
                        [
                            [-298.5 - shift, 346., 0.],
                            [298.5 - shift, 346., 0.],
                            [-298.5 - shift, 10., 0.],
                        ]
                    );
                    assert_eq!(d.current.size(), [597., 336.]);
                    Ok(())
                },
            )
            .unwrap();
            assert_eq!(device.current, OLD);
        }
        for bad in [156.01, -200., f64::NAN, f64::INFINITY] {
            assert!(Placement::new(bad).is_none());
        }
    }

    #[test]
    fn shifted_corners_require_exact_readback_and_restore_on_failure() {
        let mut device = Fake {
            fail: Some("wrong corners"),
            ..Fake::new()
        };
        let position = Placement::new(12.).unwrap();
        assert!(
            temporary_aligned(&mut device, position, || true, |_| panic!("no capture")).is_err()
        );
        assert_eq!(device.writes, [position.area(), OLD]);
        assert_eq!(device.current, OLD);
    }

    #[test]
    fn samples_only_on_verified_monitor_and_restores_original_corners() {
        let mut device = Fake::new();
        temporary(&mut device, |d| {
            assert_eq!(
                d.current.0,
                [[-298.5, 346., 0.], [298.5, 346., 0.], [-298.5, 10., 0.]]
            );
            Ok(())
        })
        .unwrap();
        assert_eq!(device.current, OLD);
        assert_eq!(device.writes, [DP2, OLD]);
        let err = temporary(&mut device, |_| Err(Error::other("no gaze"))).unwrap_err();
        assert!(err.to_string().contains("no gaze"));
        assert_eq!(device.current, OLD);
    }

    #[test]
    fn no_sampling_on_unverified_write() {
        for failure in [
            "refused",
            "ignored",
            "lost ack",
            "readback",
            "wrong corners",
        ] {
            let mut d = Fake {
                fail: Some(failure),
                ..Fake::new()
            };
            assert!(temporary(&mut d, |_| panic!("should not sample")).is_err());
            assert_eq!(d.current, OLD);
            assert_eq!(
                d.writes.len(),
                if matches!(failure, "refused" | "ignored") {
                    1
                } else {
                    2
                }
            );
        }
    }

    #[test]
    fn failed_recovery_is_reported_even_when_sampling_fails() {
        for failure in ["restore", "stuck", "verify restore", "lost restore ack"] {
            let mut d = Fake {
                fail: Some(failure),
                ..Fake::new()
            };
            let err = temporary(&mut d, |_| Err(Error::other("sample failure"))).unwrap_err();
            assert!(err.to_string().contains("sample failure"));
            assert!(err.to_string().contains("power-cycle"));
            assert_eq!(d.writes, [DP2, OLD]);
        }
    }

    #[test]
    fn recovery_keeps_command_and_read_errors() {
        let mut device = Fake {
            fail: Some("both restore errors"),
            ..Fake::new()
        };
        let message = temporary(&mut device, |_| Ok(())).unwrap_err().to_string();
        assert!(message.contains("cannot restore"));
        assert!(message.contains("query timed out"));
        assert!(message.contains("power-cycle"));
    }

    #[test]
    fn uncertain_transfer_without_readback_warns_and_stops() {
        let mut d = Fake {
            fail: Some("uncertain"),
            ..Fake::new()
        };
        let err = temporary(&mut d, |_| panic!("should not sample")).unwrap_err();
        assert!(err.to_string().contains("power-cycle"));
        assert_eq!(d.writes, [DP2]);
    }

    #[test]
    fn restores_before_resuming_a_capture_panic() {
        let mut d = Fake::new();
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            temporary(&mut d, |_| panic!("capture failed"))
        }));
        assert!(outcome.is_err());
        assert_eq!(d.writes, [DP2, OLD]);
        assert_eq!(d.current, OLD);
    }
}
