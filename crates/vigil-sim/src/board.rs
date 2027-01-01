use vigil_core::Rect;

use crate::control::{ControlCommand, Moment, Pick};
use crate::draw::{GLYPH, draw_text, fill_rect};
use crate::login::Start;
use crate::outputs::{PRESETS, Preset};
use crate::{HEIGHT, Mode};

pub const WIDTH: u32 = 420;

const EDGE: u32 = 24;
const TOP: u32 = 80;
const COLUMNS: u32 = 2;
const BUTTON: (u32, u32) = (180, 30);
const GAP: (u32, u32) = (12, 6);
const HEADING: u32 = 26;
const PADDING: u32 = 12;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Section {
    State,
    Login,
    Preset,
    Moment,
    Controls,
}

impl Section {
    const fn title(self) -> &'static str {
        match self {
            Self::State => "STATE",
            Self::Login => "LOGIN STARTS WITH",
            Self::Preset => "PRESET",
            Self::Moment => "JUMP TO",
            Self::Controls => "CONTROLS",
        }
    }
}

pub struct Item {
    pub section: Section,
    pub label: &'static str,
    pub command: ControlCommand,
}

const fn preset(index: usize) -> Item {
    let preset = &PRESETS[index];
    item(
        Section::Preset,
        preset.label,
        ControlCommand::Preset(preset),
    )
}

const fn login(label: &'static str, start: Start) -> Item {
    item(Section::Login, label, ControlCommand::Login(start))
}

const fn moment(label: &'static str, moment: Moment) -> Item {
    item(Section::Moment, label, ControlCommand::Goto(moment))
}

const fn control(label: &'static str, command: ControlCommand) -> Item {
    item(Section::Controls, label, command)
}

const fn item(section: Section, label: &'static str, command: ControlCommand) -> Item {
    Item {
        section,
        label,
        command,
    }
}

pub static ITEMS: &[Item] = &[
    item(Section::State, "LOGIN", ControlCommand::State(Mode::Login)),
    item(Section::State, "LOCK", ControlCommand::State(Mode::Lock)),
    item(
        Section::State,
        "IDLE WARNING",
        ControlCommand::State(Mode::Warning),
    ),
    login("ACCOUNT LIST", Start::Listed),
    login("NAME ONLY", Start::Name),
    login("FIXED ACCOUNT", Start::Fixed),
    login("LOGIN PAUSED", Start::Paused),
    login("NOTHING TO ASK", Start::Unasked),
    preset(0),
    preset(1),
    preset(2),
    preset(3),
    preset(4),
    moment("FROST", Moment::Frost),
    moment("HOLD", Moment::Hold),
    moment("WALLPAPER", Moment::Wallpaper),
    moment("COMMITTING", Moment::Committing),
    moment("LOCKED", Moment::Locked),
    control("RESTART TIMELINE", ControlCommand::Restart),
    control("PAUSE / RESUME", ControlCommand::Pause(None)),
    control("+ 1 SECOND", ControlCommand::Advance(1000)),
    control("COMMIT NOW", ControlCommand::Commit),
    control("CANCEL INPUT", ControlCommand::Cancel),
    control("TOGGLE BLUR", ControlCommand::Blur(None)),
    control("PLUG OUTPUT", ControlCommand::Hotplug),
    control("UNPLUG OUTPUT", ControlCommand::Unplug(None)),
    control("NEXT FOCUS", ControlCommand::Focus(Pick::Next)),
    control("NEXT ORIGIN", ControlCommand::Origin(Pick::Next)),
];

pub struct Status {
    pub mode: Mode,
    pub preset: &'static Preset,
    pub paused: bool,
    pub blur: bool,
}

impl Status {
    fn holds(&self, command: &ControlCommand) -> bool {
        match command {
            ControlCommand::State(mode) => *mode == self.mode,
            ControlCommand::Preset(preset) => preset.name == self.preset.name,
            ControlCommand::Pause(None) => self.paused,
            ControlCommand::Blur(None) => self.blur,
            _ => false,
        }
    }
}

