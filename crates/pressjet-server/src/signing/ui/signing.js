"use strict";

const element = (id) => document.getElementById(id);
let credential;
let previewUrl;
let actionPending = false;

const messages = {
  open: "Waiting for the next signature.",
  finalizing: "All signatures are recorded. The signed copy is being prepared.",
  available: "The signed agreement and signing evidence are ready.",
  declined: "The agreement was declined.",
  revoked: "The sender canceled this request.",
  expired: "This request has expired.",
  not_found: "This agreement or link is no longer available.",
  panel_link_invalid: "This sign-in link has expired or was already used.",
  panel_session_required: "Your session has ended. Sign in again.",
  panel_origin_required: "Open your sign-in link in a browser tab to continue.",
  credential_invalid: "The project API key is invalid.",
  signature_name_invalid: "Enter a shorter name or remove unsupported characters.",
  test_email_required: "Use two test email addresses ending in .test.",
  consent_required: "Confirm that you have reviewed the agreement and agree to sign it.",
  layout_invalid: "The template has layout errors.",
  two_distinct_recipients_required: "Enter two different email addresses.",
  revision_already_sent: "This agreement was already sent to different recipients. Review the details to prepare a new revision.",
  incompatible_template: "Fix the signature fields in this template.",
};
const mailStates = {
  queued: "Queued",
  accepted: "Accepted by the mail server",
  failed: "Delivery failed",
  skipped: "Canceled",
};
const roleLabels = {cliente: "Client", empresa: "Company"};
function notice(text) { element("notice").textContent = text; }

async function request(path, options = {}) {
  const headers = {...options.headers};
  if (credential && !headers.Authorization) headers.Authorization = `Bearer ${credential}`;
  if (options.body) headers["Content-Type"] = "application/json";
  const response = await fetch(path, {...options, headers, cache: "no-store"});
  if (!response.ok) {
    const data = await response.json().catch(() => ({}));
    const code = data.error?.code;
    const details = data.error?.details;
    const suffix = typeof details === "string" ? ` ${details}` : "";
    throw Object.assign(new Error((messages[code] ?? `Something went wrong (${response.status}).`) + suffix), {status: response.status});
  }
  return response;
}
async function json(path, options) { return (await request(path, options)).json(); }
function clearPreview() {
  if (previewUrl) URL.revokeObjectURL(previewUrl);
  previewUrl = undefined;
  element("pdf").removeAttribute("src");
}
async function showPdf(path) {
  const bytes = await (await request(path)).blob();
  clearPreview();
  previewUrl = URL.createObjectURL(bytes);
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
    if (actionPending) return;
    actionPending = true;
    const buttons = node instanceof HTMLFormElement ? node.querySelectorAll("button") : [node];
    for (const button of buttons) button.disabled = true;
    notice("");
    try { await action(); }
    catch (error) { notice(error.message); }
    finally {
      actionPending = false;
      for (const button of buttons) button.disabled = false;
    }
  });
}
function downloads(base) {
  for (const button of document.querySelectorAll("[data-download]")) {
    const kind = button.dataset.download;
    bind(button, "click", () => download(`${base()}/${kind}`,
      kind === "pdf" ? "signed-agreement.pdf" : "signing-evidence.p7m"));
  }
}

function monitor(read, render, onError) {
  let timer;
  let generation = 0;
  const stop = () => {
    clearTimeout(timer);
    generation++;
  };
  async function tick(current, background) {
    let delay = 5000;
    if (!background || !document.hidden) {
      try {
        const data = await read();
        if (current !== generation) return;
        const keepWatching = await render(data);
        if (current !== generation || !keepWatching) return;
      } catch (error) {
        if (current !== generation) return;
        onError(error);
        if (error.status >= 400 && error.status < 500 && ![408, 429].includes(error.status)) return;
        delay = 10000;
      }
    }
    timer = setTimeout(() => tick(current, true), delay);
  }
  return {stop, start() { stop(); return tick(generation, false); }};
}

