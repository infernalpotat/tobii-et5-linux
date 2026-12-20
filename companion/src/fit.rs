//! Software gaze correction in normalised screen coordinates.
pub type Point = [f64; 2];
pub const TARGETS: [Point; 9] = [
    [0.5, 0.5],
    [0.12, 0.12],
    [0.5, 0.12],
    [0.88, 0.12],
    [0.88, 0.5],
    [0.88, 0.88],
    [0.5, 0.88],
    [0.12, 0.88],
    [0.12, 0.5],
];
pub const CHECKS: [Point; 4] = [[0.30, 0.29], [0.70, 0.29], [0.70, 0.71], [0.30, 0.71]];
fn distance(a: Point, b: Point) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

#[derive(Clone, Copy, Debug)]
pub struct Correction {
    origin: Point,
    rows: [Point; 2],
}
impl Correction {
    pub fn apply(&self, p: Point) -> Point {
        self.rows
            .map(|[a, b]| 0.5 + a * (p[0] - self.origin[0]) + b * (p[1] - self.origin[1]))
    }

    // The target grid has mean (0.5, 0.5). Solve the centred least-squares
    // system for both screen axes, keeping out-of-bounds readings intact.
    pub fn fit(raw: &[Point; 9]) -> Option<Self> {
        let origin = std::array::from_fn(|i| raw.iter().map(|p| p[i]).sum::<f64>() / 9.);
        let (mut xx, mut xy, mut yy) = (0., 0., 0.);
        let mut cross = [[0.; 2]; 2];
        for (p, t) in raw.iter().zip(TARGETS) {
            let (x, y) = (p[0] - origin[0], p[1] - origin[1]);
            xx += x * x;
            xy += x * y;
            yy += y * y;
            for i in 0..2 {
                cross[i][0] += x * (t[i] - 0.5);
                cross[i][1] += y * (t[i] - 0.5);
            }
        }
        let det = xx * yy - xy * xy;
        if !det.is_finite() || det < 0.01 {
            return None;
        }
        let rows = cross.map(|[u, v]| [(yy * u - xy * v) / det, (xx * v - xy * u) / det]);
        let fit = Self { origin, rows };
        fit.checked()?;
        raw.iter()
            .zip(TARGETS)
            .all(|(&p, t)| distance(fit.apply(p), t) <= 0.10)
            .then_some(fit)
    }

    pub fn coefficients(self) -> [f64; 6] {
        let [x, y] = self.origin;
        let [[a, b], [c, d]] = self.rows;
        [x, y, a, b, c, d]
    }

    pub fn from_coefficients([x, y, a, b, c, d]: [f64; 6]) -> Option<Self> {
        Self {
            origin: [x, y],
            rows: [[a, b], [c, d]],
        }
        .checked()
    }

