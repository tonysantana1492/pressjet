# Print HTML and React components with the compact WASM renderer

This build targets client-side PDF generation. It uses the same layout, font
programs and PDF writer as the full SDK. For inspection, page assembly or
merging, use `@pressjet/wasm`. Keep the full build for environments that
need all assets in one file. The compact build has a separate static asset
directory. Deploy it alongside your frontend, including the font licenses.

## Build and install locally

From the repository root with the pinned Rust toolchain and Node 22 or newer:

```sh
rustup target add wasm32-wasip1
npm ci --prefix sdks/wasm
cargo build --locked --release --target wasm32-wasip1 -p pressjet-wasm
cp target/wasm32-wasip1/release/pressjet_wasm.wasm target/full.wasm
cargo build --locked --release --target wasm32-wasip1 -p pressjet-wasm --no-default-features --features patterns
cp target/wasm32-wasip1/release/pressjet_wasm.wasm target/patterns.wasm
cargo build --locked --release --target wasm32-wasip1 -p pressjet-wasm --features compact
node sdks/wasm/scripts/compact.mjs
node sdks/wasm/tests/compact.mjs target/wasm-compact target/full.wasm
node sdks/wasm/tests/compact.mjs target/wasm-compact target/full.wasm --fallback
node sdks/wasm/scripts/pack-compact.mjs
```

For a single install with Vite, run `node sdks/wasm/scripts/pack-browser.mjs`
after `compact.mjs`. Install the resulting `pressjet-wasm-browser-*.tgz`
from `target/wasm-compact/` using the [browser guide](browser/README.md).
This larger archive includes all assets. Skip the manual asset setup below.

### Optimized browser package

For the smaller single-install build, use Binaryen 120 and Zopfli 1.0.3 on
the build machine. Start after the three Cargo builds above. Keep the
streamable engine separate from the compressed fonts and dictionary.
These steps do not add dependencies or installation scripts to the app.

```sh
wasm-opt target/wasm32-wasip1/release/pressjet_wasm.wasm --all-features \
  --duplicate-function-elimination --merge-similar-functions --dce --vacuum \
  -o target/browser.wasm
node sdks/wasm/scripts/compact.mjs target/browser.wasm target/browser-build target/patterns.wasm
node sdks/wasm/tests/compact.mjs target/browser-build target/full.wasm
node sdks/wasm/tests/compact.mjs target/browser-build target/full.wasm --fallback
ZOPFLI=zopfli node sdks/wasm/scripts/pack-browser.mjs target/browser-build
```

Zopfli produces standard gzip streams and recompresses the npm tarball.
Omit the environment variable for faster local builds with Node's gzip.
Distribute the generated tarball directly to preserve the extra compression.
Repacking the directory with npm uses npm's default gzip settings.

To test a clean install, run the following from the repository root with
the path to Chrome set in `PRESSJET_TEST_BROWSER`.

```sh
app=$(mktemp -d)
npm install --prefix "$app" --ignore-scripts ./target/browser-build/pressjet-wasm-browser-*.tgz react@19 react-dom@19 vite@8 playwright-core
node sdks/wasm/tests/browser-package.mjs "$app/node_modules/@pressjet/wasm-browser" target/full.wasm target/browser-build/assets
cp sdks/wasm/tests/browser-install.mjs "$app/"
(cd "$app" && node browser-install.mjs)
```

## Manual asset hosting with wasm-compact

Install the compact tarball in your app with `npm install /path/to/package.tgz`.
Copy `target/wasm-compact/assets/` to `public/pressjet/` or extract the
accompanying asset archive into `public/`. Serve
`engine.wasm` as `application/wasm`. Configure precompressed file support
so a request advertising Brotli receives `engine.wasm.br` with
`Content-Encoding: br` and `Vary: Accept-Encoding`. Use HTTPS or localhost
for the Web Crypto font integrity checks. Version the directory with your app.

## Load on first export

```js
import { createCompactRenderer } from "@pressjet/wasm-compact";
import { renderPdf } from "@pressjet/wasm-compact/react";

let pending;
async function init() {
  const module = await WebAssembly.compileStreaming(fetch("/pressjet/engine.wasm"));
  return createCompactRenderer(module, {
    async readPatterns() {
      const response = await fetch("/pressjet/patterns.wasm");
      if (!response.ok) throw new Error("Missing hyphenation dictionaries");
      return response.arrayBuffer();
    },
    async readFont(name) {
      const response = await fetch("/pressjet/fonts/" + name);
      if (!response.ok) throw new Error("Missing font " + name);
      return response.arrayBuffer();
    }
  });
}

export async function printInvoice(element) {
  const renderer = await (pending ??= init().catch(error => {
    pending = undefined;
    throw error;
  }));
  return renderPdf(renderer, element);
}
```

