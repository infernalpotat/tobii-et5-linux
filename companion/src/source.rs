//! The worker owns USB exclusively. UI reads only the most recent frame.
use et5_lab::{display, usb, wire::Sample};
use std::{
    io,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Default)]
pub struct Frame {
    pub at: f64,
    pub sample: Sample,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Request {
    placement: display::Placement,
    revision: u64,
}

#[derive(Default)]
struct StreamState {
    requested: Option<Request>,
    latest: Option<Frame>,
}

#[derive(Default)]
pub struct Feed {
    state: Mutex<StreamState>,
    pub done: AtomicBool,
    pub stop: AtomicBool,
}

impl Feed {
    #[cfg(test)]
    pub fn inject(&self, frame: Frame) {
        self.state.lock().unwrap().latest = Some(frame);
    }

    pub fn read(&self, now: f64) -> Option<Frame> {
        let frame = self.state.lock().ok()?.latest;
        frame.filter(|f| now - f.at < 0.18)
    }

    pub fn placement(&self) -> Option<display::Placement> {
        self.state.lock().ok()?.requested.map(|r| r.placement)
    }

    pub fn request(&self, placement: display::Placement) -> io::Result<()> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| io::Error::other("Preview stopped"))?;
        if !self.active() {
            return Err(io::Error::other("Tracker session ended"));
        }
        // Invalidate a read in flight even if the new offset rounds to the old one.
        let revision = state.requested.map_or(1, |r| r.revision + 1);
        state.requested = Some(Request {
            placement,
            revision,
        });
        state.latest = None;
        Ok(())
    }

    pub fn active(&self) -> bool {
        !self.stop.load(Ordering::Acquire)
            && !self.done.load(Ordering::Acquire)
            && display::check_cancelled().is_ok()
    }

    fn current(&self, request: Request) -> bool {
        self.active()
            && self
                .state
                .lock()
                .is_ok_and(|s| s.requested == Some(request))
    }

    fn sessions(&self, mut run: impl FnMut(Request) -> io::Result<()>) -> io::Result<()> {
        while self.active() {
            let requested = self
                .state
                .lock()
                .map_err(|_| io::Error::other("Preview stopped"))?
                .requested;
            if let Some(request) = requested {
                // The previous call must finish restoration and release before restarting.
                run(request)?;
                if self.current(request) {
                    return Err(io::Error::other("Tracker session ended unexpectedly"));
                }
                continue;
            }
            std::thread::sleep(Duration::from_millis(15));
        }
        Ok(())
    }

    pub fn stream(&self, start: Instant) -> io::Result<()> {
        let mut tracker = usb::AlignedTracker::default();
        self.sessions(|request| {
            tracker.aligned_session(
                request.placement,
                || self.current(request),
                |device| self.capture(start, request, || Ok(device.sample()?.0)),
            )
        })
    }

    fn capture(
        &self,
        start: Instant,
        request: Request,
        mut read: impl FnMut() -> io::Result<Sample>,
    ) -> io::Result<()> {
        while self.current(request) {
            let sample = read()?;
            let mut state = self
                .state
                .lock()
                .map_err(|_| io::Error::other("Preview stopped"))?;
            if !self.active() || state.requested != Some(request) {
                break;
            }
            state.latest = Some(Frame {
                at: start.elapsed().as_secs_f64(),
                sample,
            });
        }
        Ok(())
    }
}

pub struct StopOnExit(pub Arc<Feed>);
impl Drop for StopOnExit {
    fn drop(&mut self) {
        self.0.stop.store(true, Ordering::Release);
    }
}

