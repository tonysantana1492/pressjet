CREATE TABLE IF NOT EXISTS signing_revisions (
    id text PRIMARY KEY,
    project text NOT NULL,
    template_id text NOT NULL,
    template_sha text NOT NULL,
    pdf_sha text NOT NULL,
    pdf bytea NOT NULL,
    pages jsonb NOT NULL,
    fields jsonb NOT NULL,
    created_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    UNIQUE (project, id)
);

CREATE TABLE IF NOT EXISTS signing_requests (
    project text NOT NULL,
    operation text NOT NULL,
    intent text NOT NULL,
    body_sha text NOT NULL,
    revision_id text NOT NULL REFERENCES signing_revisions(id),
    receipt jsonb NOT NULL,
    PRIMARY KEY (project, operation, intent)
);

CREATE TABLE IF NOT EXISTS signing_envelopes (
    id text PRIMARY KEY,
    project text NOT NULL,
    revision_id text NOT NULL,
    status text NOT NULL DEFAULT 'open'
        CHECK (status IN ('open', 'declined', 'revoked', 'expired', 'finalizing', 'available')),
    expires_at timestamptz NOT NULL DEFAULT (clock_timestamp() + interval '7 days'),
    created_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    FOREIGN KEY (project, revision_id) REFERENCES signing_revisions(project, id),
    UNIQUE (project, revision_id)
);

CREATE TABLE IF NOT EXISTS signing_participants (
    id text PRIMARY KEY,
    envelope_id text NOT NULL REFERENCES signing_envelopes(id),
    position integer NOT NULL CHECK (position IN (0, 1)),
    email text NOT NULL,
    token_sha text NOT NULL UNIQUE,
    decision jsonb,
    request_sha text,
    UNIQUE (envelope_id, position)
);

CREATE TABLE IF NOT EXISTS signing_close_jobs (
    envelope_id text PRIMARY KEY REFERENCES signing_envelopes(id),
    generation bigint NOT NULL DEFAULT 0,
    claim_until timestamptz NOT NULL DEFAULT clock_timestamp(),
    published boolean NOT NULL DEFAULT false,
    last_error text
);

CREATE INDEX IF NOT EXISTS signing_pending_closes
    ON signing_close_jobs (claim_until, envelope_id) WHERE NOT published;

CREATE TABLE IF NOT EXISTS signing_artifacts (
    envelope_id text PRIMARY KEY REFERENCES signing_envelopes(id),
    pdf bytea NOT NULL,
    evidence bytea NOT NULL,
    pdf_sha text NOT NULL,
    evidence_sha text NOT NULL
);
