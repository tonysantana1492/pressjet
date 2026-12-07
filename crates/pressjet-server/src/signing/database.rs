use std::time::Duration;

use axum::body::Bytes;
use base64::{Engine, engine::general_purpose::STANDARD};
use deadpool_postgres::Pool as Database;
use pressjet_engine::Operation;
use serde_json::{Value, json};

use crate::pool::Pool;

use super::{digest, unbundle, worker_job};

pub async fn initialize(db: &Database) -> Result<(), Box<dyn std::error::Error>> {
    let schema = include_str!("schema.sql");
    let version = digest(schema.as_bytes());
    let mut connection = db.get().await?;
    let transaction = connection.transaction().await?;
    transaction.query_one("SELECT pg_advisory_xact_lock(7531858892743146001)", &[]).await?;
    transaction
        .batch_execute(
            "CREATE TABLE IF NOT EXISTS signing_schema_versions (sha256 text PRIMARY KEY)",
        )
        .await?;
    // Workers and the HTTP process boot independently. Avoid schema locks on live data
    // when another process has already applied this version.
    let applied: bool = transaction
        .query_one(
            "SELECT EXISTS (SELECT 1 FROM signing_schema_versions WHERE sha256 = $1)",
            &[&version],
        )
        .await?
        .get(0);
    if !applied {
        transaction.batch_execute(schema).await?;
        transaction
            .execute("INSERT INTO signing_schema_versions (sha256) VALUES ($1)", &[&version])
            .await?;
    }
    transaction.commit().await?;
    Ok(())
}

pub async fn enqueue_stage_invitations(
    tx: &deadpool_postgres::Transaction<'_>,
    envelope: &str,
    stage: i32,
) -> Result<(), tokio_postgres::Error> {
    tx.execute(
        "INSERT INTO signing_notifications (participant_id, kind, claim_until)
         SELECT p.id, message.kind, message.send_at
         FROM signing_participants p JOIN signing_envelopes e ON e.id = p.envelope_id
         CROSS JOIN LATERAL (
             SELECT 'invitation' AS kind, clock_timestamp() AS send_at
             UNION ALL
             SELECT 'reminder', clock_timestamp() + make_interval(mins => e.reminder_after_minutes)
             WHERE e.reminder_after_minutes IS NOT NULL AND p.participant_kind IN ('signer','approver','witness')
         ) message
         WHERE e.id = $1 AND COALESCE(p.routing_stage, p.position + 1) = $2 AND e.notify_by_email
           AND p.participant_kind <> 'cc'
         ON CONFLICT DO NOTHING",
        &[&envelope, &stage],
    )
    .await?;
    Ok(())
}

pub async fn cloud_event(
    tx: &deadpool_postgres::Transaction<'_>,
    envelope: &str,
    kind: &str,
    data: &Value,
) -> Result<(), tokio_postgres::Error> {
    tx.execute(
        "WITH event AS (
             INSERT INTO signing_cloud_events (envelope_id, kind, data)
             SELECT id, $2, $3 FROM signing_envelopes WHERE id = $1 AND review_sha IS NOT NULL
             RETURNING cursor, envelope_id
         )
         INSERT INTO signing_cloud_webhook_deliveries (event_cursor, project, target_id, url_sha)
         SELECT event.cursor, t.project, t.target_id, t.url_sha FROM event
         JOIN signing_envelopes e ON e.id = event.envelope_id
         JOIN signing_cloud_webhook_targets t ON t.project = e.project AND t.enabled",
        &[&envelope, &kind, data],
    )
    .await?;
    Ok(())
}

pub async fn cancel_reminders(
    tx: &deadpool_postgres::Transaction<'_>,
    envelope: &str,
) -> Result<(), tokio_postgres::Error> {
    tx.execute(
        "UPDATE signing_notifications n SET status = 'skipped'
         FROM signing_participants p WHERE p.envelope_id = $1 AND n.participant_id = p.id
           AND n.kind = 'reminder' AND n.status = 'queued'",
        &[&envelope],
    )
    .await?;
    Ok(())
}

