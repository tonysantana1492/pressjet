//! Optional per-organization plan limits on Cloud envelope creation.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;

use deadpool_postgres::{GenericClient, Transaction};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio_postgres::Row;

use super::{Project, billing, optional};

const FILE: &str = "PRESSJET_CLOUD_PLANS_FILE";
const MAX_BYTES: u64 = 512 * 1024;

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Plans {
    plans: BTreeMap<String, Plan>,
    organizations: BTreeMap<String, String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Plan {
    monthly_documents: i64,
}

impl Plans {
    pub fn read<'a>(grants: impl Iterator<Item = &'a Project>) -> Result<Self, String> {
        let Some(path) = optional(FILE)? else { return Ok(Self::default()) };
        let invalid = || format!("Invalid {FILE}");
        let file = std::fs::File::open(path).map_err(|_| invalid())?;
        let mut bytes = Vec::new();
        file.take(MAX_BYTES + 1).read_to_end(&mut bytes).map_err(|_| invalid())?;
        if bytes.len() as u64 > MAX_BYTES {
            return Err(invalid());
        }
        let settings: Self = serde_json::from_slice(&bytes).map_err(|_| invalid())?;
        let organizations: BTreeSet<_> = grants.map(billing::organization).collect();
        if settings.plans.iter().any(|(id, plan)| {
            id.is_empty()
                || id.len() > 64
                || !id.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
                || !(0..=1_000_000_000).contains(&plan.monthly_documents)
        }) || settings.organizations.iter().any(|(org, plan)| {
            !organizations.contains(org.as_str()) || !settings.plans.contains_key(plan)
        }) {
            return Err(invalid());
        }
        Ok(settings)
    }

    fn plan(&self, organization: &str) -> Option<(&str, i64)> {
        let id = self.organizations.get(organization)?;
        Some((id, self.plans[id].monthly_documents))
    }

    pub async fn summary(
        &self,
        db: &impl GenericClient,
        organization: &str,
    ) -> Result<Option<Value>, tokio_postgres::Error> {
        let Some((plan, limit)) = self.plan(organization) else { return Ok(None) };
        let row = db.query_one(
            "WITH month AS (SELECT date_trunc('month', statement_timestamp() AT TIME ZONE 'UTC') AS starts)
             SELECT COALESCE(sum(document_count),0), to_char(starts + interval '1 month','YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"')
             FROM month LEFT JOIN signing_cloud_usage u ON u.organization_id = $1
                 AND u.occurred_at >= starts AT TIME ZONE 'UTC'
                 AND u.occurred_at < (starts + interval '1 month') AT TIME ZONE 'UTC'
             GROUP BY starts",
            &[&organization],
        ).await?;
        Ok(Some(view(plan, limit, &row)))
    }

    /// Records usage in the envelope transaction. A denied send rolls back the envelope and deliveries.
    pub async fn record(
        &self,
        tx: &Transaction<'_>,
        project: &Project,
        envelope: &str,
        documents: i32,
    ) -> Result<Option<Value>, tokio_postgres::Error> {
        let organization = billing::organization(project);
        let Some((plan, limit)) = self.plan(organization) else {
            tx.execute(
                "INSERT INTO signing_cloud_usage (envelope_id, workspace_id, organization_id, document_count)
                 VALUES ($1,$2,$3,$4)",
                &[&envelope, &project.project, &organization, &documents],
            ).await?;
            return Ok(None);
        };
        tx.query_one(
            "SELECT pg_advisory_xact_lock(hashtextextended($1, 4170284))",
            &[&organization],
        )
        .await?;
        let row = tx.query_one(
            "WITH month AS (
                 SELECT statement_timestamp() AS occurred,
                        date_trunc('month', statement_timestamp() AT TIME ZONE 'UTC') AS starts
             ), current AS (
                 SELECT COALESCE(sum(document_count),0) AS documents, occurred, starts
                 FROM month LEFT JOIN signing_cloud_usage u ON u.organization_id = $3
                     AND u.occurred_at >= starts AT TIME ZONE 'UTC'
                     AND u.occurred_at < (starts + interval '1 month') AT TIME ZONE 'UTC'
                 GROUP BY occurred, starts
             ), recorded AS (
                 INSERT INTO signing_cloud_usage (envelope_id, workspace_id, organization_id, document_count, occurred_at)
                 SELECT $1,$2,$3,$4::int,occurred FROM current WHERE documents + $4::int <= $5
                 RETURNING envelope_id
             )
             SELECT documents, to_char(starts + interval '1 month','YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"'),
                    EXISTS(SELECT 1 FROM recorded)
             FROM current",
            &[&envelope, &project.project, &organization, &documents, &limit],
        ).await?;
        Ok((!row.get::<_, bool>(2)).then(|| view(plan, limit, &row)))
    }
}

fn view(plan: &str, limit: i64, row: &Row) -> Value {
    let used: i64 = row.get(0);
    json!({"id": plan, "monthlyDocuments": limit, "documentsSent": used,
           "remainingDocuments": (limit - used).max(0), "resetsAt": row.get::<_, &str>(1)})
}
