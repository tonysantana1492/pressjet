/** The oldest glibc the glibc build of the renderer runs on. */
const GLIBC_FLOOR = [2, 28] as const;

/**
 * The npm packages that may carry the native renderer for a platform, in order of preference.
 * `pressjet-linux-<arch>` holds the glibc build (glibc 2.28 and later) and
 * `pressjet-linux-<arch>-musl` the static build, which runs on any Linux. `glibc` is the glibc
 * version this process runs on, or undefined where the C library is not glibc (musl, Alpine).
 * On musl and on a glibc older than 2.28 only the static build can run. On macOS,
 * `pressjet-darwin-<arch>` holds the build for macOS 12 and later.
 */
export function rendererPackages(platform: string, arch: string, glibc: string | undefined): string[] {
  if (arch !== "x64" && arch !== "arm64") return [];
  if (platform === "darwin") return [`pressjet-darwin-${arch}`];
  if (platform !== "linux") return [];
  const musl = `pressjet-linux-${arch}-musl`;
  return glibc !== undefined && meetsGlibcFloor(glibc) ? [`pressjet-linux-${arch}`, musl] : [musl];
}

function meetsGlibcFloor(version: string): boolean {
  const match = /^(\d+)\.(\d+)/.exec(version);
  if (!match) return false;
  const major = Number(match[1]);
  const minor = Number(match[2]);
  return major > GLIBC_FLOOR[0] || (major === GLIBC_FLOOR[0] && minor >= GLIBC_FLOOR[1]);
}

/** The glibc version in a Node.js diagnostic report (`process.report.getReport()`), if any. */
export function glibcVersionFrom(report: unknown): string | undefined {
  const header = (report as { header?: { glibcVersionRuntime?: unknown } } | undefined)?.header;
  const version = header?.glibcVersionRuntime;
  return typeof version === "string" ? version : undefined;
}

// Producing a report is costly, and the C library does not change while the process runs.
let runtimeGlibc: { version: string | undefined } | undefined;

/** The glibc version this Node.js process runs on, or undefined when it does not run on glibc. */
export function glibcVersion(): string | undefined {
  if (runtimeGlibc === undefined) {
    let version: string | undefined;
    try {
      version = glibcVersionFrom(process.report?.getReport());
    } catch {
      version = undefined;
    }
    runtimeGlibc = { version };
  }
  return runtimeGlibc.version;
}