Call this from a dynamically imported module. For interactive pages, render
React to static HTML on the main thread and send it to a Web Worker running
`renderer.renderHtml(html, { stylesheets })`. No PDF service or CDN is needed.
For Node, pass a compiled local module and use `readFile` to load fonts.
The package also exports the Brotli-compressed engine as `./engine.wasm.br`.

## Transfer and caching

Local measurements of the speed-optimized package on Linux x86-64 used
Chrome 159, a static loopback server, Brotli quality 11 for the compact
engine and quality 6 for the JavaScript and fonts. Engine plus host used
2.90 MB before fonts. A React heading and paragraph with two serif faces
used 3.27 MB in total. Printing a Bootstrap invoice next brought the
cumulative transfer to 3.65 MB with two more faces. The optional pattern
file is about 1.2 MB before HTTP compression. The asset directory includes
both the raw and precompressed WASM for static hosting. A browser should
download only one representation.

The median of three warm runs of a three-document batch (React heading,
Bootstrap invoice, 140-row table) was 23.5 ms versus 24.2 ms for the
published full 0.2.3 engine. Each run used 35 timed batches after six
warmups. On loopback with the two fonts fetched alongside compilation,
median time through the first export was 362 ms versus 269 ms for 0.2.3.
Network and font selection affect these numbers. The compact and full
builds from the same checkout produced byte-identical PDFs for 21 cases
and the native invoice. The current checkout includes print compatibility
changes since 0.2.3.


The npm archive includes the compressed engine and SDK. Font files and the automatic hyphenation dictionaries are
separate. Documents without automatic hyphenation never request the dictionaries. Actual first-print transfer includes every face selected by the
document. A renderer fetches each face once. To avoid first-use waits,
call `await renderer.preload(["LiberationSans-Regular.ttf"])` with the
faces your app uses. Include `patterns.wasm` in this list to warm the dictionaries. Browsers with WebAssembly JS promise integration can
pause while a font loads. Other engines restart the initial render on each
new face. Missing or mismatched fonts reject the render and can be retried.
Keep one renderer per trust boundary. For offline use cache the complete
asset directory in advance, including fonts the user has yet to request.

## Include the on-demand editor

After creating target/browser-build above, run the following commands.
The combined tarball includes printing and editing in one npm install.
Omitting the final WASM argument builds the print-only variant.

```sh
cargo build --locked --release --target wasm32-wasip1 -p pressjet-wasm --no-default-features --features editor
wasm-opt target/wasm32-wasip1/release/pressjet_wasm.wasm --all-features \
  --code-folding --simplify-locals --duplicate-function-elimination --dce --vacuum \
  -o target/editor-host.wasm
wasm-opt target/editor-host.wasm --all-features --merge-similar-functions \
  --duplicate-function-elimination --dce --vacuum -o target/editor.wasm
ZOPFLI=zopfli node sdks/wasm/scripts/pack-browser.mjs target/browser-build target/editor.wasm
```

Run both browser-install.mjs and browser-edit.mjs from sdks/wasm/tests
in a clean Vite consumer with the resulting package installed.

### Smaller installed footprint

For a combined npm archive with the print engine compressed on disk, run
these steps after building target/browser-build and target/editor.wasm.

```sh
PRESSJET_PACK_ENGINE=gzip ZOPFLI=zopfli node sdks/wasm/scripts/pack-browser.mjs \
  target/browser-build target/editor.wasm
```

The browser inflates the printer into the streaming WASM compiler and
Node uses zlib. No installation hook or additional download is required.
Leave PRESSJET_PACK_ENGINE unset for a plain streamable engine on hosts
that provide HTTP compression. Serve .pjz files as opaque bytes, without
Content-Encoding. The disk saving does not translate directly to npm
transfer savings because npm already compresses its tar archive.

### Optional language packs for the combined npm build

To load fewer bytes for automatic hyphenation, build the full dictionary for
validation and pass a pack directory as the fourth input to compact.mjs.
Use the same Rust toolchain and checkout for all three reactors.

```sh
mkdir -p target/packs
for feature in patterns patterns-common patterns-other; do
  cargo build --locked --release --target wasm32-wasip1 -p pressjet-wasm --no-default-features --features "$feature"
  if [ "$feature" = patterns ]; then
    cp target/wasm32-wasip1/release/pressjet_wasm.wasm "target/packs/$feature.wasm"
  else
    wasm-opt target/wasm32-wasip1/release/pressjet_wasm.wasm --all-features \
      -Oz --merge-similar-functions -o "target/packs/$feature.wasm"
  fi
done
node sdks/wasm/tests/dictionaries.mjs target/packs/patterns.wasm target/packs
node sdks/wasm/scripts/compact.mjs target/browser.wasm target/browser-build target/packs/patterns.wasm target/packs
PRESSJET_PACK_ENGINE=gzip ZOPFLI=zopfli node sdks/wasm/scripts/pack-browser.mjs target/browser-build target/editor.wasm
```