pub async fn close_pending(
    db: &Database,
    pool: &Pool,
    level: pressjet_pades::Level,
    personal_level: pressjet_pades::Level,
    services: &crate::config::SignatureServices,
) {
    let mut tick = tokio::time::interval(Duration::from_millis(250));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        tick.tick().await;
        if let Err(error) = close_one(db, pool, level, personal_level, services).await {
            // Jobs and their history remain in PostgreSQL across process restarts.
            eprintln!("PressJet signing worker: {error}");
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
    }
}

pub(super) async fn maintain_retention(db: &Database) {
    let mut tick = tokio::time::interval(Duration::from_secs(60));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        tick.tick().await;
        if let Err(error) = purge_expired_artifacts(db).await {
            eprintln!("PressJet signing retention: {error}");
        }
        if super::http::privacy::erase_due(db).await.is_err() {
            eprintln!("PressJet signing privacy: could not process pending erasure requests");
        }
        if let Ok(connection) = db.get().await
            && connection
                .execute(
                    "DELETE FROM signing_cloud_eid_attempts WHERE expires_at<=clock_timestamp()",
                    &[],
                )
                .await
                .is_err()
        {
            eprintln!("PressJet signing identity: could not remove expired verification attempts");
        }
    }
}

pub(super) async fn publish_expirations(db: &Database) {
    let mut tick = tokio::time::interval(Duration::from_secs(3));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        tick.tick().await;
        if let Err(error) = expire_envelopes(db).await {
            eprintln!("PressJet Cloud deadline worker: {error}");
        }
    }
}

async fn expire_envelopes(db: &Database) -> Result<(), Box<dyn std::error::Error>> {
    let mut connection = db.get().await?;
    let tx = connection.transaction().await?;
    let mut due=tx.query(
        "WITH due AS (
            SELECT id FROM signing_envelopes WHERE status='open' AND expires_at<=clock_timestamp()
              AND review_sha IS NOT NULL ORDER BY expires_at,id FOR UPDATE SKIP LOCKED LIMIT 64
         )
         UPDATE signing_envelopes e SET status='expired' FROM due WHERE e.id=due.id
         RETURNING e.id,e.project,to_char(e.expires_at AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"')",
        &[],
    ).await?;
    // Audit-chain heads are locked in workspace order when multiple workers drain a backlog.
    due.sort_by(|left, right| left.get::<_, &str>(1).cmp(right.get::<_, &str>(1)));
    for row in due {
        let id: &str = row.get(0);
        cancel_reminders(&tx, id).await?;
        cloud_event(&tx, id, "expired", &json!({"expiresAt":row.get::<_,&str>(2)})).await?;
    }
    tx.commit().await?;
    connection
        .execute(
            "DELETE FROM signing_cloud_hosted_signatures WHERE id IN
           (SELECT id FROM signing_cloud_hosted_signatures WHERE expires_at<=clock_timestamp()
             ORDER BY expires_at LIMIT 64 FOR UPDATE SKIP LOCKED)",
            &[],
        )
        .await?;

    Ok(())
}

