//! Horizontal positions in DP-2 physical pixels, independent of UI scale.
const WIDTH: i32 = 2560;
const MM_PER_PIXEL: f64 = 597. / WIDTH as f64;

#[derive(Clone, Copy)]
pub struct Guides {
    pixels: [i32; 2],
    pub selected: usize,
}

impl Default for Guides {
    fn default() -> Self {
        // Default spacing is approximately 184 mm. Use the nearest symmetric whole-pixel pair.
        Self {
            pixels: [885, 1675],
            selected: 0,
        }
    }
}

impl Guides {
    pub fn pixels(self) -> [i32; 2] {
        self.pixels
    }
    pub fn from_pixels(pixels: [i32; 2]) -> Option<Self> {
        if !pixels.iter().all(|p| (80..=WIDTH - 80).contains(p)) || pixels[1] - pixels[0] < 192 {
            return None;
        }
        let guides = Self {
            pixels,
            selected: 0,
        };
        guides.problem().is_none().then_some(guides)
    }
    pub fn position(&self, i: usize) -> f32 {
        self.pixels[i] as f32 / WIDTH as f32
    }
    fn move_to(&mut self, i: usize, x: i32) {
        // Keep both handles reachable even in a smaller simulator viewport.
        self.pixels[i] = if i == 0 {
            x.clamp(80, self.pixels[1] - 192)
        } else {
            x.clamp(self.pixels[0] + 192, WIDTH - 80)
        };
    }
    pub fn drag(&mut self, i: usize, fraction: f32) {
        self.selected = i;
        self.move_to(i, (fraction.clamp(0., 1.) * WIDTH as f32).round() as i32);
    }
    pub fn nudge(&mut self, delta: i32) {
        self.move_to(self.selected, self.pixels[self.selected] + delta);
    }
    pub fn span_mm(&self) -> f64 {
        f64::from(self.pixels[1] - self.pixels[0]) * MM_PER_PIXEL
    }
    pub fn offset_mm(&self) -> f64 {
        f64::from(self.pixels[0] + self.pixels[1] - WIDTH) * MM_PER_PIXEL / 2.
    }
    pub fn problem(&self) -> Option<&'static str> {
        if self.span_mm() > 285. {
            Some("The guides are farther apart than the tracker is wide.")
        } else if self.offset_mm().abs() > (597. - 285.) / 2. {
            Some("Check the guides. The tracker would extend past the screen.")
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moving_both_marks_measures_center_and_keeps_span() {
        let mut guides = Guides::default();
        let span = guides.span_mm();
        assert!((span - 184.15).abs() < 0.2);
        assert_eq!(guides.offset_mm(), 0.);
        for i in 0..2 {
            guides.move_to(i, guides.pixels[i] + 100);
        }
        assert!((guides.offset_mm() - 23.3203125).abs() < 1e-8);
        assert_eq!(guides.span_mm(), span);
        guides.move_to(0, guides.pixels[0] - 200);
        assert_eq!(guides.offset_mm(), 0.);
        assert!(guides.span_mm() > span);
    }

    #[test]
    fn cannot_cross_or_leave_screen_and_rejects_impossible_mounts() {
        let mut guides = Guides::default();
        guides.move_to(0, 9000);
        assert!(guides.pixels[0] < guides.pixels[1]);
        guides.move_to(1, -500);
        assert!(guides.pixels[0] < guides.pixels[1]);
        guides.move_to(0, -900);
        guides.move_to(1, 5000);
        assert!(guides.pixels[0] >= 0 && guides.pixels[1] <= WIDTH);
        assert!(guides.problem().is_some());
        guides.move_to(1, 800);
        assert!(guides.problem().is_some());
        assert!(Guides::default().problem().is_none());
    }
}