English, Spanish, French, Italian and Portuguese share the small pack. All
other supported languages use the second one. Each loads once on demand per
renderer. Mixed documents can load both and pay for two WASM instances.
The single dictionary remains the default for existing standalone hosts.
Custom split hosts must read the filename passed to readPatterns(name) and
preload the desired filename instead of patterns.wasm.

### Editor cold start and snapshots

The combined entry includes the editor loader. The first operation that
needs the editor imports the JS runtime while downloading and compiling
the compressed WASM. Both API paths share one pending initialization.
The standalone print variant does not include the editor. Importing the
combined entry or taking a snapshot alone downloads no binary.

Open preserves an independent view of the original bytes. In Node, overlapping
opens of the same Uint8Array or Buffer of at least 32 KiB can share a snapshot
when Buffer.compare confirms exact equality. Weak references allow the
snapshot to be collected once the last handle goes away. Each handle owns
its pending changes. Browsers keep copying the original on open. Reuse an
open handle to produce multiple outputs with save(options), or call
PressJet.edit(bytes, options) for a single pass that avoids this copy.
Keep the input stable until that call completes.

To test initialization order, copy tests/editor-start.mjs into a project
with playwright-core installed and run it with the combined package
directory and a two-page PDF as arguments. Set PRESSJET_TEST_BROWSER to
the browser executable. It blocks the runtime response until the editor
request arrives, and verifies two simultaneous calls fetch only one binary.

### Browser memory and I/O

The browser printer, dictionary and editor use the limited WASI preview1
imports in `reactor-io.js`. They handle memory-backed input, output and
diagnostics, with no filesystem. A request releases the references to its
input and output in a finally block. The full SDK and older command modules
keep the general WASI adapter. Run `node sdks/wasm/tests/reactor-io.mjs`
when changing I/O and run the compact and browser tests with matching
reactors. Any new WASI imports require explicit host support.

The packaged reader passes `transferAssets: true` for its own fresh
ArrayBuffers. Where supported, ownership transfers before SHA-256
verification so the renderer can retain the verified bytes without
duplicating a whole font or dictionary. The default for custom compact
readers remains false. Only enable this option when the reader gives up
ownership of the returned buffer, which may be detached even on failure.
Uint8Array readers still get an independent copy.

### Experimental modular printer

Build the compact runtime from this checkout first. Use Node 24 with JSPI
and Binaryen 120 on the build machine. Set BINARYEN_BIN if the Binaryen
tools are outside PATH. Keep the existing editor build. From the repository
root, after running compact.mjs, use the following commands with OUT set
to that build directory and EDITOR set to the standalone editor Wasm file.

```sh
node sdks/wasm/scripts/split-printer.mjs "$OUT"
PRESSJET_PACK_ENGINE=gzip PRESSJET_SPLIT=1 ZOPFLI=zopfli \
  node sdks/wasm/scripts/pack-browser.mjs "$OUT" "$EDITOR"
```

The profiling pass exercises public HTML fixtures and synthetic layouts
locally. It records executed functions in a temporary instrumented reactor.
Binaryen partitions the original module using that profile. The build
replaces placeholder imports with typed Wasm stubs calling one JS hook,
then merges identical stubs. The profiling reactor stays outside the
tarball. Use the same Binaryen release throughout. The packer checks the
digests of the original and both split modules. Reprofile after rebuilding.
Omit PRESSJET_SPLIT to build the ordinary single printer.

The first call into deferred code throws a private marker. The runtime
discards that guest and its partial output, verifies and compiles the
extension, links it to a fresh instance of the core and retries the request.
The same serialized queue handles calls made during recovery. Subsequent
guests link the cached extension. A failed fetch or digest check rejects
the affected call and permits a later retry. The first extended job can
cost more than loading an unsplit engine, especially on slow networks.
Deploy the extension alongside the other assets. Cache it for offline
use before disconnecting if documents may need it.

Run the following from the repository root with BASE and PKG pointing
to the unpacked baseline and modular npm installations. CASES is the
1,000-document corpus described in bench/competitors/browser/COMPAT.md.

```sh
node sdks/wasm/tests/browser-split.mjs "$BASE" "$PKG"
node sdks/wasm/tests/browser-package.mjs "$PKG" "$FULL_WASM" "$OUT/assets" "$EDITOR"
node bench/competitors/browser/compat-replay.mjs "$BASE" "$PKG" "$CASES"
node bench/competitors/browser/split-coverage.mjs "$PKG" "$CASES"
```

For the failure and retry test copy tests/browser-extension.mjs into a
fresh Vite consumer subdirectory and run it there with the absolute path
to bench/fidelity/fixtures/html/inline-image.html and the absolute BASE
directory as arguments. Set PRESSJET_TEST_BROWSER to the Chrome executable.
