#![forbid(unsafe_code)]

use std::cell::RefCell;
use std::collections::VecDeque;
use std::fs;
use std::io::{Read, Write};
use std::num::NonZeroU32;
use std::os::unix::fs::FileTypeExt;
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use backdrop::{Backdrops, Blend};
use compose::Stage;
use control::{ControlCommand, LoginKey, Moment, Pick};
use login::{Login, LoginState, Start};
use outputs::{OutputState, Outputs};
use scene::Look;
use serde::Deserialize;
use softbuffer::{Context, Surface};
use vigil_core::{InputEvent, KeyText, OutputId, UiMessage};
use vigil_flow::{
    ElementSample, FlowCmd, FlowEvent, FlowPhase, GreetCmd, GreetEvent, GreetHost, LockFlow, Now,
};
use vigil_ui::VigilPlatform;
use winit::application::ApplicationHandler;
use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::event::{ElementState, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{Key, NamedKey};
use winit::window::{Window, WindowAttributes, WindowId};

mod backdrop;
mod board;
mod compose;
mod control;
mod draw;
mod login;
mod outputs;
mod scene;
#[cfg(test)]
mod tests;

const WIDTH: u32 = 1280;
const HEIGHT: u32 = 800;
const ANIMATION_FRAME: Duration = Duration::from_millis(16);
const ESCAPE: u32 = 0xff1b;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Login,
    Lock,
    Warning,
}

impl Mode {
    fn parse(value: &str) -> Option<Self> {
        match value {
            "login" => Some(Self::Login),
            "lock" => Some(Self::Lock),
            "warning" => Some(Self::Warning),
            _ => None,
        }
    }
}

struct SimArgs {
    mode: Mode,
    paused: bool,
    at: Duration,
    state_file: Option<PathBuf>,
    config: Option<PathBuf>,
    control_socket: Option<PathBuf>,
    scenario: Option<PathBuf>,
}

impl SimArgs {
    fn parse() -> Self {
        let mut args = std::env::args().skip(1);
        let mut parsed = Self {
            mode: Mode::Login,
            paused: false,
            at: Duration::ZERO,
            state_file: None,
            config: None,
            control_socket: None,
            scenario: None,
        };
        while let Some(arg) = args.next() {
            match arg.as_str() {
                "login" | "lock" | "warning" => parsed.mode = Mode::parse(&arg).unwrap(),
                "scenario" => {
                    parsed.scenario = Some(
                        args.next()
                            .map(Into::into)
                            .unwrap_or_else(|| usage("scenario requires a fixture path")),
                    );
                }
                "--paused" => parsed.paused = true,
                "--at-ms" => {
                    let value = args
                        .next()
                        .and_then(|value| value.parse::<u64>().ok())
                        .unwrap_or_else(|| usage("--at-ms requires an integer"));
                    parsed.at = Duration::from_millis(value);
                }
                "--state-file" => {
                    parsed.state_file = Some(
                        args.next()
                            .map(Into::into)
                            .unwrap_or_else(|| usage("--state-file requires a path")),
                    )
                }
                "--config" => {
                    parsed.config = Some(
                        args.next()
                            .map(Into::into)
                            .unwrap_or_else(|| usage("--config requires a path")),
                    )
                }
                "--control-socket" => {
                    parsed.control_socket = Some(
                        args.next()
                            .map(Into::into)
                            .unwrap_or_else(|| usage("--control-socket requires a path")),
                    );
                }
                "-h" | "--help" => usage(""),
                _ => usage(&format!("unknown argument {arg:?}")),
            }
        }
        if parsed.at != Duration::ZERO {
            parsed.paused = true;
        }
        parsed
    }
}

fn load_preview_config(path: &Path) -> vigil_config::Lock {
    let source = fs::read_to_string(path).unwrap_or_else(|error| {
        vigil_log::say!("vigil-sim: {}: {error}", path.display());
        std::process::exit(2);
    });
    let config = vigil_config::parse(&source).unwrap_or_else(|error| {
        vigil_log::say!("vigil-sim: {}: {error}", path.display());
        std::process::exit(2);
    });
    if let Err(error) = config.validate_warning() {
        vigil_log::say!("vigil-sim: {}: {error}", path.display());
        std::process::exit(2);
    }
    config.lock
}

fn usage(error: &str) -> ! {
    if !error.is_empty() {
        vigil_log::say!("error: {error}");
    }
    vigil_log::say!(
        "usage: vigil-sim [login|lock|warning] [--paused] [--at-ms MS] [--state-file PATH] [--config PATH] [--control-socket PATH]"
    );
    vigil_log::say!("       vigil-sim scenario FIXTURE.toml");
    std::process::exit(if error.is_empty() { 0 } else { 2 });
}

#[derive(Debug)]
struct UserCommand(String, std::sync::mpsc::SyncSender<Result<(), String>>);

struct PendingAck {
    sender: std::sync::mpsc::SyncSender<Result<(), String>>,
    export: Option<PathBuf>,
}

