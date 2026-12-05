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

-- A missing stage preserves the original one-participant-per-position route.
ALTER TABLE signing_participants ADD COLUMN IF NOT EXISTS routing_stage integer
    CHECK (routing_stage BETWEEN 1 AND 32);

ALTER TABLE signing_participants ADD COLUMN IF NOT EXISTS participant_kind text NOT NULL DEFAULT 'signer';
DO $signing_participant_kind_migration$
BEGIN
    IF NOT EXISTS (SELECT 1 FROM pg_constraint WHERE conrelid = 'signing_participants'::regclass
                   AND conname = 'signing_participants_supported_kind') THEN
        ALTER TABLE signing_participants DROP CONSTRAINT IF EXISTS signing_participants_participant_kind_check;
        ALTER TABLE signing_participants ADD CONSTRAINT signing_participants_supported_kind
            CHECK (participant_kind IN ('signer', 'approver', 'witness', 'reader', 'cc'));
    END IF;
END
$signing_participant_kind_migration$;

CREATE OR REPLACE VIEW signing_participant_turns AS
WITH stages AS NOT MATERIALIZED (
    SELECT id, envelope_id, position, decision, participant_kind,
           CASE WHEN participant_kind = 'cc' THEN 0 ELSE COALESCE(routing_stage, position + 1) END AS stage
    FROM signing_participants
)
SELECT p.id, p.stage,
       NOT EXISTS (
           SELECT 1 FROM stages earlier
           WHERE earlier.envelope_id = p.envelope_id AND earlier.stage < p.stage
             AND earlier.participant_kind IN ('signer', 'approver', 'witness')
             AND earlier.decision->>'action' IS DISTINCT FROM 'accept'
       ) AS unblocked,
       (
           SELECT earlier.decision FROM stages earlier
           WHERE earlier.envelope_id = p.envelope_id AND earlier.stage = p.stage - 1
             AND earlier.decision->>'action' = 'accept'
           ORDER BY earlier.position DESC LIMIT 1
       ) AS prior_decision
FROM stages p;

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

-- Existing deliveries belong to the local sink. Keep their transport choice on the envelope.
ALTER TABLE signing_envelopes ADD COLUMN IF NOT EXISTS smtp_delivery boolean NOT NULL DEFAULT false
    CHECK (NOT smtp_delivery OR notify_by_email);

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

ALTER TABLE signing_envelopes ADD COLUMN IF NOT EXISTS review_sha text;
ALTER TABLE signing_envelopes ADD COLUMN IF NOT EXISTS reminder_after_minutes integer
    CHECK (reminder_after_minutes IS NULL OR (reminder_after_minutes BETWEEN 1 AND 10080 AND notify_by_email));
ALTER TABLE signing_envelopes ADD COLUMN IF NOT EXISTS reminder_every_minutes integer
    CHECK (reminder_every_minutes IS NULL OR (reminder_every_minutes BETWEEN 60 AND 10080
           AND reminder_after_minutes IS NOT NULL));
ALTER TABLE signing_envelopes ADD COLUMN IF NOT EXISTS deadline_version bigint NOT NULL DEFAULT 1;
ALTER TABLE signing_notifications ADD COLUMN IF NOT EXISTS reminders_sent integer NOT NULL DEFAULT 0;
CREATE INDEX IF NOT EXISTS signing_cloud_envelopes_created
    ON signing_envelopes (project, created_at DESC, id DESC) WHERE review_sha IS NOT NULL;
ALTER TABLE signing_envelopes ADD COLUMN IF NOT EXISTS cloud_intent text;
ALTER TABLE signing_envelopes ADD COLUMN IF NOT EXISTS cloud_body_sha text;
ALTER TABLE signing_envelopes ADD COLUMN IF NOT EXISTS public_verification boolean NOT NULL DEFAULT false;
ALTER TABLE signing_envelopes ADD COLUMN IF NOT EXISTS artifact_retention_days integer
    CHECK (artifact_retention_days BETWEEN 7 AND 3650);
ALTER TABLE signing_envelopes ADD COLUMN IF NOT EXISTS artifact_expires_at timestamptz;
ALTER TABLE signing_envelopes ADD COLUMN IF NOT EXISTS artifacts_purged_at timestamptz;
CREATE INDEX IF NOT EXISTS signing_cloud_artifact_expiry
    ON signing_envelopes (artifact_expires_at, id)
    WHERE artifact_expires_at IS NOT NULL AND artifacts_purged_at IS NULL;
-- The pilot still deduplicates by revision. Cloud deduplicates by the sender's intent.
CREATE UNIQUE INDEX IF NOT EXISTS signing_pilot_revision
    ON signing_envelopes (project, revision_id) WHERE review_sha IS NULL;
CREATE UNIQUE INDEX IF NOT EXISTS signing_cloud_intent
    ON signing_envelopes (project, cloud_intent) WHERE review_sha IS NOT NULL;
ALTER TABLE signing_envelopes DROP CONSTRAINT IF EXISTS signing_envelopes_project_revision_id_key;
CREATE UNIQUE INDEX IF NOT EXISTS signing_envelope_project ON signing_envelopes (project, id);

ALTER TABLE signing_participants ADD COLUMN IF NOT EXISTS invitation_nonce text;
ALTER TABLE signing_participants ADD COLUMN IF NOT EXISTS signature_drawing jsonb;
ALTER TABLE signing_participants ADD COLUMN IF NOT EXISTS expected_name text;
ALTER TABLE signing_participants ADD COLUMN IF NOT EXISTS recipient_auth text NOT NULL
    DEFAULT 'link' CHECK (recipient_auth IN ('link','email_otp'));
