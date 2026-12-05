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
    expires_at timestamptz
);
CREATE INDEX IF NOT EXISTS pressjet_documents_project ON pressjet_documents (project, id);
CREATE INDEX IF NOT EXISTS pressjet_documents_expiry ON pressjet_documents (expires_at)
    WHERE expires_at IS NOT NULL;
