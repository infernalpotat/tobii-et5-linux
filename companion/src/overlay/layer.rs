//! Dedicated DP-2 layer. No seat binding, keyboard focus, pointer region or reserved space.
use super::{
    Result,
    canvas::{Canvas, Pixel},
};
use crate::fit::Point;
use std::{
    io::ErrorKind,
    os::fd::AsFd,
    time::{Duration, Instant},
};
use wayland_client::{
    Connection, Dispatch, EventQueue, QueueHandle, WEnum,
    backend::WaylandError,
    delegate_noop,
    protocol::{
        wl_buffer, wl_compositor, wl_output, wl_region, wl_registry, wl_shm, wl_shm_pool,
        wl_surface,
    },
};
use wayland_protocols_wlr::layer_shell::v1::client::{
    zwlr_layer_shell_v1 as shell, zwlr_layer_surface_v1 as layer,
};

const LOST: &str = "Wayland overlay disconnected. Try again on DP-2.";
const SIZE: &str = "Overlay requires DP-2 at 2560 × 1440 in landscape.";
const DRAW: &str = "Overlay drawing failed. Close other apps and retry.";

fn valid_size([w, h]: Pixel) -> bool {
    (640..=2560).contains(&w) && (360..=1440).contains(&h) && (w * 9 - h * 16).abs() <= 32
}

struct Output {
    id: u32,
    proxy: wl_output::WlOutput,
    matched: bool,
    mode: Option<Pixel>,
    ready: bool,
}

#[derive(Default)]
struct State {
    expected: &'static str,
    outputs: Vec<Output>,
    compositor: Option<wl_compositor::WlCompositor>,
    shell: Option<shell::ZwlrLayerShellV1>,
    shm: Option<wl_shm::WlShm>,
    selected: Option<u32>,
    size: Option<Pixel>,
    busy: [bool; 2],
    closed: bool,
}

delegate_noop!(State: ignore wl_compositor::WlCompositor);
delegate_noop!(State: ignore wl_surface::WlSurface);
delegate_noop!(State: ignore wl_region::WlRegion);
delegate_noop!(State: ignore wl_shm::WlShm);
delegate_noop!(State: ignore wl_shm_pool::WlShmPool);
delegate_noop!(State: ignore shell::ZwlrLayerShellV1);

impl Dispatch<wl_registry::WlRegistry, ()> for State {
    fn event(
        s: &mut Self,
        reg: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _: &(),
        _: &Connection,
        q: &QueueHandle<Self>,
    ) {
        match event {
            wl_registry::Event::Global {
                name,
                interface,
                version,
            } => match interface.as_str() {
                "wl_compositor" => s.compositor = Some(reg.bind(name, 1, q, ())),
                "wl_shm" => s.shm = Some(reg.bind(name, 1, q, ())),
                "zwlr_layer_shell_v1" => s.shell = Some(reg.bind(name, 1, q, ())),
                "wl_output" if version >= 4 => s.outputs.push(Output {
                    id: name,
                    proxy: reg.bind(name, 4, q, name),
                    matched: false,
                    mode: None,
                    ready: false,
                }),
                _ => {}
            },
            wl_registry::Event::GlobalRemove { name } => {
                s.outputs.retain(|o| o.id != name);
                s.closed |= s.selected == Some(name);
            }
            _ => {}
        }
    }
}

