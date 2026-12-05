use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use axum::Json;
use axum::extract::{Path, Request, State};
use axum::http::{HeaderMap, StatusCode};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use super::super::{App, digest, new_id};
use super::cloud::{identifier, lock_intent};
use super::cloud_commands::{Assignment, enqueue_template};
use super::{
    Failure, Result, cloud_templates, editing_actor, idempotency_key, managing_actor, read_body,
};

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Definition {
    entry: String,
    steps: HashMap<String, Step>,
}

#[derive(Deserialize, Serialize)]
#[serde(tag = "type", rename_all = "camelCase", deny_unknown_fields)]
enum Step {
    Condition { variable: String, compare: Compare, value: Value, yes: String, no: String },
    Send { template: Template },
    Finish,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Template {
    id: String,
    version: i32,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
enum Compare {
    Equals,
    GreaterThan,
    LessThan,
}

fn invalid() -> Failure {
    Failure::invalid("invalid_workflow", Value::Null)
}

/// Check all edges and cycles, including disconnected steps.
fn check(graph: &Definition) -> Result<()> {
    if graph.steps.is_empty() || graph.steps.len() > 64 || !graph.steps.contains_key(&graph.entry) {
        return Err(invalid());
    }
    fn visit<'a>(
        key: &'a str,
        graph: &'a Definition,
        pending: &mut HashSet<&'a str>,
        checked: &mut HashSet<&'a str>,
    ) -> Result<()> {
        if checked.contains(key) {
            return Ok(());
        }
        if !identifier(key) || !pending.insert(key) {
            return Err(invalid());
        }
        if let Step::Condition { variable, compare, value, yes, no } =
            graph.steps.get(key).ok_or_else(invalid)?
        {
            if !identifier(variable)
                || (!matches!(compare, Compare::Equals) && !value.is_number())
                || value.is_object()
                || value.is_array()
            {
                return Err(invalid());
            }
            visit(yes, graph, pending, checked)?;
            visit(no, graph, pending, checked)?;
        }
        pending.remove(key);
        checked.insert(key);
        Ok(())
    }
    let mut checked = HashSet::new();
    for key in graph.steps.keys() {
        visit(key, graph, &mut HashSet::new(), &mut checked)?;
    }
    Ok(())
}

fn walk<'a>(
    graph: &'a Definition,
    variables: &Map<String, Value>,
) -> Result<(Option<&'a Template>, Vec<Value>)> {
    let mut key = graph.entry.as_str();
    let mut trace = Vec::new();
    // Definitions are immutable and checked at publication. Keep a runtime bound as well.
    for _ in 0..graph.steps.len() {
        match graph.steps.get(key).ok_or_else(invalid)? {
            Step::Condition { variable, compare, value, yes, no } => {
                let actual = variables.get(variable).ok_or_else(|| {
                    Failure::invalid("workflow_variable_missing", json!({"variable": variable}))
                })?;
                let outcome = match compare {
                    Compare::Equals => actual == value,
                    Compare::GreaterThan | Compare::LessThan => {
                        let actual = actual.as_f64().ok_or_else(|| {
                            Failure::invalid(
                                "workflow_variable_invalid",
                                json!({"variable": variable}),
                            )
                        })?;
                        let expected = value.as_f64().ok_or_else(invalid)?;
                        if matches!(compare, Compare::GreaterThan) {
                            actual > expected
                        } else {
                            actual < expected
                        }
                    }
                };
                let next = if outcome { yes } else { no };
                trace.push(
                    json!({"step": key, "type": "condition", "matched": outcome, "next": next}),
                );
                key = next;
            }
            Step::Send { template } => {
                trace.push(json!({"step": key, "type": "send", "template": template}));
                return Ok((Some(template), trace));
            }
            Step::Finish => {
                trace.push(json!({"step": key, "type": "finish"}));
                return Ok((None, trace));
            }
        }
    }
    Err(invalid())
}

pub async fn publish(
    State(app): State<Arc<App>>,
    Path(key): Path<String>,
    request: Request,
) -> Result<(StatusCode, Json<Value>)> {
    let actor = managing_actor(&app, request.headers()).await?;
    let sender = &actor.workspace;
    let (_, graph): (_, Definition) = read_body(&app, request).await?;
    if !identifier(&key) {
        return Err(invalid());
    }
    check(&graph)?;
    let mut db = app.db.get().await?;
    let tx = db.transaction().await?;
    for step in graph.steps.values() {
        if let Step::Send { template } = step {
            cloud_templates::load(&tx, &sender.project, &template.id, template.version).await?;
        }
    }
    lock_intent(&tx, "workflow", &sender.project, &key).await?;
    let version: i32 = tx.query_one(
        "SELECT COALESCE(max(version),0) + 1 FROM signing_cloud_workflows WHERE project = $1 AND workflow_key = $2",
        &[&sender.project, &key],
    ).await?.get(0);
    let graph = serde_json::to_value(graph).map_err(|_| Failure::internal())?;
    tx.execute(
        "INSERT INTO signing_cloud_workflows (project, workflow_key, version, definition) VALUES ($1,$2,$3,$4)",
        &[&sender.project, &key, &version, &graph],
    ).await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(json!({"id": key, "version": version, "definition": graph}))))
}

