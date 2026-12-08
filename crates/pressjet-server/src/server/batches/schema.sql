-- Batches: one template rendered for many records. Each record is a row of `pressjet_jobs` with the
-- batch's id and its position in the request; a merged batch also has one job that joins the PDFs
-- once the last record has finished. The template is kept here once, not in every job.
CREATE TABLE IF NOT EXISTS pressjet_batches (
    id text PRIMARY KEY,
    project text NOT NULL,
    idempotency_key text NOT NULL,
    request_hash bytea NOT NULL CHECK (length(request_hash) = 32),
    template_id text NOT NULL,
    template_digest text NOT NULL,
    template bytea NOT NULL,
    output text NOT NULL CHECK (output IN ('files', 'merged')),
    total integer NOT NULL CHECK (total BETWEEN 1 AND 10000),
    state text NOT NULL DEFAULT 'running' CHECK (state IN ('running', 'succeeded', 'partial', 'failed')),
    merged_document text,
    created_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    finished_at timestamptz,
    notify boolean NOT NULL DEFAULT false,
    webhook_state text CHECK (webhook_state IN ('queued', 'sending', 'delivered', 'failed')),
    webhook_attempts integer NOT NULL DEFAULT 0,
    webhook_ready_at timestamptz,
    UNIQUE (project, idempotency_key)
);
-- Indexes are created only when missing, with a check that takes no lock: CREATE INDEX IF NOT
-- EXISTS locks its table first, and a start of this server would then wait for, and could deadlock
-- with, the batches another replica is queueing.
DO $batches_indexes$
BEGIN
    IF to_regclass('pressjet_batches_created') IS NULL THEN
        CREATE INDEX pressjet_batches_created ON pressjet_batches (created_at);
    END IF;
    IF to_regclass('pressjet_batches_webhook') IS NULL THEN
        CREATE INDEX pressjet_batches_webhook ON pressjet_batches (webhook_ready_at, id)
            WHERE webhook_state IN ('queued', 'sending');
    END IF;
END
$batches_indexes$;
-- What a job of a batch records: the batch, its position in the request, the document that keeps
-- its PDF (chosen when the batch is queued, so a retry writes the same one) and why it failed.
-- Altered only when missing, so a restart takes no table lock.
DO $batch_jobs_migration$
BEGIN
    IF NOT EXISTS (SELECT 1 FROM pg_attribute
        WHERE attrelid = 'pressjet_jobs'::regclass AND attname = 'batch_id' AND NOT attisdropped)
    THEN
        ALTER TABLE pressjet_jobs ADD COLUMN batch_id text;
    END IF;
    IF NOT EXISTS (SELECT 1 FROM pg_attribute
        WHERE attrelid = 'pressjet_jobs'::regclass AND attname = 'batch_index' AND NOT attisdropped)
    THEN
        ALTER TABLE pressjet_jobs ADD COLUMN batch_index integer;
    END IF;
    IF NOT EXISTS (SELECT 1 FROM pg_attribute
        WHERE attrelid = 'pressjet_jobs'::regclass AND attname = 'document_id' AND NOT attisdropped)
    THEN
        ALTER TABLE pressjet_jobs ADD COLUMN document_id text;
    END IF;
    IF NOT EXISTS (SELECT 1 FROM pg_attribute
        WHERE attrelid = 'pressjet_jobs'::regclass AND attname = 'error_detail' AND NOT attisdropped)
    THEN
        ALTER TABLE pressjet_jobs ADD COLUMN error_detail text;
    END IF;
    -- Support merged batches and native documents. Replace the constraint only if it does not
    -- allow that yet. It is left NOT VALID: it still checks every new row, and validating it would scan
    -- the whole table under a lock that blocks the other replicas. The rows already there are the
    -- operations the old constraint allowed, which this one allows too.
    IF EXISTS (SELECT 1 FROM pg_constraint
        WHERE conrelid = 'pressjet_jobs'::regclass AND conname = 'pressjet_jobs_operation_check'
          AND pg_get_constraintdef(oid) NOT LIKE '%generate%')
    THEN
        ALTER TABLE pressjet_jobs DROP CONSTRAINT pressjet_jobs_operation_check;
        ALTER TABLE pressjet_jobs ADD CONSTRAINT pressjet_jobs_operation_check
            CHECK (operation IN ('html', 'template', 'merge', 'generate')) NOT VALID;
    END IF;
END
$batch_jobs_migration$;
DO $batch_jobs_index$
BEGIN
    IF to_regclass('pressjet_jobs_batch') IS NULL THEN
        CREATE INDEX pressjet_jobs_batch ON pressjet_jobs (batch_id, batch_index)
            WHERE batch_id IS NOT NULL;
    END IF;
END
$batch_jobs_index$;
-- The counts a submission is checked against, each from its own index so that neither scans a
-- project's finished jobs: the jobs still active (plain jobs and batch records apart), and a
-- batch project's records of the day. Created only when missing, without a lock.
DO $batch_quota_indexes$
BEGIN
    IF to_regclass('pressjet_jobs_active_plain') IS NULL THEN
        CREATE INDEX pressjet_jobs_active_plain ON pressjet_jobs (project)
            WHERE state IN ('queued', 'running') AND batch_id IS NULL;
    END IF;
    IF to_regclass('pressjet_jobs_active_batch') IS NULL THEN
        CREATE INDEX pressjet_jobs_active_batch ON pressjet_jobs (project)
            WHERE state IN ('queued', 'running') AND batch_index IS NOT NULL;
    END IF;
    IF to_regclass('pressjet_jobs_daily_batch') IS NULL THEN
        CREATE INDEX pressjet_jobs_daily_batch ON pressjet_jobs (project, created_at)
            WHERE batch_index IS NOT NULL;
    END IF;
END
$batch_quota_indexes$;
-- What the claim reads: a project's ready jobs in order, the jobs it has running, and the ready
-- jobs of each operation in order (the claim's fallback and the queue's size). Each is created
-- only when missing. CREATE INDEX without CONCURRENTLY blocks writes to the table while it
-- builds, which is quick on a small table; on a large one create them with CONCURRENTLY first
-- (docs/durable-jobs.md), and this skips them.
DO $claim_indexes$
BEGIN
    IF to_regclass('pressjet_jobs_claim') IS NULL THEN
        CREATE INDEX pressjet_jobs_claim ON pressjet_jobs (project, ready_at, id)
            WHERE state IN ('queued', 'running');
    END IF;
    IF to_regclass('pressjet_jobs_running') IS NULL THEN
        CREATE INDEX pressjet_jobs_running ON pressjet_jobs (project) WHERE state = 'running';
    END IF;
    IF to_regclass('pressjet_jobs_batch_pending') IS NULL THEN
        CREATE INDEX pressjet_jobs_batch_pending ON pressjet_jobs (batch_id)
            WHERE batch_id IS NOT NULL AND state IN ('queued', 'running');
    END IF;
    IF to_regclass('pressjet_jobs_ready_operation') IS NULL THEN
        CREATE INDEX pressjet_jobs_ready_operation ON pressjet_jobs (operation, ready_at)
            WHERE state IN ('queued', 'running');
    END IF;
END
$claim_indexes$;
