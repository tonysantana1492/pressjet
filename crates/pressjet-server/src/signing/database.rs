use std::time::Duration;

use axum::body::Bytes;
use base64::{Engine, engine::general_purpose::STANDARD};
use deadpool_postgres::Pool as Database;
use pressjet_engine::Operation;
use serde_json::{Value, json};

use crate::pool::Pool;

use super::{digest, unbundle, worker_job};

pub async fn initialize(db: &Database) -> Result<(), Box<dyn std::error::Error>> {
    let mut connection = db.get().await?;
    let transaction = connection.transaction().await?;
    transaction.query_one("SELECT pg_advisory_xact_lock(7531858892743146001)", &[]).await?;
    transaction.batch_execute(include_str!("schema.sql")).await?;
    transaction.commit().await?;
    Ok(())
}

pub async fn enqueue_invitation(
    tx: &deadpool_postgres::Transaction<'_>,
    envelope: &str,
    position: i32,
) -> Result<(), tokio_postgres::Error> {
    tx.execute(
        "INSERT INTO signing_notifications (participant_id, kind)
         SELECT p.id, 'invitation'
         FROM signing_participants p JOIN signing_envelopes e ON e.id = p.envelope_id
         WHERE e.id = $1 AND p.position = $2 AND e.notify_by_email
         ON CONFLICT DO NOTHING",
        &[&envelope, &position],
    )
    .await?;
    Ok(())
}

pub async fn close_pending(db: &Database, pool: &Pool) {
    let mut tick = tokio::time::interval(Duration::from_millis(250));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        tick.tick().await;
        if let Err(error) = close_one(db, pool).await {
            // Jobs and their history remain in PostgreSQL across process restarts.
            eprintln!("PressJet signing worker: {error}");
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
    }
}

async fn close_one(db: &Database, pool: &Pool) -> Result<(), Box<dyn std::error::Error>> {
    let connection = db.get().await?;
    let Some(job) = connection.query_opt(
        "WITH next AS (
            SELECT envelope_id FROM signing_close_jobs
            WHERE NOT published AND claim_until <= clock_timestamp()
            ORDER BY claim_until, envelope_id FOR UPDATE SKIP LOCKED LIMIT 1
         )
         UPDATE signing_close_jobs AS job
         SET generation = job.generation + 1, claim_until = clock_timestamp() + interval '90 seconds'
         FROM next WHERE job.envelope_id = next.envelope_id
         RETURNING job.envelope_id, job.generation",
        &[],
    ).await? else {
        return Ok(());
    };
    let id: String = job.get(0);
    let generation: i64 = job.get(1);
    drop(connection);

    let result = create_artifacts(db, pool, &id).await;
    let Some((evidence, pdf)) = result.ok() else {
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
        "INSERT INTO signing_artifacts (envelope_id, pdf, evidence, pdf_sha, evidence_sha)
         VALUES ($1, $2, $3, $4, $5)",
        &[&id, &pdf.as_ref(), &evidence.as_ref(), &digest(&pdf), &digest(&evidence)],
    )
    .await?;
    if tx.execute(
        "UPDATE signing_envelopes SET status = 'available' WHERE id = $1 AND status = 'finalizing'",
        &[&id],
    ).await? != 1 {
        return Err("the agreement was not ready for publication".into());
    }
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

async fn create_artifacts(
    db: &Database,
    pool: &Pool,
    id: &str,
) -> Result<(Bytes, Bytes), Box<dyn std::error::Error>> {
    let connection = db.get().await?;
    let row = connection.query_one(
        "SELECT e.project, r.id, r.template_id, r.template_sha, r.pdf_sha, r.pdf, r.pages, r.fields,
                to_char(clock_timestamp() AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"')
         FROM signing_envelopes e JOIN signing_revisions r
           ON r.project = e.project AND r.id = e.revision_id
         WHERE e.id = $1 AND e.status = 'finalizing'",
        &[&id],
    ).await?;
    let acceptances: Vec<Value> = connection
        .query(
            "SELECT decision FROM signing_participants WHERE envelope_id = $1 ORDER BY position",
            &[&id],
        )
        .await?
        .into_iter()
        .map(|row| row.get(0))
        .collect();
    drop(connection);
    let project: String = row.get(0);
    let pdf: Vec<u8> = row.get(5);
    let evidence = json!({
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
    let body = json!([
        {"evidence": evidence, "pages": row.get::<_, Value>(6)},
        STANDARD.encode(pdf),
    ]);
    let body = serde_json::to_vec(&body)?;
    // Sealing stamps no verification code.
    let result = worker_job(pool, Operation::SealSigning, &project, false, body.into())
        .await
        .map_err(|failure| format!("closing job failed ({})", failure.code))?;
    let (evidence, pdf) = unbundle(result).ok_or("invalid closing worker result")?;
    if evidence.is_empty() || !pdf.starts_with(b"%PDF-") {
        return Err("closing worker omitted an artifact".into());
    }
    Ok((evidence, pdf))
}
