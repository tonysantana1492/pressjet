//! Durable notification delivery for signing envelopes.

use std::io::Read;
use std::time::Duration;

use deadpool_postgres::Pool;
use lettre::message::Mailbox;
use lettre::transport::smtp::authentication::Credentials;
use lettre::transport::smtp::client::{Certificate, Tls, TlsParameters};
use lettre::{Address, AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor};
use serde_json::json;
use url::{Host, Url};

use super::{assigned_invitation, database, digest, email_access, optional, otp, required};

const MAX_ATTEMPTS: i64 = 8;
const SMTP_DEADLINE: Duration = Duration::from_secs(8);

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Mode {
    Off,
    Local,
    Smtp,
}

impl Mode {
    pub fn read(default: Self) -> Result<Self, String> {
        match optional("PRESSJET_SIGNING_EMAIL")?.as_deref() {
            None => Ok(default),
            Some("off") => Ok(Self::Off),
            Some("local") => Ok(Self::Local),
            Some("smtp") => Ok(Self::Smtp),
            Some(_) => Err("PRESSJET_SIGNING_EMAIL must be off, local or smtp".into()),
        }
    }

    pub fn stored(enabled: bool, smtp: bool) -> Self {
        match (enabled, smtp) {
            (false, _) => Self::Off,
            (true, false) => Self::Local,
            (true, true) => Self::Smtp,
        }
    }

    pub fn enabled(self) -> bool {
        self != Self::Off
    }

    pub fn smtp(self) -> bool {
        self == Self::Smtp
    }

    pub fn check(self, address: &str) -> Result<(), &'static str> {
        if !self.enabled() {
            return Ok(());
        }
        let parsed = address.parse::<Address>().map_err(|_| "invalid_delivery_email")?;
        let test = parsed.domain().to_ascii_lowercase().ends_with(".test");
        match (self, test) {
            (Self::Local, false) => Err("test_email_required"),
            (Self::Smtp, true) => Err("smtp_email_required"),
            _ => Ok(()),
        }
    }
}

pub(super) fn smtp_origin() -> Result<String, String> {
    let value = required("PRESSJET_SIGNING_ORIGIN")?;
    let invalid = || "PRESSJET_SIGNING_ORIGIN must be an HTTPS origin in smtp mode".to_owned();
    let parsed = Url::parse(&value).map_err(|_| invalid())?;
    let origin = parsed.origin().ascii_serialization();
    if parsed.scheme() != "https"
        || parsed.port() == Some(0)
        || value.trim_end_matches('/') != origin
    {
        return Err(invalid());
    }
    Ok(origin)
}

fn smtp_port(value: &str) -> Result<u16, String> {
    value
        .parse::<u16>()
        .ok()
        .filter(|port| *port != 0)
        .ok_or_else(|| "Invalid PRESSJET_SIGNING_SMTP_PORT".into())
}

fn read_file(name: &str, path: &str, maximum: u64) -> Result<Vec<u8>, String> {
    let invalid = || format!("Invalid {name}");
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .map_err(|_| invalid())?
        .take(maximum + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| invalid())?;
    if bytes.is_empty() || bytes.len() as u64 > maximum {
        return Err(invalid());
    }
    Ok(bytes)
}

pub(super) struct Mail {
    transport: AsyncSmtpTransport<Tokio1Executor>,
    mode: Mode,
    origin: String,
    from: Mailbox,
    link_secret: Vec<u8>,
}

impl Mail {
    pub fn from_environment(link_secret: Vec<u8>) -> Result<Self, String> {
        match Mode::read(Mode::Local)? {
            Mode::Off => Err("pressjet signing mail requires local or smtp email mode".into()),
            Mode::Local => Self::local(link_secret),
            Mode::Smtp => Self::smtp(link_secret),
        }
    }

    fn local(link_secret: Vec<u8>) -> Result<Self, String> {
        let origin = required("PRESSJET_SIGNING_ORIGIN")?;
        let valid_origin = origin
            .strip_prefix("http://127.0.0.1:")
            .and_then(|port| port.parse::<u16>().ok())
            .is_some_and(|port| origin == format!("http://127.0.0.1:{port}") && port != 0);
        if !valid_origin {
            return Err("PRESSJET_SIGNING_ORIGIN must be a loopback HTTP origin with a port".into());
        }
        let port = smtp_port(&required("PRESSJET_SIGNING_SMTP_PORT")?)?;
        let transport = AsyncSmtpTransport::<Tokio1Executor>::builder_dangerous("127.0.0.1")
            .port(port)
            .timeout(Some(SMTP_DEADLINE))
            .build();
        let from = "PressJet <notifications@pressjet.test>".parse().expect("fixed local sender");
        Ok(Self { transport, mode: Mode::Local, origin, from, link_secret })
    }

