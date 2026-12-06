//! Tenancy against PostgreSQL from `PRESSJET_TEST_DATABASE_URL`; those tests are skipped when it
//! is unset, as the jobs tests are.

use axum::body::Body;
use axum::extract::Request;
use axum::http::Method;
use serde_json::{Value, json};

use super::admin::Limits;
use super::*;
use crate::keys::{KeySource, digest};

const TEMPLATE: &str = r#"{"v":1,"root":["document",["page",["text","Hello"]]]}"#;

fn random() -> String {
    let mut random = [0u8; 8];

    getrandom::fill(&mut random).expect("random");
    random.iter().map(|byte| format!("{byte:02x}")).collect()
}

async fn open() -> Option<Arc<Tenancy>> {
    let url = std::env::var("PRESSJET_TEST_DATABASE_URL").ok()?;

    Some(Tenancy::open(&url).await.expect("the tenancy schema"))
}

/// An admin request with a JSON (or no) body: the status and the answer, or the refusal as one.
async fn send(tenancy: &Tenancy, method: Method, path: &str, body: &str) -> (u16, Value) {
    let limits = Limits { body_timeout: Duration::from_secs(5), maximum_bytes: 1 << 24 };
    let request = Request::builder()
        .method(method)
        .uri(format!("/admin/v1{path}"))
        .header("content-type", "application/json")
        .body(Body::from(body.to_owned()))
        .expect("a request");

    match tenancy.admin(request, &limits).await {
        Ok((status, body, _)) => (status.as_u16(), body.unwrap_or(Value::Null)),
        Err(failure) => {
            (failure.status, json!({ "code": failure.code, "detail": failure.detail.as_deref() }))
        }
    }
}

async fn admin(tenancy: &Tenancy, method: Method, path: &str, body: Value) -> (u16, Value) {
    let text = if body.is_null() { String::new() } else { body.to_string() };

    send(tenancy, method, path, &text).await
}

struct Tenant {
    org: String,
    project: String,
    key: String,
    secret: String,
}

/// An organization on a new plan, with one project and one secret key.
async fn tenant(tenancy: &Tenancy, plan: Value) -> Tenant {
    let plan_id = format!("plan-{}", random());
    let (status, _) = admin(tenancy, Method::PUT, &format!("/plans/{plan_id}"), plan).await;
    assert_eq!(status, 200);
    let (_, org) =
        admin(tenancy, Method::POST, "/orgs", json!({ "name": "Test", "plan": plan_id })).await;
    let org = org["id"].as_str().expect("org").to_owned();
    let (_, project) =
        admin(tenancy, Method::POST, "/projects", json!({ "org": org, "name": "P" })).await;
    let project = project["id"].as_str().expect("project").to_owned();
    let (status, key) = admin(tenancy, Method::POST, "/keys", json!({ "project": project })).await;
    assert_eq!(status, 201, "{key}");

    Tenant {
        org,
        project,
        key: key["id"].as_str().expect("key").to_owned(),
        secret: key["secret"].as_str().expect("secret").to_owned(),
    }
}

#[test]
fn the_database_must_be_local() {
    assert!(database_config("host=127.0.0.1 user=pressjet dbname=x").is_ok());
    assert!(database_config("host=/var/run/postgresql user=pressjet dbname=x").is_ok());
    assert!(database_config("host=db.example.com user=pressjet dbname=x").is_err());
    assert!(database_config("host=10.0.0.5 user=pressjet dbname=x").is_err());
    assert!(database_config("host=127.0.0.1,db.example.com user=p").is_err());
    assert!(database_config("dbname=x").is_err());
    assert!(database_config("not a connection string =").is_err());
}

#[tokio::test]
async fn a_key_is_found_by_its_digest_only_and_stops_when_revoked() {
    let Some(tenancy) = open().await else { return };
    let tenant = tenant(&tenancy, json!({})).await;
    let source = KeySource::Database(tenancy.clone());
    let key = source.find(&tenant.secret).await.expect("a lookup").expect("the key");

    assert_eq!(key.id, tenant.project, "a key is filed under its project");
    assert_eq!(key.rate_bucket(), tenant.key, "and limited under its own id");
    assert!(tenant.secret.starts_with("pj_sk_") && key.kind == Kind::Secret);
    assert!(key.allows(Operation::Generate) && !key.allows(Operation::Sign));
    assert!(source.find(&format!("{}x", tenant.secret)).await.expect("a lookup").is_none());
    assert!(
        source.find(&tenant.secret.replace("pj_sk_", "pj_pk_")).await.expect("a lookup").is_none()
    );
    assert!(source.find_digest(&digest(&tenant.secret)).await.expect("a lookup").is_some());

    // The row holds a hash, never the secret.
    let client = tenancy.database.get().await.expect("client");
    let row = client
        .query_one("SELECT hash FROM pressjet_api_keys WHERE id = $1", &[&tenant.key])
        .await
        .expect("the key row");

    assert_eq!(row.get::<_, Vec<u8>>("hash"), digest(&tenant.secret).to_vec());
    drop(client);

    let path = format!("/keys/{}", tenant.key);

    assert_eq!(admin(&tenancy, Method::DELETE, &path, Value::Null).await.0, 204);
    assert!(source.find(&tenant.secret).await.expect("a lookup").is_none(), "revoked at once");
    assert_eq!(admin(&tenancy, Method::DELETE, "/keys/key_none", Value::Null).await.0, 404);
}

