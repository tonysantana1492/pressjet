use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use deadpool_postgres::Pool;
use hmac::{Hmac, KeyInit, Mac};
use serde::Deserialize;
use sha2::Sha256;
use tokio::sync::{Notify, OwnedSemaphorePermit, Semaphore};
use tokio::task::JoinHandle;
use url::Url;

const MAX_ATTEMPTS: i32 = 5;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(5);
/// Notices in flight at once, across every receiver. Each receiver takes one at a time.
const CONCURRENT_DELIVERIES: usize = 8;
/// Failures in a row after which a receiver is left to rest.
const FAILURES_BEFORE_REST: u32 = 5;
/// How long a resting receiver gets no notices; its notices wait in the outbox meanwhile.
const REST: Duration = Duration::from_secs(60);

#[derive(Clone, Default)]
pub(super) struct Targets(Arc<HashMap<String, Target>>);

struct Target {
    url: Url,
    key: Vec<u8>,
    /// The receiver's scheme, host and port: notices to it go one at a time.
    receiver: String,
}

impl Target {
    fn new(url: Url, key: Vec<u8>) -> Target {
        let receiver = url.origin().ascii_serialization();

        Target { url, key, receiver }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Config {
    url: String,
    secret: String,
}

impl Targets {
    pub(super) fn read() -> std::io::Result<Self> {
        let Some(path) = std::env::var_os("PRESSJET_JOBS_WEBHOOKS_FILE") else {
            return Ok(Self::default());
        };
        let invalid = || std::io::Error::other("Invalid PRESSJET_JOBS_WEBHOOKS_FILE");
        let config: HashMap<String, Config> =
            serde_json::from_slice(&std::fs::read(path)?).map_err(|_| invalid())?;
        let mut targets = HashMap::new();
        for (project, entry) in config {
            let url = Url::parse(&entry.url).map_err(|_| invalid())?;
            let local = matches!(url.host_str(), Some("127.0.0.1" | "[::1]"));
            if !(url.scheme() == "https" || url.scheme() == "http" && local)
                || url.host().is_none()
                || !url.username().is_empty()
                || url.password().is_some()
                || url.fragment().is_some()
            {
                return Err(invalid());
            }
            let key = URL_SAFE_NO_PAD.decode(entry.secret).map_err(|_| invalid())?;
            if key.len() != 32 || !super::valid_token(&project, 64) {
                return Err(invalid());
            }
            targets.insert(project, Target::new(url, key));
        }
        Ok(Self(Arc::new(targets)))
    }

    pub(super) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(super) fn contains(&self, key: &str) -> bool {
        self.0.contains_key(key)
    }
}

fn send(agent: &ureq::Agent, target: &Target, id: &str, state: &str) -> bool {
    let seconds = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
    let body = serde_json::json!({
        "type": format!("job.{state}"), "id": id,
        "status": state, "url": format!("/v1/jobs/{id}"),
    })
    .to_string();
    let mut signature = Hmac::<Sha256>::new_from_slice(&target.key).expect("valid secret");
    signature.update(format!("{seconds}.").as_bytes());
    signature.update(body.as_bytes());
    let signature = URL_SAFE_NO_PAD.encode(signature.finalize().into_bytes());
    agent
        .post(target.url.as_str())
        .header("content-type", "application/json")
        .header("pressjet-webhook-timestamp", seconds.to_string())
        .header("pressjet-webhook-signature", format!("v1={signature}"))
        .send(body.as_bytes())
        .is_ok_and(|response| response.status().is_success())
}

/// Sends completion notices: up to [`CONCURRENT_DELIVERIES`] at once, one at a time to each
/// receiver, and none for [`REST`] to a receiver that failed [`FAILURES_BEFORE_REST`] times in a
/// row, so a slow or failing receiver delays only its own projects.
pub(super) struct Dispatcher {
    targets: Targets,
    agent: ureq::Agent,
    slots: Arc<Semaphore>,
    receivers: Mutex<HashMap<String, Receiver>>,
    /// Woken when a delivery ends, so notices waiting for that receiver can go.
    settled: Notify,
}

#[derive(Default)]
struct Receiver {
    sending: bool,
    failures: u32,
    resting_until: Option<Instant>,
}

impl Receiver {
    fn ready(&self, now: Instant) -> bool {
        !self.sending && self.resting_until.is_none_or(|until| until <= now)
    }
}

/// A delivery's slot and its receiver's turn, given back when the delivery ends.
struct Sending {
    dispatcher: Arc<Dispatcher>,
    receiver: String,
    _slot: OwnedSemaphorePermit,
}

impl Drop for Sending {
    fn drop(&mut self) {
        let mut receivers = self.dispatcher.receivers.lock().expect("webhook receivers");

        if let Some(receiver) = receivers.get_mut(&self.receiver) {
            receiver.sending = false;
        }

        drop(receivers);
        self.dispatcher.settled.notify_one();
    }
}

impl Dispatcher {
    pub(super) fn new(targets: Targets) -> Arc<Dispatcher> {
        let agent = ureq::Agent::config_builder()
            .timeout_global(Some(REQUEST_TIMEOUT))
            .max_redirects(0)
            .proxy(None)
            .build()
            .into();

        Arc::new(Dispatcher {
            targets,
            agent,
            slots: Arc::new(Semaphore::new(CONCURRENT_DELIVERIES)),
            receivers: Mutex::default(),
            settled: Notify::new(),
        })
    }

    /// Waits for room for one more delivery.
    async fn slot(&self) -> OwnedSemaphorePermit {
        self.slots.clone().acquire_owned().await.expect("the delivery slots stay open")
    }

    /// Projects whose notices must wait: their receiver has one in flight or is resting.
    fn waiting(&self, now: Instant) -> Vec<String> {
        let receivers = self.receivers.lock().expect("webhook receivers");

        self.targets
            .0
            .iter()
            .filter(|(_, target)| {
                receivers.get(&target.receiver).is_some_and(|receiver| !receiver.ready(now))
            })
            .map(|(project, _)| project.clone())
            .collect()
    }

    /// Starts sending a notice of job `id` to `project`'s receiver, or gives `None` when the
    /// project has no receiver or its receiver cannot take one now. The handle says whether the
    /// receiver accepted the notice.
    fn start(
        self: &Arc<Self>,
        slot: OwnedSemaphorePermit,
        project: &str,
        id: String,
        state: String,
    ) -> Option<JoinHandle<bool>> {
        let target = self.targets.0.get(project)?;
        let receiver = target.receiver.clone();

        {
            let mut receivers = self.receivers.lock().expect("webhook receivers");
            let entry = receivers.entry(receiver.clone()).or_default();

            if !entry.ready(Instant::now()) {
                return None;
            }

            entry.sending = true;
        }

        let sending = Sending { dispatcher: self.clone(), receiver, _slot: slot };
        let project = project.to_owned();

        Some(tokio::spawn(async move {
            let dispatcher = sending.dispatcher.clone();
            let delivered = tokio::task::spawn_blocking(move || {
                send(&dispatcher.agent, &dispatcher.targets.0[&project], &id, &state)
            })
            .await
            .unwrap_or(false);

            sending.dispatcher.settle(&sending.receiver, delivered, Instant::now());
            drop(sending);
            delivered
        }))
    }

    /// Records a delivery's result: a success clears the receiver's failures, and enough
    /// failures in a row rest it.
    fn settle(&self, receiver: &str, delivered: bool, now: Instant) {
        let mut receivers = self.receivers.lock().expect("webhook receivers");
        let Some(receiver) = receivers.get_mut(receiver) else { return };

        if delivered {
            receiver.failures = 0;
            receiver.resting_until = None;
        } else {
            receiver.failures += 1;

            if receiver.failures >= FAILURES_BEFORE_REST {
                receiver.resting_until = Some(now + REST);
            }
        }
    }
}

/// A notice claimed from the outbox.
struct Claimed {
    id: String,
    project: String,
    state: String,
    attempts: i32,
}

pub(super) async fn deliver(database: Pool, targets: Targets, outbox: Arc<Notify>) {
    let dispatcher = Dispatcher::new(targets);

    loop {
        let slot = dispatcher.slot().await;

        match claim(&database, &dispatcher).await {
            Ok(Some(claimed)) => {
                tokio::spawn(deliver_one(database.clone(), dispatcher.clone(), slot, claimed));
            }
            Ok(None) => {
                drop(slot);
                tokio::select! {
                    _ = outbox.notified() => {}
                    _ = dispatcher.settled.notified() => {}
                    _ = tokio::time::sleep(Duration::from_millis(350)) => {}
                }
            }
            Err(error) => {
                drop(slot);
                eprintln!("PressJet webhook delivery: {error}");
                tokio::time::sleep(Duration::from_secs(2)).await;
            }
        }
    }
}

/// Claims the next notice whose receiver can take it now.
async fn claim(
    database: &Pool,
    dispatcher: &Dispatcher,
) -> Result<Option<Claimed>, Box<dyn std::error::Error + Send + Sync>> {
    let client = database.get().await?;
    let lease = REQUEST_TIMEOUT.as_secs_f64() + 5.0;
    let waiting = dispatcher.waiting(Instant::now());
    let row = client.query_opt(
        "WITH next AS (
             SELECT id FROM pressjet_jobs WHERE webhook_state IN ('queued','sending')
               AND webhook_ready_at <= clock_timestamp() AND project <> ALL($2::text[])
             ORDER BY webhook_ready_at, id LIMIT 1 FOR UPDATE SKIP LOCKED
         ) UPDATE pressjet_jobs j SET webhook_state = 'sending', webhook_attempts = webhook_attempts + 1,
             webhook_ready_at = clock_timestamp() + make_interval(secs => $1)
         FROM next WHERE j.id = next.id
         RETURNING j.id, j.project, j.state, j.webhook_attempts",
        &[&lease, &waiting],
    ).await?;

    Ok(row.map(|row| Claimed {
        id: row.get("id"),
        project: row.get("project"),
        state: row.get("state"),
        attempts: row.get("webhook_attempts"),
    }))
}

async fn deliver_one(
    database: Pool,
    dispatcher: Arc<Dispatcher>,
    slot: OwnedSemaphorePermit,
    claimed: Claimed,
) {
    let Claimed { id, project, state, attempts } = claimed;
    let started = (attempts <= MAX_ATTEMPTS)
        .then(|| dispatcher.start(slot, &project, id.clone(), state))
        .flatten();
    let delivered = match started {
        Some(handle) => handle.await.unwrap_or(false),
        None => false,
    };
    let (state, delay) = if delivered {
        ("delivered", 0.0)
    } else if attempts >= MAX_ATTEMPTS || !dispatcher.targets.contains(&project) {
        ("failed", 0.0)
    } else {
        let jitter = f64::from(id.as_bytes()[0] % 13) / 10.0;
        ("queued", 2_f64.powi(attempts) + jitter)
    };
    let result = async {
        database
            .get()
            .await?
            .execute(
                "UPDATE pressjet_jobs SET webhook_state = $3,
                 webhook_ready_at = clock_timestamp() + make_interval(secs => $4)
             WHERE id = $1 AND webhook_attempts = $2 AND webhook_state = 'sending'",
                &[&id, &attempts, &state, &delay],
            )
            .await?;
        Ok::<_, Box<dyn std::error::Error + Send + Sync>>(())
    }
    .await;

    if let Err(error) = result {
        eprintln!("PressJet webhook delivery: {error}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    /// A receiver on a local port that answers every notice with `status`, or never answers
    /// when `status` is `None`. The count says how many notices reached it.
    fn receiver(status: Option<u16>) -> (Url, Arc<std::sync::atomic::AtomicUsize>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = Url::parse(&format!("http://{}/hook", listener.local_addr().unwrap())).unwrap();
        let count = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let seen = count.clone();

        std::thread::spawn(move || {
            let mut held = Vec::new();

            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                let mut request = Vec::new();
                let mut byte = [0];

                while !request.ends_with(b"\r\n\r\n") && stream.read(&mut byte).unwrap_or(0) == 1 {
                    request.push(byte[0]);
                }

                seen.fetch_add(1, std::sync::atomic::Ordering::SeqCst);

                match status {
                    Some(status) => {
                        let _ = write!(
                            stream,
                            "HTTP/1.1 {status} X\r\ncontent-length: 0\r\nconnection: close\r\n\r\n"
                        );
                    }
                    None => held.push(stream),
                }
            }
        });

        (url, count)
    }

    fn dispatcher(receivers: &[(&str, &Url)]) -> Arc<Dispatcher> {
        let targets = receivers
            .iter()
            .map(|(project, url)| (project.to_string(), Target::new((*url).clone(), vec![7; 32])))
            .collect();

        Dispatcher::new(Targets(Arc::new(targets)))
    }

    #[tokio::test]
    async fn a_stalled_webhook_target_does_not_delay_another_project() {
        let (stalled, _) = receiver(None);
        let (prompt, _) = receiver(Some(204));
        let dispatcher = dispatcher(&[("stalled", &stalled), ("prompt", &prompt)]);
        let wait = Duration::from_secs(2);

        let slot = dispatcher.slot().await;
        let held = dispatcher.start(slot, "stalled", "first".into(), "succeeded".into()).unwrap();

        // The other project's notice goes out at once and is accepted.
        let slot = tokio::time::timeout(wait, dispatcher.slot()).await.expect("a free slot");
        let other = dispatcher.start(slot, "prompt", "second".into(), "succeeded".into()).unwrap();

        assert!(tokio::time::timeout(wait, other).await.expect("an answer").unwrap());
        assert!(!held.is_finished());

        // The stalled receiver takes no second notice while its first is in flight.
        assert_eq!(dispatcher.waiting(Instant::now()), ["stalled"]);

        let slot = dispatcher.slot().await;

        assert!(dispatcher.start(slot, "stalled", "third".into(), "succeeded".into()).is_none());
    }

    #[tokio::test]
    async fn a_receiver_that_keeps_failing_rests_while_others_are_served() {
        let (failing, reached) = receiver(Some(500));
        let (prompt, _) = receiver(Some(200));
        let dispatcher = dispatcher(&[("failing", &failing), ("prompt", &prompt)]);

        for attempt in 0..FAILURES_BEFORE_REST {
            let slot = dispatcher.slot().await;
            let sent = dispatcher.start(slot, "failing", format!("job-{attempt}"), "failed".into());

            assert!(!sent.unwrap().await.unwrap());
        }

        // The receiver rests: its notices wait, and nothing more is sent to it until the rest
        // is over.
        let now = Instant::now();

        assert_eq!(dispatcher.waiting(now), ["failing"]);
        assert!(
            dispatcher.start(dispatcher.slot().await, "failing", "6".into(), "x".into()).is_none()
        );
        assert_eq!(reached.load(std::sync::atomic::Ordering::SeqCst), 5);
        assert!(dispatcher.waiting(now + REST + Duration::from_secs(1)).is_empty());

        // Another receiver is served meanwhile.
        let slot = dispatcher.slot().await;

        assert!(
            dispatcher
                .start(slot, "prompt", "7".into(), "succeeded".into())
                .unwrap()
                .await
                .unwrap()
        );

        // A success after the rest clears the count.
        dispatcher.settle(&failing.origin().ascii_serialization(), true, now);
        assert!(dispatcher.waiting(now).is_empty());
    }

    #[tokio::test]
    async fn at_most_eight_notices_are_in_flight() {
        let urls: Vec<(String, Url)> =
            (0..9).map(|index| (format!("p{index}"), receiver(None).0)).collect();
        let targets: Vec<(&str, &Url)> =
            urls.iter().map(|(project, url)| (project.as_str(), url)).collect();
        let dispatcher = dispatcher(&targets);
        let mut held = Vec::new();

        for (project, _) in &urls[..8] {
            let slot = dispatcher.slot().await;

            held.push(dispatcher.start(slot, project, "job".into(), "succeeded".into()).unwrap());
        }

        assert!(
            tokio::time::timeout(Duration::from_millis(200), dispatcher.slot()).await.is_err(),
            "a ninth notice waits for a slot"
        );
    }
}
