/**
 * The official TypeScript and JavaScript SDK for Pressjet: builders for the document tree, JSX
 * components, and a client for the Pressjet HTTP API.
 *
 * @module
 */

export {
  DEFAULT_PAGE_NUMBER_TEMPLATE,
  barcode,
  chart,
  document,
  field,
  image,
  page,
  pageNumber,
  svg,
  table,
  text,
  view,
  type BarcodeOptions,
  type BoxOptions,
  type ChartOptions,
  type Children,
  type DocumentOptions,
  type ImageOptions,
  type Nothing,
  type Options,
  type PageNumberOptions,
  type PageOptions,
  type SvgOptions,
  type TableOptions,
  type TextChild,
  type TextOptions,
  type ViewOptions,
} from "./builders.js";
export {
  DEFAULT_BASE_URL,
  DEFAULT_MAX_RESPONSE_BYTES,
  DEFAULT_MAX_RETRIES,
  DEFAULT_TIMEOUT_MS,
  Pressjet,
  type DocumentInput,
  type PressjetOptions,
  type RenderOptions,
  type VerifyOptions,
} from "./client.js";
export { type RenderTicket, type TicketOperation, type TicketRequest } from "./tickets.js";
export {
  Batches,
  type Batch,
  type BatchError,
  type BatchOptions,
  type BatchOutput,
  type BatchState,
  type QueuedBatch,
} from "./batches.js";
export {
  Documents,
  type DocumentList,
  type ListDocumentsOptions,
  type StoreOptions,
  type StoredDocument,
} from "./documents.js";
export {
  Barcode,
  Chart,
  Document,
  Image,
  Page,
  PageNumber,
  Svg,
  Table,
  Text,
  View,
  type BarcodeProps,
  type ChartProps,
  type ChildrenProps,
  type DocumentProps,
  type ImageProps,
  type JsxChild,
  type JsxChildren,
  type PageNumberProps,
  type PageProps,
  type PressjetElement,
  type PressjetFragment,
  type SvgProps,
  type TableProps,
  type TextProps,
  type ViewProps,
} from "./components.js";
export {
  ErrorCode,
  PressjetConnectionError,
  PressjetError,
  PressjetResponseTooLargeError,
  PressjetTimeoutError,
  type HttpErrorCode,
  type PressjetErrorCode,
  type PressjetErrorFields,
} from "./errors.js";
export {
  Signing,
  type DecideRequest,
  type EnvelopeRequest,
  type OpenRequest,
  type PreparePdfRequest,
  type PrepareTemplateRequest,
  type SealRequest,
  type VerifyEnvelopeRequest,
  type ViewRequest,
  type VoidCopyRequest,
  type VoidRequest,
} from "./signing.js";
export type { FetchLike, RequestOptions } from "./http.js";
export { inspectionPointer } from "./inspection.js";
export type * from "./types.js";
export { DiagnosticCode } from "./types.js";
export { VERSION } from "./version.js";
