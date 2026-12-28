//! Tenancy against PostgreSQL from `PRESSJET_TEST_DATABASE_URL`; those tests are skipped when it
//! is unset, as the jobs tests are.

use axum::body::Body;
use axum::extract::Request;
use axum::http::Method;
use serde_json::{Value, json};

use super::admin::Limits;
use super::*;
use crate::keys::{KeySource, digest};
use crate::test_schema::Schema;

const TEMPLATE: &str = r#"{"v":1,"root":["document",["page",["text","Hello"]]]}"#;

fn random() -> String {
    let mut random = [0u8; 8];

    getrandom::fill(&mut random).expect("random");
    random.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// A tenancy on a schema of its own, which is dropped with it.
struct Fixture {
    tenancy: Arc<Tenancy>,
    schema: Schema,
}

impl std::ops::Deref for Fixture {
    type Target = Arc<Tenancy>;

    fn deref(&self) -> &Arc<Tenancy> {
        &self.tenancy
    }
}

impl Fixture {
    /// Another replica: a tenancy of its own on the same database.
    async fn replica(&self) -> Arc<Tenancy> {
        start(self.schema.url()).await
    }
}

/// A tenancy as a server opens it. A machine so busy that connecting takes longer than the
/// pool's limit gets a few more tries, as an orchestrator restarting the server would give it.
async fn start(url: &str) -> Arc<Tenancy> {
    let mut tries = 0;

    loop {
        match Tenancy::open(url).await {
            Ok(tenancy) => return tenancy,
            Err(error) if tries < 4 => {
                tries += 1;
                eprintln!("tenancy not opened ({error}); trying again");
                tokio::time::sleep(Duration::from_millis(500)).await;
            }
            Err(error) => panic!("the tenancy schema: {error}"),
        }
    }
}

async fn open() -> Option<Fixture> {
    let schema = Schema::new().await?;
    let tenancy = start(schema.url()).await;

    Some(Fixture { tenancy, schema })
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
    let Some(fixture) = open().await else { return };
    let (first, second) = (fixture.tenancy.clone(), fixture.replica().await);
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
    assert!(tenancy.check_room(&key, 1, 0).is_err());

    let usage = format!("/projects/{}/usage", tenant.project);
    let (status, report) = admin(&tenancy, Method::GET, &usage, Value::Null).await;

    assert_eq!(status, 200);
    assert_eq!(report["totals"], json!({ "operations": 5, "pages": 10, "bytes": 500 }));
    assert_eq!(report["days"][0]["byOperation"]["template-render"]["operations"], 5);

    // A replica that loads the key afterwards counts what the first one wrote.
    let restarted = tenancy.replica().await;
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

fn secret_of(kind: Kind) -> String {
    crate::keys::new_secret(kind).expect("a secret")
}

fn loads(tenancy: &Tenancy) -> u64 {
    tenancy.loads.load(std::sync::atomic::Ordering::Relaxed)
}

#[tokio::test]
async fn a_bearer_of_the_wrong_shape_asks_the_database_nothing() {
    let Some(tenancy) = open().await else { return };
    let source = KeySource::Database(tenancy.clone());

    for bearer in
        ["", "x", "pj_sk_short", "pj_sk_", &"y".repeat(5000), &format!("pj_sk_{}", "!".repeat(43))]
    {
        assert!(source.find(bearer).await.expect("an answer").is_none(), "{bearer}");
    }

    assert_eq!(loads(&tenancy), 0);
    assert!(tenancy.unknown.lock().unwrap().is_empty());

    // One of the right shape is asked, and remembered as unknown for a moment.
    let unknown = secret_of(Kind::Secret);

    assert!(source.find(&unknown).await.expect("an answer").is_none());
    assert!(source.find(&unknown).await.expect("an answer").is_none());
    assert_eq!(loads(&tenancy), 1);
}

#[tokio::test]
async fn unknown_secrets_are_remembered_in_a_small_cache_that_never_displaces_valid_keys() {
    let Some(tenancy) = open().await else { return };
    let tenant = tenant(&tenancy, json!({})).await;
    let source = KeySource::Database(tenancy.clone());

    assert!(source.find(&tenant.secret).await.expect("an answer").is_some());

    for _ in 0..MAXIMUM_UNKNOWN + 100 {
        assert!(source.find(&secret_of(Kind::Secret)).await.expect("an answer").is_none());
    }

    assert!(tenancy.unknown.lock().unwrap().len() <= MAXIMUM_UNKNOWN);

    let before = loads(&tenancy);

    assert!(source.find(&tenant.secret).await.expect("an answer").is_some());
    assert_eq!(loads(&tenancy), before, "the valid key was still cached");
}

#[tokio::test]
async fn a_cold_key_asked_by_many_at_once_is_read_once() {
    let Some(tenancy) = open().await else { return };
    let tenant = tenant(&tenancy, json!({})).await;
    let digest = digest(&tenant.secret);
    let asks = (0..40).map(|_| {
        let tenancy = tenancy.tenancy.clone();

        tokio::spawn(async move { tenancy.key(&digest).await })
    });

    for ask in asks.collect::<Vec<_>>() {
        assert!(ask.await.expect("task").expect("an answer").is_some());
    }

    assert_eq!(loads(&tenancy), 1);
    assert!(tenancy.flights.lock().unwrap().is_empty(), "nothing is left in flight");

    // The same for a secret that is not a key.
    let unknown = digest_of(&secret_of(Kind::Secret));
    let asks = (0..40).map(|_| {
        let tenancy = tenancy.tenancy.clone();

        tokio::spawn(async move { tenancy.key(&unknown).await })
    });

    for ask in asks.collect::<Vec<_>>() {
        assert!(ask.await.expect("task").expect("an answer").is_none());
    }

    assert_eq!(loads(&tenancy), 2);
}

fn digest_of(secret: &str) -> crate::keys::Digest32 {
    digest(secret)
}

#[tokio::test]
async fn lookups_that_miss_the_cache_are_limited_and_answer_busy() {
    let Some(tenancy) = open().await else { return };
    let tenant = tenant(&tenancy, json!({})).await;
    let source = KeySource::Database(tenancy.clone());

    assert!(source.find(&tenant.secret).await.expect("an answer").is_some());

    // Every lookup is taken: a miss answers 503 within a moment, and the cached key still works.
    let held = tenancy.lookups.acquire_many(CONCURRENT_LOOKUPS as u32).await.expect("permits");
    let started = Instant::now();
    let refused = source.find(&secret_of(Kind::Secret)).await.expect_err("busy");

    assert_eq!((refused.status, refused.code), (503, "server_busy"));
    assert!(started.elapsed() < Duration::from_secs(2), "{:?}", started.elapsed());
    assert!(source.find(&tenant.secret).await.expect("cached").is_some());
    assert_eq!(
        tenancy.template("a-project", "a-template").await.err().map(|e| e.status),
        Some(503)
    );
    drop(held);
    assert!(source.find(&secret_of(Kind::Secret)).await.expect("an answer").is_none());
}

#[tokio::test]
async fn waiting_for_a_connection_is_bounded() {
    let Some(tenancy) = open().await else { return };

    assert_eq!(tenancy.database.timeouts().wait, Some(POOL_WAIT));
    assert!(tenancy.database.timeouts().create.is_some());
    assert!(tenancy.database.timeouts().recycle.is_some());

    let mut held = Vec::new();

    for _ in 0..POOL_SIZE {
        held.push(tenancy.database.get().await.expect("a connection"));
    }

    let started = Instant::now();
    let refused = tenancy.projects_with("org", "project").await.expect_err("busy");

    assert_eq!((refused.status, refused.code), (503, "server_busy"));
    assert!(started.elapsed() < Duration::from_secs(6), "{:?}", started.elapsed());
}

#[tokio::test]
async fn a_publishable_row_never_signs_or_renders_stored_templates() {
    let Some(tenancy) = open().await else { return };
    let tenant = tenant(&tenancy, json!({})).await;
    let secret = secret_of(Kind::Publishable);
    let client = tenancy.database.get().await.expect("client");

    // As if written by hand, not through the admin API that refuses it.
    client
        .execute(
            "INSERT INTO pressjet_api_keys (id, project, hash, kind, operations, allowed_origins)
             VALUES ($1, $2, $3, 'publishable', $4, '{https://app.example.com}')",
            &[
                &format!("key_{}", random()),
                &tenant.project,
                &digest(&secret).as_slice(),
                &vec!["generate", "sign", "signing", "template-render"],
            ],
        )
        .await
        .expect("a key row");
    drop(client);

    let key = KeySource::Database(tenancy.clone()).find(&secret).await.unwrap().expect("the key");

    assert!(key.allows(Operation::Generate));
    assert!(
        !key.allows(Operation::Sign)
            && !key.allows(Operation::Signing)
            && !key.allows(Operation::TemplateRender)
    );
}

#[tokio::test]
async fn a_publishable_key_gets_a_rate_limit_unless_one_is_chosen() {
    let Some(tenancy) = open().await else { return };
    let tenant = tenant(&tenancy, json!({})).await;
    let body = |extra: Value| {
        let mut body = json!({ "project": tenant.project, "kind": "publishable",
                               "allowedOrigins": ["https://app.example.com"] });

        body.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        body
    };
    let (status, plain) = admin(&tenancy, Method::POST, "/keys", body(json!({}))).await;
    let (_, chosen) =
        admin(&tenancy, Method::POST, "/keys", body(json!({ "ratePerMinute": 30 }))).await;
    let (_, secret) =
        admin(&tenancy, Method::POST, "/keys", json!({ "project": tenant.project })).await;

    assert_eq!(status, 201, "{plain}");
    assert_eq!(plain["ratePerMinute"], 120);
    assert_eq!(chosen["ratePerMinute"], 30);
    assert_eq!(secret["ratePerMinute"], Value::Null);
}

#[tokio::test]
async fn a_template_id_of_the_wrong_shape_asks_nothing_and_a_missing_one_is_remembered() {
    let Some(tenancy) = open().await else { return };

    for id in ["", "Upper", "a b", "../x", &"a".repeat(65), "-x"] {
        assert!(tenancy.template("project", id).await.expect("an answer").is_none(), "{id}");
    }

    assert!(tenancy.templates.lock().unwrap().missing.is_empty());
    assert!(tenancy.template("project", "letter").await.expect("an answer").is_none());
    assert_eq!(tenancy.templates.lock().unwrap().missing.len(), 1);

    // A flood of other missing ones stays within its own bound.
    for number in 0..MAXIMUM_MISSING_TEMPLATES + 10 {
        tenancy.template("project", &format!("t{number}")).await.expect("an answer");
    }

    assert!(tenancy.templates.lock().unwrap().missing.len() <= MAXIMUM_MISSING_TEMPLATES);
}

#[test]
fn a_full_template_cache_drops_the_oldest_and_keeps_the_rest() {
    let entry = Arc::new(Entry::from_bytes(TEMPLATE.as_bytes().to_vec()).expect("a template"));
    let mut cache = TemplateCache::default();
    let start = Instant::now();

    for number in 0..MAXIMUM_CACHED_TEMPLATES {
        let name = ("project".to_owned(), format!("t{number}"));

        cache.make_room(entry.size());
        cache.bytes += entry.size();
        cache.entries.insert(name, (start + Duration::from_micros(number as u64), entry.clone()));
    }

    cache.make_room(entry.size());

    assert_eq!(
        cache.entries.len(),
        MAXIMUM_CACHED_TEMPLATES - 1,
        "one made room, none was cleared"
    );
    assert!(!cache.entries.contains_key(&("project".to_owned(), "t0".to_owned())), "the oldest");
    assert!(cache.entries.contains_key(&("project".to_owned(), "t1".to_owned())));
    assert_eq!(cache.bytes, cache.entries.len() * entry.size());
}

#[tokio::test]
async fn usage_older_than_the_retention_is_removed() {
    // The periodic writer prunes on its first tick. Give this test sole
    // ownership of pruning so that tick cannot remove the fixture first.
    let Some(schema) = Schema::new().await else { return };
    let tenancy = Tenancy::connect(schema.url()).await.expect("connect");
    let tenant = tenant(&tenancy, json!({})).await;
    let client = tenancy.database.get().await.expect("client");

    client
        .execute(
            "INSERT INTO pressjet_usage (project, day, operation, operations)
             SELECT $1, (now() AT TIME ZONE 'UTC')::date - age_days, 'generate', total
             FROM (VALUES (401, 1), (399, 2), (0, 3)) AS usage_rows(age_days, total)",
            &[&tenant.project],
        )
        .await
        .expect("usage");
    drop(client);

    assert_eq!(tenancy.prune_usage().await.expect("pruned"), 1);
    assert_eq!(tenancy.prune_usage().await.expect("already pruned"), 0);
    let client = tenancy.database.get().await.expect("client");
    let kept = client
        .query(
            "SELECT operations FROM pressjet_usage WHERE project = $1 ORDER BY day",
            &[&tenant.project],
        )
        .await
        .expect("remaining usage");
    assert_eq!(kept.iter().map(|row| row.get::<_, i64>(0)).collect::<Vec<_>>(), [2, 3]);
}

#[tokio::test]
async fn a_row_that_breaks_a_constraint_is_a_conflict_not_an_outage() {
    let Some(tenancy) = open().await else { return };
    let client = tenancy.database.get().await.expect("client");
    let plan = format!("plan-{}", random());
    let insert = "INSERT INTO pressjet_plans (id, retention_days, max_templates, max_request_bytes)
                  VALUES ($1, $2, 1, 1)";

    client.execute(insert, &[&plan, &0_i32]).await.expect("a plan");

    let duplicate = client.execute(insert, &[&plan, &0_i32]).await.expect_err("a duplicate");
    let negative =
        client.execute(insert, &[&format!("{plan}x"), &-1_i32]).await.expect_err("check");
    let orphan = client
        .execute(
            "INSERT INTO pressjet_orgs (id, name, plan) VALUES ('o', 'n', 'no-such-plan')",
            &[],
        )
        .await
        .expect_err("a reference");

    assert_eq!(admin::mapped(duplicate).status, 409);
    assert_eq!(admin::mapped(orphan).status, 409);
    assert_eq!(admin::mapped(negative).status, 422);
}

#[tokio::test]
async fn revisions_activated_at_the_same_time_never_hit_the_unique_index() {
    let Some(tenancy) = open().await else { return };
    let tenant = tenant(&tenancy, json!({})).await;
    let letter = format!("/projects/{}/templates/letter", tenant.project);

    for _ in 0..4 {
        assert_eq!(send(&tenancy, Method::PUT, &letter, TEMPLATE).await.0, 201);
    }

    let activations = (1..=4).cycle().take(6).map(|revision| {
        let tenancy = tenancy.tenancy.clone();
        let path = format!("{letter}/activate");

        tokio::spawn(async move {
            admin(&tenancy, Method::POST, &path, json!({ "revision": revision })).await.0
        })
    });

    for activation in activations.collect::<Vec<_>>() {
        assert_eq!(activation.await.expect("task"), 200);
    }

    let client = tenancy.database.get().await.expect("client");
    let active: i64 = client
        .query_one(
            "SELECT count(*) FROM pressjet_templates WHERE project = $1 AND active",
            &[&tenant.project],
        )
        .await
        .expect("count")
        .get(0);

    assert_eq!(active, 1);
}

#[tokio::test]
async fn a_pending_job_is_held_against_the_month_until_it_settles() {
    let Some(tenancy) = open().await else { return };
    let tenant = tenant(&tenancy, json!({ "monthlyOperations": 3 })).await;
    let key = KeySource::Database(tenancy.clone()).find(&tenant.secret).await.unwrap().unwrap();

    // Two operations used, one left: one more fits when nothing waits, and none when one does.
    for _ in 0..2 {
        tenancy.reserve(&key).unwrap().unwrap().commit(Operation::Generate, 1, 1);
    }

    assert!(tenancy.check_room(&key, 1, 0).is_ok());
    assert!(tenancy.check_room(&key, 1, 1).is_err(), "a queued job takes the last one");
    assert!(tenancy.check_room(&key, 2, 0).is_err(), "a batch of two does not fit");

    // The queued job succeeds: it is counted, and no longer waiting. One counts once.
    tenancy.record_job(&tenant.project, Operation::TemplateRender, 1, 1);

    assert!(tenancy.check_room(&key, 1, 0).is_err(), "all three are used");
    assert!(tenancy.check_room(&key, 0, 0).is_ok());
}

#[test]
fn only_a_post_to_templates_preview_is_a_preview() {
    use super::admin::preview_route;

    let path = "/admin/v1/projects/prj_1/templates/preview";

    assert_eq!(preview_route(&Method::POST, path), Some("prj_1"));
    // The same path with another method reads or stores a template whose id is `preview`.
    assert_eq!(preview_route(&Method::GET, path), None);
    assert_eq!(preview_route(&Method::PUT, path), None);
    assert_eq!(preview_route(&Method::POST, "/admin/v1/projects/prj_1/templates/other"), None);
    assert_eq!(preview_route(&Method::POST, "/admin/v1/projects//templates/preview"), None);
    assert_eq!(preview_route(&Method::POST, "/admin/v1/projects/a/b/templates/preview"), None);
    assert_eq!(preview_route(&Method::POST, "/admin/v1/projects/prj_1/templates/preview/x"), None);
}

#[tokio::test]
async fn a_preview_reads_the_plans_request_size_and_needs_a_project() {
    let Some(tenancy) = open().await else { return };
    let tenant = tenant(&tenancy, json!({ "maxRequestBytes": 4096 })).await;

    assert_eq!(tenancy.preview_limit(&tenant.project).await.unwrap(), 4096);
    assert_eq!(tenancy.preview_limit("prj_none").await.unwrap_err().status, 404);

    // A preview is not an admin route of the tenancy itself: it stores nothing and counts nothing.
    let (status, _) = send(
        &tenancy,
        Method::POST,
        &format!("/projects/{}/templates/preview", tenant.project),
        "{}",
    )
    .await;

    assert_eq!(status, 405);
    assert_eq!(
        admin(
            &tenancy,
            Method::GET,
            &format!("/projects/{}/templates", tenant.project),
            Value::Null
        )
        .await
        .1["templates"],
        json!([])
    );
}
