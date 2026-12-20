mod accuracy;
mod alignment;
mod fit;
mod overlay;
mod profile;
mod source;
mod view;

use eframe::egui;
use source::{Feed, StopOnExit};
use std::{
    io,
    sync::{Arc, atomic::Ordering},
    time::Instant,
};

fn window(feed: Option<Arc<Feed>>, start: Instant) -> io::Result<()> {
    let live = feed.is_some();
    let mut studio = view::Studio::new(feed, start);
    if live {
        match profile::Profiles::local() {
            Ok(store) => studio.load_profiles(store),
            Err(e) => eprintln!(
                "DP-2 profile unavailable ({e}). Check et5-companion/profile-v1 in your config directory. Manual setup remains available."
            ),
        }
    }
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_app_id("local.et5.TrackingStudio")
            .with_title("Tobii Tracking Studio")
            .with_fullscreen(studio.starts_in_alignment())
            .with_inner_size([1120., 740.])
            .with_min_inner_size([830., 610.]),
        ..Default::default()
    };
    eframe::run_native(
        "Tobii Tracking Studio",
        options,
        Box::new(move |cc| {
            cc.egui_ctx.set_visuals(egui::Visuals::dark());
            Ok(Box::new(studio))
        }),
    )
    .map_err(|e| io::Error::other(e.to_string()))
}

fn main() -> io::Result<()> {
    let start = Instant::now();
    let args: Vec<_> = std::env::args().skip(1).collect();
    match args.as_slice() {
        [] => return window(None, start),
        [mode] if mode == "--live-dp2" => {}
        _ => {
            return Err(io::Error::other(
                "Use companion.sh with no arguments or --live-dp2.",
            ));
        }
    }
    et5_lab::display::handle_interrupts()?;
    let feed = Arc::new(Feed::default());
    std::thread::scope(|scope| {
        let worker = scope.spawn(|| {
            let result = std::panic::catch_unwind(|| feed.stream(start));
            feed.done.store(true, Ordering::Release);
            result.unwrap_or_else(|_| {
                Err(io::Error::other(
                    "Tracker worker panicked. Verify display recovery.",
                ))
            })
        });
        let stop = StopOnExit(feed.clone());
        let ui = window(Some(feed.clone()), start);
        drop(stop);
        let session = worker
            .join()
            .map_err(|_| io::Error::other("Tracker worker failed. Verify display recovery."))?;
        if let Err(e) = &ui {
            eprintln!("Window failed. {e}")
        }
        session.and(ui)
    })
}
