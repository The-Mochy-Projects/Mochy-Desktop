// the setup window itself, one fixed size on every system, with its own small event loop

use super::screens::{Screens, Start};
use super::{begin_scene, unit_for, WIDTH, WINDOW_HEIGHT, WINDOW_WIDTH};
use crate::gfx::{Color, Gpu, GpuPrefs, Rect, Renderer, Scene, TextSystem};
use crate::ui::{icon, id, row, El, Id, Ui};
use crate::widgets::{bounce, hover};
use crate::{configure_surface, diag, instance, surface_config, window_attributes};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalPosition, PhysicalSize};
use winit::event::{ElementState, Ime, KeyEvent, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{Key, ModifiersState, NamedKey};
use winit::window::{Window, WindowButtons, WindowId};

// the most of the screen it may take before it shrinks
const SCREEN_SHARE: f32 = 0.88;

// once only the dots still move, a frame this often is plenty
const RESTING_FRAME: Duration = Duration::from_millis(33);

// the strip along the top that drags the window
const DRAG_STRIP: f32 = 68.0;

// shows setup until it's closed or has opened the app, holding the lock so a second start only brings this window forward
pub(super) fn run(gpu_prefs: GpuPrefs, mut instance: Option<instance::Guard>, start: Start) -> Result<(), String> {
    let failed = |e: winit::error::EventLoopError| format!("The setup window closed unexpectedly ({e}).");
    let event_loop = EventLoop::with_user_event().build().map_err(failed)?;
    let proxy = Arc::new(Mutex::new(event_loop.create_proxy()));
    let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
        if let Ok(proxy) = proxy.lock() {
            let _ = proxy.send_event(());
        }
    });
    let raised = Arc::new(AtomicBool::new(false));
    if let Some(guard) = instance.as_mut() {
        let (raised, wake) = (raised.clone(), wake.clone());
        guard.listen(move |_| {
            raised.store(true, Ordering::Release);
            wake();
        });
    }
    let mut app = SetupApp { gpu_prefs, start, instance, wake, raised, handover: None, running: None };
    event_loop.run_app(&mut app).map_err(failed)
}

struct SetupApp {
    gpu_prefs: GpuPrefs,
    start: Start,
    instance: Option<instance::Guard>,
    wake: Arc<dyn Fn() + Send + Sync>,
    // mochy was started again while this is open
    raised: Arc<AtomicBool>,
    // the installed copy is opening, and this hears whether it did
    handover: Option<Receiver<bool>>,
    running: Option<Running>,
}

struct Running {
    window: Arc<Window>,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    gpu: Gpu,
    renderer: Renderer,
    text: TextSystem,
    scene: Scene,
    ui: Ui,
    screens: Screens,
    modifiers: ModifiersState,
    // a field has the keyboard
    typing: bool,
    // the clock starts with the first frame, so a slow graphics card doesn't eat into the loading screen
    started: Option<Instant>,
    last_frame: Instant,
    next_frame: Option<Instant>,
    hidden: bool,
    closing: bool,
}

