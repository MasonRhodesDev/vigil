use std::path::PathBuf;
use std::time::Duration;

use vigil_config::{LockWarning, WarningAnimation, WarningKeyframe};
use vigil_core::PowerAction;

use crate::Mode;
use crate::login::Start;
use crate::outputs::Preset;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Moment {
    Frost,
    Hold,
    Wallpaper,
    Committing,
    Locked,
}

impl Moment {
    pub const ALL: [Self; 5] = [
        Self::Frost,
        Self::Hold,
        Self::Wallpaper,
        Self::Committing,
        Self::Locked,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Frost => "frost",
            Self::Hold => "hold",
            Self::Wallpaper => "wallpaper",
            Self::Committing => "committing",
            Self::Locked => "locked",
        }
    }

    pub fn stops(self, warning: &LockWarning) -> Result<Vec<Duration>, String> {
        let wallpaper = warning.duration_ms.saturating_sub(warning.wallpaper_in_ms);
        let commit = wallpaper + warning.wallpaper_in_ms;
        let midpoint = |from: u64, to: u64| {
            if from < to {
                Ok(vec![Duration::from_millis(from + (to - from) / 2)])
            } else {
                Err(format!("this warning policy has no {} phase", self.name()))
            }
        };
        match self {
            Self::Frost => midpoint(0, warning.frost_in_ms.min(commit)),
            Self::Hold => midpoint(warning.frost_in_ms, wallpaper),
            Self::Wallpaper => midpoint(wallpaper, commit),
            Self::Committing => Ok(vec![Duration::from_millis(commit)]),
            Self::Locked => {
                let commit = Duration::from_millis(commit);
                Ok(vec![commit, commit + entrance(warning) / 2])
            }
        }
    }
}

fn entrance(warning: &LockWarning) -> Duration {
    let gui = &warning.gui;
    gui.element
        .iter()
        .map(|element| {
            let length = element.offset_ms.saturating_add(element.duration_ms);
            (element.start, element.kind, length)
        })
        .chain([(
            gui.start,
            gui.kind,
            gui.offset_ms.saturating_add(gui.duration_ms),
        )])
        .filter(|(start, kind, _)| {
            *start == WarningKeyframe::Locked && *kind != WarningAnimation::None
        })
        .map(|(_, _, length)| Duration::from_millis(length))
        .max()
        .unwrap_or_default()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pick {
    Next,
    Connector(String),
}

impl Pick {
    fn parse(word: &str) -> Self {
        match word {
            "next" => Self::Next,
            connector => Self::Connector(connector.to_owned()),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoginKey {
    Enter,
    Escape,
    Tab,
}

fn row(word: &str) -> Result<usize, String> {
    word.parse()
        .map_err(|_| format!("invalid row number {word:?}"))
}

#[derive(Debug, Clone, PartialEq)]
pub enum ControlCommand {
    State(Mode),
    LockWait,
    Login(Start),
    Type(String),
    Press(LoginKey),
    User(usize),
    Session(usize),
    Power(PowerAction),
    Restart,
    Pause(Option<bool>),
    Advance(u64),
    Commit,
    Cancel,
    Goto(Moment),
    Preset(&'static Preset),
    Hotplug,
    Unplug(Option<String>),
    Focus(Pick),
    Origin(Pick),
    Blur(Option<bool>),
    Drawer(Option<bool>),
    Export(PathBuf),
}

pub fn parse(command: &str) -> Result<ControlCommand, String> {
    let words = command.split_whitespace().collect::<Vec<_>>();
    match words.as_slice() {
        ["state", mode] => Mode::parse(mode)
            .map(ControlCommand::State)
            .ok_or_else(|| format!("unknown state {mode:?}")),
        ["lock", "--wait"] => Ok(ControlCommand::LockWait),
        ["login", start] => Start::parse(start)
            .map(ControlCommand::Login)
            .ok_or_else(|| format!("unknown login start {start:?}")),
        ["type", text] => Ok(ControlCommand::Type((*text).to_owned())),
        ["press", "enter"] => Ok(ControlCommand::Press(LoginKey::Enter)),
        ["press", "escape"] => Ok(ControlCommand::Press(LoginKey::Escape)),
        ["press", "tab"] => Ok(ControlCommand::Press(LoginKey::Tab)),
        ["user", index] => row(index).map(ControlCommand::User),
        ["session", index] => row(index).map(ControlCommand::Session),
        ["power", "reboot"] => Ok(ControlCommand::Power(PowerAction::Reboot)),
        ["power", "poweroff"] => Ok(ControlCommand::Power(PowerAction::Poweroff)),
        ["restart"] => Ok(ControlCommand::Restart),
        ["pause"] => Ok(ControlCommand::Pause(Some(true))),
        ["pause", "toggle"] => Ok(ControlCommand::Pause(None)),
        ["resume"] => Ok(ControlCommand::Pause(Some(false))),
        ["advance", ms] => ms
            .parse::<u64>()
            .map(ControlCommand::Advance)
            .map_err(|_| format!("invalid millisecond value {ms:?}")),
        ["commit"] => Ok(ControlCommand::Commit),
        ["cancel"] => Ok(ControlCommand::Cancel),
        ["goto", name] => Moment::ALL
            .into_iter()
            .find(|moment| moment.name() == *name)
            .map(ControlCommand::Goto)
            .ok_or_else(|| format!("unknown moment {name:?}")),
        ["preset", name] => Preset::named(name)
            .map(ControlCommand::Preset)
            .ok_or_else(|| format!("unknown preset {name:?}")),
        ["hotplug"] => Ok(ControlCommand::Hotplug),
        ["unplug"] => Ok(ControlCommand::Unplug(None)),
        ["unplug", connector] => Ok(ControlCommand::Unplug(Some((*connector).to_owned()))),
        ["focus", output] => Ok(ControlCommand::Focus(Pick::parse(output))),
        ["origin", output] => Ok(ControlCommand::Origin(Pick::parse(output))),
        ["blur", "on"] => Ok(ControlCommand::Blur(Some(true))),
        ["blur", "off"] => Ok(ControlCommand::Blur(Some(false))),
        ["blur", "toggle"] => Ok(ControlCommand::Blur(None)),
        ["drawer", "open"] => Ok(ControlCommand::Drawer(Some(true))),
        ["drawer", "close"] => Ok(ControlCommand::Drawer(Some(false))),
        ["drawer", "toggle"] => Ok(ControlCommand::Drawer(None)),
        ["export", path] => Ok(ControlCommand::Export((*path).into())),
        ["export"] => Err("export requires a PNG path".into()),
        [] => Err("empty command".into()),
        [word @ ("type" | "press" | "power"), ..] => Err(format!("invalid {word} command")),
        _ => Err(format!("unknown command {command:?}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn control_parser_accepts_wait_and_rejects_malformed_commands() {
        assert_eq!(parse("lock --wait").unwrap(), ControlCommand::LockWait);
        assert_eq!(parse("advance 125").unwrap(), ControlCommand::Advance(125));
        assert!(parse("advance tomorrow").is_err());
        assert!(parse("lock --maybe").is_err());
        assert!(parse("state locked-ish").is_err());
        assert_eq!(
            parse("export /tmp/frame.png").unwrap(),
            ControlCommand::Export("/tmp/frame.png".into())
        );
        assert!(parse("export").is_err());
    }
}