struct Simulator {
    mode: Mode,
    policy: vigil_config::Lock,
    outputs: Outputs,
    backdrops: Backdrops,
    login: Option<Login>,
    login_start: Start,
    messages: Rc<RefCell<VecDeque<UiMessage>>>,
    flow: Option<LockFlow>,
    hold_lock: bool,
    progress: (f32, f32),
    elements: Vec<ElementSample>,
    paused: bool,
    blur_enabled: bool,
    sim_now: Duration,
    last_tick: Instant,
    epoch_mono: Instant,
    epoch_wall: std::time::SystemTime,
    window: Option<Arc<Window>>,
    context: Option<Context<Arc<Window>>>,
    surface: Option<Surface<Arc<Window>, Arc<Window>>>,
    canvas: Vec<u32>,
    composed: Option<(Stage, u64)>,
    wake_at: Option<Instant>,
    drawer_open: bool,
    pointer: PhysicalPosition<f64>,
    hovered: Option<OutputId>,
    accept_warning_input: bool,
    warning_pointer_origin: Option<PhysicalPosition<f64>>,
    warning_input_after: Instant,
    trace: Rc<RefCell<Vec<String>>>,
    state_file: Option<PathBuf>,
    last_state: RefCell<String>,
    pending_acks: Vec<PendingAck>,
}

fn preview_policy(config: Option<vigil_config::Lock>) -> vigil_config::Lock {
    let mut policy = config.unwrap_or_default();
    if policy.warning.duration_ms == 0 {
        policy.warning.duration_ms = 10_000;
    }
    policy.grace_secs = 0;
    policy
}

fn blank_canvas() -> Vec<u32> {
    vec![0; (WIDTH * HEIGHT) as usize]
}

fn phase_label(phase: FlowPhase) -> String {
    match phase {
        FlowPhase::PreLock => "prelock".into(),
        FlowPhase::Committing => "committing".into(),
        FlowPhase::Locked => "locked".into(),
        FlowPhase::RevealPending => "reveal_pending".into(),
        FlowPhase::Revealing => "revealing".into(),
        FlowPhase::Done(outcome) => format!("done:{}", format!("{outcome:?}").to_lowercase()),
    }
}

impl Simulator {
    fn new(
        mode: Mode,
        platform: VigilPlatform,
        paused: bool,
        at: Duration,
        state_file: Option<PathBuf>,
        config: Option<vigil_config::Lock>,
    ) -> Self {
        let trace: Rc<RefCell<Vec<String>>> = Rc::default();
        let messages: Rc<RefCell<VecDeque<UiMessage>>> = Rc::default();
        let (heard, queue) = (trace.clone(), messages.clone());
        let outputs = Outputs::new(
            platform,
            Rc::new(move |message| {
                heard.borrow_mut().push(format!("ui: {message:?}"));
                queue.borrow_mut().push_back(message);
            }),
        );
        let now = Instant::now();
        let mut simulator = Self {
            mode,
            policy: preview_policy(config),
            outputs,
            backdrops: Backdrops::default(),
            login: None,
            login_start: Start::Listed,
            messages,
            flow: None,
            hold_lock: false,
            progress: (0.0, 0.0),
            elements: Vec::new(),
            paused,
            blur_enabled: true,
            sim_now: at,
            last_tick: now,
            epoch_mono: now,
            epoch_wall: std::time::SystemTime::now(),
            window: None,
            context: None,
            surface: None,
            canvas: blank_canvas(),
            composed: None,
            wake_at: None,
            drawer_open: false,
            pointer: PhysicalPosition::new(0.0, 0.0),
            hovered: None,
            accept_warning_input: false,
            warning_pointer_origin: None,
            warning_input_after: now,
            trace,
            state_file,
            last_state: RefCell::new(String::new()),
            pending_acks: Vec::new(),
        };
        simulator.enter_mode();
        simulator
    }

    fn record(&self, message: impl Into<String>) {
        let message = message.into();
        vigil_log::say!("[vigil-sim] {message}");
        self.trace.borrow_mut().push(message);
        self.write_state();
    }

    fn warning_phase(&self) -> Option<String> {
        (self.mode == Mode::Warning)
            .then(|| self.flow.as_ref().map(LockFlow::phase).map(phase_label))
            .flatten()
    }

    fn write_state(&self) {
        let Some(path) = self.state_file.as_ref() else {
            return;
        };
        let body = format!(
            "{{\n  \"mode\": \"{:?}\",\n  \"warning_phase\": {},\n  \"time_ms\": {},\n  \"frost\": {:.4},\n  \"wallpaper\": {:.4},\n  \"panel_visible\": {},\n  \"paused\": {},\n  \"blur_enabled\": {},\n  \"drawer_open\": {},\n  \"login\": {},\n  \"outputs\": {}\n}}\n",
            self.mode,
            self.warning_phase()
                .map_or_else(|| "null".into(), |value| format!("\"{value}\"")),
            self.sim_now.as_millis(),
            self.progress.0,
            self.progress.1,
            self.outputs.panel_visible(),
            self.paused,
            self.blur_enabled,
            self.drawer_open,
            serde_json::to_string(&self.login_state()).expect("serialize the login state"),
            serde_json::to_string(&self.outputs.states()).expect("serialize output states")
        );
        if *self.last_state.borrow() == body {
            return;
        }
        if let Err(error) = fs::write(path, &body) {
            vigil_log::say!("[vigil-sim] state write failed: {error}");
        } else {
            *self.last_state.borrow_mut() = body;
        }
    }

