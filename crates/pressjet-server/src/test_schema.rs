//! A PostgreSQL schema of its own for each test that needs the database, so tests that run at the
//! same time never see one another's rows, and the workers of one never claim the jobs of
//! another. The schema is dropped with its guard, even when the test fails.

use std::ops::Deref;

use deadpool_postgres::{Manager, Pool as Database, Runtime};
use tokio_postgres::NoTls;

/// The connection string of the test database, `None` when `PRESSJET_TEST_DATABASE_URL` is unset
/// (the test is then skipped).
fn base() -> Option<String> {
    std::env::var("PRESSJET_TEST_DATABASE_URL").ok()
}

pub struct Schema {
    name: String,
    url: String,
}

impl Schema {
    /// Creates a schema with a name of its own; `None` when there is no test database.
    pub async fn new() -> Option<Schema> {
        let base = base()?;
        let mut random = [0_u8; 8];

        getrandom::fill(&mut random).expect("random");

        let name =
            format!("t_{}", random.iter().map(|byte| format!("{byte:02x}")).collect::<String>());
        let config: tokio_postgres::Config = base.parse().expect("PRESSJET_TEST_DATABASE_URL");
        let (client, connection) = config.connect(NoTls).await.expect("connect");

        tokio::spawn(connection);
        client.batch_execute(&format!("CREATE SCHEMA {name}")).await.expect("schema");

        let url = if base.contains("://") {
            let joiner = if base.contains('?') { '&' } else { '?' };

            format!(
                "{base}{joiner}options=-c%20search_path%3D{name}%20-c%20application_name%3D{name}"
            )
        } else {
            format!("{base} options='-c search_path={name} -c application_name={name}'")
        };

        Some(Schema { name, url })
    }

    /// The test database's connection string, scoped to this schema.
    pub fn url(&self) -> &str {
        &self.url
    }

    pub fn config(&self) -> tokio_postgres::Config {
        self.url.parse().expect("a connection string")
    }

    /// A pool of connections to this schema.
    pub fn pool(&self, size: usize) -> Database {
        Database::builder(Manager::new(self.config(), NoTls))
            .max_size(size)
            .runtime(Runtime::Tokio1)
            .build()
            .expect("database pool")
    }
}

impl Drop for Schema {
    fn drop(&mut self) {
        let Some(base) = base() else { return };
        let name = std::mem::take(&mut self.name);

        // A thread of its own, so this works whether the test's runtime is still running or not.
        let _ = std::thread::spawn(move || {
            let Ok(runtime) = tokio::runtime::Builder::new_current_thread().enable_all().build()
            else {
                return;
            };

            runtime.block_on(async {
                let Ok(config) = base.parse::<tokio_postgres::Config>() else { return };
                let Ok((client, connection)) = config.connect(NoTls).await else { return };

                tokio::spawn(connection);

                // The test's own connections go first: one left in a transaction by a failed test
                // would hold the schema's tables, and the runtime that would end it is waiting.
                if let Err(error) = client
                    .batch_execute(&format!(
                        "SELECT pg_terminate_backend(pid) FROM pg_stat_activity
                         WHERE application_name = '{name}';
                         DROP SCHEMA IF EXISTS {name} CASCADE"
                    ))
                    .await
                {
                    eprintln!("test schema {name} not dropped: {error}");
                }
            });
        })
        .join();
    }
}

/// A pool on a schema of its own, which goes with it.
pub struct Isolated {
    pool: Database,
    _schema: Schema,
}

impl Isolated {
    pub async fn new(size: usize) -> Option<Isolated> {
        let schema = Schema::new().await?;

        Some(Isolated { pool: schema.pool(size), _schema: schema })
    }
}

impl Deref for Isolated {
    type Target = Database;

    fn deref(&self) -> &Database {
        &self.pool
    }
}
