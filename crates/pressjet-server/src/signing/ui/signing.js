"use strict";

const element = (id) => document.getElementById(id);
let credential;
let previewUrl;
let actionPending = false;
const panelSession = "/v1/signing/panel-session";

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
  test_email_required: "Use test email addresses ending in .test.",
  signer_count_invalid: "The agreement has an invalid number of signers.",
  recipient_count_mismatch: "Enter the email address for every signer shown in the agreement.",
  waiting_for_previous_signer: "This invitation opens when the previous signer accepts.",
  signature_initials_invalid: "Enter initials that fit in the marked boxes.",
  consent_required: "Confirm that you have reviewed the agreement and agree to sign it.",
  layout_invalid: "The template has layout errors.",
  distinct_recipients_required: "Enter a different email address for each signer.",
  revision_already_sent: "This agreement was already sent to different recipients. Review the details to prepare a new revision.",
  incompatible_template: "Fix the signature fields in this template.",
};
const mailStates = {
  queued: "Queued",
  accepted: "Accepted by the mail server",
  failed: "Delivery failed",
  skipped: "Canceled",
};
const signInProblems = {
  panel_link_invalid: ["This link has expired or was already used.",
    "Open a new sign-in link from your account or ask your project admin to create one."],
  invalid_sign_in_link: ["Check your sign-in link",
    "Paste the full PressJet sign-in link or the 32-character code after #login=."],
  panel_session_required: ["Your session has ended.",
    "Use a fresh sign-in link to open your workspace again."],
  panel_cookie_required: ["Your browser did not keep the sign-in session.",
    "Open PressJet in a browser tab with cookies enabled and use a fresh sign-in link."],
  credential_invalid: ["That API key did not match a project.",
    "Check that you copied the full PressJet API key for this project, or use a sign-in link."],
  signing_permission_required: ["This API key cannot open the signing panel.",
    "Ask your project admin for a signing link or an API key with access to signing."],
};
function roleLabel(role) {
  if (role === "cliente") return "Client";
  if (role === "empresa") return "Company";
  return `Signer ${role.replace(/^signer-/, "")}`;
}

function placements(fields) {
  return ["signature", "initials"].flatMap((mark) => {
    const pages = [...new Set(fields.filter((field) => (field.mark ?? "signature") === mark)
      .map((field) => field.page))];
    const label = mark === "signature" ? "Signature" : "Initials";
    return pages.length ? [`${label} · page${pages.length === 1 ? "" : "s"} ${pages.join(", ")}`] : [];
  }).join(" · ");
}
function notice(text) { element("notice").textContent = text; }

