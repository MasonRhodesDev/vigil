use vigil_core::AuthUi;
use vigil_flow::ElementSample;
use vigil_ui::OutputWindow;

use crate::Mode;
use crate::backdrop::{Backdrops, Blend};

pub struct Look<'a> {
    pub mode: Mode,
    pub blend: Option<Blend>,
    pub elements: &'a [ElementSample],
    pub banner: String,
}

impl Look<'_> {
    fn power(&self) -> bool {
        match self.mode {
            Mode::Login => true,
            Mode::Lock => false,
            Mode::Warning => self
                .elements
                .iter()
                .any(|element| element.selector == "power" && element.progress > 0.001),
        }
    }
}

#[derive(Default)]
pub struct Scene {
    mode: Option<Mode>,
    blend: Option<Blend>,
    elements: Vec<ElementSample>,
    banner: String,
    power: Option<bool>,
}

impl Scene {
    pub fn show(&mut self, window: &mut OutputWindow, look: &Look<'_>, backdrops: &mut Backdrops) {
        if self.mode != Some(look.mode) {
            dress(window, look.mode);
            self.mode = Some(look.mode);
        }
        if self.power != Some(look.power()) {
            window.set_power_visible(look.power());
            self.power = Some(look.power());
        }
        if self.banner != look.banner {
            window.set_status_banner(&look.banner);
            self.banner.clone_from(&look.banner);
        }
        if self.elements != look.elements {
            for element in look.elements {
                window.set_warning_element(&element.selector, element.progress);
            }
            self.elements = look.elements.to_vec();
        }
        if let Some(blend) = look.blend
            && self.blend != Some(blend)
        {
            let (width, height) = window.scene_size();
            window.set_background_pixels(backdrops.frame((width, height), blend), width, height);
            self.blend = Some(blend);
        }
    }
}

fn dress(window: &mut OutputWindow, mode: Mode) {
    match mode {
        Mode::Login => {
            window.set_users(&["alice".into(), "Manual entry".into()]);
            window.set_user_index(0);
            window.set_sessions(&["Hyprland".into(), "Test session".into()]);
            window.set_session_index(0);
            window.show_prompt("Password:", true);
        }
        Mode::Lock => {
            window.set_users(&["alice".into()]);
            window.set_sessions(&[]);
            window.show_prompt("Password:", true);
        }
        Mode::Warning => {
            window.set_users(&[]);
            window.set_sessions(&[]);
            window.show_info("SIMULATED WARNING, press any key to cancel");
        }
    }
}