function sender() {
  let draft;
  let intent;
  let previous;
  let template;
  let templates = [];
  let id;
  let loginTicket;
  const base = () => `/v1/signing/envelopes/${encodeURIComponent(id)}`;
  const show = (active) => {
    for (const step of ["access", "compose", "preview", "tracking"]) {
      element(step).hidden = step !== active;
    }
    element("switch-project").hidden = active === "access";
    element("resume-tools").hidden = active === "access";
  };
  const useTemplate = () => {
    template = templates.find((entry) => entry.id === element("template").value);
    const inputs = (template?.textFields ?? []).map((key) => {
      const label = document.createElement("label");
      const readable = key.replace(/[_-]+/g, " ");
      label.textContent = key === "clausulas"
        ? "Agreement terms"
        : readable.charAt(0).toUpperCase() + readable.slice(1);
      const input = document.createElement("textarea");
      input.name = key;
      input.rows = key === "clausulas" ? 5 : 2;
      input.required = true;
      label.append(input);
      return label;
    });
    const fields = element("template-fields");
    fields.replaceChildren(...inputs);
    fields.hidden = !inputs.length;
    element("json-field").hidden = !template || Array.isArray(template.textFields);
    element("data").required = !element("json-field").hidden;
  };
  const follow = monitor(
    () => json(base()),
    (data) => {
      element("refresh").hidden = true;
      const state = element("state");
      const waiting = data.participants.find((participant) => !participant.decision);
      const copy = data.status === "open" && waiting
        ? `Waiting for ${waiting.email} to sign.`
        : messages[data.status];
      if (state.textContent !== copy) state.textContent = copy;
      const mailStatus = element("mail-status");
      mailStatus.replaceChildren(...data.participants.map((participant) => {
        const item = document.createElement("li");
        const invite = mailStates[participant.invitationEmailStatus] ?? "Waiting for previous signer";
        const copy = mailStates[participant.completionEmailStatus];
        item.textContent = `${participant.email} · Invitation: ${invite}${copy ? ` · Signed copy: ${copy}` : ""}`;
        return item;
      }));
      mailStatus.hidden = !data.notifyByEmail;
      const link = element("invitation");
      link.hidden = !data.invitation;
      if (data.invitation) {
        link.href = data.invitation.url ?? data.invitation.path;
        link.textContent = `Open ${roleLabels[data.invitation.role].toLowerCase()} invitation`;
      } else link.removeAttribute("href");
      element("downloads").hidden = data.status !== "available";
      element("revoke").hidden = data.status !== "open";
      return data.status === "open" || data.status === "finalizing"
        || (data.status === "available" && data.participants.some((p) => p.completionEmailStatus === "queued"));
    },
    (error) => {
      element("refresh").hidden = false;
      element("state").textContent = error.message;
    },
  );
  const resetTracking = () => {
    follow.stop();
    element("state").textContent = "";
    for (const field of ["invitation", "revoke", "downloads", "mail-status", "refresh"]) {
      element(field).hidden = true;
    }
    element("invitation").removeAttribute("href");
  };
  const track = async (envelope) => {
    resetTracking();
    id = envelope;
    element("envelope").value = id;
    element("resume-tools").open = false;
    show("tracking");
    element("tracking-heading").focus();
    await follow.start();
  };

  element("template").addEventListener("change", useTemplate);
  const enterProject = async () => {
    templates = await json("/v1/signing/templates");
    const options = templates.map((entry) => new Option(
      entry.id === "servicio" ? "Service agreement" : entry.id, entry.id,
    ));
    element("template").replaceChildren(...options);
    element("template-choice").hidden = templates.length === 1;
    element("prepare").hidden = !templates.length;
    useTemplate();
    show("compose");
    if (!templates.length) notice("This project has no signing templates yet.");
  };
  const openSession = "/v1/signing/panel-session";
  bind(element("connect"), "submit", async () => {
    await json(openSession, {
      method: "POST", headers: {Authorization: `Bearer ${element("key").value.trim()}`},
    });
    element("key").value = "";
    await enterProject();
  });
  bind(element("enter"), "click", async () => {
    try {
      await json(openSession, {method: "POST", body: JSON.stringify({ticket: loginTicket})});
    } catch (error) {
      if (error.status === 401) {
        element("link-access").hidden = true;
        element("sign-in-options").hidden = false;
      }
      throw error;
    }
    loginTicket = undefined;
    element("link-access").hidden = true;
    await enterProject();
  });
  bind(element("switch-project"), "click", async () => {
    await request(openSession, {method: "DELETE"});
    resetTracking();
    id = undefined;
    credential = undefined;
    clearPreview();
    draft = undefined;
    previous = undefined;
    element("prepare").reset();
    element("template-fields").replaceChildren();
    element("template").replaceChildren();
    element("envelope").value = "";
    element("sign-in-options").hidden = false;
    show("access");
    element("sign-in-options").querySelector("summary").focus();
  });
  bind(element("prepare"), "submit", async () => {
    const recipients = [element("client").value.trim(), element("company").value.trim()];
    if (recipients[0].toLowerCase() === recipients[1].toLowerCase()) {
      throw new Error(messages.two_distinct_recipients_required);
    }
    const data = Array.isArray(template.textFields)
      ? Object.fromEntries([...element("template-fields").querySelectorAll("textarea")].map((input) => [input.name, input.value.trim()]))
      : JSON.parse(element("data").value);
    const body = JSON.stringify({templateId: template.id, templateSha256: template.sha256, data});
    const requestKey = JSON.stringify([body, recipients]);
    if (requestKey !== previous) intent = crypto.randomUUID();
    previous = requestKey;
    const revision = await json("/v1/signing/revisions", {method: "POST", headers: {"Idempotency-Key": intent}, body});
    await showPdf(revision.pdfUrl);
    draft = {revision, recipients};
    element("summary").replaceChildren(...recipients.map((email, index) => {
      const item = document.createElement("li");
      const role = index === 0 ? "cliente" : "empresa";
      const field = revision.fields.find((field) => field.role === role);
      item.textContent = `${email} · ${roleLabels[role]} · Page ${field.page}`;
      return item;
    }));
    show("preview");
    element("preview-heading").focus();
  });
  bind(element("edit"), "click", () => show("compose"));
  bind(element("original"), "click", () => download(draft.revision.pdfUrl, "agreement.pdf"));
  bind(element("send"), "click", async () => {
    const {revision, recipients} = draft;
    const result = await json("/v1/signing/envelopes", {method: "POST", body: JSON.stringify({
      revisionId: revision.revisionId, pdfSha256: revision.pdfSha256, recipients,
    })});
    clearPreview();
    await track(result.envelopeId);
  });
  bind(element("new"), "click", () => {
    resetTracking();
    draft = undefined;
    previous = undefined;
    element("prepare").reset();
    useTemplate();
    show("compose");
  });
  bind(element("resume"), "submit", () => track(element("envelope").value.trim()));
  bind(element("refresh"), "click", () => follow.start());
  bind(element("revoke"), "click", async () => {
    if (confirm("Cancel the signature request for this agreement?")) {
      await json(`${base()}/revoke`, {method: "POST"});
      await follow.start();
    }
  });
  downloads(base);
  const ticketFromLink = () => {
    const params = new URLSearchParams(location.hash.slice(1));
    return params.get("login") ?? params.get("entrar");
  };
  window.addEventListener("hashchange", () => {
    if (ticketFromLink()) location.reload();
  });
  async function start() {
    loginTicket = ticketFromLink();
    if (loginTicket) {
      history.replaceState(null, "", location.pathname + location.search);
      try {
        const info = await json("/v1/signing/panel-links/inspect", {
          method: "POST", body: JSON.stringify({ticket: loginTicket}),
        });
        element("link-project").textContent = `Project: ${info.project}`;
        element("link-access").hidden = false;
        return;
      } catch (error) {
        if (error.status !== 401) throw error;
        try {
          await enterProject();
          notice("That sign-in link is no longer active. Your current session is still active.");
          return;
        } catch {
          throw error;
        }
      }
    }
    await enterProject();
  }
  start().catch((error) => {
    if (error.status !== 401 || loginTicket) notice(error.message);
    element("sign-in-options").hidden = false;
  });
}