    fn login_state(&self) -> Option<LoginState> {
        self.login.as_ref().map(Login::state)
    }

    fn title(&self) -> String {
        format!("Vigil Simulation, {:?}, HOST SESSION UNAFFECTED", self.mode)
    }

    fn redraw(&mut self) {
        self.wake_at = None;
        if let Some(window) = self.window.as_ref() {
            window.request_redraw();
        }
    }

    fn select_mode(&mut self, mode: Mode) {
        self.mode = mode;
        if mode == Mode::Warning {
            self.sim_now = Duration::ZERO;
        }
        self.enter_mode();
        self.record(format!("state: {mode:?}"));
    }

    fn enter_mode(&mut self) {
        self.flow = None;
        self.login = None;
        self.messages.borrow_mut().clear();
        self.hold_lock = false;
        self.progress = (0.0, 0.0);
        self.elements.clear();
        self.outputs.rebuild();
        self.outputs.show_panel(self.mode != Mode::Warning);
        if self.mode == Mode::Warning {
            let start = Now {
                elapsed: Duration::ZERO,
                mono: self.epoch_mono,
                wall: self.epoch_wall,
            };
            let (flow, boot) = LockFlow::new(start, &self.policy, None);
            self.flow = Some(flow);
            self.run_flow(boot);
            self.arm_input();
        }
        if self.mode == Mode::Login {
            let (login, boot) = Login::new(self.login_start);
            self.login = Some(login);
            self.run(boot);
        }
        self.show_mode();
    }

    fn pump_login(&mut self) {
        loop {
            let message = self.messages.borrow_mut().pop_front();
            let Some(message) = message else { return };
            if self.login.is_some() {
                let cmds = self.step(GreetEvent::Ui(message));
                self.run(cmds);
            }
        }
    }

    fn cancels_login(&self, event: &InputEvent) -> bool {
        self.login.is_some()
            && self.outputs.field_focused()
            && matches!(
                event,
                InputEvent::Key {
                    keysym: ESCAPE,
                    pressed: true,
                    ..
                }
            )
    }

    fn tap(&mut self, keysym: u32, utf8: Option<&str>) {
        for pressed in [true, false] {
            self.dispatch(InputEvent::Key {
                keysym,
                utf8: utf8.map(KeyText::from),
                pressed,
            });
        }
    }

    fn select(&mut self, message: UiMessage) {
        self.messages.borrow_mut().push_back(message);
        self.pump_login();
    }

    fn arm_input(&mut self) {
        let now = Instant::now();
        self.last_tick = now;
        self.accept_warning_input = false;
        self.warning_pointer_origin = None;
        self.warning_input_after = now + Duration::from_secs(1);
    }

    fn show_mode(&mut self) {
        self.refresh();
        if let Some(window) = self.window.as_ref() {
            window.set_title(&self.title());
        }
        self.redraw();
    }

    fn refresh(&mut self) {
        let (frost, wallpaper) = self.progress;
        let look = Look {
            mode: self.mode,
            login: self.login.as_ref(),
            blend: match self.mode {
                Mode::Login => None,
                Mode::Lock => Some(Blend::LOCKED),
                Mode::Warning => {
                    let frost = if self.blur_enabled { frost } else { 0.0 };
                    Some(Blend::new(frost, wallpaper))
                }
            },
            elements: &self.elements,
            banner: match self.mode {
                Mode::Login => self.login.as_ref().map(Login::banner).unwrap_or_default(),
                Mode::Lock => "SIMULATED LOCK, host session unaffected".into(),
                Mode::Warning => format!(
                    "Warning {:.1}s · frost {:.0}% · wallpaper {:.0}%",
                    self.sim_now.as_secs_f32(),
                    frost * 100.0,
                    wallpaper * 100.0
                ),
            },
        };
        for output in self.outputs.connected_mut() {
            output
                .scene
                .show(&mut output.window, &look, &mut self.backdrops);
        }
    }

    fn timeline_runs(&self) -> bool {
        self.flow.as_ref().is_some_and(|flow| !flow.settled())
    }

    fn update(&mut self) {
        let now = Instant::now();
        let elapsed = now.saturating_duration_since(self.last_tick);
        self.last_tick = now;
        if self.timeline_runs() {
            if !self.paused {
                self.sim_now += elapsed;
            }
            self.raise(FlowEvent::Tick);
        }
        self.refresh();
        self.write_state();
    }

    fn step_flow(&mut self, event: FlowEvent) -> Vec<FlowCmd> {
        let now = Now {
            elapsed: self.sim_now,
            mono: self.epoch_mono + self.sim_now,
            wall: self.epoch_wall + self.sim_now,
        };
        self.flow
            .as_mut()
            .map(|flow| flow.step(now, event))
            .unwrap_or_default()
    }

    fn raise(&mut self, event: FlowEvent) {
        let cmds = self.step_flow(event);
        self.run_flow(cmds);
    }