ALTER TABLE signing_participants ADD COLUMN IF NOT EXISTS delegation_allowed boolean NOT NULL DEFAULT false
    CHECK (NOT delegation_allowed OR (
        recipient_auth = 'email_otp' AND participant_kind IN ('signer', 'approver', 'witness')
    ));
ALTER TABLE signing_notifications ADD COLUMN IF NOT EXISTS generation integer NOT NULL DEFAULT 0;
DO $signing_otp_notifications$
BEGIN
    IF NOT EXISTS (SELECT 1 FROM pg_constraint WHERE conrelid = 'signing_notifications'::regclass
                   AND conname = 'signing_notification_kind' AND pg_get_constraintdef(oid) LIKE '%reminder%') THEN
        ALTER TABLE signing_notifications DROP CONSTRAINT IF EXISTS signing_notifications_kind_check;
        ALTER TABLE signing_notifications DROP CONSTRAINT IF EXISTS signing_notification_kind;
        ALTER TABLE signing_notifications ADD CONSTRAINT signing_notification_kind
            CHECK (kind IN ('invitation','completion','otp','reminder'));
    END IF;
END
$signing_otp_notifications$;

CREATE TABLE IF NOT EXISTS signing_otp_challenges (
    participant_id text PRIMARY KEY REFERENCES signing_participants (id),
    nonce text NOT NULL,
    requested_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    expires_at timestamptz NOT NULL DEFAULT clock_timestamp() + interval '10 minutes',
    attempts integer NOT NULL DEFAULT 0,
    verified_at timestamptz
);

CREATE TABLE IF NOT EXISTS signing_envelope_documents (
    envelope_id text NOT NULL,
    project text NOT NULL,
    position integer NOT NULL CHECK (position >= 1),
    revision_id text NOT NULL,
    PRIMARY KEY (envelope_id, position),
    UNIQUE (envelope_id, revision_id),
    FOREIGN KEY (project, envelope_id) REFERENCES signing_envelopes (project, id),
    FOREIGN KEY (project, revision_id) REFERENCES signing_revisions (project, id)
);

CREATE TABLE IF NOT EXISTS signing_document_artifacts (
    envelope_id text NOT NULL,
    position integer NOT NULL,
    pdf bytea NOT NULL,
    pdf_sha text NOT NULL,
    PRIMARY KEY (envelope_id, position),
    FOREIGN KEY (envelope_id, position) REFERENCES signing_envelope_documents (envelope_id, position)
);

CREATE INDEX IF NOT EXISTS signing_document_artifacts_sha ON signing_document_artifacts (pdf_sha);

ALTER TABLE signing_artifacts ADD COLUMN IF NOT EXISTS certificate bytea;
ALTER TABLE signing_artifacts ADD COLUMN IF NOT EXISTS certificate_sha text;

CREATE TABLE IF NOT EXISTS signing_cloud_operations (
    id text PRIMARY KEY,
    project text NOT NULL,
    intent text NOT NULL,
    body_sha text NOT NULL,
    request jsonb NOT NULL,
    render_job bytea NOT NULL,
    verification_codes boolean NOT NULL,
    status text NOT NULL DEFAULT 'queued'
        CHECK (status IN ('queued', 'running', 'available', 'failed')),
    claim_until timestamptz NOT NULL DEFAULT clock_timestamp(),
    attempts integer NOT NULL DEFAULT 0,
    result jsonb,
    UNIQUE (project, intent)
);

CREATE INDEX IF NOT EXISTS signing_cloud_operations_pending
    ON signing_cloud_operations (claim_until, id) WHERE status IN ('queued','running');

CREATE TABLE IF NOT EXISTS signing_cloud_templates (
    project text NOT NULL,
    template_key text NOT NULL,
    version integer NOT NULL CHECK (version >= 1),
    definition jsonb NOT NULL,
    source text NOT NULL,
    PRIMARY KEY (project, template_key, version)
);

CREATE TABLE IF NOT EXISTS signing_cloud_public_forms (
    id text PRIMARY KEY,
    project text NOT NULL,
    definition jsonb NOT NULL,
    verification_codes boolean NOT NULL,
    created_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    expires_at timestamptz NOT NULL,
    revoked_at timestamptz,
    submissions integer NOT NULL DEFAULT 0,
    max_submissions integer NOT NULL
);

CREATE INDEX IF NOT EXISTS signing_cloud_public_forms_scope
    ON signing_cloud_public_forms (project, created_at DESC, id);

CREATE TABLE IF NOT EXISTS signing_cloud_form_submissions (
    id text PRIMARY KEY,
    form_id text NOT NULL REFERENCES signing_cloud_public_forms (id),
    intent text NOT NULL,
    body_sha text NOT NULL,
    operation_id text NOT NULL REFERENCES signing_cloud_operations (id),
    UNIQUE (form_id,intent)
);

CREATE TABLE IF NOT EXISTS signing_cloud_batches (
    id text PRIMARY KEY,
    project text NOT NULL,
    intent text NOT NULL,
    body_sha text NOT NULL,
    UNIQUE (project, intent)
);

CREATE TABLE IF NOT EXISTS signing_cloud_batch_rows (
    batch_id text NOT NULL REFERENCES signing_cloud_batches (id),
    position integer NOT NULL CHECK (position BETWEEN 1 AND 200),
    operation_id text REFERENCES signing_cloud_operations (id),
    problem jsonb,
    PRIMARY KEY (batch_id, position),
    CHECK ((operation_id IS NULL) <> (problem IS NULL))
);

CREATE TABLE IF NOT EXISTS signing_cloud_workflows (
    project text NOT NULL,
    workflow_key text NOT NULL,
    version integer NOT NULL CHECK (version > 0),
    definition jsonb NOT NULL,
    PRIMARY KEY (project, workflow_key, version)
);

