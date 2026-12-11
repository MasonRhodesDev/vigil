use std::future::poll_fn;
use std::pin::pin;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use zbus::export::futures_core::Stream;
use zbus::{Connection, OwnedObjectPath, Proxy, Variant, block_on};

const SYSTEMD: &str = "org.freedesktop.systemd1";
const MANAGER_PATH: &str = "/org/freedesktop/systemd1";
const MANAGER_IFACE: &str = "org.freedesktop.systemd1.Manager";
const MOVE_BUDGET: Duration = Duration::from_secs(2);

type Property<'a> = (&'a str, Variant<'a>);
type Auxiliary<'a> = (&'a str, Vec<Property<'a>>);
type JobRemoved = (u32, OwnedObjectPath, String, String);

pub struct ScopeMove {
    outcome: Receiver<Result<String, String>>,
    deadline: Instant,
}

impl ScopeMove {
    pub fn begin(pid: u32) -> Self {
        let (tx, outcome) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(block_on(move_into_own_scope(pid)));
        });
        Self {
            outcome,
            deadline: Instant::now() + MOVE_BUDGET,
        }
    }

    pub fn settle(self) -> Result<String, String> {
        let left = self.deadline.saturating_duration_since(Instant::now());
        match self.outcome.recv_timeout(left) {
            Ok(outcome) => outcome,
            Err(RecvTimeoutError::Timeout) => Err(format!(
                "the user manager did not answer within {} s",
                MOVE_BUDGET.as_secs()
            )),
            Err(RecvTimeoutError::Disconnected) => Err("the scope request died".to_owned()),
        }
    }
}

async fn move_into_own_scope(pid: u32) -> Result<String, String> {
    let bus = |e: zbus::Error| format!("user manager: {e}");
    let conn = Connection::session().await.map_err(bus)?;
    let manager = Proxy::new(&conn, SYSTEMD, MANAGER_PATH, MANAGER_IFACE)
        .await
        .map_err(bus)?;
    let removed = manager.receive_signal("JobRemoved").await.map_err(bus)?;
    let mut removed = pin!(removed);
    let unit = format!("vigil-lock-{pid}.scope");
    let properties: Vec<Property> = vec![
        ("Description", Variant::from("vigil-lock screen locker")),
        ("PIDs", Variant::from(vec![pid])),
        ("CollectMode", Variant::from("inactive-or-failed")),
    ];
    let job: OwnedObjectPath = manager
        .call(
            "StartTransientUnit",
            &(unit.as_str(), "fail", properties, Vec::<Auxiliary>::new()),
        )
        .await
        .map_err(bus)?;
    loop {
        let message = poll_fn(|cx| removed.as_mut().poll_next(cx))
            .await
            .ok_or("the user manager went away before the scope started")?;
        let Ok((_, finished, _, result)) = message.body().deserialize::<JobRemoved>() else {
            continue;
        };
        if finished != job {
            continue;
        }
        return if result == "done" {
            Ok(unit)
        } else {
            Err(format!(
                "the user manager ended the scope job with {result}"
            ))
        };
    }
}
