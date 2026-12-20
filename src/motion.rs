//! Estimate only observable axes. Positions are eye midpoints in tracker mm.
#[derive(Debug, Clone, Copy, Default)]
pub struct Pose {
    pub mm: [f64; 3],
    pub yaw: f64,
    pub roll: f64,
}

impl Pose {
    pub fn relative(self, base: Self) -> Self {
        Self {
            mm: std::array::from_fn(|i| self.mm[i] - base.mm[i]),
            yaw: self.yaw - base.yaw,
            roll: self.roll - base.roll,
        }
    }

    fn mix(self, target: Self, weight: f64) -> Self {
        let diff = target.relative(self);
        Self {
            mm: std::array::from_fn(|i| self.mm[i] + weight * diff.mm[i]),
            yaw: self.yaw + weight * diff.yaw,
            roll: self.roll + weight * diff.roll,
        }
    }
}

pub fn measure([mut a, mut b]: [[f64; 3]; 2]) -> Option<Pose> {
    if a[0] > b[0] {
        std::mem::swap(&mut a, &mut b)
    }
    let [x, y, z] = std::array::from_fn(|i| b[i] - a[i]);
    // Reject collapsed pairs, implausible separation and edge-on ambiguity.
    if !(30.0..=100.0).contains(&x.hypot(y).hypot(z))
        || x < 12.
        || ![a, b]
            .iter()
            .all(|v| (150.0..=1600.0).contains(&v[2]) && v[0].abs() < 1000. && v[1].abs() < 1000.)
    {
        return None;
    }
    Some(Pose {
        mm: std::array::from_fn(|i| (a[i] + b[i]) / 2.),
        yaw: (-z).atan2(x.hypot(y)).to_degrees(),
        roll: y.atan2(x).to_degrees(),
    })
}

#[derive(Default)]
pub struct Tracker {
    baseline: Pose,
    count: u32,
    filtered: Option<Pose>,
}

pub const WARMUP: u32 = 24;
impl Tracker {
    pub fn update(&mut self, eyes: Option<[[f64; 3]; 2]>) -> Option<Pose> {
        let Some(pose) = eyes.and_then(measure) else {
            self.filtered = None;
            if self.count < WARMUP {
                self.count = 0;
            }
            return None;
        };
        if self.count < WARMUP {
            self.count += 1;
            self.baseline = self.baseline.mix(pose, 1. / f64::from(self.count));
            return None;
        }
        let delta = pose.relative(self.baseline);
        self.filtered = Some(self.filtered.map_or(delta, |last| last.mix(delta, 0.35)));
        self.filtered
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn head_motion_uses_both_eyes_and_distinguishes_rotation() {
        let neutral = measure([[-30., 10., 600.], [30., 10., 600.]]).unwrap();
        let yaw = measure([[-14., 0., 642.], [34., 0., 606.]])
            .unwrap()
            .relative(neutral);
        assert_eq!(yaw.mm, [10., -10., 24.]);
        assert!((yaw.yaw - 36.8699).abs() < 0.001);
        assert_eq!(yaw.roll, 0.);
        let tilt = measure([[24., 18., 600.], [-24., -18., 600.]])
            .unwrap()
            .relative(neutral);
        assert!((tilt.roll - 36.8699).abs() < 0.001);
        assert!(measure([[0., 0., 600.]; 2]).is_none());
    }
}