impl Dispatch<wl_output::WlOutput, u32> for State {
    fn event(
        s: &mut Self,
        _: &wl_output::WlOutput,
        event: wl_output::Event,
        id: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let Some(out) = s.outputs.iter_mut().find(|o| o.id == *id) else {
            return;
        };
        match event {
            wl_output::Event::Name { name } => out.matched = name == s.expected,
            wl_output::Event::Mode {
                flags: WEnum::Value(mode),
                width,
                height,
                ..
            } if mode.contains(wl_output::Mode::Current) => out.mode = Some([width, height]),
            wl_output::Event::Done => {
                out.ready = true;
                if s.selected == Some(*id) && (!out.matched || out.mode != Some([2560, 1440])) {
                    s.closed = true;
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<layer::ZwlrLayerSurfaceV1, ()> for State {
    fn event(
        s: &mut Self,
        surface: &layer::ZwlrLayerSurfaceV1,
        event: layer::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            layer::Event::Configure {
                serial,
                width,
                height,
            } => {
                surface.ack_configure(serial);
                s.size = Some([width as i32, height as i32]);
            }
            layer::Event::Closed => s.closed = true,
            _ => {}
        }
    }
}

impl Dispatch<wl_buffer::WlBuffer, usize> for State {
    fn event(
        s: &mut Self,
        _: &wl_buffer::WlBuffer,
        event: wl_buffer::Event,
        index: &usize,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_buffer::Event::Release = event {
            s.busy[*index] = false;
        }
    }
}

struct Slot {
    canvas: Canvas,
    buffer: wl_buffer::WlBuffer,
    old: Option<Pixel>,
}

impl Slot {
    fn new(
        size: Pixel,
        live: bool,
        shm: &wl_shm::WlShm,
        q: &QueueHandle<State>,
        index: usize,
    ) -> Result<Self> {
        let [w, h] = size;
        let canvas = Canvas::new(size, live).map_err(|_| DRAW)?;
        let pool = shm.create_pool(canvas.file.as_fd(), w * h * 4, q, ());
        let buffer = pool.create_buffer(0, w, h, w * 4, wl_shm::Format::Argb8888, q, index);
        pool.destroy();
        Ok(Self {
            canvas,
            buffer,
            old: None,
        })
    }
}

pub(super) struct Window {
    queue: EventQueue<State>,
    state: State,
    surface: Option<wl_surface::WlSurface>,
    slots: Option<[Slot; 2]>,
    shown: Option<Pixel>,
    started: Instant,
    live: bool,
}

impl Window {
    pub(super) fn open(expected: &'static str, live: bool) -> Result<Self> {
        if std::env::var_os("WAYLAND_SOCKET").is_some() {
            return Err(LOST);
        }
        let conn =
            Connection::connect_to_env().map_err(|_| "Desktop bubble needs a Wayland session.")?;
        let queue = conn.new_event_queue();
        conn.display().get_registry(&queue.handle(), ());
        Ok(Self {
            queue,
            state: State {
                expected,
                ..Default::default()
            },
            surface: None,
            slots: None,
            shown: None,
            started: Instant::now(),
            live,
        })
    }

    fn configure(&mut self) -> Result<()> {
        let s = &mut self.state;
        let q = self.queue.handle();
        if self.started.elapsed() > Duration::from_secs(3) {
            return Err(if s.shell.is_none() {
                "Desktop does not support Wayland layer shell."
            } else {
                "Overlay could not find or configure DP-2."
            });
        }
        let (Some(comp), Some(shell), Some(shm), Some(out)) = (
            &s.compositor,
            &s.shell,
            &s.shm,
            s.outputs.iter().find(|o| o.matched && o.ready),
        ) else {
            return Ok(());
        };
        if out.mode != Some([2560, 1440]) {
            return Err(SIZE);
        }
        if self.surface.is_none() {
            let surface = comp.create_surface(&q, ());
            let role = shell.get_layer_surface(
                &surface,
                Some(&out.proxy),
                shell::Layer::Overlay,
                "et5-gaze".into(),
                &q,
                (),
            );
            role.set_size(0, 0);
            role.set_anchor(layer::Anchor::all());
            role.set_exclusive_zone(-1);
            role.set_keyboard_interactivity(layer::KeyboardInteractivity::None);
            let empty = comp.create_region(&q, ());
            surface.set_input_region(Some(&empty));
            empty.destroy();
            surface.commit();
            s.selected = Some(out.id);
            self.surface = Some(surface);
        }
        if let Some(size) = s.size {
            if !valid_size(size) {
                return Err(SIZE);
            }
            self.slots = Some([
                Slot::new(size, self.live, shm, &q, 0)?,
                Slot::new(size, self.live, shm, &q, 1)?,
            ]);
        }
        Ok(())
    }

    pub(super) fn update(&mut self, gaze: Option<Point>) -> Result<()> {
        // One reader on a dedicated connection. Never wait for a round trip on shutdown.
        if let Some(read) = self.queue.prepare_read() {
            match read.read() {
                Ok(_) => {}
                Err(WaylandError::Io(e)) if e.kind() == ErrorKind::WouldBlock => {}
                Err(_) => return Err(LOST),
            }
        }
        self.queue
            .dispatch_pending(&mut self.state)
            .map_err(|_| LOST)?;
        if self.state.closed {
            return Err(LOST);
        }
        if self.slots.is_none() {
            self.configure()?;
        }
        if let (Some(surface), Some(slots)) = (&self.surface, &mut self.slots) {
            if self.state.size != Some(slots[0].canvas.size) {
                return Err("Display changed. Restart the desktop bubble.");
            }
            let next = gaze.map(|p| slots[0].canvas.project(p));
            if next != self.shown
                && let Some(i) = self.state.busy.iter().position(|b| !b)
            {
                let slot = &mut slots[i];
                // Slot contents and the currently visible surface can have different old positions.
                if let Some(old) = slot.old {
                    slot.canvas.paint(old, true).map_err(|_| DRAW)?;
                }
                if let Some(point) = next {
                    slot.canvas.paint(point, false).map_err(|_| DRAW)?;
                }
                surface.attach(Some(&slot.buffer), 0, 0);
                for [x, y] in [self.shown, next].into_iter().flatten() {
                    surface.damage(x - 39, y - 39, 79, 79);
                }
                surface.commit();
                self.state.busy[i] = true;
                slot.old = next;
                self.shown = next;
            }
        }
        self.queue.flush().map_err(|_| LOST)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlay_dimensions_and_optional_kwin_session() {
        assert!(valid_size([2560, 1440]));
        assert!(valid_size([2133, 1200]));
        assert!(!valid_size([0, 0]));
        assert!(!valid_size([1440, 2560]));
        assert!(!valid_size([i32::MAX, i32::MAX]));
        if std::env::var_os("ET5_VIRTUAL_KWIN").is_some() {
            assert_eq!(std::env::var("WAYLAND_DISPLAY").unwrap(), "et5-test");
            virtual_kwin_overlay();
        }
    }

    fn virtual_kwin_overlay() {
        use crate::{overlay::Overlay, source::Feed};
        use std::sync::Arc;
        let mut window = Window::open("Virtual-0", false).unwrap();
        let until = Instant::now() + Duration::from_secs(5);
        for p in [
            Some([0.5, 0.5]),
            Some([0.9, 0.1]),
            Some([0., 0.]),
            Some([1., 1.]),
            None,
            Some([0.3, 0.7]),
        ] {
            loop {
                window.update(p).unwrap();
                assert!(Instant::now() < until, "no buffer release or configure");
                std::thread::sleep(Duration::from_millis(16));
                if let Some(slots) = window.slots.as_ref()
                    && window.shown == p.map(|pt| slots[0].canvas.project(pt))
                {
                    break;
                }
            }
        }
        window.update(None).unwrap();
        assert!(!window.state.closed);
        window.state.size = Some([1920, 1080]);
        assert!(window.update(None).is_err());
        window.state.closed = true;
        assert_eq!(window.update(None), Err(LOST));
        drop(window);
        let mut wrong = Window::open("DP-2", false).unwrap();
        for _ in 0..30 {
            wrong.update(Some([0.5, 0.5])).unwrap();
            assert!(wrong.surface.is_none());
            std::thread::sleep(Duration::from_millis(8));
        }
        wrong.started -= Duration::from_secs(4);
        assert!(wrong.update(None).is_err());
        drop(wrong);

        let mut demo = Overlay::spawn("Virtual-0", None, Instant::now(), None).unwrap();
        std::thread::sleep(Duration::from_millis(220));
        assert!(!demo.finished());
        demo.stop().unwrap();
        assert!(demo.finished());

        // An older live feed must keep rendering until an explicit stop or worker exit.
        for done in [false, true] {
            let feed = Arc::new(Feed::default());
            let mut overlay = Overlay::spawn(
                "Virtual-0",
                Some(feed.clone()),
                Instant::now() - Duration::from_secs(3600),
                None,
            )
            .unwrap();
            std::thread::sleep(Duration::from_millis(150));
            assert!(!overlay.finished());
            let signal = if done { &feed.done } else { &feed.stop };
            signal.store(true, std::sync::atomic::Ordering::Release);
            let until = Instant::now() + Duration::from_secs(1);
            while !overlay.finished() {
                assert!(Instant::now() < until);
                std::thread::sleep(Duration::from_millis(5));
            }
            overlay.stop().unwrap();
        }
    }
}
