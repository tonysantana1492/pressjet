# Renderer dependencies

The workspace pins these local copies through `[patch.crates-io]` so offline
builds, Docker and the release binaries use the same renderer. Cargo packages
installed outside this workspace resolve upstream dependencies. The reuse
policy is specific to PressJet server workers.

| crates.io source | Original archive SHA-256 |
| --- | --- |
| [krilla 0.8.2](https://crates.io/crates/krilla/0.8.2) | `27da593198b20eeba65caeb73c2bbeec3e53ab08fa549898312ce81c4fce5e33` |
| [hayro-font 0.6.0](https://crates.io/crates/hayro-font/0.6.0) | `7280853684e279fa21a972f6d7da39df7a4833a055c27fa5af95412b721a6c08` |
| [web_atoms 0.3.0](https://crates.io/crates/web_atoms/0.3.0) | `7572660c8890448ba236b7376f27e389c6a7e1c70195622faced601f855c0ada` |

When updating, unpack the verified archives in a temporary directory. Preserve
upstream licensing, including the ICC profile license. Keep the distribution
notices in [THIRD-PARTY-LICENSES.txt](../../THIRD-PARTY-LICENSES.txt) current.

- Apply [the renderer hooks](../../scripts/selective/krilla.patch) to krilla
  with `patch -p1 --fuzz=0`. Preserve `src/reuse.rs` and `src/reuse/tests.rs`.
  The test-only lockfile omits the Parley example dependency. This copy also
  removes a deprecated float module import and normalizes trailing whitespace.
- Run `python3 scripts/selective/pack_tables.py "$temp"` against the two
  original table dependencies. Copy `scripts/selective/check_tables.rs` into
  that directory, compile it with `rustc --edition 2024` and run the result.
  Only commit the generated lookup tables and library sources, leaving
  `checks.rs` and the checker executable in the temporary directory.
- Update the paths, versions and checksums together. Run the
  [worker tests](../../scripts/selective/README.md) and check the release
  packages before shipping.