    fn run_flow(&mut self, cmds: Vec<FlowCmd>) {
        for cmd in cmds {
            match cmd {
                FlowCmd::OverlayProgress { frost, wallpaper } => {
                    self.progress = (frost, wallpaper);
                }
                FlowCmd::OverlayElements(elements) => self.elements = elements,
                FlowCmd::ShowPanel(visible) => self.outputs.show_panel(visible),
                FlowCmd::Journal(note) => self.record(format!("flow: {note:?}")),
                FlowCmd::PhaseChanged { from, to } => self.record(format!(
                    "flow: phase {} -> {}",
                    phase_label(from),
                    phase_label(to)
                )),
                FlowCmd::RequestSessionLock => {
                    self.record("flow: committed");
                    if !self.hold_lock {
                        self.confirm_lock();
                    }
                }
                FlowCmd::Exit(outcome) => {
                    self.record(format!("flow: exit {outcome:?}"));
                    self.select_mode(Mode::Login);
                }
                FlowCmd::DispatchInput(event) => self.outputs.dispatch(event),
                FlowCmd::StartAuth
                | FlowCmd::ShowAuthError(_)
                | FlowCmd::ShowAccountLocked { .. }
                | FlowCmd::DetachAuth
                | FlowCmd::SetLockedHint(_)
                | FlowCmd::SignalReady
                | FlowCmd::CreateRevealOverlays
                | FlowCmd::ReleaseSessionLock
                | FlowCmd::DestroyRevealOverlays => {}
            }
        }
    }

    fn confirm_lock(&mut self) {
        self.hold_lock = false;
        let confirmed = self.step_flow(FlowEvent::LockConfirmed);
        self.mode = Mode::Lock;
        self.record("state: Lock");
        self.run_flow(confirmed);
        self.show_mode();
    }

    fn release_lock(&mut self) {
        if self.hold_lock {
            self.confirm_lock();
        }
    }

    fn goto(&mut self, moment: Moment) -> Result<(), String> {
        let stops = moment.stops(&self.policy.warning)?;
        self.record(format!("warning: goto {}", moment.name()));
        self.select_mode(Mode::Warning);
        self.paused = true;
        self.hold_lock = moment == Moment::Committing;
        for stop in stops {
            self.sim_now = stop;
            self.raise(FlowEvent::Tick);
        }
        Ok(())
    }

    fn plug(&mut self) -> Result<(), String> {
        if !self.outputs.has_spare() {
            return Err("every output of this preset is connected".into());
        }
        self.raise(FlowEvent::OutputAdded);
        if let Some(connector) = self.outputs.plug() {
            self.record(format!("output: {connector} connected"));
        }
        Ok(())
    }

    fn unplug(&mut self, connector: Option<&str>) -> Result<(), String> {
        let index = match connector {
            Some(connector) => self.connected(connector)?,
            None => self
                .outputs
                .connected()
                .len()
                .checked_sub(1)
                .ok_or("no output is connected")?,
        };
        self.raise(FlowEvent::OutputGone);
        let connector = self.outputs.unplug(index);
        self.record(format!("output: {connector} gone"));
        Ok(())
    }

    fn connected(&self, connector: &str) -> Result<usize, String> {
        self.outputs
            .named(connector)
            .ok_or_else(|| format!("no connected output {connector:?}"))
    }

    fn pick(&self, pick: &Pick, current: Option<usize>) -> Result<usize, String> {
        match pick {
            Pick::Connector(connector) => self.connected(connector),
            Pick::Next => current
                .map_or(0, |index| index + 1)
                .checked_rem(self.outputs.connected().len())
                .ok_or_else(|| "no output is connected".into()),
        }
    }

    fn dispatch(&mut self, event: InputEvent) {
        let heard = match &event {
            InputEvent::Key { pressed, .. } if self.login.is_some() => {
                format!("input: key, pressed {pressed}")
            }
            _ => format!("input: {event:?}"),
        };
        self.trace.borrow_mut().push(heard);
        self.wake_at = None;
        if self.mode == Mode::Warning
            && !self.paused
            && !self.drawer_open
            && self.accept_warning_input
        {
            self.raise(FlowEvent::Input(event));
        } else if self.cancels_login(&event) {
            self.messages.borrow_mut().push_back(UiMessage::Cancel);
        } else {
            self.outputs.dispatch(event);
        }
        self.pump_login();
    }

    fn pointer_moved(&mut self, x: f64, y: f64) {
        self.pointer = PhysicalPosition::new(x, y);
        self.wake_at = None;
        let settled = Instant::now() >= self.warning_input_after;
        self.accept_warning_input = settled
            && self.warning_pointer_origin.is_some_and(|origin| {
                let dx = origin.x - x;
                let dy = origin.y - y;
                dx * dx + dy * dy >= 64.0
            });
        if settled {
            self.warning_pointer_origin.get_or_insert(self.pointer);
        } else {
            self.warning_pointer_origin = Some(self.pointer);
        }
        let hit = compose::locate(&self.outputs.specs(), self.stage(), (x, y));
        let entered = hit.map(|hit| self.outputs.connected()[hit.index].id);
        let crossed = entered != self.hovered;
        self.hovered = entered;
        if let Some(hit) = hit {
            let (x, y) = hit.scene;
            if crossed {
                self.outputs.focus(hit.index);
                self.raise(FlowEvent::PointerEnter { x, y });
            } else {
                self.dispatch(InputEvent::PointerAbsolute { x, y });
            }
        }
        self.accept_warning_input = false;
    }

