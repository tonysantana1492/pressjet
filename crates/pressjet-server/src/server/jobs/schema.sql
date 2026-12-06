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
-- Where a succeeded job's PDF is kept (`pdf` holds it only for rows written before the artifact
-- store), and when the store may drop it; NULL keeps it as long as the row. Added only when
-- missing, so a restart takes no table lock.
DO $jobs_artifact_migration$
BEGIN
    IF NOT EXISTS (SELECT 1 FROM pg_attribute
        WHERE attrelid = 'pressjet_jobs'::regclass AND attname = 'artifact_key' AND NOT attisdropped)
    THEN
        ALTER TABLE pressjet_jobs ADD COLUMN artifact_key text;
    END IF;
    IF NOT EXISTS (SELECT 1 FROM pg_attribute
        WHERE attrelid = 'pressjet_jobs'::regclass AND attname = 'artifact_bytes' AND NOT attisdropped)
    THEN
        ALTER TABLE pressjet_jobs ADD COLUMN artifact_bytes bigint;
    END IF;
    IF NOT EXISTS (SELECT 1 FROM pg_attribute
        WHERE attrelid = 'pressjet_jobs'::regclass AND attname = 'artifact_sha256' AND NOT attisdropped)
    THEN
        ALTER TABLE pressjet_jobs ADD COLUMN artifact_sha256 bytea
            CHECK (artifact_sha256 IS NULL OR length(artifact_sha256) = 32);
    END IF;
    IF NOT EXISTS (SELECT 1 FROM pg_attribute
        WHERE attrelid = 'pressjet_jobs'::regclass AND attname = 'expires_at' AND NOT attisdropped)
    THEN
        ALTER TABLE pressjet_jobs ADD COLUMN expires_at timestamptz;
    END IF;
END
$jobs_artifact_migration$;
CREATE INDEX IF NOT EXISTS pressjet_jobs_artifact_expiry ON pressjet_jobs (expires_at)
    WHERE artifact_key IS NOT NULL AND expires_at IS NOT NULL;
-- Job PDFs when PRESSJET_ARTIFACT_STORE is `postgres`, the default.
CREATE TABLE IF NOT EXISTS pressjet_artifacts (
    key text PRIMARY KEY,
    pdf bytea NOT NULL,
    created_at timestamptz NOT NULL DEFAULT clock_timestamp()
);
-- Single-use render tickets already spent, shared by every replica until they expire.
CREATE TABLE IF NOT EXISTS pressjet_ticket_uses (
    jti text PRIMARY KEY,
    expires_at timestamptz NOT NULL
);
