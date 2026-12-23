//! a cell based terminal context for blit
//!
//! frames are painted into a terminal cell grid. the renderer compares each
//! frame with the previous one and emits escape sequences only for changed
//! cells and Kitty graphics.
//!
//! [`Session`] owns `/dev/tty`, raw mode, keyboard and mouse input, resize
//! handling, frame timing, and presentation. call [`Session::pump`] when the
//! application owns its loop, or use [`run`] to drive a render closure.
//!
//! the built in runner targets Unix terminals with the kitty keyboard protocol,
//! such as Kitty and Ghostty. Windows and legacy terminals are not supported.
//!
//! # custom context
//!
//! wrap [`Platform`] in your own struct and implement [`blit::Context`] with
//! `type Platform = Platform`

pub mod color;
pub mod image;
mod platform;
mod protocol;
mod renderer;
mod terminal;
pub mod text;
pub mod widgets;
pub use blit_widget::{interact, layout};

pub use self::{
    image::Image,
    platform::Platform,
    renderer::{RendererConfig, TuiRenderer, cell},
};

pub type Ui<'a> = blit::Ui<'a, Platform>;

use std::{
    io,
    io::Write as _,
    os::unix::net::UnixStream,
    sync::Arc,
    time::{Duration, Instant},
};

use blit::{
    PhysicalPoint, PhysicalSize, Point, Slop, Tree,
    input::{Input, Key, KeyInput, Modifiers, MouseButton, ScrollPhase},
};
use terminal::{Size, Terminal};

const MAX_EVENTS_PER_FRAME: usize = 32;

