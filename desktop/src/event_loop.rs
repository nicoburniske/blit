use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use blit::{
    FrameInfo, LogicalPoint, Size, Tree,
    input::{Input, Key, KeyInput, Modifiers, MouseButton, ScrollPhase},
};
use blit_executor::LocalExecutor;
use blit_profile::StageId;
use winit::{
    application::ApplicationHandler,
    dpi::{PhysicalPosition, PhysicalSize},
    event::{ElementState, Ime, MouseButton as WinitMouseButton, MouseScrollDelta, TouchPhase, WindowEvent},
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy as WinitEventLoopProxy},
    keyboard::{Key as WindowKey, NamedKey},
    platform::pump_events::{EventLoopExtPumpEvents, PumpStatus},
    window::{Window, WindowAttributes, WindowId},
};

use crate::{Application, Config, EventLoopProxy, GraphicsBackend, RunError, clipboard::Clipboard};

pub enum Event<T> {
    Input(T),
    TasksReady,
    Paste(String),
}

pub fn run<A>(config: Config<A::Context>) -> Result<(), RunError>
where
    A: Application,
{
    let Session {
        event_loop, mut runner, ..
    } = Session::<A>::new(config)?;
    event_loop.run_app(&mut runner)?;
    runner.error.map_or(Ok(()), Err)
}

/// owns the desktop event loop and application
pub struct Session<A: Application> {
    event_loop: EventLoop<Event<A::Input>>,
    runner: Runner<A>,
    active: bool,
}

impl<A: Application> Session<A> {
    pub fn new(config: Config<A::Context>) -> Result<Self, RunError> {
        let Config { window, mut context } = config;
        let desktop = context.as_mut();
        let stages = Stages {
            build: desktop.profiler.register("build"),
            layout: desktop.profiler.register("layout"),
            paint: desktop.profiler.register("paint"),
        };
        desktop.graphics.register_profiler(&mut desktop.profiler);
        let event_loop = EventLoop::<Event<A::Input>>::with_user_event().build()?;
        let runner = Runner {
            state: Some(State::Pending(Box::new(Pending {
                window,
                context,
                stages,
                input: EventLoopProxy {
                    inner: event_loop.create_proxy(),
                },
            }))),
            inputs: Vec::new(),
            cursor: None,
            modifiers: Modifiers::NONE,
            started_at: Instant::now(),
            error: None,
        };
        Ok(Self {
            event_loop,
            runner,
            active: true,
        })
    }

    /// waits for and handles one event loop iteration
    /// returns false when the application exits
    pub fn pump(&mut self, timeout: Option<Duration>) -> Result<bool, RunError> {
        if !self.active {
            return Ok(false);
        }
        let status = self.event_loop.pump_app_events(timeout, &mut self.runner);
        if let Some(error) = self.runner.error.take() {
            self.active = false;
            return Err(error);
        }
        self.active = matches!(status, PumpStatus::Continue);
        Ok(self.active)
    }
}

struct Runner<A: Application> {
    state: Option<State<A>>,
    inputs: Vec<Input<f32>>,
    cursor: Option<PhysicalPosition<f64>>,
    modifiers: Modifiers,
    started_at: Instant,
    error: Option<RunError>,
}

enum State<A: Application> {
    Pending(Box<Pending<A>>),
    Active(Box<Active<A>>),
}

struct Pending<A: Application> {
    window: WindowAttributes,
    context: A::Context,
    stages: Stages,
    input: EventLoopProxy<A::Input>,
}

struct Active<A: Application> {
    app: A,
    executor: LocalExecutor<A>,
    context: A::Context,
    stages: Stages,
    tree: Tree<A::Context>,
    proxy: WinitEventLoopProxy<Event<A::Input>>,
    window: Arc<Window>,
    ui_scale: f32,
    render_deferred: bool,
    occluded: bool,
    suspended: bool,
}

#[derive(Clone, Copy)]
struct Stages {
    build: StageId,
    layout: StageId,
    paint: StageId,
}

impl<A: Application> Active<A> {
    fn scale(&self) -> f32 {
        self.window.scale_factor() as f32 * self.ui_scale
    }

