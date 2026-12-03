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
    element("flow").hidden = active === "access";
    element("resume-tools").hidden = active === "access";
    const order = ["compose", "preview", "tracking"];
    for (const step of element("steps").children) {
      const at = order.indexOf(step.dataset.step);
      const now = order.indexOf(active);
      step.className = at < now ? "done" : at === now ? "now" : "";
      if (at === now) step.setAttribute("aria-current", "step"); else step.removeAttribute("aria-current");
    }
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
      const people = element("mail-status");
      const signed = data.participants.filter((participant) => participant.decision?.action === "accept").length;
      const progress = element("progress");
      progress.hidden = false;
      element("progress-bar").style.setProperty("width", `${Math.round(signed / Math.max(1, data.participants.length) * 100)}%`);
      element("progress-text").textContent = `${signed} of ${data.participants.length} signed`;
      element("sent-banner").hidden = data.status !== "open";
      people.replaceChildren(...data.participants.map((participant, index) => {
        const item = document.createElement("li");
        const decision = participant.decision?.action;
        const turn = data.status === "open" && participant === waiting;
        item.className = `person${!decision && !turn ? " later" : ""}`;
        const avatar = document.createElement("span");
        avatar.className = `avatar ${decision === "accept" ? "done" : `c${index % 5}`}`;
        avatar.textContent = participant.email.slice(0, 2).toUpperCase();
        const who = document.createElement("div");
        who.className = "who";
        const name = document.createElement("b");
        name.textContent = participant.email;
        const detail = document.createElement("span");
        const invite = mailStates[participant.invitationEmailStatus];
        const copy = mailStates[participant.completionEmailStatus];
        detail.textContent = `${roleLabel(participant.role)} · signs ${index + 1}${["st", "nd", "rd"][index] ?? "th"}`
          + (data.notifyByEmail ? ` · Invitation: ${invite ?? "waits for the previous signer"}${copy ? ` · Signed copy: ${copy}` : ""}` : "");
        who.append(name, detail);
        const pill = document.createElement("span");
        const [label, tone] = decision === "accept" ? ["Signed", "good"] : decision === "decline" ? ["Declined", "bad"]
          : turn ? ["Their turn", "warn"] : data.status === "open" ? ["Not yet", ""] : ["Closed", ""];
        pill.className = `pill ${tone}`;
        pill.textContent = label;
        item.append(avatar, who, pill);
        return item;
      }));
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
    element("mail-status").replaceChildren();
    element("progress").hidden = true;
    for (const field of ["invitation", "revoke", "downloads", "refresh"]) {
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
    recipients.replaceChildren(...roles.map((role, index) => {
      const label = document.createElement("label");
      label.className = "recipient-card";
      const avatar = document.createElement("span");
      avatar.className = `avatar c${index % 5}`;
      avatar.textContent = String(index + 1);
      avatar.setAttribute("aria-hidden", "true");
      const title = document.createElement("span");
      title.className = "role";
      title.textContent = `${roleLabel(role)} email`;
      const input = document.createElement("input");
      input.type = "email";
      input.name = role;
      input.maxLength = 254;
      input.required = true;
      input.placeholder = "name@company.com";
      input.value = previousEmails.get(role) ?? "";
      const pages = document.createElement("small");
      pages.className = "where";
      pages.textContent = `Signs ${index + 1}${["st", "nd", "rd"][index] ?? "th"} · ${placements(revision.fields.filter((field) => field.role === role))}`;
      label.append(avatar, title, pages, input);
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

function initialsOf(name) {
  return name.trim().split(/\s+/).filter(Boolean).map((word) => word[0]).join("").slice(0, 3).toUpperCase();
}
function pageList(pages) {
  if (pages.length === 1) return `page ${pages[0]}`;
  return `pages ${pages.slice(0, -1).join(", ")} and ${pages[pages.length - 1]}`;
}

async function recipient() {
  credential = location.hash.slice(1);
  const base = "/v1/signing/invitation";
  let view;
  let pdfReady = false;
  let reviewing = false;
  let sealing = false;
  let initialsEdited = false;
  const screens = ["loading", "intro", "review", "sealing", "outcome"];
  const showView = (name) => {
    for (const screen of screens) element(screen).hidden = screen !== name;
    document.body.dataset.view = name;
  };
  const sheet = element("sheet");
  const menu = element("menu");
  const closeDialogs = () => {
    if (sheet.open) sheet.close();
    if (menu.open) menu.close();
  };
  const heading = (title, rest) => {
    const em = document.createElement("em");
    em.textContent = rest;
    element("outcome-title").replaceChildren(title, em);
  };
  const outcome = ({art, title, rest, body, card, downloads: files = false, receipt = true}) => {
    closeDialogs();
    element("hero").replaceChildren(element(`art-${art}`).content.cloneNode(true));
    heading(title, rest);
    element("outcome-body").textContent = body;
    const box = element("outcome-card");
    box.replaceChildren(...(card ?? []));
    box.hidden = !card?.length;
    element("receipt").textContent = receipt && view?.decision?.receiptId ? `Receipt ${view.decision.receiptId}` : "";
    element("downloads").hidden = !files;
    showView("outcome");
  };
  const mine = () => view.fields.filter((field) => field.role === view.role);
  const groups = () => ["initials", "signature"].map((mark) => ({
    mark,
    pages: [...new Set(mine().filter((field) => (field.mark ?? "signature") === mark).map((field) => field.page))]
      .sort((a, b) => a - b),
  })).filter((group) => group.pages.length);
  const timeline = (rows) => {
    const list = document.createElement("ol");
    list.className = "timeline";
    list.append(...rows.map(([initials, tone, name, detail, pill, now]) => {
      const item = document.createElement("li");
      if (now) item.className = "now";
      const avatar = document.createElement("span");
      avatar.className = `avatar ${tone}`;
      avatar.textContent = initials;
      const who = document.createElement("div");
      who.className = "who";
      const b = document.createElement("b");
      b.textContent = name;
      const span = document.createElement("span");
      span.textContent = detail;
      who.append(b, span);
      const tag = document.createElement("span");
      tag.className = `pill ${pill[1]}`;
      tag.textContent = pill[0];
      item.append(avatar, who, tag);
      return item;
    }));
    return [list];
  };
  const fillReview = () => {
    const fields = mine();
    const parts = groups();
    const pages = Array.isArray(view.pages) ? view.pages.length : new Set(view.fields.map((field) => field.page)).size;
    element("stat-pages").textContent = String(pages);
    element("stat-places").textContent = String(fields.length);
    element("stat-places-label").textContent = fields.length === 1 ? "place to sign" : "places to sign";
    const prior = view.priorAcceptance;
    element("intro-lede").textContent = prior
      ? `${prior.name} has already signed. Read it, then add your name in ${fields.length === 1 ? "one place" : `${fields.length} places`}.`
      : `Read it, then add your name in ${fields.length === 1 ? "one place" : `${fields.length} places`}. It takes about a minute.`;
    element("role").textContent = `Signing as ${roleLabel(view.role)} · ${pages} ${pages === 1 ? "page" : "pages"}`;
    element("ring-label").textContent = String(fields.length);
    element("ring").setAttribute("aria-label", `${fields.length} places to sign`);
    const priorChip = element("prior");
    priorChip.hidden = !prior;
    if (prior) priorChip.textContent = `${prior.name} has already signed this version`;
    element("places").replaceChildren(...parts.map((group, index) => {
      const item = document.createElement("li");
      item.className = "place";
      const n = document.createElement("span");
      n.className = "n";
      n.textContent = String(index + 1);
      const what = document.createElement("span");
      what.className = "what";
      what.textContent = group.mark === "signature" ? "Your signature" : "Your initials";
      const where = document.createElement("span");
      where.className = "where";
      where.textContent = pageList(group.pages);
      item.append(n, what, where);
      return item;
    }));
    const all = [...new Set(fields.map((field) => field.page))].sort((a, b) => a - b);
    element("dock-kicker").textContent = `${fields.length} ${fields.length === 1 ? "place" : "places"} · ${pageList(all)}`;
    element("dock-title").textContent = "Add your name and sign";
    const needsInitials = fields.some((field) => field.mark === "initials");
    element("initials-field").hidden = !needsInitials;
    element("initials").required = needsInitials;
    element("preview-initials").hidden = !needsInitials;
    element("consent-text").textContent = view.consent;
  };
  const updatePreview = () => {
    const name = element("name").value.trim();
    if (!initialsEdited) element("initials").value = initialsOf(name);
    element("preview-name").textContent = name || "Your name";
    element("preview-initials").textContent = element("initials").value.trim() || "";
    const ready = name && element("consent").checked && (!element("initials").required || element("initials").value.trim());
    element("adopt").textContent = ready ? "Sign agreement"
      : !name ? "Type your name first" : !element("consent").checked ? "Tick the box to continue" : "Add your initials";
    element("adopt").disabled = !ready;
  };
  const otherSigners = () => {
    const rows = [];
    if (view.priorAcceptance) rows.push([initialsOf(view.priorAcceptance.name), "done", view.priorAcceptance.name, roleLabel(view.priorAcceptance.role), ["Signed", "good"], false]);
    return rows;
  };
  const render = async (data) => {
    view = data;
    element("refresh").hidden = true;
    notice("");
    const decision = view.decision;
    const signedBy = decision?.name ? decision.name.split(/\s+/)[0] : "";
    if (view.status === "open" && !decision) {
      fillReview();
      if (!reviewing) { showView("intro"); return false; }
      showView("review");
      if (!pdfReady) {
        await showPdf(`${base}/original`);
        pdfReady = true;
      }
      return false;
    }
    sealing = false;
    if (decision?.action === "decline") {
      outcome({art: "stopped", title: "You declined", rest: "this agreement.",
        body: "We let the sender know. If you change your mind, ask them for a new link."});
      return false;
    }
    if (view.status === "available") {
      outcome({art: "sealed", title: "Everyone", rest: "has signed.",
        body: "The agreement is complete and sealed. This link now lets you download it.",
        downloads: true});
      return false;
    }
    if (decision && (view.status === "open" || view.status === "finalizing")) {
      const rows = [...otherSigners(), [initialsOf(decision.name ?? ""), "done", `You · ${decision.name ?? ""}`, roleLabel(view.role), ["Signed", "good"], false]];
      outcome({art: "signed", title: signedBy ? "Signed," : "Signed.", rest: signedBy ? `thank you ${signedBy}.` : "Thank you.",
        body: view.status === "finalizing"
          ? "Everyone has signed. We're sealing the final copy now; it appears here in a moment."
          : "We'll email the sealed copy when everyone has signed.",
        card: timeline(rows)});
      return true;
    }
    if (view.status === "revoked") {
      outcome({art: "stopped", title: "This request", rest: "was canceled.",
        body: "The sender canceled this signature request. Nothing was signed.", receipt: false});
      return false;
    }
    if (view.status === "declined") {
      outcome({art: "stopped", title: "This agreement", rest: "was declined.",
        body: "Another signer declined, so the request is closed. Nothing more is needed from you.", receipt: false});
      return false;
    }
    if (view.status === "expired") {
      outcome({art: "expired", title: "This link", rest: "has expired.",
        body: "The invitation to sign ended. Nothing was signed, so nothing was lost. Ask the sender for a new link.", receipt: false});
      return false;
    }
    outcome({art: "missing", title: "Something", rest: "changed.", body: messages[view.status] ?? "", receipt: false});
    return false;
  };
  const failure = (error) => {
    if (sealing) showView(view?.status === "open" && !view.decision ? "review" : "outcome");
    sealing = false;
    if (error.code === "not_found" || error.status === 404) {
      outcome({art: "expired", title: "This link", rest: "is no longer active.",
        body: "It may have expired, been used, or the sender canceled the request. Ask the sender for a new link.", receipt: false});
      return;
    }
    if (error.code === "waiting_for_previous_signer") {
      outcome({art: "waiting", title: "Not your turn", rest: "just yet.",
        body: "Another signer goes first. We'll email you the moment it's your turn.", receipt: false});
      return;
    }
    if (document.body.dataset.view === "loading") {
      outcome({art: "missing", title: "We couldn't", rest: "open the agreement.", body: error.message, receipt: false});
      element("refresh").hidden = false;
      return;
    }
    element("refresh").hidden = false;
    notice(error.message);
  };
  const follow = monitor(() => json(base), render, failure);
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
    closeDialogs();
    sealing = true;
    showView("sealing");
    try {
      await json(base, {method: "POST", body});
    } catch (error) {
      failure(error);
      return;
    }
    await follow.start();
  };
  element("begin").addEventListener("click", async () => {
    reviewing = true;
    showView("review");
    if (!pdfReady) {
      try {
        await showPdf(`${base}/original`);
        pdfReady = true;
      } catch (error) { failure(error); }
    }
  });
  element("open-sheet").addEventListener("click", () => {
    updatePreview();
    sheet.showModal();
    element("name").focus();
  });
  element("close-sheet").addEventListener("click", () => sheet.close());
  element("open-menu").addEventListener("click", () => {
    element("decline-confirm").hidden = true;
    element("menu-list").hidden = false;
    menu.showModal();
  });
  for (const dialog of [sheet, menu]) {
    dialog.addEventListener("click", (event) => { if (event.target === dialog) dialog.close(); });
  }
  element("decline-open").addEventListener("click", () => {
    element("menu-list").hidden = true;
    element("decline-confirm").hidden = false;
    element("decline-cancel").focus();
  });
  element("decline-cancel").addEventListener("click", () => menu.close());
  element("name").addEventListener("input", updatePreview);
  element("initials").addEventListener("input", () => { initialsEdited = true; updatePreview(); });
  element("consent").addEventListener("change", updatePreview);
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
