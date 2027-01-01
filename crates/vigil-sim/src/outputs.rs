use std::rc::Rc;

use vigil_core::{FrameTarget, InputEvent, OutputId, UiMessage};
use vigil_theme::Theme;
use vigil_ui::{OutputWindow, VigilPlatform};

use crate::scene::Scene;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OutputSpec {
    pub connector: &'static str,
    pub position: (i32, i32),
    pub panel: (u32, u32),
    pub scale: f32,
    pub transform: u8,
}

impl OutputSpec {
    pub fn scene(&self) -> (u32, u32) {
        let (width, height) = self.panel;
        if self.transform % 2 == 1 {
            (height, width)
        } else {
            (width, height)
        }
    }

    pub fn logical(&self) -> (i32, i32) {
        let (width, height) = self.scene();
        let logical = |pixels: u32| (f64::from(pixels) / f64::from(self.scale)).round() as i32;
        (logical(width), logical(height))
    }

    fn shifted(self, (x, y): (i32, i32)) -> Self {
        Self {
            position: (self.position.0 - x, self.position.1 - y),
            ..self
        }
    }
}

#[derive(Debug, PartialEq)]
pub struct Preset {
    pub name: &'static str,
    pub label: &'static str,
    pub connected: &'static [OutputSpec],
    pub spare: &'static [OutputSpec],
}

const LAPTOP: OutputSpec = OutputSpec {
    connector: "eDP-1",
    position: (0, 0),
    panel: (1280, 800),
    scale: 1.0,
    transform: 0,
};

const fn landscape(connector: &'static str, x: i32) -> OutputSpec {
    OutputSpec {
        connector,
        position: (x, 0),
        panel: (1920, 1080),
        scale: 1.0,
        transform: 0,
    }
}

pub static PRESETS: [Preset; 5] = [
    Preset {
        name: "laptop-only",
        label: "LAPTOP ONLY",
        connected: &[LAPTOP],
        spare: &[landscape("DP-1", 1280)],
    },
    Preset {
        name: "dual-landscape",
        label: "DUAL LANDSCAPE",
        connected: &[landscape("DP-1", 0), landscape("DP-2", 1920)],
        spare: &[landscape("HDMI-A-1", 3840)],
    },
    Preset {
        name: "portrait-landscape",
        label: "PORTRAIT + WIDE",
        connected: &[
            OutputSpec {
                transform: 1,
                ..landscape("DP-1", 0)
            },
            landscape("DP-2", 1080),
        ],
        spare: &[landscape("HDMI-A-1", 3000)],
    },
    Preset {
        name: "fractional",
        label: "FRACTIONAL SCALE",
        connected: &[
            OutputSpec {
                panel: (2560, 1600),
                scale: 1.5,
                ..LAPTOP
            },
            landscape("DP-1", 1707),
        ],
        spare: &[landscape("HDMI-A-1", 3627)],
    },
    Preset {
        name: "hotplug",
        label: "HOTPLUG SPARE",
        connected: &[LAPTOP],
        spare: &[landscape("DP-1", 1280)],
    },
];

impl Preset {
    pub fn named(name: &str) -> Option<&'static Self> {
        PRESETS.iter().find(|preset| preset.name == name)
    }
}

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct OutputState {
    pub connector: &'static str,
    pub position: (i32, i32),
    pub panel_size: (u32, u32),
    pub scene_size: (u32, u32),
    pub scale: f32,
    pub transform: u8,
    pub origin: bool,
    pub focused: bool,
    pub panel_visible: bool,
}

pub struct VirtualOutput {
    pub id: OutputId,
    pub spec: OutputSpec,
    pub window: OutputWindow,
    pub pixels: Vec<u8>,
    pub scene: Scene,
    panel_visible: Option<bool>,
}

pub struct Outputs {
    platform: VigilPlatform,
    theme: Theme,
    messages: Rc<dyn Fn(UiMessage)>,
    preset: &'static Preset,
    connected: Vec<VirtualOutput>,
    spares: Vec<OutputSpec>,
    panel: usize,
    panel_shown: bool,
    opened: u32,
    revision: u64,
}

impl Outputs {
    pub fn new(platform: VigilPlatform, messages: Rc<dyn Fn(UiMessage)>) -> Self {
        let mut outputs = Self {
            platform,
            theme: Theme::load_or_default(None),
            messages,
            preset: &PRESETS[0],
            connected: Vec::new(),
            spares: Vec::new(),
            panel: 0,
            panel_shown: true,
            opened: 0,
            revision: 0,
        };
        outputs.load(&PRESETS[0]);
        outputs
    }

    pub fn load(&mut self, preset: &'static Preset) {
        self.preset = preset;
        self.connected.clear();
        self.spares = preset.spare.to_vec();
        self.panel = 0;
        for spec in preset.connected {
            self.connect(*spec);
        }
    }

    pub fn rebuild(&mut self) {
        for at in 0..self.connected.len() {
            let VirtualOutput { id, spec, .. } = self.connected[at];
            self.connected[at] = self.open(id, spec);
        }
        self.apply_panel();
    }