    fn resize(&mut self, size: PhysicalSize<u32>) -> Result<(), RunError> {
        self.context.as_mut().graphics.resize(size)?;
        self.render_deferred = self.occluded || size.width == 0 || size.height == 0;
        if !self.render_deferred {
            self.tree.request_frame();
            self.window.request_redraw();
        }
        Ok(())
    }
}

impl<A: Application> Runner<A> {
    fn fail(&mut self, event_loop: &ActiveEventLoop, error: impl Into<RunError>) {
        self.error = Some(error.into());
        event_loop.exit();
    }

    fn push_text(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        if let Some(Input::Text(pending)) = self.inputs.last_mut() {
            pending.push_str(text);
        } else {
            self.inputs.push(Input::Text(text.into()));
        }
    }

    fn push_input(&mut self, input: Input<f32>) {
        if let Input::MouseMove { position, modifiers } = input
            && let Some(Input::MouseMove {
                position: pending,
                modifiers: pending_modifiers,
            }) = self.inputs.last_mut()
        {
            *pending = position;
            *pending_modifiers = modifiers;
        } else if let Input::Scroll {
            position,
            delta,
            modifiers,
            continuous,
            phase,
        } = input
            && let Some(Input::Scroll {
                position: pending_position,
                delta: pending_delta,
                modifiers: pending_modifiers,
                continuous: pending_continuous,
                phase: pending_phase,
            }) = self.inputs.last_mut()
            && *pending_modifiers == modifiers
            && *pending_continuous == continuous
            && *pending_phase == phase
        {
            *pending_position = position;
            *pending_delta = LogicalPoint::new(pending_delta.x + delta.x, pending_delta.y + delta.y);
        } else {
            self.inputs.push(input);
        }
    }

    fn cancel_inputs(&mut self) {
        self.modifiers = Modifiers::NONE;
        self.inputs.push(Input::Cancel);
    }

    fn redraw(&mut self, event_loop: &ActiveEventLoop) {
        let Some(State::Active(active)) = &mut self.state else {
            return;
        };
        let size = active.window.inner_size();
        let can_render = !active.suspended && !active.occluded && size.width > 0 && size.height > 0;
        if !can_render && !active.context.as_mut().quit {
            active.render_deferred = true;
            return;
        }
        let time = self.started_at.elapsed();
        let timer_due = active
            .tree
            .next_timer_deadline()
            .is_some_and(|deadline| time >= deadline);
        if self.inputs.is_empty()
            && !active.tree.has_pending_redraw()
            && !timer_due
            && active.context.as_mut().pending_paste.is_none()
            && !active.context.as_mut().quit
        {
            return;
        }
        let scale = active.scale();
        let info = FrameInfo::new(Size::new(size.width as f32 / scale, size.height as f32 / scale));
        let no_input = self.inputs.is_empty().then_some(Input::None);
        let stages = active.stages;
        {
            let desktop = active.context.as_mut();
            desktop.profiler.begin_frame(time);
            desktop.graphics.reset_frame();
        }
        for input in self.inputs.drain(..).chain(no_input) {
            active
                .tree
                .build(&mut active.context, info, time, input, |ui: blit::Ui<'_, A::Context>| {
                    active.app.build(ui)
                });
            let desktop = active.context.as_mut();
            desktop.pending_paste = None;
            desktop.profiler.mark(stages.build, || self.started_at.elapsed());
            if desktop.quit {
                desktop.profiler.cancel_frame();
                event_loop.exit();
                return;
            }
            active.tree.layout(&mut active.context);
            active
                .context
                .as_mut()
                .profiler
                .mark(stages.layout, || self.started_at.elapsed());
        }
        {
            let desktop = active.context.as_mut();
            if std::mem::take(&mut desktop.paste_requested)
                && let Some(clipboard) = &desktop.clipboard
            {
                clipboard.request_paste(active.proxy.clone());
            }
        }
        if !can_render {
            active.context.as_mut().profiler.cancel_frame();
            active.tree.request_frame();
            active.render_deferred = true;
            return;
        }
        active.tree.paint(
            &mut active.context,
            |cx, area, radius| cx.as_mut().graphics.push_clip(area, radius),
            |cx| cx.as_mut().graphics.pop_clip(),
        );
        let desktop = active.context.as_mut();
        desktop.profiler.mark(stages.paint, || self.started_at.elapsed());
        let presented = match desktop.graphics.render(&mut desktop.profiler, self.started_at) {
            Ok(presented) => presented,
            Err(error) => {
                desktop.profiler.cancel_frame();
                return self.fail(event_loop, error);
            }
        };
        if presented {
            desktop.profiler.finish_frame();
        } else {
            desktop.profiler.cancel_frame();
        }
        active.render_deferred = !presented;
        if !presented {
            active.tree.request_frame();
        }
    }
}

