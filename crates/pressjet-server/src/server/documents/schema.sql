-- Saved documents: a render asked for with `"store": true`, its PDF in the artifact store under
-- `artifact_key`. NULL `expires_at` keeps it until it is deleted.
CREATE TABLE IF NOT EXISTS pressjet_documents (
    id text PRIMARY KEY,
    project text NOT NULL,
    artifact_key text NOT NULL,
    bytes bigint NOT NULL,
    sha256 bytea NOT NULL CHECK (length(sha256) = 32),
    pages integer NOT NULL,
    metadata jsonb NOT NULL DEFAULT '{}'::jsonb,
    created_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    expires_at timestamptz,
    -- The `Idempotency-Key` a stored render sent, and the SHA-256 of its path and body.
    idempotency_key text,
    request_hash bytea CHECK (request_hash IS NULL OR length(request_hash) = 32)
);
CREATE INDEX IF NOT EXISTS pressjet_documents_project ON pressjet_documents (project, id);
CREATE INDEX IF NOT EXISTS pressjet_documents_expiry ON pressjet_documents (expires_at)
    WHERE expires_at IS NOT NULL;
CREATE UNIQUE INDEX IF NOT EXISTS pressjet_documents_idempotency
    ON pressjet_documents (project, idempotency_key) WHERE idempotency_key IS NOT NULL;