    fn canvas_position(&self, position: PhysicalPosition<f64>) -> (f64, f64) {
        let Some(window) = self.window.as_ref() else {
            return (position.x, position.y);
        };
        let size = window.inner_size();
        let x = position.x * f64::from(WIDTH) / f64::from(size.width.max(1));
        let y = position.y * f64::from(HEIGHT) / f64::from(size.height.max(1));
        (x, y)
    }

    fn board_click(&mut self) {
        let (x, y) = (
            self.pointer.x.max(0.0) as u32,
            self.pointer.y.max(0.0) as u32,
        );
        if let Some(command) = board::hit(x, y) {
            self.execute_or_record(command.clone());
        }
    }

    fn execute_or_record(&mut self, command: ControlCommand) {
        if let Err(error) = self.execute(command) {
            self.record(format!("command rejected: {error}"));
        }
    }

    fn shortcut(&self, key: &Key) -> Option<ControlCommand> {
        let warning = self.mode == Mode::Warning;
        let frozen = self.paused && self.timeline_runs();
        match key {
            Key::Named(NamedKey::F1) => Some(ControlCommand::State(Mode::Login)),
            Key::Named(NamedKey::F2) => Some(ControlCommand::State(Mode::Lock)),
            Key::Named(NamedKey::F3) => Some(ControlCommand::State(Mode::Warning)),
            Key::Named(NamedKey::Space) if warning || frozen => Some(ControlCommand::Pause(None)),
            Key::Named(NamedKey::ArrowRight) if frozen => Some(ControlCommand::Advance(1000)),
            Key::Character(key) if key.eq_ignore_ascii_case("d") && self.login.is_none() => {
                Some(ControlCommand::Drawer(None))
            }
            Key::Character(key) if key.eq_ignore_ascii_case("b") && warning => {
                Some(ControlCommand::Blur(None))
            }
            _ => None,
        }
    }

    fn execute(&mut self, command: ControlCommand) -> Result<Option<PathBuf>, String> {
        let mut export = None;
        match command {
            ControlCommand::LockWait => self.select_mode(Mode::Lock),
            ControlCommand::State(mode) => {
                self.login_start = Start::Listed;
                self.select_mode(mode);
            }
            ControlCommand::Login(start) => {
                self.record(format!("login: start {start:?}"));
                self.login_start = start;
                self.select_mode(Mode::Login);
            }
            ControlCommand::Type(text) if self.login.is_some() => {
                for ch in text.chars() {
                    self.tap(ch.into(), Some(ch.encode_utf8(&mut [0; 4])));
                }
            }
            ControlCommand::Press(key) if self.login.is_some() => match key {
                LoginKey::Enter => self.tap(0xff0d, Some("\r")),
                LoginKey::Escape => self.tap(ESCAPE, None),
                LoginKey::Tab => self.tap(0xff09, Some("\t")),
            },
            ControlCommand::User(row) if self.login.is_some() => {
                self.select(UiMessage::SelectUser(row));
            }
            ControlCommand::Session(row) if self.login.is_some() => {
                self.select(UiMessage::SelectSession(row));
            }
            ControlCommand::Power(action) if self.login.is_some() => {
                self.select(UiMessage::Power(action));
            }
            ControlCommand::Advance(ms) if self.login.is_some() => {
                self.sim_now += Duration::from_millis(ms);
                self.record(format!("login: advance {ms}ms"));
            }
            ControlCommand::Restart => {
                self.record("warning: restart");
                self.select_mode(Mode::Warning);
            }
            ControlCommand::Pause(value) => {
                self.paused = value.unwrap_or(!self.paused);
                self.last_tick = Instant::now();
                self.record(if self.paused {
                    "warning: pause"
                } else {
                    "warning: resume"
                });
                if !self.paused {
                    self.release_lock();
                }
            }
            ControlCommand::Advance(ms) if self.flow.is_some() => {
                self.sim_now += Duration::from_millis(ms);
                self.record(format!("warning: advance {ms}ms"));
                self.release_lock();
            }
            ControlCommand::Commit if self.mode == Mode::Warning => {
                self.record("warning: commit");
                self.raise(FlowEvent::CommitRequested);
                self.release_lock();
            }
            ControlCommand::Cancel if self.mode == Mode::Warning => {
                self.record("warning: cancel");
                self.raise(FlowEvent::Input(InputEvent::Key {
                    keysym: 1,
                    utf8: None,
                    pressed: true,
                }));
            }
            ControlCommand::Goto(moment) => self.goto(moment)?,
            ControlCommand::Preset(preset) => {
                self.outputs.load(preset);
                self.record(format!("outputs: preset {}", preset.name));
            }
            ControlCommand::Hotplug => self.plug()?,
            ControlCommand::Unplug(connector) => self.unplug(connector.as_deref())?,
            ControlCommand::Focus(pick) => {
                let index = self.pick(&pick, self.outputs.focused())?;
                self.outputs.focus(index);
                self.record(format!("output: focus {}", self.connector(index)));
            }
            ControlCommand::Origin(pick) => {
                let index = self.pick(&pick, self.outputs.origin())?;
                self.outputs.set_origin(index);
                self.record(format!("output: origin {}", self.connector(index)));
            }
            ControlCommand::Blur(value) if self.mode == Mode::Warning => {
                self.blur_enabled = value.unwrap_or(!self.blur_enabled);
                self.record("warning: blur changed");
            }
            ControlCommand::Drawer(value) => {
                self.drawer_open = value.unwrap_or(!self.drawer_open);
                self.record("drawer: changed");
            }
            ControlCommand::Export(path) => {
                self.record(format!("frame: export {}", path.display()));
                export = Some(path);
            }
            _ => return Err(format!("command is unavailable in {:?} mode", self.mode)),
        }
        self.update();
        self.redraw();
        Ok(export)
    }

