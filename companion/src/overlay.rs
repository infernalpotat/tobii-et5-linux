//! A second Wayland connection keeps drawing when the dashboard is covered.
mod canvas;
mod layer;

use crate::{
    fit::{Correction, Point},
    source::{self, Feed},
};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

type Result<T> = std::result::Result<T, &'static str>;

pub struct Overlay {
    stop: Arc<AtomicBool>,
    worker: Option<JoinHandle<Result<()>>>,
}

impl Overlay {
    pub fn start(feed: Option<Arc<Feed>>, clock: Instant, fit: Option<Correction>) -> Result<Self> {
        Self::spawn("DP-2", feed, clock, fit)
    }

    fn spawn(
        output: &'static str,
        feed: Option<Arc<Feed>>,
        clock: Instant,
        fit: Option<Correction>,
    ) -> Result<Self> {
        let stop = Arc::new(AtomicBool::new(false));
        let cancel = stop.clone();
        let worker = thread::Builder::new()
            .name("gaze-overlay".into())
            .spawn(move || {
                let mut window = layer::Window::open(output, feed.is_some())?;
                let mut bubble = Bubble::default();
                while !cancel.load(Ordering::Acquire) {
                    let now = clock.elapsed().as_secs_f64();
                    let raw = if let Some(feed) = &feed {
                        if feed.stop.load(Ordering::Acquire) || feed.done.load(Ordering::Acquire) {
                            break;
                        }
                        feed.read(now).and_then(|frame| frame.sample.gaze)
                    } else {
                        source::simulated(now, None).sample.gaze
                    };
                    let gaze = raw.map(|p| fit.map_or(p, |c| c.apply(p)));
                    window.update(bubble.step(now, gaze))?;
                    thread::park_timeout(Duration::from_millis(16));
                }
                Ok(())
            })
            .map_err(|_| "Could not start the overlay worker.")?;
        Ok(Self {
            stop,
            worker: Some(worker),
        })
    }

    pub fn finished(&self) -> bool {
        self.worker.as_ref().is_none_or(JoinHandle::is_finished)
    }

    pub fn stop(&mut self) -> Result<()> {
        self.stop.store(true, Ordering::Release);
        if let Some(worker) = self.worker.take() {
            worker.thread().unpark();
            worker
                .join()
                .map_err(|_| "Overlay worker stopped unexpectedly.")??;
        }
        Ok(())
    }
}

impl Drop for Overlay {
    fn drop(&mut self) {
        if let Err(reason) = self.stop() {
            eprintln!("{reason}");
        }
    }
}

#[derive(Default)]
struct Bubble(Option<(f64, Point)>);

impl Bubble {
    fn step(&mut self, now: f64, gaze: Option<Point>) -> Option<Point> {
        let Some(mut point) = gaze.filter(|p| p.iter().all(|v| (0.0..=1.).contains(v))) else {
            self.0 = None;
            return None;
        };
        if let Some((last, previous)) = self.0 {
            let alpha = 1. - (-(now - last) / 0.035).exp();
            point = std::array::from_fn(|i| previous[i] + alpha * (point[i] - previous[i]));
        }
        self.0 = Some((now, point));
        Some(point)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn desktop_motion_smooths_but_never_clamps_or_bridges_loss() {
        let mut bubble = Bubble::default();
        assert_eq!(bubble.step(0., Some([0.; 2])), Some([0.; 2]));
        let next = bubble.step(0.016, Some([1.; 2])).unwrap();
        assert!(next[0] > 0. && next[0] < 1.);
        assert_eq!(bubble.step(0.032, Some([1.001, 0.])), None);
        assert_eq!(bubble.step(0.05, Some([1.; 2])), Some([1.; 2]));
        assert_eq!(bubble.step(0.06, None), None);
        assert_eq!(bubble.step(0.07, Some([f64::NAN, 0.])), None);
    }
}