CREATE TABLE IF NOT EXISTS signing_cloud_workflow_runs (
    id text PRIMARY KEY,
    project text NOT NULL,
    workflow_key text NOT NULL,
    version integer NOT NULL,
    intent text NOT NULL,
    body_sha text NOT NULL,
    input jsonb NOT NULL,
    trace jsonb NOT NULL,
    operation_id text REFERENCES signing_cloud_operations (id),
    UNIQUE (project, workflow_key, version, intent),
    FOREIGN KEY (project, workflow_key, version)
        REFERENCES signing_cloud_workflows (project, workflow_key, version)
);

CREATE TABLE IF NOT EXISTS signing_cloud_events (
    cursor bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    envelope_id text NOT NULL REFERENCES signing_envelopes (id),
    kind text NOT NULL,
    occurred_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    data jsonb NOT NULL
);

CREATE INDEX IF NOT EXISTS signing_cloud_events_by_envelope
    ON signing_cloud_events (envelope_id, cursor);

CREATE TABLE IF NOT EXISTS signing_cloud_drafts (
    id text PRIMARY KEY,
    project text NOT NULL,
    version bigint NOT NULL DEFAULT 1 CHECK (version >= 1),
    contents jsonb NOT NULL,
    updated_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    sent_envelope_id text,
    FOREIGN KEY (project, sent_envelope_id) REFERENCES signing_envelopes (project, id)
);

CREATE TABLE IF NOT EXISTS signing_cloud_organizations (
    id text PRIMARY KEY,
    display_name text NOT NULL,
    version bigint NOT NULL DEFAULT 1,
    stripe_customer_id text UNIQUE
);

CREATE TABLE IF NOT EXISTS signing_cloud_workspaces (
    id text PRIMARY KEY,
    organization_id text NOT NULL REFERENCES signing_cloud_organizations (id)
);

CREATE TABLE IF NOT EXISTS signing_cloud_workspace_settings (
    project text PRIMARY KEY REFERENCES signing_cloud_workspaces (id),
    version bigint NOT NULL DEFAULT 0,
    brand_name text NOT NULL DEFAULT '',
    accent text NOT NULL DEFAULT 'orange' CHECK (accent IN ('orange','blue','green','violet')),
    embed_origins text[] NOT NULL DEFAULT ARRAY[]::text[],
    public_verification boolean NOT NULL DEFAULT false
);

ALTER TABLE signing_cloud_workspace_settings ADD COLUMN IF NOT EXISTS logo_png bytea;
ALTER TABLE signing_cloud_workspace_settings ADD COLUMN IF NOT EXISTS logo_sha text;
ALTER TABLE signing_cloud_workspace_settings ADD COLUMN IF NOT EXISTS artifact_retention_days integer
    CHECK (artifact_retention_days BETWEEN 7 AND 3650);

CREATE TABLE IF NOT EXISTS signing_cloud_members (
    workspace_id text NOT NULL REFERENCES signing_cloud_workspaces (id),
    id text NOT NULL,
    external_id text NOT NULL,
    display_name text NOT NULL,
    role text NOT NULL CHECK (role IN ('admin','sender','viewer')),
    active boolean NOT NULL DEFAULT true,
    version bigint NOT NULL DEFAULT 1,
    access_version bigint NOT NULL DEFAULT 1,
    PRIMARY KEY (workspace_id, id),
    UNIQUE (workspace_id, external_id)
);

ALTER TABLE signing_cloud_members ADD COLUMN IF NOT EXISTS oidc_identity text;
CREATE UNIQUE INDEX IF NOT EXISTS signing_cloud_member_oidc_scope
    ON signing_cloud_members (workspace_id, oidc_identity) WHERE oidc_identity IS NOT NULL;

CREATE INDEX IF NOT EXISTS signing_cloud_active_identity ON signing_cloud_members (oidc_identity)
    WHERE active AND oidc_identity IS NOT NULL;

CREATE TABLE IF NOT EXISTS signing_cloud_registrations (
    identity text PRIMARY KEY,
    workspace_id text NOT NULL UNIQUE,
    owner_id text NOT NULL,
    FOREIGN KEY (workspace_id, owner_id) REFERENCES signing_cloud_members (workspace_id, id)
);

CREATE TABLE IF NOT EXISTS signing_cloud_team_invites (
    id text PRIMARY KEY,
    workspace_id text NOT NULL REFERENCES signing_cloud_registrations (workspace_id),
    email text NOT NULL,
    identity text NOT NULL,
    display_name text NOT NULL,
    role text NOT NULL CHECK (role IN ('admin','sender','viewer')),
    invited_by text NOT NULL,
    inviter_version bigint NOT NULL,
    panel_origin text NOT NULL,
    smtp boolean NOT NULL,
    expires_at timestamptz NOT NULL,
    claim_until timestamptz NOT NULL DEFAULT clock_timestamp(),
    attempt bigint NOT NULL DEFAULT 0,
    delivery_finished boolean NOT NULL DEFAULT false,
    delivered_at timestamptz,
    accepted_at timestamptz,
    revoked_at timestamptz,
    UNIQUE (workspace_id, identity),
    FOREIGN KEY (workspace_id, invited_by) REFERENCES signing_cloud_members (workspace_id, id)
);

CREATE INDEX IF NOT EXISTS signing_cloud_team_invite_pending
    ON signing_cloud_team_invites (smtp, claim_until)
    WHERE NOT delivery_finished AND accepted_at IS NULL AND revoked_at IS NULL;

CREATE TABLE IF NOT EXISTS signing_cloud_member_events (
    cursor bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    workspace_id text NOT NULL,
    member_id text NOT NULL,
    actor text NOT NULL,
    kind text NOT NULL,
    role text NOT NULL,
    active boolean NOT NULL,
    occurred_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    FOREIGN KEY (workspace_id, member_id) REFERENCES signing_cloud_members (workspace_id, id)
);