pub fn simulated(at: f64, target: Option<[f64; 2]>) -> Frame {
    let t = (at + 1.).max(0.);
    let yaw = 0.25 * (0.83 * t).sin();
    let roll = 0.13 * (1.3 * t).sin();
    let eye = |r: f64| {
        [
            28. * (0.8 * t).sin() + r * yaw.cos() * roll.cos(),
            15. * (1.2 * t).sin() + r * yaw.cos() * roll.sin(),
            620. + 20. * (0.66 * t).sin() - r * yaw.sin(),
        ]
    };
    let [x, y] = target.unwrap_or([
        0.5 + 0.34 * (0.91 * at).sin(),
        0.5 + 0.32 * (1.32 * at).cos(),
    ]);
    let gaze = [
        0.054 + 0.99 * x + 0.032 * y + 0.003 * (13. * at).sin(),
        -0.06 + 0.02 * x + 1.025 * y + 0.003 * (14. * at).cos(),
    ];
    Frame {
        at,
        sample: Sample {
            gaze: Some(gaze),
            eyes: Some([eye(-32.), eye(32.)]),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stop_before_or_after_confirmation_prevents_device_start() {
        let f = Arc::new(Feed::default());
        let stop = StopOnExit(f.clone());
        assert!(f.active());
        drop(stop);
        assert!(!f.active());
        assert!(f.request(display::Placement::default()).is_err());
        f.sessions(|_| panic!("opened after cancellation")).unwrap();
        let confirmed = Feed::default();
        let placement = display::Placement::new(-18.).unwrap();
        confirmed.request(placement).unwrap();
        assert_eq!(confirmed.placement(), Some(placement));
        confirmed.stop.store(true, Ordering::Release);
        confirmed
            .sessions(|_| panic!("opened after cancellation"))
            .unwrap();
    }
    fn setup(feed: &Feed) -> Request {
        feed.request(Default::default()).unwrap();
        feed.state.lock().unwrap().requested.unwrap()
    }

    #[test]
    fn worker_waits_without_a_placement_and_rejects_unexpected_session_end() {
        let feed = Feed::default();
        std::thread::scope(|scope| {
            let worker = scope.spawn(|| feed.stream(Instant::now()));
            std::thread::sleep(Duration::from_millis(35));
            assert!(!worker.is_finished());
            feed.stop.store(true, Ordering::Release);
            worker.join().unwrap().unwrap();
        });
        let feed = Feed::default();
        setup(&feed);
        let error = feed.sessions(|_| Ok(())).unwrap_err();
        assert!(error.to_string().contains("unexpectedly"));
    }

    #[test]
    fn poisoned_state_prevents_publication_and_restart() {
        let feed = Feed::default();
        let request = setup(&feed);
        let result = feed.capture(Instant::now(), request, || {
            let _ = std::panic::catch_unwind(|| {
                let _guard = feed.state.lock().unwrap();
                panic!("interrupted state change");
            });
            Ok(Sample::default())
        });
        assert!(result.is_err());
        assert!(feed.read(0.).is_none());
        assert!(feed.request(Default::default()).is_err());
        assert!(feed.sessions(|_| panic!("unexpected restart")).is_err());
    }

    #[test]
    fn realignment_never_publishes_inflight_samples_or_reopens_on_cleanup_failure() {
        for fail in [false, true] {
            let feed = Feed::default();
            let first = setup(&feed);
            let next = display::Placement::new(10.).unwrap();
            let mut events = vec![];
            let result = feed.sessions(|request| {
                if request == first {
                    events.push("old");
                    feed.inject(simulated(1., None));
                    feed.capture(Instant::now(), request, || {
                        feed.request(next)?;
                        assert!(feed.read(1.).is_none());
                        Ok(simulated(2., None).sample)
                    })?;
                    assert!(feed.state.lock().unwrap().latest.is_none());
                    events.push("restore");
                    if fail {
                        return Err(io::Error::other("unverified restore"));
                    }
                } else {
                    assert_eq!(request.placement, next);
                    events.push("new");
                    feed.stop.store(true, Ordering::Release);
                }
                Ok(())
            });
            assert_eq!(result.is_err(), fail);
            if fail {
                assert_eq!(events, ["old", "restore"]);
            } else {
                assert_eq!(events, ["old", "restore", "new"]);
            }
        }
    }

    #[test]
    fn same_offset_still_invalidates_old_capture_and_stop_wins_during_cleanup() {
        let feed = Feed::default();
        let first = setup(&feed);
        feed.sessions(|request| {
            assert_eq!(request, first);
            let second = setup(&feed);
            assert!(!feed.current(first));
            assert!(feed.current(second));
            feed.stop.store(true, Ordering::Release);
            Ok(())
        })
        .unwrap();
    }
    #[test]
    fn long_session_publishes_only_the_latest_frame_until_stopped() {
        let feed = Feed::default();
        let start = Instant::now() - Duration::from_secs(7200);
        let mut reads = 0;
        let request = setup(&feed);
        feed.capture(start, request, || {
            reads += 1;
            if reads == 240_001 {
                feed.stop.store(true, Ordering::Release);
            }
            assert!(reads <= 240_001);
            Ok(Sample {
                gaze: Some([reads as f64 / 240_000., 0.5]),
                ..Default::default()
            })
        })
        .unwrap();
        assert_eq!(reads, 240_001);
        let latest = feed.state.lock().unwrap().latest.unwrap();
        assert!(latest.at >= 7200.);
        assert_eq!(latest.sample.gaze, Some([1., 0.5]));
        feed.capture(start, request, || panic!("read after exit"))
            .unwrap();
    }

    #[test]
    fn disconnect_still_ends_a_long_session_without_retry() {
        let feed = Feed::default();
        let mut calls = 0;
        let result = feed.capture(
            Instant::now() - Duration::from_secs(3600),
            setup(&feed),
            || {
                calls += 1;
                assert_eq!(calls, 1);
                Err(io::ErrorKind::BrokenPipe.into())
            },
        );
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::BrokenPipe);
        assert!(feed.read(3600.).is_none());
    }

    #[test]
    fn stale_data_expires() {
        let f = Feed::default();
        f.inject(simulated(1., None));
        assert!(f.read(1.01).is_some());
        assert!(f.read(1.19).is_none());
    }
}
