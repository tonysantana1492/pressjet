import { pressjetHttp } from "@pressjet/wasm-browser/vite";
export default { plugins: [pressjetHttp()], base: "/http/", build: {outDir:"dist-http"} };
