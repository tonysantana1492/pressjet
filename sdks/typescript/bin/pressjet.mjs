#!/usr/bin/env node
import { spawn } from "node:child_process";
import { packagedBinary } from "../dist/esm/local.js";

try {
  const binary = process.env.PRESSJET_BINARY || (await packagedBinary());
  if (!binary) {
    throw new Error(
      "Install the Pressjet platform package for Linux or macOS (x64 or ARM64), or set PRESSJET_BINARY to an executable path.",
    );
  }
  const child = spawn(binary, process.argv.slice(2), { stdio: "inherit" });
  child.on("error", (error) => {
    console.error(`pressjet: ${error.message}`);
    process.exitCode = 1;
  });
  child.on("exit", (code, signal) => {
    if (signal) process.kill(process.pid, signal);
    else process.exitCode = code ?? 1;
  });
} catch (error) {
  console.error(`pressjet: ${error.message}`);
  process.exitCode = 1;
}