CREATE INDEX IF NOT EXISTS signing_cloud_member_events_scope ON signing_cloud_member_events (workspace_id, cursor);
ALTER TABLE signing_cloud_member_events ADD COLUMN IF NOT EXISTS oidc_changed boolean NOT NULL DEFAULT false;

ALTER TABLE signing_revisions ADD COLUMN IF NOT EXISTS owner_member_id text;
ALTER TABLE signing_cloud_drafts ADD COLUMN IF NOT EXISTS owner_member_id text;
ALTER TABLE signing_envelopes ADD COLUMN IF NOT EXISTS sent_by_member_id text;

CREATE TABLE IF NOT EXISTS signing_cloud_webhook_targets (
    project text NOT NULL REFERENCES signing_cloud_workspaces (id),
    target_id text NOT NULL,
    url_sha text NOT NULL,
    enabled boolean NOT NULL DEFAULT true,
    PRIMARY KEY (project, target_id)
);

CREATE TABLE IF NOT EXISTS signing_cloud_webhook_deliveries (
    event_cursor bigint NOT NULL REFERENCES signing_cloud_events (cursor),
    project text NOT NULL,
    target_id text NOT NULL,
    url_sha text NOT NULL,
    status text NOT NULL DEFAULT 'pending' CHECK (status IN ('pending','delivered','failed')),
    attempts integer NOT NULL DEFAULT 0 CHECK (attempts >= 0),
    generation bigint NOT NULL DEFAULT 0,
    next_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    delivered_at timestamptz,
    PRIMARY KEY (event_cursor, target_id),
    FOREIGN KEY (project, target_id) REFERENCES signing_cloud_webhook_targets (project, target_id)
);

CREATE INDEX IF NOT EXISTS signing_cloud_webhooks_pending
    ON signing_cloud_webhook_deliveries (next_at, event_cursor) WHERE status = 'pending';

CREATE TABLE IF NOT EXISTS signing_cloud_usage (
    envelope_id text PRIMARY KEY REFERENCES signing_envelopes (id),
    workspace_id text NOT NULL REFERENCES signing_cloud_workspaces (id),
    organization_id text NOT NULL REFERENCES signing_cloud_organizations (id),
    document_count integer NOT NULL CHECK (document_count BETWEEN 1 AND 16),
    occurred_at timestamptz NOT NULL DEFAULT clock_timestamp()
);
CREATE INDEX IF NOT EXISTS signing_cloud_usage_scope ON signing_cloud_usage (organization_id, occurred_at);

CREATE TABLE IF NOT EXISTS signing_cloud_usage_rates (
    organization_id text NOT NULL REFERENCES signing_cloud_organizations (id),
    month text NOT NULL,
    currency text NOT NULL,
    unit_amount bigint NOT NULL CHECK (unit_amount > 0),
    PRIMARY KEY (organization_id, month)
);

CREATE TABLE IF NOT EXISTS signing_cloud_rated_usage (
    envelope_id text PRIMARY KEY REFERENCES signing_cloud_usage (envelope_id),
    organization_id text NOT NULL,
    month text NOT NULL,
    FOREIGN KEY (organization_id, month) REFERENCES signing_cloud_usage_rates (organization_id, month)
);
CREATE INDEX IF NOT EXISTS signing_cloud_rated_usage_period
    ON signing_cloud_rated_usage (organization_id, month);

CREATE TABLE IF NOT EXISTS signing_cloud_usage_invoices (
    organization_id text NOT NULL,
    month text NOT NULL,
    scope text NOT NULL CHECK (scope IN ('fixture','test','live')),
    operation_id text NOT NULL,
    customer_id text NOT NULL,
    documents bigint NOT NULL CHECK (documents > 0),
    amount bigint NOT NULL CHECK (amount > 0),
    currency text NOT NULL,
    draft_attempt_at timestamptz,
    item_attempt_at timestamptz,
    stripe_invoice_id text,
    stripe_item_id text,
    PRIMARY KEY (organization_id, month, scope),
    FOREIGN KEY (organization_id, month) REFERENCES signing_cloud_usage_rates (organization_id, month)
);

CREATE TABLE IF NOT EXISTS signing_cloud_stripe_events (
    id text PRIMARY KEY,
    organization_id text REFERENCES signing_cloud_organizations (id),
    kind text NOT NULL,
    created bigint NOT NULL,
    resource_id text NOT NULL,
    recorded_at timestamptz NOT NULL DEFAULT clock_timestamp()
);

CREATE TABLE IF NOT EXISTS signing_cloud_subscriptions (
    id text PRIMARY KEY,
    organization_id text NOT NULL REFERENCES signing_cloud_organizations (id),
    status text NOT NULL,
    event_created bigint NOT NULL,
    reconcile boolean NOT NULL DEFAULT false
);

CREATE TABLE IF NOT EXISTS signing_cloud_checkout (
    organization_id text NOT NULL REFERENCES signing_cloud_organizations (id),
    live boolean NOT NULL,
    provider_key text NOT NULL,
    expires_at bigint NOT NULL,
    url text,
    PRIMARY KEY (organization_id, live)
);

CREATE TABLE IF NOT EXISTS signing_cloud_embed_sessions (
    id text PRIMARY KEY,
    token_sha text NOT NULL UNIQUE,
    participant_id text NOT NULL REFERENCES signing_participants (id),
    invitation_sha text NOT NULL,
    origin text NOT NULL,
    expires_at timestamptz NOT NULL
);

CREATE INDEX IF NOT EXISTS signing_cloud_embed_expiry ON signing_cloud_embed_sessions (expires_at);

CREATE TABLE IF NOT EXISTS signing_panel_tokens (
    token_sha text PRIMARY KEY,
    key_digest bytea NOT NULL CHECK (octet_length(key_digest) = 32),
    project text NOT NULL,
    kind text NOT NULL CHECK (kind IN ('ticket', 'session')),
    expires_at timestamptz NOT NULL
);

