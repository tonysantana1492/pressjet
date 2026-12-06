# Databases for the Signing API

The [Signing API](../signing-library.md) runs multi-signer agreements without storing them.
Each call returns the agreement's new state, sealed so that a changed copy is refused, and the
effects to perform (invitations, completion notices). Your application stores the state in its
own database, next to its own data, and sends the notices however it likes.

PressJet ships no database adapter because none is needed: any database that can save a JSON
value under a key with a version check works. We run the complete flow against real databases in
CI so you can copy a tested schema.

| Database | What we provide | Where |
| --- | --- | --- |
| PostgreSQL | Schema and statements with a `jsonb` envelope and a version check, tested on PostgreSQL 18 | [PostgreSQL recipe](../signing-library.md#postgresql) |
| MySQL | Schema and statements with a JSON column and a version check, tested on MySQL 9 | [MySQL recipe](../signing-library.md#mysql) |
| MongoDB | Collection layout and compare-and-swap updates, tested on MongoDB 8 | [MongoDB recipe](../signing-library.md#mongodb) |
| SQLite | A complete runnable app with signer pages | [Example app](../../examples/signing/own-database) |
| Anything else | The four-rule storage contract | [The storage contract](../signing-library.md#the-storage-contract) |

## What your database does

1. Save the returned envelope under its ID, only if the stored version is the one you loaded.
2. Append the returned events in the same transaction (recommended, for an offline-verifiable
   history).
3. Perform the returned effects after saving.
4. Keep the PDF to sign, drawn signature images, the sealed PDF and the evidence by hash.

The [concurrency section](../signing-library.md#concurrency) explains what the version check
prevents, and the [recipe checker](../../scripts/check-signing-recipes.py) shows how the recipes
are tested, including a replayed stale version. Run it with `--postgres-url`, `--mysql-url` or
`--mongodb-url` against your own database.

## Which SDKs

Every SDK has the Signing API calls: TypeScript, Python, Go and PHP over HTTP, and Rust in
your process with `pressjet::signing`. [Signing API guide](../signing-library.md)

To let PressJet store agreements for you instead, with built-in sender and signer pages, use
[PressJet Sign](../signing.md) or [PressJet Cloud](../cloud.md), which keep them in PostgreSQL.
