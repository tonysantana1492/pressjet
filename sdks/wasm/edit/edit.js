import { getRenderer } from "../browser/index.js";
import { load } from "./load-editor.js";

// Importing this entry point does not instantiate the editor or the printer.
let pending;
function editor() {
  if (pending) return pending;
  const attempt = load().catch(error => {
    if (pending === attempt) pending = undefined;
    throw error;
  });
  pending = attempt;
  return attempt;
}

// Applications may overlap compilation with a file picker or an idle period.
export async function prepareEditor({ marks = false } = {}) {
  if (marks) await Promise.all([editor(), getRenderer()]);
  else await editor();
}

// In-flight calls retain their renderer. The host decides when to collect it.
export function releaseEditor() {
  pending = undefined;
}

export async function readForm(pdf) {
  return (await editor()).readForm(pdf);
}
export async function inspectPdf(pdf) {
  return (await editor()).inspectPdf(pdf);
}
export async function extractAttachment(pdf, name) {
  return (await editor()).extractAttachment(pdf, name);
}
export async function editPdf(pdf, edits) {
  // Only rich marks use the printer. Overlap its cold compilation with
  // the editor's instead of requesting it after the first PDF parse.
  if (Array.isArray(edits?.marks) && edits.marks.length) {
    const [ready] = await Promise.all([editor(), getRenderer()]);
    return ready.editPdf(pdf, edits);
  }
  return (await editor()).editPdf(pdf, edits);
}
