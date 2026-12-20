//! Counters only. Alternate status fields never override the tracking gates.
use crate::wire::{Observation, Sample};

#[derive(Default, Clone, Copy)]
struct Counts {
    present: u32,
    ones: u32,
    zeroes: u32,
    fours: u32,
}

#[derive(Default)]
pub struct Summary {
    flags: [Counts; 9],
    gaze_fields: u32,
    combined: u32,
    per_eye: [u32; 2],
    unfiltered: u32,
    pairs: u32,
    plausible: u32,
    accepted: u32,
    consecutive: u32,
    longest: u32,
}

const IDS: [usize; 9] = [7, 13, 0x15, 0x16, 0x1b, 0x1d, 0x1e, 0x1f, 0x21];

impl Summary {
    pub fn observe(&mut self, sample: Sample, info: Observation) {
        for (counts, id) in self.flags.iter_mut().zip(IDS) {
            if let Some(v) = info.flags[id] {
                counts.present += 1;
                counts.ones += u32::from(v == 1);
                counts.zeroes += u32::from(v == 0);
                counts.fours += u32::from(v == 4);
            }
        }
        self.gaze_fields += u32::from(info.gaze_present);
        self.combined += u32::from(sample.gaze.is_some());
        for (i, in_range) in info.per_eye_on_screen.into_iter().enumerate() {
            self.per_eye[i] += u32::from(in_range);
        }
        self.unfiltered += u32::from(info.unfiltered_on_screen);
        self.pairs += u32::from(info.pair_present);
        self.plausible += u32::from(info.plausible);
        if info.plausible && sample.eyes.is_some() {
            self.accepted += 1;
            self.consecutive += 1;
            self.longest = self.longest.max(self.consecutive);
        } else {
            self.consecutive = 0;
        }
    }

    pub fn print(&self) {
        eprintln!(
            "Gaze fields {} · passed 1b {} · in-range before validity L/R {}/{} · unfiltered {}",
            self.gaze_fields, self.combined, self.per_eye[0], self.per_eye[1], self.unfiltered
        );
        eprintln!(
            "Eye pairs {} · plausible {} · accepted {} · longest valid run {} (need {} to center)",
            self.pairs,
            self.plausible,
            self.accepted,
            self.longest,
            crate::motion::WARMUP
        );
        for (id, c) in IDS.into_iter().zip(self.flags) {
            if id == 7 || id == 13 {
                eprintln!(
                    "Status {id:02x} · present {} · zero {} · four {}",
                    c.present, c.zeroes, c.fours
                );
            } else {
                eprintln!(
                    "Flag {id:02x} · present {} · one {} · zero {}",
                    c.present, c.ones, c.zeroes
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{game, wire};
    #[test]
    fn rejects_invalid_flags_even_with_plausible_measurements() {
        let s = Sample {
            gaze: Some([0.25, 0.75]),
            eyes: Some([[-32., 0., 600.], [32., 0., 600.]]),
        };
        let good = game::row(s, 1000, 7, false);
        let mut bad = good.clone();
        for id in [0x15, 0x16, 0x1b] {
            let pattern = [2, 0, 0, 0, 4, 0, 0, 0, id, 2, 0, 0, 0, 4, 0, 0, 0, 1];
            let index = bad
                .windows(pattern.len())
                .position(|w| w == pattern)
                .unwrap();
            bad[index + pattern.len() - 1] = 0;
        }
        let mut report = Summary::default();
        for _ in 0..332 {
            let (sample, obs) = wire::decode_observed(&bad).unwrap();
            assert!(sample.gaze.is_none() && sample.eyes.is_none());
            report.observe(sample, obs);
        }
        assert_eq!(
            (report.plausible, report.accepted, report.combined),
            (332, 0, 0)
        );
        assert_eq!(report.flags[4].zeroes, 332);
        for row in [&good, &good, &bad, &good] {
            let (sample, obs) = wire::decode_observed(row).unwrap();
            report.observe(sample, obs);
        }
        assert_eq!(
            (report.accepted, report.longest, report.consecutive),
            (3, 2, 1)
        );
    }
}
