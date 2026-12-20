//! Manual display setup. No effect on the device until the owner confirms.
use super::draw::{BG, GOLD, MINT, MUTED, TEXT, button, label};
use crate::alignment::Guides;
use eframe::egui::*;

pub enum Action {
    Wait,
    Cancel,
    Continue,
}

fn centered(ui: &mut Ui, y: f32, text: impl Into<String>, size: f32, color: Color32) {
    let r = ui.max_rect();
    ui.place(
        Rect::from_center_size(pos2(r.center().x, y), vec2(r.width() - 48., size * 2.)),
        Label::new(RichText::new(text).color(color).size(size)),
    );
}

pub fn show(
    ui: &mut Ui,
    guides: &mut Guides,
    ready: bool,
    live: bool,
    initial: bool,
    profile_unavailable: bool,
) -> Action {
    let r = ui.max_rect();
    let cx = r.center().x;
    let top = r.top() + 31.;
    label(
        ui,
        r.left() + 26.,
        top,
        248.,
        15.,
        MUTED,
        if live {
            "DP-2    ·    Setup"
        } else {
            "Simulation"
        },
    );
    if ui.input(|i| i.key_pressed(Key::Escape))
        || button(
            ui,
            r.right() - 176.,
            top,
            150.,
            if initial {
                "Exit  ·  Esc"
            } else {
                "Cancel  ·  Esc"
            },
            false,
        )
    {
        return Action::Cancel;
    }
    if !ready {
        let cy = r.center().y;
        let full = ui.input(|i| i.viewport().fullscreen == Some(true));
        let focused = ui.input(|i| i.focused);
        if !focused {
            centered(ui, cy, "Focus this window to align the guides.", 17., TEXT);
        } else if full {
            centered(
                ui,
                cy - 32.,
                "Alignment needs DP-2 (2560 × 1440).",
                18.,
                GOLD,
            );
            if button(ui, cx - 90., cy + 32., 180., "Return to window", false) {
                ui.ctx()
                    .send_viewport_cmd(ViewportCommand::Fullscreen(false));
            }
        } else {
            centered(
                ui,
                cy - 32.,
                if live {
                    "Move this window to DP-2 to align the guides."
                } else {
                    "Alignment needs a full-screen window."
                },
                17.,
                TEXT,
            );
            if button(ui, cx - 90., cy + 32., 180., "Enter full screen", true) {
                ui.ctx()
                    .send_viewport_cmd(ViewportCommand::Fullscreen(true));
            }
        }
        return Action::Wait;
    }
    if profile_unavailable {
        centered(
            ui,
            top + 38.,
            "Profile unavailable. You can still calibrate for this session.",
            15.,
            GOLD,
        );
    }
    let y = r.top() + (r.height() * 0.24).max(96.);
    centered(ui, y, "Align your eye tracker", 28., TEXT);
    centered(
        ui,
        y + 44.,
        "Drag each guide directly above the matching white mark on top of the tracker.",
        17.,
        TEXT,
    );
    centered(
        ui,
        y + 75.,
        "Click a guide or use Tab to select it. Adjust with the arrow keys. Hold Shift for larger steps.",
        15.,
        MUTED,
    );
    if button(ui, cx - 64., y + 126., 128., "Reset lines", false) {
        *guides = Guides::default();
    }
    let baseline = r.bottom() - (r.height() * 0.20).clamp(110., 240.);
    let handle_y = (baseline + r.bottom()) * 0.5;
    let mut guide_focused = false;
    for (i, name) in ["Left guide", "Right guide"].into_iter().enumerate() {
        let x = r.left() + r.width() * guides.position(i);
        let rect = Rect::from_min_max(pos2(x - 28., baseline - 28.), pos2(x + 28., r.bottom()));
        let response = ui
            .interact(
                rect,
                ui.scope_id().with(("alignment-line", i)),
                Sense::click_and_drag(),
            )
            .on_hover_cursor(CursorIcon::ResizeHorizontal);
        if response.clicked() || response.drag_started() {
            response.request_focus();
        }
        if response.has_focus() || response.clicked() {
            guide_focused = true;
            guides.selected = i;
            ui.memory_mut(|m| {
                m.set_focus_lock_filter(
                    response.id,
                    EventFilter {
                        horizontal_arrows: true,
                        ..Default::default()
                    },
                )
            });
        }
        if (response.dragged() || response.drag_stopped())
            && let Some(pos) = response.interact_pointer_pos()
        {
            guides.drag(i, (pos.x - r.left()) / r.width());
        }
        response.widget_info(|| {
            WidgetInfo::selected(
                Role::Button,
                true,
                response.has_focus(),
                format!("{name}, {} pixels", guides.pixels()[i]),
            )
        });
    }
    if guide_focused {
        ui.input_mut(|i| {
            for (key, sign) in [(Key::ArrowLeft, -1), (Key::ArrowRight, 1)] {
                if i.consume_key(Modifiers::SHIFT, key) {
                    guides.nudge(sign * 10);
                } else if i.consume_key(Modifiers::NONE, key) {
                    guides.nudge(sign);
                }
            }
        });
    }

    let xs = [0, 1].map(|i| r.left() + r.width() * guides.position(i));
    let p = ui.painter();
    let center = pos2((xs[0] + xs[1]) * 0.5, baseline);
    let body = Rect::from_center_size(center, vec2(r.width() * (285. / 597.), 40.));
    p.rect_filled(body, 20., Color32::from_rgb(24, 34, 46));
    p.rect_stroke(body, 20., Stroke::new(1.5, MUTED), StrokeKind::Inside);
    p.circle_filled(center, 12., BG);
    p.circle_stroke(center, 9., Stroke::new(1.5, MUTED));
    p.circle_filled(center, 4., MUTED);
    for side in [-1., 1.] {
        p.circle_filled(center + vec2(side * (body.width() / 2. - 22.), 0.), 10., BG);
    }
    for (i, x) in xs.into_iter().enumerate() {
        let selected = guide_focused && guides.selected == i;
        let col = if selected { MINT } else { TEXT };
        if selected {
            p.rect_stroke(
                Rect::from_center_size(pos2(x, handle_y), vec2(54., 36.)),
                9.,
                Stroke::new(1.5, MINT),
                StrokeKind::Inside,
            );
        }
        p.vline(x, baseline - 28. ..=baseline - 10., Stroke::new(3., col));
        let mut dash = baseline + 10.;
        while dash < r.bottom() - 14. {
            p.vline(x, dash..=(dash + 6.).min(r.bottom()), Stroke::new(1.5, col));
            dash += 12.;
        }
        p.vline(x, r.bottom() - 14. ..=r.bottom(), Stroke::new(2., col));
        for s in [-1., 1.] {
            let at = pos2(x + s * 19., handle_y);
            p.add(Shape::line(
                vec![at + vec2(-s * 9., -9.), at, at + vec2(-s * 9., 9.)],
                Stroke::new(3., col),
            ));
        }
    }
    if let Some(problem) = guides.problem() {
        centered(ui, y + 181., problem, 16., GOLD);
        return Action::Wait;
    }
    let dx = guides.offset_mm();
    let direction = if dx.abs() < 0.05 {
        "Centered".into()
    } else {
        format!(
            "{:.1} mm {} of center",
            dx.abs(),
            if dx < 0. { "left" } else { "right" }
        )
    };
    centered(
        ui,
        y + 176.,
        format!(
            "{direction}     ·     Marks {:.1} mm apart",
            guides.span_mm()
        ),
        16.,
        MUTED,
    );
    if button(ui, cx - 94., y + 229., 188., "Continue", true) {
        return Action::Continue;
    }
    Action::Wait
}
