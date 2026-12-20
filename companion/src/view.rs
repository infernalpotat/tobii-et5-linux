use crate::{
    accuracy::Accuracy,
    alignment::Guides,
    fit::{Correction, Point, Report, Run},
    overlay::Overlay,
    profile::{Profile, Profiles},
    source::{self, Feed, Frame},
};
use eframe::egui::{self, *};
use et5_lab::motion::{Pose, Tracker};
use std::{
    collections::VecDeque,
    sync::{Arc, atomic::Ordering},
    time::{Duration, Instant},
};

#[path = "draw.rs"]
mod draw;
use draw::*;
#[path = "align_view.rs"]
mod align_view;

// KWin may expose the physical size or the logical size at DP-2's 120% scale.
// The size check cannot distinguish displays of the same dimensions.
fn dp2_size(size: Vec2) -> bool {
    [vec2(2560., 1440.), vec2(2133., 1200.)]
        .into_iter()
        .any(|expected| (size - expected).abs().max_elem() <= 2.)
}

pub struct Studio {
    feed: Option<Arc<Feed>>,
    start: Instant,
    tracker: Tracker,
    last: Option<f64>,
    pose: Option<Pose>,
    raw: Option<Point>,
    trail: VecDeque<Point>,
    frozen: bool,
    report: Option<Report>,
    run: Option<Run>,
    guides: Option<Guides>,
    confirmed: Option<Guides>,
    profiles: Option<Profiles>,
    restored: Option<Correction>,
    confirm_update: bool,
    accuracy: Option<Accuracy>,
    overlay: Option<Overlay>,
    message: Option<&'static str>,
    started_fullscreen: bool,
}

impl Studio {
    pub fn new(feed: Option<Arc<Feed>>, start: Instant) -> Self {
        let aligned = feed.as_ref().is_some_and(|f| f.placement().is_some());
        let mut studio = Self {
            guides: (feed.is_some() && !aligned).then(Guides::default),
            confirmed: aligned.then(Guides::default),
            profiles: None,
            restored: None,
            confirm_update: false,
            feed,
            start,
            tracker: Tracker::default(),
            last: None,
            pose: None,
            raw: None,
            trail: VecDeque::new(),
            frozen: false,
            report: None,
            run: None,
            accuracy: None,
            overlay: None,
            message: None,
            started_fullscreen: false,
        };
        // Start the simulator mid-motion. Never seed the hardware path.
        if studio.feed.is_none() {
            for i in (1..=64).rev() {
                let frame = source::simulated(-(i as f64) / 33., None);
                studio.pose = studio.tracker.update(frame.sample.eyes);
                if i <= 23
                    && let Some(p) = frame.sample.gaze
                {
                    studio.trail.push_back(p)
                }
            }
        }
        studio
    }

    pub fn load_profiles(&mut self, store: Profiles) {
        if let Some(saved) = store.saved {
            self.guides = None;
            self.confirmed = Some(saved.guides);
            self.restored = Some(saved.correction);
        }
        self.profiles = Some(store);
    }

    pub fn starts_in_alignment(&self) -> bool {
        self.guides.is_some()
    }

    fn waiting_for_display(&self) -> bool {
        self.feed
            .as_ref()
            .is_some_and(|feed| feed.placement().is_none())
    }

    fn apply_placement(&mut self, ctx: &Context, guides: Guides) -> bool {
        let Some(placement) = et5_lab::display::Placement::new(guides.offset_mm()) else {
            return false;
        };
        if let Some(feed) = &self.feed
            && feed.request(placement).is_err()
        {
            feed.stop.store(true, Ordering::Release);
            ctx.send_viewport_cmd(ViewportCommand::Close);
            return false;
        }
        if self
            .confirmed
            .is_some_and(|old| old.pixels() != guides.pixels())
        {
            self.restored = None;
            self.report = None;
        }
        self.confirmed = Some(guides);
        self.guides = None;
        self.raw = None;
        self.last = None;
        self.trail.clear();
        self.center();
        true
    }

    fn correction(&self) -> Option<Correction> {
        self.report.map(|r| r.correction).or(self.restored)
    }

    fn gaze(&self) -> Option<Point> {
        self.raw
            .map(|p| self.correction().map_or(p, |c| c.apply(p)))
    }

    fn center(&mut self) {
        self.tracker = Tracker::default();
        self.pose = None;
    }

    fn begin(&mut self, ctx: &Context, now: f64) {
        self.enter_fullscreen(ctx);
        if self.confirmed.is_some() {
            self.run = Some(Run::new(now, self.correction()));
        } else {
            self.guides = Some(Guides::default());
        }
    }

    fn realign(&mut self, ctx: &Context) {
        self.enter_fullscreen(ctx);
        self.guides = Some(self.confirmed.unwrap_or_default());
    }

    fn saved_calibration_active(&self) -> bool {
        let Some(saved) = self.profiles.as_ref().and_then(|p| p.saved) else {
            return false;
        };
        self.confirmed.map(Guides::pixels) == Some(saved.guides.pixels())
            && self.correction().map(|c| c.coefficients()) == Some(saved.correction.coefficients())
    }