CREATE INDEX IF NOT EXISTS signing_panel_expiry ON signing_panel_tokens (expires_at);

ALTER TABLE signing_panel_tokens ADD COLUMN IF NOT EXISTS member_id text;
ALTER TABLE signing_panel_tokens ADD COLUMN IF NOT EXISTS member_access_version bigint;
ALTER TABLE signing_panel_tokens ADD COLUMN IF NOT EXISTS oidc_binding text;
ALTER TABLE signing_panel_tokens ADD COLUMN IF NOT EXISTS email_access boolean NOT NULL DEFAULT false;

CREATE TABLE IF NOT EXISTS signing_cloud_email_attempts (
    id text PRIMARY KEY,
    identity text NOT NULL,
    email text NOT NULL,
    rate_key text NOT NULL,
    panel_origin text NOT NULL,
    smtp boolean NOT NULL,
    browser_sha text NOT NULL,
    previous_session_sha text,
    signup_company text,
    signup_name text,
    created_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    expires_at timestamptz NOT NULL,
    claim_until timestamptz NOT NULL DEFAULT clock_timestamp(),
    attempt bigint NOT NULL DEFAULT 0,
    delivery_finished boolean NOT NULL DEFAULT false,
    used_at timestamptz
);

ALTER TABLE signing_cloud_email_attempts ADD COLUMN IF NOT EXISTS oidc_binding text;
ALTER TABLE signing_cloud_email_attempts ADD COLUMN IF NOT EXISTS team_invite_id text;

CREATE INDEX IF NOT EXISTS signing_cloud_email_expiry ON signing_cloud_email_attempts (expires_at);
CREATE INDEX IF NOT EXISTS signing_cloud_email_cooldown ON signing_cloud_email_attempts (rate_key, created_at);
CREATE INDEX IF NOT EXISTS signing_cloud_email_pending ON signing_cloud_email_attempts (smtp, claim_until)
    WHERE NOT delivery_finished AND used_at IS NULL;

CREATE OR REPLACE VIEW signing_panel_grants AS
SELECT t.token_sha, t.key_digest, t.project, t.kind, t.expires_at, t.member_id,
       t.member_access_version, m.display_name, m.role
FROM signing_panel_tokens t LEFT JOIN signing_cloud_members m ON m.workspace_id = t.project
    AND m.id = t.member_id AND m.active AND m.access_version = t.member_access_version;

CREATE TABLE IF NOT EXISTS signing_oidc_attempts (
    state_sha text PRIMARY KEY,
    browser_sha text NOT NULL,
    provider_binding text NOT NULL,
    nonce text NOT NULL,
    verifier text NOT NULL,
    previous_session_sha text,
    expires_at timestamptz NOT NULL
);

ALTER TABLE signing_oidc_attempts ADD COLUMN IF NOT EXISTS signup_company text;
ALTER TABLE signing_oidc_attempts ADD COLUMN IF NOT EXISTS signup_name text;
ALTER TABLE signing_oidc_attempts ADD COLUMN IF NOT EXISTS signup_email text;

CREATE INDEX IF NOT EXISTS signing_oidc_attempts_expiry ON signing_oidc_attempts (expires_at);
CREATE INDEX IF NOT EXISTS signing_oidc_attempts_browser ON signing_oidc_attempts (browser_sha);

ALTER TABLE signing_participants ADD COLUMN IF NOT EXISTS certificate_sha text;
CREATE TABLE IF NOT EXISTS signing_personal_signatures (
    participant_id text PRIMARY KEY REFERENCES signing_participants (id),
    request_id text NOT NULL UNIQUE,
    signer_name text NOT NULL,
    certificate bytea NOT NULL,
    chain jsonb NOT NULL,
    prepared_pdf bytea NOT NULL,
    checkpoint jsonb NOT NULL,
    signing_digest text NOT NULL,
    signed_pdf bytea,
    signed_sha text
);

CREATE TABLE IF NOT EXISTS signing_cloud_csc_requests (
    request_id text NOT NULL REFERENCES signing_personal_signatures (request_id),
    authorization_sha text NOT NULL,
    provider text NOT NULL,
    credential_sha text NOT NULL,
    signature text,
    PRIMARY KEY (request_id,authorization_sha)
);

CREATE TABLE IF NOT EXISTS signing_cloud_csc_authorizations (
    id text PRIMARY KEY,
    request_id text NOT NULL REFERENCES signing_personal_signatures (request_id),
    provider text NOT NULL,
    invitation_sha text NOT NULL,
    state_sha text NOT NULL UNIQUE,
    verifier text,
    status text NOT NULL CHECK (status IN ('waiting','processing','ready','denied','failed')),
    expires_at timestamptz NOT NULL,
    signature text,
    UNIQUE (request_id,provider)
);
ALTER TABLE signing_cloud_csc_authorizations ADD COLUMN IF NOT EXISTS binding text;
CREATE INDEX IF NOT EXISTS signing_cloud_csc_authorization_expiry
    ON signing_cloud_csc_authorizations (expires_at,id) WHERE status = 'waiting';

ALTER TABLE signing_panel_tokens ADD COLUMN IF NOT EXISTS mfa_verified_at timestamptz;

CREATE TABLE IF NOT EXISTS signing_cloud_security_policies (
    project text PRIMARY KEY,
    require_mfa boolean NOT NULL
);

