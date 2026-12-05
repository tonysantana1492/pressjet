CREATE TABLE IF NOT EXISTS pressjet_jobs (
    id text PRIMARY KEY,
    project text NOT NULL,
    idempotency_key text NOT NULL,
    request_hash bytea NOT NULL,
    operation text NOT NULL CHECK (operation IN ('html', 'template')),
    template_digest text,
    request bytea,
    pdf bytea,
    state text NOT NULL DEFAULT 'queued' CHECK (state IN ('queued', 'running', 'succeeded', 'failed')),
    error text,
    created_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    ready_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    finished_at timestamptz,
    attempts integer NOT NULL DEFAULT 0,
    notify boolean NOT NULL DEFAULT false,
    webhook_state text CHECK (webhook_state IN ('queued', 'sending', 'delivered', 'failed')),
    webhook_attempts integer NOT NULL DEFAULT 0,
    webhook_ready_at timestamptz,
    UNIQUE (project, idempotency_key)
);
CREATE INDEX IF NOT EXISTS pressjet_jobs_ready ON pressjet_jobs (ready_at, id)
    WHERE state IN ('queued', 'running');
CREATE INDEX IF NOT EXISTS pressjet_jobs_project_created ON pressjet_jobs (project, created_at);
CREATE INDEX IF NOT EXISTS pressjet_jobs_webhook ON pressjet_jobs (webhook_ready_at, id)
    WHERE webhook_state IN ('queued', 'sending');
-- The key scope a job's verification codes are signed for, recorded from the key that queued it;
-- NULL stamps them unsigned. Altered only when missing, so a restart takes no table lock.
DO $jobs_verification_scope_migration$
BEGIN
    IF NOT EXISTS (SELECT 1 FROM pg_attribute
        WHERE attrelid = 'pressjet_jobs'::regclass AND attname = 'verification_scope' AND NOT attisdropped)
    THEN
        ALTER TABLE pressjet_jobs ADD COLUMN verification_scope bytea
            CHECK (verification_scope IS NULL OR length(verification_scope) = 8);
    END IF;
END
$jobs_verification_scope_migration$;
-- Single-use render tickets already spent, shared by every replica until they expire.
CREATE TABLE IF NOT EXISTS pressjet_ticket_uses (
    jti text PRIMARY KEY,
    expires_at timestamptz NOT NULL
);
