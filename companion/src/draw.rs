//! Local vector graphics. Text readouts duplicate the important visual cues.
use super::{Point, Pose, Run, VecDeque};
use eframe::egui::*;
use std::f32::consts::{PI, TAU};

pub const BG: Color32 = Color32::from_rgb(13, 17, 24);
const CARD: Color32 = Color32::from_rgb(22, 28, 38);
const EDGE: Color32 = Color32::from_rgb(49, 60, 76);
pub const TEXT: Color32 = Color32::from_rgb(236, 242, 249);
pub const MUTED: Color32 = Color32::from_rgb(163, 179, 198);
pub const MINT: Color32 = Color32::from_rgb(98, 235, 203);
pub const GOLD: Color32 = Color32::from_rgb(255, 200, 116);
const IRIS: Color32 = Color32::from_rgb(173, 161, 250);
const INK: Color32 = Color32::from_rgb(13, 38, 38);

fn source_label(live: bool) -> (&'static str, Color32) {
    if live {
        ("DP-2    ·    Live", MINT)
    } else {
        ("Simulation", MUTED)
    }
}

pub fn label(
    ui: &mut Ui,
    x: f32,
    y: f32,
    w: f32,
    size: f32,
    color: Color32,
    text: impl Into<String>,
) {
    let rect = Rect::from_min_size(pos2(x, y - size), vec2(w, size * 2.));
    let mut child = ui.new_child(
        UiBuilder::new()
            .max_rect(rect)
            .layout(Layout::left_to_right(Align::Center)),
    );
    child.add(
        Label::new(RichText::new(text).size(size).color(color))
            .selectable(false)
            .truncate(),
    );
}

pub fn button(ui: &mut Ui, x: f32, y: f32, w: f32, text: &str, primary: bool) -> bool {
    let rect = Rect::from_center_size(
        pos2(x + w / 2., y),
        vec2(w, if primary { 42. } else { 36. }),
    );
    let fill = if primary {
        MINT
    } else {
        Color32::from_rgb(33, 42, 55)
    };
    ui.place(
        rect,
        Button::new(
            RichText::new(text)
                .size(14.)
                .color(if primary { INK } else { TEXT })
                .strong(),
        )
        .fill(fill)
        .corner_radius(8)
        .stroke(Stroke::new(1., if primary { MINT } else { EDGE })),
    )
    .clicked()
}
pub fn rule(p: &Painter, x: f32, right: f32, y: f32) {
    p.line_segment([pos2(x, y), pos2(right, y)], Stroke::new(1., EDGE));
}
pub fn panel(p: &Painter, r: Rect) {
    p.rect_filled(r, 15, CARD);
    p.rect_stroke(r, 15, Stroke::new(1., EDGE), StrokeKind::Inside);
}
pub fn badge(ui: &mut Ui, c: Pos2, text: &str, color: Color32) {
    ui.painter().circle_filled(c, 4., color);
    label(ui, c.x + 11., c.y, 103., 13., color, text);
}
fn curve(p: &Painter, n: usize, stroke: Stroke, at: impl Fn(f32) -> Pos2) {
    p.add(Shape::line(
        (0..=n).map(|i| at(i as f32 / n as f32)).collect(),
        stroke,
    ));
}
pub fn logo(p: &Painter, c: Pos2) {
    for side in [-1., 1.] {
        curve(p, 32, Stroke::new(2.2, MINT), |t| {
            c + vec2(38. * (t - 0.5), side * 12. * (t * PI).sin())
        });
    }
    p.circle_stroke(c, 6.5, Stroke::new(2., MINT));
    p.circle_filled(c, 2., MINT);
}
pub fn nine_dots(p: &Painter, c: Pos2) {
    p.rect_filled(
        Rect::from_center_size(c, vec2(46., 46.)),
        10,
        Color32::from_rgb(24, 54, 56),
    );
    for x in -1..=1 {
        for y in -1..=1 {
            let pt = c + vec2(x as f32, y as f32) * 10.;
            p.circle_filled(pt, if x == 0 && y == 0 { 3.5 } else { 2.2 }, MINT);
        }
    }
}
pub fn on_screen(pt: Point) -> bool {
    pt.iter().all(|v| (0.0..=1.0).contains(v))
}
fn project(r: Rect, pt: Point) -> Pos2 {
    r.lerp_inside(vec2(pt[0] as f32, pt[1] as f32))
}