async fn purge_expired_artifacts(db: &Database) -> Result<(), Box<dyn std::error::Error>> {
    let mut connection = db.get().await?;
    let tx = connection.transaction().await?;
    let ids: Vec<String> = tx
        .query(
            "WITH due AS (
             SELECT id FROM signing_envelopes WHERE artifact_expires_at <= clock_timestamp()
               AND artifacts_purged_at IS NULL AND NOT privacy_hold AND NOT regulated_records ORDER BY artifact_expires_at,id
               FOR UPDATE SKIP LOCKED LIMIT 32
         )
         UPDATE signing_envelopes e SET artifacts_purged_at = clock_timestamp()
         FROM due WHERE e.id = due.id RETURNING e.id",
            &[],
        )
        .await?
        .into_iter()
        .map(|row| row.get(0))
        .collect();
    if !ids.is_empty() {
        tx.execute(
            "UPDATE signing_document_artifacts SET pdf = ''::bytea WHERE envelope_id = ANY($1)",
            &[&ids],
        )
        .await?;
        tx.execute(
            "UPDATE signing_artifacts SET pdf = ''::bytea, evidence = ''::bytea,
                certificate = CASE WHEN certificate IS NOT NULL THEN ''::bytea END
             WHERE envelope_id = ANY($1)",
            &[&ids],
        )
        .await?;
        tx.execute(
            "UPDATE signing_personal_signatures s SET signed_pdf = NULL, prepared_pdf = ''::bytea
             FROM signing_participants p WHERE p.id = s.participant_id AND p.envelope_id = ANY($1)",
            &[&ids],
        )
        .await?;
        tx.execute(
            "UPDATE signing_notifications n SET status = 'skipped'
             FROM signing_participants p WHERE p.id = n.participant_id
               AND p.envelope_id = ANY($1) AND n.status = 'queued'",
            &[&ids],
        )
        .await?;
    }
    tx.execute(
        "WITH expired AS (
             SELECT id FROM signing_cloud_csc_authorizations WHERE status = 'waiting'
               AND expires_at <= clock_timestamp() ORDER BY expires_at,id
               FOR UPDATE SKIP LOCKED LIMIT 32
         )
         UPDATE signing_cloud_csc_authorizations a SET verifier = NULL,status = 'denied'
         FROM expired WHERE a.id = expired.id",
        &[],
    )
    .await?;
    tx.commit().await?;
    Ok(())
}

async fn close_one(
    db: &Database,
    pool: &Pool,
    level: pressjet_pades::Level,
    personal_level: pressjet_pades::Level,
    services: &crate::config::SignatureServices,
) -> Result<(), Box<dyn std::error::Error>> {
    let seconds = if level.max(personal_level) > pressjet_pades::Level::BB { 360_i32 } else { 90 };
    let connection = db.get().await?;
    let Some(job) = connection.query_opt(
        "WITH next AS (
            SELECT envelope_id FROM signing_close_jobs
            WHERE NOT published AND claim_until <= clock_timestamp()
            ORDER BY claim_until, envelope_id FOR UPDATE SKIP LOCKED LIMIT 1
         )
         UPDATE signing_close_jobs AS job
         SET generation = job.generation + 1, claim_until = clock_timestamp() + make_interval(secs =>
              CASE WHEN e.certificate_policy IS NOT NULL OR ($1::int > 90 AND EXISTS (
                  SELECT 1 FROM signing_participants p WHERE p.envelope_id=e.id AND p.certificate_sha IS NOT NULL
              )) THEN 360 + 3 * GREATEST(0, (SELECT count(*)::int FROM signing_participants p
                  WHERE p.envelope_id=e.id AND p.certificate_sha IS NOT NULL)-1)
              ELSE $1::int END)
         FROM next JOIN signing_envelopes e ON e.id=next.envelope_id WHERE job.envelope_id = next.envelope_id
         RETURNING job.envelope_id, job.generation",
        &[&seconds],
    ).await? else {
        return Ok(());
    };
    let id: String = job.get(0);
    let generation: i64 = job.get(1);
    drop(connection);

    let result = create_artifacts(db, pool, &id, level, personal_level, services).await;
    let Some(Artifacts { evidence, pdf, documents, certificate }) = result.ok() else {
        db.get()
            .await?
            .execute(
                "UPDATE signing_close_jobs
             SET claim_until = clock_timestamp() + interval '10 seconds', last_error = 'seal_failed'
             WHERE envelope_id = $1 AND generation = $2 AND NOT published",
                &[&id, &generation],
            )
            .await?;
        return Err("a pending agreement could not be sealed and remains queued".into());
    };

    let mut connection = db.get().await?;
    let tx = connection.transaction().await?;
    if tx
        .execute(
            "UPDATE signing_close_jobs SET published = true, last_error = NULL
         WHERE envelope_id = $1 AND generation = $2 AND NOT published
           AND claim_until > clock_timestamp()",
            &[&id, &generation],
        )
        .await?
        != 1
    {
        return Ok(());
    }
    tx.execute(
        "INSERT INTO signing_artifacts (envelope_id, pdf, evidence, pdf_sha, evidence_sha, certificate, certificate_sha)
         VALUES ($1, $2, $3, $4, $5, $6, $7)",
        &[&id, &pdf.as_ref(), &evidence.as_ref(), &digest(&pdf), &digest(&evidence),
          &certificate.as_deref(), &certificate.as_ref().map(|bytes| digest(bytes))],
    )
    .await?;
    for (index, document) in documents.iter().enumerate() {
        tx.execute(
            "INSERT INTO signing_document_artifacts (envelope_id, position, pdf, pdf_sha)
             VALUES ($1, $2, $3, $4)",
            &[&id, &(index as i32 + 1), &document.as_ref(), &digest(document)],
        )
        .await?;
    }
    if tx.execute(
        "UPDATE signing_envelopes SET status = 'available',
             artifact_expires_at = clock_timestamp() + make_interval(days => artifact_retention_days)
         WHERE id = $1 AND status = 'finalizing'",
        &[&id],
    ).await? != 1 {
        return Err("the agreement was not ready for publication".into());
    }
    discard_drawings(&tx, &id).await?;
    cloud_event(&tx, &id, "published", &json!({"evidenceSha256": digest(&evidence)})).await?;
    tx.execute(
        "INSERT INTO signing_notifications (participant_id, kind)
         SELECT p.id, 'completion'
         FROM signing_participants p JOIN signing_envelopes e ON e.id = p.envelope_id
         WHERE e.id = $1 AND e.notify_by_email
         ON CONFLICT DO NOTHING",
        &[&id],
    )
    .await?;
    tx.commit().await?;
    Ok(())
}