#[tokio::test]
async fn another_replica_stops_trusting_a_revoked_key_within_the_cache_time() {
    let (Some(first), Some(second)) = (open().await, open().await) else { return };
    let tenant = tenant(&first, json!({})).await;
    let other = KeySource::Database(second.clone());

    assert!(other.find(&tenant.secret).await.expect("a lookup").is_some(), "cached by the second");
    admin(&first, Method::DELETE, &format!("/keys/{}", tenant.key), Value::Null).await;
    assert!(other.find(&tenant.secret).await.expect("a lookup").is_some(), "still cached");

    // The cache lasts five seconds: the entry is aged instead of waiting.
    second.keys.lock().expect("cache").values_mut().for_each(|cached| {
        cached.at -= CACHE_TTL + Duration::from_millis(1);
    });

    assert!(other.find(&tenant.secret).await.expect("a lookup").is_none());
}

#[tokio::test]
async fn the_sixth_operation_of_five_is_refused_and_usage_is_written() {
    let Some(tenancy) = open().await else { return };
    let tenant = tenant(&tenancy, json!({ "monthlyOperations": 5 })).await;
    let key = KeySource::Database(tenancy.clone()).find(&tenant.secret).await.unwrap().unwrap();

    // A render that fails holds an operation and gives it back.
    drop(tenancy.reserve(&key).expect("room"));

    for _ in 0..5 {
        let quota = tenancy.reserve(&key).expect("room").expect("a tenant key");

        quota.commit(Operation::TemplateRender, 2, 100);
    }

    let refusal = tenancy.reserve(&key).err().expect("the limit");

    assert_eq!((refusal.status, refusal.code), (429, "quota_exceeded"));

    let quota = refusal.quota.expect("the limit is named");

    assert_eq!((quota.limit, quota.used), (5, 5));
    assert!(quota.resets_at.ends_with("-01T00:00:00Z"), "{}", quota.resets_at);
    assert!(tenancy.check_room(&key, 1).is_err());

    let usage = format!("/projects/{}/usage", tenant.project);
    let (status, report) = admin(&tenancy, Method::GET, &usage, Value::Null).await;

    assert_eq!(status, 200);
    assert_eq!(report["totals"], json!({ "operations": 5, "pages": 10, "bytes": 500 }));
    assert_eq!(report["days"][0]["byOperation"]["template-render"]["operations"], 5);

    // A replica that loads the key afterwards counts what the first one wrote.
    let restarted = open().await.expect("a second replica");
    let again = KeySource::Database(restarted.clone()).find(&tenant.secret).await.unwrap().unwrap();

    assert!(restarted.reserve(&again).is_err(), "usage survives a restart");

    // A job that succeeds counts for its project.
    tenancy.record_job(&tenant.project, Operation::TemplateRender, 1, 10);
    tenancy.flush().await.expect("written");

    let (_, report) = admin(&tenancy, Method::GET, &usage, Value::Null).await;

    assert_eq!(report["totals"]["operations"], 6);
}