pub fn gaze_panel(
    ui: &mut Ui,
    r: Rect,
    gaze: Option<Point>,
    trail: &VecDeque<Point>,
    frozen: bool,
) {
    let (x, y) = (r.left() + 20., r.top() + 30.);
    panel(ui.painter(), r);
    label(ui, x, y, 200., 20., TEXT, "Gaze position");
    let shown = gaze.filter(|p| on_screen(*p));
    let state = if frozen {
        "Frozen"
    } else if shown.is_some() {
        "On screen"
    } else if gaze.is_some() {
        "Off screen"
    } else {
        "No gaze"
    };
    badge(
        ui,
        pos2(r.right() - 102., y),
        state,
        if shown.is_some() && !frozen {
            MINT
        } else {
            GOLD
        },
    );
    let area = Rect::from_min_max(pos2(x, r.top() + 60.), r.max - vec2(20., 58.));
    let w = area.width().min(area.height() * 16. / 9.);
    let screen = Rect::from_center_size(area.center(), vec2(w, w * 9. / 16.));
    let p = ui.painter();
    p.rect_filled(screen, 8, Color32::from_rgb(11, 21, 29));
    p.rect_stroke(
        screen,
        8,
        Stroke::new(1., Color32::from_rgb(54, 78, 88)),
        StrokeKind::Inside,
    );
    for i in 1..16 {
        for j in 1..9 {
            p.circle_filled(
                screen.lerp_inside(vec2(i as f32 / 16., j as f32 / 9.)),
                1.25,
                Color32::from_rgb(51, 71, 83),
            );
        }
    }
    let mid = screen.center();
    for dir in [Vec2::X, Vec2::Y] {
        p.line_segment([mid - dir * 9., mid + dir * 9.], Stroke::new(1.3, MUTED));
    }
    let q = p.with_clip_rect(p.clip_rect().intersect(screen));
    for (i, &pt) in trail.iter().enumerate() {
        let t = (i + 1) as f32 / trail.len() as f32;
        q.circle_filled(
            project(screen, pt),
            1. + 2.4 * t,
            MINT.gamma_multiply(t * 0.62),
        );
    }
    if let Some(pt) = shown {
        let c = project(screen, pt);
        for radius in [44., 32., 23.] {
            q.circle_filled(c, radius, MINT.gamma_multiply(0.055));
        }
        q.circle_stroke(c, 15., Stroke::new(1.8, MINT));
        q.circle_filled(c, 6.5, MINT);
        q.circle_filled(c, 2.8, TEXT);
    }
    let y = r.bottom() - 29.;
    let coords = gaze.map_or_else(
        || "Waiting for valid gaze".to_string(),
        |[x, y]| format!("X   {:.1}%      Y   {:.1}%", 100. * x, 100. * y),
    );
    label(ui, x, y, r.width() - 186., 15., TEXT, coords);
    label(ui, r.right() - 130., y, 120., 14., MUTED, "2560 × 1440");
}

// Rotate and translate a tapered ellipsoid, a nose ridge and two eye orbits.
// All angular changes come from the two measurable axes.
fn head(p: &Painter, r: Rect, pose: Pose) {
    let p = p.with_clip_rect(p.clip_rect().intersect(r));
    let [x, y, z] = pose.mm.map(|v| v as f32);
    let c = r.center() + vec2(x, -y).clamp(vec2(-50., -35.), vec2(50., 35.)) * 0.55;
    let radius = (r.height() * 0.36).min(r.width() * 0.29) * (620. / (620. + z)).clamp(0.78, 1.18);
    let (sy, cy) = (pose.yaw as f32).to_radians().sin_cos();
    let (sr, cr) = (pose.roll as f32).to_radians().sin_cos();
    let xyz = |x: f32, y: f32, z: f32| {
        let xx = cy * x + sy * z;
        c + vec2(cr * xx + sr * y, cr * y - sr * xx) * radius
    };
    let surface = |u: f32, v: f32| {
        let jaw = 1. - 0.27 * v.sin().max(0.);
        xyz(
            0.75 * u.sin() * v.cos() * jaw,
            v.sin(),
            0.84 * u.cos() * v.cos(),
        )
    };
    for i in 1..=3 {
        p.circle_stroke(
            r.center(),
            radius * (0.8 + i as f32 * 0.24),
            Stroke::new(1., Color32::from_rgb(37, 45, 62)),
        );
    }
    let outline: Vec<_> = (0..64)
        .map(|i| {
            let a = TAU * i as f32 / 64.;
            xyz(0.76 * a.cos() * (1. - 0.27 * a.sin().max(0.)), a.sin(), 0.)
        })
        .collect();
    p.add(Shape::convex_polygon(
        outline,
        Color32::from_rgb(33, 37, 60),
        Stroke::new(1.7, IRIS),
    ));
    for i in -5..=5 {
        let line = Stroke::new(1., IRIS.gamma_multiply(if i == 0 { 0.58 } else { 0.31 }));
        curve(&p, 36, line, |t| surface(i as f32 * 0.24, (t - 0.5) * PI));
        curve(&p, 36, line, |t| surface((t - 0.5) * PI, i as f32 * 0.248));
    }
    for side in [-1., 1.] {
        curve(&p, 32, Stroke::new(1.4, IRIS), |t| {
            xyz(
                side * (0.69 + 0.095 * (t * TAU).cos()),
                0.07 + 0.19 * (t * TAU).sin(),
                -0.03,
            )
        });
        curve(&p, 32, Stroke::new(1.6, IRIS), |t| {
            xyz(
                side * 0.285 + 0.175 * (TAU * t).cos(),
                -0.045 + 0.09 * (t * TAU).sin(),
                0.79,
            )
        });
        let eye = xyz(side * 0.285, -0.045, 0.79);
        p.circle_filled(eye, radius * 0.052, TEXT);
        curve(&p, 12, Stroke::new(1.8, IRIS), |t| {
            xyz(
                side * (0.12 + 0.34 * t),
                -0.20 - 0.035 * (PI * t).sin(),
                0.76,
            )
        });
    }
    p.add(Shape::line(
        vec![
            xyz(0., 0., 0.85),
            xyz(-0.058, 0.245, 1.),
            xyz(0.06, 0.245, 1.),
        ],
        Stroke::new(1.5, IRIS),
    ));
    curve(&p, 16, Stroke::new(1.8, IRIS), |t| {
        xyz(0.33 * (t - 0.5), 0.48 + 0.018 * (t * PI).sin(), 0.76)
    });
}

