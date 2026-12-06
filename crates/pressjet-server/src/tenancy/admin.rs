//! The admin API under `/admin/v1`: organizations, plans, projects, keys, stored templates and
//! usage. The caller has already shown the admin token; nothing here is reachable with an API key.
//!
//! Every input is bounded: names are 1 to 120 characters, a request body is at most 64 KiB (a
//! template at most [`MAX_FILE_BYTES`]), lists return at most 200 items and continue after the id
//! of the last one, a project has at most 1,000 keys and at most its plan's `maxTemplates`
//! templates, a template keeps its 20 newest revisions, and a usage report spans at most 366 days.
//! The secret of a key appears in one answer, the one that creates it, and nowhere else.

use std::collections::BTreeMap;
use std::time::Duration;

use axum::body::to_bytes;
use axum::extract::Request;
use axum::http::{Method, StatusCode, header::CONTENT_TYPE};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use super::{Tenancy, quota, unavailable};
use crate::keys::{
    Kind, default_operations, digest, new_secret, operation_from_name, operation_name, valid_origin,
};
use crate::pool::Failure;
use crate::template_registry::{Entry, MAX_FILE_BYTES, valid_id};
use pressjet_engine::Operation;
use tokio_postgres::error::SqlState;

const MAXIMUM_BODY_BYTES: usize = 64 * 1024;
const MAXIMUM_NAME_CHARACTERS: usize = 120;
const MAXIMUM_PAGE: i64 = 200;
const DEFAULT_PAGE: i64 = 50;
const MAXIMUM_KEYS_PER_PROJECT: i64 = 1_000;
const KEPT_REVISIONS: i32 = 20;
/// Requests a minute of a publishable key created without `ratePerMinute`.
const DEFAULT_PUBLISHABLE_RATE: i32 = 120;
const MAXIMUM_USAGE_DAYS: i64 = 366;
const MAXIMUM_DETAIL_CHARACTERS: usize = 500;
const CREATED: &str = "to_char(created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"')";

pub struct Limits {
    pub body_timeout: Duration,
    pub maximum_bytes: usize,
}

type Answer = (StatusCode, Option<Value>, usize);

fn invalid(detail: impl Into<String>) -> Failure {
    Failure { detail: Some(detail.into().into()), ..Failure::new(400, "invalid_request") }
}

/// A database error as an answer: a row that breaks a constraint (a duplicate, a reference, a
/// check) is the caller's conflict, not an outage.
pub(super) fn mapped<E: std::error::Error + 'static>(error: E) -> Failure {
    let code = (&error as &(dyn std::error::Error + 'static))
        .downcast_ref::<tokio_postgres::Error>()
        .and_then(tokio_postgres::Error::code);

    match code {
        Some(code)
            if *code == SqlState::UNIQUE_VIOLATION || *code == SqlState::FOREIGN_KEY_VIOLATION =>
        {
            refusal(409, "invalid_request", "The change conflicts with something that exists")
        }
        Some(code) if *code == SqlState::CHECK_VIOLATION => {
            refusal(422, "invalid_request", "A value is outside what is allowed")
        }
        _ => unavailable(error),
    }
}

fn missing() -> Failure {
    Failure::new(404, "not_found")
}

fn refusal(status: u16, code: &'static str, detail: impl Into<String>) -> Failure {
    Failure { detail: Some(detail.into().into()), ..Failure::new(status, code) }
}

/// An id as the admin API writes it: letters, digits, `-` and `_`, up to 64.
fn valid_identifier(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
}

fn identifier<'a>(id: &'a str, what: &str) -> Result<&'a str, Failure> {
    if valid_identifier(id) { Ok(id) } else { Err(invalid(format!("{what} is not a valid id"))) }
}

fn new_id(prefix: &str) -> Result<String, Failure> {
    let mut random = [0u8; 16];

    getrandom::fill(&mut random).map_err(|_| Failure::new(500, "internal_error"))?;

    Ok(format!("{prefix}_{}", random.iter().map(|byte| format!("{byte:02x}")).collect::<String>()))
}

fn name(text: &str) -> Result<&str, Failure> {
    let characters = text.chars().count();

    if (1..=MAXIMUM_NAME_CHARACTERS).contains(&characters) && !text.chars().any(char::is_control) {
        Ok(text)
    } else {
        Err(invalid(format!(
            "name must be 1 to {MAXIMUM_NAME_CHARACTERS} characters, no control characters"
        )))
    }
}

/// The query of a request: only the names `allowed`, each at most once.
fn query<'a>(
    text: Option<&'a str>,
    allowed: &[&str],
) -> Result<BTreeMap<&'a str, &'a str>, Failure> {
    let mut found = BTreeMap::new();

    for pair in text.unwrap_or_default().split('&').filter(|pair| !pair.is_empty()) {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));

        if !allowed.contains(&key) {
            return Err(invalid(format!("Unknown query parameter \"{key}\"")));
        }
        if found.insert(key, value).is_some() || value.len() > 128 {
            return Err(invalid(format!("Query parameter \"{key}\" is repeated or too long")));
        }
    }

    Ok(found)
}

