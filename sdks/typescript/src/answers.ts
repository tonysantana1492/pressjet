/**
 * Narrowing of JSON answers into typed results.
 *
 * @module
 */

import { decodeBase64 } from "./base64.js";
import type {
  Anchor,
  CheckedPage,
  CheckResult,
  Diagnostic,
  HealthResult,
  Overflow,
  PageImage,
  PdfTextPage,
  PreviewResult,
  RasterResult,
  ServerInfo,
  ServerLimits,
  SignatureValidationEntry,
  SignatureValidationReport,
  VerificationResult,
} from "./types.js";

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function unexpected(what: string, requestId: string): TypeError {
  return new TypeError(`Unexpected answer from Pressjet: ${what} (request ${requestId})`);
}

function numberField(record: Record<string, unknown>, key: string, requestId: string): number {
  const value = record[key];
  if (typeof value !== "number") {
    throw unexpected(`"${key}" is not a number`, requestId);
  }
  return value;
}

function stringField(record: Record<string, unknown>, key: string, requestId: string): string {
  const value = record[key];
  if (typeof value !== "string") {
    throw unexpected(`"${key}" is not a string`, requestId);
  }
  return value;
}

function optionalNumber(value: unknown): number | undefined {
  return typeof value === "number" ? value : undefined;
}

function optionalString(value: unknown): string | undefined {
  return typeof value === "string" ? value : undefined;
}

function optionalStrings(value: unknown): string[] | undefined {
  return Array.isArray(value) ? value.filter((item): item is string => typeof item === "string") : undefined;
}

/** Parses JSON bytes. */
export function parseJson(body: Uint8Array, requestId: string): unknown {
  try {
    return JSON.parse(new TextDecoder().decode(body));
  } catch (cause) {
    throw new TypeError(`Unexpected answer from Pressjet: not JSON (request ${requestId})`, { cause });
  }
}

/** Reads a read-text answer: its pages, each with a list of blocks. */
export function readPdfText(value: unknown, requestId: string): PdfTextPage[] {
  if (!isRecord(value) || !Array.isArray(value.pages)) {
    throw unexpected("no pages", requestId);
  }
  if (!value.pages.every((page: unknown) => isRecord(page) && Array.isArray(page.blocks))) {
    throw unexpected("a page has no text blocks", requestId);
  }
  return value.pages as PdfTextPage[];
}

/** Reads a rasterize answer, decoding each page's PNG data URL into bytes. */
export function readRaster(value: unknown, requestId: string): RasterResult {
  if (!isRecord(value) || !Array.isArray(value.pages)) {
    throw unexpected("no pages", requestId);
  }
  const pages: PageImage[] = value.pages.map((item: unknown) => {
    if (!isRecord(item)) {
      throw unexpected("a page is not an object", requestId);
    }
    return {
      pageNumber: numberField(item, "pageNumber", requestId),
      width: numberField(item, "width", requestId),
      height: numberField(item, "height", requestId),
      png: decodeBase64(stringField(item, "dataUrl", requestId)),
    };
  });
  return { totalPages: numberField(value, "totalPages", requestId), pages };
}

/** Reads a preview answer: the rasterize fields plus the PDF. */
export function readPreview(value: unknown, requestId: string): PreviewResult {
  const raster = readRaster(value, requestId);
  if (!isRecord(value)) {
    throw unexpected("not an object", requestId);
  }
  return { pdf: decodeBase64(stringField(value, "pdfBase64", requestId)), ...raster };
}

function readOverflow(value: unknown): Overflow | undefined {
  if (!isRecord(value)) {
    return undefined;
  }
  const overflow: Overflow = {};
  for (const side of ["top", "right", "bottom", "left"] as const) {
    const amount = optionalNumber(value[side]);
    if (amount !== undefined) overflow[side] = amount;
  }
  return overflow;
}

