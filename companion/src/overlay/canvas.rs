//! Only the old and new sprite rectangles change. The rest stays transparent.
use crate::fit::Point;
use std::{fs::File, io, os::unix::fs::FileExt};

const R: i32 = 38;
const SIDE: usize = (2 * R + 1) as usize;
pub type Pixel = [i32; 2];

pub struct Canvas {
    pub file: File,
    pub size: Pixel,
    sprite: Vec<u8>,
}

impl Canvas {
    pub fn new(size: Pixel, live: bool) -> io::Result<Self> {
        let file = File::from(rustix::fs::memfd_create(
            "gaze-bubble",
            rustix::fs::MemfdFlags::CLOEXEC,
        )?);
        let [w, h] = size;
        file.set_len((w * h * 4) as u64)?;
        let mut sprite = Vec::with_capacity(SIDE * SIDE * 4);
        let rgb = if live {
            [98., 235., 203.]
        } else {
            [255., 200., 116.]
        };
        for y in -R..=R {
            for x in -R..=R {
                let d = (x as f32).hypot(y as f32);
                let (color, alpha) = if d <= 2.5 {
                    ([255.; 3], 1.)
                } else if d <= 4. {
                    ([13., 17., 24.], 0.9)
                } else {
                    let ring = (1.7 - (d - 27.).abs()).clamp(0., 1.);
                    (rgb, ring.max(((38. - d) / 11.).clamp(0., 1.) * 0.13))
                };
                let [r, g, b] = color.map(|c| (c * alpha) as u8);
                sprite.extend_from_slice(
                    &u32::from_be_bytes([(alpha * 255.) as u8, r, g, b]).to_ne_bytes(),
                );
            }
        }
        Ok(Self { file, size, sprite })
    }

    pub fn project(&self, point: Point) -> Pixel {
        std::array::from_fn(|i| {
            ((point[i] * f64::from(self.size[i])).floor() as i32).min(self.size[i] - 1)
        })
    }

    pub fn paint(&self, [x, y]: Pixel, erase: bool) -> io::Result<()> {
        let [w, h] = self.size;
        let left = (x - R).max(0);
        let bytes = ((x + R + 1).min(w) - left) as usize * 4;
        let blank = [0u8; SIDE * 4];
        for row in (y - R).max(0)..(y + R + 1).min(h) {
            let pos = ((row - y + R) as usize * SIDE + (left - x + R) as usize) * 4;
            let data = if erase {
                &blank[..bytes]
            } else {
                &self.sprite[pos..pos + bytes]
            };
            self.file
                .write_all_at(data, ((row * w + left) * 4) as u64)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fractional_scaling_clips_corners_and_erases_all_pixels() {
        let canvas = Canvas::new([2133, 1200], true).unwrap();
        assert_eq!(canvas.project([0.5, 0.5]), [1066, 600]);
        assert_eq!(canvas.project([1., 1.]), [2132, 1199]);
        for point in [[0, 0], [2132, 0], [0, 1199], [2132, 1199], [1066, 600]] {
            canvas.paint(point, false).unwrap();
            let mut center = [0; 4];
            canvas
                .file
                .read_exact_at(&mut center, ((point[1] * 2133 + point[0]) * 4) as u64)
                .unwrap();
            assert_eq!(center, [255; 4]);
            canvas.paint(point, true).unwrap();
        }
        let mut image = vec![0; 2133 * 1200 * 4];
        canvas.file.read_exact_at(&mut image, 0).unwrap();
        assert!(image.iter().all(|&b| b == 0));
    }
}
