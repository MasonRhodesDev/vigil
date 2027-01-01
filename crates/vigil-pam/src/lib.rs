#![forbid(unsafe_code)]

use std::ffi::{CStr, CString};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use pam_client::{Context, ConversationHandler, ErrorCode, Flag};
use vigil_core::{AuthError, AuthEvent, Secret};

pub mod faillock;

const ANSWERED_ATTEMPT_GRACE: Duration = Duration::from_secs(3);

pub fn service_name() -> &'static str {
    if Path::new("/etc/pam.d/vigil-lock").exists() {
        "vigil-lock"
    } else {
        "login"
    }
}

struct Bridge<E: Fn(AuthEvent)> {
    emit: E,
    responses: mpsc::Receiver<Secret>,
    broken: Arc<AtomicBool>,
    abandoned: Arc<AtomicBool>,
    answered: bool,
}

impl<E: Fn(AuthEvent)> Bridge<E> {
    fn new(emit: E, responses: mpsc::Receiver<Secret>) -> Self {
        Self {
            emit,
            responses,
            broken: Arc::default(),
            abandoned: Arc::default(),
            answered: false,
        }
    }

    fn receive(&mut self) -> Option<Secret> {
        if let Ok(answer) = self.responses.recv() {
            self.answered = true;
            return Some(answer);
        }
        while self.abandoned.load(Ordering::SeqCst) && !self.answered {
            std::thread::park();
        }
        None
    }

    fn ask(&mut self, text: &CStr, secret: bool) -> Result<CString, ErrorCode> {
        (self.emit)(AuthEvent::Prompt {
            text: text.to_string_lossy().into_owned(),
            secret,
        });
        let broken = self.broken.clone();
        let fail = move || {
            broken.store(true, Ordering::SeqCst);
            ErrorCode::CONV_ERR
        };
        let response = self.receive().ok_or_else(&fail)?;
        #[expect(
            clippy::disallowed_methods,
            reason = "credential adapter: pam-client takes the answer as a CString it copies and drops unwiped"
        )]
        let plain = response.expose();
        CString::new(plain).map_err(|refused| {
            vigil_secret::Zeroize::zeroize(&mut refused.into_vec());
            fail()
        })
    }
}

// The conversation libpam calls, for tests that call it as a hostile module would.
#[doc(hidden)]
pub fn conversation(
    emit: impl Fn(AuthEvent),
    responses: mpsc::Receiver<Secret>,
) -> impl ConversationHandler {
    Bridge::new(emit, responses)
}

impl<E: Fn(AuthEvent)> ConversationHandler for Bridge<E> {
    fn prompt_echo_on(&mut self, msg: &CStr) -> Result<CString, ErrorCode> {
        self.ask(msg, false)
    }
    fn prompt_echo_off(&mut self, msg: &CStr) -> Result<CString, ErrorCode> {
        self.ask(msg, true)
    }
    fn text_info(&mut self, msg: &CStr) {
        (self.emit)(AuthEvent::Info(msg.to_string_lossy().into_owned()));
    }
    fn error_msg(&mut self, msg: &CStr) {
        (self.emit)(AuthEvent::Error(msg.to_string_lossy().into_owned()));
    }
}

pub struct PamAttempt {
    responses: Option<mpsc::Sender<Secret>>,
    worker: Option<JoinHandle<()>>,
    abandoned: Arc<AtomicBool>,
    answered: AtomicBool,
}

impl PamAttempt {
    pub fn start(user: &str, emit: impl Fn(AuthEvent) + Send + 'static) -> Self {
        let user = user.to_owned();
        Self::run(emit, move |bridge| authenticate(&user, bridge))
    }