pub(super) async fn list(State(app): State<Arc<App>>, headers: HeaderMap) -> Result<Json<Value>> {
    let actor = editing_actor(&app, &headers).await?;
    let rows = app
        .db
        .get()
        .await?
        .query(
            "SELECT workflow_key, max(version) FROM signing_cloud_workflows WHERE project = $1
         GROUP BY workflow_key ORDER BY workflow_key LIMIT 128",
            &[&actor.workspace.project],
        )
        .await?;
    Ok(Json(json!(
        rows.iter()
            .map(|row| json!({
                "id":row.get::<_, &str>(0),"version":row.get::<_, i32>(1)
            }))
            .collect::<Vec<_>>()
    )))
}

pub async fn get(
    State(app): State<Arc<App>>,
    Path((key, version)): Path<(String, i32)>,
    headers: HeaderMap,
) -> Result<Json<Value>> {
    let actor = editing_actor(&app, &headers).await?;
    let sender = &actor.workspace;
    let row = app.db.get().await?.query_opt(
        "SELECT definition FROM signing_cloud_workflows WHERE project = $1 AND workflow_key = $2 AND version = $3",
        &[&sender.project, &key, &version],
    ).await?.ok_or_else(Failure::missing)?;
    Ok(Json(json!({"id": key, "version": version, "definition": row.get::<_, Value>(0)})))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Run {
    variables: Map<String, Value>,
    recipients: Vec<Assignment>,
}

pub async fn start(
    State(app): State<Arc<App>>,
    Path((key, version)): Path<(String, i32)>,
    request: Request,
) -> Result<(StatusCode, Json<Value>)> {
    let actor = editing_actor(&app, request.headers()).await?;
    let sender = &actor.workspace;
    let verification = actor.verification_codes;
    let intent = actor.namespace(&idempotency_key(request.headers())?);
    let (body, wire): (_, Value) = read_body(&app, request).await?;
    let input: Run = serde_json::from_slice(&body).map_err(|_| Failure::bad("invalid_json"))?;
    let sha = digest(&body);
    let mut db = app.db.get().await?;
    let tx = db.transaction().await?;
    lock_intent(&tx, "workflow-run", &sender.project, &format!("{key}:{version}:{intent}")).await?;
    if let Some(row) = tx.query_opt(
        "SELECT id, body_sha FROM signing_cloud_workflow_runs WHERE project = $1 AND workflow_key = $2
         AND version = $3 AND intent = $4",
        &[&sender.project, &key, &version, &intent],
    ).await? {
        if row.get::<_, &str>(1) != sha {
            return Err(Failure::conflict("idempotency_key_reused"));
        }
        return Ok(queued(row.get(0)));
    }
    let row = tx.query_opt(
        "SELECT definition FROM signing_cloud_workflows WHERE project = $1 AND workflow_key = $2 AND version = $3",
        &[&sender.project, &key, &version],
    ).await?.ok_or_else(Failure::missing)?;
    let graph: Definition = serde_json::from_value(row.get(0)).map_err(|_| Failure::internal())?;
    let (template, trace) = walk(&graph, &input.variables)?;
    let id = new_id()?;
    let operation = if let Some(template) = template {
        Some(
            enqueue_template(
                &app,
                sender,
                &tx,
                &format!("workflow:{id}"),
                &sha,
                (template.id.clone(), template.version),
                input.variables,
                input.recipients,
                verification,
            )
            .await?,
        )
    } else {
        None
    };
    tx.execute(
        "INSERT INTO signing_cloud_workflow_runs
            (id, project, workflow_key, version, intent, body_sha, input, trace, operation_id)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9)",
        &[&id, &sender.project, &key, &version, &intent, &sha, &wire, &json!(trace), &operation],
    )
    .await?;
    tx.commit().await?;
    Ok(queued(&id))
}

fn queued(id: &str) -> (StatusCode, Json<Value>) {
    (
        StatusCode::ACCEPTED,
        Json(json!({"runId": id, "location": format!("/cloud/v1/workflow-runs/{id}")})),
    )
}

pub async fn run_status(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Result<Json<Value>> {
    let actor = editing_actor(&app, &headers).await?;
    let sender = &actor.workspace;
    let row = app
        .db
        .get()
        .await?
        .query_opt(
            "SELECT r.trace, r.operation_id, COALESCE(o.status, 'available'), o.result
         FROM signing_cloud_workflow_runs r
         LEFT JOIN signing_cloud_operations o ON o.id = r.operation_id AND o.project = r.project
         WHERE r.id = $1 AND r.project = $2",
            &[&id, &sender.project],
        )
        .await?
        .ok_or_else(Failure::missing)?;
    Ok(Json(json!({"runId": id, "trace": row.get::<_, Value>(0),
        "operationId": row.get::<_, Option<&str>>(1), "status": row.get::<_, &str>(2),
        "result": row.get::<_, Option<Value>>(3)})))
}