/// The page a list asks for: its size and the id to continue after.
fn page<'a>(found: &BTreeMap<&'a str, &'a str>) -> Result<(i64, &'a str), Failure> {
    let limit = match found.get("limit") {
        None => DEFAULT_PAGE,
        Some(text) => text
            .parse::<i64>()
            .ok()
            .filter(|limit| (1..=MAXIMUM_PAGE).contains(limit))
            .ok_or_else(|| invalid(format!("limit must be 1 to {MAXIMUM_PAGE}")))?,
    };
    let after = found.get("after").copied().unwrap_or("");

    if !after.is_empty() {
        identifier(after, "after")?;
    }

    Ok((limit, after))
}

/// A list answer: the items and the id to continue after, or null at the end.
fn listed(name: &str, mut items: Vec<Value>, limit: i64) -> Value {
    let more = items.len() as i64 > limit;

    items.truncate(limit as usize);

    let next = if more {
        items.last().and_then(|item| item["id"].as_str()).map(str::to_owned)
    } else {
        None
    };

    json!({ name: items, "next": next })
}

fn parse<T: DeserializeOwned>(body: &[u8]) -> Result<T, Failure> {
    serde_json::from_slice(body).map_err(|error| invalid(format!("The body is not valid: {error}")))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct NewOrg {
    name: String,
    plan: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct NewProject {
    org: String,
    name: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct NewKey {
    project: String,
    name: Option<String>,
    kind: Option<String>,
    operations: Option<Vec<String>>,
    allowed_origins: Option<Vec<String>>,
    rate_per_minute: Option<u32>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct PlanBody {
    monthly_operations: Option<u64>,
    retention_days: Option<u32>,
    max_templates: Option<u32>,
    max_request_bytes: Option<u32>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AssignPlan {
    plan: String,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct Activation {
    revision: Option<i32>,
}

/// The project a `POST /admin/v1/projects/{project}/templates/preview` names. Only that method
/// previews: a GET or PUT of the same path reads or stores a template whose id is `preview`.
pub fn preview_route<'a>(method: &Method, path: &'a str) -> Option<&'a str> {
    let rest = path.strip_prefix("/admin/v1/projects/")?;
    let project = rest.strip_suffix("/templates/preview")?;

    (*method == Method::POST && valid_identifier(project)).then_some(project)
}

impl Tenancy {
    /// The most bytes a request of this project may have, by its plan. The project must exist.
    pub async fn preview_limit(&self, project: &str) -> Result<usize, Failure> {
        let client = self.database.get().await.map_err(mapped)?;

        client
            .query_opt(
                "SELECT pl.max_request_bytes FROM pressjet_projects p
                 JOIN pressjet_orgs o ON o.id = p.org JOIN pressjet_plans pl ON pl.id = o.plan
                 WHERE p.id = $1",
                &[&project],
            )
            .await
            .map_err(mapped)?
            .map(|row| row.get::<_, i32>(0).max(1) as usize)
            .ok_or_else(|| refusal(404, "not_found", "No such project"))
    }

    /// Answers one admin request: the status, the JSON body (none for 204) and the bytes of the
    /// request body that were read.
    pub async fn admin(&self, request: Request, limits: &Limits) -> Result<Answer, Failure> {
        let (head, body) = request.into_parts();
        let path = head.uri.path().strip_prefix("/admin/v1").unwrap_or_default();
        let segments: Vec<&str> = path.split('/').skip(1).collect();
        let method = head.method.clone();
        let query_text = head.uri.query();
        let templates = matches!(segments.as_slice(), ["projects", _, "templates", _]);
        let known = |allowed: &[&str]| query(query_text, allowed);

        // Methods are checked against the route first, so a wrong one answers 405 whatever the body.
        let allowed: &[Method] = match segments.as_slice() {
            ["orgs"] | ["projects"] | ["keys"] => &[Method::GET, Method::POST],
            ["orgs", _, "plan"] | ["plans", _] => &[Method::PUT],
            ["plans"] | ["projects", _, "templates"] | ["projects", _, "usage"] => &[Method::GET],
            ["keys", _] => &[Method::DELETE],
            ["projects", _, "templates", _] => &[Method::GET, Method::PUT],
            ["projects", _, "templates", _, "activate"] => &[Method::POST],
            _ => return Err(missing()),
        };

        if !allowed.contains(&method) {
            return Err(Failure::new(405, "method_not_allowed"));
        }

        let wants_body = matches!(method, Method::POST | Method::PUT);
        let mut bytes = Vec::new();

        if wants_body {
            let media = head
                .headers
                .get(CONTENT_TYPE)
                .and_then(|value| value.to_str().ok())
                .and_then(|value| value.split(';').next())
                .unwrap_or("")
                .trim();

            // An activation or a key revocation may carry no body at all.
            let optional = matches!(segments.last(), Some(&"activate"));

            if !media.eq_ignore_ascii_case("application/json") && !(optional && media.is_empty()) {
                return Err(Failure::new(415, "unsupported_media_type"));
            }

            let limit = if templates { MAX_FILE_BYTES } else { MAXIMUM_BODY_BYTES }
                .min(limits.maximum_bytes);

            bytes = tokio::time::timeout(limits.body_timeout, to_bytes(body, limit))
                .await
                .map_err(|_| Failure::new(408, "request_timeout"))?
                .map_err(|_| Failure::new(413, "payload_too_large"))?
                .to_vec();
        }

        let read = bytes.len();
        let answer = |status: StatusCode, body: Value| -> Result<Answer, Failure> {
            Ok((status, Some(body), read))
        };

        match (&method, segments.as_slice()) {
            (&Method::POST, ["orgs"]) => {
                let created = self.create_org(parse(&bytes)?).await?;

                answer(StatusCode::CREATED, created)
            }
            (&Method::GET, ["orgs"]) => {
                let (limit, after) = page(&known(&["limit", "after"])?)?;

                answer(StatusCode::OK, self.list_orgs(limit, after).await?)
            }
            (&Method::PUT, ["orgs", org, "plan"]) => {
                let body: AssignPlan = parse(&bytes)?;

                answer(StatusCode::OK, self.assign_plan(identifier(org, "org")?, &body.plan).await?)
            }
            (&Method::GET, ["plans"]) => {
                let (limit, after) = page(&known(&["limit", "after"])?)?;

                answer(StatusCode::OK, self.list_plans(limit, after).await?)
            }
            (&Method::PUT, ["plans", id]) => {
                let plan = plan_id(id)?;

                answer(StatusCode::OK, self.put_plan(plan, parse(&bytes)?).await?)
            }
            (&Method::POST, ["projects"]) => {
                answer(StatusCode::CREATED, self.create_project(parse(&bytes)?).await?)
            }
            (&Method::GET, ["projects"]) => {
                let found = known(&["limit", "after", "org"])?;
                let (limit, after) = page(&found)?;
                let org = found.get("org").map(|org| identifier(org, "org")).transpose()?;

                answer(StatusCode::OK, self.list_projects(org, limit, after).await?)
            }
            (&Method::POST, ["keys"]) => {
                answer(StatusCode::CREATED, self.create_key(parse(&bytes)?).await?)
            }
            (&Method::GET, ["keys"]) => {
                let found = known(&["limit", "after", "project"])?;
                let (limit, after) = page(&found)?;
                let project = found
                    .get("project")
                    .ok_or_else(|| invalid("The project query parameter is required"))
                    .and_then(|project| identifier(project, "project"))?;

                answer(StatusCode::OK, self.list_keys(project, limit, after).await?)
            }
            (&Method::DELETE, ["keys", id]) => {
                self.revoke_key(identifier(id, "key")?).await?;

                Ok((StatusCode::NO_CONTENT, None, read))
            }
            (&Method::GET, ["projects", project, "templates"]) => {
                let (limit, after) = page(&known(&["limit", "after"])?)?;

                answer(
                    StatusCode::OK,
                    self.list_templates(identifier(project, "project")?, limit, after).await?,
                )
            }
            (&Method::GET, ["projects", project, "templates", template]) => {
                let found = known(&["revision"])?;
                let revision = found
                    .get("revision")
                    .map(|text| {
                        text.parse::<i32>()
                            .ok()
                            .filter(|revision| *revision >= 1)
                            .ok_or_else(|| invalid("revision must be a positive number"))
                    })
                    .transpose()?;

                answer(
                    StatusCode::OK,
                    self.get_template(
                        identifier(project, "project")?,
                        template_id(template)?,
                        revision,
                    )
                    .await?,
                )
            }
            (&Method::PUT, ["projects", project, "templates", template]) => {
                let found = known(&["activate"])?;
                let activate = match found.get("activate").copied() {
                    None | Some("false") => false,
                    Some("true") => true,
                    Some(_) => return Err(invalid("activate is true or false")),
                };
                let stored = self
                    .put_template(
                        identifier(project, "project")?,
                        template_id(template)?,
                        bytes,
                        activate,
                    )
                    .await?;

                Ok((StatusCode::CREATED, Some(stored), read))
            }
            (&Method::POST, ["projects", project, "templates", template, "activate"]) => {
                let body: Activation =
                    if bytes.is_empty() { Activation::default() } else { parse(&bytes)? };

                answer(
                    StatusCode::OK,
                    self.activate_template(
                        identifier(project, "project")?,
                        template_id(template)?,
                        body.revision,
                    )
                    .await?,
                )
            }
            (&Method::GET, ["projects", project, "usage"]) => {
                let found = known(&["from", "to"])?;

                answer(
                    StatusCode::OK,
                    self.usage_report(
                        identifier(project, "project")?,
                        found.get("from").copied(),
                        found.get("to").copied(),
                    )
                    .await?,
                )
            }
            _ => Err(missing()),
        }
    }

    async fn create_org(&self, body: NewOrg) -> Result<Value, Failure> {
        let org_name = name(&body.name)?;
        let plan = plan_id(body.plan.as_deref().unwrap_or("default"))?;
        let id = new_id("org")?;
        let client = self.database.get().await.map_err(mapped)?;
        let row = client
            .query_opt(
                &format!(
                    "INSERT INTO pressjet_orgs (id, name, plan)
                     SELECT $1, $2, id FROM pressjet_plans WHERE id = $3
                     RETURNING id, name, plan, {CREATED} AS created"
                ),
                &[&id, &org_name, &plan],
            )
            .await
            .map_err(mapped)?
            .ok_or_else(|| refusal(404, "not_found", "No such plan"))?;

        Ok(org_json(&row))
    }

    async fn list_orgs(&self, limit: i64, after: &str) -> Result<Value, Failure> {
        let client = self.database.get().await.map_err(mapped)?;
        let rows = client
            .query(
                &format!(
                    "SELECT id, name, plan, {CREATED} AS created FROM pressjet_orgs
                     WHERE id > $1 ORDER BY id LIMIT $2"
                ),
                &[&after, &(limit + 1)],
            )
            .await
            .map_err(mapped)?;

        Ok(listed("orgs", rows.iter().map(org_json).collect(), limit))
    }

    async fn assign_plan(&self, org: &str, plan: &str) -> Result<Value, Failure> {
        let plan = plan_id(plan)?;
        let client = self.database.get().await.map_err(mapped)?;
        let row = client
            .query_opt(
                &format!(
                    "UPDATE pressjet_orgs SET plan = $2
                     WHERE id = $1 AND EXISTS (SELECT 1 FROM pressjet_plans WHERE id = $2)
                     RETURNING id, name, plan, {CREATED} AS created"
                ),
                &[&org, &plan],
            )
            .await
            .map_err(mapped)?
            .ok_or_else(missing)?;

        self.forget();

        Ok(org_json(&row))
    }

    async fn list_plans(&self, limit: i64, after: &str) -> Result<Value, Failure> {
        let client = self.database.get().await.map_err(mapped)?;
        let rows = client
            .query(
                "SELECT id, monthly_operations, retention_days, max_templates, max_request_bytes
                 FROM pressjet_plans WHERE id > $1 ORDER BY id LIMIT $2",
                &[&after, &(limit + 1)],
            )
            .await
            .map_err(mapped)?;

        Ok(listed("plans", rows.iter().map(plan_json).collect(), limit))
    }

    async fn put_plan(&self, id: &str, body: PlanBody) -> Result<Value, Failure> {
        let monthly = body
            .monthly_operations
            .map(|operations| {
                i64::try_from(operations)
                    .ok()
                    .filter(|operations| *operations <= 10_000_000_000_000)
                    .ok_or_else(|| invalid("monthlyOperations is at most 10000000000000"))
            })
            .transpose()?;
        let retention = bounded(body.retention_days.unwrap_or(0), 0, 3650, "retentionDays")?;
        let templates = bounded(body.max_templates.unwrap_or(100), 0, 10_000, "maxTemplates")?;
        let request = bounded(
            body.max_request_bytes.unwrap_or(16 * 1024 * 1024),
            1024,
            1 << 30,
            "maxRequestBytes",
        )?;
        let client = self.database.get().await.map_err(mapped)?;
        let row = client
            .query_one(
                "INSERT INTO pressjet_plans
                     (id, monthly_operations, retention_days, max_templates, max_request_bytes)
                 VALUES ($1, $2, $3, $4, $5)
                 ON CONFLICT (id) DO UPDATE SET
                     monthly_operations = EXCLUDED.monthly_operations,
                     retention_days = EXCLUDED.retention_days,
                     max_templates = EXCLUDED.max_templates,
                     max_request_bytes = EXCLUDED.max_request_bytes
                 RETURNING id, monthly_operations, retention_days, max_templates, max_request_bytes",
                &[&id, &monthly, &retention, &templates, &request],
            )
            .await
            .map_err(mapped)?;

        self.forget();

        Ok(plan_json(&row))
    }

    async fn create_project(&self, body: NewProject) -> Result<Value, Failure> {
        let org = identifier(&body.org, "org")?;
        let project_name = name(&body.name)?;
        let id = new_id("prj")?;
        let client = self.database.get().await.map_err(mapped)?;
        let row = client
            .query_opt(
                &format!(
                    "INSERT INTO pressjet_projects (id, org, name)
                     SELECT $1, id, $3 FROM pressjet_orgs WHERE id = $2
                     RETURNING id, org, name, {CREATED} AS created"
                ),
                &[&id, &org, &project_name],
            )
            .await
            .map_err(mapped)?
            .ok_or_else(|| refusal(404, "not_found", "No such organization"))?;

        Ok(project_json(&row))
    }

    async fn list_projects(
        &self,
        org: Option<&str>,
        limit: i64,
        after: &str,
    ) -> Result<Value, Failure> {
        let client = self.database.get().await.map_err(mapped)?;
        let rows = client
            .query(
                &format!(
                    "SELECT id, org, name, {CREATED} AS created FROM pressjet_projects
                     WHERE id > $1 AND ($3::text IS NULL OR org = $3) ORDER BY id LIMIT $2"
                ),
                &[&after, &(limit + 1), &org],
            )
            .await
            .map_err(mapped)?;

        Ok(listed("projects", rows.iter().map(project_json).collect(), limit))
    }

    async fn create_key(&self, body: NewKey) -> Result<Value, Failure> {
        let project = identifier(&body.project, "project")?;
        let key_name = body.name.as_deref().map(name).transpose()?.unwrap_or("");
        let kind = match body.kind.as_deref() {
            None | Some("secret") => Kind::Secret,
            Some("publishable") => Kind::Publishable,
            Some(_) => return Err(invalid("kind must be \"secret\" or \"publishable\"")),
        };
        let explicit = match &body.operations {
            None => None,
            Some(names) if names.len() <= Operation::ALL.len() => Some(
                names
                    .iter()
                    .map(|name| {
                        operation_from_name(name)
                            .ok_or_else(|| invalid(format!("Unknown operation \"{name}\"")))
                    })
                    .collect::<Result<Vec<_>, _>>()?,
            ),
            Some(_) => return Err(invalid("operations lists too many names")),
        };
        let operations = explicit.clone().unwrap_or_else(|| default_operations(kind));

        if kind == Kind::Publishable
            && operations.iter().any(|operation| {
                matches!(
                    operation,
                    Operation::Sign | Operation::TemplateRender | Operation::Signing
                )
            })
        {
            return Err(invalid(
                "A publishable key cannot sign, run signing or render stored templates",
            ));
        }

        let origins = body.allowed_origins.unwrap_or_default();

        if origins.len() > 32 {
            return Err(invalid("allowedOrigins lists at most 32 origins"));
        }
        if let Some(origin) = origins.iter().find(|origin| !valid_origin(origin)) {
            return Err(invalid(format!(
                "\"{origin}\" is not an origin like https://app.example.com"
            )));
        }
        if kind == Kind::Publishable && origins.is_empty() {
            return Err(invalid("A publishable key needs allowedOrigins"));
        }
        if kind == Kind::Secret && !origins.is_empty() {
            // Origins are what lets a browser use a key; a server secret never should.
            return Err(invalid("Only a publishable key lists allowedOrigins"));
        }

        let rate = body
            .rate_per_minute
            .map(|rate| {
                i32::try_from(rate)
                    .ok()
                    .filter(|rate| (1..=1_000_000).contains(rate))
                    .ok_or_else(|| invalid("ratePerMinute must be 1 to 1000000"))
            })
            .transpose()?
            // A key that runs in a browser is public: without a limit of its own it would have
            // none.
            .or((kind == Kind::Publishable).then_some(DEFAULT_PUBLISHABLE_RATE));
        let secret = new_secret(kind).map_err(|_| Failure::new(500, "internal_error"))?;
        let hash = digest(&secret);
        let id = new_id("key")?;
        let names: Option<Vec<&str>> = explicit
            .as_ref()
            .map(|list| list.iter().map(|operation| operation_name(*operation)).collect());
        let kind_text = if kind == Kind::Secret { "secret" } else { "publishable" };
        let mut client = self.database.get().await.map_err(mapped)?;
        let tx = client.transaction().await.map_err(mapped)?;
        // The project's row serializes the count of its keys.
        let exists = tx
            .query_opt("SELECT id FROM pressjet_projects WHERE id = $1 FOR UPDATE", &[&project])
            .await
            .map_err(mapped)?;

        if exists.is_none() {
            return Err(refusal(404, "not_found", "No such project"));
        }

        let count: i64 = tx
            .query_one(
                "SELECT count(*) FROM pressjet_api_keys WHERE project = $1 AND revoked_at IS NULL",
                &[&project],
            )
            .await
            .map_err(mapped)?
            .get(0);

        if count >= MAXIMUM_KEYS_PER_PROJECT {
            return Err(refusal(
                422,
                "limit_exceeded",
                format!("A project has at most {MAXIMUM_KEYS_PER_PROJECT} active keys"),
            ));
        }

        let row = tx
            .query_one(
                &format!(
                    "INSERT INTO pressjet_api_keys
                         (id, project, name, hash, kind, operations, allowed_origins, rate_per_minute)
                     VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
                     RETURNING id, project, name, kind, rate_per_minute, {CREATED} AS created"
                ),
                &[&id, &project, &key_name, &hash.as_slice(), &kind_text, &names, &origins, &rate],
            )
            .await
            .map_err(mapped)?;

        tx.commit().await.map_err(mapped)?;
        self.forget();

        let mut created = key_json(&row, &operations, &origins, None);

        // The only time the secret leaves the server.
        created["secret"] = secret.into();

        Ok(created)
    }

    async fn list_keys(&self, project: &str, limit: i64, after: &str) -> Result<Value, Failure> {
        let client = self.database.get().await.map_err(mapped)?;
        let rows = client
            .query(
                &format!(
                    "SELECT id, project, name, kind, rate_per_minute, operations, allowed_origins,
                            {CREATED} AS created,
                            to_char(revoked_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"')
                                AS revoked
                     FROM pressjet_api_keys WHERE project = $1 AND id > $2 ORDER BY id LIMIT $3"
                ),
                &[&project, &after, &(limit + 1)],
            )
            .await
            .map_err(mapped)?;
        let items = rows
            .iter()
            .map(|row| {
                let kind = if row.get::<_, &str>("kind") == "publishable" {
                    Kind::Publishable
                } else {
                    Kind::Secret
                };
                let operations = match row.get::<_, Option<Vec<String>>>("operations") {
                    None => default_operations(kind),
                    Some(names) => {
                        names.iter().filter_map(|name| operation_from_name(name)).collect()
                    }
                };

                key_json(
                    row,
                    &operations,
                    &row.get::<_, Vec<String>>("allowed_origins"),
                    Some(row.get::<_, Option<String>>("revoked")),
                )
            })
            .collect();

        Ok(listed("keys", items, limit))
    }

    async fn revoke_key(&self, id: &str) -> Result<(), Failure> {
        let client = self.database.get().await.map_err(mapped)?;
        let row = client
            .query_opt(
                "UPDATE pressjet_api_keys SET revoked_at = COALESCE(revoked_at, clock_timestamp())
                 WHERE id = $1 RETURNING id",
                &[&id],
            )
            .await
            .map_err(mapped)?;

        if row.is_none() {
            return Err(missing());
        }

        // Gone at once on this replica; the others stop trusting it within the cache time, and
        // render tickets it issued stop with it.
        self.forget();

        Ok(())
    }

    async fn list_templates(
        &self,
        project: &str,
        limit: i64,
        after: &str,
    ) -> Result<Value, Failure> {
        let client = self.database.get().await.map_err(mapped)?;
        let rows = client
            .query(
                "SELECT t.id, max(t.revision) AS latest,
                        max(t.revision) FILTER (WHERE t.active) AS active
                 FROM pressjet_templates t WHERE t.project = $1 AND t.id > $2
                 GROUP BY t.id ORDER BY t.id LIMIT $3",
                &[&project, &after, &(limit + 1)],
            )
            .await
            .map_err(mapped)?;
        let items = rows
            .iter()
            .map(|row| {
                json!({
                    "id": row.get::<_, &str>("id"),
                    "latestRevision": row.get::<_, i32>("latest"),
                    "activeRevision": row.get::<_, Option<i32>>("active"),
                })
            })
            .collect();

        Ok(listed("templates", items, limit))
    }

    async fn get_template(
        &self,
        project: &str,
        id: &str,
        revision: Option<i32>,
    ) -> Result<Value, Failure> {
        let client = self.database.get().await.map_err(mapped)?;
        let rows = client
            .query(
                &format!(
                    "SELECT revision, digest, active, {CREATED} AS created,
                            CASE WHEN revision = $3 THEN source END AS source
                     FROM pressjet_templates WHERE project = $1 AND id = $2
                     ORDER BY revision DESC"
                ),
                &[&project, &id, &revision.unwrap_or(0)],
            )
            .await
            .map_err(mapped)?;

        if rows.is_empty() {
            return Err(missing());
        }

        let mut answer = json!({
            "project": project,
            "id": id,
            "revisions": rows.iter().map(revision_json).collect::<Vec<_>>(),
        });

        if let Some(revision) = revision {
            let source = rows
                .iter()
                .find(|row| row.get::<_, i32>("revision") == revision)
                .and_then(|row| row.get::<_, Option<String>>("source"))
                .ok_or_else(missing)?;

            answer["template"] =
                serde_json::from_str(&source).map_err(|_| Failure::new(500, "internal_error"))?;
        }

        Ok(answer)
    }

    async fn put_template(
        &self,
        project: &str,
        id: &str,
        source: Vec<u8>,
        activate: bool,
    ) -> Result<Value, Failure> {
        // A revision that does not compile is refused here, so it can never become active.
        let entry = checked(source)?;
        let digest = entry.digest.to_str().unwrap_or_default().to_owned();
        let source = entry.text().to_owned();
        let mut client = self.database.get().await.map_err(mapped)?;
        let tx = client.transaction().await.map_err(mapped)?;
        // The project's row serializes its templates' revisions and their count.
        let limit = tx
            .query_opt(
                "SELECT pl.max_templates FROM pressjet_projects p
                 JOIN pressjet_orgs o ON o.id = p.org JOIN pressjet_plans pl ON pl.id = o.plan
                 WHERE p.id = $1 FOR UPDATE OF p",
                &[&project],
            )
            .await
            .map_err(mapped)?
            .ok_or_else(|| refusal(404, "not_found", "No such project"))?
            .get::<_, i32>(0);
        let latest: Option<i32> = tx
            .query_one(
                "SELECT max(revision) FROM pressjet_templates WHERE project = $1 AND id = $2",
                &[&project, &id],
            )
            .await
            .map_err(mapped)?
            .get(0);

        if latest.is_none() {
            let count: i64 = tx
                .query_one(
                    "SELECT count(DISTINCT id) FROM pressjet_templates WHERE project = $1",
                    &[&project],
                )
                .await
                .map_err(mapped)?
                .get(0);

            if count >= i64::from(limit) {
                return Err(refusal(
                    422,
                    "limit_exceeded",
                    format!("The plan allows {limit} templates per project"),
                ));
            }
        }

        let revision = latest.unwrap_or(0) + 1;

        if activate {
            tx.execute(
                "UPDATE pressjet_templates SET active = false
                 WHERE project = $1 AND id = $2 AND active",
                &[&project, &id],
            )
            .await
            .map_err(mapped)?;
        }

        let row = tx
            .query_one(
                &format!(
                    "INSERT INTO pressjet_templates (project, id, revision, source, digest, active)
                     VALUES ($1, $2, $3, $4, $5, $6)
                     RETURNING revision, digest, active, {CREATED} AS created, NULL::text AS source"
                ),
                &[&project, &id, &revision, &source, &digest, &activate],
            )
            .await
            .map_err(mapped)?;

        tx.execute(
            "DELETE FROM pressjet_templates
             WHERE project = $1 AND id = $2 AND NOT active AND revision <= $3",
            &[&project, &id, &(revision - KEPT_REVISIONS)],
        )
        .await
        .map_err(mapped)?;
        tx.commit().await.map_err(mapped)?;
        self.forget();

        let mut answer = revision_json(&row);

        answer["project"] = project.into();
        answer["id"] = id.into();

        Ok(answer)
    }

    async fn activate_template(
        &self,
        project: &str,
        id: &str,
        revision: Option<i32>,
    ) -> Result<Value, Failure> {
        let mut client = self.database.get().await.map_err(mapped)?;
        let tx = client.transaction().await.map_err(mapped)?;
        // The project's row serializes its templates' changes, as for a new revision.
        tx.query_opt("SELECT id FROM pressjet_projects WHERE id = $1 FOR UPDATE", &[&project])
            .await
            .map_err(mapped)?
            .ok_or_else(|| refusal(404, "not_found", "No such project"))?;
        let row = tx
            .query_opt(
                "SELECT revision, source FROM pressjet_templates
                 WHERE project = $1 AND id = $2 AND revision = COALESCE($3, (
                     SELECT max(revision) FROM pressjet_templates WHERE project = $1 AND id = $2))
                 FOR UPDATE",
                &[&project, &id, &revision],
            )
            .await
            .map_err(mapped)?
            .ok_or_else(missing)?;
        let revision: i32 = row.get("revision");

        // The engine may have changed since the revision was stored; it is checked again.
        checked(row.get::<_, String>("source").into_bytes())?;
        tx.execute(
            "UPDATE pressjet_templates SET active = false WHERE project = $1 AND id = $2 AND active",
            &[&project, &id],
        )
        .await
        .map_err(mapped)?;
        tx.execute(
            "UPDATE pressjet_templates SET active = true
             WHERE project = $1 AND id = $2 AND revision = $3",
            &[&project, &id, &revision],
        )
        .await
        .map_err(mapped)?;
        tx.commit().await.map_err(mapped)?;
        self.forget();

        Ok(json!({ "project": project, "id": id, "revision": revision, "active": true }))
    }

    async fn usage_report(
        &self,
        project: &str,
        from: Option<&str>,
        to: Option<&str>,
    ) -> Result<Value, Failure> {
        let today = quota::today();
        let day = |text: Option<&str>, fallback, what: &str| match text {
            None => Ok(fallback),
            Some(text) => quota::parse_day(text)
                .ok_or_else(|| invalid(format!("{what} is a day like 2026-12-31"))),
        };
        let from = day(from, quota::first_of_month(today), "from")?;
        let to = day(to, today, "to")?;

        if to < from {
            return Err(invalid("from is after to"));
        }
        if i64::from(to.to_julian_day() - from.to_julian_day()) >= MAXIMUM_USAGE_DAYS {
            return Err(invalid(format!("A usage report spans at most {MAXIMUM_USAGE_DAYS} days")));
        }

        // What this replica has counted so far is part of the report.
        if let Err(error) = self.flush().await {
            eprintln!("PressJet tenancy database: usage not written yet ({error})");
        }

        let client = self.database.get().await.map_err(mapped)?;

        if client
            .query_opt("SELECT 1 FROM pressjet_projects WHERE id = $1", &[&project])
            .await
            .map_err(mapped)?
            .is_none()
        {
            return Err(missing());
        }

        let rows = client
            .query(
                "SELECT day::text AS day, operation, operations, pages, bytes FROM pressjet_usage
                 WHERE project = $1 AND day BETWEEN $2::text::date AND $3::text::date
                 ORDER BY day, operation",
                &[&project, &quota::show(from), &quota::show(to)],
            )
            .await
            .map_err(mapped)?;
        let mut days: BTreeMap<String, (i64, i64, i64, BTreeMap<String, Value>)> = BTreeMap::new();
        let mut totals = (0i64, 0i64, 0i64);

        for row in &rows {
            let (operations, pages, bytes) = (
                row.get::<_, i64>("operations"),
                row.get::<_, i64>("pages"),
                row.get::<_, i64>("bytes"),
            );
            let entry = days.entry(row.get::<_, String>("day")).or_default();

            entry.0 += operations;
            entry.1 += pages;
            entry.2 += bytes;
            entry.3.insert(
                row.get::<_, String>("operation"),
                json!({ "operations": operations, "pages": pages, "bytes": bytes }),
            );
            totals = (totals.0 + operations, totals.1 + pages, totals.2 + bytes);
        }

        Ok(json!({
            "project": project,
            "from": quota::show(from),
            "to": quota::show(to),
            "totals": { "operations": totals.0, "pages": totals.1, "bytes": totals.2 },
            "days": days
                .into_iter()
                .map(|(day, (operations, pages, bytes, by))| json!({
                    "day": day,
                    "operations": operations,
                    "pages": pages,
                    "bytes": bytes,
                    "byOperation": by,
                }))
                .collect::<Vec<_>>(),
        }))
    }
}

fn plan_id(id: &str) -> Result<&str, Failure> {
    if valid_id(id) {
        Ok(id)
    } else {
        Err(invalid("A plan id is lowercase letters, digits and '-', up to 64"))
    }
}

fn template_id(id: &str) -> Result<&str, Failure> {
    if valid_id(id) {
        Ok(id)
    } else {
        Err(invalid("A template id is lowercase letters, digits and '-', up to 64"))
    }
}

fn bounded(value: u32, low: u32, high: u32, what: &str) -> Result<i32, Failure> {
    if (low..=high).contains(&value) {
        Ok(value as i32)
    } else {
        Err(invalid(format!("{what} is {low} to {high}")))
    }
}

/// A template's source checked as the renderer reads it: UTF-8 JSON that compiles. The reason is
/// the engine's and names the failing place, not the content.
pub(crate) fn checked(source: Vec<u8>) -> Result<Entry, Failure> {
    Entry::from_bytes(source).map_err(|reason| {
        refusal(
            422,
            "invalid_template",
            reason.chars().take(MAXIMUM_DETAIL_CHARACTERS).collect::<String>(),
        )
    })
}

fn org_json(row: &tokio_postgres::Row) -> Value {
    json!({
        "id": row.get::<_, &str>("id"),
        "name": row.get::<_, &str>("name"),
        "plan": row.get::<_, &str>("plan"),
        "createdAt": row.get::<_, &str>("created"),
    })
}

fn plan_json(row: &tokio_postgres::Row) -> Value {
    json!({
        "id": row.get::<_, &str>("id"),
        "monthlyOperations": row.get::<_, Option<i64>>("monthly_operations"),
        "retentionDays": row.get::<_, i32>("retention_days"),
        "maxTemplates": row.get::<_, i32>("max_templates"),
        "maxRequestBytes": row.get::<_, i32>("max_request_bytes"),
    })
}

fn project_json(row: &tokio_postgres::Row) -> Value {
    json!({
        "id": row.get::<_, &str>("id"),
        "org": row.get::<_, &str>("org"),
        "name": row.get::<_, &str>("name"),
        "createdAt": row.get::<_, &str>("created"),
    })
}

fn revision_json(row: &tokio_postgres::Row) -> Value {
    json!({
        "revision": row.get::<_, i32>("revision"),
        "digest": row.get::<_, &str>("digest"),
        "active": row.get::<_, bool>("active"),
        "createdAt": row.get::<_, &str>("created"),
    })
}

/// A key as listed or created. `revoked` is `None` when the column is not selected.
fn key_json(
    row: &tokio_postgres::Row,
    operations: &[Operation],
    origins: &[String],
    revoked: Option<Option<String>>,
) -> Value {
    let mut key = json!({
        "id": row.get::<_, &str>("id"),
        "project": row.get::<_, &str>("project"),
        "name": row.get::<_, &str>("name"),
        "kind": row.get::<_, &str>("kind"),
        "operations": operations.iter().map(|operation| operation_name(*operation)).collect::<Vec<_>>(),
        "allowedOrigins": origins,
        "ratePerMinute": row.get::<_, Option<i32>>("rate_per_minute"),
        "createdAt": row.get::<_, &str>("created"),
    });

    if let Some(revoked) = revoked {
        key["revokedAt"] = revoked.into();
    }

    key
}
