import { parseJson, readCheck } from "./answers.js";
import type { CheckResult } from "./types.js";
import { execFile } from "node:child_process";
import { DEFAULT_MAX_RESPONSE_BYTES, DEFAULT_TIMEOUT_MS, type DocumentInput } from "./client.js";
import { glibcVersion, rendererPackages } from "./platform.js";
import { VERSION } from "./version.js";

export interface LocalRenderOptions {
  /** An executable to use instead of the packaged binary. Also configurable via PRESSJET_BINARY. */
  binaryPath?: string;
  /** Maximum render time in milliseconds. Defaults to 60 seconds. */
  timeoutMs?: number;
  /** Cancels the render and stops its process. */
  signal?: AbortSignal;
}

export async function packagedBinary(): Promise<string | undefined> {
  const glibc = process.platform === "linux" ? glibcVersion() : undefined;
  for (const name of rendererPackages(process.platform, process.arch, glibc)) {
    try {
      const renderer = await import(name);
      return renderer.default;
    } catch (error) {
      const code = (error as NodeJS.ErrnoException).code;
      if (code !== "ERR_MODULE_NOT_FOUND" && code !== "MODULE_NOT_FOUND") throw error;
    }
  }
}

/** Renders a Pressjet document or JSX element to PDF bytes in a local Node.js child process. */
export function renderLocal(document: DocumentInput, options: LocalRenderOptions = {}): Promise<Uint8Array> {
  return runLocal("generate", document, options);
}

/** Runs the native layout checks locally. The report includes the expanded document's JSON pointers. */
export async function checkLocal(
  document: DocumentInput,
  options: LocalRenderOptions = {},
): Promise<CheckResult> {
  const bytes = await runLocal("check", document, options);
  return readCheck(parseJson(bytes, "local"), "local");
}

async function runLocal(
  operation: "generate" | "check",
  document: DocumentInput,
  options: LocalRenderOptions,
): Promise<Uint8Array> {
  const timeout = options.timeoutMs ?? DEFAULT_TIMEOUT_MS;
  if (!Number.isInteger(timeout) || timeout < 1 || timeout > 2_147_483_647) {
    throw new RangeError("timeoutMs must be an integer between 1 and 2147483647");
  }
  options.signal?.throwIfAborted();
  const body = JSON.stringify({ version: 1, layout: document });
  const binary =
    options.binaryPath ?? (process.env.PRESSJET_BINARY || ((await packagedBinary()) ?? "pressjet"));

  return new Promise((resolve, reject) => {
    const child = execFile(
      binary,
      ["render", "-", "--operation", operation, "--quiet", "--embedded-images-only"],
      {
        encoding: "buffer",
        timeout,
        maxBuffer: DEFAULT_MAX_RESPONSE_BYTES,
        killSignal: "SIGKILL",
        signal: options.signal,
      },
      (error, stdout, stderr) => {
        if (!error) return resolve(stdout);
        if (error.code === "ENOENT") {
          return reject(
            new Error(
              process.platform === "darwin"
                ? `Cannot find the Pressjet executable "${binary}". Install pressjet-darwin-${process.arch}@${VERSION}, or set PRESSJET_BINARY to its path.`
                : `Cannot find the Pressjet executable "${binary}". Install the platform package; on musl or on glibc older than 2.28, install pressjet-linux-<arch>-musl@${VERSION} (npm install --force pressjet-linux-${process.arch}-musl@${VERSION}). Or set PRESSJET_BINARY to its path.`,
              { cause: error },
            ),
          );
        }
        if (error.killed && error.signal === "SIGKILL") {
          return reject(new Error(`Local PDF render exceeded the ${timeout} ms timeout`, { cause: error }));
        }
        const detail = stderr.toString("utf8").trim();
        reject(detail ? new Error(detail, { cause: error }) : error);
      },
    );
    // A renderer that exits early can close its pipe before a large document finishes writing.
    // In that case the process callback supplies the actual diagnostic.
    child.stdin!.on("error", (error: NodeJS.ErrnoException) => {
      if (error.code !== "EPIPE" && error.code !== "ECONNRESET") {
        child.kill("SIGKILL");
        reject(error);
      }
    });
    child.stdin!.end(body);
  });
}
