use std::collections::BTreeMap;

use vigil_core::{AuthUi, UiMessage};
use vigil_flow::{
    GreetCmd, GreetConfig, GreetEvent, GreetFlow, GreetHost, GreetPhase, GreetStart, Now, Prompt,
    SessionChoice,
};

use crate::{AuthError, AuthMachine};

pub const USERS: [&str; 3] = ["alice", "bob", "carol"];

pub struct Greeter {
    auth: AuthMachine,
    config: GreetConfig,
    flow: Option<GreetFlow>,
    stage: String,
    failure: Option<AuthError>,
}

struct Turn<'a> {
    greeter: &'a mut Greeter,
    ui: &'a mut dyn AuthUi,
}

impl GreetHost for Turn<'_> {
    fn step(&mut self, event: GreetEvent) -> Vec<GreetCmd> {
        let now = Now::at(vigil_core::uptime());
        self.greeter.started_mut().step(now, event)
    }

    fn perform(&mut self, cmd: GreetCmd) -> Option<GreetEvent> {
        match cmd {
            GreetCmd::Ui(cmd) => cmd.show(self.ui),
            GreetCmd::Greetd(request) => return Some(self.greeter.auth.perform(request)),
            GreetCmd::Journal(line) => {
                vigil_log::say!("vigil: {line}");
                if let Some(stage) = line.strip_prefix("auth stage ") {
                    self.greeter.stage = stage.to_owned();
                }
            }
            GreetCmd::Failed(error) => self.greeter.failure = Some(AuthError(error)),
            GreetCmd::SelectedUser { .. }
            | GreetCmd::SelectedSession(_)
            | GreetCmd::Power(_)
            | GreetCmd::SignedIn { .. } => {}
        }
        None
    }
}

impl Greeter {
    pub fn connect(socket: Option<&str>) -> Result<Self, AuthError> {
        Ok(Self {
            auth: AuthMachine::connect(socket)?,
            config: GreetConfig {
                users: USERS
                    .iter()
                    .map(|name| Some((*name).to_owned()))
                    .chain([None])
                    .collect(),
                ..GreetConfig::default()
            },
            flow: None,
            stage: String::new(),
            failure: None,
        })
    }

    pub fn set_session(&mut self, cmd: Vec<String>, env: Vec<String>) {
        self.set_sessions(vec![SessionChoice { cmd, env }]);
    }

    pub fn set_sessions(&mut self, sessions: Vec<SessionChoice>) {
        self.config.sessions = sessions;
    }

    pub fn set_default_user(&mut self, user: Option<String>) {
        self.config.default_user = user;
    }

    pub fn set_unprompted(&mut self, user: Option<String>) {
        self.config.unprompted_user = user;
    }

    pub fn set_first_questions(&mut self, questions: BTreeMap<String, Prompt>) {
        self.config.first_questions = questions;
    }

    pub fn begin(&mut self, user: Option<&str>, ui: &mut dyn AuthUi) -> Result<(), AuthError> {
        let start = match user {
            Some(user) => GreetStart::FixedUser(user.to_owned()),
            None => GreetStart::NameStage,
        };
        self.start(start, ui)
    }

    pub fn select_user(
        &mut self,
        user: Option<&str>,
        ui: &mut dyn AuthUi,
    ) -> Result<(), AuthError> {
        let row = self
            .config
            .users
            .iter()
            .position(|listed| listed.as_deref() == user)
            .expect("a user on the list");
        if self.flow.is_some() {
            return self.handle(UiMessage::SelectUser(row), ui);
        }
        self.config.selected_user = row;
        self.start(GreetStart::Listed { remembered: false }, ui)
    }

    pub fn handle(&mut self, message: UiMessage, ui: &mut dyn AuthUi) -> Result<(), AuthError> {
        let mut turn = Turn { greeter: self, ui };
        let cmds = turn.step(GreetEvent::Ui(message));
        turn.run(cmds);
        self.outcome()
    }

    fn start(&mut self, start: GreetStart, ui: &mut dyn AuthUi) -> Result<(), AuthError> {
        let (flow, boot) = GreetFlow::new(GreetConfig {
            start,
            ..self.config.clone()
        });
        self.flow = Some(flow);
        Turn { greeter: self, ui }.run(boot);
        self.outcome()
    }

    fn outcome(&mut self) -> Result<(), AuthError> {
        self.failure.take().map_or(Ok(()), Err)
    }

    pub fn flow(&self) -> &GreetFlow {
        self.flow.as_ref().expect("a started greeter")
    }

    fn started_mut(&mut self) -> &mut GreetFlow {
        self.flow.as_mut().expect("a started greeter")
    }

    pub fn is_complete(&self) -> bool {
        self.flow().is_complete()
    }

    pub fn awaiting_username(&self) -> bool {
        self.flow().phase() == GreetPhase::AwaitingUser
    }

    pub fn user(&self) -> Option<&str> {
        self.flow().user()
    }

    pub fn spoke(&self) -> bool {
        self.flow().spoke()
    }

    pub fn unprompted(&self) -> Option<&str> {
        self.flow().unprompted()
    }

    pub fn first_question(&self) -> Option<&Prompt> {
        self.flow().first_question()
    }

    pub fn stage(&self) -> &str {
        &self.stage
    }
}