impl ApplicationHandler for SetupApp {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.running.is_some() {
            return;
        }
        match Running::open(event_loop, &self.gpu_prefs, self.wake.clone(), self.start) {
            Ok(r) => self.running = Some(r),
            Err(e) => {
                diag::fatal(&e);
                event_loop.exit();
            }
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        let Some(r) = self.running.as_mut().filter(|r| r.window.id() == id) else { return };
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Resized(size) => r.resize(size),
            WindowEvent::ScaleFactorChanged { .. } => r.resize(r.window.inner_size()),
            WindowEvent::Occluded(hidden) => {
                r.hidden = hidden;
                r.window.request_redraw();
            }
            WindowEvent::CursorMoved { position, .. } => {
                let unit = r.unit();
                r.ui.input.moved(position.x as f32 / unit, position.y as f32 / unit);
            }
            WindowEvent::CursorLeft { .. } => r.ui.input.left(),
            WindowEvent::MouseWheel { delta, .. } => r.scroll(delta),
            WindowEvent::DroppedFile(path) => {
                r.screens.drop_file(path);
                r.window.request_redraw();
            }
            // letters put together from several keys, like korean ones, arrive once they're whole
            WindowEvent::Ime(Ime::Commit(letters)) => {
                r.ui.input.typed.push_str(&letters);
                r.window.request_redraw();
            }
            WindowEvent::ModifiersChanged(modifiers) => r.modifiers = modifiers.state(),
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => r.key(&event),
            WindowEvent::MouseInput { state, button: MouseButton::Left, .. } => r.press(state == ElementState::Pressed),
            WindowEvent::RedrawRequested => {
                r.frame();
                if r.closing {
                    event_loop.exit();
                } else if r.screens.is_handing_over() && self.handover.is_none() {
                    self.hand_over();
                }
            }
            _ => {}
        }
    }

    // the phone search heard something, fonts landed, or mochy was started a second time
    fn user_event(&mut self, event_loop: &ActiveEventLoop, _event: ()) {
        let Some(r) = &mut self.running else { return };
        match self.handover.as_ref().and_then(|rx| rx.try_recv().ok()) {
            Some(true) => return event_loop.exit(),
            Some(false) => {
                self.handover = None;
                r.screens.opening_failed();
            }
            None => {}
        }
        if self.raised.swap(false, Ordering::AcqRel) {
            r.window.set_minimized(false);
            r.window.focus_window();
        }
        r.window.request_redraw();
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        let Some(r) = &self.running else { return };
        if r.hidden {
            event_loop.set_control_flow(ControlFlow::Wait);
            return;
        }
        match r.next_frame.filter(|at| *at > Instant::now()) {
            Some(at) => event_loop.set_control_flow(ControlFlow::WaitUntil(at)),
            None => {
                event_loop.set_control_flow(ControlFlow::Wait);
                r.window.request_redraw();
            }
        }
    }
}

impl SetupApp {
    // the installed copy opens in this window's place, and this one stays up until that's there so the screen is never empty
    fn hand_over(&mut self) {
        let Some(r) = &self.running else { return };
        let (tx, rx) = mpsc::channel();
        self.handover = Some(rx);
        let at = r.window.outer_position().unwrap_or_default();
        let flag = format!("{}{},{}", super::INSTALLED_FLAG, at.x, at.y);
        let opened = r.screens.program().ok_or(std::io::ErrorKind::NotFound.into()).and_then(|program| crate::system::open_copy(program, &["--setup", &flag]));
        match opened {
            Ok(mut child) => {
                // it can't start before this copy lets go of the library
                self.instance = None;
                let wake = self.wake.clone();
                std::thread::spawn(move || {
                    wait_until_open(&child);
                    // one that already closed again never got its window up
                    let _ = tx.send(!matches!(child.try_wait(), Ok(Some(_))));
                    wake();
                });
            }
            Err(e) => {
                diag::log(&format!("couldn't open the installed copy ({e})"));
                let _ = tx.send(false);
                (self.wake)();
            }
        }
    }
}

// only windows installs from here, so nothing is ever waited for elsewhere
fn wait_until_open(_child: &std::process::Child) {
    #[cfg(windows)]
    super::windows::wait_until_open(_child);
}

impl Running {
    fn open(event_loop: &ActiveEventLoop, gpu_prefs: &GpuPrefs, wake: Arc<dyn Fn() + Send + Sync>, start: Start) -> Result<Self, String> {
        let window = open_window(event_loop, start)?;
        let (gpu, surface) = Gpu::open_window(window.clone(), event_loop.owned_display_handle(), gpu_prefs, Arc::new(diag::log))?;
        let config = surface_config(&surface, &gpu, window.inner_size())?;
        configure_surface(&surface, &gpu.device, &config);
        let text = TextSystem::new_fast(wake.clone());
        let mut renderer = Renderer::new(&gpu, &text);
        let screens = Screens::new(&gpu, &mut renderer, unit_for(config.width, config.height), wake, start)?;
        Ok(Self {
            window,
            surface,
            config,
            gpu,
            renderer,
            text,
            scene: Scene::new(),
            ui: Ui::new(),
            screens,
            modifiers: ModifiersState::empty(),
            typing: false,
            started: None,
            last_frame: Instant::now(),
            next_frame: None,
            hidden: false,
            closing: false,
        })
    }

