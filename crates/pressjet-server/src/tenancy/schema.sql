-- Tenancy: organizations, projects, API keys, plans, usage and stored templates.
-- Every statement is idempotent: it runs at each start, under one advisory lock.

CREATE TABLE IF NOT EXISTS pressjet_plans (
    id text PRIMARY KEY,
    -- NULL means no monthly limit.
    monthly_operations bigint CHECK (monthly_operations IS NULL OR monthly_operations >= 0),
    retention_days integer NOT NULL CHECK (retention_days >= 0),
    max_templates integer NOT NULL CHECK (max_templates >= 0),
    max_request_bytes integer NOT NULL CHECK (max_request_bytes > 0),
    created_at timestamptz NOT NULL DEFAULT clock_timestamp()
);

INSERT INTO pressjet_plans (id, monthly_operations, retention_days, max_templates, max_request_bytes)
VALUES ('default', NULL, 0, 100, 16777216)
ON CONFLICT (id) DO NOTHING;

CREATE TABLE IF NOT EXISTS pressjet_orgs (
    id text PRIMARY KEY,
    name text NOT NULL,
    plan text NOT NULL REFERENCES pressjet_plans (id),
    created_at timestamptz NOT NULL DEFAULT clock_timestamp()
);

CREATE TABLE IF NOT EXISTS pressjet_projects (
    id text PRIMARY KEY,
    org text NOT NULL REFERENCES pressjet_orgs (id),
    name text NOT NULL,
    created_at timestamptz NOT NULL DEFAULT clock_timestamp()
);
CREATE INDEX IF NOT EXISTS pressjet_projects_org ON pressjet_projects (org, id);

CREATE TABLE IF NOT EXISTS pressjet_api_keys (
    id text PRIMARY KEY,
    project text NOT NULL REFERENCES pressjet_projects (id),
    name text NOT NULL DEFAULT '',
    -- The SHA-256 of the secret: the secret itself is never stored.
    hash bytea NOT NULL UNIQUE CHECK (length(hash) = 32),
    kind text NOT NULL CHECK (kind IN ('secret', 'publishable')),
    -- NULL means the default operations of the kind.
    operations text[],
    allowed_origins text[] NOT NULL DEFAULT '{}',
    rate_per_minute integer CHECK (rate_per_minute IS NULL OR rate_per_minute BETWEEN 1 AND 1000000),
    created_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    revoked_at timestamptz
);
CREATE INDEX IF NOT EXISTS pressjet_api_keys_project ON pressjet_api_keys (project, id);

CREATE TABLE IF NOT EXISTS pressjet_usage (
    project text NOT NULL REFERENCES pressjet_projects (id),
    day date NOT NULL,
    operation text NOT NULL,
    operations bigint NOT NULL DEFAULT 0,
    pages bigint NOT NULL DEFAULT 0,
    bytes bigint NOT NULL DEFAULT 0,
    PRIMARY KEY (project, day, operation)
);

-- Lets the hourly removal of old rows find them without reading the table.
CREATE INDEX IF NOT EXISTS pressjet_usage_day ON pressjet_usage (day);

CREATE TABLE IF NOT EXISTS pressjet_templates (
    project text NOT NULL REFERENCES pressjet_projects (id),
    id text NOT NULL,
    revision integer NOT NULL,
    kind text NOT NULL DEFAULT 'template' CHECK (kind = 'template'),
    source text NOT NULL,
    digest text NOT NULL,
    active boolean NOT NULL DEFAULT false,
    created_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    PRIMARY KEY (project, id, revision)
);
CREATE UNIQUE INDEX IF NOT EXISTS pressjet_templates_active
    ON pressjet_templates (project, id) WHERE active;
