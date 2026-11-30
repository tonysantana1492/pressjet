"use strict";

const element = (id) => document.getElementById(id);
let credential;
let previewUrl;

const messages = {
  open: "Esperando la siguiente firma.",
  finalizing: "La última firma está registrada. Preparando la copia final.",
  available: "El contrato firmado y su justificante están disponibles.",
  declined: "Se rechazó el contrato.",
  revoked: "El remitente anuló la solicitud.",
  expired: "La solicitud ha vencido.",
  not_found: "El expediente o enlace ya no está disponible.",
  credential_invalid: "La clave del remitente no es válida.",
  signature_name_invalid: "Usa un nombre más corto o corrige los caracteres.",
  test_email_required: "Usa dos direcciones de prueba con un dominio terminado en .test.",
  consent_required: "Confirma que has revisado el contrato y aceptas firmarlo.",
  layout_invalid: "La plantilla tiene errores de maquetación.",
  incompatible_template: "Los campos de firma de la plantilla requieren corrección.",
};
const mailStates = {
  queued: "En cola",
  accepted: "Aceptado por el servidor de correo",
  failed: "Error de envío",
  skipped: "Cancelado",
};
function notice(text) { element("notice").textContent = text; }

async function request(path, options = {}) {
  const headers = {Authorization: `Bearer ${credential}`, ...options.headers};
  if (options.body) headers["Content-Type"] = "application/json";
  const response = await fetch(path, {...options, headers, cache: "no-store"});
  if (!response.ok) {
    const data = await response.json().catch(() => ({}));
    const code = data.error?.code;
    const details = data.error?.details;
    const suffix = typeof details === "string" ? ` ${details}` : "";
    throw new Error((messages[code] ?? `No se pudo completar la operación (${response.status}).`) + suffix);
  }
  return response;
}
async function json(path, options) { return (await request(path, options)).json(); }
async function showPdf(path) {
  if (previewUrl) URL.revokeObjectURL(previewUrl);
  previewUrl = URL.createObjectURL(await (await request(path)).blob());
  element("pdf").src = previewUrl;
}
async function download(path, file) {
  const blob = await (await request(path)).blob();
  const url = URL.createObjectURL(blob);
  const link = document.createElement("a");
  link.href = url;
  link.download = file;
  link.click();
  setTimeout(() => URL.revokeObjectURL(url), 60_000);
}
function bind(node, event, action) {
  node.addEventListener(event, async (e) => {
    e.preventDefault();
    const buttons = node instanceof HTMLFormElement ? node.querySelectorAll("button") : [node];
    for (const button of buttons) button.disabled = true;
    notice("");
    try { await action(); }
    catch (error) { notice(error.message); }
    finally { for (const button of buttons) button.disabled = false; }
  });
}
function downloads(base) {
  for (const button of document.querySelectorAll("[data-download]")) {
    const kind = button.dataset.download;
    bind(button, "click", () => download(`${base()}/${kind}`,
      kind === "pdf" ? "contrato-firmado.pdf" : "justificante.p7m"));
  }
}

