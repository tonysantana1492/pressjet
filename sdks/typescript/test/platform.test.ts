import { expect, it } from "vitest";
import { glibcVersionFrom, rendererPackages } from "../src/platform.js";

it("prefers the glibc renderer and falls back to the static one on glibc 2.28 and later", () => {
  expect(rendererPackages("linux", "x64", "2.28")).toEqual(["pressjet-linux-x64", "pressjet-linux-x64-musl"]);
  expect(rendererPackages("linux", "arm64", "2.43")).toEqual([
    "pressjet-linux-arm64",
    "pressjet-linux-arm64-musl",
  ]);
  expect(rendererPackages("linux", "x64", "3.0")).toEqual(["pressjet-linux-x64", "pressjet-linux-x64-musl"]);
});

it("uses only the static renderer on musl Linux", () => {
  expect(rendererPackages("linux", "x64", undefined)).toEqual(["pressjet-linux-x64-musl"]);
  expect(rendererPackages("linux", "arm64", undefined)).toEqual(["pressjet-linux-arm64-musl"]);
});

it("uses only the static renderer on a glibc older than 2.28 or one it cannot read", () => {
  expect(rendererPackages("linux", "x64", "2.27")).toEqual(["pressjet-linux-x64-musl"]);
  expect(rendererPackages("linux", "x64", "2.17")).toEqual(["pressjet-linux-x64-musl"]);
  expect(rendererPackages("linux", "arm64", "2.9")).toEqual(["pressjet-linux-arm64-musl"]);
  expect(rendererPackages("linux", "x64", "unknown")).toEqual(["pressjet-linux-x64-musl"]);
});

it("uses the macOS renderer on macOS", () => {
  expect(rendererPackages("darwin", "arm64", undefined)).toEqual(["pressjet-darwin-arm64"]);
  expect(rendererPackages("darwin", "x64", undefined)).toEqual(["pressjet-darwin-x64"]);
});

it("has no packaged renderer elsewhere", () => {
  expect(rendererPackages("darwin", "ia32", undefined)).toEqual([]);
  expect(rendererPackages("linux", "ia32", "2.43")).toEqual([]);
  expect(rendererPackages("win32", "x64", undefined)).toEqual([]);
});

it("reads the glibc version Node found at run time from a diagnostic report", () => {
  expect(glibcVersionFrom({ header: { glibcVersionRuntime: "2.26" } })).toBe("2.26");
  expect(glibcVersionFrom({ header: { glibcVersionCompiler: "2.28" } })).toBeUndefined();
  expect(glibcVersionFrom({ header: {} })).toBeUndefined();
  expect(glibcVersionFrom(undefined)).toBeUndefined();
  expect(glibcVersionFrom({ header: { glibcVersionRuntime: 2.31 } })).toBeUndefined();
});