    fn connector(&self, index: usize) -> &'static str {
        self.outputs.connected()[index].spec.connector
    }

    fn stage(&self) -> Stage {
        if self.drawer_open {
            Stage::BesideBoard
        } else {
            Stage::Full
        }
    }

    fn render(&mut self) {
        vigil_ui::advance_timers();
        self.outputs.render();
        let wanted = (self.stage(), self.outputs.revision());
        if self.composed != Some(wanted) {
            compose::compose(&mut self.canvas, &self.outputs, wanted.0);
            self.composed = Some(wanted);
        }
        let mut canvas = self.canvas.clone();
        board::draw_hamburger(&mut canvas);
        if self.drawer_open {
            let status = board::Status {
                mode: self.mode,
                preset: self.outputs.preset(),
                paused: self.paused,
                blur: self.blur_enabled,
            };
            board::draw(&mut canvas, &status);
        }
        let Some(surface) = self.surface.as_mut() else {
            return;
        };
        let size = self.window.as_ref().expect("window").inner_size();
        surface
            .resize(
                NonZeroU32::new(size.width).unwrap(),
                NonZeroU32::new(size.height).unwrap(),
            )
            .expect("resize surface");
        let mut buffer = surface.buffer_mut().expect("acquire window buffer");
        for y in 0..size.height {
            let source_y = y * HEIGHT / size.height;
            for x in 0..size.width {
                let source_x = x * WIDTH / size.width;
                buffer[(y * size.width + x) as usize] =
                    canvas[(source_y * WIDTH + source_x) as usize];
            }
        }
        buffer.present().expect("present simulated output");
        for ack in std::mem::take(&mut self.pending_acks) {
            let result = ack.export.map_or(Ok(()), |path| self.export(&path));
            let _ = ack.sender.send(result);
        }
    }

    fn frame(&self) -> Vec<u32> {
        let mut frame = blank_canvas();
        compose::compose(&mut frame, &self.outputs, Stage::Full);
        frame
    }

    fn export(&self, path: &Path) -> Result<(), String> {
        let rgba: Vec<u8> = self
            .frame()
            .into_iter()
            .flat_map(|pixel| {
                let [blue, green, red, _] = pixel.to_le_bytes();
                [red, green, blue, 255]
            })
            .collect();
        image::save_buffer_with_format(
            path,
            &rgba,
            WIDTH,
            HEIGHT,
            image::ColorType::Rgba8,
            image::ImageFormat::Png,
        )
        .map_err(|error| format!("export {}: {error}", path.display()))
    }

    fn settle(&mut self) {
        for _ in 0..200 {
            vigil_ui::advance_timers();
            self.outputs.render();
            if !self.outputs.animating() {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

impl GreetHost for Simulator {
    fn step(&mut self, event: GreetEvent) -> Vec<GreetCmd> {
        let elapsed = self.sim_now;
        self.login
            .as_mut()
            .map(|login| login.step(elapsed, event))
            .unwrap_or_default()
    }

    fn perform(&mut self, cmd: GreetCmd) -> Option<GreetEvent> {
        let login = self.login.as_mut()?;
        match cmd {
            GreetCmd::Greetd(request) => return Some(login.ask_greetd(request)),
            GreetCmd::Ui(cmd) => {
                cmd.show(&mut login.snapshot);
                for output in self.outputs.connected_mut() {
                    cmd.show(&mut output.window);
                }
            }
            GreetCmd::SelectedUser { .. } => {
                for output in self.outputs.connected_mut() {
                    login.show_user(&mut output.window);
                }
            }
            GreetCmd::SelectedSession(index) => {
                for output in self.outputs.connected_mut() {
                    output.window.set_session_index(index);
                }
            }
            GreetCmd::Power(action) => self.record(format!("login: power {action:?}, simulated")),
            GreetCmd::Journal(line) => self.record(format!("login: {line}")),
            GreetCmd::Failed(error) => self.record(format!("login: failed: {error}")),
            GreetCmd::SignedIn { automatic } => {
                let session = login.session();
                self.record(format!(
                    "login: signed in, session {session}, automatic {automatic}"
                ));
            }
        }
        None
    }
}

impl ApplicationHandler<UserCommand> for Simulator {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let attributes = WindowAttributes::default()
            .with_title(self.title())
            .with_resizable(false)
            .with_inner_size(PhysicalSize::new(WIDTH, HEIGHT));
        let window = Arc::new(event_loop.create_window(attributes).expect("create window"));
        let context = Context::new(window.clone()).expect("softbuffer context");
        let surface = Surface::new(&context, window.clone()).expect("softbuffer surface");
        self.window = Some(window);
        self.context = Some(context);
        self.surface = Some(surface);
        self.arm_input();
        self.redraw();
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        window_id: WindowId,
        event: WindowEvent,
    ) {
        let _ = window_id;
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::RedrawRequested => self.render(),
            WindowEvent::CursorMoved { position, .. } => {
                let (x, y) = self.canvas_position(position);
                self.pointer_moved(x, y);
            }
            WindowEvent::MouseInput { state, button, .. } => {
                let pressed = state == ElementState::Pressed;
                if button == MouseButton::Left && pressed {
                    let x = self.pointer.x.max(0.0) as u32;
                    let y = self.pointer.y.max(0.0) as u32;
                    if x < 56 && y < 56 {
                        self.execute_or_record(ControlCommand::Drawer(None));
                        return;
                    }
                    if self.drawer_open && x < board::WIDTH {
                        self.board_click();
                        return;
                    }
                }
                if pressed && self.hovered.is_none() {
                    return;
                }
                let button = match button {
                    MouseButton::Left => 0x110,
                    MouseButton::Right => 0x111,
                    MouseButton::Middle => 0x112,
                    MouseButton::Back => 0x116,
                    MouseButton::Forward => 0x115,
                    MouseButton::Other(value) => u32::from(value),
                };
                self.accept_warning_input = true;
                self.dispatch(InputEvent::PointerButton { button, pressed });
                self.accept_warning_input = false;
            }
            WindowEvent::KeyboardInput { event, .. } => {
                let pressed = event.state == ElementState::Pressed;
                if pressed && let Some(command) = self.shortcut(&event.logical_key) {
                    self.execute_or_record(command);
                    return;
                }
                let (keysym, utf8) = key_event(&event.logical_key);
                self.accept_warning_input = true;
                self.dispatch(InputEvent::Key {
                    keysym,
                    utf8,
                    pressed,
                });
                self.accept_warning_input = false;
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        if self.wake_at.is_some_and(|at| Instant::now() < at) {
            return;
        }
        vigil_ui::advance_timers();
        self.update();
        let wanted = (self.stage(), self.outputs.revision());
        if self.outputs.needs_present() || self.composed != Some(wanted) {
            self.redraw();
        }
        let flow = self.flow.as_ref().and_then(LockFlow::next_wake);
        let wait = [
            flow.filter(|_| !self.paused),
            self.outputs.animating().then_some(ANIMATION_FRAME),
            vigil_ui::duration_until_next_timer_update(),
        ];
        self.wake_at = wait
            .into_iter()
            .flatten()
            .min()
            .map(|delay| Instant::now() + delay);
        event_loop.set_control_flow(
            self.wake_at
                .map_or(ControlFlow::Wait, ControlFlow::WaitUntil),
        );
    }

    fn user_event(&mut self, _event_loop: &ActiveEventLoop, event: UserCommand) {
        match control::parse(&event.0).and_then(|command| self.execute(command)) {
            Ok(export) => self.pending_acks.push(PendingAck {
                sender: event.1,
                export,
            }),
            Err(error) => {
                self.record(format!("command rejected: {error}"));
                let _ = event.1.send(Err(error));
            }
        }
    }
}

fn start_control_socket(path: PathBuf, proxy: winit::event_loop::EventLoopProxy<UserCommand>) {
    if let Ok(metadata) = fs::symlink_metadata(&path) {
        if !metadata.file_type().is_socket() {
            usage(&format!("control path is not a socket: {}", path.display()));
        }
        fs::remove_file(&path)
            .unwrap_or_else(|error| usage(&format!("cannot replace control socket: {error}")));
    }
    let listener = UnixListener::bind(&path)
        .unwrap_or_else(|error| usage(&format!("cannot bind control socket: {error}")));
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut command = String::new();
            if stream.read_to_string(&mut command).is_ok() && !command.trim().is_empty() {
                let (done_tx, done_rx) = std::sync::mpsc::sync_channel(0);
                if proxy
                    .send_event(UserCommand(command.trim().to_owned(), done_tx))
                    .is_ok()
                {
                    match done_rx.recv_timeout(Duration::from_secs(2)) {
                        Ok(Ok(())) => {
                            let _ = stream.write_all(b"applied\n");
                        }
                        Ok(Err(error)) => {
                            let _ = writeln!(stream, "rejected: {error}");
                        }
                        Err(_) => {
                            let _ = stream.write_all(b"failed: presentation timeout\n");
                        }
                    }
                } else {
                    let _ = stream.write_all(b"failed: simulator unavailable\n");
                }
            }
        }
    });
}

