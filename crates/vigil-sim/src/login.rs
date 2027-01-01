use std::time::Duration;

use vigil_flow::{
    GreetCmd, GreetConfig, GreetEvent, GreetFlow, GreetPhase, GreetStart, GreetdReply,
    GreetdRequest, Now, Prompt, SessionChoice,
};
use vigil_ui::{OutputWindow, UiSnapshot};

enum Line {
    Info(&'static str),
    Ask {
        text: &'static str,
        secret: bool,
        answer: &'static str,
    },
    Refuse,
    HangUp,
}

struct Account {
    name: &'static str,
    lines: &'static [Line],
}

const PASSWORD: Line = Line::Ask {
    text: "Password: ",
    secret: true,
    answer: "vigil",
};

static ACCOUNTS: [Account; 4] = [
    Account {
        name: "alice",
        lines: &[PASSWORD],
    },
    Account {
        name: "bob",
        lines: &[
            Line::Info("Touch your security key"),
            Line::Ask {
                text: "Security key PIN: ",
                secret: true,
                answer: "1234",
            },
            Line::Ask {
                text: "Code: ",
                secret: false,
                answer: "42",
            },
        ],
    },
    Account {
        name: "guest",
        lines: &[],
    },
    Account {
        name: "offline",
        lines: &[Line::HangUp],
    },
];

const WRONG_ANSWER: &str = "pam_authenticate: AUTH_ERR";
const MANUAL_ENTRY: &str = "Manual entry";
const SESSIONS: [&str; 3] = ["Hyprland", "Test session", REFUSED_SESSION];
const REFUSED_SESSION: &str = "Broken session";
const NOTICE: &str = "Recent sessions ended right after starting, so automatic login is paused. Press Enter to sign in as alice, or pick an account.";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Start {
    Listed,
    Name,
    Fixed,
    Paused,
    Unasked,
}

impl Start {
    pub fn parse(word: &str) -> Option<Self> {
        match word {
            "listed" => Some(Self::Listed),
            "name" => Some(Self::Name),
            "fixed" => Some(Self::Fixed),
            "paused" => Some(Self::Paused),
            "unasked" => Some(Self::Unasked),
            _ => None,
        }
    }

    fn config(self) -> GreetConfig {
        let alice = || Some(ACCOUNTS[0].name.to_owned());
        let listed = GreetConfig {
            start: GreetStart::Listed { remembered: false },
            users: ACCOUNTS
                .iter()
                .map(|account| Some(account.name.to_owned()))
                .chain([None])
                .collect(),
            default_user: alice(),
            sessions: SESSIONS
                .iter()
                .map(|name| SessionChoice {
                    cmd: vec![(*name).to_owned()],
                    env: Vec::new(),
                })
                .collect(),
            ..GreetConfig::default()
        };
        match self {
            Self::Listed => listed,
            Self::Name => GreetConfig {
                start: GreetStart::NameStage,
                users: Vec::new(),
                default_user: None,
                ..listed
            },
            Self::Fixed => GreetConfig {
                start: GreetStart::FixedUser(ACCOUNTS[0].name.into()),
                users: Vec::new(),
                default_user: None,
                ..listed
            },
            Self::Paused => GreetConfig {
                start: GreetStart::Paused {
                    notice: NOTICE.into(),
                },
                ..listed
            },
            Self::Unasked => GreetConfig {
                selected_user: 2,
                default_user: Some(ACCOUNTS[2].name.into()),
                unprompted_user: Some(ACCOUNTS[2].name.into()),
                ..listed
            },
        }
    }
}

#[derive(Default)]
struct ScriptedGreetd {
    lines: &'static [Line],
}

impl ScriptedGreetd {
    fn reply(&mut self, request: GreetdRequest) -> GreetEvent {
        let reply = match request {
            GreetdRequest::CreateSession(user) => {
                self.lines = ACCOUNTS
                    .iter()
                    .find(|account| account.name == user)
                    .map_or(&[PASSWORD, Line::Refuse], |account| account.lines);
                return self.speak();
            }
            GreetdRequest::Answer(answer) => {
                let right = match (self.lines.first(), answer) {
                    (Some(Line::Info(_)), None) => true,
                    (Some(Line::Ask { answer: right, .. }), Some(given)) => {
                        given == (*right).into()
                    }
                    _ => false,
                };
                if right {
                    self.lines = &self.lines[1..];
                    return self.speak();
                }
                GreetdReply::Refused(WRONG_ANSWER.into())
            }
            GreetdRequest::StartSession(session) if session.cmd == [REFUSED_SESSION] => {
                GreetdReply::Refused("This session could not be started".into())
            }
            GreetdRequest::StartSession(_) | GreetdRequest::CancelSession => GreetdReply::Success,
        };
        GreetEvent::Greetd(reply)
    }