async function request(path, options = {}) {
  const headers = {...options.headers};
  if ((element("sender") || element("workspace")) && options.method && options.method !== "GET") {
    headers["X-PressJet-Panel"] = "1";
  }
  if (credential && !headers.Authorization) headers.Authorization = `Bearer ${credential}`;
  if (options.body) headers["Content-Type"] = "application/json";
  const response = await fetch(path, {...options, headers, mode: "same-origin", cache: "no-store"});
  if (!response.ok) {
    const data = await response.json().catch(() => ({}));
    const code = data.error?.code;
    const details = data.error?.details;
    const suffix = typeof details === "string" ? ` ${details}` : "";
    throw Object.assign(new Error((messages[code] ?? `Something went wrong (${response.status}).`) + suffix), {status: response.status, code});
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
function bind(node, event, action, feedback = (error) => notice(error?.message ?? "")) {
  node.addEventListener(event, async (e) => {
    e.preventDefault();
    if (actionPending) return;
    actionPending = true;
    const buttons = node instanceof HTMLFormElement ? node.querySelectorAll("button") : [node];
    for (const button of buttons) button.disabled = true;
    feedback();
    try { await action(); }
    catch (error) { feedback(error); }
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

function workspace() {
  bind(element("workspace-sign-out"), "click", async () => {
    await request(panelSession, {method: "DELETE"});
    location.replace("/?next=workspace");
  });
}

function sender() {
  let draft;
  let intent;
  let previous;
  let template;
  let templates = [];
  let id;
  let loginTicket;
  const next = location.pathname === "/" ? new URLSearchParams(location.search).get("next") : null;
  const destination = new Map([["workspace", "/workspace"], ["signing", "/workspace/signing"]]).get(next);
  if (destination === "/workspace") element("enter").textContent = "Continue to workspace";
  const base = () => `/v1/signing/envelopes/${encodeURIComponent(id)}`;
  const show = (active) => {
    for (const step of ["access", "compose", "preview", "tracking"]) {
      element(step).hidden = step !== active;
    }
    element("sender").classList.toggle("sign-in-view", active === "access");
    element("workspace-header").hidden = active === "access";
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
        link.textContent = `Open invitation for ${roleLabel(data.invitation.role)}`;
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
    if (destination) {
      await json(panelSession);
      location.replace(destination);
      return;
    }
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
  const signInFeedback = (error) => {
    element("sign-in-feedback").hidden = !error;
    if (!error) return;
    const browserBlocked = error.status === 403 && !signInProblems[error.code];
    const [title, detail] = signInProblems[error.code] ?? (browserBlocked
      ? ["This preview blocked sign-in",
        "Open the panel in a browser tab and paste a fresh sign-in link. If the problem continues, share the reference below with your project admin."]
      : ["Could not connect to PressJet",
        "Check your connection and try again. If the problem continues, share the reference below with your project admin."]);
    element("sign-in-error-title").textContent = title;
    element("sign-in-error").textContent = detail;
    const reference = element("sign-in-reference");
    reference.textContent = error.status
      ? `HTTP ${error.status}${error.code ? ` · ${error.code}` : ""}` : "";
    reference.hidden = !reference.textContent;
    const newTab = element("sign-in-new-tab");
    newTab.href = location.pathname + (loginTicket ? `#login=${encodeURIComponent(loginTicket)}` : "");
    newTab.hidden = !browserBlocked;
  };
  const showSignIn = (confirmProject = false) => {
    element("sign-in-loading").hidden = true;
    element("link-access").hidden = !confirmProject;
    element("sign-in-options").hidden = confirmProject;
  };
  const checkLink = async (ticket) => {
    loginTicket = ticket;
    const info = await json("/v1/signing/panel-links/inspect", {
      method: "POST", body: JSON.stringify({ticket}),
    });
    element("link-project").textContent = info.project;
    element("login-link").value = "";
    showSignIn(true);
    element("enter").focus();
  };
  const ticketFromHash = (hash) => {
    const params = new URLSearchParams(hash.slice(1));
    return params.get("login") ?? params.get("entrar");
  };
  const ticketFromInput = (input) => {
    if (/^[\w-]{32}$/.test(input)) return input;
    if (input.startsWith("#")) return ticketFromHash(input);
    try {
      const url = new URL(input);
      return ["http:", "https:"].includes(url.protocol) ? ticketFromHash(url.hash) : null;
    } catch {
      return null;
    }
  };
  bind(element("link-form"), "submit", async () => {
    const ticket = ticketFromInput(element("login-link").value.trim());
    if (!ticket || !/^[\w-]{32}$/.test(ticket)) {
      throw Object.assign(new Error(), {code: "invalid_sign_in_link"});
    }
    await checkLink(ticket);
  }, signInFeedback);
  bind(element("different-link"), "click", () => {
    loginTicket = undefined;
    showSignIn();
    element("login-link").focus();
  }, signInFeedback);
  const finishSignIn = async () => {
    try {
      await enterProject();
    } catch (error) {
      showSignIn();
      if (error.code === "panel_session_required") error.code = "panel_cookie_required";
      throw error;
    }
  };
  bind(element("connect"), "submit", async () => {
    await json(panelSession, {
      method: "POST", headers: {Authorization: `Bearer ${element("key").value.trim()}`},
    });
    element("key").value = "";
    await finishSignIn();
  }, signInFeedback);
  bind(element("enter"), "click", async () => {
    try {
      await json(panelSession, {method: "POST", body: JSON.stringify({ticket: loginTicket})});
    } catch (error) {
      if (error.status === 401) {
        loginTicket = undefined;
        showSignIn();
      }
      throw error;
    }
    loginTicket = undefined;
    await finishSignIn();
  }, signInFeedback);
  bind(element("switch-project"), "click", async () => {
    await request(panelSession, {method: "DELETE"});
    if (location.pathname === "/workspace/signing") {
      location.replace("/?next=workspace");
      return;
    }
    resetTracking();
    id = undefined;
    credential = undefined;
    clearPreview();
    draft = undefined;
    previous = undefined;
    element("prepare").reset();
    element("recipients").replaceChildren();
    element("template-fields").replaceChildren();
    element("template").replaceChildren();
    element("envelope").value = "";
    element("api-access").open = false;
    signInFeedback();
    showSignIn();
    show("access");
    element("login-link").focus();
  });
  bind(element("prepare"), "submit", async () => {
    const data = Array.isArray(template.textFields)
      ? Object.fromEntries([...element("template-fields").querySelectorAll("textarea")].map((input) => [input.name, input.value.trim()]))
      : JSON.parse(element("data").value);
    const body = JSON.stringify({templateId: template.id, templateSha256: template.sha256, data});
    if (body !== previous) intent = crypto.randomUUID();
    previous = body;
    const revision = await json("/v1/signing/revisions", {method: "POST", headers: {"Idempotency-Key": intent}, body});
    await showPdf(revision.pdfUrl);
    const roles = [...new Set(revision.fields.map((field) => field.role))];
    const recipients = element("recipients");
    const previousEmails = new Map([...recipients.querySelectorAll("input")]
      .map((input) => [input.name, input.value]));
    recipients.replaceChildren(...roles.map((role) => {
      const label = document.createElement("label");
      label.textContent = `${roleLabel(role)} email`;
      const input = document.createElement("input");
      input.type = "email";
      input.name = role;
      input.maxLength = 254;
      input.required = true;
      input.value = previousEmails.get(role) ?? "";
      const pages = document.createElement("small");
      pages.textContent = placements(revision.fields.filter((field) => field.role === role));
      label.append(input, pages);
      return label;
    }));
    draft = {revision};
    show("preview");
    element("preview-heading").focus();
  });
  bind(element("edit"), "click", () => show("compose"));
  bind(element("original"), "click", () => download(draft.revision.pdfUrl, "agreement.pdf"));
  bind(element("recipients-form"), "submit", async () => {
    const {revision} = draft;
    const recipients = [...element("recipients").querySelectorAll("input")]
      .map((input) => input.value.trim());
    if (new Set(recipients.map((email) => email.toLowerCase())).size !== recipients.length) {
      throw new Error(messages.distinct_recipients_required);
    }
    let result;
    try {
      result = await json("/v1/signing/envelopes", {method: "POST", body: JSON.stringify({
        revisionId: revision.revisionId, pdfSha256: revision.pdfSha256, recipients,
      })});
    } catch (error) {
      if (error.code === "revision_already_sent") previous = undefined;
      throw error;
    }
    clearPreview();
    await track(result.envelopeId);
  });
  bind(element("new"), "click", () => {
    resetTracking();
    draft = undefined;
    previous = undefined;
    element("prepare").reset();
    element("recipients").replaceChildren();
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
  window.addEventListener("hashchange", () => {
    if (ticketFromHash(location.hash)) location.reload();
  });
  async function start() {
    const ticket = ticketFromHash(location.hash);
    if (ticket) {
      history.replaceState(null, "", location.pathname + location.search);
      try {
        await checkLink(ticket);
        return;
      } catch (error) {
        if (error.code !== "panel_link_invalid") throw error;
        loginTicket = undefined;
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
    showSignIn();
    if (error.code !== "panel_session_required") signInFeedback(error);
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
      const fields = view.fields.filter((field) => field.role === view.role);
      element("role").textContent = `${roleLabel(view.role)} · ${placements(fields)}`;
      const needsInitials = fields.some((field) => field.mark === "initials");
      element("initials-field").hidden = !needsInitials;
      element("initials").required = needsInitials;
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
      initials: accept && element("initials").required ? element("initials").value.trim() : null,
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

if (location.pathname === "/workspace" || location.pathname === "/workspace/signing") {
  window.addEventListener("pageshow", (event) => {
    if (event.persisted) location.reload();
  });
}
if (element("workspace")) workspace();
if (element("sender")) sender();
if (element("recipient")) recipient().catch((error) => notice(error.message));
