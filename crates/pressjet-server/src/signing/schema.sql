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
    notify_by_email boolean NOT NULL DEFAULT false,
    signer_ui text,
    signer_origin text,
    FOREIGN KEY (project, revision_id) REFERENCES signing_revisions(project, id),
    UNIQUE (project, revision_id)
);

CREATE TABLE IF NOT EXISTS signing_participants (
    id text PRIMARY KEY,
    envelope_id text NOT NULL REFERENCES signing_envelopes(id),
    position integer NOT NULL CONSTRAINT signing_participants_position_nonnegative CHECK (position >= 0),
    signing_role text NOT NULL,
    email text NOT NULL,
    token_sha text NOT NULL UNIQUE,
    decision jsonb,
    request_sha text,
    UNIQUE (envelope_id, position)
);

DO $signing_participant_migration$
BEGIN
    IF NOT EXISTS (SELECT 1 FROM pg_attribute
        WHERE attrelid = 'signing_participants'::regclass AND attname = 'signing_role' AND NOT attisdropped)
    THEN
        ALTER TABLE signing_participants ADD COLUMN signing_role text;
        UPDATE signing_participants
        SET signing_role = CASE position WHEN 0 THEN 'cliente' WHEN 1 THEN 'empresa' END;
        ALTER TABLE signing_participants ALTER COLUMN signing_role SET NOT NULL;
        ALTER TABLE signing_participants DROP CONSTRAINT IF EXISTS signing_participants_position_check;
        ALTER TABLE signing_participants ADD CONSTRAINT signing_participants_position_nonnegative
            CHECK (position >= 0);
    END IF;
END
$signing_participant_migration$;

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
    evidence_sha text NOT NULL,
    published_at timestamptz NOT NULL DEFAULT clock_timestamp()
);

DO $signing_mail_migration$
BEGIN
    IF NOT EXISTS (SELECT 1 FROM pg_attribute
        WHERE attrelid = 'signing_envelopes'::regclass AND attname = 'notify_by_email' AND NOT attisdropped
    ) THEN
        ALTER TABLE signing_envelopes ADD COLUMN notify_by_email boolean NOT NULL DEFAULT false;
    END IF;
    IF NOT EXISTS (SELECT 1 FROM pg_attribute
        WHERE attrelid = 'signing_artifacts'::regclass AND attname = 'published_at' AND NOT attisdropped
    ) THEN
        ALTER TABLE signing_artifacts ADD COLUMN published_at timestamptz;
        -- Old invites retain their original expiry. New copies get seven days from publication.
        UPDATE signing_artifacts a SET published_at = e.expires_at - interval '7 days'
        FROM signing_envelopes e WHERE e.id = a.envelope_id;
        ALTER TABLE signing_artifacts ALTER COLUMN published_at SET DEFAULT clock_timestamp();
        ALTER TABLE signing_artifacts ALTER COLUMN published_at SET NOT NULL;
    END IF;
END
$signing_mail_migration$;

CREATE TABLE IF NOT EXISTS signing_notifications (
    participant_id text NOT NULL REFERENCES signing_participants(id),
    kind text NOT NULL CHECK (kind IN ('invitation', 'completion')),
    status text NOT NULL DEFAULT 'queued' CHECK (status IN ('queued', 'accepted', 'failed', 'skipped')),
    attempt bigint NOT NULL DEFAULT 0,
    claim_until timestamptz NOT NULL DEFAULT clock_timestamp(),
    PRIMARY KEY (participant_id, kind)
);

CREATE INDEX IF NOT EXISTS signing_pending_notifications
    ON signing_notifications (claim_until, participant_id, kind) WHERE status = 'queued';

DO $signing_ui_migration$
BEGIN
    IF NOT EXISTS (SELECT 1 FROM pg_attribute
        WHERE attrelid = 'signing_envelopes'::regclass AND attname = 'signer_ui' AND NOT attisdropped
    ) THEN
        ALTER TABLE signing_envelopes ADD COLUMN signer_ui text, ADD COLUMN signer_origin text;
    END IF;
END
$signing_ui_migration$;

CREATE TABLE IF NOT EXISTS signing_panel_tokens (
    token_sha text PRIMARY KEY,
    key_digest bytea NOT NULL CHECK (octet_length(key_digest) = 32),
    project text NOT NULL,
    kind text NOT NULL CHECK (kind IN ('ticket', 'session')),
    expires_at timestamptz NOT NULL
);

CREATE INDEX IF NOT EXISTS signing_panel_expiry ON signing_panel_tokens (expires_at);