    fn speak(&self) -> GreetEvent {
        GreetEvent::Greetd(match self.lines.first() {
            None => GreetdReply::Success,
            Some(Line::Info(text)) => GreetdReply::Info((*text).into()),
            Some(Line::Ask { text, secret, .. }) => GreetdReply::Question(Prompt {
                text: (*text).into(),
                secret: *secret,
            }),
            Some(Line::Refuse) => GreetdReply::Refused(WRONG_ANSWER.into()),
            Some(Line::HangUp) => {
                return GreetEvent::GreetdLost("greetd closed the connection".into());
            }
        })
    }
}

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct LoginState {
    pub phase: &'static str,
    pub user: Option<String>,
    pub session: &'static str,
    pub prompt: String,
    pub secret: bool,
    pub info: String,
    pub error: String,
}

pub struct Login {
    flow: GreetFlow,
    greetd: ScriptedGreetd,
    pub snapshot: UiSnapshot,
}

impl Login {
    pub fn new(start: Start) -> (Self, Vec<GreetCmd>) {
        let (flow, boot) = GreetFlow::new(start.config());
        let login = Self {
            flow,
            greetd: ScriptedGreetd::default(),
            snapshot: UiSnapshot::default(),
        };
        (login, boot)
    }

    pub fn step(&mut self, elapsed: Duration, event: GreetEvent) -> Vec<GreetCmd> {
        self.flow.step(Now::at(elapsed), event)
    }

    pub fn ask_greetd(&mut self, request: GreetdRequest) -> GreetEvent {
        self.greetd.reply(request)
    }

    pub fn session(&self) -> &'static str {
        SESSIONS[self.flow.selected_session()]
    }

    pub fn dress(&self, window: &mut OutputWindow) {
        let rows: Vec<String> = self
            .flow
            .users()
            .iter()
            .map(|user| user.clone().unwrap_or_else(|| MANUAL_ENTRY.into()))
            .collect();
        window.set_users(&rows);
        window.set_sessions(&SESSIONS.map(str::to_owned));
        window.set_session_index(self.flow.selected_session());
        self.show_user(window);
        self.snapshot.apply(window);
    }

    pub fn show_user(&self, window: &mut OutputWindow) {
        let row = self.flow.selected_user();
        window.set_user_index(row);
        let listed = self.flow.users().get(row).cloned().flatten();
        window.set_user_name(&listed.unwrap_or_default());
    }

    pub fn banner(&self) -> String {
        if self.flow.is_complete() {
            format!("SIMULATED SIGN-IN, {} would start now", self.session())
        } else {
            String::new()
        }
    }

    pub fn state(&self) -> LoginState {
        let (prompt, secret) = self.snapshot.prompt.clone();
        LoginState {
            phase: match self.flow.phase() {
                GreetPhase::Idle => "idle",
                GreetPhase::AwaitingUser => "username",
                GreetPhase::AwaitingCommit => "offered",
                GreetPhase::AwaitingPrompt { .. } => "asked",
                GreetPhase::Complete => "complete",
            },
            user: self.flow.user().map(|user| {
                if self.flow.typed_user() {
                    "<typed>".to_owned()
                } else {
                    user.to_owned()
                }
            }),
            session: self.session(),
            prompt,
            secret,
            info: self.snapshot.info.clone(),
            error: self.snapshot.error.clone(),
        }
    }
}