CREATE TABLE IF NOT EXISTS signing_cloud_authenticators (
    project text NOT NULL,
    member_id text NOT NULL,
    salt text NOT NULL UNIQUE,
    enrolled boolean NOT NULL DEFAULT false,
    enrollment_session text,
    enrollment_expires_at timestamptz NOT NULL DEFAULT clock_timestamp() + interval '10 minutes',
    last_step bigint NOT NULL DEFAULT -1,
    attempts integer NOT NULL DEFAULT 0,
    attempt_window timestamptz NOT NULL DEFAULT clock_timestamp(),
    PRIMARY KEY (project, member_id),
    FOREIGN KEY (project, member_id) REFERENCES signing_cloud_members (workspace_id, id)
);

CREATE TABLE IF NOT EXISTS signing_cloud_recovery_codes (
    project text NOT NULL,
    member_id text NOT NULL,
    code_sha text NOT NULL,
    PRIMARY KEY (project, member_id, code_sha),
    FOREIGN KEY (project, member_id) REFERENCES signing_cloud_authenticators ON DELETE CASCADE
);

CREATE TABLE IF NOT EXISTS signing_cloud_security_events (
    cursor bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    project text NOT NULL,
    actor text NOT NULL,
    kind text NOT NULL,
    occurred_at timestamptz NOT NULL DEFAULT clock_timestamp()
);
CREATE INDEX IF NOT EXISTS signing_cloud_security_events_scope
    ON signing_cloud_security_events (project, cursor);

ALTER TABLE signing_participants ADD COLUMN IF NOT EXISTS external_code_sha text;
DO $signing_external_code$
BEGIN
    IF NOT EXISTS (SELECT 1 FROM pg_constraint WHERE conrelid='signing_participants'::regclass
                   AND conname IN ('signing_recipient_access_method','signing_recipient_eid_access')) THEN
        ALTER TABLE signing_participants DROP CONSTRAINT IF EXISTS signing_participants_recipient_auth_check;
        ALTER TABLE signing_participants ADD CONSTRAINT signing_recipient_access_method
            CHECK (recipient_auth IN ('link','email_otp','external_code')
                   AND (recipient_auth='external_code')=(external_code_sha IS NOT NULL));
    END IF;
END
$signing_external_code$;

ALTER TABLE signing_cloud_security_policies ADD COLUMN IF NOT EXISTS require_verified_decisions boolean NOT NULL DEFAULT false;
ALTER TABLE signing_envelopes ADD COLUMN IF NOT EXISTS require_verified_decisions boolean NOT NULL DEFAULT false;
ALTER TABLE signing_otp_challenges ADD COLUMN IF NOT EXISTS decision_sha text;

CREATE INDEX IF NOT EXISTS signing_privacy_participant_email
    ON signing_participants (lower(email), id);
ALTER TABLE signing_envelopes ADD COLUMN IF NOT EXISTS privacy_hold boolean NOT NULL DEFAULT false;
ALTER TABLE signing_participants ADD COLUMN IF NOT EXISTS identity_erased_at timestamptz;

CREATE TABLE IF NOT EXISTS signing_cloud_privacy_requests (
    id text PRIMARY KEY,
    project text NOT NULL,
    envelope_id text NOT NULL,
    participant_id text NOT NULL REFERENCES signing_participants (id),
    requested_by text NOT NULL,
    created_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    eligible_at timestamptz NOT NULL DEFAULT clock_timestamp() + interval '7 days',
    status text NOT NULL DEFAULT 'pending' CHECK (status IN ('pending','canceled','completed','blocked')),
    resolved_at timestamptz,
    FOREIGN KEY (project,envelope_id) REFERENCES signing_envelopes (project,id)
);
CREATE UNIQUE INDEX IF NOT EXISTS signing_cloud_privacy_active
    ON signing_cloud_privacy_requests (participant_id) WHERE status IN ('pending','completed');
CREATE INDEX IF NOT EXISTS signing_cloud_privacy_due
    ON signing_cloud_privacy_requests (eligible_at,id) WHERE status='pending';
CREATE INDEX IF NOT EXISTS signing_cloud_privacy_scope
    ON signing_cloud_privacy_requests (project,id);

ALTER TABLE signing_cloud_security_events ADD COLUMN IF NOT EXISTS target text;

-- Older panel readers must not authorize accounts which require a second factor.
CREATE OR REPLACE VIEW signing_panel_scoped_grants AS
SELECT t.token_sha, t.key_digest, t.project, t.kind, t.expires_at, t.member_id,
       t.member_access_version, m.display_name, m.role
FROM signing_panel_tokens t LEFT JOIN signing_cloud_members m ON m.workspace_id=t.project
    AND m.id=t.member_id AND m.active AND m.access_version=t.member_access_version;

CREATE OR REPLACE VIEW signing_panel_grants AS
SELECT g.* FROM signing_panel_scoped_grants g
LEFT JOIN signing_cloud_authenticators a ON a.project=g.project AND a.member_id=g.member_id
LEFT JOIN signing_cloud_security_policies p ON p.project=g.project AND g.member_id IS NOT NULL
WHERE g.kind='ticket' OR NOT (COALESCE(a.enrolled,false) OR COALESCE(p.require_mfa,false));

DO $signing_cloud_routing_capacity$
BEGIN
    IF NOT EXISTS (SELECT 1 FROM pg_constraint
        WHERE conrelid = 'signing_participants'::regclass AND conname = 'signing_participants_stage_range') THEN
        ALTER TABLE signing_participants DROP CONSTRAINT IF EXISTS signing_participants_routing_stage_check;
        ALTER TABLE signing_participants ADD CONSTRAINT signing_participants_stage_range
            CHECK (routing_stage BETWEEN 1 AND 128);
    END IF;
END
$signing_cloud_routing_capacity$;
CREATE INDEX IF NOT EXISTS signing_participants_routing
    ON signing_participants (envelope_id, routing_stage, position);