    pub fn plug(&mut self) -> Option<&'static str> {
        if self.spares.is_empty() {
            return None;
        }
        let spec = self.spares.remove(0);
        self.connect(spec);
        Some(spec.connector)
    }

    pub fn unplug(&mut self, index: usize) -> &'static str {
        let gone = self.connected.remove(index);
        self.spares.insert(0, gone.spec);
        if self.panel >= self.connected.len() {
            self.panel = 0;
        }
        self.apply_panel();
        gone.spec.connector
    }

    pub fn focus(&mut self, index: usize) {
        if index != self.panel {
            self.panel = index;
            self.apply_panel();
        }
    }

    pub fn set_origin(&mut self, index: usize) {
        let origin = self.connected[index].spec.position;
        for output in &mut self.connected {
            output.spec = output.spec.shifted(origin);
        }
        for spare in &mut self.spares {
            *spare = spare.shifted(origin);
        }
        self.focus_origin();
        self.apply_panel();
    }

    pub fn show_panel(&mut self, shown: bool) {
        self.panel_shown = shown;
        self.apply_panel();
    }

    fn connect(&mut self, spec: OutputSpec) {
        self.opened += 1;
        let output = self.open(OutputId(self.opened), spec);
        self.connected.push(output);
        self.focus_origin();
        self.apply_panel();
    }

    fn open(&self, id: OutputId, spec: OutputSpec) -> VirtualOutput {
        let component = self
            .theme
            .instantiate()
            .expect("instantiate embedded theme");
        let adapter = self.platform.claim_last_adapter().expect("theme adapter");
        let (width, height) = spec.panel;
        let mut window = OutputWindow::with_transform(
            id,
            width,
            height,
            spec.scale,
            spec.transform,
            adapter,
            component,
        )
        .expect("create simulated output");
        window.set_cursor_visible(false);
        window.set_clock("13:37");
        window.set_user_name("alice");
        vigil_ui::apply_kit_tokens_from_disk(&mut window, "dark");
        window.on_ui_message(self.messages.clone());
        VirtualOutput {
            id,
            spec,
            window,
            pixels: vec![0; width as usize * height as usize * 4],
            scene: Scene::default(),
            panel_visible: None,
        }
    }

    fn focus_origin(&mut self) {
        if let Some(index) = self.origin() {
            self.panel = index;
        }
    }

    fn apply_panel(&mut self) {
        for (index, output) in self.connected.iter_mut().enumerate() {
            let visible = self.panel_shown && index == self.panel;
            if output.panel_visible != Some(visible) {
                output.window.set_panel_visible(visible);
                output.panel_visible = Some(visible);
            }
        }
        self.revision += 1;
    }

    pub fn preset(&self) -> &'static Preset {
        self.preset
    }

    pub fn connected(&self) -> &[VirtualOutput] {
        &self.connected
    }

    pub fn connected_mut(&mut self) -> impl Iterator<Item = &mut VirtualOutput> {
        self.connected.iter_mut()
    }

    pub fn specs(&self) -> Vec<OutputSpec> {
        self.connected.iter().map(|output| output.spec).collect()
    }

    pub fn has_spare(&self) -> bool {
        !self.spares.is_empty()
    }

    pub fn named(&self, connector: &str) -> Option<usize> {
        self.connected
            .iter()
            .position(|output| output.spec.connector == connector)
    }

    pub fn origin(&self) -> Option<usize> {
        self.connected
            .iter()
            .position(|output| output.spec.position == (0, 0))
    }

    pub fn focused(&self) -> Option<usize> {
        (self.panel < self.connected.len()).then_some(self.panel)
    }

    pub fn states(&self) -> Vec<OutputState> {
        self.connected
            .iter()
            .enumerate()
            .map(|(index, output)| OutputState {
                connector: output.spec.connector,
                position: output.spec.position,
                panel_size: output.window.panel_size(),
                scene_size: output.window.scene_size(),
                scale: output.spec.scale,
                transform: output.spec.transform,
                origin: self.origin() == Some(index),
                focused: self.focused() == Some(index),
                panel_visible: output.panel_visible == Some(true),
            })
            .collect()
    }

    pub fn panel_visible(&self) -> bool {
        self.connected
            .iter()
            .any(|output| output.panel_visible == Some(true))
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn dispatch(&mut self, event: InputEvent) {
        if let Some(output) = self.connected.get_mut(self.panel) {
            output.window.dispatch(event);
        }
    }

    pub fn field_focused(&self) -> bool {
        self.connected
            .get(self.panel)
            .is_some_and(|output| output.window.field_focused())
    }

    pub fn render(&mut self) {
        for output in &mut self.connected {
            let (width, height) = output.spec.panel;
            let drew = output.window.render_if_needed(FrameTarget {
                buffer: &mut output.pixels,
                width,
                height,
                stride: width as usize * 4,
                damage: None,
            });
            self.revision += u64::from(drew);
        }
    }

    pub fn needs_present(&mut self) -> bool {
        self.connected
            .iter_mut()
            .any(|output| output.window.scene_needs_present())
    }

    pub fn animating(&self) -> bool {
        self.connected
            .iter()
            .any(|output| output.window.slint_window().has_active_animations())
    }
}
