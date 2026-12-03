import { expect, it } from "vitest";
import { rendererPackages } from "../src/platform.js";

it("prefers the glibc renderer and falls back to the static one on glibc Linux", () => {
  expect(rendererPackages("linux", "x64", true)).toEqual(["pressjet-linux-x64", "pressjet-linux-x64-musl"]);
  expect(rendererPackages("linux", "arm64", true)).toEqual([
    "pressjet-linux-arm64",
    "pressjet-linux-arm64-musl",
  ]);
});

it("uses only the static renderer on musl Linux", () => {
  expect(rendererPackages("linux", "x64", false)).toEqual(["pressjet-linux-x64-musl"]);
  expect(rendererPackages("linux", "arm64", false)).toEqual(["pressjet-linux-arm64-musl"]);
});

it("has no packaged renderer elsewhere", () => {
  expect(rendererPackages("darwin", "arm64", false)).toEqual([]);
  expect(rendererPackages("linux", "ia32", true)).toEqual([]);
  expect(rendererPackages("win32", "x64", false)).toEqual([]);
});
