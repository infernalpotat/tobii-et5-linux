//! Independent gaze check. Store only the two error sums for each reference.
use crate::fit::{Correction, Point};

pub const MARKS: [Point; 9] = [
    [0.50, 0.50],
    [0.08, 0.13],
    [0.50, 0.10],
    [0.92, 0.13],
    [0.94, 0.50],
    [0.92, 0.87],
    [0.50, 0.90],
    [0.08, 0.87],
    [0.06, 0.50],
];
const SETTLE: f64 = 0.65;
const NORMAL: f64 = 1.45;
const MAX_WAIT: f64 = 4.;
pub const MIN_READINGS: usize = 8;

#[derive(Default, Clone, Copy)]
struct Score {
    count: usize,
    sum: [f64; 2],
}

pub struct Accuracy {
    pub correction: Option<Correction>,
    pub corrected: bool,
    scores: [Score; 9],
    pub index: Option<usize>,
    since: Option<f64>,
    last: f64,
}

impl Accuracy {
    pub fn new(correction: Option<Correction>) -> Self {
        Self {
            correction,
            corrected: correction.is_some(),
            scores: [Score::default(); 9],
            index: None,
            since: None,
            last: 0.,
        }
    }
    pub fn start(&mut self, now: f64) {
        self.scores.fill(Score::default());
        self.index = Some(0);
        self.since = Some(now);
        self.last = now;
    }
    pub fn target(&self) -> Option<Point> {
        self.index.and_then(|i| MARKS.get(i).copied())
    }
    pub fn finished(&self) -> bool {
        self.index == Some(MARKS.len())
    }
    pub fn readings(&self) -> usize {
        self.index
            .and_then(|i| self.scores.get(i))
            .map_or(0, |s| s.count)
    }
    pub fn waiting(&self, now: f64) -> bool {
        self.since.is_some_and(|t| now - t >= NORMAL) && self.readings() < MIN_READINGS
    }
    pub fn advance(&mut self, now: f64, ready: bool) {
        let Some(i) = self.index.filter(|&i| i < MARKS.len()) else {
            return;
        };
        if !ready {
            self.scores[i] = Score::default();
            self.since = None;
        } else {
            let elapsed = now - *self.since.get_or_insert(now);
            if elapsed >= MAX_WAIT || (elapsed >= NORMAL && self.readings() >= MIN_READINGS) {
                self.index = Some(i + 1);
                self.since = Some(now);
            }
        }
    }
    pub fn sample(&mut self, at: f64, raw: Option<Point>) {
        let Some(i) = self.index.filter(|&i| i < MARKS.len()) else {
            return;
        };
        let Some(raw) = raw.filter(|xy| xy.iter().all(|v| v.is_finite())) else {
            return;
        };
        let Some(since) = self.since else { return };
        if at <= self.last || !(SETTLE..MAX_WAIT).contains(&(at - since)) {
            return;
        }
        self.last = at;
        let score = &mut self.scores[i];
        let [tx, ty] = MARKS[i];
        for (total, [x, y]) in score
            .sum
            .iter_mut()
            .zip([raw, self.correction.map_or(raw, |c| c.apply(raw))])
        {
            *total += ((x - tx) * 2560.).hypot((y - ty) * 1440.);
        }
        score.count += 1;
    }
    pub fn error(&self, i: usize) -> Option<f64> {
        let s = self.scores[i];
        (s.count >= MIN_READINGS).then(|| s.sum[self.corrected as usize] / s.count as f64)
    }
    pub fn mean(&self) -> Option<f64> {
        // Require all locations so losing a difficult edge cannot improve the score.
        (0..MARKS.len())
            .map(|i| self.error(i))
            .sum::<Option<f64>>()
            .map(|sum| sum / MARKS.len() as f64)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fit::TARGETS;

    #[test]
    fn scores_same_samples_in_both_modes_and_includes_offscreen_errors() {
        let shift = |[x, y]: Point| [x + 0.1, y - 0.1];
        let fit = Correction::fit(&TARGETS.map(shift)).unwrap();
        let mut test = Accuracy::new(Some(fit));
        test.start(0.);
        for (i, mark) in MARKS.into_iter().enumerate() {
            let t = i as f64 * 2.;
            for n in 0..20 {
                test.sample(t + 0.7 + 0.03 * n as f64, Some(shift(mark)));
            }
            test.advance(t + 2., true);
        }
        assert!(test.finished());
        assert!(test.mean().unwrap() < 0.001);
        test.corrected = false;
        assert!((test.mean().unwrap() - 256_f64.hypot(144.)).abs() < 0.001);
        assert!(test.error(3).is_some());
        test.start(30.);
        assert!(test.error(3).is_none());
    }

    #[test]
    fn ignores_settling_repeats_invalid_and_lost_focus() {
        let mut test = Accuracy::new(None);
        test.start(0.);
        for i in 0..15 {
            test.sample(i as f64 / 40., Some([0.; 2]));
            test.sample(0.8, Some([0.; 2]));
            test.sample(0.9 + i as f64 * 0.02, None);
        }
        test.advance(2., true);
        assert!(test.error(0).is_none());
        assert_eq!(test.readings(), 1);
        assert_eq!(test.target(), Some(MARKS[0]));
        test.advance(4., true);
        for i in 0..16 {
            test.sample(4.7 + i as f64 * 0.03, Some([0.; 2]));
        }
        test.advance(6., false);
        assert_eq!(test.target(), Some(MARKS[1]));
        test.advance(10., true);
        assert_eq!(test.target(), Some(MARKS[1]));
        assert!(test.error(1).is_none());
        for i in 0..8 {
            test.sample(10.7 + i as f64 * 0.03, Some(MARKS[1]));
        }
        test.advance(11.5, true);
        assert_eq!(test.error(1), Some(0.));
    }

    #[test]
    fn late_gaze_rescues_a_target_without_slowing_good_targets() {
        let mut test = Accuracy::new(None);
        test.start(0.);
        for i in 0..7 {
            test.sample(1.26 + i as f64 * 0.03, Some(MARKS[0]));
        }
        test.advance(1.45, true);
        assert!(test.waiting(1.45));
        test.sample(2.75, Some(MARKS[0]));
        test.advance(2.76, true);
        assert_eq!(test.error(0), Some(0.));
        assert_eq!(test.target(), Some(MARKS[1]));
        for i in 0..8 {
            test.sample(3.5 + i as f64 * 0.03, Some(MARKS[1]));
        }
        test.advance(4.20, true);
        assert_eq!(test.index, Some(1));
        test.advance(4.22, true);
        assert_eq!(test.index, Some(2));
    }

    #[test]
    fn missing_gaze_is_bounded_and_never_scores() {
        let mut test = Accuracy::new(None);
        test.start(0.);
        for i in 0..9 {
            let end = 4. * (i + 1) as f64;
            test.advance(end - 0.01, true);
            assert_eq!(test.index, Some(i));
            test.sample(end, Some(MARKS[0]));
            assert_eq!(test.readings(), 0);
            test.advance(end, true);
        }
        test.advance(40., true);
        test.sample(41., Some(MARKS[0]));
        assert!(test.finished());
        assert!(test.mean().is_none());
        assert_eq!(test.readings(), 0);
    }
}