    // how many screen pixels one design unit covers
    fn unit(&self) -> f32 {
        unit_for(self.config.width, self.config.height)
    }

    fn resize(&mut self, size: PhysicalSize<u32>) {
        self.hidden = size.width == 0 || size.height == 0;
        if self.hidden {
            return;
        }
        self.config.width = size.width;
        self.config.height = size.height;
        configure_surface(&self.surface, &self.gpu.device, &self.config);
        self.window.request_redraw();
    }

    // the top strip moves the window, except where a button sits
    fn press(&mut self, down: bool) {
        let on_strip = self.ui.input.pointer.is_some_and(|(x, y)| y < DRAG_STRIP && !self.ui.over_interactive_at(x, y) && !self.screens.has_button_at(x, y));
        if down && on_strip {
            let _ = self.window.drag_window();
        } else {
            self.ui.pointer_button(down);
        }
    }

    // the wheel moves by the same amount as in the app, which measures in bigger units
    fn scroll(&mut self, delta: MouseScrollDelta) {
        let (x, y, is_direct, _) = crate::map_scroll_delta(delta, self.window.scale_factor(), cfg!(target_os = "linux"));
        let zoom = WIDTH / WINDOW_WIDTH;
        self.ui.input.scrolled(x * zoom, y * zoom, is_direct);
        self.window.request_redraw();
    }

    // while nothing is being typed, space and the right arrow turn the page like enter does
    fn key(&mut self, event: &KeyEvent) {
        // some keyboards type their extra letters with ctrl and alt together, which is no shortcut
        let command = if cfg!(target_os = "macos") { self.modifiers.super_key() } else { self.modifiers.control_key() && !self.modifiers.alt_key() };
        let is_typing = self.ui.has_focus();
        let input = &mut self.ui.input;
        match &event.logical_key {
            Key::Named(NamedKey::Backspace) => input.backspace = true,
            Key::Named(NamedKey::Escape) => input.escape = true,
            Key::Named(NamedKey::Enter) => input.enter |= !event.repeat,
            Key::Named(NamedKey::Space | NamedKey::ArrowRight) if !is_typing => input.enter |= !event.repeat,
            Key::Character(c) if command => match c.to_lowercase().as_str() {
                "v" => input.paste = true,
                "a" => input.select_all = true,
                "c" => input.copy = true,
                "x" => input.cut = true,
                _ => {}
            },
            _ if !command => {
                let letters = event.text.as_deref().unwrap_or_default();
                input.typed.extend(letters.chars().filter(|c| !c.is_control()));
            }
            _ => {}
        }
        self.window.request_redraw();
    }

    // the system only puts letters together while something can be typed into
    fn sync_typing(&mut self) {
        let is_typing = self.ui.has_focus();
        if std::mem::replace(&mut self.typing, is_typing) != is_typing {
            self.window.set_ime_allowed(is_typing);
        }
    }

    // setup is done, so it's written down and the app takes over
    fn open_app(&mut self) {
        if let Err(e) = mochy_core::profiles::mark_set_up() {
            diag::log(&format!("couldn't note that setup is done ({e})"));
        }
        self.screens.let_go();
        let opened = match self.screens.program() {
            Some(program) => crate::system::open_copy(program, &[]).map(|_| ()),
            None => crate::system::reopen(&[]),
        };
        match opened {
            Ok(()) => self.closing = true,
            Err(e) => {
                diag::log(&format!("couldn't open mochy after setup ({e})"));
                self.screens.opening_failed();
            }
        }
    }

    fn frame(&mut self) {
        #[cfg(target_os = "macos")]
        objc2::rc::autoreleasepool(|_| self.frame_inner());
        #[cfg(not(target_os = "macos"))]
        self.frame_inner();
    }