-- Each workspace has its own sequence and lock. Entries contain identifiers and
-- outcomes, leaving mutable recipient PII in the separate operational records.
CREATE TABLE IF NOT EXISTS signing_cloud_audit_heads (
    project text PRIMARY KEY,
    position bigint NOT NULL DEFAULT 0,
    head_sha text NOT NULL DEFAULT repeat('0',64)
);
CREATE TABLE IF NOT EXISTS signing_cloud_audit_entries (
    project text NOT NULL REFERENCES signing_cloud_audit_heads (project),
    position bigint NOT NULL,
    previous_sha text NOT NULL,
    entry_sha text NOT NULL,
    canonical_entry text NOT NULL,
    PRIMARY KEY (project,position)
);
CREATE OR REPLACE FUNCTION signing_cloud_append_audit(
    workspace text, category text, event_kind text, principal text, subject text, context jsonb
) RETURNS void LANGUAGE plpgsql AS $audit$
DECLARE
    next_position bigint;
    previous text;
    entry text;
    current_sha text;
BEGIN
    INSERT INTO signing_cloud_audit_heads(project) VALUES(workspace) ON CONFLICT DO NOTHING;
    SELECT position + 1, head_sha INTO STRICT next_position, previous
        FROM signing_cloud_audit_heads WHERE project=workspace FOR UPDATE;
    entry := jsonb_build_object(
        'format','pressjet-cloud-audit-v1','project',workspace,'position',next_position,
        'category',category,'event',event_kind,'actor',principal,'target',subject,'context',context,
        'occurredAt',to_char(clock_timestamp() AT TIME ZONE 'UTC','YYYY-MM-DD"T"HH24:MI:SS.US"Z"')
    )::text;
    current_sha := encode(sha256(decode(previous,'hex') || convert_to(entry,'UTF8')),'hex');
    INSERT INTO signing_cloud_audit_entries VALUES (workspace,next_position,previous,current_sha,entry);
    UPDATE signing_cloud_audit_heads SET position=next_position,head_sha=current_sha WHERE project=workspace;
END
$audit$;

CREATE OR REPLACE FUNCTION signing_cloud_audit_event() RETURNS trigger LANGUAGE plpgsql AS $audit$
DECLARE
    workspace text;
BEGIN
    CASE TG_TABLE_NAME
    WHEN 'signing_cloud_security_events' THEN
        PERFORM signing_cloud_append_audit(NEW.project,'security',NEW.kind,NEW.actor,NEW.target,NULL);
    WHEN 'signing_cloud_member_events' THEN
        PERFORM signing_cloud_append_audit(NEW.workspace_id,'membership',NEW.kind,NEW.actor,NEW.member_id,
            jsonb_build_object('role',NEW.role,'active',NEW.active,'identityChanged',NEW.oidc_changed));
    WHEN 'signing_cloud_events' THEN
        SELECT project INTO STRICT workspace FROM signing_envelopes WHERE id=NEW.envelope_id;
        PERFORM signing_cloud_append_audit(workspace,'envelope',NEW.kind,NEW.data->>'actor',NEW.envelope_id,
            jsonb_strip_nulls(jsonb_build_object(
                'participantId',NEW.data->'participantId','receiptId',NEW.data->'receiptId',
                'signatureMeaning',NEW.data->'signatureMeaning','evidenceSha256',NEW.data->'evidenceSha256',
                'previousExpiresAt',NEW.data->'previousExpiresAt','expiresAt',NEW.data->'expiresAt',
                'deadlineVersion',NEW.data->'deadlineVersion','reminderNumber',NEW.data->'reminderNumber'
            )));
    WHEN 'signing_panel_tokens' THEN
        IF NEW.kind='session' THEN
            PERFORM signing_cloud_append_audit(NEW.project,'session','opened',
                CASE WHEN NEW.member_id IS NOT NULL THEN 'member:'||NEW.member_id END,NULL,
                jsonb_build_object('oidc',NEW.oidc_binding IS NOT NULL,'email',NEW.email_access));
        END IF;
    END CASE;
    RETURN NEW;
END
$audit$;

CREATE OR REPLACE TRIGGER signing_audit_security AFTER INSERT ON signing_cloud_security_events
    FOR EACH ROW EXECUTE FUNCTION signing_cloud_audit_event();
CREATE OR REPLACE TRIGGER signing_audit_members AFTER INSERT ON signing_cloud_member_events
    FOR EACH ROW EXECUTE FUNCTION signing_cloud_audit_event();
CREATE OR REPLACE TRIGGER signing_audit_envelopes AFTER INSERT ON signing_cloud_events
    FOR EACH ROW EXECUTE FUNCTION signing_cloud_audit_event();
CREATE OR REPLACE TRIGGER signing_audit_session AFTER INSERT ON signing_panel_tokens
    FOR EACH ROW EXECUTE FUNCTION signing_cloud_audit_event();

ALTER TABLE signing_envelopes ADD COLUMN IF NOT EXISTS regulated_records boolean NOT NULL DEFAULT false;
ALTER TABLE signing_envelopes ADD COLUMN IF NOT EXISTS certificate_policy text;
ALTER TABLE signing_envelopes ADD COLUMN IF NOT EXISTS certificate_provider text;
ALTER TABLE signing_participants ADD COLUMN IF NOT EXISTS regulated_member_id text;
ALTER TABLE signing_participants ADD COLUMN IF NOT EXISTS regulated_access_version bigint;
ALTER TABLE signing_participants ADD COLUMN IF NOT EXISTS regulated_meaning text;

CREATE OR REPLACE FUNCTION signing_cloud_invitation_version(
    regulated boolean, credential_policy text, verified boolean, method text
) RETURNS integer LANGUAGE sql IMMUTABLE AS $fn$
    SELECT CASE WHEN method='eid_easy' THEN 4 WHEN regulated OR credential_policy IS NOT NULL THEN 3
                WHEN verified OR method='external_code' THEN 2 ELSE 1 END
