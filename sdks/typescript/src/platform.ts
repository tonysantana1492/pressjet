/**
 * The npm packages that may carry the native renderer for a platform, in order of preference.
 * `pressjet-linux-<arch>` holds the glibc build (glibc 2.28 and later) and
 * `pressjet-linux-<arch>-musl` the static build, which runs on any Linux and is the only one
 * that runs where the C library is musl (Alpine).
 */
export function rendererPackages(platform: string, arch: string, glibc: boolean): string[] {
  if (platform !== "linux" || (arch !== "x64" && arch !== "arm64")) return [];
  const musl = `pressjet-linux-${arch}-musl`;
  return glibc ? [`pressjet-linux-${arch}`, musl] : [musl];
}

/** Whether this Node.js process runs on glibc (Node reports the version it found at run time). */
export function runsOnGlibc(): boolean {
  try {
    const report = process.report?.getReport() as { header?: { glibcVersionRuntime?: string } } | undefined;
    return Boolean(report?.header?.glibcVersionRuntime);
  } catch {
    return false;
  }
}