    fn frame_inner(&mut self) {
        let frame = match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(t) | wgpu::CurrentSurfaceTexture::Suboptimal(t) => t,
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                configure_surface(&self.surface, &self.gpu.device, &self.config);
                return;
            }
            // nothing to draw into right now, so it looks again shortly instead of spinning
            _ => {
                self.next_frame = Some(Instant::now() + RESTING_FRAME);
                return;
            }
        };
        let now = Instant::now();
        let dt = (now - self.last_frame).as_secs_f32().min(0.1);
        self.last_frame = now;
        let time = (now - *self.started.get_or_insert(now)).as_secs_f32();

        self.text.poll_fonts();
        self.screens.pump(&self.gpu, &mut self.renderer, time);
        let (pw, ph) = (self.config.width, self.config.height);
        begin_scene(&mut self.scene, pw, ph);
        self.ui.begin(time, dt);
        self.screens.draw(&mut self.ui, &mut self.scene, &mut self.text, time);
        self.window_buttons();
        let ui_moving = self.ui.end();
        self.sync_typing();

        let view = frame.texture.create_view(&wgpu::TextureViewDescriptor::default());
        let target = Some((&view, self.config.format, self.config.color_space));
        self.renderer.render(&self.gpu, &mut self.scene, &mut self.text, pw, ph, target);
        drop(view);
        self.window.pre_present_notify();
        self.gpu.queue.present(frame);
        let _ = self.gpu.device.poll(wgpu::PollType::Poll);
        self.next_frame = (self.screens.settled(time) && !ui_moving).then(|| now + RESTING_FRAME);
        self.closing |= self.screens.finished;
        if self.screens.is_over(time) && !self.closing {
            self.open_app();
        }
    }

    // windows and linux draw their own minimise and close, the mac has its traffic lights
    fn window_buttons(&mut self) {
        if cfg!(target_os = "macos") {
            return;
        }
        let (minimise, close) = (id("setup-min"), id("setup-close"));
        if self.ui.clicked(minimise) {
            self.window.set_minimized(true);
        }
        self.closing = self.ui.clicked(close);
        let bar = row().gap(8.0).child(window_button(&mut self.ui, minimise, "winMin")).child(window_button(&mut self.ui, close, "winClose"));
        let at = Rect::new(self.scene.width() - 112.0, 24.0, 88.0, 40.0);
        self.ui.render(&mut self.scene, &mut self.text, bar, at);
    }
}

fn window_button<'a>(ui: &mut Ui, me: Id, glyph: &'static str) -> El<'a> {
    let lit = hover(ui, me);
    let press = bounce(ui, me, 1.0, 0.88);
    row()
        .id(me)
        .size(40.0, 40.0)
        .radius(20.0)
        .center()
        .bg(Color::WHITE.with_alpha(0.10 * lit))
        .scale(press)
        .child(icon(glyph, 17.0, Color::WHITE.with_alpha(0.55 + 0.45 * lit)))
}

// opens the window in the middle of the screen or where the setup file's was, smaller on screens it wouldn't fit
fn open_window(event_loop: &ActiveEventLoop, start: Start) -> Result<Arc<Window>, String> {
    let monitor = event_loop.primary_monitor().or_else(|| event_loop.available_monitors().next());
    let screen = monitor.as_ref().map(|m| m.size().to_logical::<f32>(m.scale_factor()));
    let shrink = screen.map_or(1.0, |s| (s.width * SCREEN_SHARE / WINDOW_WIDTH).min(s.height * SCREEN_SHARE / WINDOW_HEIGHT).min(1.0));
    let size = LogicalSize::new(WINDOW_WIDTH * shrink, WINDOW_HEIGHT * shrink);
    let attrs = window_attributes()
        .with_title(if start == Start::Removal { "Remove Mochy" } else { "Set up Mochy" })
        .with_inner_size(size)
        .with_min_inner_size(size)
        .with_max_inner_size(size)
        .with_resizable(false)
        .with_enabled_buttons(WindowButtons::CLOSE | WindowButtons::MINIMIZE);
    let window = Arc::new(event_loop.create_window(attrs).map_err(|e| format!("Couldn't open the setup window ({e})."))?);
    if let Start::Installed { at } = start {
        window.set_outer_position(PhysicalPosition::new(at.0, at.1));
    } else if let Some(m) = monitor {
        let (at, full, own) = (m.position(), m.size(), window.outer_size());
        let middle = |start: i32, whole: u32, part: u32| start + (whole as i32 - part as i32) / 2;
        window.set_outer_position(PhysicalPosition::new(middle(at.x, full.width, own.width), middle(at.y, full.height, own.height)));
    }
    #[cfg(target_os = "macos")]
    crate::style_macos_window(&window);
    Ok(window)
}