pub struct Button {
    pub item: &'static Item,
    pub area: Rect,
    pub heads_section: bool,
}

pub fn buttons() -> Vec<Button> {
    let mut placed: Vec<Button> = Vec::with_capacity(ITEMS.len());
    let mut top = TOP;
    let mut column = 0;
    for item in ITEMS {
        let heads_section = placed
            .last()
            .is_none_or(|above| above.item.section != item.section);
        if heads_section {
            if let Some(above) = placed.last() {
                top = above.area.bottom() + GAP.1;
            }
            top += HEADING;
            column = 0;
        } else if column == COLUMNS {
            top += BUTTON.1 + GAP.1;
            column = 0;
        }
        placed.push(Button {
            item,
            area: Rect::new(EDGE + column * (BUTTON.0 + GAP.0), top, BUTTON.0, BUTTON.1),
            heads_section,
        });
        column += 1;
    }
    placed
}

pub fn hit(x: u32, y: u32) -> Option<&'static ControlCommand> {
    let point = Rect::new(x, y, 1, 1);
    buttons()
        .into_iter()
        .find(|button| button.area.contains(&point))
        .map(|button| &button.item.command)
}

pub fn draw_hamburger(canvas: &mut [u32]) {
    fill_rect(canvas, Rect::new(12, 12, 44, 40), 0x00_251f1c);
    for y in [21, 27, 33] {
        fill_rect(canvas, Rect::new(22, y, 20, 2), 0x00_fff5ee);
    }
}

pub fn draw(canvas: &mut [u32], status: &Status) {
    fill_rect(canvas, Rect::new(0, 0, WIDTH, HEIGHT), 0x00_110e0c);
    draw_text(canvas, (EDGE, 22), "VIGIL SIMULATION", 0x00_ffb77a, 2);
    draw_text(
        canvas,
        (EDGE, 52),
        "HOST SESSION UNAFFECTED",
        0x00_b7ada6,
        1,
    );
    for button in buttons() {
        let area = button.area;
        if button.heads_section {
            let title = button.item.section.title();
            draw_text(canvas, (area.x, area.y - 14), title, 0x00_f4eee9, 1);
        }
        let color = if status.holds(&button.item.command) {
            0x00_a95f2c
        } else {
            0x00_352b26
        };
        fill_rect(canvas, area, color);
        let text = (area.x + PADDING, area.y + (BUTTON.1 - GLYPH) / 2);
        draw_text(canvas, text, button.item.label, 0x00_fff5ee, 1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::WIDTH as CANVAS_WIDTH;

    #[test]
    fn every_button_is_drawn_on_the_board_where_a_click_runs_its_command() {
        let status = Status {
            mode: Mode::Login,
            preset: &PRESETS[0],
            paused: false,
            blur: false,
        };
        let mut canvas = vec![0_u32; (CANVAS_WIDTH * HEIGHT) as usize];
        draw(&mut canvas, &status);
        let bare = canvas[(CANVAS_WIDTH * (HEIGHT - 1)) as usize];
        let mut owner = vec![None; canvas.len()];
        for (index, button) in buttons().iter().enumerate() {
            let area = button.area;
            assert!(
                area.right() <= WIDTH && area.bottom() <= HEIGHT,
                "{} runs off the board",
                button.item.label
            );
            let text = button.item.label.len() as u32 * GLYPH;
            assert!(
                PADDING + text <= area.w,
                "{} overflows its button",
                button.item.label
            );
            for y in area.y..area.bottom() {
                for x in area.x..area.right() {
                    let at = (y * CANVAS_WIDTH + x) as usize;
                    assert_ne!(canvas[at], bare, "{} is not drawn", button.item.label);
                    assert_eq!(owner[at].replace(index), None, "two buttons share a pixel");
                    assert_eq!(hit(x, y), Some(&ITEMS[index].command));
                }
            }
        }
        for y in 0..HEIGHT {
            for x in 0..WIDTH {
                if owner[(y * CANVAS_WIDTH + x) as usize].is_none() {
                    assert_eq!(hit(x, y), None, "a click beside every button ran one");
                }
            }
        }
    }
}