$fn$;

CREATE TABLE IF NOT EXISTS signing_cloud_regulated_signers (
    project text NOT NULL,
    member_id text NOT NULL,
    access_version bigint NOT NULL,
    email text NOT NULL,
    confirmed_by text NOT NULL,
    confirmed_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    PRIMARY KEY (project,member_id),
    UNIQUE (project,email),
    FOREIGN KEY (project,member_id) REFERENCES signing_cloud_members (workspace_id,id)
);

CREATE TABLE IF NOT EXISTS signing_cloud_regulated_proofs (
    participant_id text PRIMARY KEY REFERENCES signing_participants (id),
    session_sha text NOT NULL,
    decision_sha text NOT NULL,
    verified_at timestamptz NOT NULL DEFAULT clock_timestamp()
);

DO $eid_access$
BEGIN
    IF NOT EXISTS (SELECT 1 FROM pg_constraint WHERE conrelid='signing_participants'::regclass
                   AND conname='signing_recipient_eid_access') THEN
        ALTER TABLE signing_participants DROP CONSTRAINT signing_recipient_access_method;
        ALTER TABLE signing_participants ADD CONSTRAINT signing_recipient_eid_access
            CHECK (recipient_auth IN ('link','email_otp','external_code','eid_easy')
                AND (recipient_auth='external_code')=(external_code_sha IS NOT NULL)
                AND (recipient_auth<>'eid_easy' OR
                    (expected_name IS NOT NULL AND participant_kind IN ('signer','approver','witness'))));
    END IF;
END
$eid_access$;

CREATE TABLE IF NOT EXISTS signing_cloud_eid_attempts (
    id text PRIMARY KEY,
    participant_id text NOT NULL REFERENCES signing_participants(id),
    invitation_sha text NOT NULL,
    browser_sha text NOT NULL,
    state_sha text NOT NULL UNIQUE,
    decision_sha text,
    status text NOT NULL DEFAULT 'waiting' CHECK (status IN ('waiting','processing','verified','denied')),
    verified_at timestamptz,
    method text,
    expires_at timestamptz NOT NULL DEFAULT clock_timestamp()+interval '10 minutes',
    UNIQUE (participant_id,browser_sha)
);
CREATE INDEX IF NOT EXISTS signing_cloud_eid_expiry ON signing_cloud_eid_attempts(expires_at);

CREATE OR REPLACE VIEW signing_cloud_eid_recipients AS
SELECT p.id,p.token_sha,p.expected_name,e.id AS envelope_id,e.project,
       (e.require_verified_decisions AND e.status='open' AND p.decision IS NULL) AS decision_challenge
FROM signing_participants p JOIN signing_envelopes e ON e.id=p.envelope_id
JOIN signing_participant_turns turn ON turn.id=p.id
LEFT JOIN signing_artifacts a ON a.envelope_id=e.id
WHERE p.recipient_auth='eid_easy' AND p.identity_erased_at IS NULL AND turn.unblocked
  AND ((e.status IN ('open','finalizing') AND e.expires_at>clock_timestamp())
     OR (e.status='available' AND e.artifacts_purged_at IS NULL
             AND a.published_at+interval '7 days'>clock_timestamp()));

CREATE TABLE IF NOT EXISTS signing_cloud_integration_keys (
    id text PRIMARY KEY,
    project text NOT NULL,
    label text NOT NULL,
    scope text NOT NULL CHECK (scope IN ('read','send')),
    secret_sha text NOT NULL UNIQUE,
    issued_by text NOT NULL,
    issuer_version bigint NOT NULL,
    expires_at timestamptz NOT NULL,
    created_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    revoked_at timestamptz,
    FOREIGN KEY (project,issued_by) REFERENCES signing_cloud_members(workspace_id,id) ON DELETE CASCADE
);
CREATE INDEX IF NOT EXISTS signing_cloud_integration_keys_workspace ON signing_cloud_integration_keys(project,created_at DESC,id);

CREATE TABLE IF NOT EXISTS signing_cloud_agreement_policies (
    project text PRIMARY KEY,
    version bigint NOT NULL,
    consent text,
    require_regulated_records boolean NOT NULL DEFAULT false
);
ALTER TABLE signing_envelopes ADD COLUMN IF NOT EXISTS custom_consent text;
ALTER TABLE signing_participants ADD COLUMN IF NOT EXISTS first_viewed_at timestamptz;
CREATE INDEX IF NOT EXISTS signing_cloud_deadlines ON signing_envelopes(expires_at,id)
    WHERE status='open' AND review_sha IS NOT NULL;

CREATE TABLE IF NOT EXISTS signing_cloud_thumbnails (
    revision_id text PRIMARY KEY REFERENCES signing_revisions(id) ON DELETE CASCADE,
    png bytea NOT NULL CHECK (octet_length(png)<=262144)
);

CREATE TABLE IF NOT EXISTS signing_cloud_hosted_signatures (
    participant_id text PRIMARY KEY REFERENCES signing_participants(id) ON DELETE CASCADE,
    id text NOT NULL UNIQUE,
    invitation_sha text NOT NULL,
    browser_sha text NOT NULL,
    state_sha text NOT NULL UNIQUE,
    prepared_pdf bytea NOT NULL,
    byte_range jsonb NOT NULL,
    signing_digest text NOT NULL,
    status text NOT NULL DEFAULT 'starting'
        CHECK (status IN ('starting','waiting','returned','processing','ready','failed')),
    doc_id text,
    provider_url text,
    certificate bytea,
    next_check_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    expires_at timestamptz NOT NULL DEFAULT clock_timestamp()+interval '15 minutes'
);
CREATE INDEX IF NOT EXISTS signing_cloud_hosted_signatures_expiry ON signing_cloud_hosted_signatures(expires_at);
