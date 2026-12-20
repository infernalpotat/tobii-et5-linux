mod game;
mod probe;
use et5_lab::{display, motion, usb, wire};
use motion::{Pose, Tracker};
use std::io::{self, Error, IsTerminal, Write};
use std::time::{Duration, Instant};
use wire::Sample;

fn synthetic(frame: u32) -> Sample {
    let t = f64::from(frame.saturating_sub(30)) / 33.;
    let turn = 0.3 * t.sin();
    let tilt = 0.15 * (2. * t).sin();
    let eye = |r: f64| {
        [
            20. * t.sin() + r * turn.cos() * tilt.cos(),
            10. * t.sin() + r * turn.cos() * tilt.sin(),
            600. + 12. * t.sin() - r * turn.sin(),
        ]
    };
    Sample {
        eyes: Some([eye(-32.), eye(32.)]),
        gaze: Some([0.5 + 0.35 * t.sin(), 0.5 + 0.3 * (1.7 * t).sin()]),
    }
}

/// A private binary pipe to the Wine adapter. No eye images or gaze in this stream.
fn pose_record(pose: Option<Pose>) -> [u8; 28] {
    let mut record = [0; 28];
    record[..4].copy_from_slice(b"ET5P");
    if let Some(p) = pose {
        record[4] = 1;
        for (slot, value) in record[8..].as_chunks_mut::<4>().0.iter_mut().zip(
            p.mm.into_iter()
                .chain([p.yaw.to_radians(), p.roll.to_radians()]),
        ) {
            slot.copy_from_slice(&(value as f32).to_le_bytes());
        }
    }
    record
}

fn main() -> io::Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let mode = args.first().map(String::as_str).unwrap_or("help");
    if args.len() > 1 {
        return Err(Error::other("Expected one mode. Run et5-lab help."));
    }
    let (live, bridge, seconds) = match mode {
        "check-display" => return usb::Device::check_display(),
        "demo" => (false, false, 4),
        "probe" | "probe-dp2" => (true, false, 10),
        "simulate-sc" => (false, true, 30),
        "live-sc" => (true, true, 600),
        "help" | "--help" | "-h" => {
            println!(
                "et5-lab demo | check-display | probe | probe-dp2 | simulate-sc | live-sc\nDemo uses generated data. Check-display checks reset dimensions without gaze streaming or display writes.\nProbe checks the ET5 locally for 10 seconds.\nOnly probe-dp2 temporarily writes DP-2 geometry on a 4 × 4 mm tracker. See README.md before use.\nSC modes publish on localhost and require the Wine adapter on stdout. See README.md."
            );
            return Ok(());
        }
        _ => return Err(Error::other("Unknown mode. Run et5-lab help.")),
    };
    if bridge && io::stdout().is_terminal() {
        return Err(Error::other(
            "Connect stdout to the Wine adapter. See README.md.",
        ));
    }
    if bridge && live {
        eprintln!(
            "Live local sharing enabled. Other local programs may subscribe to gaze on TCP 4455 and movement in Wine."
        );
    }
    let server = if bridge {
        Some(game::Server::bind(4455)?)
    } else {
        None
    };
    eprintln!(
        "{} · {} seconds · face forward at first, then look around, turn and tilt.",
        if live { "ET5" } else { "SIMULATED" },
        seconds
    );
    if mode == "probe-dp2" {
        display::handle_interrupts()?;
        let mut device = usb::Device::open()?;
        return display::temporary(&mut device, |d| capture(Some(d), None, seconds, false));
    }
    let mut device = if live {
        Some(usb::Device::open()?)
    } else {
        None
    };
    capture(device.as_mut(), server, seconds, mode == "probe")
}

fn capture(
    mut device: Option<&mut usb::Device>,
    mut server: Option<game::Server>,
    seconds: u64,
    report_display: bool,
) -> io::Result<()> {
    let bridge = server.is_some();
    let mut tracker = Tracker::default();
    let mut summary = probe::Summary::default();
    let start = Instant::now();
    let (mut frames, mut gaze, mut poses) = (0, 0, 0);
    let mut last = Instant::now();
    let mut turn_span = [f64::INFINITY, f64::NEG_INFINITY];
    let mut gaze_span = [1.0f64, 0.0];
    while start.elapsed() < Duration::from_secs(seconds) {
        display::check_cancelled()?;
        let sample = if let Some(d) = device.as_mut() {
            let (sample, info) = d.sample()?;
            if !bridge {
                summary.observe(sample, info);
            }
            sample
        } else {
            std::thread::sleep(Duration::from_millis(30));
            wire::decode(&game::row(
                synthetic(frames),
                start.elapsed().as_micros() as i64,
                frames,
                false,
            ))?
        };
        frames += 1;
        let pose = tracker.update(sample.eyes);
        if let Some([x, y]) = sample.gaze
            && (0.0..=1.0).contains(&x)
            && (0.0..=1.0).contains(&y)
        {
            gaze += 1;
            gaze_span = [gaze_span[0].min(x), gaze_span[1].max(x)];
        }
        if let Some(p) = pose {
            poses += 1;
            turn_span = [turn_span[0].min(p.yaw), turn_span[1].max(p.yaw)];
        }
        if let Some(s) = server.as_mut() {
            s.publish(frames, start.elapsed().as_micros() as i64, sample)?;
            io::stdout().write_all(&pose_record(pose))?;
            io::stdout().flush()?;
        } else if last.elapsed() >= Duration::from_secs(1) {
            eprintln!("Frames {frames} · on-screen gaze {gaze} · head estimates {poses}");
            last = Instant::now();
        }
    }
    eprintln!("{frames} frames · {gaze} on-screen gaze · {poses} head estimates");
    if !bridge && let Some(d) = device.as_mut() {
        summary.print();
        if report_display {
            match d.display_size() {
                Ok([w, h]) => eprintln!("Tracker display area {w:.1} × {h:.1} mm"),
                Err(e) => eprintln!("Tracker display area unavailable. {e}"),
            }
        }
    }
    if gaze == 0 || poses == 0 {
        return Err(Error::other(
            "Incomplete tracking. See the gaze and head counts above.",
        ));
    }
    eprintln!(
        "Observed horizontal gaze span {:.0}% · yaw span {:.1}° · pitch unavailable",
        (gaze_span[1] - gaze_span[0]) * 100.,
        turn_span[1] - turn_span[0]
    );
    if gaze < 10
        || poses < 10
        || gaze_span[1] - gaze_span[0] < 0.05
        || turn_span[1] - turn_span[0] < 2.
    {
        return Err(Error::other(
            "Inconclusive movement. Look across the screen and turn your head after facing forward for one second.",
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn loss_clears_output_without_changing_neutral() {
        let mut t = Tracker::default();
        for i in 0..24 {
            assert!(t.update(synthetic(i).eyes).is_none());
        }
        let record = pose_record(t.update(synthetic(60).eyes));
        assert_eq!(&record[..8], b"ET5P\x01\0\0\0");
        assert!(f32::from_le_bytes(record[20..24].try_into().unwrap()) > 0.1);
        assert_eq!(&pose_record(t.update(None))[4..], &[0; 24]);
        assert_eq!(t.update(synthetic(0).eyes).unwrap().yaw, 0.);
    }
}
