//! Durable notification delivery for the loopback signing pilot.

use std::time::Duration;

use deadpool_postgres::Pool;
use lettre::message::Mailbox;
use lettre::{Address, AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor};

use super::{assigned_invitation, digest, otp, required};

const MAX_ATTEMPTS: i64 = 8;
const SMTP_DEADLINE: Duration = Duration::from_secs(8);

pub(super) fn is_test_address(address: &str) -> bool {
    address
        .parse::<Address>()
        .is_ok_and(|address| address.domain().to_ascii_lowercase().ends_with(".test"))
}

pub(super) struct LocalMail {
    transport: AsyncSmtpTransport<Tokio1Executor>,
    origin: String,
    link_secret: Vec<u8>,
}

impl LocalMail {
    pub fn from_environment(link_secret: Vec<u8>) -> Result<Self, String> {
        let origin = required("PRESSJET_SIGNING_ORIGIN")?;
        let valid_origin = origin
            .strip_prefix("http://127.0.0.1:")
            .and_then(|port| port.parse::<u16>().ok())
            .is_some_and(|port| origin == format!("http://127.0.0.1:{port}") && port != 0);
        if !valid_origin {
            return Err("PRESSJET_SIGNING_ORIGIN must be a loopback HTTP origin with a port".into());
        }
        let port = required("PRESSJET_SIGNING_SMTP_PORT")?
            .parse::<u16>()
            .ok()
            .filter(|port| *port != 0)
            .ok_or("Invalid PRESSJET_SIGNING_SMTP_PORT")?;
        let transport = AsyncSmtpTransport::<Tokio1Executor>::builder_dangerous("127.0.0.1")
            .port(port)
            .timeout(Some(SMTP_DEADLINE))
            .build();
        Ok(Self { transport, origin, link_secret })
    }

    pub async fn run(&self, db: &Pool) {
        let mut ticks = tokio::time::interval(Duration::from_millis(250));
        ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            ticks.tick().await;
            if self.deliver_one(db).await.is_err() {
                eprintln!("PressJet signing mail could not access the notification queue");
                tokio::time::sleep(Duration::from_secs(2)).await;
            }
        }
    }

    async fn deliver_one(&self, db: &Pool) -> Result<(), Box<dyn std::error::Error>> {
        let connection = db.get().await?;
        let Some(job) = connection
            .query_opt(
                "WITH next AS (
                SELECT participant_id, kind FROM signing_notifications
                WHERE status = 'queued' AND claim_until <= clock_timestamp()
                ORDER BY claim_until, participant_id, kind FOR UPDATE SKIP LOCKED LIMIT 1
             )
             UPDATE signing_notifications n
             SET attempt = n.attempt + 1, claim_until = clock_timestamp() + interval '30 seconds'
             FROM next WHERE n.participant_id = next.participant_id AND n.kind = next.kind
             RETURNING n.participant_id, n.kind, n.attempt, n.generation",
                &[],
            )
            .await?
        else {
            return Ok(());
        };

        let participant: &str = job.get(0);
        let kind: &str = job.get(1);
        let attempt: i64 = job.get(2);
        let generation: i32 = job.get(3);
        let audience = connection
            .query_opt(
                "SELECT p.email, p.token_sha, e.signer_ui, p.invitation_nonce, challenge.nonce
             FROM signing_participants p JOIN signing_envelopes e ON e.id = p.envelope_id
             JOIN signing_participant_turns turn ON turn.id = p.id
             JOIN signing_notifications n ON n.participant_id = p.id AND n.kind = $2 AND n.generation = $3
             LEFT JOIN signing_artifacts a ON a.envelope_id = e.id
             LEFT JOIN signing_otp_challenges challenge ON challenge.participant_id = p.id
             WHERE p.id = $1 AND e.notify_by_email AND (
               ($2 = 'invitation' AND e.status = 'open' AND p.decision IS NULL
                 AND e.expires_at > clock_timestamp()
                 AND turn.unblocked) OR
               ($2 = 'completion' AND e.status = 'available' AND p.decision->>'action' = 'accept'
                  AND a.published_at + interval '7 days' > clock_timestamp()) OR
               ($2 = 'otp' AND challenge.verified_at IS NULL AND challenge.expires_at > clock_timestamp()
                 AND turn.unblocked AND
                 ((e.status IN ('open','finalizing') AND e.expires_at > clock_timestamp()) OR
                  (e.status = 'available' AND a.published_at + interval '7 days' > clock_timestamp())))
             )",
                &[&participant, &kind, &generation],
            )
            .await?;
        drop(connection);

        let status = if attempt > MAX_ATTEMPTS {
            "failed"
        } else if let Some(row) = audience {
            let address: &str = row.get(0);
            let token = assigned_invitation(&self.link_secret, participant, row.get(3));
            if !is_test_address(address) {
                "failed"
            } else if digest(token.as_bytes()) != row.get::<_, &str>(1) {
                // A rolling restart with a mismatched secret can be corrected before the next retry.
                if attempt == MAX_ATTEMPTS { "failed" } else { "queued" }
            } else {
                let link = if kind == "otp" {
                    otp::code(&self.link_secret, participant, row.get(4))
                } else {
                    match row.get::<_, Option<&str>>(2) {
                        Some(ui) => format!("{ui}#{token}"),
                        None => format!("{}/sign#{token}", self.origin),
                    }
                };
                let message = if generation == 0 {
                    participant.to_owned()
                } else {
                    format!("{participant}.{generation}")
                };
                self.send(address, &message, kind, &link, attempt).await
            }
        } else {
            "skipped"
        };
        let wait_seconds = 2_i32.pow((attempt - 1).clamp(0, 7) as u32);
        db.get()
            .await?
            .execute(
                "UPDATE signing_notifications SET status = $4,
                 claim_until = clock_timestamp() + make_interval(secs => $5::int)
             WHERE participant_id = $1 AND kind = $2 AND attempt = $3 AND status = 'queued' AND generation = $6",
                &[&participant, &kind, &attempt, &status, &wait_seconds, &generation],
            )
            .await?;
        Ok(())
    }

    async fn send(
        &self,
        address: &str,
        participant: &str,
        kind: &str,
        link: &str,
        attempt: i64,
    ) -> &'static str {
        let Ok(to) = address.parse::<Mailbox>() else { return "failed" };
        let (subject, action) = if kind == "invitation" {
            ("Agreement ready for your signature", "Review and sign the agreement at this link")
        } else if kind == "otp" {
            (
                "Your PressJet verification code",
                "Enter this verification code on the agreement page",
            )
        } else {
            (
                "Your signed agreement is ready",
                "Download the signed agreement and its signing evidence",
            )
        };
        let from = "PressJet <notifications@pressjet.test>".parse().expect("fixed local sender");
        let Ok(message) = Message::builder()
            .from(from)
            .to(to)
            .subject(subject)
            .message_id(Some(format!("<{participant}.{kind}@pressjet.test>")))
            .body(format!("{action}:\n\n{link}\n\nPressJet\n"))
        else {
            return "failed";
        };
        match tokio::time::timeout(SMTP_DEADLINE, self.transport.send(message)).await {
            Ok(Ok(_)) => "accepted",
            Ok(Err(error)) if error.is_permanent() => "failed",
            _ if attempt < MAX_ATTEMPTS => "queued",
            _ => "failed",
        }
    }
}