    fn checked(self) -> Option<Self> {
        let [[a, b], [c, d]] = self.rows;
        (self.origin.iter().all(|v| (-0.5..=1.5).contains(v))
            && (0.4..=2.5).contains(&a)
            && (0.4..=2.5).contains(&d)
            && b.abs() <= 0.6
            && c.abs() <= 0.6
            && a * d - b * c >= 0.2)
            .then_some(self)
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Report {
    pub before: f64,
    pub after: f64,
    pub correction: Correction,
}

pub struct Run {
    previous: Option<Correction>,
    pub index: usize,
    points: [Point; 13],
    ready: f64,
    last: f64,
    last_stable: f64,
    first: f64,
    block: Vec<Point>,
    skipped: bool,
    notice: Option<(f64, String)>,
}

const HOLD: usize = 16;
const MAX_GAP: f64 = 0.12;
const MAX_SPREAD: f64 = 0.085;

impl Run {
    pub fn new(now: f64, previous: Option<Correction>) -> Self {
        Self {
            previous,
            index: 0,
            points: [[0.; 2]; 13],
            ready: now + 0.75,
            last: now,
            last_stable: now,
            first: now,
            block: Vec::with_capacity(HOLD),
            skipped: false,
            notice: None,
        }
    }
    pub fn target(&self) -> Point {
        if self.index < 9 {
            TARGETS[self.index]
        } else {
            CHECKS[self.index - 9]
        }
    }
    pub fn progress(&self) -> f32 {
        self.block.len() as f32 / HOLD as f32
    }
    fn clear_hold(&mut self) {
        self.block.clear();
        self.skipped = false;
    }
    fn restart_point(&mut self, now: f64) {
        self.clear_hold();
        self.ready = now + 0.75;
    }
    fn explain(&mut self, now: f64, message: &str) {
        // Keep brief interruptions readable even if the next frame completes the dot.
        let (phase, number) = if self.index < 9 {
            ("Dot", self.index + 1)
        } else {
            ("Check", self.index - 8)
        };
        self.notice = Some((now + 1.25, format!("{phase} {number}  ·  {message}")));
    }
    pub fn feedback(&self, now: f64) -> Option<&str> {
        self.notice
            .as_ref()
            .filter(|(until, _)| now < *until)
            .map(|(_, text)| text.as_str())
    }
    pub fn interrupt(&mut self, now: f64, reason: &str) {
        if !self.block.is_empty() {
            self.explain(now, reason);
        }
        self.restart_point(now);
    }
    pub fn push(&mut self, now: f64, gaze: Option<Point>) -> Option<Result<Report, &'static str>> {
        if self.index == 13 || now < self.ready || now <= self.last {
            return None;
        }
        self.last = now;
        // A rejected reading cannot extend the gap between accepted samples.
        if !self.block.is_empty() && now - self.last_stable > MAX_GAP {
            self.clear_hold();
            self.explain(now, "Long gap between readings. Hold restarted.");
        }
        let valid = gaze.filter(|p| p.iter().all(|x| (-0.5..=1.5).contains(x)));
        let Some(p) =
            valid.filter(|&p| self.block.iter().all(|old| distance(*old, p) <= MAX_SPREAD))
        else {
            if self.block.is_empty() {
                if gaze.is_some() && self.feedback(now).is_none() {
                    self.explain(now, "Waiting for a usable gaze reading.");
                }
                return None;
            }
            let reason = match (self.skipped, valid.is_some()) {
                (false, false) => "Missed a reading. Progress kept.",
                (false, true) => "Skipped a gaze jump. Progress kept.",
                (true, false) => "Missed a reading. Hold restarted.",
                (true, true) => "Gaze jumped. Hold restarted.",
            };
            self.explain(now, reason);
            if self.skipped {
                self.clear_hold()
            } else {
                self.skipped = true
            }
            return None;
        };
        self.last_stable = now;
        if self.block.is_empty() {
            self.first = now
        }
        if self.block.len() == HOLD {
            // Keep the first sample that anchors the 400 ms minimum span.
            self.block.remove(1);
        }
        self.block.push(p);
        if self.block.len() < HOLD || now - self.first < 0.40 {
            return None;
        }
        self.points[self.index] = std::array::from_fn(|i| {
            let mut axis: Vec<_> = self.block.iter().map(|s| s[i]).collect();
            axis.sort_by(f64::total_cmp);
            (axis[HOLD / 2 - 1] + axis[HOLD / 2]) / 2.
        });
        self.index += 1;
        self.restart_point(now);
        if self.index == 9 && self.candidate().is_none() {
            return Some(Err(
                "Inconsistent readings. Check the screen and repeat the nine targets.",
            ));
        }
        (self.index == 13).then(|| self.validate())
    }
    fn candidate(&self) -> Option<Correction> {
        Correction::fit(self.points.first_chunk::<9>().unwrap())
    }
    fn validate(&self) -> Result<Report, &'static str> {
        let correction = self.candidate().ok_or("Could not fit the gaze samples.")?;
        // Mean distance to four unused targets in DP-2 physical pixels.
        let pixels = |p: Point, t: Point| ((p[0] - t[0]) * 2560.).hypot((p[1] - t[1]) * 1440.);
        let (mut before, mut after, mut original) = (0., 0., 0.);
        for (&p, t) in self.points[9..].iter().zip(CHECKS) {
            let err = pixels(correction.apply(p), t);
            if err > 180. {
                return Err("A check point missed by over 180 px. Try again with a steady head.");
            }
            original += pixels(p, t) / 4.;
            before += pixels(self.previous.map_or(p, |fit| fit.apply(p)), t) / 4.;
            after += err / 4.;
        }
        if after >= before || after >= original || after > 100. {
            return Err("No reliable improvement on the four checks. Gaze correction unchanged.");
        }
        Ok(Report {
            before,
            after,
            correction,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn offset([x, y]: Point) -> Point {
        [0.08 + 1.1 * x - 0.06 * y, -0.07 + 0.09 * x + 0.95 * y]
    }

    #[test]
    fn corrects_offset_scale_and_skew_on_unseen_targets() {
        let fit = Correction::fit(&TARGETS.map(offset)).unwrap();
        for expected in CHECKS {
            let p = fit.apply(offset(expected));
            assert!(distance(p, expected) < 1e-10);
        }
        assert!(fit.apply(offset([-0.1, 1.2]))[0] < 0.);
    }

    #[test]
    fn rejects_flat_reversed_or_corrupted_fits() {
        assert!(Correction::fit(&[[0.5; 2]; 9]).is_none());
        assert!(Correction::fit(&TARGETS.map(|[x, y]| [1. - x, y])).is_none());
        let mut data = TARGETS;
        data[4] = [0., 0.];
        assert!(Correction::fit(&data).is_none());
        data[4] = [f64::NAN, 0.];
        assert!(Correction::fit(&data).is_none());
    }

    #[test]
    fn no_progress_on_repeats_loss_or_unsteady_input() {
        let mut run = Run::new(0., None);
        for _ in 0..100 {
            run.push(0.9, Some([0.5; 2]));
        }
        assert_eq!(run.index, 0);
        for i in 0..90 {
            let x = if i % 2 == 0 { 0.1 } else { 0.8 };
            run.push(1. + i as f64 * 0.03, Some([x, 0.5]));
        }
        assert_eq!(run.index, 0);
        run.push(4., None);
        assert_eq!(run.progress(), 0.);
        for i in 0..10 {
            run.push(5. + i as f64 * 0.03, Some([0.5; 2]));
        }
        for i in 0..10 {
            run.push(7. + i as f64 * 0.03, Some([0.5; 2]));
        }
        assert_eq!(run.index, 0);
    }

    #[test]
    fn one_bad_reading_near_completion_keeps_progress_on_the_reported_dots() {
        let mut run = Run::new(0., None);
        let mut t = 0.;
        for i in 0..5 {
            let p = run.target();
            t += 0.8;
            for _ in 0..15 {
                run.push(t, Some(p));
                t += 0.03;
            }
            if i >= 2 {
                let interruption = match i {
                    2 => None,
                    3 => Some([p[0] - 0.2, p[1]]),
                    _ => Some([f64::NAN, p[1]]),
                };
                run.push(t, interruption);
                assert_eq!(run.index, i);
                assert_eq!(run.progress(), 15. / 16.);
                t += 0.03;
            }
            run.push(t, Some(p));
            assert_eq!(run.index, i + 1);
            assert_eq!(run.points[i], p);
        }
    }

    #[test]
    fn two_interruptions_or_a_long_gap_must_break_the_hold() {
        for (bad, elapsed) in [(None, 0.03), (Some([0.9, 0.9]), 0.03), (None, 0.13)] {
            let mut run = Run::new(0., None);
            for i in 0..14 {
                run.push(1. + i as f64 * 0.03, Some([0.5; 2]));
            }
            run.push(1.42, bad);
            if elapsed < 0.12 {
                run.push(1.45, bad);
            }
            run.push(1.45 + elapsed, Some([0.5; 2]));
            run.push(1.48 + elapsed, Some([0.5; 2]));
            assert_eq!(run.index, 0);
            assert!(run.progress() <= 2. / 16.);
        }
    }

    #[test]
    fn an_invalid_frame_does_not_bridge_a_long_gap_between_good_readings() {
        let mut run = Run::new(0., None);
        for i in 0..15 {
            run.push(1. + i as f64 * 0.03, Some([0.5; 2]));
        }
        run.push(1.50, None);
        run.push(1.56, Some([0.5; 2]));
        assert_eq!(run.index, 0);
        assert_eq!(run.progress(), 1. / 16.);
        assert!(run.feedback(1.56).unwrap().contains("Long gap"));
    }

    #[test]
    fn high_frame_rate_still_requires_a_full_hold_after_a_skip() {
        let mut run = Run::new(0., None);
        let p = Some(run.target());
        for i in 0..40 {
            run.push(1. + i as f64 * 0.01, if i == 18 { None } else { p });
        }
        assert_eq!(run.index, 0);
        assert_eq!(run.block.len(), 16);
        run.push(1.41, p);
        assert_eq!(run.index, 1);
    }

    #[test]
    fn a_second_interruption_even_after_recovery_restarts_the_same_dot() {
        let mut run = Run::new(0., None);
        let point = Some(run.target());
        run.push(1., point);
        run.push(1.03, Some([0.6, 0.5]));
        assert!(run.feedback(1.04).unwrap().contains("Skipped a gaze jump"));
        run.push(1.06, point);
        assert_eq!(run.progress(), 2. / 16.);
        run.push(1.09, None);
        assert_eq!(run.progress(), 0.);
        assert!(
            run.feedback(1.1)
                .unwrap()
                .contains("Missed a reading. Hold restarted")
        );
        assert!(run.feedback(2.4).is_none());
    }

    #[test]
    fn each_dot_and_check_can_skip_one_reading_without_counting_it() {
        let mut run = Run::new(0., None);
        for i in 0..13 {
            let p = Some(offset(run.target()));
            let start = 1. + i as f64 * 1.5;
            for n in 0..15 {
                run.push(start + n as f64 * 0.03, p);
            }
            run.push(start + 0.45, None);
            assert_eq!(run.progress(), 15. / 16.);
            assert_eq!(run.index, i);
            let result = run.push(start + 0.48, p);
            assert_eq!(run.index, i + 1);
            if i == 9 {
                assert!(run.feedback(start + 0.5).unwrap().starts_with("Check 1 "));
            }
            if i == 12 {
                assert!(result.unwrap().unwrap().after < 0.001);
            } else {
                assert!(result.is_none());
            }
        }
    }

    #[test]
    fn holds_back_four_points_and_rejects_bad_validation() {
        for bad in [true, false] {
            let mut run = Run::new(0., None);
            let result = (0..1000)
                .find_map(|i| {
                    let p = if bad && run.index >= 9 {
                        [0.5; 2]
                    } else {
                        offset(run.target())
                    };
                    run.push(i as f64 * 0.03, Some(p))
                })
                .expect("completed 13 targets");
            assert_eq!(run.index, 13);
            assert_eq!(result.is_err(), bad);
            if let Ok(report) = result {
                assert!(report.after < 0.001);
                assert!(report.before > 100.);
                assert!(distance(report.correction.apply(offset([0.1, 0.3])), [0.1, 0.3]) < 1e-8);
            }
        }
    }

    #[test]
    fn a_worse_recalibration_does_not_replace_a_good_one() {
        let mut run = Run::new(0., Correction::fit(&TARGETS.map(offset)));
        run.points[..9].copy_from_slice(&TARGETS.map(|p| {
            let [x, y] = offset(p);
            [x + 0.01, y]
        }));
        run.points[9..].copy_from_slice(&CHECKS.map(offset));
        assert!(run.validate().is_err());
        run.previous = None;
        assert!(run.validate().is_ok());
    }
}
