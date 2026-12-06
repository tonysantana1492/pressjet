//! Artifacts in the durable jobs database, in the table `pressjet_artifacts` that the jobs
//! schema creates. One statement writes a key, so a reader sees the old bytes or the new ones.

use std::time::Duration;

use deadpool_postgres::Pool as Database;

use super::{ArtifactStore, StoreError, StoreFuture, Stored, stored, valid_key};

pub(crate) struct PostgresStore {
    database: Database,
}

impl PostgresStore {
    pub(crate) fn new(database: Database) -> PostgresStore {
        PostgresStore { database }
    }

    async fn client(&self, key: &str) -> Result<deadpool_postgres::Object, StoreError> {
        if !valid_key(key) {
            return Err(StoreError::Refused("invalid artifact key".into()));
        }
        self.database.get().await.map_err(unavailable)
    }
}

fn unavailable(error: impl std::fmt::Display) -> StoreError {
    StoreError::Unavailable(error.to_string())
}

impl ArtifactStore for PostgresStore {
    fn put<'a>(&'a self, key: &'a str, pdf: &'a [u8]) -> StoreFuture<'a, Stored> {
        Box::pin(async move {
            let client = self.client(key).await?;
            client
                .execute(
                    "INSERT INTO pressjet_artifacts (key, pdf) VALUES ($1, $2)
                     ON CONFLICT (key) DO UPDATE SET pdf = EXCLUDED.pdf, created_at = clock_timestamp()",
                    &[&key, &pdf],
                )
                .await
                .map_err(unavailable)?;
            Ok(stored(key, pdf))
        })
    }

    fn get<'a>(&'a self, key: &'a str) -> StoreFuture<'a, Option<Vec<u8>>> {
        Box::pin(async move {
            let client = self.client(key).await?;
            let row = client
                .query_opt("SELECT pdf FROM pressjet_artifacts WHERE key = $1", &[&key])
                .await
                .map_err(unavailable)?;
            Ok(row.map(|row| row.get(0)))
        })
    }

    fn delete<'a>(&'a self, key: &'a str) -> StoreFuture<'a, ()> {
        Box::pin(async move {
            let client = self.client(key).await?;
            client
                .execute("DELETE FROM pressjet_artifacts WHERE key = $1", &[&key])
                .await
                .map_err(unavailable)?;
            Ok(())
        })
    }

    fn download_url(&self, _key: &str, _expires_in: Duration) -> Option<String> {
        None
    }
}