    fn save_profile(&mut self) -> Result<(), &'static str> {
        if self.feed.as_ref().is_none_or(|feed| !feed.active()) {
            return Err("Tracking ended. Profile unchanged.");
        }
        let (Some(store), Some(guides), Some(report)) =
            (&mut self.profiles, self.confirmed, self.report)
        else {
            return Err("Profile unavailable.");
        };
        store
            .save(Profile {
                guides,
                correction: report.correction,
            })
            .map_err(|e| {
                eprintln!("DP-2 profile save could not be verified ({e}).");
                "Could not verify save. Check your private profile file."
            })
    }

    fn enter_fullscreen(&mut self, ctx: &Context) {
        self.confirm_update = false;
        self.stop_overlay();
        self.frozen = false;
        self.trail.clear();
        self.message = None;
        self.started_fullscreen = ctx.input(|i| i.viewport().fullscreen == Some(true));
        ctx.send_viewport_cmd(ViewportCommand::Fullscreen(true));
    }

    fn stop_overlay(&mut self) {
        if let Some(mut overlay) = self.overlay.take()
            && let Err(reason) = overlay.stop()
        {
            self.message = Some(reason);
        }
    }

    fn finish(&mut self, ctx: &Context, message: Option<&'static str>) {
        self.message = message;
        self.guides = None;
        self.run = None;
        self.accuracy = None;
        self.trail.clear();
        if !self.started_fullscreen {
            ctx.send_viewport_cmd(ViewportCommand::Fullscreen(false));
        }
    }

    fn update_sample(&mut self, ctx: &Context, now: f64, frame: Option<Frame>, ready: bool) {
        if self.frozen {
            return;
        }
        let Some(f) = frame else {
            self.raw = None;
            self.pose = self.tracker.update(None);
            self.trail.clear();
            if let Some(run) = &mut self.run {
                run.interrupt(now, "Tracking stopped. Hold restarted.")
            }
            return;
        };
        if self.last == Some(f.at) {
            return;
        }
        self.last = Some(f.at);
        self.pose = self.tracker.update(f.sample.eyes);
        self.raw = f.sample.gaze;
        if let Some(test) = &mut self.accuracy {
            if ready {
                test.sample(f.at, self.raw);
            }
        } else if let Some(run) = &mut self.run {
            if !ready {
                run.interrupt(now, "Full-screen focus lost. Hold restarted.");
                return;
            }
            if let Some(outcome) = run.push(f.at, self.raw) {
                match outcome {
                    Ok(report) => {
                        self.restored = None;
                        self.report = Some(report);
                        let first = self.feed.is_some()
                            && self.profiles.as_ref().is_some_and(|p| p.saved.is_none());
                        let message = if first {
                            self.save_profile().err()
                        } else {
                            None
                        };
                        self.finish(ctx, message)
                    }
                    Err(message) => self.finish(ctx, Some(message)),
                }
            }
        } else if let Some(gaze) = self.gaze().filter(|p| on_screen(*p)) {
            self.trail.push_back(gaze);
            if self.trail.len() > 24 {
                self.trail.pop_front();
            }
        } else {
            self.trail.clear()
        }
    }

    fn show(&mut self, ui: &mut Ui, now: f64) {
        let ctx = ui.ctx().clone();
        let live = self.feed.is_some();
        let bounds = ui.max_rect();
        ui.painter().rect_filled(bounds, 0, BG);
        if self.feed.as_ref().is_some_and(|feed| !feed.active()) {
            return;
        }
        let (fullscreen, focused, escape) = ctx.input(|i| {
            (
                i.viewport().fullscreen == Some(true),
                i.focused && i.viewport().visible() != Some(false),
                i.key_pressed(Key::Escape),
            )
        });
        let ready =
            fullscreen && focused && (!live || dp2_size(bounds.size() * ctx.pixels_per_point()));
        if let Some(guides) = &mut self.guides {
            use align_view::Action;
            let initial = live && self.confirmed.is_none();
            match align_view::show(
                ui,
                guides,
                ready,
                live,
                initial,
                live && self.profiles.is_none(),
            ) {
                Action::Wait => {}
                Action::Cancel => {
                    if let Some(feed) = &self.feed
                        && initial
                    {
                        feed.stop.store(true, Ordering::Release);
                        ctx.send_viewport_cmd(ViewportCommand::Close);
                    } else {
                        self.finish(&ctx, Some("Alignment cancelled. Previous settings kept."));
                    }
                }
                Action::Continue => {
                    let guides = *guides;
                    if self.apply_placement(&ctx, guides) {
                        self.run = Some(Run::new(now, self.correction()));
                    }
                }
            }
            ctx.request_repaint_after(Duration::from_millis(32));
            return;
        }
        // Saved setup opens windowed. Compare the monitor, not the dashboard size.
        if self.waiting_for_display()
            && focused
            && let Some(guides) = self.confirmed
        {
            let monitor = ctx.input(|i| i.viewport().monitor_size);
            if ready
                || (!fullscreen
                    && monitor.is_some_and(|size| dp2_size(size * ctx.pixels_per_point())))
            {
                self.apply_placement(&ctx, guides);
            }
        }
        let calibrating = self.run.is_some();
        if self.overlay.as_ref().is_some_and(Overlay::finished) || escape {
            self.stop_overlay();
        }
        if self.accuracy.is_some() && escape {
            self.finish(&ctx, None);
            ctx.request_repaint();
            return;
        }
        if let Some(run) = &self.run
            && (escape
                || target_view(
                    ui,
                    bounds,
                    run,
                    ready,
                    live,
                    run.feedback(now).or_else(|| {
                        (live && self.raw.is_none())
                            .then_some("Waiting for gaze. Face the tracker and look at the dot.")
                    }),
                ))
        {
            let message = if self.correction().is_some() {
                "Calibration cancelled. Previous gaze correction kept."
            } else {
                "Calibration cancelled. Alignment active, gaze uncalibrated. Profile unchanged."
            };
            self.finish(&ctx, Some(message));
            ctx.request_repaint();
            return;
        }
        let frame = if let Some(feed) = &self.feed {
            feed.read(now)
        } else if self.last.is_some_and(|at| now - at < 0.029) {
            None
        } else {
            let target = self
                .run
                .as_ref()
                .map(Run::target)
                .or_else(|| self.accuracy.as_ref().and_then(Accuracy::target));
            Some(source::simulated(now, target))
        };
        if frame.is_some() || live {
            self.update_sample(&ctx, now, frame, ready);
        }
        if let Some(test) = &mut self.accuracy {
            // Credit the last fresh frame by its acquisition time before moving on.
            test.advance(now, ready);
            if accuracy_view(ui, bounds, test, self.raw, ready, live, now) {
                self.finish(&ctx, None);
                ctx.request_repaint();
            }
        } else if !calibrating {
            ScrollArea::both().auto_shrink([false; 2]).show(ui, |ui| {
                let size = ui.available_size().max(vec2(810., 600.));
                let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
                self.dashboard(ui, rect, now);
            });
        }
        if !self.frozen || live {
            ctx.request_repaint_after(Duration::from_millis(16));
        }
    }

    fn dashboard(&mut self, ui: &mut Ui, r: Rect, now: f64) {
        let live = self.feed.is_some();
        let waiting = self.waiting_for_display();
        let pad = if r.width() < 950. { 20. } else { 32. };
        let a = r.shrink2(vec2(pad, 0.));
        let top = a.top() + 40.;
        let x = a.left();
        let end = a.right();
        logo(ui.painter(), pos2(x + 21., top));
        label(ui, x + 54., top, 245., 23., TEXT, "Tracking studio");
        badge(
            ui,
            pos2(end - 321., top),
            if waiting {
                "PAUSED"
            } else if live {
                "LIVE   DP-2"
            } else {
                "SIMULATION"
            },
            if live && !waiting { MINT } else { GOLD },
        );
        if !waiting
            && button(
                ui,
                end - 200.,
                top,
                103.,
                if self.frozen { "Resume" } else { "Freeze view" },
                false,
            )
        {
            self.frozen = !self.frozen;
            self.stop_overlay();
            if !self.frozen {
                self.trail.clear();
                self.center();
            }
        }
        if button(
            ui,
            end - 86.,
            top,
            86.,
            if live { "End live" } else { "Close" },
            false,
        ) {
            if let Some(feed) = &self.feed {
                feed.stop.store(true, Ordering::Release);
            }
            ui.ctx().send_viewport_cmd(ViewportCommand::Close);
            return;
        }
        rule(ui.painter(), x, end, top + 37.);
        let bottom = r.bottom() - 159.;
        let split = x + (a.width() * 0.635).round();
        let left_panel = Rect::from_min_max(pos2(x, top + 60.), pos2(split - 9., bottom));
        let right_panel = Rect::from_min_max(pos2(split + 9., top + 60.), pos2(end, bottom));
        gaze_panel(ui, left_panel, self.gaze(), &self.trail, self.frozen);
        if pose_panel(ui, right_panel, self.pose, self.frozen) {
            self.frozen = false;
            self.center();
        }
        let cal = Rect::from_min_max(pos2(x, bottom + 17.), pos2(end, r.bottom() - 51.));
        panel(ui.painter(), cal);
        let cy = cal.center().y;
        nine_dots(ui.painter(), pos2(x + 40., cy));
        let calibrated = self.correction().is_some();
        if waiting {
            label(
                ui,
                x + 76.,
                cy - 13.,
                a.width() - 100.,
                18.,
                TEXT,
                "Saved profile ready",
            );
            label(
                ui,
                x + 76.,
                cy + 13.,
                a.width() - 100.,
                14.,
                GOLD,
                "Move this window to DP-2 and focus it to start tracking, or align the display again.",
            );
            if button(
                ui,
                end - 166.,
                r.bottom() - 25.,
                166.,
                "Align display",
                false,
            ) {
                self.realign(ui.ctx());
            }
            return;
        }
        let saved = self.saved_calibration_active();
        let title = match (self.report, live) {
            (_, true) if saved => "Saved calibration active",
            (None, _) => "Gaze calibration",
            (Some(_), true) => "Session calibration active",
            (Some(_), false) => "Simulated calibration active",
        };
        let summary = if let Some(msg) = self.message {
            msg.to_string()
        } else if let Some(report) = self.report {
            format!(
                "Mean error across 4 checks    {:.1} px to {:.1} px",
                report.before, report.after
            )
        } else if calibrated {
            "Saved DP-2 alignment and gaze correction applied.".to_owned()
        } else if live {
            "Move this window to DP-2 before starting. Follow each dot.".to_string()
        } else {
            "Try 9 targets and 4 checks with generated gaze.".to_string()
        };
        let width = a.width() - if calibrated { 348. } else { 260. };
        label(ui, x + 76., cy - 13., width, 18., TEXT, title);
        label(
            ui,
            x + 76.,
            cy + 13.,
            width,
            14.,
            if self.message.is_some() { GOLD } else { MUTED },
            summary,
        );
        if calibrated && button(ui, end - 251., cy, 76., "Reset", false) {
            self.stop_overlay();
            self.report = None;
            self.restored = None;
            self.confirm_update = false;
            self.message = None;
            self.trail.clear();
        }
        if button(
            ui,
            end - 163.,
            cy,
            143.,
            if calibrated {
                "Recalibrate"
            } else {
                "Calibrate gaze"
            },
            true,
        ) {
            self.begin(ui.ctx(), now)
        }
        if button(ui, x, r.bottom() - 25., 160., "Gaze accuracy", false) {
            self.enter_fullscreen(ui.ctx());
            self.accuracy = Some(Accuracy::new(self.correction()));
        }
        let active = self.overlay.is_some();
        if button(
            ui,
            x + 172.,
            r.bottom() - 25.,
            184.,
            if active {
                "Hide bubble  ·  Esc"
            } else {
                "Desktop bubble"
            },
            active,
        ) {
            if active {
                self.stop_overlay();
            } else {
                self.frozen = false;
                self.message = None;
                match Overlay::start(self.feed.clone(), self.start, self.correction()) {
                    Ok(overlay) => self.overlay = Some(overlay),
                    Err(reason) => self.message = Some(reason),
                }
                ui.ctx().request_repaint();
            }
        }
        let y = r.bottom() - 25.;
        if live
            && self.report.is_some()
            && !saved
            && let Some(store) = &self.profiles
        {
            let save = if self.confirm_update {
                // Cancel inherits the old button's focus. A held key cannot confirm.
                if button(ui, x + 368., y, 90., "Cancel", false)
                    || ui.input(|i| i.key_pressed(Key::Escape))
                {
                    self.confirm_update = false;
                    self.message = None;
                    false
                } else {
                    button(ui, x + 526., y, 146., "Confirm update", false)
                }
            } else if store.saved.is_some() {
                if button(ui, x + 368., y, 146., "Update profile", false) {
                    self.confirm_update = true;
                    self.message = Some("Replace your saved alignment and gaze calibration?");
                }
                false
            } else {
                button(ui, x + 368., y, 146., "Save profile", false)
            };
            if save {
                self.confirm_update = false;
                self.message = self.save_profile().err();
            }
        }
        if !self.confirm_update {
            if live && self.profiles.is_none() {
                label(
                    ui,
                    x + 368.,
                    y,
                    202.,
                    13.,
                    GOLD,
                    "Private profile unavailable",
                );
            } else if !live {
                label(ui, x + 368., y, 202., 13., MUTED, "Generated data only");
            }
            if button(ui, end - 166., y, 166., "Align display", false) {
                self.realign(ui.ctx());
            }
        }
    }
}