pub fn pose_panel(ui: &mut Ui, r: Rect, pose: Option<Pose>, frozen: bool) -> bool {
    let x = r.left() + 20.;
    let y = r.top() + 30.;
    panel(ui.painter(), r);
    label(ui, x, y, 140., 20., TEXT, "Head pose");
    let recenter = button(ui, r.right() - 112., y, 92., "Recenter", false);
    let visual = Rect::from_min_max(pos2(x, y + 25.), r.max - vec2(20., 126.));
    if let Some(pose) = pose {
        head(ui.painter(), visual, pose)
    } else {
        ui.place(
            visual,
            Label::new(
                RichText::new(if frozen {
                    "Frozen"
                } else {
                    "Face forward to center"
                })
                .color(MUTED),
            ),
        );
    }
    let y = r.bottom() - 116.;
    rule(ui.painter(), x, r.right() - 20., y);
    let width = r.width() - 40.;
    for (i, title) in ["Yaw", "Roll"].iter().enumerate() {
        let xx = x + i as f32 * width / 2.;
        label(ui, xx, y + 22., 90., 13., MUTED, *title);
        let value = pose.map_or_else(|| "—".into(), |p| format!("{:+.1}°", [p.yaw, p.roll][i]));
        label(ui, xx, y + 47., width / 2., 24., IRIS, value);
    }
    let delta = pose.map_or_else(
        || "Waiting for both eyes".into(),
        |p| {
            format!(
                "X {:+.0}    Y {:+.0}    Z {:+.0} mm",
                p.mm[0], p.mm[1], p.mm[2]
            )
        },
    );
    label(ui, x, y + 87., width, 14., TEXT, delta);
    recenter
}

pub fn target_view(
    ui: &mut Ui,
    r: Rect,
    run: &Run,
    ready: bool,
    live: bool,
    feedback: Option<&str>,
) -> bool {
    let c = r.center();
    let phase = if run.index < 9 {
        format!("Calibration    {} / 9", run.index + 1)
    } else {
        format!("Validation    {} / 4", run.index - 8)
    };
    let (source, color) = source_label(live);
    label(ui, r.left() + 26., r.top() + 29., 305., 16., TEXT, phase);
    label(ui, c.x - 90., r.top() + 29., 255., 14., color, source);
    if ready {
        let at = project(r, run.target());
        let p = ui.painter();
        p.circle_filled(at, 39., MINT.gamma_multiply(0.07));
        p.circle_stroke(at, 25., Stroke::new(3., EDGE));
        curve(p, 48, Stroke::new(3., MINT), |t| {
            at + Vec2::angled(t * TAU * run.progress() - PI / 2.) * 25.
        });
        p.circle_filled(at, 10., MINT);
        p.circle_filled(at, 3., BG);
    }
    let hint = if !ready {
        "Focus the full-screen window on DP-2 (16:9) or press Esc to cancel."
    } else if let Some(message) = feedback {
        message
    } else if live {
        "Look at the center of each dot. Keep your head still."
    } else {
        "Simulating a steady gaze at each target."
    };
    let hint_y = if ready { r.bottom() - 28. } else { c.y };
    ui.place(
        Rect::from_center_size(pos2(c.x, hint_y), vec2(r.width() - 40., 36.)),
        Label::new(
            RichText::new(hint)
                .size(16.)
                .color(if feedback.is_some() && ready {
                    GOLD
                } else {
                    TEXT
                }),
        ),
    );
    button(
        ui,
        r.right() - 169.,
        r.top() + 30.,
        144.,
        "Cancel  ·  Esc",
        false,
    )
}

