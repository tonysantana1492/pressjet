use std::collections::HashMap;
use std::future::Future;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use deadpool_postgres::Pool;
use serde::Deserialize;
use tokio::sync::{Notify, OwnedSemaphorePermit, Semaphore};
use tokio::task::JoinHandle;
use url::Url;

use crate::webhook_transport;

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
            let url = webhook_transport::target(&entry.url).ok_or_else(invalid)?;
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

/// What a notice is about: a job, or a batch of them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Source {
    Job,
    Batch,
}

impl Source {
    /// The table that holds the notices of this kind in its rows; both have the same columns.
    fn table(self) -> &'static str {
        match self {
            Source::Job => "pressjet_jobs",
            Source::Batch => "pressjet_batches",
        }
    }

    fn name(self) -> &'static str {
        match self {
            Source::Job => "job",
            Source::Batch => "batch",
        }
    }

    fn path(self) -> &'static str {
        match self {
            Source::Job => "/v1/jobs",
            Source::Batch => "/v1/batches",
        }
    }
}

fn send(agent: &ureq::Agent, target: &Target, source: Source, id: &str, state: &str) -> bool {
    let body = serde_json::json!({
        "type": format!("{}.{state}", source.name()), "id": id,
        "status": state, "url": format!("{}/{id}", source.path()),
    })
    .to_string();
    webhook_transport::send(agent, &target.url, &target.key, body.as_bytes())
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
        let agent = webhook_transport::agent(REQUEST_TIMEOUT);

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

    /// Starts sending a notice of job `id` to `project`'s receiver. The receiver is taken at
    /// once, before this returns, so nothing else is sent to it until the notice is settled.
    fn start(
        self: &Arc<Self>,
        slot: OwnedSemaphorePermit,
        project: &str,
        id: String,
        state: String,
        source: Source,
    ) -> Started {
        let Some(target) = self.targets.0.get(project) else { return Started::NotSent };
        let receiver = target.receiver.clone();

        {
            let mut receivers = self.receivers.lock().expect("webhook receivers");
            let entry = receivers.entry(receiver.clone()).or_default();

            if !entry.ready(Instant::now()) {
                return Started::Busy;
            }

            entry.sending = true;
        }

        let sending = Sending { dispatcher: self.clone(), receiver, _slot: slot };
        let project = project.to_owned();

        Started::Sending(tokio::spawn(async move {
            let dispatcher = sending.dispatcher.clone();
            let delivered = tokio::task::spawn_blocking(move || {
                send(&dispatcher.agent, &dispatcher.targets.0[&project], source, &id, &state)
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
    source: Source,
    id: String,
    project: String,
    state: String,
    attempts: i32,
}

/// What became of a claimed notice when it was taken.
enum Started {
    /// On its way; the handle says whether the receiver accepted it.
    Sending(JoinHandle<bool>),
    /// Its receiver already had a notice in flight or was resting: it goes back to the outbox
    /// without spending an attempt.
    Busy,
    /// Not sent: the project has no receiver, or the notice has used all its attempts.
    NotSent,
}

/// Takes a delivery slot, claims the next notice whose receiver can take one, and starts it
/// before returning, so the receiver is marked as sending before the next claim is made and a
/// second notice for it is never claimed meanwhile.
async fn take<E, F, Fut>(
    dispatcher: &Arc<Dispatcher>,
    claim: F,
) -> Result<Option<(Claimed, Started)>, E>
where
    F: FnOnce(Vec<String>) -> Fut,
    Fut: Future<Output = Result<Option<Claimed>, E>>,
{
    let slot = dispatcher.slot().await;
    let Some(claimed) = claim(dispatcher.waiting(Instant::now())).await? else { return Ok(None) };
    let started = if claimed.attempts <= MAX_ATTEMPTS {
        dispatcher.start(
            slot,
            &claimed.project,
            claimed.id.clone(),
            claimed.state.clone(),
            claimed.source,
        )
    } else {
        Started::NotSent
    };

    Ok(Some((claimed, started)))
}

pub(super) async fn deliver(database: Pool, targets: Targets, outbox: Arc<Notify>) {
    let dispatcher = Dispatcher::new(targets);

    loop {
        match take(&dispatcher, |waiting| claim(&database, waiting)).await {
            Ok(Some((claimed, started))) => {
                tokio::spawn(settle(database.clone(), dispatcher.clone(), claimed, started));
            }
            Ok(None) => {
                tokio::select! {
                    _ = outbox.notified() => {}
                    _ = dispatcher.settled.notified() => {}
                    _ = tokio::time::sleep(Duration::from_millis(350)) => {}
                }
            }
            Err(error) => {
                eprintln!("PressJet webhook delivery: {error}");
                tokio::time::sleep(Duration::from_secs(2)).await;
            }
        }
    }
}

/// Claims the next notice whose project is not in `waiting`: a job's, or else a batch's.
async fn claim(
    database: &Pool,
    waiting: Vec<String>,
) -> Result<Option<Claimed>, Box<dyn std::error::Error + Send + Sync>> {
    let client = database.get().await?;
    let lease = REQUEST_TIMEOUT.as_secs_f64() + 5.0;

    // The source tried first alternates, so a long run of one kind of notice does not keep the
    // other waiting; the other is tried whenever the first has none ready.
    static TURN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    let sources = if TURN.fetch_xor(true, std::sync::atomic::Ordering::Relaxed) {
        [Source::Batch, Source::Job]
    } else {
        [Source::Job, Source::Batch]
    };

    for source in sources {
        let table = source.table();
        let row = client.query_opt(
            format!(
                "WITH next AS (
                     SELECT id FROM {table} WHERE webhook_state IN ('queued','sending')
                       AND webhook_ready_at <= clock_timestamp() AND project <> ALL($2::text[])
                     ORDER BY webhook_ready_at, id LIMIT 1 FOR UPDATE SKIP LOCKED
                 ) UPDATE {table} j SET webhook_state = 'sending', webhook_attempts = webhook_attempts + 1,
                     webhook_ready_at = clock_timestamp() + make_interval(secs => $1)
                 FROM next WHERE j.id = next.id
                 RETURNING j.id, j.project, j.state, j.webhook_attempts"
            ).as_str(),
            &[&lease, &waiting],
        ).await?;

        if let Some(row) = row {
            return Ok(Some(Claimed {
                source,
                id: row.get("id"),
                project: row.get("project"),
                state: row.get("state"),
                attempts: row.get("webhook_attempts"),
            }));
        }
    }

    Ok(None)
}

/// Returns a notice whose receiver was busy to the outbox with `update`, then wakes the delivery
/// loop: the notice is ready again, and its receiver may have come free while it was out, after
/// the loop last looked.
async fn put_back<E>(
    dispatcher: &Dispatcher,
    update: impl Future<Output = Result<(), E>>,
) -> Result<(), E> {
    update.await?;
    dispatcher.settled.notify_one();
    Ok(())
}

/// Waits for a taken notice and records the outcome on its row.
async fn settle(database: Pool, dispatcher: Arc<Dispatcher>, claimed: Claimed, started: Started) {
    let Claimed { source, id, project, attempts, .. } = claimed;
    let table = source.table();
    let delivered = match started {
        Started::Sending(handle) => handle.await.unwrap_or(false),
        Started::NotSent => false,
        Started::Busy => {
            // Back to the outbox, ready now, with the attempt the claim counted given back.
            let result = put_back(&dispatcher, async {
                database
                    .get()
                    .await?
                    .execute(
                        format!(
                            "UPDATE {table} SET webhook_state = 'queued',
                             webhook_attempts = webhook_attempts - 1, webhook_ready_at = clock_timestamp()
                         WHERE id = $1 AND webhook_attempts = $2 AND webhook_state = 'sending'"
                        )
                        .as_str(),
                        &[&id, &attempts],
                    )
                    .await?;
                Ok::<_, Box<dyn std::error::Error + Send + Sync>>(())
            })
            .await;

            if let Err(error) = result {
                eprintln!("PressJet webhook delivery: {error}");
            }

            return;
        }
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
                format!(
                    "UPDATE {table} SET webhook_state = $3,
                     webhook_ready_at = clock_timestamp() + make_interval(secs => $4)
                 WHERE id = $1 AND webhook_attempts = $2 AND webhook_state = 'sending'"
                )
                .as_str(),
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

                // Read the body too: closing with unread bytes resets the connection, and the
                // sender could see the reset before the answer.
                let length = String::from_utf8_lossy(&request)
                    .lines()
                    .find_map(|line| {
                        let (name, value) = line.split_once(':')?;
                        name.eq_ignore_ascii_case("content-length")
                            .then(|| value.trim().parse::<u64>().ok())?
                    })
                    .unwrap_or(0);
                let _ = std::io::copy(&mut (&mut stream).take(length), &mut std::io::sink());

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

    fn sending(started: Started) -> JoinHandle<bool> {
        match started {
            Started::Sending(handle) => handle,
            _ => panic!("the notice was not sent"),
        }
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
        let held = sending(dispatcher.start(
            slot,
            "stalled",
            "first".into(),
            "succeeded".into(),
            Source::Job,
        ));

        // The other project's notice goes out at once and is accepted.
        let slot = tokio::time::timeout(wait, dispatcher.slot()).await.expect("a free slot");
        let other = sending(dispatcher.start(
            slot,
            "prompt",
            "second".into(),
            "succeeded".into(),
            Source::Job,
        ));

        assert!(tokio::time::timeout(wait, other).await.expect("an answer").unwrap());
        assert!(!held.is_finished());

        // The stalled receiver takes no second notice while its first is in flight.
        assert_eq!(dispatcher.waiting(Instant::now()), ["stalled"]);

        let slot = dispatcher.slot().await;

        let third =
            dispatcher.start(slot, "stalled", "third".into(), "succeeded".into(), Source::Job);

        assert!(matches!(third, Started::Busy));
    }

    #[tokio::test]
    async fn a_receiver_that_keeps_failing_rests_while_others_are_served() {
        let (failing, reached) = receiver(Some(500));
        let (prompt, _) = receiver(Some(200));
        let dispatcher = dispatcher(&[("failing", &failing), ("prompt", &prompt)]);

        for attempt in 0..FAILURES_BEFORE_REST {
            let slot = dispatcher.slot().await;
            let sent = dispatcher.start(
                slot,
                "failing",
                format!("job-{attempt}"),
                "failed".into(),
                Source::Job,
            );

            assert!(!sending(sent).await.unwrap());
        }

        // The receiver rests: its notices wait, and nothing more is sent to it until the rest
        // is over.
        let now = Instant::now();

        assert_eq!(dispatcher.waiting(now), ["failing"]);
        let rested = dispatcher.start(
            dispatcher.slot().await,
            "failing",
            "6".into(),
            "x".into(),
            Source::Job,
        );

        assert!(matches!(rested, Started::Busy));
        assert_eq!(reached.load(std::sync::atomic::Ordering::SeqCst), 5);
        assert!(dispatcher.waiting(now + REST + Duration::from_secs(1)).is_empty());

        // Another receiver is served meanwhile.
        let slot = dispatcher.slot().await;

        let other = dispatcher.start(slot, "prompt", "7".into(), "succeeded".into(), Source::Job);

        assert!(sending(other).await.unwrap());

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

            held.push(sending(dispatcher.start(
                slot,
                project,
                "job".into(),
                "succeeded".into(),
                Source::Job,
            )));
        }

        assert!(
            tokio::time::timeout(Duration::from_millis(200), dispatcher.slot()).await.is_err(),
            "a ninth notice waits for a slot"
        );
    }

    #[tokio::test]
    async fn a_receiver_is_taken_before_the_next_notice_is_claimed() {
        let (stalled, reached) = receiver(None);
        let dispatcher = dispatcher(&[("burst", &stalled)]);
        let notice = |id: &str| Claimed {
            source: Source::Job,
            id: id.into(),
            project: "burst".into(),
            state: "succeeded".into(),
            attempts: 1,
        };
        // Two notices for one receiver ready at once, claimed as the query does: none whose
        // project is waiting for its receiver.
        let outbox = Mutex::new(vec![notice("first"), notice("second")]);
        let claim = |waiting: Vec<String>| {
            let mut outbox = outbox.lock().unwrap();
            let next = outbox.iter().position(|notice| !waiting.contains(&notice.project));

            std::future::ready(Ok::<_, ()>(next.map(|index| outbox.remove(index))))
        };

        let (first, started) = take(&dispatcher, claim).await.unwrap().expect("a notice");

        assert_eq!(first.id, "first");
        assert!(matches!(started, Started::Sending(_)));

        // Without anything else running in between, the second notice stays in the outbox
        // rather than being claimed for a receiver that is busy.
        assert!(take(&dispatcher, claim).await.unwrap().is_none());
        assert_eq!(outbox.lock().unwrap().len(), 1);

        let deadline = Instant::now() + Duration::from_secs(2);

        while reached.load(std::sync::atomic::Ordering::SeqCst) == 0 && Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(reached.load(std::sync::atomic::Ordering::SeqCst), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn a_notice_put_back_for_a_busy_receiver_goes_once_the_receiver_is_free() {
        let (url, reached) = receiver(Some(204));
        let dispatcher = dispatcher(&[("busy", &url)]);
        let receiver = dispatcher.targets.0["busy"].receiver.clone();
        let outbox = Mutex::new(Vec::new());
        let claim = |waiting: Vec<String>| {
            let mut outbox = outbox.lock().unwrap();
            let next =
                outbox.iter().position(|notice: &Claimed| !waiting.contains(&notice.project));

            std::future::ready(Ok::<_, ()>(next.map(|index| outbox.remove(index))))
        };
        let set_sending = |sending: bool| {
            dispatcher.receivers.lock().unwrap().entry(receiver.clone()).or_default().sending =
                sending;
        };

        // A notice is claimed while its receiver is busy with another one.
        set_sending(true);
        let slot = dispatcher.slot().await;
        let started =
            dispatcher.start(slot, "busy", "first".into(), "succeeded".into(), Source::Job);

        assert!(matches!(started, Started::Busy));

        // The receiver comes free while the notice is out of the outbox, so the delivery loop
        // finds nothing to take and waits.
        set_sending(false);
        assert!(take(&dispatcher, claim).await.unwrap().is_none());
        let woken = dispatcher.settled.notified();

        put_back(&dispatcher, async {
            outbox.lock().unwrap().push(Claimed {
                source: Source::Job,
                id: "first".into(),
                project: "busy".into(),
                state: "succeeded".into(),
                attempts: 1,
            });
            Ok::<_, ()>(())
        })
        .await
        .unwrap();

        // The loop wakes at once rather than at its next timed look, and the notice goes.
        tokio::time::timeout(Duration::from_millis(100), woken)
            .await
            .expect("the delivery loop is woken for the notice put back");
        let (taken, started) = take(&dispatcher, claim).await.unwrap().expect("the notice");

        assert_eq!(taken.id, "first");
        assert!(sending(started).await.unwrap());
        assert_eq!(reached.load(std::sync::atomic::Ordering::SeqCst), 1);
    }
}
