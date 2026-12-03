"use strict";

// Set this public origin and connect-src in index.html for your deployment.
const api = "http://127.0.0.1:8091/v1/signing/invitation";
const token = location.hash.slice(1);
const byId = (id) => document.getElementById(id);
let agreement;
let refreshTimer;

const labels = {
  open: "Waiting for the next signature.",
  finalizing: "All signatures are recorded. The signed copy is being prepared.",
  available: "The signed agreement is ready.",
  declined: "The agreement was declined.",
  revoked: "The sender canceled this request.",
  expired: "This request has expired.",
};

const roleLabels = {cliente: "Client", empresa: "Company"};

async function request(suffix = "", body) {
  const headers = { Authorization: `Bearer ${token}` };
  if (body !== undefined) headers["Content-Type"] = "application/json";
  const response = await fetch(api + suffix, {
    method: body === undefined ? "GET" : "POST",
    headers,
    body: body === undefined ? undefined : JSON.stringify(body),
    credentials: "omit",
    cache: "no-store",
  });
  if (!response.ok) {
    const code = (await response.json().catch(() => ({}))).error?.code;
    throw new Error(code === "consent_required" ? "Confirm that you agree to sign."
      : code === "signature_name_invalid" ? "Check the name to use on your signature."
      : code === "signature_initials_invalid" ? "Check the initials to use on the marked pages."
      : "This agreement or action is no longer available.");
  }
  return response;
}

function scheduleRefresh(delay) {
  clearTimeout(refreshTimer);
  refreshTimer = setTimeout(async () => {
    if (document.hidden) return scheduleRefresh(delay);
    try { await update(); }
    catch (error) {
      byId("refresh").hidden = false;
      byId("status").textContent = error.message;
      scheduleRefresh(10000);
    }
  }, delay);
}

async function update() {
  clearTimeout(refreshTimer);
  agreement = await (await request()).json();
  const canSign = agreement.status === "open" && !agreement.decision;
  byId("review").hidden = !canSign;
  byId("receipt").hidden = canSign;
  const fields = agreement.fields.filter((field) => field.role === agreement.role);
  const pages = [...new Set(fields.map((field) => field.page))];
  const role = roleLabels[agreement.role] ?? `Signer ${agreement.role.replace(/^signer-/, "")}`;
  byId("role").textContent = `${role} · Marks on pages ${pages.join(", ")}`;
  const needsInitials = fields.some((field) => field.mark === "initials");
  byId("initials-label").hidden = !needsInitials;
  byId("initials").required = needsInitials;
  byId("previous").textContent = agreement.priorAcceptance
    ? `${agreement.priorAcceptance.name} has already signed this version.` : "";
  byId("disclosure").textContent = agreement.consent;
  byId("receipt-id").textContent = agreement.decision ? `Receipt ${agreement.decision.receiptId}` : "";
  byId("final-files").hidden = agreement.status !== "available";
  byId("refresh").hidden = true;
  const status = canSign ? "Review the agreement before signing or declining." : labels[agreement.status];
  if (byId("status").textContent !== status) byId("status").textContent = status;
  if (agreement.decision && ["open", "finalizing"].includes(agreement.status)) scheduleRefresh(5000);
}

async function download(path, filename) {
  const blob = await (await request(path)).blob();
  const url = URL.createObjectURL(blob);
  const link = document.createElement("a");
  link.href = url;
  link.download = filename;
  link.click();
  setTimeout(() => URL.revokeObjectURL(url), 60_000);
}

function bind(element, event, action) {
  element.addEventListener(event, async (e) => {
    e.preventDefault();
    const buttons = element instanceof HTMLFormElement ? element.querySelectorAll("button") : [element];
    for (const button of buttons) button.disabled = true;
    try { await action(e); }
    catch (error) { byId("status").textContent = error.message; }
    finally { for (const button of buttons) button.disabled = false; }
  });
}

async function start() {
  if (!/^[A-Za-z0-9_-]{43}$/.test(token)) return;
  await update();
  if (!byId("review").hidden) {
    const pdf = URL.createObjectURL(await (await request("/original")).blob());
    byId("original").href = pdf;
    byId("pdf").src = pdf;
    byId("decision").hidden = false;
  }
}

bind(byId("decision"), "submit", async (event) => {
  const action = event.submitter.value;
  const accept = action === "accept";
  const receipt = await (await request("", {
    action,
    revisionId: agreement.revisionId,
    pdfSha256: agreement.pdfSha256,
    priorAcceptanceId: agreement.priorAcceptance?.receiptId ?? null,
    name: accept ? byId("name").value.trim() : null,
    initials: accept && byId("initials").required ? byId("initials").value.trim() : null,
    consent: accept && byId("consent").checked,
    consentVersion: accept ? agreement.consentVersion : null,
  })).json();
  byId("receipt-id").textContent = `Receipt ${receipt.receiptId}`;
  byId("review").hidden = true;
  byId("receipt").hidden = false;
  await update();
});

bind(byId("refresh"), "click", update);
bind(byId("final-pdf"), "click", () => download("/pdf", "signed-agreement.pdf"));
bind(byId("evidence"), "click", () => download("/evidence", "signing-evidence.p7m"));
start().catch((error) => { byId("status").textContent = error.message; });