    fn smtp(link_secret: Vec<u8>) -> Result<Self, String> {
        let origin = smtp_origin()?;
        let host = match Host::parse(&required("PRESSJET_SIGNING_SMTP_HOST")?) {
            Ok(Host::Domain(domain)) => domain,
            Ok(Host::Ipv4(address)) => address.to_string(),
            Ok(Host::Ipv6(address)) => address.to_string(),
            Err(_) => return Err("Invalid PRESSJET_SIGNING_SMTP_HOST".into()),
        };
        let mut parameters = TlsParameters::builder(host.clone());
        if let Some(root) = optional("PRESSJET_SIGNING_SMTP_CA_FILE")? {
            let bytes = read_file("PRESSJET_SIGNING_SMTP_CA_FILE", &root, 256 * 1024)?;
            let certificate = Certificate::from_pem(&bytes)
                .map_err(|_| "Invalid PRESSJET_SIGNING_SMTP_CA_FILE")?;
            parameters = parameters.add_root_certificate(certificate);
        }
        let tls = parameters.build().map_err(|_| "Invalid signing SMTP TLS settings")?;
        let (tls, default_port) = match optional("PRESSJET_SIGNING_SMTP_TLS")?.as_deref() {
            None | Some("starttls") => (Tls::Required(tls), 587),
            Some("implicit") => (Tls::Wrapper(tls), 465),
            _ => return Err("PRESSJET_SIGNING_SMTP_TLS must be starttls or implicit".into()),
        };
        let port = optional("PRESSJET_SIGNING_SMTP_PORT")?
            .as_deref()
            .map(smtp_port)
            .transpose()?
            .unwrap_or(default_port);
        let username = required("PRESSJET_SIGNING_SMTP_USERNAME")?;
        let path = required("PRESSJET_SIGNING_SMTP_PASSWORD_FILE")?;
        let bytes =
            zeroize::Zeroizing::new(read_file("PRESSJET_SIGNING_SMTP_PASSWORD_FILE", &path, 4096)?);
        let password = std::str::from_utf8(&bytes)
            .ok()
            .map(|value| {
                value.strip_suffix("\r\n").or_else(|| value.strip_suffix('\n')).unwrap_or(value)
            })
            .filter(|value| !value.is_empty() && !value.chars().any(char::is_control))
            .ok_or("Invalid PRESSJET_SIGNING_SMTP_PASSWORD_FILE")?;
        let from: Mailbox = required("PRESSJET_SIGNING_SMTP_FROM")?
            .parse()
            .map_err(|_| "Invalid PRESSJET_SIGNING_SMTP_FROM")?;
        Mode::Smtp.check(from.email.as_ref()).map_err(|_| "Invalid PRESSJET_SIGNING_SMTP_FROM")?;
        let transport = AsyncSmtpTransport::<Tokio1Executor>::builder_dangerous(host)
            .port(port)
            .tls(tls)
            .credentials(Credentials::new(username, password.to_owned()))
            .timeout(Some(SMTP_DEADLINE))
            .build();
        Ok(Self { transport, mode: Mode::Smtp, origin, from, link_secret })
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
            if self.deliver_account_link(db).await.is_err() {
                eprintln!("PressJet could not access the account email queue");
                tokio::time::sleep(Duration::from_secs(2)).await;
            }
            if self.deliver_team_invite(db).await.is_err() {
                eprintln!("PressJet could not access the team invitation queue");
                tokio::time::sleep(Duration::from_secs(2)).await;
            }
        }
    }

    async fn deliver_account_link(&self, db: &Pool) -> Result<(), Box<dyn std::error::Error>> {
        let connection = db.get().await?;
        connection
            .execute(
                "DELETE FROM signing_cloud_email_attempts WHERE expires_at <= clock_timestamp()",
                &[],
            )
            .await?;
        let Some(job) = connection
            .query_opt(
                "WITH next AS (
                SELECT id FROM signing_cloud_email_attempts
                WHERE smtp = $1 AND NOT delivery_finished AND used_at IS NULL AND attempt < $2
                  AND claim_until <= clock_timestamp() AND expires_at > clock_timestamp()
                ORDER BY claim_until, id FOR UPDATE SKIP LOCKED LIMIT 1
             )
             UPDATE signing_cloud_email_attempts a
             SET attempt = a.attempt + 1, claim_until = clock_timestamp() + interval '30 seconds'
             FROM next WHERE a.id = next.id
             RETURNING a.id, a.email, a.panel_origin, a.attempt",
                &[&self.mode.smtp(), &MAX_ATTEMPTS],
            )
            .await?
        else {
            return Ok(());
        };
        drop(connection);
        let id: &str = job.get(0);
        let address: &str = job.get(1);
        let origin: &str = job.get(2);
        let attempt: i64 = job.get(3);
        let link =
            format!("{origin}/email-access#{id}.{}", email_access::proof(&self.link_secret, id));
        let body = format!(
            "Use this one-time link in the browser that requested it. It expires in 10 minutes.\n\n{link}\n\nIf you did not request this link, you can ignore this message.\n"
        );
        let status = self
            .transmit_access(address, id, "Your PressJet Cloud sign-in link", body, attempt)
            .await;
        let delay = 2_i32.pow((attempt - 1).clamp(0, 7) as u32);
        db.get()
            .await?
            .execute(
                "UPDATE signing_cloud_email_attempts SET delivery_finished = $3,
                 claim_until = clock_timestamp() + make_interval(secs => $4::int)
             WHERE id = $1 AND attempt = $2 AND used_at IS NULL",
                &[&id, &attempt, &(status != "queued"), &delay],
            )
            .await?;
        Ok(())
    }

    async fn deliver_team_invite(&self, db: &Pool) -> Result<(), Box<dyn std::error::Error>> {
        let Some(job) = db.get().await?.query_opt(
            "WITH next AS (
                SELECT i.id, o.display_name FROM signing_cloud_team_invites i
                JOIN signing_cloud_workspaces w ON w.id = i.workspace_id
                JOIN signing_cloud_organizations o ON o.id = w.organization_id
                JOIN signing_cloud_members m ON m.workspace_id = i.workspace_id AND m.id = i.invited_by
                  AND m.active AND m.role = 'admin' AND m.access_version = i.inviter_version
                WHERE i.smtp = $1 AND NOT i.delivery_finished AND i.revoked_at IS NULL AND i.accepted_at IS NULL
                  AND i.attempt < $2 AND i.claim_until <= clock_timestamp() AND i.expires_at > clock_timestamp()
                ORDER BY i.claim_until, i.id FOR UPDATE OF i SKIP LOCKED LIMIT 1
             )
             UPDATE signing_cloud_team_invites i
             SET attempt = i.attempt + 1, claim_until = clock_timestamp() + interval '30 seconds'
             FROM next WHERE i.id = next.id
             RETURNING i.id, i.email, i.panel_origin, i.attempt, next.display_name, i.role",
            &[&self.mode.smtp(), &MAX_ATTEMPTS],
        ).await? else {
            return Ok(());
        };
        let id: &str = job.get(0);
        let address: &str = job.get(1);
        let origin: &str = job.get(2);
        let attempt: i64 = job.get(3);
        let link = format!(
            "{origin}/team-invitation#{id}.{}",
            email_access::invitation_proof(&self.link_secret, id),
        );
        let workspace: &str = job.get(4);
        let role = match job.get::<_, &str>(5) {
            "admin" => "administrator",
            "sender" => "sender",
            _ => "viewer",
        };
        let body = format!(
            "You were invited to join {workspace} on PressJet Cloud.\nRole: {role}\n\nOpen the invitation within 7 days and verify your email to join.\n\n{link}\n"
        );
        let status = self
            .transmit_access(address, id, "Your PressJet Cloud team invitation", body, attempt)
            .await;
        let delay = 2_i32.pow((attempt - 1).clamp(0, 7) as u32);
        db.get()
            .await?
            .execute(
                "UPDATE signing_cloud_team_invites SET delivery_finished = $3,
                 claim_until = clock_timestamp() + make_interval(secs => $4::int),
                 delivered_at = CASE WHEN $5 THEN clock_timestamp() ELSE NULL END
             WHERE id = $1 AND attempt = $2 AND revoked_at IS NULL AND accepted_at IS NULL",
                &[&id, &attempt, &(status != "queued"), &delay, &(status == "accepted")],
            )
            .await?;
        Ok(())
    }

    async fn transmit_access(
        &self,
        address: &str,
        id: &str,
        subject: &str,
        body: String,
        attempt: i64,
    ) -> &'static str {
        let Ok(to) = address.parse::<Mailbox>() else { return "failed" };
        let Ok(message) = Message::builder()
            .from(self.from.clone())
            .to(to)
            .subject(subject)
            .message_id(Some(format!("<{id}.access@{}>", self.from.email.domain())))
            .body(body)
        else {
            return "failed";
        };
        self.transmit(message, attempt).await
    }

    async fn deliver_one(&self, db: &Pool) -> Result<(), Box<dyn std::error::Error>> {
        let connection = db.get().await?;
        let Some(job) = connection
            .query_opt(
                "WITH next AS (
                SELECT n.participant_id, n.kind FROM signing_notifications n
                JOIN signing_participants p ON p.id = n.participant_id
                JOIN signing_envelopes e ON e.id = p.envelope_id
                WHERE n.status = 'queued' AND n.claim_until <= clock_timestamp() AND e.smtp_delivery = $1
                  AND (n.kind <> 'reminder' OR e.status <> 'open' OR e.expires_at <= clock_timestamp()
                       OR NOT EXISTS (SELECT 1 FROM signing_notifications i
                          WHERE i.participant_id = p.id AND i.kind = 'invitation' AND i.status = 'queued'))
                ORDER BY n.claim_until, n.participant_id, n.kind FOR UPDATE OF n SKIP LOCKED LIMIT 1
             )
             UPDATE signing_notifications n
             SET attempt = n.attempt + 1, claim_until = clock_timestamp() + interval '30 seconds'
             FROM next WHERE n.participant_id = next.participant_id AND n.kind = next.kind
             RETURNING n.participant_id, n.kind, n.attempt, n.generation",
                &[&self.mode.smtp()],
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
                "SELECT p.email, p.token_sha, e.signer_ui, p.invitation_nonce, challenge.nonce, p.participant_kind,
                       p.expected_name, NULLIF(settings.brand_name, ''),
                       signing_cloud_invitation_version(e.regulated_records,e.certificate_policy,e.require_verified_decisions,p.recipient_auth)
             FROM signing_participants p JOIN signing_envelopes e ON e.id = p.envelope_id
             JOIN signing_participant_turns turn ON turn.id = p.id
             JOIN signing_notifications n ON n.participant_id = p.id AND n.kind = $2 AND n.generation = $3
             LEFT JOIN signing_artifacts a ON a.envelope_id = e.id
             LEFT JOIN signing_cloud_workspace_settings settings ON settings.project = e.project
             LEFT JOIN signing_otp_challenges challenge ON challenge.participant_id = p.id
             LEFT JOIN signing_notifications invite ON invite.participant_id = p.id AND invite.kind = 'invitation'
             WHERE p.id = $1 AND e.notify_by_email AND (
               (($2 = 'invitation' OR ($2 = 'reminder' AND invite.status = 'accepted'))
                 AND e.status = 'open' AND p.decision IS NULL
                 AND e.expires_at > clock_timestamp()
                 AND turn.unblocked) OR
               ($2 = 'completion' AND e.status = 'available'
                  AND (p.decision->>'action' = 'accept' OR p.participant_kind IN ('reader', 'cc'))
                  AND a.published_at + interval '7 days' > clock_timestamp()) OR
               ($2 = 'otp' AND challenge.verified_at IS NULL AND challenge.expires_at > clock_timestamp()
                 AND turn.unblocked AND
                 ((p.participant_kind <> 'cc' AND e.status IN ('open','finalizing') AND e.expires_at > clock_timestamp()) OR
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
            let token = assigned_invitation(&self.link_secret, participant, row.get(3), row.get(8));
            if self.mode.check(address).is_err() {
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
                self.send(
                    address,
                    &message,
                    kind,
                    (row.get(5), row.get(6), row.get(7)),
                    &link,
                    attempt,
                )
                .await
            }
        } else {
            "skipped"
        };
        let wait_seconds = 2_i32.pow((attempt - 1).clamp(0, 7) as u32);
        let mut connection = db.get().await?;
        let tx = connection.transaction().await?;
        if kind == "reminder" {
            tx.query_one(
                "SELECT e.id FROM signing_envelopes e JOIN signing_participants p ON p.envelope_id = e.id
                 WHERE p.id = $1 FOR UPDATE OF e",
                &[&participant],
            ).await?;
        }
        let updated = tx
            .query_opt(
                "UPDATE signing_notifications n SET status = $4,
                 reminders_sent = n.reminders_sent + CASE WHEN $2 = 'reminder' AND $4 = 'accepted' THEN 1 ELSE 0 END,
                 claim_until = clock_timestamp() + make_interval(secs => $5::int)
             FROM signing_participants p
             WHERE n.participant_id = $1 AND p.id = n.participant_id AND n.kind = $2
               AND n.attempt = $3 AND n.status = 'queued' AND n.generation = $6
             RETURNING p.envelope_id, p.signing_role, n.reminders_sent",
                &[&participant, &kind, &attempt, &status, &wait_seconds, &generation],
            )
            .await?;
        if kind == "reminder"
            && status == "accepted"
            && let Some(assignment) = updated
        {
            database::cloud_event(&tx, assignment.get(0), "reminded", &json!({
                "participantId": participant, "role": assignment.get::<_, &str>(1), "automatic": true,
                "reminderNumber": assignment.get::<_, i32>(2),
            })).await?;
            tx.execute(
                "UPDATE signing_notifications n SET status='queued', attempt=0, generation=n.generation+1,
                    claim_until=clock_timestamp()+make_interval(mins => e.reminder_every_minutes)
                 FROM signing_participants p JOIN signing_envelopes e ON e.id=p.envelope_id
                 WHERE n.participant_id=p.id AND p.id=$1 AND n.kind='reminder' AND n.status='accepted'
                   AND p.decision IS NULL AND e.status='open' AND e.expires_at > clock_timestamp()
                   AND e.reminder_every_minutes IS NOT NULL",
                &[&participant],
            ).await?;
        }
        tx.commit().await?;
        Ok(())
    }

    async fn send(
        &self,
        address: &str,
        participant: &str,
        kind: &str,
        identity: (&str, Option<&str>, Option<&str>),
        link: &str,
        attempt: i64,
    ) -> &'static str {
        let (role, name, brand) = identity;
        let Ok(to) = address.parse::<Mailbox>() else { return "failed" };
        let (subject, action) = if kind == "invitation" {
            match role {
                "reader" => ("Agreement ready for review", "Read the agreement at this link"),
                "witness" => (
                    "Agreement ready for you to witness",
                    "Review the agreement and sign as a witness at this link",
                ),
                _ => (
                    "Agreement ready for your signature",
                    "Review and sign the agreement at this link",
                ),
            }
        } else if kind == "reminder" {
            (
                "Reminder: Agreement waiting for your response",
                "Review the agreement and complete your assigned step",
            )
        } else if kind == "otp" {
            (
                "Your PressJet verification code",
                "Enter this verification code on the agreement page",
            )
        } else if matches!(role, "reader" | "cc") {
            ("Your signed agreement is ready", "Download the signed agreement at this link")
        } else {
            (
                "Your signed agreement is ready",
                "Download the signed agreement and its signing evidence",
            )
        };
        let domain = self.from.email.domain();
        let greeting = name.map_or_else(String::new, |name| format!("Hello {name},\n\n"));
        let sender =
            brand.map_or_else(|| "PressJet".to_owned(), |name| format!("{name} via PressJet"));
        let Ok(message) = Message::builder()
            .from(self.from.clone())
            .to(to)
            .subject(subject)
            .message_id(Some(format!("<{participant}.{kind}@{domain}>")))
            .body(format!("{greeting}{action}:\n\n{link}\n\n{sender}\n"))
        else {
            return "failed";
        };
        self.transmit(message, attempt).await
    }

    async fn transmit(&self, message: Message, attempt: i64) -> &'static str {
        match tokio::time::timeout(SMTP_DEADLINE, self.transport.send(message)).await {
            Ok(Ok(_)) => "accepted",
            Ok(Err(error)) if error.is_permanent() => "failed",
            _ if attempt < MAX_ATTEMPTS => "queued",
            _ => "failed",
        }
    }
}