function readDiagnostic(value: unknown, requestId: string): Diagnostic {
  if (!isRecord(value)) {
    throw unexpected("a diagnostic is not an object", requestId);
  }
  const severity = stringField(value, "severity", requestId);
  if (severity !== "error" && severity !== "warning" && severity !== "info") {
    throw unexpected(`unknown severity "${severity}"`, requestId);
  }
  const diagnostic: Diagnostic = {
    code: stringField(value, "code", requestId),
    severity,
    pointer: stringField(value, "pointer", requestId),
    message: stringField(value, "message", requestId),
    fix: stringField(value, "fix", requestId),
  };
  if (typeof value.source === "string") diagnostic.source = value.source;
  if (typeof value.element === "string") diagnostic.element = value.element;
  if (typeof value.line === "number") diagnostic.line = value.line;
  const page = optionalNumber(value.page);
  const characters = optionalStrings(value.characters);
  const overflow = readOverflow(value.overflow);
  if (page !== undefined) diagnostic.page = page;
  if (characters !== undefined) diagnostic.characters = characters;
  if (overflow !== undefined) diagnostic.overflow = overflow;
  for (const key of [
    "count",
    "lines",
    "width",
    "filled",
    "dpi",
    "lineHeight",
    "fontSize",
    "module",
  ] as const) {
    const number = optionalNumber(value[key]);
    if (number !== undefined) diagnostic[key] = number;
  }
  return diagnostic;
}

function readAnchor(value: unknown, requestId: string): Anchor {
  if (!isRecord(value)) {
    throw unexpected("an anchor is not an object", requestId);
  }
  return {
    id: stringField(value, "id", requestId),
    page: numberField(value, "page", requestId),
    x: numberField(value, "x", requestId),
    y: numberField(value, "y", requestId),
    width: numberField(value, "width", requestId),
    height: numberField(value, "height", requestId),
  };
}

/** Reads a layout report. */
export function readCheck(value: unknown, requestId: string): CheckResult {
  if (!isRecord(value) || !Array.isArray(value.pages) || !Array.isArray(value.diagnostics)) {
    throw unexpected("not a layout report", requestId);
  }
  if (typeof value.ok !== "boolean") {
    throw unexpected(`"ok" is not a boolean`, requestId);
  }
  const pages: CheckedPage[] = value.pages.map((item: unknown) => {
    if (!isRecord(item)) {
      throw unexpected("a page is not an object", requestId);
    }
    return {
      number: numberField(item, "number", requestId),
      width: numberField(item, "width", requestId),
      height: numberField(item, "height", requestId),
      filled: numberField(item, "filled", requestId),
    };
  });
  const report: CheckResult = {
    ok: value.ok,
    pageCount: numberField(value, "pageCount", requestId),
    pages,
    diagnostics: value.diagnostics.map((item: unknown) => readDiagnostic(item, requestId)),
    dropped: optionalNumber(value.dropped) ?? 0,
  };
  if (Array.isArray(value.anchors)) {
    report.anchors = value.anchors.map((item: unknown) => readAnchor(item, requestId));
  }
  if (isRecord(value.compatibility) && Array.isArray(value.compatibility.differences)) {
    report.compatibility = {
      reference: "Chromium",
      method: "static",
      differences: value.compatibility.differences.map((item: unknown) => {
        if (!isRecord(item) || typeof item.diagnostic !== "number") {
          throw unexpected("invalid compatibility finding", requestId);
        }
        return {
          diagnostic: item.diagnostic,
          reason: stringField(item, "reason", requestId),
          fix: stringField(item, "fix", requestId),
        };
      }),
    };
  }
  return report;
}

function readLimits(value: unknown): ServerLimits | undefined {
  if (!isRecord(value)) {
    return undefined;
  }
  const limits: ServerLimits = {};
  for (const key of [
    "maxPages",
    "maxNodes",
    "maxPixels",
    "maxRequestBytes",
    "maxResponseBytes",
    "timeoutMs",
  ] as const) {
    const number = optionalNumber(value[key]);
    if (number !== undefined) limits[key] = number;
  }
  return limits;
}