fn key_event(key: &Key) -> (u32, Option<KeyText>) {
    match key {
        Key::Character(text) => {
            let text = text.to_string();
            let keysym = text.chars().next().map_or(0, u32::from);
            (keysym, Some(text.into()))
        }
        Key::Named(NamedKey::Enter) => (0xff0d, Some("\r".into())),
        Key::Named(NamedKey::Tab) => (0xff09, Some("\t".into())),
        Key::Named(NamedKey::Backspace) => (0xff08, None),
        Key::Named(NamedKey::Escape) => (0xff1b, None),
        Key::Named(NamedKey::ArrowLeft) => (0xff51, None),
        Key::Named(NamedKey::ArrowUp) => (0xff52, None),
        Key::Named(NamedKey::ArrowRight) => (0xff53, None),
        Key::Named(NamedKey::ArrowDown) => (0xff54, None),
        Key::Named(NamedKey::Space) => (0x20, Some(" ".into())),
        Key::Named(NamedKey::F8) => (0xffc5, None),
        Key::Named(NamedKey::Shift) => (0xffe1, None),
        Key::Named(NamedKey::Control) => (0xffe3, None),
        Key::Named(NamedKey::Alt) => (0xffe9, None),
        Key::Named(NamedKey::Super) => (0xffeb, None),
        _ => (0, None),
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ScenarioFixture {
    mode: String,
    #[serde(default)]
    at_ms: u64,
    #[serde(default)]
    commands: Vec<String>,
    expect_mode: Option<String>,
    expect_login: Option<String>,
    expect_phase: Option<String>,
    expect_frost: Option<f32>,
    expect_wallpaper: Option<f32>,
}

#[derive(serde::Serialize)]
struct ScenarioResult {
    mode: String,
    warning_phase: Option<String>,
    login: Option<LoginState>,
    time_ms: u128,
    frost: f32,
    wallpaper: f32,
    panel_visible: bool,
    outputs: Vec<OutputState>,
    frame_hash: String,
    trace: Vec<String>,
}

fn frame_hash(frame: &[u32]) -> String {
    let mut hash = 0xcbf29ce484222325_u64;
    for byte in frame.iter().flat_map(|pixel| pixel.to_le_bytes()) {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("{hash:016x}")
}

fn play_scenario(platform: VigilPlatform, source: &str) -> Result<ScenarioResult, String> {
    let fixture: ScenarioFixture =
        toml::from_str(source).map_err(|error| format!("parse scenario: {error}"))?;
    let mode = Mode::parse(&fixture.mode)
        .ok_or_else(|| format!("scenario has unknown mode {:?}", fixture.mode))?;
    let at = Duration::from_millis(fixture.at_ms);
    let mut simulator = Simulator::new(mode, platform, true, at, None, None);
    simulator.update();
    simulator.settle();
    for command in &fixture.commands {
        let export = control::parse(command)
            .and_then(|command| simulator.execute(command))
            .map_err(|error| format!("scenario command {command:?}: {error}"))?;
        simulator.settle();
        if let Some(path) = export {
            simulator.export(&path)?;
        }
    }
    let mode = format!("{:?}", simulator.mode);
    let phase = simulator.warning_phase();
    if let Some(expected) = fixture.expect_mode.as_deref()
        && !mode.eq_ignore_ascii_case(expected)
    {
        return Err(format!("expected mode {expected:?}, got {mode:?}"));
    }
    if let Some(expected) = fixture.expect_phase.as_deref()
        && phase.as_deref() != Some(expected)
    {
        return Err(format!("expected phase {expected:?}, got {phase:?}"));
    }
    let login = simulator.login_state();
    let login_phase = login.as_ref().map(|login| login.phase);
    if let Some(expected) = fixture.expect_login.as_deref()
        && login_phase != Some(expected)
    {
        return Err(format!("expected login {expected:?}, got {login_phase:?}"));
    }
    let (frost, wallpaper) = simulator.progress;
    for (label, expected, actual) in [
        ("frost", fixture.expect_frost, frost),
        ("wallpaper", fixture.expect_wallpaper, wallpaper),
    ] {
        if let Some(expected) = expected
            && (expected - actual).abs() > 0.001
        {
            return Err(format!("expected {label} {expected:.3}, got {actual:.3}"));
        }
    }
    Ok(ScenarioResult {
        mode,
        warning_phase: phase,
        login,
        frost,
        wallpaper,
        panel_visible: simulator.outputs.panel_visible(),
        time_ms: simulator.sim_now.as_millis(),
        outputs: simulator.outputs.states(),
        frame_hash: frame_hash(&simulator.frame()),
        trace: simulator.trace.borrow().clone(),
    })
}

fn run_scenario(platform: VigilPlatform, path: &Path) -> Result<(), String> {
    let source = fs::read_to_string(path)
        .map_err(|error| format!("read scenario {}: {error}", path.display()))?;
    let result =
        play_scenario(platform, &source).map_err(|error| format!("{}: {error}", path.display()))?;
    vigil_log::out!(
        "{}",
        serde_json::to_string_pretty(&result).map_err(|error| error.to_string())?
    );
    Ok(())
}

fn main() {
    vigil_secret::exit_on_panic();
    if let Err(e) = vigil_secret::deny_memory_dumps() {
        vigil_log::say!("vigil-sim: could not keep memory out of core dumps: {e}");
    }
    let args = SimArgs::parse();
    let preview = args.config.as_deref().map(load_preview_config);
    let platform = VigilPlatform::install().expect("install Vigil Slint platform");
    if let Some(path) = args.scenario.as_deref() {
        if let Err(error) = run_scenario(platform, path) {
            vigil_log::say!("vigil-sim: {error}");
            std::process::exit(2);
        }
        return;
    }
    let event_loop = EventLoop::<UserCommand>::with_user_event()
        .build()
        .expect("create event loop");
    if let Some(path) = args.control_socket.clone() {
        start_control_socket(path, event_loop.create_proxy());
    }
    let mut simulator = Simulator::new(
        args.mode,
        platform,
        args.paused,
        args.at,
        args.state_file,
        preview,
    );
    event_loop.run_app(&mut simulator).expect("run simulator");
}