pub fn accuracy_view(
    ui: &mut Ui,
    r: Rect,
    test: &mut crate::accuracy::Accuracy,
    gaze: Option<Point>,
    ready: bool,
    live: bool,
    now: f64,
) -> bool {
    use crate::accuracy::{MARKS, MIN_READINGS};
    let c = r.center();
    let top = r.top() + 30.;
    let left = r.left() + 22.;
    let (source, color) = source_label(live);
    label(
        ui,
        left,
        top,
        294.,
        16.,
        color,
        format!("Gaze accuracy    /    {source}"),
    );
    if button(ui, r.right() - 162., top, 140., "Back  ·  Esc", false) {
        return true;
    }
    if !ready {
        label(
            ui,
            c.x - 234.,
            c.y,
            470.,
            16.,
            GOLD,
            "Focus the full-screen window on DP-2 or press Esc to go back.",
        );
        return false;
    }
    if test.target().is_none() {
        if test.correction.is_some() {
            if button(
                ui,
                r.right() - 475.,
                top,
                144.,
                if test.corrected {
                    "Show raw"
                } else {
                    "Show calibrated"
                },
                false,
            ) {
                test.corrected = !test.corrected;
            }
        } else {
            label(
                ui,
                r.right() - 475.,
                top,
                146.,
                14.,
                MUTED,
                "No calibration",
            );
        }
        if button(
            ui,
            r.right() - 316.,
            top,
            144.,
            if test.finished() {
                "Repeat check"
            } else {
                "Start check"
            },
            true,
        ) {
            test.start(now);
        }
        let gaze = displayed(test, gaze);
        let mode = if test.corrected { "Calibrated" } else { "Raw" };
        let value = if gaze.is_none() {
            "No gaze"
        } else if !gaze.is_some_and(on_screen) {
            "Off screen"
        } else {
            "On screen"
        };
        label(
            ui,
            left + 296.,
            top,
            215.,
            15.,
            MINT,
            format!("{mode}   ·   {value}"),
        );
    }
    let p = ui.painter();
    let active = test.target();
    for (i, mark) in MARKS.into_iter().enumerate() {
        let at = project(r, mark);
        let highlighted = active == Some(mark);
        let color = if highlighted {
            MINT
        } else if active.is_some() {
            EDGE
        } else {
            MUTED
        };
        let radius = if highlighted { 19. } else { 10. };
        p.circle_stroke(at, radius, Stroke::new(1.5, color));
        p.circle_filled(at, if highlighted { 4. } else { 2. }, color);
        if test.finished() {
            let text = test
                .error(i)
                .map_or_else(|| "No score".into(), |n| format!("{n:.0} px"));
            let dy = if mark[1] > 0.7 { -30. } else { 30. };
            p.text(
                at + vec2(0., dy),
                Align2::CENTER_CENTER,
                text,
                FontId::proportional(16.),
                TEXT,
            );
        }
    }
    let hint = if let Some(target) = active {
        let at = project(r, target);
        p.circle_filled(at, 30., MINT.gamma_multiply(0.08));
        let hint = if test.waiting(now) {
            "Waiting for gaze. Keep looking at the dot."
        } else {
            "Look at the highlighted target."
        };
        format!(
            "Target {} / 9    ·    {} readings (need {MIN_READINGS})    ·    {hint}",
            test.index.unwrap() + 1,
            test.readings()
        )
    } else {
        if let Some(pt) = displayed(test, gaze).filter(|pt| on_screen(*pt)) {
            let at = project(r, pt);
            for (radius, alpha) in [(37., 0.04), (32., 0.08), (27., 0.08)] {
                p.circle_filled(at, radius, MINT.gamma_multiply(alpha));
            }
            p.circle_stroke(at, 27., Stroke::new(2., MINT));
            p.circle_filled(at, 4., BG);
            p.circle_filled(at, 2.5, TEXT);
        }
        if test.finished() {
            test.mean().map_or_else(
                || {
                    "Incomplete check   ·   Too few readings at one or more targets. Try again."
                        .into()
                },
                |mean| {
                    format!(
                        "Mean error    {mean:.1} DP-2 px    ·    9 targets    ·    Lower is better"
                    )
                },
            )
        } else {
            "Look around freely. A nine-target check takes about 13–36 seconds.".into()
        }
    };
    ui.place(
        Rect::from_center_size(pos2(c.x, r.bottom() - 27.), vec2(r.width() - 40., 38.)),
        Label::new(RichText::new(hint).size(16.).color(TEXT)),
    );
    false
}

fn displayed(test: &crate::accuracy::Accuracy, raw: Option<Point>) -> Option<Point> {
    match test.correction {
        Some(fit) if test.corrected => raw.map(|p| fit.apply(p)),
        _ => raw,
    }
}