impl eframe::App for Studio {
    fn logic(&mut self, ctx: &Context, _: &mut eframe::Frame) {
        if let Some(test) = &mut self.accuracy
            && !ctx.input(|i| {
                i.focused
                    && i.viewport().visible() != Some(false)
                    && i.viewport().fullscreen == Some(true)
            })
        {
            // KWin can stop requesting paints while the window is covered.
            test.advance(self.start.elapsed().as_secs_f64(), false);
        }
        if let Some(feed) = &self.feed {
            if !feed.active() || ctx.input(|i| i.viewport().close_requested()) {
                feed.stop.store(true, Ordering::Release);
                ctx.send_viewport_cmd(ViewportCommand::Close);
            }
            ctx.request_repaint_after(Duration::from_millis(100));
        }
    }
    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        self.show(ui, self.start.elapsed().as_secs_f64());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn draw(
        app: &mut Studio,
        ctx: &Context,
        now: f64,
        full: bool,
        events: Vec<Event>,
    ) -> Vec<epaint::ClippedShape> {
        draw_size(app, ctx, now, full, events, vec2(1120., 740.))
    }
    fn draw_size(
        app: &mut Studio,
        ctx: &Context,
        now: f64,
        full: bool,
        events: Vec<Event>,
        size: Vec2,
    ) -> Vec<epaint::ClippedShape> {
        let mut input = RawInput {
            time: Some(now),
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
            events,
            ..Default::default()
        };
        input
            .viewports
            .get_mut(&ViewportId::ROOT)
            .unwrap()
            .fullscreen = Some(full);
        let mut out = ctx.run_ui(input, |ui| {
            eframe::App::logic(app, ui.ctx(), &mut eframe::Frame::_new_kittest());
            app.show(ui, now);
        });
        out.textures_delta.clear();
        assert!(!out.shapes.is_empty());
        out.shapes
    }
    fn click(pos: Pos2) -> Vec<Event> {
        let button = |pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        vec![Event::PointerMoved(pos), button(true), button(false)]
    }