pub(super) async fn discard_drawings(
    tx: &deadpool_postgres::Transaction<'_>,
    id: &str,
) -> Result<(), tokio_postgres::Error> {
    tx.execute(
        "UPDATE signing_participants SET signature_drawing = NULL WHERE envelope_id = $1 AND signature_drawing IS NOT NULL",
        &[&id],
    ).await?;
    Ok(())
}

struct Artifacts {
    evidence: Bytes,
    pdf: Bytes,
    documents: Vec<Bytes>,
    certificate: Option<Bytes>,
}

fn take_pdf(output: &mut Bytes) -> Result<Bytes, Box<dyn std::error::Error>> {
    let header = output.get(..4).ok_or("invalid closing document frame")?;
    let length = u32::from_be_bytes(header.try_into()?) as usize;
    if length > output.len() - 4 {
        return Err("truncated closing document frame".into());
    }
    let frame = output.split_to(length + 4).slice(4..);
    if !frame.starts_with(b"%PDF-") {
        return Err("closing worker returned an invalid PDF".into());
    }
    Ok(frame)
}

async fn create_artifacts(
    db: &Database,
    pool: &Pool,
    id: &str,
    level: pressjet_pades::Level,
    personal_level: pressjet_pades::Level,
    services: &crate::config::SignatureServices,
) -> Result<Artifacts, Box<dyn std::error::Error>> {
    let connection = db.get().await?;
    let row = connection.query_one(
        "SELECT e.project, r.id, r.template_id, r.template_sha, r.pdf_sha, r.pdf, r.pages, r.fields,
                to_char(clock_timestamp() AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"'), e.review_sha,e.certificate_policy,e.certificate_provider,e.regulated_records
         FROM signing_envelopes e JOIN signing_revisions r
           ON r.project = e.project AND r.id = e.revision_id
         WHERE e.id = $1 AND e.status = 'finalizing'",
        &[&id],
    ).await?;
    let (acceptances, stages): (Vec<_>, Vec<_>) = connection
        .query(
            "SELECT decision, routing_stage FROM signing_participants
             WHERE envelope_id = $1 AND participant_kind IN ('signer', 'approver', 'witness') ORDER BY position",
            &[&id],
        )
        .await?
        .into_iter()
        .map(|row| (row.get::<_, Value>(0), row.get::<_, Option<i32>>(1)))
        .unzip();
    if let Some(review) = row.get::<_, Option<String>>(9) {
        let documents = connection.query(
            "SELECT d.position, r.id, r.pdf_sha, r.pdf, r.fields FROM signing_envelope_documents d
             JOIN signing_revisions r ON r.project = d.project AND r.id = d.revision_id
             WHERE d.envelope_id = $1 ORDER BY d.position",
            &[&id],
        ).await?;
        let personal = connection
            .query_opt(
                "SELECT s.signed_pdf FROM signing_participants p
             JOIN signing_personal_signatures s ON s.participant_id = p.id
             WHERE p.envelope_id = $1 AND p.certificate_sha IS NOT NULL AND s.signed_pdf IS NOT NULL
             ORDER BY p.routing_stage DESC LIMIT 1",
                &[&id],
            )
            .await?;
        let drawings: serde_json::Map<String, Value> = connection.query(
            "SELECT signing_role, signature_drawing FROM signing_participants WHERE envelope_id = $1 AND signature_drawing IS NOT NULL",
            &[&id],
        ).await?.into_iter().map(|row| (row.get(0), row.get(1))).collect();
        drop(connection);
        let (docs, originals): (Vec<_>, Vec<_>) = documents
            .iter()
            .map(|document| {
                let pdf: &[u8] = document.get(3);
                (
                    json!({
                        "position": document.get::<_, i32>(0),
                        "revisionId": document.get::<_, &str>(1),
                        "originalPdfSha256": document.get::<_, &str>(2),
                        "fields": document.get::<_, Value>(4),
                    }),
                    STANDARD.encode(pdf),
                )
            })
            .unzip();
        let count = docs.len();
        let metadata = json!({
            "format": "pressjet-cloud-evidence-v1",
            "workspace": row.get::<_, &str>(0),
            "envelopeId": id,
            "reviewSha256": review,
            "sealedAt": row.get::<_, &str>(8),
            "documents": docs,
            "acceptances": acceptances,
        });
        let mut request = json!({"evidence": metadata});
        let personal_level = if let Some(policy) = row.get::<_, Option<&str>>(10) {
            let minimum = super::http::assurance::minimum_level(policy)
                .ok_or("Invalid certificate assurance policy")?;
            if personal_level < minimum {
                return Err(
                    "The worker archive profile is below the agreement's required level".into()
                );
            }
            request["evidence"]["certificatePolicy"] = json!(policy);
            request["evidence"]["certificateProvider"] = json!(row.get::<_, Option<&str>>(11));
            personal_level
        } else {
            personal_level
        };
        if row.get::<_, bool>(12) {
            request["evidence"]["regulatedRecords"] = json!(true);
        }
        let timestamped = personal.is_none() && level > pressjet_pades::Level::BB;
        if timestamped {
            request["sealLevel"] = json!(level);
        }
        if !drawings.is_empty() {
            request["signatureDrawings"] = json!(drawings);
        }
        if let Some(pdf) = personal {
            let original: Vec<u8> = pdf.get(0);
            let signed_revision_bytes = original.len();
            let archived = if personal_level > pressjet_pades::Level::BB {
                let final_pdf = tokio::time::timeout(
                    Duration::from_secs(210 + 3 * (acceptances.len().saturating_sub(1) as u64)),
                    crate::server::complete_signature(
                        original.into(),
                        personal_level,
                        services.clone(),
                        crate::server::Completion::PersonalArchive {
                            verify_profile: row.get::<_, Option<&str>>(10).is_some(),
                        },
                        None,
                    ),
                )
                .await?
                .map_err(|failure| {
                    format!("Cloud certificate archive failed ({})", failure.code)
                })?;
                request["evidence"]["certificateArchiveProfile"] = json!(personal_level);
                final_pdf
            } else {
                Bytes::from(original)
            };
            request["personalPdf"] = json!({
                "pdf":STANDARD.encode(archived), "signedRevisionBytes":signed_revision_bytes,
            });
        }
        let body = serde_json::to_vec(&json!([request, originals]))?;
        let (evidence, output) = run_seal(pool, row.get(0), body).await?;
        let (evidence, mut output) = if timestamped {
            finish_timestamped_artifacts(pool, row.get(0), evidence, output, count, level, services)
                .await?
        } else {
            (evidence, output)
        };
        let mut documents = Vec::with_capacity(count);
        for _ in 0..count {
            documents.push(take_pdf(&mut output)?);
        }
        let certificate = Some(take_pdf(&mut output)?);
        if !output.is_empty() {
            return Err("unexpected closing document frame".into());
        }
        let pdf = documents.first().ok_or("closing worker returned no PDFs")?.clone();
        return Ok(Artifacts { evidence, pdf, documents, certificate });
    }
    drop(connection);
    let project: String = row.get(0);
    let pdf: Vec<u8> = row.get(5);
    let mut evidence = json!({
        "format": "pressjet-signing-evidence-v1",
        "project": project,
        "envelopeId": id,
        "revisionId": row.get::<_, String>(1),
        "templateId": row.get::<_, String>(2),
        "templateSha256": row.get::<_, String>(3),
        "originalPdfSha256": row.get::<_, String>(4),
        "sealedAt": row.get::<_, String>(8),
        "fields": row.get::<_, Value>(7),
        "acceptances": acceptances,
    });
    if stages.iter().any(Option::is_some) {
        let stages: Option<Vec<_>> = stages.into_iter().collect();
        evidence["format"] = json!("pressjet-signing-evidence-v3");
        evidence["signingStages"] = json!(stages.ok_or("agreement has incomplete routing stages")?);
    }
    let body = json!([
        {"evidence": evidence, "pages": row.get::<_, Value>(6)},
        STANDARD.encode(pdf),
    ]);
    let (evidence, pdf) = run_seal(pool, &project, serde_json::to_vec(&body)?).await?;
    if !pdf.starts_with(b"%PDF-") {
        return Err("closing worker omitted an artifact".into());
    }
    Ok(Artifacts { evidence, pdf, documents: Vec::new(), certificate: None })
}

async fn finish_timestamped_artifacts(
    pool: &Pool,
    workspace: &str,
    evidence: Bytes,
    mut output: Bytes,
    count: usize,
    level: pressjet_pades::Level,
    services: &crate::config::SignatureServices,
) -> Result<(Bytes, Bytes), Box<dyn std::error::Error>> {
    let mut metadata: Value = serde_json::from_slice(&evidence)?;
    let mut pdfs = Vec::with_capacity(count);
    let deadline = tokio::time::Instant::now() + Duration::from_secs(210);
    // Keep authority traffic bounded across large multi-document agreements.
    for _ in 0..count {
        let pdf = take_pdf(&mut output)?;
        let finished = tokio::time::timeout_at(
            deadline,
            crate::server::complete_signature(
                pdf,
                level,
                services.clone(),
                crate::server::Completion::CloudSeal,
                None,
            ),
        )
        .await?
        .map_err(|failure| format!("Cloud seal profile failed ({})", failure.code))?;
        pdfs.push(STANDARD.encode(finished));
    }
    if !output.is_empty() {
        return Err("unexpected data in the prepared Cloud seals".into());
    }
    metadata["sealProfile"] = json!(level);
    let request = json!({"evidence":metadata,"finishCloudArtifacts":true});
    run_seal(pool, workspace, serde_json::to_vec(&json!([request, pdfs]))?).await
}

async fn run_seal(
    pool: &Pool,
    project: &str,
    body: Vec<u8>,
) -> Result<(Bytes, Bytes), Box<dyn std::error::Error>> {
    // Sealing stamps no verification code.
    let result = worker_job(pool, Operation::SealSigning, project, false, body.into())
        .await
        .map_err(|failure| format!("closing job failed ({})", failure.code))?;
    let (evidence, pdf) = unbundle(result).ok_or("invalid closing worker result")?;
    if evidence.is_empty() {
        return Err("closing worker omitted evidence".into());
    }
    Ok((evidence, pdf))
}