async function recipient() {
  credential = location.hash.slice(1);
  const base = "/v1/signing/invitation";
  let view;
  let pdfReady = false;
  const follow = monitor(
    () => json(base),
    async (data) => {
      view = data;
      element("role").textContent = `You are signing as the ${roleLabels[view.role].toLowerCase()}. Your signature goes on page ${view.fields.find((field) => field.role === view.role).page}.`;
      element("prior").textContent = view.priorAcceptance ? `${view.priorAcceptance.name} has already signed this version.` : "";
      element("consent-text").textContent = view.consent;
      const canReview = view.status === "open" && !view.decision;
      element("decision").hidden = !canReview || !pdfReady;
      element("pdf").hidden = !canReview;
      element("original").hidden = !["open", "finalizing", "available"].includes(view.status);
      element("refresh").hidden = true;
      element("downloads").hidden = view.status !== "available";
      element("receipt").textContent = view.decision ? `Receipt ${view.decision.receiptId}` : "";
      const status = canReview ? "" : (messages[view.status] ?? "");
      if (element("notice").textContent !== status) notice(status);
      element("review").hidden = false;
      if (canReview && !pdfReady) {
        await showPdf(`${base}/original`);
        pdfReady = true;
        element("decision").hidden = false;
      }
      return !!view.decision && (view.status === "open" || view.status === "finalizing");
    },
    (error) => { element("refresh").hidden = false; notice(error.message); },
  );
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
    element("receipt").textContent = `Receipt ${receipt.receiptId}`;
    element("decision").hidden = true;
    await follow.start();
  };
  bind(element("decision"), "submit", () => decide("accept"));
  bind(element("decline"), "click", () => decide("decline"));
  bind(element("refresh"), "click", () => follow.start());
  bind(element("original"), "click", () => download(`${base}/original`, "agreement.pdf"));
  downloads(() => base);
  await follow.start();
}

if (element("sender")) sender();
if (element("recipient")) recipient().catch((error) => notice(error.message));
