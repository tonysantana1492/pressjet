# Browser worker and edge examples

From the repository root, build and pack the SDK as described in the [SDK guide](../README.md).
In an empty application, install that tarball. Copy this directory into the application.
Bundle the worker and copy the public files into a static directory.

```sh
npm install --save-dev esbuild
mkdir -p public
cp examples/index.html public/
cp node_modules/@pressjet/wasm/dist/pressjet.wasm public/
cp node_modules/@pressjet/wasm/preview.js public/
npx esbuild examples/worker.mjs --bundle --format=esm --outfile=public/worker.js
python3 -m http.server --bind 127.0.0.1 --directory public 8080
```

Open `http://127.0.0.1:8080` and select Generate invoice. The worker returns PDF bytes to the page.
The preview component owns its object URL. The example owns the worker and stops it when the page closes.

For a local edge runtime, bundle [edge.mjs](edge.mjs) as a module with the Wasm import left external.
Configure the local runtime to supply the package's `engine.wasm` as a compiled module.
The route returns a sample invoice without making a network request during rendering.

[print.css](print.css) contains optional print styles. Pass its contents in the renderer's
`stylesheets` array. In a Tailwind project, keep these class names literal in the source and pass the
compiled stylesheet. Verify the resulting PDF in the print profile because that profile implements a
documented subset of CSS.
