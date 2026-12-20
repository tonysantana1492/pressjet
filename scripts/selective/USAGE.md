# PressJet experimental reuse for Linux x86-64

This optional static GNU binary ships separately from the standard installers.
Reuse is disabled by default. For a local trial, generate a disposable API key
and start a single worker on loopback.

```bash
export PRESSJET_API_KEY="pj_sk_$(openssl rand -hex 24)"
export PRESSJET_HOST=127.0.0.1
export PRESSJET_WORKERS=1
export PRESSJET_CACHE_BYTES=0
PRESSJET_EXPERIMENTAL_REUSE=true ./pressjet serve
```

Check stderr for “experimental stream and font reuse enabled”. To turn it off,
restart without the flag or set it to `false`. A standard binary built from
this revision rejects `true` at startup. Older releases may ignore the flag.

Eligible native JSON generation jobs below 8192 bytes can reuse compressed
streams and font subsets within the same API key scope. Each worker accounts
for up to 64 KiB of entries. Larger or spooled jobs, other operations and scope
changes clear the cache. This budget excludes allocator overhead and temporary
rendering buffers. The cache does not store completed PDFs.

Use test data. Sustained throughput and large-document latency still need
dedicated-server validation. Keep your existing production binary for rollback.
