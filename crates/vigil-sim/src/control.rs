use std::path::PathBuf;

use crate::Mode;
use crate::outputs::Preset;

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

#[derive(Debug, Clone, PartialEq)]
pub enum ControlCommand {
    State(Mode),
    LockWait,
    Restart,
    Pause(Option<bool>),
    Advance(u64),
    Commit,
    Cancel,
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