#[tokio::test]
async fn projects_see_only_their_own_templates_and_revisions_activate_explicitly() {
    let Some(tenancy) = open().await else { return };
    let alpha = tenant(&tenancy, json!({})).await.project;
    let beta = tenant(&tenancy, json!({})).await.project;
    let letter = format!("/projects/{alpha}/templates/letter");

    let (status, stored) = send(&tenancy, Method::PUT, &letter, TEMPLATE).await;

    assert_eq!(status, 201);
    assert_eq!(stored["active"], false);
    assert!(tenancy.template(&alpha, "letter").await.unwrap().is_none(), "not active yet");

    let (status, _) =
        admin(&tenancy, Method::POST, &format!("{letter}/activate"), Value::Null).await;

    assert_eq!(status, 200);
    assert_eq!(tenancy.template(&alpha, "letter").await.unwrap().expect("active").text(), TEMPLATE);
    assert!(tenancy.template(&beta, "letter").await.unwrap().is_none(), "project B has none");

    // An invalid revision is refused and the active one keeps answering.
    let (status, refused) =
        send(&tenancy, Method::PUT, &format!("{letter}?activate=true"), r#"{"v":1,"root":["x"]}"#)
            .await;

    assert_eq!((status, refused["code"].as_str()), (422, Some("invalid_template")));
    assert_eq!(send(&tenancy, Method::PUT, &letter, "not json").await.0, 422);
    assert_eq!(tenancy.template(&alpha, "letter").await.unwrap().unwrap().text(), TEMPLATE);

    let other = TEMPLATE.replace("Hello", "Hi");

    send(&tenancy, Method::PUT, &format!("{letter}?activate=true"), &other).await;
    assert_eq!(tenancy.template(&alpha, "letter").await.unwrap().unwrap().text(), other);

    let (_, listing) = admin(&tenancy, Method::GET, &letter, Value::Null).await;
    let revisions = listing["revisions"].as_array().unwrap();

    assert_eq!(revisions.len(), 2);
    assert_eq!(
        (revisions[0]["revision"].clone(), revisions[0]["active"].clone()),
        (json!(2), json!(true))
    );
}

#[tokio::test]
async fn admin_input_is_bounded_and_checked() {
    let Some(tenancy) = open().await else { return };
    let tenant = tenant(&tenancy, json!({ "maxTemplates": 1 })).await;
    let (org, project) = (&tenant.org, &tenant.project);

    for (method, path, body, status) in [
        (Method::POST, "/orgs", json!({ "name": "x".repeat(121) }), 400),
        (Method::POST, "/orgs", json!({ "name": "" }), 400),
        (Method::POST, "/orgs", json!({ "name": "ok", "plan": "no-such-plan" }), 404),
        (Method::POST, "/orgs", json!({ "name": "ok", "surprise": 1 }), 400),
        (Method::POST, "/projects", json!({ "org": "org_none", "name": "p" }), 404),
        (Method::POST, "/keys", json!({ "project": project, "kind": "publishable" }), 400),
        (Method::POST, "/keys", json!({ "project": project, "operations": ["nope"] }), 400),
        (Method::POST, "/keys", json!({ "project": project, "ratePerMinute": 0 }), 400),
        (Method::POST, "/keys", json!({ "project": "prj_none" }), 404),
        (Method::PUT, "/plans/Bad_Id", json!({}), 400),
        (Method::PUT, "/plans/p", json!({ "maxRequestBytes": 1 }), 400),
        (Method::PUT, &format!("/orgs/{org}/plan"), json!({ "plan": "no-such-plan" }), 404),
        (Method::GET, "/orgs?limit=0", Value::Null, 400),
        (Method::GET, "/orgs?limit=201", Value::Null, 400),
        (Method::GET, "/orgs?other=1", Value::Null, 400),
        (Method::GET, "/keys", Value::Null, 400),
        (Method::DELETE, "/orgs", Value::Null, 405),
        (Method::GET, "/nothing", Value::Null, 404),
        (
            Method::GET,
            &format!("/projects/{project}/usage?from=2026-01-01&to=2027-12-31"),
            Value::Null,
            400,
        ),
        (
            Method::GET,
            &format!("/projects/{project}/usage?from=2026-12-31&to=2026-01-01"),
            Value::Null,
            400,
        ),
        (Method::GET, "/orgs?limit=1", Value::Null, 200),
    ] {
        let (actual, answer) = admin(&tenancy, method.clone(), path, body).await;

        assert_eq!(actual, status, "{method} {path}: {answer}");
    }

    // A plan of one template does not hold two.
    for (id, expected) in [("one", 201), ("two", 422)] {
        let path = format!("/projects/{project}/templates/{id}");

        assert_eq!(send(&tenancy, Method::PUT, &path, TEMPLATE).await.0, expected, "{id}");
    }
}

#[tokio::test]
async fn a_plan_limits_the_request_size_of_its_keys() {
    let Some(tenancy) = open().await else { return };
    let tenant = tenant(&tenancy, json!({ "maxRequestBytes": 4096 })).await;
    let key = KeySource::Database(tenancy.clone()).find(&tenant.secret).await.unwrap().unwrap();

    assert_eq!(key.tenant.as_ref().unwrap().max_request_bytes, 4096);
}