impl<A: Application> ApplicationHandler<Event<A::Input>> for Runner<A> {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        let Pending {
            window,
            mut context,
            stages,
            input,
        } = match self.state.take() {
            Some(State::Pending(pending)) => *pending,
            Some(State::Active(mut active)) => {
                if let Err(error) = active.context.as_mut().graphics.resume(active.window.clone()) {
                    return self.fail(event_loop, error);
                }
                active.suspended = false;
                let size = active.window.inner_size();
                if let Err(error) = active.resize(size) {
                    return self.fail(event_loop, error);
                }
                self.state = Some(State::Active(active));
                return;
            }
            None => return,
        };
        let window = match event_loop.create_window(window) {
            Ok(window) => Arc::new(window),
            Err(error) => return self.fail(event_loop, error),
        };
        let size = window.inner_size();
        {
            let desktop = context.as_mut();
            if let Err(error) = desktop.graphics.resume(window.clone()) {
                return self.fail(event_loop, error);
            }
            desktop.graphics.set_scale(window.scale_factor() as f32);
            desktop.clipboard = Clipboard::new(window.clone());
            desktop.window = Some(window.clone());
        }
        let tree = Tree::default();
        let proxy = input.inner.clone();
        let wake = proxy.clone();
        let executor = LocalExecutor::new(move || {
            let _ = wake.send_event(Event::TasksReady);
        });
        let root = executor.root();
        let app = A::new(input, root, &mut context);
        let mut active = Box::new(Active {
            app,
            executor,
            context,
            stages,
            tree,
            proxy,
            window,
            ui_scale: 1.0,
            render_deferred: false,
            occluded: false,
            suspended: false,
        });
        if let Err(error) = active.resize(size) {
            return self.fail(event_loop, error);
        }
        self.state = Some(State::Active(active));
    }

    fn suspended(&mut self, _: &ActiveEventLoop) {
        if let Some(State::Active(active)) = &mut self.state {
            active.context.as_mut().graphics.suspend();
            active.suspended = true;
            active.render_deferred = true;
            self.cancel_inputs();
        }
    }

    fn user_event(&mut self, _: &ActiveEventLoop, event: Event<A::Input>) {
        let Some(State::Active(active)) = &mut self.state else {
            return;
        };
        let request_frame = match event {
            Event::Input(input) => {
                active.app.input(input);
                true
            }
            Event::TasksReady => active.executor.run_ready(&mut active.app),
            Event::Paste(text) => {
                active.context.as_mut().pending_paste = Some(text);
                true
            }
        };
        if request_frame {
            active.tree.request_frame();
            active.window.request_redraw();
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, window_id: WindowId, event: WindowEvent) {
        let Some(State::Active(active)) = &mut self.state else {
            return;
        };
        if active.window.id() != window_id {
            return;
        }
        match event {
            WindowEvent::CloseRequested => {
                active.context.as_mut().quit = true;
                active.tree.request_frame();
                let size = active.window.inner_size();
                if active.suspended || active.occluded || size.width == 0 || size.height == 0 {
                    self.redraw(event_loop);
                } else {
                    active.window.request_redraw();
                }
            }
            WindowEvent::Resized(size) => {
                if let Err(error) = active.resize(size) {
                    self.fail(event_loop, error);
                }
            }
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                active
                    .context
                    .as_mut()
                    .graphics
                    .set_scale(scale_factor as f32 * active.ui_scale);
                if let Err(error) = active.resize(active.window.inner_size()) {
                    self.fail(event_loop, error);
                }
            }
            WindowEvent::Occluded(false) => {
                active.occluded = false;
                if let Err(error) = active.resize(active.window.inner_size()) {
                    self.fail(event_loop, error);
                }
            }
            WindowEvent::Occluded(true) => {
                active.occluded = true;
                active.render_deferred = true;
                self.cancel_inputs();
            }
            WindowEvent::RedrawRequested => self.redraw(event_loop),
            WindowEvent::ModifiersChanged(state) => {
                let state = state.state();
                self.modifiers = Modifiers::new(
                    state.shift_key(),
                    state.control_key(),
                    state.alt_key(),
                    state.super_key(),
                );
            }
            WindowEvent::CursorMoved { position, .. } => {
                active.window.request_redraw();
                self.cursor = Some(position);
                let position = logical_position(position, active.scale());
                self.push_input(Input::MouseMove {
                    position,
                    modifiers: self.modifiers,
                });
            }
            WindowEvent::CursorLeft { .. } => {
                active.window.request_redraw();
                self.inputs.push(Input::MouseLeave);
            }
            WindowEvent::Focused(false) => {
                active.window.request_redraw();
                self.cancel_inputs();
            }
            WindowEvent::MouseInput { state, button, .. } => {
                if let Some(position) = self.cursor {
                    let position = logical_position(position, active.scale());
                    let button = match button {
                        WinitMouseButton::Left => MouseButton::Primary,
                        WinitMouseButton::Right => MouseButton::Secondary,
                        WinitMouseButton::Middle => MouseButton::Middle,
                        WinitMouseButton::Back => MouseButton::Back,
                        WinitMouseButton::Forward => MouseButton::Forward,
                        WinitMouseButton::Other(button) => MouseButton::Other(button),
                    };
                    active.window.request_redraw();
                    self.push_input(if state == ElementState::Pressed {
                        Input::MouseDown {
                            position,
                            button,
                            modifiers: self.modifiers,
                        }
                    } else {
                        Input::MouseUp {
                            position,
                            button,
                            modifiers: self.modifiers,
                            leave: false,
                        }
                    });
                }
            }
            WindowEvent::MouseWheel { delta, phase, .. } => {
                let scale = active.scale();
                let position = self.cursor.map_or_else(
                    || {
                        let size = active.window.inner_size();
                        LogicalPoint {
                            x: size.width as f32 / scale / 2.0,
                            y: size.height as f32 / scale / 2.0,
                        }
                    },
                    |position| logical_position(position, scale),
                );
                let (delta, continuous) = match delta {
                    MouseScrollDelta::LineDelta(x, y) => (LogicalPoint::new(-x * 40.0, -y * 40.0), false),
                    MouseScrollDelta::PixelDelta(delta) => (
                        LogicalPoint::new((-delta.x / scale as f64) as f32, (-delta.y / scale as f64) as f32),
                        true,
                    ),
                };
                let phase = match phase {
                    TouchPhase::Started => ScrollPhase::Started,
                    TouchPhase::Moved => ScrollPhase::Moved,
                    TouchPhase::Ended => ScrollPhase::Ended,
                    TouchPhase::Cancelled => ScrollPhase::Cancelled,
                };
                active.window.request_redraw();
                self.push_input(Input::Scroll {
                    position,
                    delta,
                    modifiers: self.modifiers,
                    continuous,
                    phase,
                });
            }
            WindowEvent::KeyboardInput { event, .. } => {
                active.window.request_redraw();
                let key = match event.logical_key {
                    WindowKey::Character(character) => character.chars().next().map(Key::Character),
                    WindowKey::Named(NamedKey::Space) => Some(Key::Character(' ')),
                    WindowKey::Named(NamedKey::Backspace) => Some(Key::Backspace),
                    WindowKey::Named(NamedKey::Delete) => Some(Key::Delete),
                    WindowKey::Named(NamedKey::ArrowLeft) => Some(Key::ArrowLeft),
                    WindowKey::Named(NamedKey::ArrowRight) => Some(Key::ArrowRight),
                    WindowKey::Named(NamedKey::ArrowUp) => Some(Key::ArrowUp),
                    WindowKey::Named(NamedKey::ArrowDown) => Some(Key::ArrowDown),
                    WindowKey::Named(NamedKey::Enter) => Some(Key::Enter),
                    WindowKey::Named(NamedKey::Tab) => Some(Key::Tab),
                    WindowKey::Named(NamedKey::Escape) => Some(Key::Escape),
                    WindowKey::Named(NamedKey::Home) => Some(Key::Home),
                    WindowKey::Named(NamedKey::End) => Some(Key::End),
                    WindowKey::Named(NamedKey::PageUp) => Some(Key::PageUp),
                    WindowKey::Named(NamedKey::PageDown) => Some(Key::PageDown),
                    WindowKey::Named(NamedKey::Insert) => Some(Key::Insert),
                    WindowKey::Named(key) => match key {
                        NamedKey::F1 => Some(Key::Function(1)),
                        NamedKey::F2 => Some(Key::Function(2)),
                        NamedKey::F3 => Some(Key::Function(3)),
                        NamedKey::F4 => Some(Key::Function(4)),
                        NamedKey::F5 => Some(Key::Function(5)),
                        NamedKey::F6 => Some(Key::Function(6)),
                        NamedKey::F7 => Some(Key::Function(7)),
                        NamedKey::F8 => Some(Key::Function(8)),
                        NamedKey::F9 => Some(Key::Function(9)),
                        NamedKey::F10 => Some(Key::Function(10)),
                        NamedKey::F11 => Some(Key::Function(11)),
                        NamedKey::F12 => Some(Key::Function(12)),
                        _ => None,
                    },
                    _ => None,
                };
                if let Some(key) = key {
                    if event.state == ElementState::Pressed && self.modifiers.control() {
                        let scale = match key {
                            Key::Character('+') | Key::Character('=') => Some(active.ui_scale + 0.25),
                            Key::Character('-') => Some(active.ui_scale - 0.25),
                            _ => None,
                        };
                        if let Some(scale) = scale {
                            active.ui_scale = scale.clamp(0.5, 4.0);
                            let scale = active.scale();
                            active.context.as_mut().graphics.set_scale(scale);
                        }
                    }
                    self.push_input(Input::Key(KeyInput {
                        key,
                        modifiers: self.modifiers,
                        pressed: event.state == ElementState::Pressed,
                        repeat: event.repeat,
                    }));
                }
                if event.state == ElementState::Pressed
                    && !self.modifiers.control()
                    && (cfg!(target_os = "macos") || !self.modifiers.alt())
                    && !self.modifiers.super_key()
                    && let Some(text) = event.text
                    && !text.chars().any(char::is_control)
                {
                    self.push_text(&text);
                }
            }
            WindowEvent::Ime(Ime::Commit(text)) => {
                active.window.request_redraw();
                self.push_text(&text);
            }
            WindowEvent::Touch(touch) => {
                let position = logical_position(touch.location, active.scale());
                active.window.request_redraw();
                self.push_input(Input::Touch {
                    id: touch.id,
                    position,
                    phase: match touch.phase {
                        TouchPhase::Started => blit::input::TouchPhase::Down,
                        TouchPhase::Moved => blit::input::TouchPhase::Move,
                        TouchPhase::Ended => blit::input::TouchPhase::Up,
                        TouchPhase::Cancelled => blit::input::TouchPhase::Cancel,
                    },
                });
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        let Some(State::Active(active)) = &self.state else {
            return;
        };
        if active.render_deferred {
            event_loop.set_control_flow(ControlFlow::Wait);
            return;
        }
        let now = self.started_at.elapsed();
        if active.tree.has_pending_redraw()
            || active
                .tree
                .next_timer_deadline()
                .is_some_and(|deadline| deadline <= now)
            || !self.inputs.is_empty()
        {
            active.window.request_redraw();
            event_loop.set_control_flow(ControlFlow::Wait);
        } else if let Some(deadline) = active.tree.next_timer_deadline() {
            event_loop.set_control_flow(ControlFlow::WaitUntil(self.started_at + deadline));
        } else {
            event_loop.set_control_flow(ControlFlow::Wait);
        }
    }
}

fn logical_position(position: PhysicalPosition<f64>, scale_factor: f32) -> LogicalPoint {
    LogicalPoint {
        x: (position.x / scale_factor as f64) as f32,
        y: (position.y / scale_factor as f64) as f32,
    }
}