/** Reads the info answer, keeping the documented fields that have the documented types. */
export function readInfo(value: unknown, requestId: string): ServerInfo {
  if (!isRecord(value)) {
    throw unexpected("info is not an object", requestId);
  }
  const info: ServerInfo = {};
  const name = optionalString(value.name);
  const version = optionalString(value.version);
  const protocolVersion = optionalNumber(value.protocolVersion);
  const operations = optionalStrings(value.operations);
  const fonts = optionalStrings(value.fonts);
  const pageSizes = optionalStrings(value.pageSizes);
  const limits = readLimits(value.limits);
  if (name !== undefined) info.name = name;
  if (version !== undefined) info.version = version;
  if (protocolVersion !== undefined) info.protocolVersion = protocolVersion;
  if (operations !== undefined) info.operations = operations;
  if (fonts !== undefined) info.fonts = fonts;
  if (typeof value.verificationKey === "string" || value.verificationKey === null) {
    info.verificationKey = value.verificationKey;
  }
  if (pageSizes !== undefined) info.pageSizes = pageSizes;
  if (limits !== undefined) info.limits = limits;
  return info;
}

/** Reads a verify answer. */
export function readVerification(value: unknown, requestId: string): VerificationResult {
  if (!isRecord(value)) {
    throw unexpected("a verification is not an object", requestId);
  }
  if (typeof value.valid !== "boolean") {
    throw unexpected(`"valid" is not a boolean`, requestId);
  }
  const verification: VerificationResult = { valid: value.valid };
  for (const key of ["reason", "id", "digest"] as const) {
    const text = optionalString(value[key]);
    if (text !== undefined) verification[key] = text;
  }
  for (const key of ["page", "totalPages"] as const) {
    const number = optionalNumber(value[key]);
    if (number !== undefined) verification[key] = number;
  }
  const signature = optionalString(value.signature);
  if (signature !== undefined) {
    if (
      signature !== "valid" &&
      signature !== "invalid" &&
      signature !== "unchecked" &&
      signature !== "absent"
    ) {
      throw unexpected(`unknown signature "${signature}"`, requestId);
    }
    verification.signature = signature;
  }
  if (typeof value.documentMatches === "boolean") verification.documentMatches = value.documentMatches;
  return verification;
}

/** Reads the health answer. */
export function readHealth(value: unknown, requestId: string): HealthResult {
  if (!isRecord(value)) {
    throw unexpected("health is not an object", requestId);
  }
  return {
    status: stringField(value, "status", requestId),
    version: optionalString(value.version) ?? "",
  };
}

const INDICATIONS = ["PASSED", "FAILED", "INDETERMINATE"] as const;
const KINDS = ["signature", "documentTimestamp"] as const;
const LEVELS = ["B-B", "B-T", "B-LT", "B-LTA"] as const;

function oneOf<T extends string>(value: unknown, allowed: readonly T[]): value is T {
  return typeof value === "string" && (allowed as readonly string[]).includes(value);
}

function stringList(record: Record<string, unknown>, key: string, requestId: string): string[] {
  const value = record[key];
  if (!Array.isArray(value) || !value.every((item) => typeof item === "string")) {
    throw unexpected(`"${key}" is not a list of strings`, requestId);
  }
  return value;
}

function readSignatureEntry(entry: unknown, requestId: string): SignatureValidationEntry {
  if (!isRecord(entry)) throw unexpected("a signature entry is not an object", requestId);
  const { kind, indication, level } = entry;
  if (!oneOf(kind, KINDS) || !oneOf(indication, INDICATIONS) || !(level === null || oneOf(level, LEVELS))) {
    throw unexpected("a signature entry has an unknown kind, indication or level", requestId);
  }
  return {
    ...entry,
    field: stringField(entry, "field", requestId),
    kind,
    indication,
    level,
    errors: stringList(entry, "errors", requestId),
    warnings: stringList(entry, "warnings", requestId),
  };
}

/** A validation report: checks the shape the SDK promises and keeps every other key. */
export function readSignatureValidation(value: unknown, requestId: string): SignatureValidationReport {
  if (!isRecord(value) || typeof value["valid"] !== "boolean" || !Array.isArray(value["signatures"])) {
    throw unexpected("not a signature validation report", requestId);
  }
  return {
    valid: value["valid"],
    validationTime: stringField(value, "validationTime", requestId),
    signatures: value["signatures"].map((entry: unknown) => readSignatureEntry(entry, requestId)),
  };
}