/// runs the ui with the built in terminal and event loop at up to 240 frames per second
pub fn run(mut render: impl FnMut(Ui<'_>)) -> io::Result<()> {
    let mut context = Platform::default();
    let mut session = Session::new()?;
    while session.pump(&mut context, &mut render)? {}
    Ok(())
}

/// owns terminal setup, input, presentation and frame timing
///
/// call [`Session::pump`] to drive it from an application owned loop
pub struct Session<C = Platform>
where
    C: blit::Context<Scalar = i32, Platform = Platform>,
{
    terminal: Terminal,
    config: RendererConfig,
    wake: WakeHandle,
    tree: Tree<C>,
    started: Instant,
    next_frame: Duration,
    frame_interval: Duration,
    active: bool,
    query_colors: bool,
    query_cell_size: bool,
}

impl<C> Session<C>
where
    C: blit::Context<Scalar = i32, Platform = Platform>,
{
    pub fn new() -> io::Result<Self> {
        let (wake, wake_writer) = UnixStream::pair()?;
        wake.set_nonblocking(true)?;
        wake_writer.set_nonblocking(true)?;
        let terminal = Terminal::new(wake)?;
        let config = renderer_config(terminal.size()?, RendererConfig::new())?;
        let mut tree = Tree::new(PhysicalSize::new(i32::from(config.columns), i32::from(config.rows)));
        tree.set_slop(Slop::uniform(1));
        Ok(Self {
            terminal,
            config,
            wake: WakeHandle {
                writer: Arc::new(wake_writer),
            },
            tree,
            started: Instant::now(),
            next_frame: Duration::ZERO,
            frame_interval: Duration::from_nanos(4_166_667),
            active: true,
            query_colors: true,
            query_cell_size: true,
        })
    }

    /// waits for and renders one event loop iteration
    /// returns false when quit
    ///
    /// the caller owns the context and its renderer is resized to the terminal before rendering
    pub fn pump(&mut self, context: &mut C, mut render: impl FnMut(blit::Ui<'_, C>)) -> io::Result<bool> {
        let mut inputs = [const { Input::None }; MAX_EVENTS_PER_FRAME];
        let mut input_count = 0;
        let mut pending = false;
        let needs_frame = |poll: Poll| poll.input_count != 0 || poll.resized || poll.redraw || poll.woken;

        // buffer events until another frame is allowed
        loop {
            let now = self.started.elapsed();
            if now >= self.next_frame {
                break;
            }
            let remaining = self.next_frame - now;
            if input_count == inputs.len() {
                std::thread::sleep(remaining);
                break;
            }
            let events = self.poll(context.platform_mut(), Some(remaining), &mut inputs[input_count..])?;
            input_count += events.input_count;
            pending |= needs_frame(events);
        }

        // once allowed, wait for a reason to render
        while !pending {
            let now = self.started.elapsed();
            let wake = self.tree.next_wake();
            if wake.is_some_and(|wake| wake <= now) {
                break;
            }
            let events = self.poll(
                context.platform_mut(),
                wake.map(|wake| wake - now),
                &mut inputs[input_count..],
            )?;
            input_count += events.input_count;
            pending |= needs_frame(events);
        }

        // replay the collected inputs and draw the final resulting tree
        let now = self.started.elapsed();
        self.tree.set_size(PhysicalSize::new(
            i32::from(self.config.columns),
            i32::from(self.config.rows),
        ));
        let stages = {
            let platform = context.platform_mut();
            platform.renderer.resize(self.config);
            platform.profiler.begin_frame(now);
            platform.stages
        };
        // the prefilled Input::None runs one pass when no events were collected
        for input in &mut inputs[..input_count.max(1)] {
            let input = std::mem::take(input);
            self.tree.build(context, now, input, |mut ui: blit::Ui<'_, C>| {
                let platform = ui.context_mut().platform_mut();
                platform.store.clear();
                if !platform.quit {
                    render(ui);
                }
            });
            context
                .platform_mut()
                .profiler
                .mark(stages.build, || self.started.elapsed());
            self.tree.layout(context);
            context
                .platform_mut()
                .profiler
                .mark(stages.layout, || self.started.elapsed());
        }
        {
            let platform = context.platform_mut();
            if platform.quit {
                platform.store.clear();
                platform.profiler.cancel_frame();
                self.finish(platform)?;
                return Ok(false);
            }
            platform.renderer.begin_frame();
        }
        self.tree.paint(
            context,
            |cx, area, _| cx.platform_mut().renderer.push_clip(area),
            |cx| cx.platform_mut().renderer.pop_clip(),
        );
        let platform = context.platform_mut();
        platform.store.clear();
        platform.renderer.end_frame();
        platform.profiler.mark(stages.paint, || self.started.elapsed());
        self.present(platform)?;
        platform.profiler.mark(stages.present, || self.started.elapsed());
        platform.profiler.finish_frame();
        // establish the earliest time for the following frame
        self.next_frame = now + self.frame_interval;
        Ok(true)
    }

    /// sets the minimum interval between rendered frames
    ///
    /// calculate it with `Duration::from_secs_f64(1.0 / frames_per_second)`
    pub fn set_frame_interval(&mut self, interval: Duration) {
        self.frame_interval = interval;
    }

    /// returns a handle that interrupts a pending [`Session::poll`]
    pub fn wake_handle(&self) -> WakeHandle {
        self.wake.clone()
    }

    pub fn poll(
        &mut self,
        context: &mut Platform,
        mut timeout: Option<Duration>,
        inputs: &mut [Input<i32>],
    ) -> io::Result<Poll> {
        if inputs.is_empty() {
            return Ok(Poll::default());
        }
        self.query_terminal()?;
        let mut result = Poll::default();
        while result.input_count < inputs.len() {
            let Some(event) = self.terminal.read(timeout)? else {
                break;
            };
            timeout = Some(Duration::ZERO);
            let event = match event {
                terminal::Event::Wake => {
                    result.woken = true;
                    break;
                }
                terminal::Event::Resize(size) => {
                    self.config = renderer_config(size, self.config)?;
                    self.query_cell_size = true;
                    context.renderer.resize(self.config);
                    result.resized = true;
                    break;
                }
                terminal::Event::Protocol(event) => event,
            };
            match &event {
                protocol::Event::Focus(true) | protocol::Event::Theme(_) => {
                    self.query_colors = true;
                    self.query_cell_size = true;
                }
                protocol::Event::Color { slot, rgb } => {
                    result.redraw |= context.renderer.set_palette_color(*slot, *rgb);
                }
                protocol::Event::CellSize { width, height } => {
                    let cell_size = PhysicalSize::new(i32::from(*width), i32::from(*height));
                    if self.config.cell_size != cell_size {
                        self.config.cell_size = cell_size;
                        context.renderer.resize(self.config);
                        result.redraw = true;
                    }
                }
                _ => {}
            }
            let to_modifiers = |value: protocol::Modifiers| {
                let mut modifiers = Modifiers::NONE;
                if value.shift {
                    modifiers |= Modifiers::SHIFT;
                }
                if value.control {
                    modifiers |= Modifiers::CONTROL;
                }
                if value.alt {
                    modifiers |= Modifiers::ALT;
                }
                if value.super_key {
                    modifiers |= Modifiers::SUPER;
                }
                modifiers
            };
            let input = match event {
                protocol::Event::Text(character) => Some(Input::Text(character.into())),
                protocol::Event::Paste(character) => Some(Input::Paste(character.into())),
                protocol::Event::Key(key) => {
                    let modifiers = to_modifiers(key.modifiers);
                    let logical = match key.code {
                        protocol::KeyCode::Character(character) => {
                            Some(Key::Character(if modifiers.contains(Modifiers::SHIFT) {
                                key.shifted.unwrap_or(character)
                            } else {
                                character
                            }))
                        }
                        protocol::KeyCode::Escape => Some(Key::Escape),
                        protocol::KeyCode::Enter => Some(Key::Enter),
                        protocol::KeyCode::Tab => Some(Key::Tab),
                        protocol::KeyCode::Backspace => Some(Key::Backspace),
                        protocol::KeyCode::Insert => Some(Key::Insert),
                        protocol::KeyCode::Delete => Some(Key::Delete),
                        protocol::KeyCode::Left => Some(Key::ArrowLeft),
                        protocol::KeyCode::Right => Some(Key::ArrowRight),
                        protocol::KeyCode::Up => Some(Key::ArrowUp),
                        protocol::KeyCode::Down => Some(Key::ArrowDown),
                        protocol::KeyCode::PageUp => Some(Key::PageUp),
                        protocol::KeyCode::PageDown => Some(Key::PageDown),
                        protocol::KeyCode::Home => Some(Key::Home),
                        protocol::KeyCode::End => Some(Key::End),
                        protocol::KeyCode::Function(number) => Some(Key::Function(number)),
                        protocol::KeyCode::Unknown => None,
                    };
                    match logical {
                        Some(Key::Character(character))
                            if !modifiers.intersects(Modifiers::CONTROL | Modifiers::ALT | Modifiers::SUPER) =>
                        {
                            (!key.text && key.kind != protocol::KeyKind::Release).then(|| Input::Text(character.into()))
                        }
                        Some(key_code) => Some(Input::Key(KeyInput {
                            key: key_code,
                            modifiers,
                            pressed: key.kind != protocol::KeyKind::Release,
                            repeat: key.kind == protocol::KeyKind::Repeat,
                        })),
                        None => None,
                    }
                }
                protocol::Event::Mouse {
                    kind,
                    modifiers,
                    column,
                    row,
                } => {
                    let position = PhysicalPoint::new(column, row);
                    let modifiers = to_modifiers(modifiers);
                    let button = |button| match button {
                        protocol::MouseButton::Left => MouseButton::Primary,
                        protocol::MouseButton::Middle => MouseButton::Middle,
                        protocol::MouseButton::Right => MouseButton::Secondary,
                        protocol::MouseButton::Back => MouseButton::Back,
                        protocol::MouseButton::Forward => MouseButton::Forward,
                        protocol::MouseButton::Other(number) => MouseButton::Other(number),
                    };
                    Some(match kind {
                        protocol::MouseKind::Down(value) => Input::MouseDown {
                            position,
                            button: button(value),
                            modifiers,
                        },
                        protocol::MouseKind::Up(value) => Input::MouseUp {
                            position,
                            button: button(value),
                            modifiers,
                            leave: false,
                        },
                        protocol::MouseKind::Move => Input::MouseMove { position, modifiers },
                        protocol::MouseKind::Scroll { x, y } => Input::Scroll {
                            position,
                            delta: Point::new(f32::from(x) * 3.0, f32::from(y) * 3.0),
                            modifiers,
                            continuous: false,
                            phase: ScrollPhase::Moved,
                        },
                    })
                }
                protocol::Event::Focus(false) => Some(Input::Cancel),
                _ => None,
            };
            if let Some(input) = input {
                match (result.input_count.checked_sub(1).map(|i| &mut inputs[i]), input) {
                    (Some(Input::MouseMove { .. }), input @ Input::MouseMove { .. }) => {
                        inputs[result.input_count - 1] = input;
                    }
                    (Some(Input::Text(previous)), Input::Text(text)) => {
                        previous.push_str(&text);
                    }
                    (Some(Input::Paste(previous)), Input::Paste(text)) => {
                        previous.push_str(&text);
                    }
                    (_, input) => {
                        inputs[result.input_count] = input;
                        result.input_count += 1;
                    }
                }
            }
        }
        self.query_terminal()?;
        Ok(result)
    }

    pub fn present(&mut self, context: &mut Platform) -> io::Result<()> {
        let copy = context.pending_copy.take();
        let output = context.renderer.output();
        // avoid flushing when rendering produced no terminal changes
        if output.is_empty() && copy.is_none() {
            return Ok(());
        }
        if !output.is_empty() {
            self.terminal.write_all(output)?;
        }
        if let Some(text) = copy {
            let mut sequence = String::with_capacity(9 + text.len().div_ceil(3) * 4);
            sequence.push_str("\x1b]52;c;");
            protocol::encode_base64(text.as_bytes(), &mut sequence);
            sequence.push_str("\x1b\\");
            self.terminal.write_all(sequence.as_bytes())?;
        }
        self.terminal.flush()
    }

    /// clears terminal images from the context and restores terminal state
    pub fn finish(&mut self, context: &mut Platform) -> io::Result<()> {
        if !self.active {
            return Ok(());
        }
        self.active = false;
        let clear = context.renderer.clear_kitty_graphics(&mut self.terminal);
        let finish = self.terminal.finish();
        clear.and(finish)
    }

    fn query_terminal(&mut self) -> io::Result<()> {
        if !self.query_cell_size && !self.query_colors {
            return Ok(());
        }
        if self.query_cell_size {
            protocol::query_cell_size(&mut self.terminal)?;
            self.query_cell_size = false;
        }
        if self.query_colors {
            protocol::query_colors(&mut self.terminal)?;
            self.query_colors = false;
        }
        self.terminal.flush()
    }
}

/// interrupts a [`Session`] waiting for terminal events
#[derive(Clone)]
pub struct WakeHandle {
    writer: Arc<UnixStream>,
}

impl WakeHandle {
    /// interrupts the session poll, coalescing with any pending wake
    pub fn wake(&self) {
        loop {
            match (&*self.writer).write(&[1]) {
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                _ => return,
            }
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Poll {
    pub input_count: usize,
    pub resized: bool,
    /// terminal colors or cell dimensions changed and the frame needs rebuilding
    pub redraw: bool,
    /// a [`WakeHandle`] interrupted the poll
    pub woken: bool,
}

/// keeps the previous cell size when the terminal omits pixel dimensions
fn renderer_config(size: Size, previous: RendererConfig) -> io::Result<RendererConfig> {
    if size.cols == 0 || size.rows == 0 {
        return Err(io::Error::other("terminal reported an empty window"));
    }
    let mut config = previous.columns(size.cols).rows(size.rows);
    if let Some(cell_size) = size.cell_size {
        config.cell_size = cell_size;
    }
    Ok(config)
}