    fn run<E: Fn(AuthEvent) + Send + 'static>(
        emit: E,
        stack: impl FnOnce(Bridge<&E>) -> Result<(), AuthError> + Send + 'static,
    ) -> Self {
        let (tx, rx) = mpsc::channel();
        let abandoned = Arc::new(AtomicBool::new(false));
        let seen_by_worker = abandoned.clone();
        let worker = std::thread::spawn(move || {
            let mut bridge = Bridge::new(&emit, rx);
            bridge.abandoned = seen_by_worker;
            let result = stack(bridge);
            emit(AuthEvent::Done(result));
        });
        Self {
            responses: Some(tx),
            worker: Some(worker),
            abandoned,
            answered: AtomicBool::new(false),
        }
    }

    pub fn respond(&self, text: Secret) {
        if let Some(tx) = &self.responses {
            self.answered.store(true, Ordering::SeqCst);
            let _ = tx.send(text);
        }
    }

    pub fn cancel(&mut self) {
        self.responses = None;
    }

    pub fn detach(&mut self) {
        self.abandon();
        drop(self.worker.take());
    }

    fn abandon(&mut self) {
        if self.responses.is_some() {
            self.abandoned.store(true, Ordering::SeqCst);
        }
        self.responses = None;
    }

    fn let_an_answer_be_judged(&self) {
        let Some(worker) = &self.worker else { return };
        let deadline = Instant::now() + ANSWERED_ATTEMPT_GRACE;
        while self.answered.load(Ordering::SeqCst)
            && !worker.is_finished()
            && Instant::now() < deadline
        {
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

impl Drop for PamAttempt {
    fn drop(&mut self) {
        self.abandon();
        self.let_an_answer_be_judged();
        self.detach();
    }
}

fn classify(code: ErrorCode, message: String, conversation_broke: bool) -> AuthError {
    let transport = matches!(
        code,
        ErrorCode::CONV_ERR
            | ErrorCode::CONV_AGAIN
            | ErrorCode::ABORT
            | ErrorCode::BUF_ERR
            | ErrorCode::INCOMPLETE
    );
    if conversation_broke || transport {
        AuthError::Conversation(message)
    } else {
        AuthError::Denied(message)
    }
}

fn authenticate<E: Fn(AuthEvent)>(user: &str, bridge: Bridge<&E>) -> Result<(), AuthError> {
    let broken = bridge.broken.clone();
    let mut ctx = Context::new(service_name(), Some(user), bridge)
        .map_err(|e| AuthError::Conversation(format!("pam context: {e}")))?;
    ctx.authenticate(Flag::NONE)
        .map_err(|e| classify(e.code(), e.to_string(), broken.load(Ordering::SeqCst)))
        .map_err(|failure| lockout_aware(user, failure))?;
    Ok(())
}

fn lockout_aware(user: &str, failure: AuthError) -> AuthError {
    let AuthError::Denied(message) = failure else {
        return failure;
    };
    match faillock::read(user) {
        Some(faillock::Lockout::Until(remaining)) => AuthError::Locked {
            message,
            remaining: Some(remaining),
        },
        Some(faillock::Lockout::Indefinite) => AuthError::Locked {
            message,
            remaining: None,
        },
        None => AuthError::Denied(message),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;
    use std::sync::{Arc, Mutex};

    #[test]
    fn bridge_round_trips_prompt_and_response() {
        let events: Arc<Mutex<Vec<AuthEvent>>> = Arc::default();
        let (tx, rx) = mpsc::channel();
        let sink = events.clone();
        let mut bridge = Bridge::new(move |e| sink.lock().unwrap().push(e), rx);
        tx.send("hunter2".into()).unwrap();
        let out = bridge
            .prompt_echo_off(&CString::new("Password:").unwrap())
            .unwrap();
        assert_eq!(out.to_str().unwrap(), "hunter2");
        assert_eq!(
            events.lock().unwrap()[0],
            AuthEvent::Prompt {
                text: "Password:".into(),
                secret: true
            }
        );
    }

    #[test]
    fn an_answer_holding_nul_fails_the_conversation() {
        let (tx, rx) = mpsc::channel();
        let mut bridge = Bridge::new(|_| {}, rx);
        tx.send("hun\0ter2".into()).unwrap();
        let err = bridge
            .prompt_echo_off(&CString::new("Password:").unwrap())
            .unwrap_err();
        assert_eq!(err, ErrorCode::CONV_ERR);
        assert!(bridge.broken.load(Ordering::SeqCst));
    }

    #[test]
    fn dropped_response_channel_aborts_conversation() {
        let (tx, rx) = mpsc::channel::<Secret>();
        drop(tx);
        let mut bridge = Bridge::new(|_| {}, rx);
        let err = bridge
            .prompt_echo_off(&CString::new("Password:").unwrap())
            .unwrap_err();
        assert_eq!(err, ErrorCode::CONV_ERR);
    }

    #[test]
    fn a_broken_conversation_is_not_a_denial() {
        let (tx, rx) = mpsc::channel::<Secret>();
        drop(tx);
        let mut bridge = Bridge::new(|_| {}, rx);
        assert!(!bridge.broken.load(Ordering::SeqCst));
        let code = bridge
            .prompt_echo_off(&CString::new("Password:").unwrap())
            .unwrap_err();
        assert!(
            bridge.broken.load(Ordering::SeqCst),
            "the bridge must record that it could not answer PAM"
        );

        let outcome = classify(
            ErrorCode::AUTH_ERR,
            "Authentication failure".into(),
            bridge.broken.load(Ordering::SeqCst),
        );
        assert_eq!(
            outcome,
            AuthError::Conversation("Authentication failure".into()),
            "a conversation vigil broke was reported as a credential denial"
        );
        assert_eq!(code, ErrorCode::CONV_ERR);
    }

    #[test]
    fn a_rejected_credential_is_a_denial() {
        for code in [
            ErrorCode::AUTH_ERR,
            ErrorCode::USER_UNKNOWN,
            ErrorCode::PERM_DENIED,
            ErrorCode::MAXTRIES,
        ] {
            assert_eq!(
                classify(code, "no".into(), false),
                AuthError::Denied("no".into()),
                "{code:?}"
            );
        }
    }

    #[test]
    fn transport_codes_are_conversation_failures_even_with_a_healthy_bridge() {
        for code in [
            ErrorCode::CONV_ERR,
            ErrorCode::CONV_AGAIN,
            ErrorCode::ABORT,
            ErrorCode::BUF_ERR,
            ErrorCode::INCOMPLETE,
        ] {
            assert!(
                classify(code, "no".into(), false).is_conversation(),
                "{code:?}"
            );
        }
    }

    #[test]
    #[cfg_attr(miri, ignore = "leaves a parked thread behind by design")]
    fn drop_never_waits_on_a_wedged_worker() {
        let (tx, _rx) = mpsc::channel();
        let attempt = PamAttempt {
            responses: Some(tx),
            worker: Some(std::thread::spawn(|| {
                loop {
                    std::thread::park();
                }
            })),
            abandoned: Arc::default(),
            answered: AtomicBool::new(false),
        };
        let start = std::time::Instant::now();
        drop(attempt);
        assert!(
            start.elapsed() < std::time::Duration::from_secs(1),
            "drop blocked for {:?}",
            start.elapsed()
        );
    }

    struct FailureCounter {
        attempt: PamAttempt,
        asked: mpsc::Receiver<AuthEvent>,
        failures: Arc<AtomicUsize>,
    }

    impl FailureCounter {
        fn start(questions: usize) -> Self {
            let failures: Arc<AtomicUsize> = Arc::default();
            let recorded = failures.clone();
            let (events, asked) = mpsc::channel();
            let attempt = PamAttempt::run(
                move |event| drop(events.send(event)),
                move |mut bridge| {
                    let mut right = true;
                    for _ in 0..questions {
                        let answer = bridge.prompt_echo_off(c"Password:");
                        std::thread::sleep(Duration::from_millis(100));
                        right &= answer.is_ok_and(|typed| typed.as_c_str() == c"right");
                    }
                    if right {
                        return Ok(());
                    }
                    recorded.fetch_add(1, Ordering::SeqCst);
                    Err(AuthError::Denied("no".into()))
                },
            );
            let counter = Self {
                attempt,
                asked,
                failures,
            };
            counter.wait_for_question();
            counter
        }

        fn wait_for_question(&self) {
            let event = self.asked.recv_timeout(Duration::from_secs(10)).unwrap();
            assert!(matches!(event, AuthEvent::Prompt { .. }), "{event:?}");
        }

        fn after_the_lock_dies(self) -> usize {
            drop(self.attempt);
            self.failures.load(Ordering::SeqCst)
        }

        fn recorded_in_time(failures: &AtomicUsize) -> usize {
            let deadline = Instant::now() + Duration::from_secs(10);
            while failures.load(Ordering::SeqCst) == 0 && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(5));
            }
            failures.load(Ordering::SeqCst)
        }
    }

    #[test]
    #[cfg_attr(miri, ignore = "leaves a parked thread behind by design")]
    fn a_lock_that_dies_or_opens_at_an_unanswered_prompt_records_no_failure() {
        for end in [drop::<PamAttempt>, |mut attempt: PamAttempt| {
            attempt.detach();
        }] {
            let FailureCounter {
                attempt,
                failures,
                asked: _asked,
            } = FailureCounter::start(1);
            end(attempt);
            std::thread::sleep(Duration::from_millis(500));
            assert_eq!(failures.load(Ordering::SeqCst), 0);
        }
    }

    #[test]
    fn a_wrong_answer_is_recorded_while_the_lock_lives() {
        let counter = FailureCounter::start(1);
        counter.attempt.respond("wrong".into());
        assert_eq!(FailureCounter::recorded_in_time(&counter.failures), 1);
    }

    #[test]
    fn a_wrong_answer_is_recorded_before_a_dying_lock_goes() {
        let counter = FailureCounter::start(1);
        counter.attempt.respond("wrong".into());
        assert_eq!(counter.after_the_lock_dies(), 1);
    }

    #[test]
    fn a_wrong_answer_is_recorded_when_the_lock_dies_at_the_next_question() {
        let counter = FailureCounter::start(2);
        counter.attempt.respond("wrong".into());
        counter.wait_for_question();
        assert_eq!(counter.after_the_lock_dies(), 1);
    }

    #[test]
    fn a_right_answer_is_never_recorded() {
        let counter = FailureCounter::start(1);
        counter.attempt.respond("right".into());
        assert_eq!(counter.after_the_lock_dies(), 0);
    }

    #[test]
    fn a_cancelled_question_is_still_recorded() {
        let mut counter = FailureCounter::start(1);
        counter.attempt.cancel();
        assert_eq!(FailureCounter::recorded_in_time(&counter.failures), 1);
    }

    #[test]
    fn a_cancelled_question_is_still_recorded_when_the_lock_dies_at_once() {
        let FailureCounter {
            mut attempt,
            failures,
            asked: _asked,
        } = FailureCounter::start(1);
        attempt.cancel();
        drop(attempt);
        assert_eq!(FailureCounter::recorded_in_time(&failures), 1);
    }

    #[test]
    fn info_and_error_pass_through() {
        let events: Arc<Mutex<Vec<AuthEvent>>> = Arc::default();
        let (_tx, rx) = mpsc::channel();
        let sink = events.clone();
        let mut bridge = Bridge::new(move |e| sink.lock().unwrap().push(e), rx);
        bridge.text_info(&CString::new("fp: place finger").unwrap());
        bridge.error_msg(&CString::new("bad").unwrap());
        let got = events.lock().unwrap();
        assert_eq!(got[0], AuthEvent::Info("fp: place finger".into()));
        assert_eq!(got[1], AuthEvent::Error("bad".into()));
    }
}