function sender() {
  let revision;
  let intent;
  let previous;
  let templates;
  let id;
  bind(element("connect"), "submit", async () => {
    element("prepare").hidden = true;
    element("preview").hidden = true;
    element("tracking").hidden = true;
    element("invitation").removeAttribute("href");
    element("invitation").hidden = true;
    element("revoke").hidden = true;
    element("downloads").hidden = true;
    element("state").textContent = "";
    element("mail-status").hidden = true;
    element("mail-status").replaceChildren();
    id = undefined;
    credential = element("key").value.trim();
    templates = await json("/v1/signing/templates");
    const options = templates.map((template) => new Option(template.id, template.id));
    element("template").replaceChildren(...options);
    element("prepare").hidden = !templates.length;
    element("tracking").hidden = false;
    if (!templates.length) notice("Este proyecto aún no tiene plantillas de firma.");
  });
  bind(element("prepare"), "submit", async () => {
    element("preview").hidden = true;
    const templateId = element("template").value;
    const body = JSON.stringify({
      templateId, templateSha256: templates.find((template) => template.id === templateId).sha256,
      data: JSON.parse(element("data").value),
    });
    if (body !== previous) intent = crypto.randomUUID();
    previous = body;
    revision = await json("/v1/signing/revisions", {method: "POST", headers: {"Idempotency-Key": intent}, body});
    await showPdf(revision.pdfUrl);
    element("fields").textContent = revision.fields.map((field) => `${field.role} · Página ${field.page}`).join(" | ");
    element("preview").hidden = false;
  });
  bind(element("original"), "click", () => download(revision.pdfUrl, "contrato.pdf"));
  const base = () => `/v1/signing/envelopes/${encodeURIComponent(id)}`;
  const update = async () => {
    if (!id) throw new Error("Introduce el ID del expediente.");
    const data = await json(base());
    element("state").textContent = messages[data.status];
    const mailStatus = element("mail-status");
    mailStatus.replaceChildren(...data.participants.map((participant) => {
      const item = document.createElement("li");
      const invite = mailStates[participant.invitationEmailStatus] ?? "Esperando turno";
      const copy = mailStates[participant.completionEmailStatus];
      item.textContent = `${participant.email} · Invitación: ${invite}${copy ? ` · Copia: ${copy}` : ""}`;
      return item;
    }));
    mailStatus.hidden = !data.notifyByEmail;
    const link = element("invitation");
    link.hidden = !data.invitation;
    if (data.invitation) {
      link.href = data.invitation.url ?? data.invitation.path;
      link.textContent = `Abrir enlace de ${data.invitation.role}`;
    } else link.removeAttribute("href");
    element("downloads").hidden = data.status !== "available";
    element("revoke").hidden = data.status !== "open";
  };
  bind(element("send"), "submit", async () => {
    const result = await json("/v1/signing/envelopes", {method: "POST", body: JSON.stringify({
      revisionId: revision.revisionId, pdfSha256: revision.pdfSha256,
      recipients: [element("client").value, element("company").value],
    })});
    id = result.envelopeId;
    element("envelope").value = id;
    await update();
  });
  bind(element("resume"), "submit", async () => { id = element("envelope").value.trim(); await update(); });
  bind(element("refresh"), "click", update);
  bind(element("revoke"), "click", async () => {
    if (confirm("¿Anular las invitaciones de este contrato?")) {
      await json(`${base()}/revoke`, {method: "POST"});
      await update();
    }
  });
  downloads(base);
}

async function recipient() {
  credential = location.hash.slice(1);
  const base = "/v1/signing/invitation";
  let view;
  const update = async () => {
    view = await json(base);
    element("role").textContent = `Firmas como ${view.role}. Tu campo está en la página ${view.fields.find((field) => field.role === view.role).page}.`;
    element("prior").textContent = view.priorAcceptance ? `El cliente ${view.priorAcceptance.name} ya aceptó esta revisión.` : "";
    element("consent-text").textContent = view.consent;
    const canReview = view.status === "open" && !view.decision;
    element("decision").hidden = !canReview;
    element("pdf").hidden = !canReview;
    element("original").hidden = !["open", "finalizing", "available"].includes(view.status);
    element("refresh").hidden = !view.decision;
    element("downloads").hidden = view.status !== "available";
    element("receipt").textContent = view.decision ? `Recibo ${view.decision.receiptId}` : "";
    notice(view.decision || view.status !== "open" ? messages[view.status] : "");
    element("review").hidden = false;
  };
  const decide = async (action) => {
    const accept = action === "accept";
    const body = JSON.stringify({
      revisionId: view.revisionId, pdfSha256: view.pdfSha256, action,
      name: accept ? element("name").value.trim() : null,
      priorAcceptanceId: view.priorAcceptance?.receiptId ?? null,
      consentVersion: accept ? view.consentVersion : null,
      consent: accept && element("consent").checked,
    });
    const receipt = await json(base, {method: "POST", body});
    element("receipt").textContent = `Recibo ${receipt.receiptId}`;
    element("decision").hidden = true;
    await update();
  };
  bind(element("decision"), "submit", () => decide("accept"));
  bind(element("decline"), "click", () => decide("decline"));
  bind(element("refresh"), "click", update);
  bind(element("original"), "click", () => download(`${base}/original`, "contrato.pdf"));
  downloads(() => base);
  await update();
  if (!element("pdf").hidden) await showPdf(`${base}/original`);
}

if (element("sender")) sender();
if (element("recipient")) recipient().catch((error) => notice(error.message));