    fn confirm_simulated(app: &mut Studio, ctx: &Context) {
        assert!(app.guides.is_some() && app.run.is_none());
        draw(app, ctx, 0.05, true, vec![]);
        draw(app, ctx, 0.06, true, click(pos2(560., 407.)));
        assert!(app.guides.is_none() && app.run.is_some());
    }

    fn visible(shapes: &[epaint::ClippedShape], expected: &str) -> bool {
        shapes
            .iter()
            .any(|s| matches!(&s.shape, Shape::Text(t) if t.galley.text().contains(expected)))
    }

    #[test]
    fn first_validated_setup_saves_and_next_launch_starts_on_dashboard() {
        let temp = crate::profile::tests::Temp::new();
        let mut first = Studio::new(Some(Arc::new(Feed::default())), Instant::now());
        first.load_profiles(temp.store());
        let size = vec2(2560., 1440.);
        let ctx = Context::default();
        let guides = Guides::from_pixels([985, 1775]).unwrap();
        first.guides = Some(guides);
        draw_size(&mut first, &ctx, 0., true, vec![], size);
        draw_size(&mut first, &ctx, 0.1, true, click(pos2(1200., 575.)), size);
        assert!(first.run.is_some());
        for i in 1..600 {
            let Some(run) = &first.run else { break };
            let at = 0.1 + i as f64 * 0.04;
            let frame = source::simulated(at, Some(run.target()));
            first.update_sample(&ctx, at, Some(frame), true);
        }
        let report = first.report.unwrap();
        let screen = draw(&mut first, &ctx, 25., false, vec![]);
        assert!(visible(&screen, "Saved calibration active"));
        assert!(visible(&screen, "Mean error across 4 checks"));
        assert!(!visible(&screen, "Update profile"));
        let saved = temp.store().saved.unwrap();
        assert_eq!(saved.guides.pixels(), guides.pixels());
        assert_eq!(
            saved.correction.coefficients(),
            report.correction.coefficients()
        );

        let feed = Arc::new(Feed::default());
        let mut next = Studio::new(Some(feed.clone()), Instant::now());
        next.load_profiles(temp.store());
        let ctx = Context::default();
        assert!(!next.starts_in_alignment());
        let screen = window_on(&mut next, &ctx, 0., Some(size), true);
        assert!(visible(&screen, "Saved calibration active"));
        assert!(!visible(&screen, "Use saved profile"));
        assert!(!visible(&screen, "Align in full screen"));
        assert_eq!(
            feed.placement(),
            et5_lab::display::Placement::new(100. * 597. / 2560.)
        );
        assert!(next.run.is_none() && next.report.is_none());
        let raw = [0.4, 0.7];
        next.raw = Some(raw);
        assert_eq!(next.gaze(), Some(report.correction.apply(raw)));
        let screen = draw(&mut next, &ctx, 1., false, vec![]);
        assert!(visible(&screen, "Saved calibration active"));
        draw(&mut next, &ctx, 1.1, false, click(pos2(110., 715.)));
        assert_eq!(
            next.accuracy
                .as_ref()
                .unwrap()
                .correction
                .unwrap()
                .coefficients(),
            report.correction.coefficients()
        );
        draw_size(&mut next, &ctx, 2., true, vec![key(Key::Escape)], size);
        next.begin(&ctx, 3.);
        draw_size(&mut next, &ctx, 3.1, true, vec![key(Key::Escape)], size);
        assert!(next.correction().is_some());
        draw(&mut next, &ctx, 4., false, vec![]);
        draw(&mut next, &ctx, 4.1, false, click(pos2(868., 641.)));
        assert!(next.correction().is_none());
        assert!(temp.store().saved.is_some());
    }

    #[test]
    fn first_save_conflict_preserves_the_other_profile_and_keeps_session_fit() {
        let temp = crate::profile::tests::Temp::new();
        let mut app = Studio::new(Some(Arc::new(Feed::default())), Instant::now());
        app.load_profiles(temp.store());
        let ctx = Context::default();
        assert!(app.apply_placement(&ctx, Guides::default()));
        app.begin(&ctx, 0.);
        let other = Guides::from_pixels([995, 1785]).unwrap();
        temp.store()
            .save(Profile {
                guides: other,
                correction: Correction::fit(&crate::fit::TARGETS).unwrap(),
            })
            .unwrap();
        for i in 1..600 {
            let Some(run) = &app.run else { break };
            let at = i as f64 * 0.04;
            app.update_sample(
                &ctx,
                at,
                Some(source::simulated(at, Some(run.target()))),
                true,
            );
        }
        assert!(app.report.is_some() && !app.saved_calibration_active());
        assert_eq!(temp.store().saved.unwrap().guides.pixels(), other.pixels());
        let screen = draw(&mut app, &ctx, 25., false, vec![]);
        assert!(visible(&screen, "Could not verify save"));
        assert!(visible(&screen, "Save profile"));
    }

