#![forbid(unsafe_code)]
use std::cell::RefCell;
use std::rc::Rc;

use slint::PhysicalSize;
use slint::platform::{Platform, WindowAdapter};
use vigil_gl::{GlContext, GlWindow};
use vigil_theme::Theme;

const W: u32 = 1280;
const H: u32 = 800;

struct GlPlatform {
    window: RefCell<Option<Rc<GlWindow>>>,
}

impl Platform for GlPlatform {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, slint::PlatformError> {
        self.window
            .borrow()
            .clone()
            .map(|w| w as Rc<dyn WindowAdapter>)
            .ok_or_else(|| slint::PlatformError::Other("no window".into()))
    }
}

fn main() {
    let node = std::env::var("VIGIL_GL_NODE").unwrap_or_else(|_| "/dev/dri/renderD128".into());

    let context = GlContext::open(std::path::Path::new(&node)).expect("gl context");
    vigil_log::out!("egl context on {node}: ok");

    let window = GlWindow::new(context, PhysicalSize::new(W, H)).expect("window");
    window.set_size(PhysicalSize::new(W, H));
    slint::platform::set_platform(Box::new(GlPlatform {
        window: RefCell::new(Some(window.clone())),
    }))
    .expect("set platform");
    vigil_log::out!("slint platform + femtovg window adapter: ok");

    Theme::load_or_default(None)
        .instantiate()
        .expect("instantiate");
    vigil_log::out!("default theme compiles and instantiates under femtovg: ok");
    vigil_log::out!("\nscanout is not wired up yet: see the crate docs (issue #17)");
}
