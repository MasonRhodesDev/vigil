use std::collections::BTreeMap;

use vigil_core::{AuthUi, PowerAction, Secret, UiMessage};

use crate::Now;

pub const USERNAME_PROMPT: &str = "Username";
pub const PASSWORD_PROMPT: &str = "Password";

pub fn friendly_error(description: &str) -> String {
    let Some((call, code)) = description.split_once(": ") else {
        return description.to_string();
    };
    if !call.starts_with("pam_") {
        return description.to_string();
    }
    let text = match code.trim() {
        "AUTH_ERR" | "USER_UNKNOWN" => "Incorrect password",
        "MAXTRIES" => "Too many failed attempts. Try again later.",
        "PERM_DENIED" => "Access denied",
        "ACCT_EXPIRED" => "This account has expired",
        "NEW_AUTHTOK_REQD" | "AUTHTOK_EXPIRED" => "Your password has expired",
        "AUTHINFO_UNAVAIL" | "CRED_INSUFFICIENT" | "SERVICE_ERR" | "SYSTEM_ERR" => {
            "Sign-in is unavailable right now"
        }
        _ => "Sign-in failed",
    };
    text.to_string()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Prompt {
    pub text: String,
    pub secret: bool,
}

impl Prompt {
    fn username() -> Self {
        Self {
            text: USERNAME_PROMPT.into(),
            secret: false,
        }
    }

    fn password() -> Self {
        Self {
            text: PASSWORD_PROMPT.into(),
            secret: true,
        }
    }

    pub fn is_plain_password(&self) -> bool {
        let label = self
            .text
            .trim_end_matches(|c: char| c == ':' || c.is_whitespace());
        self.secret && label == PASSWORD_PROMPT
    }

    fn is_the_question_under(&self, field: &Prompt) -> bool {
        self == field || (*field == Prompt::password() && self.is_plain_password())
    }

    fn without_controls(&self) -> Self {
        Self {
            text: self
                .text
                .chars()
                .map(|c| if c.is_control() { ' ' } else { c })
                .collect(),
            secret: self.secret,
        }
    }
}

#[derive(Debug, PartialEq)]
pub enum GreetdRequest {
    CreateSession(String),
    Answer(Option<Secret>),
    StartSession(SessionChoice),
    CancelSession,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GreetdReply {
    Question(Prompt),
    Info(String),
    Warning(String),
    Success,
    Refused(String),
}

#[derive(Debug, PartialEq)]
pub enum GreetEvent {
    Ui(UiMessage),
    Greetd(GreetdReply),
    GreetdLost(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UiCmd {
    ShowPrompt(Prompt),
    ShowInfo(String),
    ShowError(String),
    SetBusy(bool),
    ResetInput,
}

impl UiCmd {
    pub fn show(&self, ui: &mut dyn AuthUi) {
        match self {
            Self::ShowPrompt(prompt) => ui.show_prompt(&prompt.text, prompt.secret),
            Self::ShowInfo(text) => ui.show_info(text),
            Self::ShowError(text) => ui.show_error(text),
            Self::SetBusy(busy) => ui.set_busy(*busy),
            Self::ResetInput => ui.reset_input(),
        }
    }
}

#[derive(Debug, PartialEq)]
pub enum GreetCmd {
    Ui(UiCmd),
    Greetd(GreetdRequest),
    SelectedUser { index: usize, user: Option<String> },
    SelectedSession(usize),
    Power(PowerAction),
    Journal(String),
    Failed(String),
    SignedIn { automatic: bool },
}

pub trait GreetHost {
    fn step(&mut self, event: GreetEvent) -> Vec<GreetCmd>;
    fn perform(&mut self, cmd: GreetCmd) -> Option<GreetEvent>;

    fn run(&mut self, mut cmds: Vec<GreetCmd>) {
        loop {
            let mut reply = None;
            for cmd in cmds {
                reply = self.perform(cmd).or(reply);
            }
            let Some(event) = reply else { return };
            cmds = self.step(event);
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GreetPhase {
    Idle,
    AwaitingUser,
    AwaitingCommit,
    AwaitingPrompt { secret: bool },
    Complete,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SessionChoice {
    pub cmd: Vec<String>,
    pub env: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum GreetStart {
    #[default]
    NameStage,
    Paused {
        notice: String,
    },
    FixedUser(String),
    Listed {
        remembered: bool,
    },
}

#[derive(Debug, Clone, Default)]
pub struct GreetConfig {
    pub start: GreetStart,
    pub users: Vec<Option<String>>,
    pub selected_user: usize,
    pub default_user: Option<String>,
    pub sessions: Vec<SessionChoice>,
    pub selected_session: usize,
    pub unprompted_user: Option<String>,
    pub first_questions: BTreeMap<String, Prompt>,
}

struct Submitted {
    text: Secret,
    field: Prompt,
}

enum Leaving {
    ToRestart,
    ToUser(Option<String>),
}

enum Pending {
    Conversation {
        submitted: Option<Submitted>,
        unasked: bool,
    },
    Start {
        unasked: bool,
    },
    Close(Leaving),
    ClearFailure {
        shown: String,
    },
}

pub struct GreetFlow {
    phase: GreetPhase,
    pending: Option<Pending>,
    user: Option<String>,
    typed: bool,
    fixed_user: bool,
    default_user: Option<String>,
    users: Vec<Option<String>>,
    selected_user: usize,
    sessions: Vec<SessionChoice>,
    selected_session: usize,
    asked: bool,
    spoke: bool,
    touched: bool,
    unprompted: Option<String>,
    first_questions: BTreeMap<String, Prompt>,
    last_stage: String,
}

fn ui(cmds: &mut Vec<GreetCmd>, cmd: UiCmd) {
    cmds.push(GreetCmd::Ui(cmd));
}

fn journal(cmds: &mut Vec<GreetCmd>, line: String) {
    cmds.push(GreetCmd::Journal(line));
}

impl GreetFlow {
    pub fn new(config: GreetConfig) -> (Self, Vec<GreetCmd>) {
        let mut flow = Self {
            phase: GreetPhase::Idle,
            pending: None,
            user: None,
            typed: false,
            fixed_user: false,
            default_user: config.default_user,
            users: config.users,
            selected_user: config.selected_user,
            sessions: config.sessions,
            selected_session: config.selected_session,
            asked: false,
            spoke: false,
            touched: false,
            unprompted: config.unprompted_user,
            first_questions: config.first_questions,
            last_stage: String::new(),
        };
        let mut cmds = Vec::new();
        match config.start {
            GreetStart::NameStage => {
                flow.journal_row(None, "no user list", &mut cmds);
                flow.choose(None, false, &mut cmds);
            }
            GreetStart::Paused { notice } => {
                flow.journal_row(None, "automatic login paused", &mut cmds);
                flow.choose(None, false, &mut cmds);
                ui(&mut cmds, UiCmd::ShowError(notice));
            }
            GreetStart::FixedUser(user) => {
                flow.journal_row(Some(&user), "fixed", &mut cmds);
                flow.fixed_user = true;
                flow.choose(Some(user), false, &mut cmds);
            }
            GreetStart::Listed { remembered } => {
                let user = flow.listed_user();
                let why = if remembered { "remembered" } else { "default" };
                flow.journal_row(user.as_deref(), why, &mut cmds);
                flow.choose(user, false, &mut cmds);
            }
        }
        (flow, cmds)
    }

    pub fn phase(&self) -> GreetPhase {
        self.phase
    }

    pub fn is_complete(&self) -> bool {
        self.phase == GreetPhase::Complete
    }

    pub fn user(&self) -> Option<&str> {
        self.user.as_deref()
    }

    pub fn typed_user(&self) -> bool {
        self.typed
    }

    pub fn spoke(&self) -> bool {
        self.spoke
    }

    pub fn unprompted(&self) -> Option<&str> {
        self.unprompted.as_deref()
    }

    pub fn first_question(&self) -> Option<&Prompt> {
        self.first_questions.get(self.user.as_deref()?)
    }

    pub fn users(&self) -> &[Option<String>] {
        &self.users
    }

    pub fn selected_user(&self) -> usize {
        self.selected_user
    }

    pub fn selected_session(&self) -> usize {
        self.selected_session
    }

    pub fn step(&mut self, now: Now, event: GreetEvent) -> Vec<GreetCmd> {
        let mut cmds = Vec::new();
        match event {
            GreetEvent::Ui(message) => {
                self.touched = true;
                self.on_ui(message, &mut cmds);
            }
            GreetEvent::Greetd(reply) => {
                if let Some(pending) = self.pending.take() {
                    ui(&mut cmds, UiCmd::SetBusy(false));
                    self.on_reply(now, pending, reply, &mut cmds);
                }
            }
            GreetEvent::GreetdLost(error) => {
                if let Some(pending) = self.pending.take() {
                    ui(&mut cmds, UiCmd::SetBusy(false));
                    self.on_lost(pending, error, &mut cmds);
                }
            }
        }
        cmds
    }

    fn on_ui(&mut self, message: UiMessage, cmds: &mut Vec<GreetCmd>) {
        match message {
            UiMessage::Power(action) => cmds.push(GreetCmd::Power(action)),
            UiMessage::SelectSession(index) => {
                if index < self.sessions.len() {
                    self.selected_session = index;
                    cmds.push(GreetCmd::SelectedSession(index));
                }
            }
            _ if self.pending.is_some() => {}
            UiMessage::Respond(text) => self.respond(text, cmds),
            UiMessage::Cancel => match self.phase {
                GreetPhase::AwaitingUser | GreetPhase::Complete => {}
                _ => self.leave(Leaving::ToRestart, cmds),
            },
            UiMessage::SelectUser(index) => {
                if index >= self.users.len() {
                    return;
                }
                self.show_row(index, "picker", cmds);
                if self.is_complete() {
                    cmds.push(GreetCmd::Failed("session has already started".into()));
                    return;
                }
                self.fixed_user = false;
                self.leave(Leaving::ToUser(self.listed_user()), cmds);
            }
        }
    }

    fn respond(&mut self, text: Secret, cmds: &mut Vec<GreetCmd>) {
        match self.phase {
            GreetPhase::AwaitingUser => {
                #[expect(
                    clippy::disallowed_methods,
                    reason = "credential adapter: the username field shares Respond"
                )]
                let name = text.expose().trim();
                if name.is_empty() {
                    self.choose(self.default_user.clone(), false, cmds);
                } else {
                    let typed = self.default_user.as_deref() != Some(name);
                    self.choose(Some(name.to_owned()), typed, cmds);
                }
            }
            GreetPhase::AwaitingCommit => {
                let field = self.offered();
                let submitted = (!text.is_empty()).then_some(Submitted { text, field });
                self.open(submitted, false, cmds);
            }
            GreetPhase::AwaitingPrompt { secret: true } if text.is_empty() => {}
            GreetPhase::AwaitingPrompt { .. } => self.answer(Some(text), None, false, cmds),
            GreetPhase::Idle | GreetPhase::Complete => cmds.push(GreetCmd::Failed(
                "no authentication prompt is pending".into(),
            )),
        }
    }

    fn on_reply(
        &mut self,
        now: Now,
        pending: Pending,
        reply: GreetdReply,
        cmds: &mut Vec<GreetCmd>,
    ) {
        match pending {
            Pending::Conversation { submitted, unasked } => {
                self.converse(now, reply, submitted, unasked, cmds)
            }
            Pending::Start { unasked } => match reply {
                GreetdReply::Success => {
                    journal(
                        cmds,
                        format!(
                            "[t+{}ms] auth: start_session accepted",
                            now.elapsed.as_millis()
                        ),
                    );
                    self.phase = GreetPhase::Complete;
                    cmds.push(GreetCmd::SignedIn {
                        automatic: !self.touched,
                    });
                }
                GreetdReply::Refused(description) => self.fail(&description, cmds),
                GreetdReply::Question(_) | GreetdReply::Info(_) | GreetdReply::Warning(_) => {
                    self.break_off(
                        unasked,
                        "greetd returned an authentication message after start_session".into(),
                        cmds,
                    );
                }
            },
            Pending::Close(leaving) => {
                self.phase = GreetPhase::Idle;
                match reply {
                    GreetdReply::Success => {}
                    GreetdReply::Refused(description) => journal(
                        cmds,
                        format!(
                            "auth: greetd refused the cancel: {}",
                            self.journaled(&description)
                        ),
                    ),
                    GreetdReply::Question(_) | GreetdReply::Info(_) | GreetdReply::Warning(_) => {
                        cmds.push(GreetCmd::Failed(
                            "greetd returned an authentication message after cancellation".into(),
                        ));
                        return;
                    }
                }
                self.arrive(leaving, cmds);
            }
            Pending::ClearFailure { shown } => self.offer_again(shown, cmds),
        }
    }

    fn on_lost(&mut self, pending: Pending, error: String, cmds: &mut Vec<GreetCmd>) {
        match pending {
            Pending::Conversation { unasked, .. } | Pending::Start { unasked } => {
                self.break_off(unasked, error, cmds)
            }
            Pending::Close(_) => cmds.push(GreetCmd::Failed(error)),
            Pending::ClearFailure { shown } => self.offer_again(shown, cmds),
        }
    }

    fn break_off(&mut self, unasked: bool, error: String, cmds: &mut Vec<GreetCmd>) {
        if unasked {
            self.offer(cmds);
        }
        cmds.push(GreetCmd::Failed(error));
    }

    fn converse(
        &mut self,
        now: Now,
        reply: GreetdReply,
        submitted: Option<Submitted>,
        unasked: bool,
        cmds: &mut Vec<GreetCmd>,
    ) {
        match reply {
            GreetdReply::Question(prompt) => {
                if !std::mem::replace(&mut self.asked, true)
                    && let Some(user) = self.user.clone()
                {
                    self.first_questions.insert(user, prompt.clone());
                }
                self.heard(cmds);
                match submitted {
                    Some(submitted) if prompt.is_the_question_under(&submitted.field) => {
                        self.answer(Some(submitted.text), None, unasked, cmds);
                        return;
                    }
                    Some(_) => {
                        journal(
                            cmds,
                            format!(
                                "auth withheld user={}; the first question is not the one the field showed",
                                self.logged_user()
                            ),
                        );
                        ui(cmds, UiCmd::ResetInput);
                    }
                    None => {}
                }
                ui(cmds, UiCmd::ShowPrompt(prompt.clone()));
                self.phase = GreetPhase::AwaitingPrompt {
                    secret: prompt.secret,
                };
                self.journal_stage(&prompt, false, cmds);
            }
            GreetdReply::Info(text) => {
                self.heard(cmds);
                ui(cmds, UiCmd::ShowInfo(text));
                self.answer(None, submitted, unasked, cmds);
            }
            GreetdReply::Warning(text) => {
                self.heard(cmds);
                ui(cmds, UiCmd::ShowError(text));
                self.answer(None, submitted, unasked, cmds);
            }
            GreetdReply::Success => {
                journal(
                    cmds,
                    format!(
                        "[t+{}ms] auth: greetd accepted the credentials, sending start_session",
                        now.elapsed.as_millis()
                    ),
                );
                let session = self
                    .sessions
                    .get(self.selected_session)
                    .cloned()
                    .unwrap_or_default();
                self.ask(
                    GreetdRequest::StartSession(session),
                    Pending::Start { unasked },
                    cmds,
                );
            }
            GreetdReply::Refused(description) => self.fail(&description, cmds),
        }
    }

    fn ask(&mut self, request: GreetdRequest, pending: Pending, cmds: &mut Vec<GreetCmd>) {
        self.pending = Some(pending);
        ui(cmds, UiCmd::SetBusy(true));
        cmds.push(GreetCmd::Greetd(request));
    }

    fn answer(
        &mut self,
        text: Option<Secret>,
        submitted: Option<Submitted>,
        unasked: bool,
        cmds: &mut Vec<GreetCmd>,
    ) {
        self.ask(
            GreetdRequest::Answer(text),
            Pending::Conversation { submitted, unasked },
            cmds,
        );
    }

    fn open(&mut self, submitted: Option<Submitted>, unasked: bool, cmds: &mut Vec<GreetCmd>) {
        let Some(user) = self.user.clone() else {
            self.prompt_username(cmds);
            return;
        };
        journal(cmds, format!("auth open user={}", self.logged_user()));
        self.asked = false;
        self.spoke = false;
        self.ask(
            GreetdRequest::CreateSession(user),
            Pending::Conversation { submitted, unasked },
            cmds,
        );
    }

    fn leave(&mut self, leaving: Leaving, cmds: &mut Vec<GreetCmd>) {
        if !matches!(self.phase, GreetPhase::AwaitingPrompt { .. }) {
            self.arrive(leaving, cmds);
            return;
        }
        journal(
            cmds,
            format!("auth close user={} unanswered", self.logged_user()),
        );
        self.ask(GreetdRequest::CancelSession, Pending::Close(leaving), cmds);
    }

    fn arrive(&mut self, leaving: Leaving, cmds: &mut Vec<GreetCmd>) {
        match leaving {
            Leaving::ToUser(user) => self.choose(user, false, cmds),
            Leaving::ToRestart if self.fixed_user => {
                journal(
                    cmds,
                    format!("auth cancel -> restart user={}", self.logged_user()),
                );
                self.offer(cmds);
            }
            Leaving::ToRestart => {
                journal(cmds, "auth cancel -> username".into());
                self.prompt_username(cmds);
                if let Some(row) = self.users.iter().position(Option::is_none)
                    && row != self.selected_user
                {
                    self.show_row(row, "cancel", cmds);
                }
            }
        }
    }

    fn choose(&mut self, user: Option<String>, typed: bool, cmds: &mut Vec<GreetCmd>) {
        let Some(user) = user else {
            self.prompt_username(cmds);
            return;
        };
        let unasked = self.unprompted.as_ref() == Some(&user);
        self.user = Some(user);
        self.typed = typed;
        if unasked {
            journal(cmds, format!("auth unasked user={}", self.logged_user()));
            ui(cmds, UiCmd::ResetInput);
            self.open(None, true, cmds);
        } else {
            self.offer(cmds);
        }
    }

    fn prompt_username(&mut self, cmds: &mut Vec<GreetCmd>) {
        self.user = None;
        self.typed = false;
        self.show_field(Prompt::username(), GreetPhase::AwaitingUser, cmds);
    }

    fn offered(&self) -> Prompt {
        self.first_question()
            .cloned()
            .unwrap_or_else(Prompt::password)
    }

    fn offer(&mut self, cmds: &mut Vec<GreetCmd>) {
        self.show_field(self.offered(), GreetPhase::AwaitingCommit, cmds);
    }

    fn offer_again(&mut self, shown: String, cmds: &mut Vec<GreetCmd>) {
        self.offer(cmds);
        ui(cmds, UiCmd::ShowError(shown));
    }

    fn show_field(&mut self, prompt: Prompt, phase: GreetPhase, cmds: &mut Vec<GreetCmd>) {
        ui(cmds, UiCmd::ResetInput);
        ui(cmds, UiCmd::ShowPrompt(prompt.without_controls()));
        self.phase = phase;
        self.journal_stage(&prompt, true, cmds);
    }

    fn fail(&mut self, description: &str, cmds: &mut Vec<GreetCmd>) {
        self.stop_opening_unasked("sign-in failed for", cmds);
        self.last_stage.clear();
        let shown = friendly_error(description);
        journal(
            cmds,
            format!("auth: greetd error: {}", self.journaled(description)),
        );
        ui(cmds, UiCmd::ShowError(shown.clone()));
        self.ask(
            GreetdRequest::CancelSession,
            Pending::ClearFailure { shown },
            cmds,
        );
    }

    fn heard(&mut self, cmds: &mut Vec<GreetCmd>) {
        self.spoke = true;
        self.stop_opening_unasked("PAM spoke to", cmds);
    }

    fn stop_opening_unasked(&mut self, why: &str, cmds: &mut Vec<GreetCmd>) {
        if self.unprompted.is_some() && self.unprompted == self.user {
            journal(
                cmds,
                format!(
                    "auth: {why} user={}; no longer opening unasked",
                    self.logged_user()
                ),
            );
            self.unprompted = None;
        }
    }

    fn listed_user(&self) -> Option<String> {
        self.users.get(self.selected_user).cloned().flatten()
    }

    fn show_row(&mut self, index: usize, why: &str, cmds: &mut Vec<GreetCmd>) {
        self.selected_user = index;
        let user = self.listed_user();
        self.journal_row(user.as_deref(), why, cmds);
        self.default_user.clone_from(&user);
        cmds.push(GreetCmd::SelectedUser { index, user });
    }

    fn journal_row(&self, user: Option<&str>, why: &str, cmds: &mut Vec<GreetCmd>) {
        journal(
            cmds,
            format!(
                "user -> {} ({why}), list={}",
                user.unwrap_or("<other>"),
                self.users.len()
            ),
        );
    }

    fn logged_user(&self) -> &str {
        match &self.user {
            Some(_) if self.typed => "<typed>",
            Some(user) => user,
            None => "<none>",
        }
    }

    fn journal_stage(&mut self, prompt: &Prompt, local: bool, cmds: &mut Vec<GreetCmd>) {
        let kind = if prompt.secret { "secret" } else { "visible" };
        let origin = if local { " local" } else { "" };
        let user = self.logged_user();
        let stage = format!("user={user} prompt={:?} {kind}{origin}", prompt.text);
        if stage == self.last_stage {
            return;
        }
        let own = prompt.text == USERNAME_PROMPT || prompt.text == PASSWORD_PROMPT;
        let line = if self.typed && !own {
            format!("auth stage user={user} prompt=<hidden> {kind}{origin}")
        } else {
            format!("auth stage {stage}")
        };
        self.last_stage = stage;
        journal(cmds, line);
    }

    fn journaled(&self, text: &str) -> String {
        match &self.user {
            Some(name) if self.typed && text.contains(name.as_str()) => "<hidden>".to_owned(),
            _ => format!("{text:?}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    const ALICE: usize = 0;
    const GUEST: usize = 1;
    const MANUAL: usize = 2;

    fn session(name: &str) -> SessionChoice {
        SessionChoice {
            cmd: vec![name.into()],
            env: vec![format!("XDG_CURRENT_DESKTOP={name}")],
        }
    }

    fn listed() -> GreetConfig {
        GreetConfig {
            start: GreetStart::Listed { remembered: false },
            users: vec![Some("alice".into()), Some("guest".into()), None],
            default_user: Some("alice".into()),
            sessions: vec![session("Hyprland"), session("sway")],
            ..GreetConfig::default()
        }
    }

    fn fixed() -> GreetConfig {
        GreetConfig {
            start: GreetStart::FixedUser("kiosk".into()),
            sessions: vec![session("Hyprland")],
            ..GreetConfig::default()
        }
    }

    fn name_stage() -> GreetConfig {
        GreetConfig {
            sessions: vec![session("Hyprland")],
            ..GreetConfig::default()
        }
    }

    struct Rig {
        flow: GreetFlow,
        clock: Duration,
        cmds: Vec<GreetCmd>,
    }

    impl Rig {
        fn new(config: GreetConfig) -> Self {
            let (flow, cmds) = GreetFlow::new(config);
            Self {
                flow,
                clock: Duration::ZERO,
                cmds,
            }
        }

        fn at_question(config: GreetConfig) -> Self {
            let mut rig = Self::new(config);
            rig.submit("");
            rig.reply(question("Password:", true));
            assert_eq!(
                rig.flow.phase(),
                GreetPhase::AwaitingPrompt { secret: true }
            );
            rig
        }

        fn step(&mut self, event: GreetEvent) {
            self.cmds = self.flow.step(Now::at(self.clock), event);
        }

        fn ui(&mut self, message: UiMessage) {
            self.step(GreetEvent::Ui(message));
        }

        fn submit(&mut self, text: &str) {
            self.ui(UiMessage::Respond(text.into()));
        }

        fn reply(&mut self, reply: GreetdReply) {
            self.step(GreetEvent::Greetd(reply));
        }

        fn request(&self) -> Option<&GreetdRequest> {
            let mut requests = self.cmds.iter().filter_map(|cmd| match cmd {
                GreetCmd::Greetd(request) => Some(request),
                _ => None,
            });
            let request = requests.next();
            assert!(requests.next().is_none(), "two requests in one step");
            request
        }

        fn shown(&self) -> Vec<UiCmd> {
            self.cmds
                .iter()
                .filter_map(|cmd| match cmd {
                    GreetCmd::Ui(UiCmd::SetBusy(_) | UiCmd::ResetInput) => None,
                    GreetCmd::Ui(cmd) => Some(cmd.clone()),
                    _ => None,
                })
                .collect()
        }

        fn journal(&self) -> Vec<&str> {
            self.cmds
                .iter()
                .filter_map(|cmd| match cmd {
                    GreetCmd::Journal(line) => Some(line.as_str()),
                    _ => None,
                })
                .collect()
        }

        fn signed_in(&self) -> bool {
            self.cmds
                .iter()
                .any(|cmd| matches!(cmd, GreetCmd::SignedIn { .. }))
        }
    }

    fn question(text: &str, secret: bool) -> GreetdReply {
        GreetdReply::Question(Prompt {
            text: text.into(),
            secret,
        })
    }

    fn refused() -> GreetdReply {
        GreetdReply::Refused("pam_authenticate: AUTH_ERR".into())
    }

    fn prompt(text: &str, secret: bool) -> UiCmd {
        UiCmd::ShowPrompt(Prompt {
            text: text.into(),
            secret,
        })
    }

    fn create(user: &str) -> GreetdRequest {
        GreetdRequest::CreateSession(user.into())
    }

    fn answer(text: &str) -> GreetdRequest {
        GreetdRequest::Answer(Some(text.into()))
    }

    #[test]
    fn a_typed_name_and_password_sign_in() {
        let mut rig = Rig::new(name_stage());
        assert_eq!(rig.flow.phase(), GreetPhase::AwaitingUser);
        assert_eq!(rig.shown(), [prompt(USERNAME_PROMPT, false)]);
        assert_eq!(rig.request(), None);

        rig.submit(" bob ");
        assert_eq!(rig.flow.user(), Some("bob"));
        assert_eq!(rig.shown(), [prompt(PASSWORD_PROMPT, true)]);
        assert_eq!(rig.request(), None, "nothing opens before a password");

        rig.submit("hunter2");
        assert_eq!(rig.request(), Some(&create("bob")));
        rig.reply(question("Password:", true));
        assert_eq!(rig.request(), Some(&answer("hunter2")));
        rig.reply(GreetdReply::Success);
        assert_eq!(
            rig.request(),
            Some(&GreetdRequest::StartSession(session("Hyprland")))
        );
        assert!(!rig.signed_in(), "start_session is not accepted yet");
        rig.reply(GreetdReply::Success);
        assert!(rig.cmds.contains(&GreetCmd::SignedIn { automatic: false }));
        assert!(rig.flow.is_complete());
    }

    #[test]
    fn an_empty_name_takes_the_default_user_or_asks_again() {
        let mut rig = Rig::new(name_stage());
        rig.submit("  ");
        assert_eq!(rig.flow.phase(), GreetPhase::AwaitingUser);
        let mut rig = Rig::new(GreetConfig {
            default_user: Some("alice".into()),
            ..name_stage()
        });
        rig.submit("");
        assert_eq!(rig.flow.user(), Some("alice"));
        assert!(!rig.flow.typed_user());
    }

    #[test]
    fn the_manual_entry_row_asks_for_a_name() {
        let mut rig = Rig::new(listed());
        assert_eq!(rig.flow.user(), Some("alice"));
        rig.ui(UiMessage::SelectUser(MANUAL));
        assert!(rig.cmds.contains(&GreetCmd::SelectedUser {
            index: MANUAL,
            user: None
        }));
        assert_eq!(rig.flow.phase(), GreetPhase::AwaitingUser);
        rig.submit("");
        assert_eq!(
            rig.flow.phase(),
            GreetPhase::AwaitingUser,
            "the row left the previous user as the default"
        );
    }

    #[test]
    fn switching_account_closes_the_open_question_first() {
        let mut rig = Rig::at_question(listed());
        rig.ui(UiMessage::SelectUser(GUEST));
        assert!(rig.cmds.contains(&GreetCmd::SelectedUser {
            index: GUEST,
            user: Some("guest".into())
        }));
        assert_eq!(rig.request(), Some(&GreetdRequest::CancelSession));
        assert_eq!(rig.flow.user(), Some("alice"));
        rig.reply(GreetdReply::Success);
        assert_eq!(rig.flow.user(), Some("guest"));
        assert_eq!(rig.shown(), [prompt(PASSWORD_PROMPT, true)]);
        assert_eq!(rig.request(), None);
    }

    #[test]
    fn a_row_outside_the_list_changes_nothing() {
        let mut rig = Rig::new(listed());
        rig.ui(UiMessage::SelectUser(3));
        assert_eq!(rig.cmds, []);
        rig.ui(UiMessage::SelectSession(2));
        assert_eq!(rig.cmds, []);
        assert_eq!(
            (rig.flow.selected_user(), rig.flow.selected_session()),
            (ALICE, 0)
        );
    }

    #[test]
    fn a_wrong_password_shows_why_and_the_next_one_signs_in() {
        let mut rig = Rig::at_question(listed());
        rig.submit("wrong");
        rig.reply(refused());
        let error = UiCmd::ShowError("Incorrect password".into());
        assert_eq!(rig.shown(), std::slice::from_ref(&error));
        assert_eq!(rig.request(), Some(&GreetdRequest::CancelSession));
        rig.reply(GreetdReply::Success);
        assert_eq!(rig.shown(), [prompt("Password:", true), error]);
        assert_eq!(rig.request(), None, "a refusal reopens nothing by itself");

        rig.submit("right");
        assert_eq!(rig.request(), Some(&create("alice")));
        rig.reply(question("Password:", true));
        assert_eq!(rig.request(), Some(&answer("right")));
        rig.reply(GreetdReply::Success);
        rig.reply(GreetdReply::Success);
        assert!(rig.signed_in());
    }

    #[test]
    fn a_refused_start_session_leaves_the_field_up() {
        let mut rig = Rig::at_question(listed());
        rig.submit("right");
        rig.reply(GreetdReply::Success);
        rig.reply(GreetdReply::Refused("no such session".into()));
        assert!(!rig.signed_in());
        rig.reply(GreetdReply::Success);
        assert_eq!(
            rig.shown(),
            [
                prompt("Password:", true),
                UiCmd::ShowError("no such session".into())
            ]
        );
        assert_eq!(rig.flow.phase(), GreetPhase::AwaitingCommit);
    }

    #[test]
    fn the_picked_session_is_the_one_started() {
        let mut rig = Rig::at_question(listed());
        rig.ui(UiMessage::SelectSession(1));
        assert_eq!(rig.cmds, [GreetCmd::SelectedSession(1)]);
        rig.submit("right");
        rig.reply(GreetdReply::Success);
        assert_eq!(
            rig.request(),
            Some(&GreetdRequest::StartSession(session("sway")))
        );
    }

    #[test]
    fn power_passes_through_at_every_stage() {
        let power = || UiMessage::Power(PowerAction::Poweroff);
        let mut asked = Rig::at_question(listed());
        let mut waiting = Rig::new(listed());
        waiting.submit("hunter2");
        for rig in [&mut Rig::new(name_stage()), &mut asked, &mut waiting] {
            let phase = rig.flow.phase();
            rig.ui(power());
            assert_eq!(rig.cmds, [GreetCmd::Power(PowerAction::Poweroff)]);
            assert_eq!(rig.flow.phase(), phase);
        }
    }

    #[test]
    fn escape_shows_the_manual_row_once() {
        let mut rig = Rig::new(listed());
        rig.ui(UiMessage::Cancel);
        assert_eq!(rig.shown(), [prompt(USERNAME_PROMPT, false)]);
        assert_eq!(
            rig.cmds.last(),
            Some(&GreetCmd::SelectedUser {
                index: MANUAL,
                user: None
            })
        );
        rig.submit("bob");
        rig.ui(UiMessage::Cancel);
        assert!(
            !rig.cmds
                .iter()
                .any(|cmd| matches!(cmd, GreetCmd::SelectedUser { .. }))
        );
        rig.ui(UiMessage::Cancel);
        assert_eq!(rig.cmds, []);
    }

    #[test]
    fn escape_offers_a_fixed_user_again() {
        let mut rig = Rig::new(fixed());
        rig.ui(UiMessage::Cancel);
        assert_eq!(rig.flow.user(), Some("kiosk"));
        assert_eq!(rig.shown(), [prompt(PASSWORD_PROMPT, true)]);
        rig.ui(UiMessage::SelectUser(0));
        assert_eq!(rig.cmds, [], "a fixed user has no list to pick from");
    }

    #[test]
    fn the_reply_to_a_cancel_never_starts_a_session() {
        for config in [fixed(), listed()] {
            let mut rig = Rig::at_question(config);
            rig.ui(UiMessage::Cancel);
            assert_eq!(rig.request(), Some(&GreetdRequest::CancelSession));
            rig.reply(GreetdReply::Success);
            assert_eq!(rig.request(), None);
            assert!(!rig.signed_in());
        }
    }

    #[test]
    fn a_reply_nobody_waits_for_is_ignored() {
        let mut rig = Rig::new(listed());
        for reply in [GreetdReply::Success, question("Password:", true), refused()] {
            rig.reply(reply);
            assert_eq!(rig.cmds, []);
        }
        rig.step(GreetEvent::GreetdLost("broken pipe".into()));
        assert_eq!(rig.cmds, []);
        assert_eq!(rig.flow.phase(), GreetPhase::AwaitingCommit);
    }

    #[test]
    fn input_while_greetd_works_sends_nothing() {
        let mut rig = Rig::new(listed());
        rig.submit("hunter2");
        for message in [
            UiMessage::Respond("again".into()),
            UiMessage::Cancel,
            UiMessage::SelectUser(GUEST),
        ] {
            rig.ui(message);
            assert_eq!(rig.cmds, []);
        }
        rig.reply(question("Password:", true));
        assert_eq!(rig.request(), Some(&answer("hunter2")));
    }

    #[test]
    fn a_lost_reply_keeps_the_field_and_signs_nobody_in() {
        let mut rig = Rig::new(listed());
        rig.submit("hunter2");
        rig.step(GreetEvent::GreetdLost("broken pipe".into()));
        assert_eq!(
            rig.cmds,
            [
                GreetCmd::Ui(UiCmd::SetBusy(false)),
                GreetCmd::Failed("broken pipe".into())
            ]
        );
        assert_eq!(rig.flow.phase(), GreetPhase::AwaitingCommit);
        rig.submit("hunter2");
        assert_eq!(rig.request(), Some(&create("alice")));
    }

    #[test]
    fn a_question_after_start_session_signs_nobody_in() {
        let mut rig = Rig::at_question(listed());
        rig.submit("right");
        rig.reply(GreetdReply::Success);
        rig.reply(question("Again:", true));
        assert!(matches!(rig.cmds.last(), Some(GreetCmd::Failed(_))));
        assert_eq!(rig.shown(), []);
        rig.reply(GreetdReply::Success);
        assert_eq!(rig.cmds, []);
        assert!(!rig.flow.is_complete());
    }

    #[test]
    fn a_started_session_takes_no_further_input() {
        let mut rig = Rig::at_question(listed());
        rig.submit("right");
        rig.reply(GreetdReply::Success);
        rig.reply(GreetdReply::Success);
        for message in [
            UiMessage::Respond("again".into()),
            UiMessage::Cancel,
            UiMessage::SelectUser(GUEST),
        ] {
            rig.ui(message);
            assert_eq!(rig.request(), None);
            assert_eq!(rig.shown(), []);
            assert!(rig.flow.is_complete());
        }
    }

    #[test]
    fn a_user_who_was_asked_nothing_last_time_is_signed_in_unasked() {
        let mut rig = Rig::new(GreetConfig {
            unprompted_user: Some("alice".into()),
            ..listed()
        });
        assert_eq!(rig.request(), Some(&create("alice")));
        rig.reply(GreetdReply::Success);
        rig.reply(GreetdReply::Success);
        assert!(rig.cmds.contains(&GreetCmd::SignedIn { automatic: true }));
        assert!(!rig.flow.spoke());
    }

    #[test]
    fn a_lost_unasked_sign_in_offers_the_users_own_field() {
        let mut rig = Rig::new(GreetConfig {
            unprompted_user: Some("alice".into()),
            ..listed()
        });
        rig.step(GreetEvent::GreetdLost("broken pipe".into()));
        assert_eq!(rig.shown(), [prompt(PASSWORD_PROMPT, true)]);
        assert_eq!(
            rig.cmds.last(),
            Some(&GreetCmd::Failed("broken pipe".into()))
        );
        assert_eq!(rig.flow.phase(), GreetPhase::AwaitingCommit);
    }

    #[test]
    fn a_pause_starts_at_the_name_stage_and_says_why() {
        let rig = Rig::new(GreetConfig {
            start: GreetStart::Paused {
                notice: "paused".into(),
            },
            unprompted_user: Some("alice".into()),
            ..listed()
        });
        assert_eq!(rig.request(), None);
        assert_eq!(
            rig.shown(),
            [
                prompt(USERNAME_PROMPT, false),
                UiCmd::ShowError("paused".into())
            ]
        );
        assert_eq!(
            rig.journal()[0],
            "user -> <other> (automatic login paused), list=3"
        );
    }

    #[test]
    fn the_start_is_journaled_with_its_reason() {
        let remembered = GreetConfig {
            start: GreetStart::Listed { remembered: true },
            ..listed()
        };
        for (config, line) in [
            (name_stage(), "user -> <other> (no user list), list=0"),
            (fixed(), "user -> kiosk (fixed), list=0"),
            (listed(), "user -> alice (default), list=3"),
            (remembered, "user -> alice (remembered), list=3"),
        ] {
            assert_eq!(Rig::new(config).journal()[0], line);
        }
    }

    #[test]
    fn journal_stamps_come_from_the_injected_clock() {
        let mut rig = Rig::at_question(listed());
        rig.submit("right");
        rig.clock = Duration::from_millis(4_200);
        rig.reply(GreetdReply::Success);
        assert_eq!(
            rig.journal(),
            ["[t+4200ms] auth: greetd accepted the credentials, sending start_session"]
        );
        rig.clock = Duration::from_millis(4_250);
        rig.reply(GreetdReply::Success);
        assert_eq!(rig.journal(), ["[t+4250ms] auth: start_session accepted"]);
    }

    #[test]
    fn busy_covers_exactly_the_wait_for_greetd() {
        let mut rig = Rig::new(listed());
        let mut busy = false;
        let replies = [
            GreetdReply::Info("Touch the key".into()),
            question("Password:", true),
            refused(),
            GreetdReply::Success,
        ];
        rig.submit("hunter2");
        for reply in replies {
            for cmd in &rig.cmds {
                if let GreetCmd::Ui(UiCmd::SetBusy(on)) = cmd {
                    busy = *on;
                }
            }
            assert_eq!(busy, rig.request().is_some());
            rig.reply(reply);
        }
        assert_eq!(rig.cmds[0], GreetCmd::Ui(UiCmd::SetBusy(false)));
        assert_eq!(rig.request(), None);
    }

    #[test]
    fn a_password_never_reaches_a_debug_rendering() {
        let mut rig = Rig::at_question(listed());
        let event = GreetEvent::Ui(UiMessage::Respond("hunter2".into()));
        assert!(!format!("{event:?}").contains("hunter2"));
        rig.step(event);
        assert_eq!(rig.request(), Some(&answer("hunter2")));
        assert!(!format!("{:?}", rig.cmds).contains("hunter2"));
    }

    #[test]
    fn a_name_that_may_be_a_password_stays_out_of_the_journal() {
        let mut rig = Rig::new(name_stage());
        let mut lines = Vec::new();
        rig.submit("hunter2");
        lines.extend(rig.journal().into_iter().map(str::to_owned));
        rig.submit("");
        lines.extend(rig.journal().into_iter().map(str::to_owned));
        rig.reply(question("hunter2's password:", true));
        lines.extend(rig.journal().into_iter().map(str::to_owned));
        rig.submit("answer");
        rig.reply(GreetdReply::Refused("no such user: hunter2".into()));
        lines.extend(rig.journal().into_iter().map(str::to_owned));
        assert!(lines.contains(&"auth open user=<typed>".to_owned()));
        assert!(lines.contains(&"auth: greetd error: <hidden>".to_owned()));
        assert!(
            !lines.iter().any(|line| line.contains("hunter2")),
            "{lines:?}"
        );
    }

    #[test]
    fn pam_codes_become_short_messages() {
        assert_eq!(
            friendly_error("pam_authenticate: AUTH_ERR"),
            "Incorrect password"
        );
        assert_eq!(
            friendly_error("pam_authenticate: USER_UNKNOWN"),
            "Incorrect password"
        );
        assert_eq!(
            friendly_error("pam_authenticate: MAXTRIES"),
            "Too many failed attempts. Try again later."
        );
        assert_eq!(
            friendly_error("pam_acct_mgmt: ACCT_EXPIRED"),
            "This account has expired"
        );
        assert_eq!(
            friendly_error("pam_acct_mgmt: NEW_AUTHTOK_REQD"),
            "Your password has expired"
        );
        assert_eq!(friendly_error("pam_authenticate: WEIRD"), "Sign-in failed");
        assert_eq!(friendly_error("bad password"), "bad password");
        assert_eq!(
            friendly_error("session already started: yes"),
            "session already started: yes"
        );
    }
}