    #[test]
    fn saved_start_waits_for_visible_focused_dp2_and_obeys_shutdown() {
        let temp = crate::profile::tests::Temp::new();
        temp.store()
            .save(Profile {
                guides: Guides::from_pixels([985, 1775]).unwrap(),
                correction: Correction::fit(&crate::fit::TARGETS).unwrap(),
            })
            .unwrap();
        for cancel in [true, false] {
            let feed = Arc::new(Feed::default());
            let mut app = Studio::new(Some(feed.clone()), Instant::now());
            app.load_profiles(temp.store());
            let ctx = Context::default();
            let size = Some(vec2(2133., 1200.));
            window_on(&mut app, &ctx, 0., None, true);
            let paused = window_on(&mut app, &ctx, 0.1, Some(vec2(1920., 1080.)), true);
            assert!(visible(&paused, "Saved profile ready") && visible(&paused, "Align display"));
            window_on(&mut app, &ctx, 0.2, size, false);
            assert!(feed.placement().is_none());
            if cancel {
                feed.stop.store(true, Ordering::Release);
            }
            window_on(&mut app, &ctx, 3600., size, true);
            assert_eq!(feed.placement().is_none(), cancel);
            assert!(app.correction().is_some());
        }
    }

    fn window_on(
        app: &mut Studio,
        ctx: &Context,
        now: f64,
        monitor: Option<Vec2>,
        focused: bool,
    ) -> Vec<epaint::ClippedShape> {
        let mut input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1120., 740.))),
            time: Some(now),
            focused,
            ..Default::default()
        };
        let view = input.viewports.get_mut(&ViewportId::ROOT).unwrap();
        view.monitor_size = monitor;
        view.fullscreen = Some(false);
        let mut out = ctx.run_ui(input, |ui| app.show(ui, now));
        out.textures_delta.clear();
        out.shapes
    }

    #[test]
    fn realignment_can_be_cancelled_then_applied_without_overwriting_saved_profile() {
        let temp = crate::profile::tests::Temp::new();
        let old = Guides::from_pixels([985, 1775]).unwrap();
        temp.store()
            .save(Profile {
                guides: old,
                correction: Correction::fit(&crate::fit::TARGETS).unwrap(),
            })
            .unwrap();
        let feed = Arc::new(Feed::default());
        let mut app = Studio::new(Some(feed.clone()), Instant::now());
        app.load_profiles(temp.store());
        let ctx = Context::default();
        let size = vec2(2560., 1440.);
        window_on(&mut app, &ctx, 0., Some(size), true);
        let placement = feed.placement().unwrap();
        for (i, cancel) in [true, false].into_iter().enumerate() {
            let t = i as f64 + 1.;
            draw(&mut app, &ctx, t, false, vec![]);
            draw(&mut app, &ctx, t + 0.1, false, click(pos2(988., 715.)));
            assert_eq!(app.guides.unwrap().pixels(), old.pixels());
            draw_size(&mut app, &ctx, t + 0.12, true, vec![], size);
            draw_size(
                &mut app,
                &ctx,
                t + 0.15,
                true,
                click(pos2(985., 1320.)),
                size,
            );
            draw_size(
                &mut app,
                &ctx,
                t + 0.2,
                true,
                vec![key(Key::ArrowRight)],
                size,
            );
            assert_eq!(app.guides.unwrap().pixels(), [986, 1775]);
            let action = if cancel {
                vec![key(Key::Escape)]
            } else {
                click(pos2(1280., 575.))
            };
            draw_size(&mut app, &ctx, t + 0.3, true, action, size);
            assert!(!feed.stop.load(Ordering::Acquire));
            assert_eq!(app.correction().is_some(), cancel);
            assert_eq!(app.run.is_none(), cancel);
            assert_eq!(feed.placement() == Some(placement), cancel);
            assert_eq!(temp.store().saved.unwrap().guides.pixels(), old.pixels());
        }
        assert_eq!(app.confirmed.unwrap().pixels(), [986, 1775]);
        draw_size(&mut app, &ctx, 2.31, true, vec![key(Key::Escape)], size);
        assert!(app.message.unwrap().contains("uncalibrated"));
        assert!(app.correction().is_none());
        app.begin(&ctx, 2.32);
        for i in 1..600 {
            let Some(run) = &app.run else { break };
            let at = 2.3 + i as f64 * 0.04;
            let frame = source::simulated(at, Some(run.target()));
            app.update_sample(&ctx, at, Some(frame), true);
        }
        assert!(app.report.is_some());
        assert_eq!(temp.store().saved.unwrap().guides.pixels(), old.pixels());
        draw(&mut app, &ctx, 27., false, vec![]);
        draw(&mut app, &ctx, 27.1, false, click(pos2(470., 715.)));
        assert!(app.confirm_update);
        draw(&mut app, &ctx, 27.2, false, vec![]);
        draw(&mut app, &ctx, 27.3, false, click(pos2(430., 715.)));
        assert!(!app.confirm_update);
        draw(&mut app, &ctx, 28., false, vec![]);
        draw(&mut app, &ctx, 28.1, false, click(pos2(470., 715.)));
        assert_eq!(temp.store().saved.unwrap().guides.pixels(), old.pixels());
        draw(&mut app, &ctx, 28.2, false, vec![]);
        draw(&mut app, &ctx, 28.3, false, click(pos2(630., 715.)));
        assert_eq!(temp.store().saved.unwrap().guides.pixels(), [986, 1775]);
        let screen = draw(&mut app, &ctx, 28.4, false, vec![]);
        assert!(visible(&screen, "Saved calibration active"));
        assert!(!visible(&screen, "Update profile"));
    }
    #[test]
    fn reading_before_deadline_counts_even_on_late_redraw() {
        let feed = Arc::new(Feed::default());
        feed.request(Default::default()).unwrap();
        let mut app = Studio::new(Some(feed.clone()), Instant::now());
        let ctx = Context::default();
        let size = vec2(2560., 1440.);
        let mut test = Accuracy::new(None);
        test.start(0.);
        for i in 0..7 {
            test.sample(1. + i as f64 * 0.1, Some([0.5; 2]));
        }
        app.accuracy = Some(test);
        feed.inject(source::simulated(3.99, Some([0.5; 2])));
        draw_size(&mut app, &ctx, 4.01, true, vec![], size);
        let test = app.accuracy.unwrap();
        assert_eq!(test.index, Some(1));
        assert!(test.error(0).is_some());
        assert_eq!(test.readings(), 0);
    }

    #[test]
    fn holding_enter_cannot_replace_a_saved_profile() {
        let temp = crate::profile::tests::Temp::new();
        let mut store = temp.store();
        let original = Guides::from_pixels([978, 1740]).unwrap();
        let correction = Correction::fit(&crate::fit::TARGETS).unwrap();
        store
            .save(Profile {
                guides: original,
                correction,
            })
            .unwrap();
        let feed = Arc::new(Feed::default());
        feed.request(Default::default()).unwrap();
        let mut app = Studio::new(Some(feed), Instant::now());
        app.profiles = Some(store);
        app.report = Some(Report {
            before: 5.,
            after: 0.,
            correction,
        });
        let ctx = Context::default();
        draw(&mut app, &ctx, 0., false, vec![]);
        for i in 1..=8 {
            let t = i as f64;
            let mut up = key(Key::Tab);
            if let Event::Key { pressed, .. } = &mut up {
                *pressed = false;
            }
            draw(&mut app, &ctx, t, false, vec![key(Key::Tab)]);
            draw(&mut app, &ctx, t + 0.1, false, vec![up]);
        }
        draw(&mut app, &ctx, 9., false, vec![key(Key::Enter)]);
        assert!(app.confirm_update);
        let mut held = key(Key::Enter);
        if let Event::Key { repeat, .. } = &mut held {
            *repeat = true;
        }
        draw(&mut app, &ctx, 9.6, false, vec![held]);
        assert_eq!(
            temp.store().saved.unwrap().guides.pixels(),
            original.pixels()
        );
        if !app.confirm_update {
            draw(&mut app, &ctx, 10., false, vec![]);
            draw(&mut app, &ctx, 10.1, false, click(pos2(470., 715.)));
        }
        draw(&mut app, &ctx, 10.2, false, vec![]);
        draw(&mut app, &ctx, 10.3, false, click(pos2(630., 715.)));
        assert_eq!(
            temp.store().saved.unwrap().guides.pixels(),
            Guides::default().pixels()
        );
    }

    #[test]
    fn close_request_and_worker_exit_both_close_an_old_live_session() {
        for worker_done in [false, true] {
            let temp = crate::profile::tests::Temp::new();
            let feed = Arc::new(Feed::default());
            let mut app = Studio::new(
                Some(feed.clone()),
                Instant::now() - Duration::from_secs(3600),
            );
            let ctx = Context::default();
            draw(&mut app, &ctx, 3600., false, vec![]);
            assert!(!feed.stop.load(Ordering::Acquire));
            app.load_profiles(temp.store());
            assert!(app.apply_placement(&ctx, Guides::default()));
            app.begin(&ctx, 3600.);
            let mut now = 3600.;
            for _ in 0..600 {
                let run = app.run.as_ref().unwrap();
                now += 0.04;
                let frame = source::simulated(now, Some(run.target()));
                if run.index == 12 && run.progress() > 0.93 {
                    feed.inject(frame);
                    break;
                }
                app.update_sample(&ctx, now, Some(frame), true);
            }
            assert!(feed.read(now).is_some());
            let mut input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(2560., 1440.))),
                ..Default::default()
            };
            input
                .viewports
                .get_mut(&ViewportId::ROOT)
                .unwrap()
                .fullscreen = Some(true);
            if worker_done {
                feed.done.store(true, Ordering::Release);
            } else {
                input
                    .viewports
                    .get_mut(&ViewportId::ROOT)
                    .unwrap()
                    .events
                    .push(ViewportEvent::Close);
            }
            let mut out = ctx.run_ui(input, |ui| {
                eframe::App::logic(&mut app, ui.ctx(), &mut eframe::Frame::_new_kittest());
                app.show(ui, now);
            });
            out.textures_delta.clear();
            assert!(temp.store().saved.is_none() && app.report.is_none());
            assert!(feed.stop.load(Ordering::Acquire));
            assert!(
                out.viewport_output[&ViewportId::ROOT]
                    .commands
                    .contains(&ViewportCommand::Close)
            );
        }
    }

    #[test]
    fn live_accuracy_can_repeat_and_return_to_a_live_dashboard_after_hours() {
        let feed = Arc::new(Feed::default());
        feed.request(Default::default()).unwrap();
        let mut app = Studio::new(
            Some(feed.clone()),
            Instant::now() - Duration::from_secs(7200),
        );
        let ctx = Context::default();
        let size = vec2(2560., 1440.);
        app.accuracy = Some(Accuracy::new(None));
        draw_size(&mut app, &ctx, 107., true, vec![], size);
        draw_size(&mut app, &ctx, 108., true, click(pos2(2310., 30.)), size);
        let screen = draw_size(&mut app, &ctx, 110., true, vec![], size);
        assert!(!visible(&screen, "Live ends"));
        for hint in ["0 readings (need 8)", "Waiting for gaze"] {
            assert!(visible(&screen, hint), "{hint}");
        }
        for i in 1..=9 {
            draw_size(&mut app, &ctx, 108. + i as f64 * 4., true, vec![], size);
            assert_eq!(app.accuracy.as_ref().unwrap().index, Some(i));
        }
        let screen = draw_size(&mut app, &ctx, 7200., true, vec![], size);
        assert!(visible(&screen, "Repeat check"));
        assert!(!visible(&screen, "time left"));
        draw_size(&mut app, &ctx, 7201., true, click(pos2(2310., 30.)), size);
        assert_eq!(app.accuracy.as_ref().unwrap().index, Some(0));
        draw_size(&mut app, &ctx, 7202., true, click(pos2(2480., 30.)), size);
        assert!(app.accuracy.is_none());
        feed.inject(source::simulated(7203., None));
        let screen = draw(&mut app, &ctx, 7203., false, vec![]);
        assert!(app.gaze().is_some() && visible(&screen, "End live"));
        draw(&mut app, &ctx, 7204., false, click(pos2(110., 715.)));
        assert!(app.accuracy.is_some());
        draw_size(&mut app, &ctx, 7205., true, vec![key(Key::Escape)], size);
        assert!(app.accuracy.is_none() && !feed.stop.load(Ordering::Acquire));
        draw(&mut app, &ctx, 7206., false, vec![]);
        draw(&mut app, &ctx, 7207., false, click(pos2(1040., 40.)));
        assert!(feed.stop.load(Ordering::Acquire));
    }

    fn key(key: Key) -> Event {
        Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }
    }

    #[test]
    fn tab_selects_each_guide_and_arrows_only_adjust_the_focused_guide() {
        let feed = Arc::new(Feed::default());
        let mut app = Studio::new(Some(feed.clone()), Instant::now());
        let ctx = Context::default();
        let size = vec2(2560., 1440.);
        let mut t = 0.;
        draw_size(&mut app, &ctx, t, true, vec![], size);
        let mut press = |app: &mut Studio, k, modifiers| {
            for pressed in [true, false] {
                let event = Event::Key {
                    key: k,
                    physical_key: None,
                    pressed,
                    repeat: false,
                    modifiers,
                };
                t += 0.05;
                draw_size(app, &ctx, t, true, vec![event], size);
            }
        };
        for _ in 0..3 {
            press(&mut app, Key::Tab, Modifiers::NONE);
        }
        press(&mut app, Key::ArrowRight, Modifiers::NONE);
        assert_eq!(app.guides.unwrap().pixels(), [886, 1675]);
        press(&mut app, Key::Tab, Modifiers::NONE);
        press(&mut app, Key::ArrowLeft, Modifiers::SHIFT);
        assert_eq!(app.guides.unwrap().pixels(), [886, 1665]);
        press(&mut app, Key::Tab, Modifiers::NONE);
        press(&mut app, Key::Enter, Modifiers::NONE);
        assert!(app.run.is_some() && feed.placement().is_some());
    }

    #[test]
    fn live_alignment_maps_drag_and_keyboard_before_confirming_once() {
        let feed = Arc::new(Feed::default());
        let mut app = Studio::new(Some(feed.clone()), Instant::now());
        let ctx = Context::default();
        draw(&mut app, &ctx, 0., false, vec![]);
        draw(&mut app, &ctx, 0.1, true, click(pos2(510., 407.)));
        assert!(feed.placement().is_none());
        let size = vec2(2133., 1200.);
        let frame = |app: &mut Studio, t, events| {
            draw_size(app, &ctx, t, true, events, size);
        };
        frame(&mut app, 0.2, vec![]);
        frame(&mut app, 0.21, click(pos2(1066., 414.)));
        frame(&mut app, 0.22, vec![key(Key::ArrowLeft)]);
        assert_eq!(app.guides.unwrap().pixels(), [885, 1675]);
        let down = pos2(2133. * 885. / 2560., 1080.);
        let moved = pos2(2133. * 0.40, 1080.);
        frame(&mut app, 0.3, click(down)[..2].to_vec());
        frame(&mut app, 0.4, vec![Event::PointerMoved(moved)]);
        frame(&mut app, 0.5, click(moved)[2..].to_vec());
        let guides = app.guides.unwrap();
        assert!((guides.position(0) - 0.4).abs() < 0.0001);
        assert_eq!(guides.position(1), 1675. / 2560.);
        frame(&mut app, 0.6, click(pos2(2133. * 1675. / 2560., 1080.)));
        frame(&mut app, 0.7, vec![key(Key::ArrowRight)]);
        assert!(app.guides.unwrap().position(1) == 1676. / 2560.);
        assert!(feed.placement().is_none());
        frame(&mut app, 0.8, click(pos2(1000., 517.)));
        let expected = et5_lab::display::Placement::new(70. * 597. / 2560.);
        assert_eq!(feed.placement(), expected);
        assert_eq!(app.run.as_ref().unwrap().index, 0);
        frame(&mut app, 0.9, vec![key(Key::Escape)]);
        assert!(app.run.is_none());
        assert_eq!(feed.placement(), expected);
        assert!(app.message.unwrap().contains("uncalibrated"));
    }

    #[test]
    fn setup_has_one_continue_action_and_escape_never_saves() {
        for cancel in [true, false] {
            let temp = crate::profile::tests::Temp::new();
            let feed = Arc::new(Feed::default());
            let mut app = Studio::new(Some(feed.clone()), Instant::now());
            app.load_profiles(temp.store());
            assert!(app.starts_in_alignment());
            let ctx = Context::default();
            let size = vec2(2560., 1440.);
            let screen = draw_size(&mut app, &ctx, 0., true, vec![], size);
            assert!(visible(&screen, "Align your eye tracker") && visible(&screen, "Continue"));
            for removed in [
                "Left guide",
                "Right guide",
                "Preview only",
                "Continue to calibration",
                "Use saved profile",
            ] {
                assert!(!visible(&screen, removed));
            }
            let events = if cancel {
                vec![key(Key::Escape)]
            } else {
                click(pos2(1280., 575.))
            };
            draw_size(&mut app, &ctx, 0.1, true, events, size);
            assert_eq!(feed.stop.load(Ordering::Acquire), cancel);
            assert_eq!(feed.placement().is_none(), cancel);
            assert_eq!(app.run.is_none(), cancel);
            if !cancel {
                draw_size(&mut app, &ctx, 0.2, true, vec![key(Key::Escape)], size);
                assert!(app.run.is_none() && !feed.stop.load(Ordering::Acquire));
            }
            assert!(temp.store().saved.is_none());
        }
    }
    #[test]
    fn calibration_displays_pause_and_restart_reasons() {
        let ctx = Context::default();
        let mut app = Studio::new(None, Instant::now());
        app.begin(&ctx, 0.);
        confirm_simulated(&mut app, &ctx);
        let visible = |shapes: Vec<epaint::ClippedShape>, expected: &str| {
            shapes
                .iter()
                .any(|s| matches!(&s.shape, Shape::Text(t) if t.galley.text().contains(expected)))
        };
        draw(&mut app, &ctx, 1., true, vec![]);
        let mut missed = source::simulated(1.03, None);
        missed.sample.gaze = None;
        app.update_sample(&ctx, 1.03, Some(missed), true);
        assert!(visible(
            draw(&mut app, &ctx, 1.04, true, vec![]),
            "Dot 1  ·  Missed a reading. Progress kept."
        ));
        assert_eq!(app.run.as_ref().unwrap().progress(), 1. / 16.);
        app.update_sample(&ctx, 1.3, None, true);
        assert!(visible(
            draw(&mut app, &ctx, 1.31, true, vec![]),
            "Tracking stopped"
        ));
        assert_eq!(app.run.as_ref().unwrap().progress(), 0.);
        assert!(visible(
            draw(&mut app, &ctx, 2.6, true, vec![]),
            "Simulating a steady gaze"
        ));
    }

    #[test]
    fn dashboard_calibrates_checks_cancels_and_resets() {
        let mut app = Studio::new(None, Instant::now());
        let ctx = Context::default();
        draw(&mut app, &ctx, 0., false, vec![]);
        assert!(app.pose.is_some());
        draw(&mut app, &ctx, 0.04, false, click(pos2(1010., 640.)));
        confirm_simulated(&mut app, &ctx);
        assert!(app.run.is_some());
        for i in 2..60 {
            draw(&mut app, &ctx, i as f64 * 0.04, false, vec![]);
        }
        assert_eq!(app.run.as_ref().unwrap().index, 0);
        for i in 60..560 {
            draw(&mut app, &ctx, i as f64 * 0.04, true, vec![]);
        }
        assert!(app.run.is_none());
        let result = app.report.unwrap();
        assert!(result.before > 100. && result.after < 12.);
        app.begin(&ctx, 23.);
        let esc = Event::Key {
            key: Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        };
        draw(&mut app, &ctx, 24., true, vec![esc]);
        assert!(app.run.is_none());
        assert_eq!(app.report.unwrap().after, result.after);
        draw(&mut app, &ctx, 25., false, vec![]);
        draw(&mut app, &ctx, 25.1, false, click(pos2(868., 641.)));
        assert!(app.report.is_none());
    }

    #[test]
    fn overlay_controls_and_accuracy_escape_keep_device_access_optional() {
        let ctx = Context::default();
        let feed = Arc::new(Feed::default());
        feed.request(Default::default()).unwrap();
        let mut app = Studio::new(Some(feed), Instant::now());
        draw(&mut app, &ctx, 0., false, vec![]);
        if std::env::var_os("ET5_VIRTUAL_KWIN").is_some() {
            assert_eq!(std::env::var("WAYLAND_DISPLAY").unwrap(), "et5-test");
            draw(&mut app, &ctx, 0.1, false, click(pos2(280., 715.)));
            assert!(app.overlay.is_some());
            draw(&mut app, &ctx, 0.2, false, click(pos2(280., 715.)));
            assert!(app.overlay.is_none());
            draw(&mut app, &ctx, 0.3, false, click(pos2(280., 715.)));
            assert!(app.overlay.is_some());
        }
        draw(&mut app, &ctx, 0.4, false, click(pos2(110., 715.)));
        assert!(app.overlay.is_none());
        draw(&mut app, &ctx, 0.5, true, click(pos2(850., 30.)));
        assert!(app.accuracy.as_ref().unwrap().target().is_none());
        let esc = Event::Key {
            key: Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        };
        draw(&mut app, &ctx, 0.6, true, vec![esc]);
        assert!(app.accuracy.is_none());
        assert!(app.raw.is_none());
    }

    #[test]
    fn live_accuracy_recognizes_dp2_dimensions_and_rejects_other_monitor() {
        assert!(dp2_size(vec2(2133., 1200.) * 1.2));
        assert!(dp2_size(vec2(2133., 1200.)));
        assert!(!dp2_size(vec2(1920., 1080.)));
        assert!(!dp2_size(vec2(1440., 2560.)));
    }

    #[test]
    fn full_screen_check_compares_raw_and_corrected_without_changing_fit() {
        let mut app = Studio::new(None, Instant::now());
        let ctx = Context::default();
        draw(&mut app, &ctx, 0., false, vec![]);
        app.begin(&ctx, 0.);
        confirm_simulated(&mut app, &ctx);
        for i in 2..450 {
            draw(&mut app, &ctx, i as f64 * 0.04, true, vec![]);
        }
        let prior = app.report.unwrap().after;
        draw(&mut app, &ctx, 18., false, click(pos2(110., 715.)));
        assert!(app.accuracy.is_some());
        draw(&mut app, &ctx, 18.1, true, vec![]);
        draw(&mut app, &ctx, 18.2, true, click(pos2(850., 30.)));
        for i in 1..360 {
            draw(&mut app, &ctx, 18.2 + i as f64 * 0.04, true, vec![]);
        }
        assert!(app.accuracy.as_ref().unwrap().mean().unwrap() < 12.);
        draw(&mut app, &ctx, 33., true, click(pos2(700., 30.)));
        assert!(app.accuracy.as_ref().unwrap().mean().unwrap() > 100.);
        draw(&mut app, &ctx, 33.1, true, click(pos2(1050., 30.)));
        assert!(app.accuracy.is_none());
        assert_eq!(app.report.unwrap().after, prior);
    }

    #[test]
    fn keyboard_freezes_and_resumes_preview() {
        let ctx = Context::default();
        let mut app = Studio::new(None, Instant::now());
        let key = |key, pressed| Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: Modifiers::NONE,
        };
        draw(&mut app, &ctx, 0., false, vec![]);
        draw(&mut app, &ctx, 0.1, false, vec![key(Key::Tab, true)]);
        draw(&mut app, &ctx, 0.2, false, vec![key(Key::Tab, false)]);
        draw(&mut app, &ctx, 0.3, false, vec![key(Key::Space, true)]);
        draw(&mut app, &ctx, 0.4, false, vec![key(Key::Space, false)]);
        assert!(app.frozen);
        let still = app.raw;
        draw(&mut app, &ctx, 2., false, vec![]);
        assert_eq!(still, app.raw);
        draw(&mut app, &ctx, 2.1, false, vec![key(Key::Enter, true)]);
        draw(&mut app, &ctx, 2.2, false, vec![key(Key::Enter, false)]);
        assert!(!app.frozen);
    }

    #[test]
    fn cancel_wins_on_the_last_validation_sample() {
        let mut app = Studio::new(None, Instant::now());
        let ctx = Context::default();
        draw(&mut app, &ctx, 0., false, vec![]);
        app.begin(&ctx, 0.);
        confirm_simulated(&mut app, &ctx);
        for i in 2..600 {
            let run = app.run.as_ref().unwrap();
            let last = run.index == 12 && run.progress() > 0.93;
            let events = if last {
                click(pos2(1030., 30.))
            } else {
                vec![]
            };
            draw(&mut app, &ctx, i as f64 * 0.04, true, events);
            if last {
                break;
            }
        }
        assert!(app.report.is_none() && app.run.is_none());
        assert!(app.message.unwrap().contains("cancelled"));
    }

    #[test]
    fn live_never_falls_back_to_demo_and_loss_clears_signals() {
        let feed = Arc::new(Feed::default());
        let mut app = Studio::new(Some(feed), Instant::now());
        let ctx = Context::default();
        draw(&mut app, &ctx, 0., false, vec![]);
        assert!(app.pose.is_none() && app.raw.is_none() && app.trail.is_empty());
        for i in 1..40 {
            let t = i as f64 * 0.03;
            app.update_sample(&ctx, t, Some(source::simulated(t, None)), true);
        }
        assert!(app.pose.is_some());
        app.center();
        assert!(app.pose.is_none());
        app.update_sample(&ctx, 3., None, true);
        assert!(app.raw.is_none() && app.trail.is_empty());
    }
}
