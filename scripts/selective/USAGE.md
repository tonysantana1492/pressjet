# Server rendering modes

Servers built from this source use `adaptive` by default. The startup log reports
the resolved mode. To restore the previous rendering behavior, restart with:

```sh
PRESSJET_RENDER_MODE=legacy ./pressjet serve
```

Set `PRESSJET_RENDER_MODE=adaptive` or remove both mode variables to enable
reuse again. For Docker, pass `-e PRESSJET_RENDER_MODE=legacy` when recreating
the container. The server forwards its mode to every replacement worker.

The standard 0.2.0 binaries predate this setting. When upgrading from the
optional 0.2.0 archive, remove `PRESSJET_EXPERIMENTAL_REUSE`. Its old values
`true` and `false` remain aliases for `adaptive` and `legacy` when the new
variable is absent. Invalid values for the selected setting stop startup.

Eligible native JSON generation jobs below 8192 bytes can reuse compressed
streams and font subsets within the same API key scope. Workers track recurring streams
and font subsets separately. A first occurrence records a fingerprint.
Repeated use across documents can admit an entry for later exact matches.
Each worker budgets up to 64 KiB for entries and tracking. Larger or spooled jobs, other operations and scope
changes clear the cache. This budget excludes allocator overhead and temporary
rendering buffers. The cache does not store completed PDFs.

Both modes use compact read-only font and HTML tables. Legacy mode disables
cross-document stream and font reuse. The completed-PDF cache has a separate
setting, `PRESSJET_CACHE_BYTES`.
