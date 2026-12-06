"use strict";

const element = (id) => document.getElementById(id);
let credential;
let accessProof;
let previewUrl;
let actionPending = false;
const panelSession = "/v1/signing/panel-session";

const messages = {
  artifact_retention_elapsed: "This signed file has reached the workspace's retention limit.",
  recipient_name_mismatch: "The name must match the name assigned by the sender.",
  invalid_signature_drawing: "Clear the drawing and draw your signature again.",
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
  smtp_email_required: "Use a deliverable email address for this agreement.",
  invalid_delivery_email: "Enter a valid email address for every recipient.",
  invalid_envelope_search: "Enter an envelope ID or up to 254 bytes of a recipient email.",
  signer_count_invalid: "The agreement has an invalid number of signers.",
  recipient_count_mismatch: "Enter the email address for every signer shown in the agreement.",
  waiting_for_previous_signer: "This invitation opens when the earlier signing stages are complete.",
  signing_stages_invalid: "Use consecutive signing stages starting at 1. Signers may share a stage.",
  invalid_decline_reason: "Enter a reason for declining the agreement, up to 512 characters.",
  envelope_document_limit: "This envelope exceeds the combined PDF or field limit.",
  signer_fields_mismatch: "Assign a signature field to each signer and witness before sending.",
  recipient_read_only: "This invitation grants read-only access.",
  invalid_delegation_policy: "Delegation is available to recipients who verify their email and record a decision.",
  delegation_not_allowed: "The sender has disabled delegation for this invitation.",
  delegation_same_recipient: "Enter a different email address to delegate this step.",
  invalid_recipient_access_code: "Use a different 32-character generated code for each protected recipient.",
  regulated_signer_session_required: "Sign into the workspace with the account assigned to this agreement.",
  regulated_identity_revoked: "The workspace withdrew this signer’s identity confirmation.",
  invalid_authenticator_code: "Enter a fresh code from your authenticator app.",
  authenticator_unavailable: "Wait five minutes before trying the authenticator again.",
  approved_certificate_authorization_required: "Authorize this signature with the assigned provider.",
  certificate_assurance_not_verified: "The certificate did not meet the selected provider requirements.",
  verified_recipient_required: "This workspace requires recipient verification for each decision.",
  invalid_verification_code: "This verification code is incorrect or expired.",
  invalid_field_value: "Check that the field value is valid and fits in its box.",
  invalid_signing_fields: "Check each field setting and make sure the choices fit in the field.",
  unsupported_certificate_envelope: "Certificate signing requires one PDF, one signature field per signer and a separate stage for each signer.",
  certificate_or_review_mismatch: "Use the certificate assigned by the sender for this version of the agreement.",
  certificate_signature_required: "Prepare the digest and upload the signature from your signing tool.",
  invalid_certificate_signature: "The signature file did not match your certificate and this digest.",
  usage_limit_reached: "This organization has reached its document limit for the month.",
  missing_field_value: "Complete all required document fields.",
  unassigned_field_value: "This field isn't assigned to your invitation.",
  duplicate_field_value: "A document field was submitted twice.",
  webhook_delivery_not_retryable: "The delivery status changed or its destination is inactive. Refresh the history.",
  email_delivery_disabled: "Enable email delivery on the signing service to use verification codes or reminders.",
  invalid_reminder_delay: "Enter a delay between 1 and 10,080 minutes.",
  invalid_reminder_interval: "Set a first reminder and a repeat interval between 60 and 10,080 minutes.",
  invalid_signing_deadline: "Choose a deadline in the next 90 days.",
  deadline_changed: "Someone changed the deadline. Close and reopen the editor to review the latest date.",
  eid_identity_name_required: "Enter each signer's full legal name to require eID Easy verification.",
  eid_identity_unavailable: "eID Easy identity verification is unavailable for this workspace.",
  eid_identity_in_progress: "The identity provider is still checking your response. Try again shortly.",
  signature_initials_invalid: "Enter initials that fit in the marked boxes.",
  consent_required: "Confirm that you have reviewed the agreement and agree to sign it.",
  layout_invalid: "The template has layout errors.",
  workspace_read_only: "Your workspace role has read-only access to sent agreements.",
  team_admin_required: "This page requires a workspace administrator.",
  team_invitation_exists: "This email already has a membership or a pending invitation here.",
  workspace_owner_protected: "The workspace owner's access must stay active.",
  invalid_account_email: "Enter a valid work email address.",
  member_already_exists: "This account already belongs to the workspace.",
  member_changed: "The member changed in another session. Refresh the page and try again.",
  invalid_member_external_id: "Enter an external account ID without spaces.",
  invalid_member_name: "Enter a display name of up to 120 characters.",
  invalid_oidc_provider: "Choose a sign-in provider configured for this workspace.",
  invalid_oidc_subject: "Enter the exact account subject from your sign-in provider.",
  oidc_account_already_linked: "This sign-in account is linked to another member in the workspace.",
  distinct_recipients_required: "Enter a different email address for each signer.",
  incompatible_template: "Fix the signature fields in this template.",
};
const mailStates = {
  scheduled: "Scheduled",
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
  oidc_sign_in_failed: ["Single sign-on could not finish.", "Start a new sign-in from this browser tab."],
  oidc_provider_unavailable: ["Your sign-in provider is unavailable.", "Try again in a moment."],
  oidc_token_rejected: ["Your sign-in could not be verified.", "Try again or contact your workspace administrator."],
  oidc_registration_required: ["This account does not have a company workspace yet.", "Choose Create a company workspace to register."],
  oidc_email_cooldown: ["A verification link was recently requested.", "Check your email or wait a minute before starting again."],
  oidc_email_unverified: ["Verify your email address with your sign-in provider.", "Once your email is verified, return to PressJet and try again."],
  oidc_membership_required: ["This account cannot open the workspace.", "Ask your workspace administrator to link your sign-in account."],
};
function roleLabel(role, kind) {
  const labels = {approver: "Approver", witness: "Witness", reader: "Reader", cc: "Final copy"};
  if (labels[kind]) return labels[kind];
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
  if (accessProof) headers["X-PressJet-Access"] = accessProof;
  if (options.body) headers["Content-Type"] = "application/json";
  const response = await fetch(path, {...options, headers, mode: "same-origin", cache: "no-store"});
  if (!response.ok) {
    const data = await response.json().catch(() => ({}));
    const code = data.error?.code;
    const details = data.error?.details;
    const suffix = typeof details === "string" ? ` ${details}` : "";
    throw Object.assign(new Error((messages[code] ?? `Something went wrong (${response.status}).`) + suffix), {status: response.status, code, details});
  }
  return response;
}
async function sha256(text) {
  const bytes = await crypto.subtle.digest("SHA-256", new TextEncoder().encode(text));
  return Array.from(new Uint8Array(bytes), byte => byte.toString(16).padStart(2, "0")).join("");
}
async function json(path, options) { return (await request(path, options)).json(); }
function clearPreview() {
  if (previewUrl) URL.revokeObjectURL(previewUrl);
  previewUrl = undefined;
  element("pdf").removeAttribute("src");
}
async function showPdf(path) {
  const bytes = await (await request(path)).blob();
  previewPdf(bytes);
}
function previewPdf(bytes, page = 1) {
  clearPreview();
  previewUrl = URL.createObjectURL(bytes);
  element("pdf").src = page === 1 ? previewUrl : `${previewUrl}#page=${page}`;
}
function documentDownloads(documents, base, canDownloadProof = true) {
  const group = element("document-downloads");
  element("downloads").querySelector('[data-download="pdf"]').hidden = !!documents?.length;
  element("downloads").querySelector('[data-download="evidence"]').hidden = !canDownloadProof;
  group.replaceChildren(...(documents ?? []).map(({position}) => {
    const button = document.createElement("button");
    button.type = "button";
    button.textContent = `Download signed PDF ${position}`;
    bind(button, "click", () => download(`${base}/documents/${position}/pdf`, `signed-document-${position}.pdf`));
    return button;
  }));
  if (documents?.length && canDownloadProof) {
    const certificate = document.createElement("button");
    certificate.type = "button";
    certificate.className = "secondary";
    certificate.textContent = "Download completion certificate";
    bind(certificate, "click", () => download(`${base}/certificate`, "completion-certificate.pdf"));
    group.append(certificate);
  }
}

function webhookHistory(envelopeId) {
  const details = element("webhook-history");
  const list = element("webhook-deliveries");
  const feedback = element("webhook-feedback");
  const more = element("webhook-more");
  let after;
  let requestNumber = 0;
  const base = () => `/cloud/v1/envelopes/${encodeURIComponent(envelopeId())}/webhook-deliveries`;
  const showError = (error) => { feedback.textContent = error?.message ?? ""; };
  const statusLabel = {pending: "Pending", delivered: "Delivered", failed: "Failed"};
  const statusClass = {pending: "warn", delivered: "good", failed: "bad"};

  function row(delivery) {
    const item = document.createElement("li");
    item.className = "person";
    const text = document.createElement("div");
    text.className = "who";
    const event = document.createElement("b");
    event.textContent = delivery.type;
    const target = document.createElement("span");
    target.textContent = `#${delivery.eventId} · ${delivery.targetId} · ${delivery.attempts} ${delivery.attempts === 1 ? "attempt" : "attempts"}`;
    if (!delivery.targetEnabled) target.textContent += " · Destination inactive";
    text.append(event, target);
    const status = document.createElement("span");
    status.className = `pill ${statusClass[delivery.status]}`;
    status.textContent = statusLabel[delivery.status];
    item.append(text, status);
    if (delivery.status === "failed" && delivery.targetEnabled) {
      const retry = document.createElement("button");
      retry.type = "button";
      retry.className = "secondary";
      retry.textContent = "Retry delivery";
      bind(retry, "click", async () => {
        await json(`${base()}/${delivery.eventId}/${encodeURIComponent(delivery.targetId)}/retry`, {method: "POST"});
        if (item.isConnected) {
          item.replaceWith(row({...delivery, status: "pending", attempts: 0}));
          feedback.textContent = "Delivery queued for retry.";
        }
      }, showError);
      item.append(retry);
    }
    return item;
  }

  async function load(cursor) {
    const current = ++requestNumber;
    try {
      const path = cursor ? `${base()}?after=${encodeURIComponent(cursor)}` : base();
      const result = await json(path);
      if (current !== requestNumber) return;
      const items = result.deliveries.map(row);
      if (cursor) list.append(...items);
      else list.replaceChildren(...items);
      feedback.textContent = list.childElementCount ? "" : "No webhook deliveries for this agreement.";
      after = result.after;
      more.hidden = !after;
    } catch (error) {
      if (current === requestNumber) showError(error);
    }
  }

  details.addEventListener("toggle", () => {
    if (details.open && !details.hidden) load();
  });
  bind(element("webhook-refresh"), "click", () => load(), showError);
  bind(more, "click", () => load(after), showError);
  return {
    show(available) { details.hidden = !available; },
    reset() {
      requestNumber++;
      details.open = false;
      details.hidden = true;
      after = undefined;
      more.hidden = true;
      feedback.textContent = "";
      list.replaceChildren();
    },
  };
}

function base64File(file) {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve(reader.result.split(",", 2)[1]);
    reader.onerror = () => reject(new Error("Could not read this file."));
    reader.readAsDataURL(file);
  });
}

const fieldNames = {
  signature: "Signature", initials: "Initials", signerName: "Signer's name", signedDate: "Date signed",
  date: "Date", text: "Text", number: "Number", email: "Email", checkbox: "Checkbox",
  dropdown: "Dropdown", radio: "Radio buttons",
};
const signatureField = (mark = "signature") => mark === "signature" || mark === "initials";
const automaticField = (mark) => mark === "signerName" || mark === "signedDate";
const choiceField = (mark) => mark === "dropdown" || mark === "radio";
const fieldLabel = (field) => field.label || fieldNames[field.mark ?? "signature"];
const fieldOrder = (a, b) => a.page - b.page || a.y - b.y || a.x - b.x;

function fieldEditor() {
  const dialog = element("field-editor");
  const page = element("field-page");
  const documentPicker = element("field-document");
  const filter = element("field-filter");
  const canvas = element("field-preview");
  const surface = canvas.getContext("2d");
  const type = element("field-type");
  const label = element("field-label");
  const options = element("field-options");
  const required = element("field-required");
  const widthInput = element("field-width");
  const left = element("field-left");
  const top = element("field-top");
  const addButton = element("field-add");
  const cancelEdit = element("field-cancel-edit");
  const feedback = (error) => { element("field-feedback").textContent = error?.message ?? ""; };
  let source;
  let save;
  let fields;
  let backup;
  let redo;
  let image;
  let movement;
  let lastSave;
  let editing;
  let documents;
  let witness;
  let reviewing;
  let highlighted;
  let pageFetch;
  let thumbnailFetch;
  const thumbnails = new Map();
  const documentIndex = () => Number(documentPicker.value);
  const assignee = (role) => roleLabel(role, role === witness ? "witness" : undefined);
  const shown = (item) => !filter.value || item.role === filter.value;
  // One ink per recipient on the canvas: fill, edge and label colour.
  const inks = [["#ff60381f", "#ff6038", "#a83214"], ["#1f4fc91f", "#1f4fc9", "#1d4f91"],
    ["#1f7a4d1f", "#1f7a4d", "#17603c"], ["#7b4bb01f", "#7b4bb0", "#5a3692"], ["#e0a1002e", "#b07c00", "#7a4f00"]];
  let roleOrder = [];
  const ink = (role) => inks[Math.max(0, roleOrder.indexOf(role)) % inks.length];
  const ordered = () => documents.flatMap(({source: pdf}, index) =>
    (index === documentIndex() ? fields : pdf.fields).filter(shown).sort(fieldOrder)
      .map((field) => ({index, field})));
  const number = () => Number(page.value);
  const size = () => source.pages[number() - 1];
  const clamp = (value, max) => Math.min(Math.max(value, 0), max);
  const configureType = () => {
    element("field-settings").hidden = reviewing || signatureField(type.value);
    element("field-required-option").hidden = automaticField(type.value);
    element("field-options-label").hidden = !choiceField(type.value);
  };
  const resetEdit = () => {
    editing = undefined;
    addButton.textContent = "Add field";
    cancelEdit.hidden = true;
  };
  const edit = (field) => {
    editing = field.anchorId;
    type.value = field.mark ?? "signature";
    element("field-signer").value = field.role;
    label.value = field.label ?? "";
    required.checked = field.required !== false;
    options.value = (field.options ?? []).join("\n");
    widthInput.value = field.width;
    left.value = field.x;
    top.value = field.y;
    addButton.textContent = "Apply field changes";
    cancelEdit.hidden = false;
    configureType();
    type.focus();
  };
  const paint = (items = fields) => {
    if (!image) return;
    surface.drawImage(image, 0, 0);
    const {width, height} = size();
    const xf = canvas.width / width, yf = canvas.height / height;
    surface.font = "600 15px system-ui";
    for (const field of items.filter((field) => field.page === number() && shown(field))) {
      const x = field.x * xf, y = field.y * yf;
      const width = field.width * xf, height = field.height * yf;
      const [fill, edge, text] = ink(field.role);
      surface.fillStyle = fill;
      surface.fillRect(x, y, width, height);
      surface.setLineDash(field === highlighted ? [] : [6, 4]);
      surface.lineWidth = field === highlighted ? 3 : 2;
      surface.strokeStyle = field === highlighted ? "#0b0b0b" : edge;
      surface.strokeRect(x, y, width, height);
      surface.setLineDash([]);
      surface.fillStyle = text;
      surface.fillText(`${assignee(field.role)} · ${fieldLabel(field)}`, x + 6, y + Math.min(height - 3, 18), width - 12);
    }
  };
  const refresh = () => {
    paint();
    element("field-undo").disabled = !backup.length;
    element("field-redo").disabled = !redo.length;
    const matching = fields.filter((field) => field.page === number() && shown(field));
    const count = ordered().length;
    element("next-review-field").disabled = !count;
    element("field-guide-status").textContent = highlighted
      ? `${assignee(highlighted.role)} · ${fieldLabel(highlighted)} · Page ${highlighted.page}`
      : `${matching.length} ${matching.length === 1 ? "field" : "fields"} on page ${number()} · ${count} in ${reviewing ? "this review" : "this document"}`;
    element("field-list").replaceChildren(...matching.map((field) => {
      const entry = document.createElement("li");
      entry.textContent = `${assignee(field.role)} · ${fieldLabel(field)}${field.required === false ? " · Optional" : ""}`;
      if (reviewing) return entry;
      const editButton = document.createElement("button");
      editButton.type = "button";
      editButton.className = "secondary";
      editButton.textContent = "Edit";
      editButton.setAttribute("aria-label", `Edit ${entry.textContent} field`);
      editButton.addEventListener("click", () => edit(field));
      const remove = document.createElement("button");
      remove.type = "button";
      remove.className = "secondary";
      remove.textContent = "Remove";
      remove.setAttribute("aria-label", `Remove ${entry.textContent} field`);
      remove.addEventListener("click", () => {
        if (editing === field.anchorId) resetEdit();
        change(fields.filter((item) => item !== field));
      });
      entry.append(editButton, remove);
      return entry;
    }));
  };
  const change = (next) => {
    backup.push(fields);
    redo = [];
    fields = next;
    highlighted = undefined;
    refresh();
  };
  const showThumbnails = async () => {
    thumbnailFetch?.abort();
    const controller = new AbortController();
    thumbnailFetch = controller;
    const id = source.revisionId;
    const total = source.pages.length;
    const first = Math.max(1, Math.min(number() - 2, total - 4));
    const group = element("field-thumbnails");
    const entries = Array.from({length: Math.min(5, total)}, (_, index) => {
      const target = first + index;
      const button = document.createElement("button");
      button.type = "button";
      button.className = "secondary";
      button.setAttribute("aria-label", `Preview page ${target}`);
      if (target === number()) button.setAttribute("aria-current", "page");
      const img = document.createElement("img");
      img.alt = "";
      img.hidden = true;
      const caption = document.createElement("span");
      caption.textContent = `Page ${target}`;
      button.append(img, caption);
      button.addEventListener("click", () => {
        highlighted = undefined;
        page.value = target;
        navigate();
        page.focus();
      });
      return {target, button, img};
    });
    group.replaceChildren(...entries.map(({button}) => button));
    for (const {target, img} of entries) {
      if (controller.signal.aborted) break;
      const key = `${id}:${target}`;
      try {
        let url = thumbnails.get(key);
        if (url) thumbnails.delete(key);
        else {
          const response = await request(`/cloud/v1/documents/${id}/pages/${target}?thumbnail=true`,
            {signal: controller.signal});
          const blob = await response.blob();
          if (controller.signal.aborted) break;
          url = URL.createObjectURL(blob);
        }
        thumbnails.set(key, url);
        if (thumbnails.size > 20) {
          const old = thumbnails.keys().next().value;
          URL.revokeObjectURL(thumbnails.get(old));
          thumbnails.delete(old);
        }
        img.src = url;
        img.hidden = false;
      } catch {
        // Keep the numbered control available when its image cannot be loaded.
      }
    }
  };
  const loadPage = async () => {
    resetEdit();
    movement = undefined;
    pageFetch?.abort();
    thumbnailFetch?.abort();
    const controller = new AbortController();
    pageFetch = controller;
    const id = source.revisionId;
    const current = number();
    image?.close();
    image = undefined;
    canvas.hidden = true;
    element("field-thumbnails").replaceChildren();
    refresh();
    feedback();
    try {
      const response = await request(`/cloud/v1/documents/${id}/pages/${current}`, {signal: controller.signal});
      const bitmap = await createImageBitmap(await response.blob());
      if (controller.signal.aborted) {
        bitmap.close();
        return;
      }
      image = bitmap;
      canvas.width = image.width;
      canvas.height = image.height;
      canvas.hidden = false;
      canvas.setAttribute("aria-label", `Field positions on page ${current}`);
      refresh();
      void showThumbnails();
    } catch (error) {
      if (!controller.signal.aborted) feedback(error);
    }
  };
  const navigate = () => void loadPage();
  const chooseDocument = (index) => {
    documentPicker.value = index;
    source = documents[index].source;
    if (reviewing) fields = source.fields;
    page.replaceChildren(...source.pages.map((_, index) => new Option(String(index + 1), index + 1)));
  };
  element("next-review-field").addEventListener("click", () => {
    const items = ordered();
    if (!items.length) return;
    const at = items.findIndex(({index, field}) => index === documentIndex() && field === highlighted);
    const next = items[(at + 1) % items.length];
    const samePage = next.index === documentIndex() && next.field.page === number();
    if (next.index !== documentIndex()) chooseDocument(next.index);
    highlighted = next.field;
    page.value = next.field.page;
    if (samePage && image) refresh();
    else navigate();
  });
  const move = (field, x, y) => ({
    ...field, x: clamp(x, Math.max(0, size().width - field.width)),
    y: clamp(y, Math.max(0, size().height - field.height)),
  });
  const place = (x, y) => {
    const mark = type.value;
    const role = element("field-signer").value;
    const width = Number(widthInput.value);
    const minWidth = mark === "signature" ? 100 : 44;
    if (width < minWidth || size().width < width || size().height < 28 || !role) {
      feedback(new Error("Choose a signer and a page large enough for the field."));
      return;
    }
    const choices = choiceField(mark) ? options.value.split(/\r?\n/).map(value => value.trim()).filter(Boolean) : [];
    if (choiceField(mark) && (choices.length < 2 || choices.length > 20 || new Set(choices).size !== choices.length)) {
      feedback(new Error("Enter 2 to 20 distinct choices, one per line."));
      return;
    }
    const next = move({
      anchorId: editing ?? `field-${crypto.randomUUID()}`, page: number(), role, mark, width, height: 28,
      ...(!signatureField(mark) && label.value.trim() ? {label: label.value.trim()} : {}),
      ...(!signatureField(mark) && !automaticField(mark) && !required.checked ? {required: false} : {}),
      ...(choices.length ? {options: choices} : {}),
    }, x, y);
    change(editing ? fields.map(field => field.anchorId === editing ? next : field) : [...fields, next]);
    resetEdit();
    feedback();
  };
  const pointer = (event) => {
    const rect = canvas.getBoundingClientRect();
    return [(event.clientX - rect.left) / rect.width * size().width,
      (event.clientY - rect.top) / rect.height * size().height];
  };
  canvas.addEventListener("pointerdown", (event) => {
    if (reviewing || !image || event.button !== 0) return;
    const [x, y] = pointer(event);
    const field = fields.find((item) => item.page === number() && shown(item)
      && item.x <= x && x <= item.x + item.width && item.y <= y && y <= item.y + item.height);
    movement = {field, x, y};
    canvas.setPointerCapture(event.pointerId);
  });
  canvas.addEventListener("pointermove", (event) => {
    if (!movement?.field) return;
    const [x, y] = pointer(event);
    const {field} = movement;
    paint(fields.map((item) => item === field
      ? move(field, field.x + x - movement.x, field.y + y - movement.y) : item));
  });
  canvas.addEventListener("pointerup", (event) => {
    if (!movement) return;
    const [x, y] = pointer(event);
    const {field, x: startX, y: startY} = movement;
    movement = undefined;
    if (!field) place(x, y);
    else if (Math.abs(x - startX) + Math.abs(y - startY) > 1) {
      change(fields.map((item) => item === field ? move(field, field.x + x - startX, field.y + y - startY) : item));
    }
  });
  canvas.addEventListener("pointercancel", () => { movement = undefined; refresh(); });
  page.addEventListener("change", () => {
    highlighted = undefined;
    navigate();
  });
  documentPicker.addEventListener("change", () => {
    highlighted = undefined;
    chooseDocument(documentIndex());
    navigate();
  });
  filter.addEventListener("change", () => {
    highlighted = undefined;
    if (filter.value && !reviewing) element("field-signer").value = filter.value;
    refresh();
  });
  element("field-undo").addEventListener("click", () => {
    if (!backup.length) return;
    redo.push(fields);
    fields = backup.pop();
    highlighted = undefined;
    refresh();
  });
  element("field-redo").addEventListener("click", () => {
    if (!redo.length) return;
    backup.push(fields);
    fields = redo.pop();
    highlighted = undefined;
    refresh();
  });
  addButton.addEventListener("click", () => place(Number(left.value), Number(top.value)));
  cancelEdit.addEventListener("click", resetEdit);
  type.addEventListener("change", () => {
    if (!editing) widthInput.value = {initials: 65, checkbox: 65, text: 245, email: 245, number: 225}[type.value] ?? 185;
    configureType();
  });
  element("close-field-editor").addEventListener("click", () => dialog.close());
  dialog.addEventListener("close", () => {
    pageFetch?.abort();
    thumbnailFetch?.abort();
    for (const url of thumbnails.values()) URL.revokeObjectURL(url);
    thumbnails.clear();
    element("field-thumbnails").replaceChildren();
    image?.close();
    image = undefined;
  });
  bind(element("save-fields"), "click", async () => {
    const body = JSON.stringify({fields});
    if (lastSave?.body !== body) lastSave = {body, intent: crypto.randomUUID()};
    const revision = await json(`/cloud/v1/documents/${source.revisionId}/fields`, {
      method: "POST", headers: {"Idempotency-Key": lastSave.intent}, body,
    });
    save(revision);
    dialog.close();
  }, feedback);
  return async (entries, roles, onSave, witnessRole) => {
    documents = entries;
    save = onSave;
    witness = witnessRole;
    reviewing = !onSave;
    highlighted = undefined;
    dialog.toggleAttribute("data-review", reviewing);
    element("field-editor-title").textContent = reviewing ? "Review fields by recipient" : "Document fields";
    for (const id of ["field-types", "field-edit-hint", "field-coordinates", "field-edit-actions"]) {
      element(id).hidden = reviewing;
    }
    documentPicker.replaceChildren(...entries.map(({label}, index) => new Option(label, index)));
    element("field-document-label").hidden = entries.length < 2;
    chooseDocument(0);
    fields = source.fields;
    backup = [];
    redo = [];
    lastSave = undefined;
    type.value = "signature";
    widthInput.value = 185;
    label.value = "";
    required.checked = true;
    options.value = "";
    configureType();
    feedback();
    roleOrder = roles;
    const roleOption = (role) => new Option(assignee(role), role);
    filter.replaceChildren(new Option("All recipients", ""), ...roles.map(roleOption));
    element("field-signer").replaceChildren(...roles.map(roleOption));
    dialog.showModal();
    await loadPage();
  };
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
  if (element("team")) team();
  const picker = element("workspace-picker");
  if (picker?.dataset.emailWorkspaces === "true") {
    const select = element("workspace-picker-id");
    json("/cloud/v1/workspaces").then(({workspaces, current}) => {
      if (workspaces.length < 2) return;
      select.replaceChildren(...workspaces.map(({id, displayName}) => new Option(displayName, id)));
      select.value = current;
      picker.hidden = false;
    }).catch(error => notice(error.message));
    bind(picker, "submit", async () => {
      await request("/cloud/v1/workspaces/switch", {
        method: "POST", body: JSON.stringify({workspaceId: select.value}),
      });
      location.reload();
    });
  }
}

function team() {
  const base = "/cloud/v1/team";
  const list = element("member-list");
  const history = element("team-events");
  const editor = element("edit-member");
  const moreMembers = element("more-members");
  const moreEvents = element("more-team-events");
  const moreInvites = element("more-team-invites");
  const pendingInvites = element("team-invites");
  const inviteForm = element("invite-member");
  const invitePanel = element("team-invitation-panel");
  const manualMember = element("new-member");
  const newProvider = element("new-oidc-provider");
  const editProvider = element("edit-oidc-provider");
  const external = element("new-member-external");
  const setSubject = (mode, linked) => {
    element(`${mode}-oidc-subject-row`).hidden = !linked;
    element(`${mode}-oidc-subject`).required = linked;
  };
  const refreshNewProvider = () => {
    setSubject("new", Boolean(newProvider.value));
    external.required = !newProvider.value;
  };
  const refreshEditProvider = () => setSubject("edit", Boolean(editProvider.value && editProvider.value !== "_"));
  element("new-oidc-choice").hidden = newProvider.options.length < 2;
  newProvider.addEventListener("change", refreshNewProvider);
  editProvider.addEventListener("change", refreshEditProvider);
  const roles = {admin: "Administrator", sender: "Sender", viewer: "Viewer"};
  let selected;
  let memberCursor;
  let eventCursor;
  let inviteCursor;

  function memberRow(member) {
    const row = document.createElement("li");
    row.className = "person";
    const details = document.createElement("div");
    details.className = "who";
    const name = document.createElement("b");
    name.textContent = member.displayName;
    const summary = document.createElement("span");
    const externalId = manualMember.hidden && member.workspaceOwner ? "" : ` · ${member.externalId}`;
    summary.textContent = `${roles[member.role]} · ${member.active ? "Active" : "Inactive"}${member.workspaceOwner ? " · Owner" : ""}${externalId}${member.oidcLinked ? " · Single sign-on" : ""}`;
    details.append(name, summary);
    const edit = document.createElement("button");
    edit.type = "button";
    edit.className = "secondary";
    edit.textContent = "Edit permissions";
    edit.setAttribute("aria-label", `Edit permissions for ${member.displayName}`);
    edit.addEventListener("click", () => {
      selected = member;
      element("member-form-title").textContent = `Edit ${member.displayName}`;
      element("edit-member-name").value = member.displayName;
      element("edit-member-role").value = member.role;
      element("edit-member-role").disabled = Boolean(member.workspaceOwner);
      element("edit-member-active").checked = member.active;
      element("edit-member-active").disabled = Boolean(member.workspaceOwner);
      editProvider.value = "";
      editProvider.options[1].hidden = !member.oidcLinked;
      element("edit-oidc-choice").hidden = manualMember.hidden || (!member.oidcLinked && editProvider.options.length < 3);
      element("edit-oidc-subject").value = "";
      refreshEditProvider();
      editor.hidden = false;
      element("edit-member-name").focus();
    });
    row.append(details, edit);
    return row;
  }

  async function members(after) {
    const page = await json(`${base}/members${after ? `?after=${encodeURIComponent(after)}` : ""}`);
    const rows = page.members.map(memberRow);
    if (after) list.append(...rows);
    else list.replaceChildren(...rows);
    memberCursor = page.after;
    moreMembers.hidden = !memberCursor;
  }

  async function events(after) {
    const page = await json(`${base}/events${after ? `?after=${after}` : ""}`);
    const rows = page.events.map((event) => {
      const row = document.createElement("li");
      row.className = "person";
      const when = new Date(event.occurredAt).toLocaleString();
      row.textContent = `${when} · ${event.type === "created" ? "Added" : "Updated"} ${event.memberId} · ${roles[event.role]} · ${event.active ? "Active" : "Inactive"} · ${event.actor}${event.oidcChanged ? " · Single sign-on updated" : ""}`;
      return row;
    });
    if (after) history.append(...rows);
    else history.replaceChildren(...rows);
    eventCursor = page.after;
    moreEvents.hidden = eventCursor == null;
  }

  async function invitations(after) {
    const page = await json(`${base}/invitations${after ? `?after=${encodeURIComponent(after)}` : ""}`);
    const delivery = {queued: "Queued", accepted: "Accepted by the mail server", failed: "Delivery failed"};
    const rows = page.invitations.map((invitation) => {
      const row = document.createElement("li");
      row.className = "person";
      const details = document.createElement("div");
      details.className = "who";
      const email = document.createElement("b");
      email.textContent = invitation.email;
      const data = document.createElement("span");
      data.textContent = `${roles[invitation.role]} · ${delivery[invitation.delivery]} · Expires ${new Date(invitation.expiresAt).toLocaleString()}`;
      details.append(email, data);
      const revoke = document.createElement("button");
      revoke.type = "button";
      revoke.className = "secondary";
      revoke.textContent = "Revoke";
      revoke.setAttribute("aria-label", `Revoke invitation for ${invitation.email}`);
      bind(revoke, "click", async () => {
        if (!confirm(`Revoke the invitation for ${invitation.email}?`)) return;
        await request(`${base}/invitations/${encodeURIComponent(invitation.id)}`, {method: "DELETE"});
        await invitations();
        notice("Invitation revoked.");
      });
      row.append(details, revoke);
      return row;
    });
    if (after) pendingInvites.append(...rows);
    else pendingInvites.replaceChildren(...rows);
    inviteCursor = page.after;
    moreInvites.hidden = !inviteCursor;
    element("no-team-invites").hidden = pendingInvites.children.length !== 0;
  }

  async function refresh() {
    await members();
    if (!invitePanel.hidden) await invitations();
    if (element("team-audit").open) await events();
  }

  bind(inviteForm, "submit", async () => {
    await json(`${base}/invitations`, {method: "POST", body: JSON.stringify({
      displayName: element("invite-name").value,
      email: element("invite-email").value,
      role: element("invite-role").value,
    })});
    inviteForm.reset();
    await invitations();
    notice("Invitation queued.");
  });
  bind(moreInvites, "click", () => invitations(inviteCursor));

  bind(moreMembers, "click", () => members(memberCursor));
  bind(moreEvents, "click", () => events(eventCursor));
  element("team-audit").addEventListener("toggle", () => {
    if (element("team-audit").open) events().catch((error) => notice(error.message));
  });
  bind(element("create-member"), "submit", async () => {
    const values = {
      displayName: element("new-member-name").value,
      role: element("new-member-role").value,
    };
    if (external.value.trim()) values.externalId = external.value.trim();
    if (newProvider.value) values.oidc = {provider: newProvider.value, subject: element("new-oidc-subject").value};
    await json(`${base}/members`, {method: "POST", body: JSON.stringify(values)});
    element("create-member").reset();
    refreshNewProvider();
    element("new-member").open = false;
    await refresh();
    notice("Team member added.");
  });
  bind(editor, "submit", async () => {
    const values = {
      version: selected.version,
      displayName: element("edit-member-name").value,
      role: element("edit-member-role").value,
      active: element("edit-member-active").checked,
    };
    if (editProvider.value === "_") values.oidc = null;
    else if (editProvider.value) values.oidc = {provider: editProvider.value, subject: element("edit-oidc-subject").value};
    await json(`${base}/members/${encodeURIComponent(selected.id)}`, {method: "PUT", body: JSON.stringify(values)});
    editor.hidden = true;
    await refresh();
    notice("Permissions saved.");
  });
  bind(element("close-member-editor"), "click", () => { editor.hidden = true; });
  refresh().catch((error) => notice(error.message));
}

function sender() {
  const editFields = fieldEditor();
  const personalCertificates = element("personal-certificates");
  const certificatePins = element("certificate-pins");
  const selectedPolicy = element("certificate-policy");
  const certificateOption = () => selectedPolicy.value ? JSON.parse(selectedPolicy.value) : null;
  const refreshPins = () => {
    const required = personalCertificates.checked && !certificateOption()?.hosted;
    certificatePins.hidden = !required;
    for (const input of certificatePins.querySelectorAll("input")) input.required = required;
  };
  personalCertificates.addEventListener("change", refreshPins);
  element("recipients-form").addEventListener("reset", () => queueMicrotask(refreshPins));
  const regulated = element("regulated-records");
  const purposeRows = element("regulated-purposes");
  const updateCertificatePins = () => {
    const selected = certificateOption();
    element("approved-certificate-pins").replaceChildren(
      ...(selected?.fingerprints ?? []).map(pin => new Option(pin, pin)));
    refreshPins();
  };
  selectedPolicy.addEventListener("change", updateCertificatePins);
  element("recipients-form").addEventListener("reset", () => queueMicrotask(updateCertificatePins));
  let confirmedSigners = new Map();
  regulated.addEventListener("change", () => { purposeRows.hidden = !regulated.checked; });
  const emailVerification = element("email-verification");
  const eidVerification = element("eid-verification");
  const allowDelegation = element("allow-delegation");
  const refreshDelegation = () => {
    allowDelegation.disabled = !emailVerification.checked;
    if (allowDelegation.disabled) allowDelegation.checked = false;
  };
  emailVerification.addEventListener("change", refreshDelegation);
  element("recipients-form").addEventListener("reset", () => queueMicrotask(refreshDelegation));
  refreshDelegation();
  let draft;
  let intent;
  let previous;
  let template;
  let primaryUpload;
  let templates = [];
  let id;
  let loginTicket;
  let readOnly = false;
  const deliveryHistory = webhookHistory(() => id);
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
    element("steps").hidden = readOnly;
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
  let currentDeadline;
  let editingDeadlineVersion;
  const deadlineAction = element("deadline-action");
  const deadlineFeedback = element("deadline-feedback");
  bind(deadlineAction, "toggle", () => {
    if (!deadlineAction.open || !currentDeadline?.expiresAt) return;
    editingDeadlineVersion = currentDeadline.deadlineVersion;
    const date = new Date(currentDeadline.expiresAt);
    element("deadline-input").value = new Date(date.getTime() - date.getTimezoneOffset() * 60000).toISOString().slice(0, 16);
    deadlineFeedback.textContent = "";
  });
  bind(element("deadline-form"), "submit", async () => {
    const expiresAt = new Date(element("deadline-input").value).toISOString();
    const envelope = id;
    const result = await json(`/cloud/v1/envelopes/${encodeURIComponent(envelope)}/deadline`, {
      method: "PATCH", body: JSON.stringify({expiresAt, expectedVersion: editingDeadlineVersion}),
    });
    if (id !== envelope) return;
    currentDeadline = result;
    deadlineAction.open = false;
    await follow.start();
  }, error => { if (error) deadlineFeedback.textContent = error.message; });
  // Activity drawn only from what the agreement record says: decisions with their time,
  // and the state of each invitation, reminder and signed-copy email.
  const activityLog = (data) => {
    const dated = [];
    const undated = [];
    const clock = (at) => {
      const today = new Date().toDateString() === at.toDateString();
      return today ? at.toLocaleTimeString([], {hour: "2-digit", minute: "2-digit"})
        : at.toLocaleDateString([], {month: "short", day: "numeric"});
    };
    const add = (list, tile, title, detail, tone = "", at) => list.push({tile, title, detail, tone, at});
    for (const participant of data.participants) {
      const {decision, email} = participant;
      const mail = (status) => mailStates[status];
      if (participant.invitationEmailStatus) {
        add(undated, "@", "Invitation email", `${email} · ${mail(participant.invitationEmailStatus)}`,
          participant.invitationEmailStatus === "failed" ? "bad" : "info");
      }
      if (participant.reminderEmailStatus) {
        const sent = participant.remindersSent ? ` · ${participant.remindersSent} sent` : "";
        add(undated, "REM", "Reminder email", `${email} · ${mail(participant.reminderEmailStatus)}${sent}`,
          participant.reminderEmailStatus === "failed" ? "bad" : "warn");
      }
      if (participant.completionEmailStatus) {
        add(undated, "CPY", "Signed copy email", `${email} · ${mail(participant.completionEmailStatus)}`,
          participant.completionEmailStatus === "failed" ? "bad" : "good");
      }
      if (decision?.action) {
        const at = decision.acceptedAt ? new Date(decision.acceptedAt) : undefined;
        const when = at && !Number.isNaN(at.getTime()) ? at : undefined;
        const who = decision.name || email;
        const method = String(decision.accessMethod ?? "");
        if (method.includes("email-otp")) add(when ? dated : undated, "OTP", "Code verified", email, "info", when);
        if (method.includes("eid-easy")) add(when ? dated : undated, "eID", "Identity verified", email, "info", when);
        const verb = {approver: "approved", witness: "witnessed"}[participant.kind] ?? "signed";
        add(when ? dated : undated, decision.action === "accept" ? "SIG" : "NO",
          decision.action === "accept" ? `${who} ${verb}` : `${who} declined`, email,
          decision.action === "accept" ? "good" : "bad", when);
      }
    }
    dated.sort((a, b) => b.at - a.at);
    const entries = [...dated, ...undated].map(({tile, title, detail, tone, at}) => {
      const item = document.createElement("li");
      const time = document.createElement("span");
      time.className = "time";
      time.textContent = at ? clock(at) : "—";
      const mark = document.createElement("span");
      mark.className = `tile ${tone}`;
      mark.setAttribute("aria-hidden", "true");
      mark.textContent = tile;
      const text = document.createElement("div");
      const name = document.createElement("b");
      name.textContent = title;
      const more = document.createElement("span");
      more.textContent = detail;
      text.append(name, more);
      item.append(time, mark, text);
      return item;
    });
    if (!entries.length) {
      const empty = document.createElement("li");
      empty.className = "empty";
      empty.textContent = "Nothing recorded yet. Signatures and email deliveries appear here.";
      entries.push(empty);
    }
    element("activity-log").replaceChildren(...entries);
  };
  const follow = monitor(
    () => json(base()),
    (data) => {
      element("refresh").hidden = true;
      currentDeadline = data;
      const deadlineDisplay = element("agreement-deadline");
      deadlineDisplay.hidden = !data.expiresAt;
      if (data.expiresAt) deadlineDisplay.textContent = `Signing deadline: ${new Date(data.expiresAt).toLocaleString()}`;
      deadlineAction.hidden = !data.expiresAt || data.status !== "open" || readOnly;
      deliveryHistory.show(!readOnly && Array.isArray(data.documents));
      const state = element("state");
      const active = data.documents || data.participants[0]?.signingStage
        ? data.participants.filter((participant) => participant.active)
        : data.participants.filter((participant) => data.status === "open" && !participant.decision).slice(0, 1);
      const decisionMakers = data.participants.filter(({kind}) => kind !== "reader" && kind !== "cc");
      const waiting = active.filter((participant) => decisionMakers.includes(participant));
      let copy = messages[data.status];
      if (waiting.length === 1) copy = `Waiting for ${waiting[0].email} to complete their step.`;
      if (waiting.length > 1) copy = `Waiting for ${waiting.length} people to complete this stage.`;
      if (state.textContent !== copy) state.textContent = copy;
      const people = element("mail-status");
      const signed = decisionMakers.filter((participant) => participant.decision?.action === "accept").length;
      const progress = element("progress");
      progress.hidden = false;
      element("progress-bar").style.setProperty("width", `${Math.round(signed / Math.max(1, decisionMakers.length) * 100)}%`);
      element("progress-text").textContent = `${signed} of ${decisionMakers.length} ${data.documents ? "completed" : "signed"}`;
      element("sent-banner").hidden = readOnly || data.status !== "open";
      element("sent-title").textContent = data.notifyByEmail ? "Sent." : "Invitations ready.";
      element("sent-detail").textContent = data.notifyByEmail
        ? "We email recipients when their access opens."
        : "Share each active invitation with its recipient.";
      people.replaceChildren(...data.participants.map((participant, index) => {
        const item = document.createElement("li");
        const decision = participant.decision?.action;
        const turn = active.includes(participant);
        item.className = `person${!decision && !turn ? " later" : ""}${decision === "accept" ? " done" : turn ? " now" : ""}`;
        const avatar = document.createElement("span");
        avatar.className = `avatar ${decision === "accept" ? "done" : `c${index % 5}`}`;
        avatar.textContent = participant.email.slice(0, 2).toUpperCase();
        const who = document.createElement("div");
        who.className = "who";
        const name = document.createElement("b");
        name.textContent = participant.email;
        const detail = document.createElement("span");
        const invite = mailStates[participant.invitationEmailStatus];
        const reminder = mailStates[participant.reminderEmailStatus];
        const copy = mailStates[participant.completionEmailStatus];
        const schedule = participant.kind === "cc" ? "After completion" : `Stage ${participant.signingStage ?? index + 1}`;
        detail.textContent = `${roleLabel(participant.role, participant.kind)} · ${schedule}`;
        if (data.notifyByEmail && participant.kind !== "cc") detail.textContent += ` · Invitation: ${invite ?? "Waiting for its stage"}`;
        if (reminder) detail.textContent += ` · Reminder: ${reminder}`;
        if (participant.remindersSent) detail.textContent += ` · ${participant.remindersSent} sent`;
        if (copy) detail.textContent += ` · Signed copy: ${copy}`;
        who.append(name, detail);
        const pill = document.createElement("span");
        const confirmed = {approver: "Approved", witness: "Witnessed"}[participant.kind] ?? "Signed";
        const activeLabel = {reader: "Read access", cc: "Copy available"}[participant.kind] ?? "Their turn";
        const [label, tone] = decision === "accept" ? [confirmed, "good"] : decision === "decline" ? ["Declined", "bad"]
          : turn ? [activeLabel, "warn"] : data.status === "open" ? ["Not yet", ""] : ["Closed", ""];
        pill.className = `pill ${tone}`;
        pill.textContent = label;
        item.append(avatar, who, pill);
        return item;
      }));
      activityLog(data);
      const invitations = data.invitations ?? (data.invitation ? [data.invitation] : []);
      const links = element("invitation");
      links.hidden = !invitations.length;
      if (links.childElementCount !== invitations.length || invitations.some((invitation, index) =>
        links.children[index].getAttribute("href") !== (invitation.url ?? invitation.path))) {
        links.replaceChildren(...invitations.map((invitation) => {
          const link = document.createElement("a");
          link.className = "button secondary";
          link.target = "_blank";
          link.rel = "noopener";
          link.href = invitation.url ?? invitation.path;
          const kind = data.participants.find(({role}) => role === invitation.role)?.kind;
          link.textContent = `Open invitation for ${roleLabel(invitation.role, kind)}`;
          return link;
        }));
      }
      element("downloads").hidden = data.status !== "available";
      if (data.status === "available") {
        documentDownloads(data.documents, `/cloud/v1/envelopes/${encodeURIComponent(id)}`);
      }
      element("revoke").hidden = readOnly || data.status !== "open";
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
    deliveryHistory.reset();
    element("state").textContent = "";
    element("mail-status").replaceChildren();
    element("activity-log").replaceChildren();
    element("progress").hidden = true;
    deadlineAction.open = false;
    deadlineAction.hidden = true;
    element("agreement-deadline").hidden = true;
    for (const field of ["invitation", "revoke", "downloads", "refresh"]) {
      element(field).hidden = true;
    }
    element("invitation").replaceChildren();
  };
  const track = async (envelope) => {
    resetTracking();
    id = envelope;
    element("envelope").value = id;
    element("tracking-ref").textContent = id;
    element("resume-tools").open = false;
    show("tracking");
    element("tracking-heading").focus();
    await follow.start();
  };
  const searchFeedback = element("agreement-search-feedback");
  const searchResults = element("agreement-results");
  const moreAgreements = element("agreement-more");
  const statusOptions = element("agreement-status");
  const statusNames = Object.fromEntries([...statusOptions.options].map((option) => [option.value, option.text]));
  let searchFilters;
  let searchCursor;
  let searchGeneration = 0;
  const searchError = (error) => { searchFeedback.textContent = error?.message ?? ""; };

  function agreementRow(agreement) {
    const item = document.createElement("li");
    item.className = "person";
    const thumbnail = document.createElement("img");
    thumbnail.className = "agreement-thumbnail";
    thumbnail.alt = "";
    thumbnail.loading = "lazy";
    thumbnail.width = 48;
    thumbnail.height = 64;
    thumbnail.src = `/cloud/v1/envelopes/${encodeURIComponent(agreement.envelopeId)}/thumbnail`;
    thumbnail.addEventListener("error", () => thumbnail.remove(), {once:true});
    const detail = document.createElement("div");
    detail.className = "who";
    const people = document.createElement("b");
    people.textContent = agreement.recipients.join(", ");
    const summary = document.createElement("span");
    const date = new Date(agreement.createdAt).toLocaleString(undefined, {dateStyle: "medium", timeStyle: "short"});
    summary.textContent = `${date} · ${agreement.documentCount} ${agreement.documentCount === 1 ? "PDF" : "PDFs"} · ${agreement.templateId}`;
    const reference = document.createElement("span");
    reference.className = "mono";
    reference.textContent = agreement.envelopeId;
    detail.append(people, summary, reference);
    const status = document.createElement("span");
    const tone = {open: "warn", finalizing: "info", available: "good", declined: "bad"}[agreement.status];
    status.className = tone ? `pill ${tone}` : "pill";
    status.textContent = statusNames[agreement.status] ?? agreement.status;
    const open = document.createElement("button");
    open.type = "button";
    open.className = "primary small";
    open.textContent = "Open agreement";
    bind(open, "click", () => track(agreement.envelopeId), searchError);
    item.append(thumbnail, detail, status, open);
    return item;
  }

  async function searchAgreements(append = false) {
    const current = ++searchGeneration;
    if (!append) {
      searchFilters = new URLSearchParams();
      const query = element("agreement-query").value.trim();
      if (query) searchFilters.set("q", query);
      if (statusOptions.value) searchFilters.set("status", statusOptions.value);
      searchResults.replaceChildren();
      moreAgreements.hidden = true;
    }
    const params = new URLSearchParams(searchFilters);
    if (append && searchCursor) params.set("before", searchCursor);
    searchFeedback.textContent = "Loading agreements…";
    try {
      const page = await json(`/cloud/v1/envelopes?${params}`);
      if (current !== searchGeneration) return;
      searchResults.append(...page.envelopes.map(agreementRow));
      searchCursor = page.before;
      moreAgreements.hidden = !searchCursor;
      searchFeedback.textContent = searchResults.childElementCount ? "" : "No matching agreements.";
    } catch (error) {
      if (current === searchGeneration) searchError(error);
    }
  }
  element("resume-tools").addEventListener("toggle", () => {
    if (element("resume-tools").open) searchAgreements();
  });
  bind(element("agreement-search"), "submit", () => searchAgreements(), searchError);
  bind(moreAgreements, "click", () => searchAgreements(true), searchError);

  element("template").addEventListener("change", useTemplate);
  // The workspace home links to /workspace/signing?agreement=<id> to open one agreement.
  const openRequestedAgreement = async () => {
    const requested = new URLSearchParams(location.search).get("agreement");
    if (!requested || !/^[A-Za-z0-9_-]{16,64}$/.test(requested)) return false;
    history.replaceState(null, "", location.pathname);
    await track(requested);
    return true;
  };
  const enterProject = async () => {
    const profile = await json(panelSession);
    if (destination) {
      location.replace(destination);
      return;
    }
    readOnly = profile.member?.role === "viewer";
    element("new").textContent = readOnly ? "Back to agreements" : "New agreement";
    if (readOnly) {
      show("browse");
      element("resume-tools").open = true;
      await openRequestedAgreement();
      return;
    }
    templates = await json("/v1/signing/templates");
    const options = templates.map((entry) => new Option(
      entry.id === "servicio" ? "Service agreement" : entry.id, entry.id,
    ));
    element("template").replaceChildren(...options);
    element("template-choice").hidden = templates.length === 1;
    const registered = Boolean(profile.organizationName);
    const [signers, providers, identity] = await Promise.all([
      json("/cloud/v1/security/regulated-signers"), json("/cloud/v1/certificate-policies"),
      json("/cloud/v1/security/eid"),
    ]);
    confirmedSigners = new Map(signers.signers.map(item => [item.email.toLowerCase(), item]));
    element("regulated-options").hidden = !signers.signers.length;
    element("eid-setting").hidden = !identity.available;
    element("certificate-policy-row").hidden = !providers.options.length;
    selectedPolicy.replaceChildren(new Option("Use the assigned certificate", ""),
      ...providers.options.map(item => new Option(item.label + " · " + item.policy, JSON.stringify(item))));
    updateCertificatePins();

    element("upload-primary").hidden = !registered;
    element("template-intro").hidden = !templates.length;
    element("prepare").hidden = !templates.length;
    useTemplate();
    show("compose");
    if (!registered && !templates.length) notice("This project has no signing templates yet.");
    await openRequestedAgreement();
  };
  const signInFeedback = (error) => {
    if (error?.code === "second_factor_required") {
      location.replace("/workspace/security");
      return;
    }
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
    searchGeneration++;
    searchResults.replaceChildren();
    searchFeedback.textContent = "";
    moreAgreements.hidden = true;
    element("resume-tools").open = false;
    element("agreement-search").reset();
    id = undefined;
    credential = undefined;
    clearPreview();
    draft = undefined;
    previous = undefined;
    element("prepare").reset();
    element("upload-primary").reset();
    primaryUpload = undefined;
    element("recipients").replaceChildren();
    element("recipients-form").reset();
    element("attachment-previews").replaceChildren();
    element("template-fields").replaceChildren();
    element("template").replaceChildren();
    element("envelope").value = "";
    element("api-access").open = false;
    signInFeedback();
    showSignIn();
    show("access");
    element("login-link").focus();
  });
  const groupStages = () => {
    const cards = [...element("recipients").children];
    const stageOf = (card) => Number(card.querySelector(".signing-stage")?.value) || 1;
    const sizes = new Map();
    for (const card of cards) sizes.set(stageOf(card), (sizes.get(stageOf(card)) ?? 0) + 1);
    const seen = new Map();
    for (const card of cards) {
      const stage = stageOf(card);
      const position = (seen.get(stage) ?? 0) + 1;
      seen.set(stage, position);
      card.style.setProperty("order", String(stage));
      card.classList.toggle("stage-first", position === 1);
      card.classList.toggle("stage-last", position === sizes.get(stage));
      card.querySelector(".stage-chip").textContent = String(stage);
      card.querySelector(".stage-name").textContent = sizes.get(stage) > 1
        ? `Stage ${stage} · sign in parallel` : `Stage ${stage}`;
    }
  };
  element("recipients").addEventListener("change", groupStages);
  element("recipients-form").addEventListener("reset", () => queueMicrotask(groupStages));
  const openPreview = async (revision, roles, fromUpload = false) => {
    await showPdf(revision.pdfUrl);
    element("upload-field-help").hidden = !fromUpload;
    element("save-template-panel").hidden = readOnly;
    const recipients = element("recipients");
    const previousEmails = new Map([...recipients.querySelectorAll('input[type="email"]')]
      .map((input) => [input.name, input.value]));
    const named = element("recipient-names");
    const previousNames = new Map([...named.querySelectorAll("input")].map(input => [input.name, input.value]));
    const codes = element("recipient-access-codes");
    const previousCodes = new Map([...codes.querySelectorAll("input")].map(input => [input.name, input.value]));
    codes.replaceChildren(...roles.map(role => {
      const row = document.createElement("div");
      const label = document.createElement("label");
      label.textContent = "Private code for " + roleLabel(role);
      const input = document.createElement("input");
      input.name = role;
      input.value = previousCodes.get(role) ?? "";
      input.autocomplete = "off";
      input.maxLength = 32;
      input.pattern = "(?:[A-Za-z0-9_]|-){32}";
      const generate = document.createElement("button");
      generate.type = "button";
      generate.textContent = "Generate code";
      generate.addEventListener("click", () => {
        const bytes = crypto.getRandomValues(new Uint8Array(24));
        input.value = btoa(String.fromCharCode(...bytes)).replaceAll("+", "-").replaceAll("/", "_");
        input.select();
      });
      label.append(input);
      row.append(label, generate);
      return row;
    }));
    named.replaceChildren(...roles.map(role => {
      const label = document.createElement("label");
      label.textContent = roleLabel(role) + " full name";
      const input = document.createElement("input");
      input.type = "text";
      input.name = role;
      input.maxLength = 64;
      input.value = previousNames.get(role) ?? "";
      label.append(input);
      return label;
    }));
    purposeRows.replaceChildren(...roles.map(role => {
      const label = document.createElement("label");
      label.textContent = "Signature meaning for " + roleLabel(role);
      const select = document.createElement("select");
      select.name = role;
      select.replaceChildren(...["signature", "authorship", "responsibility", "review"].map(value => new Option(value, value)));
      label.append(select);
      return label;
    }));
    const previousStages = new Map([...recipients.querySelectorAll("select")]
      .map((select) => [select.name, select.value]));
    recipients.replaceChildren(...roles.map((role, index) => {
      const card = document.createElement("div");
      card.className = "recipient-card";
      const chip = document.createElement("span");
      chip.className = "stage-chip";
      chip.setAttribute("aria-hidden", "true");
      const stageName = document.createElement("span");
      stageName.className = "stage-name";
      stageName.setAttribute("aria-hidden", "true");
      const row = document.createElement("div");
      row.className = "recipient-row";
      const meta = document.createElement("div");
      meta.className = "recipient-meta";
      const avatar = document.createElement("span");
      avatar.className = `avatar c${index % 5}`;
      const short = roleLabel(role);
      avatar.textContent = /\d/.test(short) ? short[0] + short.match(/\d+/)[0] : short.slice(0, 2).toUpperCase();
      avatar.setAttribute("aria-hidden", "true");
      const title = document.createElement("label");
      title.className = "role";
      title.htmlFor = `recipient-${index}`;
      title.textContent = `${roleLabel(role)} email`;
      const input = document.createElement("input");
      input.type = "email";
      input.id = title.htmlFor;
      input.name = role;
      input.maxLength = 254;
      input.required = true;
      input.placeholder = "name@company.com";
      input.value = previousEmails.get(role) ?? "";
      const pages = document.createElement("small");
      pages.className = "where";
      pages.textContent = placements(revision.fields.filter((field) => field.role === role));
      const stage = document.createElement("select");
      stage.name = role;
      stage.className = "signing-stage";
      stage.setAttribute("aria-label", `Signing stage for ${roleLabel(role)}`);
      stage.replaceChildren(...roles.map((_, step) => new Option(`Stage ${step + 1}`, step + 1)));
      stage.value = previousStages.get(role) ?? String(index + 1);
      if (!stage.value) stage.value = String(index + 1);
      stage.hidden = roles.length === 1;
      meta.append(title, pages);
      row.append(avatar, meta, stage, input);
      card.append(chip, stageName, row);
      return card;
    }));
    groupStages();
    const extraRoles = Object.fromEntries(["approver", "witness", "reader", "cc"].map((kind) => {
      let role = kind;
      let suffix = 2;
      while (roles.includes(role)) role = `${kind}-${suffix++}`;
      return [kind, role];
    }));
    const previousPins = new Map([...certificatePins.querySelectorAll("input")].map(input => [input.name, input.value]));
    certificatePins.replaceChildren(...roles.map(role => {
      const label = document.createElement("label");
      label.textContent = `${roleLabel(role)} certificate SHA-256 fingerprint`;
      const input = document.createElement("input");
      input.name = role;
      input.pattern = "[0-9A-Fa-f]{64}";
      input.maxLength = 64;
      input.setAttribute("list", "approved-certificate-pins");
      input.value = previousPins.get(role) ?? "";
      label.append(input);
      return label;
    }));
    refreshPins();
    draft = {revision, roles, extraRoles, uploads: new Map()};
    show("preview");
    element("preview-heading").focus();
  };
  bind(element("prepare"), "submit", async () => {
    const data = Array.isArray(template.textFields)
      ? Object.fromEntries([...element("template-fields").querySelectorAll("textarea")].map((input) => [input.name, input.value.trim()]))
      : JSON.parse(element("data").value);
    const body = JSON.stringify({templateId: template.id, templateSha256: template.sha256, data});
    if (body !== previous) intent = crypto.randomUUID();
    previous = body;
    const revision = await json("/v1/signing/revisions", {method: "POST", headers: {"Idempotency-Key": intent}, body});
    await openPreview(revision, [...new Set(revision.fields.map((field) => field.role))]);
  });
  const uploadPdf = async (file, intent) => {
    if (file.size > 24 * 1024 * 1024) throw new Error(messages.envelope_document_limit);
    return json("/cloud/v1/documents", {
      method: "POST", headers: {"Idempotency-Key": intent},
      body: JSON.stringify({pdf: await base64File(file), fields: []}),
    });
  };
  bind(element("upload-primary"), "submit", async () => {
    const file = element("primary-pdf").files[0];
    const count = element("signer-count").valueAsNumber;
    if (file !== primaryUpload?.file) {
      primaryUpload = {file, intent: crypto.randomUUID()};
      element("recipients").replaceChildren();
      certificatePins.replaceChildren();
      element("recipients-form").reset();
      element("attachment-previews").replaceChildren();
    }
    primaryUpload.revision ??= await uploadPdf(file, primaryUpload.intent);
    if (draft && primaryUpload.draft === draft && draft.roles.length === count) {
      await showPdf(draft.revision.pdfUrl);
      show("preview");
      element("preview-heading").focus();
      return;
    }
    const roles = Array.from({length: count}, (_, index) => `signer-${index + 1}`);
    await openPreview(primaryUpload.revision, roles, true);
    if (primaryUpload.revision.formFlattened) notice("The form values are now part of the PDF. Review them in the preview before sending.");
    primaryUpload.draft = draft;
  });
  bind(element("edit"), "click", () => show("compose"));
  bind(element("original"), "click", () => download(draft.revision.pdfUrl, "agreement.pdf"));
  const editDraftFields = (document, onSave) => {
    const role = draft.extraRoles.witness;
    return editFields([{source: document, label: "PDF"}], [...draft.roles, role], onSave, role);
  };
  bind(element("edit-fields"), "click", () => editDraftFields(draft.revision, (revision) => {
    draft.revision = revision;
  }));
  const attach = async (file) => {
    if (!draft.uploads.has(file)) draft.uploads.set(file, {intent: crypto.randomUUID()});
    const upload = draft.uploads.get(file);
    upload.document ??= await uploadPdf(file, upload.intent);
    return upload;
  };
  element("attachments").addEventListener("change", () => {
    const items = [...element("attachments").files].flatMap((file) => [
      [`Preview ${file.name}`, async () => {
        const upload = await attach(file);
        await showPdf(upload.document.pdfUrl);
        if (upload.document.formFlattened) notice("Review the preserved form values before sending.");
      }],
      [`Edit fields in ${file.name}`, async () => {
        const upload = await attach(file);
        await editDraftFields(upload.document, (revision) => { upload.document = revision; });
      }],
    ]);
    if (items.length) items.unshift(["Preview main PDF", () => showPdf(draft.revision.pdfUrl)]);
    element("attachment-previews").replaceChildren(...items.map(([label, action]) => {
      const button = document.createElement("button");
      button.className = "secondary";
      button.type = "button";
      button.textContent = label;
      bind(button, "click", action);
      return button;
    }));
  });

  bind(element("review-fields"), "click", async () => {
    const files = [...element("attachments").files];
    const current = draft;
    const entries = [{source: draft.revision, label: "Main PDF"}];
    for (const file of files) {
      const upload = await attach(file);
      if (draft !== current || ![...element("attachments").files].includes(file)) return;
      entries.push({source: upload.document, label: file.name});
    }
    const witness = element("witness-email").value.trim() ? [draft.extraRoles.witness] : [];
    await editFields(entries, [...draft.roles, ...witness], undefined, draft.extraRoles.witness);
  });

  const signingSchedule = () => {
    return Object.fromEntries([
      ["reminderAfterMinutes", element("reminder-after").valueAsNumber],
      ["reminderEveryMinutes", element("reminder-every").valueAsNumber],
      ["expiresInDays", element("deadline-days").valueAsNumber],
    ].filter(([, value]) => Number.isFinite(value)));
  };
  bind(element("save-template"), "click", async () => {
    const id = element("save-template-id");
    if (!id.value.trim() || !id.reportValidity()) throw new Error("Enter a template identifier.");
    const stages = [...element("recipients").querySelectorAll(".signing-stage")].map(select => Number(select.value));
    const roles = draft.roles.map((role, index) => ({role, kind:"signer", stage:stages[index],
      ...(eidVerification.checked ? {auth:"eid_easy"} : emailVerification.checked ? {auth:"email_otp"} : {})}));
    const {revisionId, pdfSha256} = draft.revision;
    const published = await json("/cloud/v1/envelope-templates/" + encodeURIComponent(id.value.trim()) + "/versions", {
      method: "POST", body: JSON.stringify({primaryDocument:{revisionId,pdfSha256}, roles, ...signingSchedule()}),
    });
    notice("Template " + published.id + " version " + published.version + " published.");
  }, error => { if (error) notice(error.message); });
  bind(element("recipients-form"), "submit", async () => {
    const {revision} = draft;
    const recipients = [...element("recipients").querySelectorAll('input[type="email"]')]
      .map((input) => input.value.trim());
    const names = [...element("recipient-names").querySelectorAll("input")]
      .map((input) => input.value.trim());
    const privateCodes = [...element("recipient-access-codes").querySelectorAll("input")].map(input => input.value.trim());
    const signingStages = [...element("recipients").querySelectorAll("select")]
      .map((select) => Number(select.value));
    const approver = element("approver-email").value.trim();
    const auth = emailVerification.checked ? "email_otp" : "link";
    const reminders = signingSchedule();
    if (eidVerification.checked && names.some(name => !name)) throw new Error(messages.eid_identity_name_required);
    if (eidVerification.checked && (regulated.checked || privateCodes.some(Boolean))) {
      throw new Error("Choose eID Easy, a private code or a confirmed workspace account for each signer.");
    }
    const delegation = auth === "email_otp" && allowDelegation.checked ? {delegationAllowed: true} : {};
    const extras = [
      ["approver", 1],
      ["witness", Math.max(...signingStages) + Number(!!approver) + 1],
      ["reader", 1],
      ["cc", 0],
    ].flatMap(([kind, stage]) => {
      const email = element(`${kind}-email`).value.trim();
      if (!email) return [];
      const policy = kind === "approver" || kind === "witness" ? delegation : {};
      return [{role: draft.extraRoles[kind], email, kind, stage, auth, ...policy}];
    });
    const seen = new Map();
    recipients.forEach((email, index) => {
      const key = email.toLowerCase();
      if (!seen.has(key)) seen.set(key, []);
      seen.get(key).push(index);
    });
    for (const group of seen.values()) {
      if (group.length === 1) continue;
      if (eidVerification.checked) throw new Error(messages.distinct_recipients_required);
      const dedicated = group.every(index => privateCodes[index]);
      if ((!dedicated && (auth !== "email_otp" || allowDelegation.checked || personalCertificates.checked
          || new Set(group.map(index => signingStages[index])).size !== group.length))
        || group.some(index => !names[index])
        || new Set(group.map(index => names[index].toLowerCase())).size !== group.length) {
        throw new Error("For a shared mailbox, use different names and private codes. With email codes, use separate stages and turn off delegation.");
      }
    }
    for (const recipient of extras) {
      const email = recipient.email.toLowerCase();
      if (seen.has(email)) throw new Error(messages.distinct_recipients_required);
      seen.set(email, []);
    }
    const files = [...element("attachments").files];
    if (personalCertificates.checked && (files.length || extras.length || allowDelegation.checked
      || new Set(signingStages).size !== signingStages.length)) {
      throw new Error(messages.unsupported_certificate_envelope);
    }
    if (files.length >= 16 || files.reduce((size, file) => size + file.size, 0) > 32 * 1024 * 1024) {
      throw new Error(messages.envelope_document_limit);
    }
    const reference = ({revisionId, pdfSha256}) => ({revisionId, pdfSha256});
    const documents = [reference(revision)];
    for (const file of files) {
      documents.push(reference((await attach(file)).document));
    }
    const people = draft.roles.map((role, index) => ({
      role, email: recipients[index], kind: "signer", stage: signingStages[index] + Number(!!approver), auth, ...delegation,
      ...(eidVerification.checked ? {auth:"eid_easy", delegationAllowed:false} : {}),
      ...(names[index] ? {expectedName: names[index]} : {}),
    }));
    for (const [index, code] of privateCodes.entries()) {
      if (!code) continue;
      if (!/^[A-Za-z0-9_-]{32}$/.test(code)) throw new Error(messages.invalid_recipient_access_code);
      people[index].auth = "external_code";
      delete people[index].delegationAllowed;
      people[index].accessCodeSha256 = await sha256(code);
    }
    const selected = personalCertificates.checked ? certificateOption() : null;
    if (selected?.hosted && names.some(name => !name)) throw new Error("Enter the full legal name of each certificate signer.");
    if (personalCertificates.checked && !selected?.hosted) {
      const fingerprints = [...certificatePins.querySelectorAll("input")];
      people.forEach((person, index) => { person.certificateSha256 = fingerprints[index].value.toLowerCase(); });
    }
    people.unshift(...extras.filter(({kind}) => kind === "approver"));
    people.push(...extras.filter(({kind}) => kind !== "approver"));
    if (regulated.checked) {
      if (personalCertificates.checked || people.some(person => !["signer","approver","witness"].includes(person.kind))) {
        throw new Error("Use confirmed signer, approver or witness accounts for regulated records.");
      }
      const purposes = new Map([...purposeRows.querySelectorAll("select")].map(select => [select.name,select.value]));
      for (const person of people) {
        const confirmed = confirmedSigners.get(person.email.toLowerCase());
        if (!confirmed) throw new Error("Confirm the workspace identity for " + person.email + " before sending.");
        person.memberId = confirmed.id;
        person.signatureMeaning = purposes.get(person.role) ?? (person.kind === "witness" ? "witness" : "approval");
        person.auth = "link";
        delete person.delegationAllowed;
        delete person.accessCodeSha256;
      }
    }
    const body = JSON.stringify({documents, recipients: people, ...reminders,
      ...(regulated.checked ? {regulatedRecords:true} : {}),
      ...(selected ? {certificatePolicy:selected.policy, certificateProvider:selected.provider} : {}),
    });
    if (body !== draft.sentBody) {
      draft.sentBody = body;
      draft.sendIntent = crypto.randomUUID();
    }
    const result = await json("/cloud/v1/envelopes", {
      method: "POST", headers: {"Idempotency-Key": draft.sendIntent}, body,
    });
    clearPreview();
    await track(result.envelopeId);
  });
  bind(element("new"), "click", () => {
    resetTracking();
    if (readOnly) {
      show("browse");
      element("resume-tools").open = true;
      element("agreement-query").focus();
      return;
    }
    draft = undefined;
    previous = undefined;
    element("prepare").reset();
    element("upload-primary").reset();
    primaryUpload = undefined;
    element("recipients-form").reset();
    element("attachment-previews").replaceChildren();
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
    const query = new URLSearchParams(location.search);
    const oidc = query.get("oidc");
    if (oidc && oidc.startsWith("oidc_") && Object.hasOwn(signInProblems, oidc)) {
      query.delete("oidc");
      const search = query.toString();
      history.replaceState(null, "", location.pathname + (search ? `?${search}` : ""));
      showSignIn();
      signInFeedback({code: oidc});
      return;
    }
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
  return name.trim().split(/\s+/).filter(Boolean).slice(0, 3).map((word) => [...word][0]).join("").toUpperCase();
}
function pageList(pages) {
  if (pages.length === 1) return `page ${pages[0]}`;
  return `pages ${pages.slice(0, -1).join(", ")} and ${pages[pages.length - 1]}`;
}

function eIdBytes(value) {
  if (typeof value !== "string" || value.length > 36_000) throw new Error("The card provider returned invalid data.");
  const encoded = value.replace(/-----BEGIN CERTIFICATE-----|-----END CERTIFICATE-----|\s/g, "");
  if (/^(?:[0-9a-f]{2})+$/i.test(encoded)) {
    return btoa(encoded.match(/../g).map(byte => String.fromCharCode(parseInt(byte, 16))).join(""));
  }
  return btoa(atob(encoded));
}

function eIdMessage(frame, origin, operation, send) {
  return new Promise((resolve, reject) => {
    const cleanup = () => {
      clearTimeout(timer);
      window.removeEventListener("message", receive);
    };
    const receive = event => {
      if (event.origin !== origin || event.source !== frame.contentWindow || event.data?.operation !== operation) return;
      cleanup();
      const status = event.data.status;
      if (status === "OK" || (operation !== "ready" && status == null)) resolve(event.data);
      else reject(new Error("The card provider could not complete the request."));
    };
    const timer = setTimeout(() => {
      cleanup();
      reject(new Error("The card provider did not respond. Try again."));
    }, 120_000);
    window.addEventListener("message", receive);
    send();
  });
}

function signaturePad(canvas, changed) {
  const context = canvas.getContext("2d");
  context.strokeStyle = "#193352";
  context.lineWidth = 2.4;
  context.lineJoin = "round";
  context.lineCap = "round";
  const strokes = [];
  let current;
  let pointer;
  let count = 0;
  const point = event => {
    const rect = canvas.getBoundingClientRect();
    const coordinate = (position, edge, size) => Math.round(Math.max(0, Math.min(1, (position - edge) / size)) * 1000);
    return [coordinate(event.clientX, rect.left, rect.width), coordinate(event.clientY, rect.top, rect.height)];
  };
  canvas.addEventListener("pointerdown", event => {
    if (event.button !== 0 || pointer !== undefined || strokes.length >= 32 || count >= 1023) return;
    canvas.setPointerCapture(event.pointerId);
    pointer = event.pointerId;
    current = [point(event)];
    count++;
  });
  canvas.addEventListener("pointermove", event => {
    if (event.pointerId !== pointer || count >= 1024) return;
    const next = point(event);
    const previous = current.at(-1);
    if (previous[0] === next[0] && previous[1] === next[1]) return;
    context.beginPath();
    context.moveTo(previous[0] * canvas.width / 1000, previous[1] * canvas.height / 1000);
    context.lineTo(next[0] * canvas.width / 1000, next[1] * canvas.height / 1000);
    context.stroke();
    current.push(next);
    count++;
  });
  const complete = event => {
    if (event.pointerId !== pointer) return;
    if (current.length > 1) strokes.push(current);
    else count--;
    current = undefined;
    pointer = undefined;
    changed();
  };
  canvas.addEventListener("pointerup", complete);
  canvas.addEventListener("pointercancel", complete);
  canvas.addEventListener("lostpointercapture", complete);
  return {
    strokes,
    clear() {
      current = undefined;
      pointer = undefined;
      strokes.length = 0;
      count = 0;
      context.clearRect(0, 0, canvas.width, canvas.height);
      changed();
    },
  };
}

async function recipient() {
  credential = location.hash.slice(1);
  const parentOrigin = element("recipient").dataset.embedOrigin;
  const embeddedEvent = status => {
    if (parentOrigin && window.parent !== window) {
      window.parent.postMessage({type: "pressjet.signing", status}, parentOrigin);
    }
  };
  const base = "/v1/signing/invitation";
  let view;
  let pdfReady = false;
  let reviewing = false;
  let sealing = false;
  let initialsEdited = false;
  let certificateRequest;
  let hostedSignatureId;
  let hostedSignatureAttempt;
  let cardSignature;
  let remoteAuthorization;
  const remoteOpen = element("remote-open");
  const widgetUrl = element("recipient").dataset.eidWidget;
  const eidFrame = element("eid-frame");
  element("eid-sign").hidden = !widgetUrl;
  const drawStyle = element("signature-style");
  const wantsDrawing = () => !element("signature-options").hidden && drawStyle.value === "draw";
  const pad = signaturePad(element("signature-canvas"), () => updatePreview());
  drawStyle.addEventListener("change", () => updatePreview());
  element("clear-signature").addEventListener("click", () => pad.clear());
  const reviewed = new Set();
  const fieldChoice = element("review-field");
  const fieldStatus = element("invitation-field-status");
  const fillField = element("fill-review-field");
  const formTargets = new Map();
  let fieldCursor = "";
  let pdfPosition;
  let pdfRevision;
  let pdfFetch;
  let shownPage = 1;
  let raster;
  const clearRaster = () => {
    if (raster) URL.revokeObjectURL(raster.url);
    raster = undefined;
    element("guided-page-image").removeAttribute("src");
    element("guided-page").hidden = true;
  };
  addEventListener("pagehide", () => {
    pdfFetch?.abort();
    clearRaster();
  });
  const fieldKey = (position, field) => `${position}/${field.anchorId}`;
  const documentChoice = element("review-document");
  const currentPosition = () => Number(documentChoice.value) || 1;
  const originalPath = () => view.documents
    ? `/cloud/v1/invitation/documents/${currentPosition()}/original` : `${base}/original`;
  const approver = () => view.kind === "approver";
  const witness = () => view.kind === "witness";
  const readOnly = () => view.kind === "reader" || view.kind === "cc";
  const openPdf = async (page = 1) => {
    const position = currentPosition();
    const revision = view.pdfSha256;
    const selected = view.documents?.find(doc => doc.position === position);
    const geometry = selected?.pages[page - 1];
    const pageStatus = element("document-page-status");
    const native = element("native-document");
    const full = element("open-original-pdf");
    const current = () => !controller.signal.aborted && revision === view.pdfSha256 && position === currentPosition();
    pdfFetch?.abort();
    const controller = new AbortController();
    pdfFetch = controller;
    element("guided-pages").hidden = !selected;
    if (selected) {
      shownPage = page;
      element("previous-document-page").disabled = page <= 1;
      element("next-document-page").disabled = page >= selected.pages.length;
      pageStatus.textContent = `Loading page ${page}…`;
      native.hidden = true;
      full.hidden = true;
      if (raster?.position !== position || raster.page !== page || raster.revision !== revision) {
        element("guided-page").hidden = true;
      }
    }
    try {
      if (!previewUrl || pdfPosition !== position || pdfRevision !== revision) {
        const bytes = await (await request(originalPath(), {signal: controller.signal})).blob();
        if (!current()) return;
        clearPreview();
        previewUrl = URL.createObjectURL(bytes);
        pdfPosition = position;
        pdfRevision = revision;
      }

      if (selected) {
        full.href = previewUrl;
        full.hidden = false;
      }
      if (geometry) {
        try {
          if (raster?.position !== position || raster.page !== page || raster.revision !== revision) {
            const response = await request(`${originalPath()}?page=${page}`, {signal: controller.signal});
            const blob = await response.blob();
            if (!current()) return;
            clearRaster();
            raster = {position, revision, page, url: URL.createObjectURL(blob)};
          }
          const image = element("guided-page-image");
          image.alt = `PDF ${position}, page ${page} of ${selected.pages.length}`;
          image.src = raster.url;
          const entry = fieldEntries().find(item => item.key === fieldCursor && item.position === position && item.field.page === page);
          const box = element("guided-field-box");
          box.hidden = !entry;
          if (entry) {
            const {x, y, width, height} = entry.field;
            Object.assign(box.style, {
              left: `${x / geometry.width * 100}%`, top: `${y / geometry.height * 100}%`,
              width: `${width / geometry.width * 100}%`, height: `${height / geometry.height * 100}%`,
            });
          }
          element("guided-page").hidden = false;
          pageStatus.textContent = `Page ${page} of ${selected.pages.length}`;
        } catch {
          if (!current()) return;
          pageStatus.textContent = `Page ${page} · Using the PDF viewer`;
          native.hidden = false;
        }
      } else native.hidden = false;
      if (!native.hidden) {
        const target = page === 1 ? previewUrl : `${previewUrl}#page=${page}`;
        if (element("pdf").getAttribute("src") !== target) element("pdf").src = target;
      }
      reviewed.add(position);
      pdfReady = true;
      fillReview();
    } catch (error) {
      if (current()) throw error;
    }
  };
  addEventListener("pageshow", (event) => {
    if (event.persisted && document.body.dataset.view === "review") {
      openPdf(shownPage).catch(failure);
    }
  });
  const screens = ["loading", "intro", "review", "sealing", "outcome", "verify"];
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
  const heading = (title, rest, id = "outcome-title") => {
    const em = document.createElement("em");
    em.textContent = rest;
    element(id).replaceChildren(`${title} `, em);
  };
  const outcome = ({art, title, rest, body, card, downloads: files = false, receipt = true}) => {
    closeDialogs();
    const hero = element("hero");
    if (hero.dataset.art !== art) {
      hero.replaceChildren(element(`art-${art}`).content.cloneNode(true));
      hero.dataset.art = art;
    }
    heading(title, rest);
    element("outcome-body").textContent = body;
    const box = element("outcome-card");
    box.replaceChildren(...(card ?? []));
    box.hidden = !card?.length;
    element("receipt").textContent = receipt && view?.decision?.receiptId ? `Receipt ${view.decision.receiptId}` : "";
    element("downloads").hidden = !files;
    showView("outcome");
  };
  const own = (fields) => fields.filter((field) => field.role === view.role);
  const mine = () => own(view.documents?.flatMap((doc) => doc.fields) ?? view.fields);
  const currentFields = () => own(view.documents?.find((doc) => doc.position === currentPosition())?.fields ?? view.fields);
  const fieldEntries = () => (view.documents ?? [{position: 1, fields: view.fields}])
    .flatMap(({position, fields}) => own(fields).sort(fieldOrder)
      .map((field) => ({position, field, key: fieldKey(position, field)})));
  const fieldCaption = ({position, field}) => `${fieldLabel(field)} · ${view.documents?.length > 1 ? `PDF ${position} · ` : ""}Page ${field.page}`;
  const pendingField = ({key, field}) => {
    if (field.required === false || automaticField(field.mark)) return false;
    return !formTargets.get(key)?.complete();
  };
  const updateFieldGuide = () => {
    const entries = fieldEntries();
    element("field-guide").hidden = readOnly() || approver() || !entries.length;
    const options = entries.map(entry => ({
      value: entry.key,
      label: `${fieldCaption(entry)}${entry.field.required === false ? " · Optional" : ""}`,
    }));
    if (options.length + 1 !== fieldChoice.options.length || options.some(({value, label}, index) =>
      fieldChoice.options[index + 1]?.value !== value || fieldChoice.options[index + 1]?.text !== label)) {
      const placeholder = new Option("Choose a field", "");
      placeholder.disabled = true;
      fieldChoice.replaceChildren(placeholder, ...options.map(({value, label}) => new Option(label, value)));
    }
    fieldChoice.value = fieldCursor;
    const entry = entries.find(item => item.key === fieldCursor);
    fillField.hidden = !entry || automaticField(entry.field.mark);
    const count = entries.filter(pendingField).length;
    // The ring tracks fields filled on the page; the signature itself is added when the signer submits.
    const filled = entries.filter(entry => formTargets.has(entry.key) && entry.field.required !== false && !automaticField(entry.field.mark));
    const total = filled.length;
    const done = filled.filter(entry => !pendingField(entry)).length;
    element("ring").hidden = readOnly() || !total;
    element("ring").style.setProperty("--p", `${total ? Math.round(done / total * 100) : 0}%`);
    element("ring-label").textContent = `${done}/${total}`;
    element("ring").setAttribute("aria-label", `${done} of ${total} required ${total === 1 ? "field" : "fields"} complete`);
    element("invitation-next-field").disabled = !count;
    fieldStatus.textContent = entry
      ? `${fieldCaption(entry)} · ${count} required ${count === 1 ? "field" : "fields"} pending`
      : `${count} required ${count === 1 ? "field" : "fields"} pending`;
  };
  const goToInvitationField = async (entry) => {
    if (!entry) return;
    fieldCursor = entry.key;
    if (view.documents) documentChoice.value = entry.position;
    updateFieldGuide();
    await openPdf(entry.field.page);
  };
  const groups = () => Object.keys(fieldNames).map((mark) => ({
    mark,
    pages: [...new Set(currentFields().filter((field) => (field.mark ?? "signature") === mark).map((field) => field.page))]
      .sort((a, b) => a - b),
  })).filter((group) => group.pages.length);
  const values = [];
  let formRevision;
  const inputLabel = (caption, input) => {
    const label = document.createElement("label");
    if (input.type === "checkbox" || input.type === "radio") {
      label.className = "check";
      label.append(input, caption);
    } else {
      label.append(caption, input);
    }
    return label;
  };
  const formField = (field, position) => {
    const mark = field.mark;
    const caption = fieldLabel(field);
    if (automaticField(mark)) {
      const text = document.createElement("p");
      text.textContent = mark === "signedDate" ? `${caption} uses the date you sign (UTC).` : `${caption} uses the name on your receipt.`;
      return text;
    }
    const required = field.required !== false;
    const maximum = Math.min(64, Math.floor((field.width - 12) / 6.6));
    let control, getValue;
    if (mark === "dropdown") {
      const select = document.createElement("select");
      select.required = required;
      select.append(new Option(required ? "Choose an option" : "No selection", ""));
      select.append(...field.options.map(value => new Option(value, value)));
      control = inputLabel(caption, select);
      getValue = () => select.value;
    } else if (mark === "radio") {
      const choices = document.createElement("fieldset");
      choices.className = "choices";
      const legend = document.createElement("legend");
      legend.textContent = caption;
      choices.append(legend);
      const options = required ? field.options : ["", ...field.options];
      const buttons = options.map((option, index) => {
        const button = document.createElement("input");
        button.type = "radio";
        button.name = `field-${position}-${field.anchorId}`;
        button.value = option;
        button.required = required && index === 0;
        button.checked = !required && index === 0;
        choices.append(inputLabel(option || "No selection", button));
        return button;
      });
      control = choices;
      getValue = () => buttons.find(button => button.checked)?.value ?? "";
    } else {
      const input = document.createElement("input");
      input.type = {date: "date", email: "email", checkbox: "checkbox"}[mark] ?? "text";
      input.required = required;
      input.maxLength = mark === "text" ? 128 : maximum;
      if (mark === "date") {
        input.min = "0001-01-01";
        input.max = "9999-12-31";
      }
      if (mark === "number") {
        input.inputMode = "decimal";
        input.pattern = "-?[0-9]+(\\.[0-9]+)?";
        input.maxLength = Math.min(32, maximum);
      }
      control = inputLabel(caption, input);
      getValue = () => mark === "checkbox" ? input.checked : input.value.trim();
    }
    values.push(() => ({document: position, anchorId: field.anchorId, value: getValue()}));
    const inputs = [...control.querySelectorAll("input, select")];
    formTargets.set(fieldKey(position, field), {
      focus: () => (inputs.find(input => input.checked) ?? inputs[0]).focus(),
      complete: () => Boolean(getValue()) && inputs.every(input => input.validity.valid),
    });
    return control;
  };
  const fillDataFields = () => {
    if (formRevision === view.revisionId) return;
    formRevision = view.revisionId;
    values.length = 0;
    formTargets.clear();
    const groups = (view.documents ?? []).flatMap(doc => {
      const fields = own(doc.fields).filter(field => !signatureField(field.mark));
      if (!fields.length) return [];
      const group = document.createElement("fieldset");
      const heading = document.createElement("legend");
      heading.textContent = `PDF ${doc.position} fields`;
      group.append(heading, ...fields.map(field => formField(field, doc.position)));
      return [group];
    });
    const formFields = element("decision-fields");
    formFields.replaceChildren(...groups);
    formFields.hidden = !groups.length;
  };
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
    const pages = view.documents ? view.documents.reduce((sum, doc) => sum + doc.pages.length, 0) : view.pages.length;
    element("stat-pages").textContent = String(pages);
    element("stat-pages-label").textContent = pages === 1 ? "page" : "pages";
    const documentCount = view.documents?.length ?? 1;
    element("stat-documents").hidden = documentCount < 2;
    element("stat-documents").textContent = `${documentCount} documents`;
    element("stat-verified").hidden = !accessProof;
    element("stat-places").textContent = String(fields.length);
    element("intro-stamp").hidden = readOnly() || !fields.length;
    const hasData = fields.some(field => !signatureField(field.mark));
    const [stampNoun, stampNote] = hasData ? [fields.length === 1 ? "field" : "fields", "to complete"]
      : approver() ? ["signature", "fields"] : [fields.length === 1 ? "place" : "places", "to sign"];
    element("stat-places-label").textContent = stampNoun;
    element("stat-places-note").textContent = stampNote;
    const prior = view.priorAcceptance;
    element("intro-lede").textContent = readOnly() ? "Read the documents shared by the sender."
      : witness() ? "Review the documents and sign as a witness to the recorded signing steps."
      : approver() ? "Review the documents and record your approval."
      : hasData ? "Review the documents, complete your fields and sign."
      : prior
      ? `${prior.name} has completed their step. Read the documents, then add your name in ${fields.length === 1 ? "one place" : `${fields.length} places`}.`
      : `Read it, then add your name in ${fields.length === 1 ? "one place" : `${fields.length} places`}. It takes about a minute.`;
    const role = readOnly() ? "Read access" : approver() ? "Reviewing" : `Signing as ${roleLabel(view.role, view.kind)}`;
    element("role").textContent = `${role} · ${pages} ${pages === 1 ? "page" : "pages"}`;
    const priorChip = element("prior");
    priorChip.hidden = !prior;
    if (prior) priorChip.textContent = `${prior.name} completed the preceding stage`;
    element("signature-places").hidden = approver() || !parts.length;
    element("places").replaceChildren(...parts.map((group, index) => {
      const item = document.createElement("li");
      item.className = "place";
      const n = document.createElement("span");
      n.className = "n";
      n.textContent = String(index + 1);
      const what = document.createElement("span");
      what.className = "what";
      what.textContent = fieldNames[group.mark];
      const where = document.createElement("span");
      where.className = "where";
      where.textContent = pageList(group.pages);
      item.append(n, what, where);
      return item;
    }));
    const all = [...new Set(currentFields().map((field) => field.page))].sort((a, b) => a - b);
    element("dock-kicker").textContent = view.documents
      ? `${reviewed.size} of ${view.documents.length} PDFs opened`
      : `${fields.length} ${fields.length === 1 ? "place" : "places"} · ${pageList(all)}`;
    element("dock").hidden = readOnly();
    element("dock-space").hidden = readOnly();
    element("decline-open").hidden = readOnly();
    element("delegate-open").hidden = !view.delegationAllowed;
    element("decision-menu-rule").hidden = readOnly();
    element("dock-title").textContent = approver() ? "Record your approval" : "Add your name and sign";
    element("open-sheet").textContent = approver() ? "Approve" : "Sign";
    element("open-sheet").disabled = !!view.documents?.some((doc) => !reviewed.has(doc.position));
    element("begin").firstChild.nodeValue = readOnly() ? "Read agreement" : approver() ? "Review for approval"
      : witness() ? "Review and witness" : "Review and sign";
    element("sheet-title").textContent = approver() ? "Your approval" : witness() ? "Your witness signature" : "Your signature";
    element("sheet-description").textContent = approver()
      ? "Your name is recorded on the approval receipt."
      : "Your typed name is placed on every marked page.";
    element("signature-options").hidden = !view.documents || !!view.certificateSha256 || !!view.hostedCertificate
      || !fields.some(field => field.mark === "signature");
    element("signature-preview").hidden = approver() || wantsDrawing();
    element("certificate-signing").hidden = !view.certificateSha256 && !view.hostedCertificate;
    element("hosted-signature").hidden = !view.hostedCertificate;
    element("remote-certificate").hidden = !view.remoteCertificates?.length;
    element("manual-certificate-signing").hidden = Boolean(view.certificatePolicy);
    if (view.remoteCertificates?.length && !element("remote-provider").options.length) {
      element("remote-provider").replaceChildren(...view.remoteCertificates.map(method => new Option(method.label, method.provider)));
    }
    if (view.hostedCertificate) element("sheet-description").textContent = "Review the agreement, then authorize its signature in eID Easy.";
    else if (view.certificateSha256) element("sheet-description").textContent = "Use the public certificate assigned to you and sign the digest in your signing tool.";
    element("decline-reason-field").hidden = !approver();
    const needsInitials = fields.some((field) => field.mark === "initials");
    if (view.expectedName) {
      element("name").value = view.expectedName;
      element("name").readOnly = true;
    }
    element("name").maxLength = view.documents ? 128 : 64;
    element("initials").maxLength = view.documents ? 24 : 12;
    element("initials-field").hidden = !needsInitials;
    element("initials").required = needsInitials;
    element("preview-initials").hidden = !needsInitials;
    element("consent-text").textContent = view.regulatedRecords
      ? view.consent + " Signature meaning: " + view.signatureMeaning + "." : view.consent;
    fillDataFields();
    updateFieldGuide();
  };
  const updatePreview = () => {
    const name = element("name").value.trim();
    if (!initialsEdited) element("initials").value = initialsOf(name);
    element("preview-name").textContent = name || "Your name";
    element("preview-initials").textContent = element("initials").value.trim() || "";
    const drawn = wantsDrawing();
    element("drawing-area").hidden = !drawn;
    element("signature-preview").hidden = approver() || drawn;
    const signatureReady = view.hostedCertificate ? !!hostedSignatureId
      : !view.certificateSha256 || (certificateRequest && (cardSignature || element("certificate-signature").files.length));
    const drawingReady = !drawn || pad.strokes.length > 0;
    const ready = name && element("consent").checked && signatureReady && drawingReady && !element("decision").querySelector(":invalid");
    element("adopt").textContent = ready ? (approver() ? "Approve agreement" : witness() ? "Sign as witness" : "Sign agreement")
      : !name ? "Type your name first" : !signatureReady ? "Upload your signature file"
        : !drawingReady ? "Draw your signature first" : !element("consent").checked ? "Tick the box to continue" : "Complete the assigned fields";
    element("adopt").disabled = !ready;
  };
  const otherSigners = () => {
    const rows = [];
    if (view.priorAcceptance) rows.push([initialsOf(view.priorAcceptance.name), "done", view.priorAcceptance.name, roleLabel(view.priorAcceptance.role), ["Completed", "good"], false]);
    return rows;
  };
  const render = async (data) => {
    view = data;
    if (view.brand) {
      element("sign-brand").textContent = view.brand.name;
      document.body.dataset.brandAccent = view.brand.accent;
      const logo = view.brand.logoUrl ?? "/pressjet-icon.svg";
      if (element("sign-brand-logo").getAttribute("src") !== logo) element("sign-brand-logo").src = logo;
    }
    element("refresh").hidden = true;
    notice("");
    const decision = view.decision;
    const signedBy = decision?.name ? decision.name.split(/\s+/)[0] : "";
    if ((view.status === "open" || (readOnly() && view.status === "finalizing")) && !decision) {
      if (view.documents && !documentChoice.options.length) {
        documentChoice.replaceChildren(...view.documents.map(({position}) => new Option(`PDF ${position}`, position)));
        element("document-choice").hidden = view.documents.length === 1;
      }
      fillReview();
      if (!reviewing) { showView("intro"); return readOnly(); }
      showView("review");
      if (!pdfReady) {
        await openPdf();
      }
      return readOnly();
    }
    sealing = false;
    if (decision?.action === "decline") {
      outcome({art: "declined", title: "You declined", rest: "this agreement.",
        body: "We let the sender know. If you change your mind, ask them for a new link."});
      return false;
    }
    if (view.status === "available") {
      if (view.artifactsExpired) {
        outcome({art:"sealed", title:"Agreement", rest:"is complete.",
          body:"The workspace's retention period for signed files has ended.", downloads:false});
        return false;
      }
      documentDownloads(view.documents, "/cloud/v1/invitation", !readOnly());
      outcome({art: "sealed", title: view.documents ? "Agreement" : "Everyone", rest: view.documents ? "is complete." : "has signed.",
        body: "The agreement is complete and sealed. This link now lets you download it.",
        downloads: true});
      return false;
    }
    if (decision && (view.status === "open" || view.status === "finalizing")) {
      const label = approver() ? "Approved" : witness() ? "Witnessed" : "Signed";
      const rows = [...otherSigners(), [initialsOf(decision.name ?? ""), "done", `You · ${decision.name ?? ""}`, roleLabel(view.role), [label, "good"], false]];
      outcome({art: "signed", title: signedBy ? `${label},` : `${label}.`, rest: signedBy ? `thank you ${signedBy}.` : "Thank you.",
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
      outcome({art: "declined", title: "This agreement", rest: "was declined.",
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
  let pendingDecision;
  function verifyView(method, decision = false) {
    const external = method === "external_code";
    const eid = method === "eid_easy";
    const authenticator = method === "authenticator";
    element("regulated-login").hidden = true;
    element("eid-login").hidden = !eid;
    element("verify-form").hidden = eid;
    heading(...(decision ? ["Confirm your", "decision."] : eid ? ["Verify your", "identity."]
      : external ? ["Enter your", "access code."] : ["Verify your", "email."]), "verify-title");
    element("code-field").dataset.length = external ? "" : authenticator ? "6" : "8";
    element("code-hint").textContent = external ? "The sender shares this code with you directly."
      : authenticator ? "Use the current code in your authenticator app."
        : decision ? "Use the newest code from your email." : "Check your inbox for the code.";
    element("verify-instructions").textContent = eid ? "Complete the identity check in eID Easy, then return to this tab." : authenticator ? "Enter a fresh six-digit code from your authenticator app to confirm this decision." : external
      ? "Enter the code the sender shared with you privately."
      : decision ? "Enter the new code sent to your email to confirm this decision."
        : "The sender requires a verification code before you can open the agreement.";
    element("send-code").hidden = external || decision || eid;
    const input = element("verification-code");
    input.inputMode = external ? "text" : "numeric";
    input.pattern = external ? "(?:[A-Za-z0-9_]|-){32}" : authenticator ? "[0-9]{6}" : "[0-9]{8}";
    input.maxLength = external ? 32 : authenticator ? 6 : 8;
    showView("verify");
  }
  const failure = (error) => {
    if (sealing) showView(view?.status === "open" && !view.decision ? "review" : "outcome");
    sealing = false;
    if (error.code === "regulated_signer_session_required") {
      heading("Sign into", "your workspace.", "verify-title");
      element("verify-instructions").textContent = messages.regulated_signer_session_required;
      element("verify-form").hidden = true;
      element("eid-login").hidden = true;
      element("send-code").hidden = true;
      element("regulated-login").hidden = false;
      showView("verify");
      return;
    }
    if (error.code === "access_challenge_required") {
      accessProof = undefined;
      reviewed.clear();
      fieldCursor = "";
      pdfFetch?.abort();
      clearRaster();
      pdfReady = false;
      clearPreview();
      closeDialogs();
      pendingDecision = undefined;
      verifyView(error.details?.method);
      return;
    }
    if (error.code === "not_found" || error.status === 404) {
      outcome({art: "missing", title: "This link", rest: "is no longer active.",
        body: "It may have expired, been used, or the sender canceled the request. Ask the sender for a new link.", receipt: false});
      return;
    }
    if (error.code === "waiting_for_previous_signer") {
      outcome({art: "waiting", title: "Not your turn", rest: "just yet.",
        body: "Earlier signing stages are still open. This link will work when it's your turn.", receipt: false});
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
  bind(element("regulated-resume"), "click", () => follow.start());

  let eidSequence = 0;
  const eidFeedback = element("eid-feedback");
  const eidLink = element("eid-link");
  async function waitForEid(id, current) {
    for (let attempt = 0; attempt < 300 && current === eidSequence; attempt++) {
      await new Promise(resolve => setTimeout(resolve, 1500));
      if (current !== eidSequence) return;
      const result = await json("/cloud/v1/invitation/eid/" + encodeURIComponent(id));
      if (current !== eidSequence) return;
      if (result.status === "waiting" || result.status === "processing") continue;
      if (!result.accessToken) throw new Error("Identity verification was declined or the verified name did not match. Try again or contact the sender.");
      accessProof = result.accessToken;
      eidLink.hidden = true;
      eidFeedback.textContent = "";
      if (pendingDecision) {
        const pending = pendingDecision;
        pendingDecision = undefined;
        await submitDecision(pending.body, pending.accept);
      } else {
        await follow.start();
      }
      return;
    }
    if (current === eidSequence) throw new Error("The verification session ended. Start again to continue.");
  }
  bind(element("eid-start"), "click", async () => {
    const page = window.open("about:blank", "_blank");
    if (page) page.opener = null;
    const current = ++eidSequence;
    eidLink.hidden = true;
    let flow;
    try {
      flow = await json("/cloud/v1/invitation/eid", {method:"POST",
        body:JSON.stringify({decisionSha256: pendingDecision?.sha256})});
    } catch (error) {
      page?.close();
      throw error;
    }
    eidLink.href = flow.url;
    eidLink.hidden = Boolean(page);
    if (page) page.location.replace(flow.url);
    eidFeedback.textContent = "Waiting for identity verification.";
    waitForEid(flow.id, current).catch(error => {
      if (current === eidSequence) eidFeedback.textContent = error.message;
    });
  }, error => { if (error) eidFeedback.textContent = error.message; });

  async function remoteResult(authorization) {
    for (let attempt = 0; attempt < 300 && remoteAuthorization === authorization; attempt++) {
      const result = await json("/cloud/v1/invitation/certificate/csc/authorizations/" + encodeURIComponent(authorization.id));
      if (result.status === "ready") {
        if (result.requestId !== certificateRequest?.requestId) throw new Error("Review the agreement to request a new authorization.");
        cardSignature = result.signature;
        remoteOpen.hidden = true;
        element("certificate-note").textContent = "The provider signed the prepared agreement. Select Sign agreement to finish.";
        updatePreview();
        return;
      }
      if (result.status === "denied") throw new Error("The provider declined authorization. You can request a new authorization.");
      if (result.status === "failed") throw new Error("The provider's signing result is unavailable. Contact the sender before requesting another signature.");
      await new Promise(resolve => setTimeout(resolve, 2000));
    }
  }
  const followRemote = authorization => remoteResult(authorization).catch(error => {
    if (remoteAuthorization === authorization) element("certificate-note").textContent = error.message;
  });
  const hostedRoot = "/cloud/v1/invitation/certificate/hosted";
  async function hostedResult(id) {
    for (let tries=0; tries<420 && hostedSignatureAttempt===id; tries++) {
      const response=await json(`${hostedRoot}/${encodeURIComponent(id)}`);
      if (hostedSignatureAttempt!==id) return;
      if (response.status==="ready") {
        hostedSignatureId=id;
        element("certificate-note").textContent="The certificate signature is ready. Select Sign agreement to finish.";
        element("hosted-signature-link").hidden=true;
        updatePreview();
        return;
      }
      if (response.status==="failed") throw new Error("The provider signature could not be verified. Start again or contact the sender.");
      await new Promise(resolve=>setTimeout(resolve,2000));
    }
  }
  bind(element("hosted-signature-start"),"click",async()=>{
    if (!element("consent").checked) throw new Error("Review and accept the signing consent first.");
    const page=window.open("about:blank","_blank");
    if (page) page.opener=null;
    let result;
    try { result=await json(hostedRoot,{method:"POST"}); }
    catch (error) { page?.close(); throw error; }
    hostedSignatureAttempt=result.id;
    hostedSignatureId=undefined;
    const link=element("hosted-signature-link");
    link.hidden=true;
    if (result.url && result.status==="waiting") {
      link.href=result.url;
      link.hidden=Boolean(page);
      if (page) page.location.replace(result.url);
    } else page?.close();
    element("certificate-note").textContent="Waiting for the signing provider.";
    updatePreview();
    hostedResult(result.id).catch(error=>{
      if (hostedSignatureAttempt===result.id) element("certificate-note").textContent=error.message;
    });
  },error=>{ if (error) element("certificate-note").textContent=error.message; });
  bind(element("remote-prepare"), "click", async () => {
    const name = element("name").value.trim();
    if (!name) throw new Error("Enter your full name to use a remote certificate.");
    if (!element("consent").checked) throw new Error("Review and accept the electronic signing consent first.");
    const method = view.remoteCertificates.find(item => item.provider === element("remote-provider").value);
    remoteAuthorization = undefined;
    remoteOpen.hidden = true;
    certificateRequest = await json("/cloud/v1/invitation/certificate/prepare", {
      method: "POST", body: JSON.stringify({name, reviewSha256:view.pdfSha256, certificate:method.certificate, chain:method.chain}),
    });
    cardSignature = undefined;
    updatePreview();
    const authorization = await json("/cloud/v1/invitation/certificate/csc/authorize", {
      method: "POST", body: JSON.stringify({requestId:certificateRequest.requestId, provider:method.provider}),
    });
    remoteAuthorization = authorization;
    element("name").readOnly = true;
    if (authorization.url) {
      remoteOpen.href = authorization.url;
      remoteOpen.hidden = false;
      element("certificate-note").textContent = "Open your provider in a new tab and authorize this signature there.";
      remoteOpen.focus();
    } else {
      element("certificate-note").textContent = "Checking your signing authorization…";
      followRemote(authorization);
    }
  }, error => { if (error) element("certificate-note").textContent = error.message; });
  remoteOpen.addEventListener("click", () => {
    if (!remoteAuthorization || remoteAuthorization.following) return;
    remoteAuthorization.following = true;
    followRemote(remoteAuthorization);
  });
  bind(element("eid-sign"), "click", async () => {
    const name = element("name").value.trim();
    if (!name) throw new Error("Enter your full name to sign with your card.");
    if (certificateRequest && !cardSignature) throw new Error("Finish the prepared signature or reload the agreement to switch methods.");
    if (!element("consent").checked) throw new Error("Review and accept the electronic signing consent first.");
    const origin = new URL(widgetUrl).origin;
    cardSignature = undefined;
    updatePreview();
    eidFrame.hidden = false;
    try {
      await eIdMessage(eidFrame, origin, "ready", () => { eidFrame.src = widgetUrl; });
      const cardOperation = (operation, args = {}) => eIdMessage(eidFrame, origin, operation, () => {
        eidFrame.contentWindow.postMessage({operation, ...args}, origin);
      });
      const card = await cardOperation("getCertificate");
      const certificate = card.certificate?.value ?? card.certificate ?? card.certificate_value ?? card.cert;
      const request = await json("/cloud/v1/invitation/certificate/prepare", {
        method: "POST", body: JSON.stringify({name, reviewSha256: view.pdfSha256, certificate: eIdBytes(certificate)}),
      });
      const hexDigest = Array.from(atob(request.digest), byte => byte.charCodeAt(0).toString(16).padStart(2, "0")).join("");
      const signed = await cardOperation("getSignature", {hexDigest});
      cardSignature = eIdBytes(signed.signature_value);
      certificateRequest = request;
      element("name").readOnly = true;
      element("certificate-note").textContent = "Your card signed the prepared agreement. Select Sign agreement to finish.";
      updatePreview();
    } finally {
      eidFrame.removeAttribute("src");
      eidFrame.hidden = true;
    }
  }, error => { if (error) element("certificate-note").textContent = error.message; });
  bind(element("prepare-certificate"), "click", async () => {
    const certificate = element("public-certificate").files[0];
    const chain = [...element("certificate-chain").files];
    const name = element("name").value.trim();
    if (!name || !certificate || chain.length > 6 || [certificate, ...chain].some(file => file.size > 12 * 1024)) {
      throw new Error("Enter your name and choose the public DER certificate and any intermediates.");
    }
    certificateRequest = await json("/cloud/v1/invitation/certificate/prepare", {
      method: "POST", body: JSON.stringify({
        name, reviewSha256: view.pdfSha256, certificate: await base64File(certificate),
        chain: await Promise.all(chain.map(base64File)),
      }),
    });
    cardSignature = undefined;
    element("name").readOnly = true;
    element("public-certificate").disabled = true;
    element("certificate-chain").disabled = true;
    const bytes = Uint8Array.from(atob(certificateRequest.digest), character => character.charCodeAt(0));
    const url = URL.createObjectURL(new Blob([bytes], {type: "application/octet-stream"}));
    const link = document.createElement("a");
    link.href = url;
    link.download = "agreement-sha256.bin";
    link.click();
    setTimeout(() => URL.revokeObjectURL(url), 60_000);
    element("certificate-note").textContent = "Use RSA PKCS#1 v1.5 with SHA-256 on the downloaded digest, then upload the raw signature.";
    updatePreview();
  }, (error) => { if (error) element("certificate-note").textContent = error.message; });
  element("certificate-signature").addEventListener("change", updatePreview);
  bind(element("send-code"), "click", async () => {
    await json("/cloud/v1/invitation/challenge", {method: "POST"});
    notice("Check your inbox for your eight-digit code.");
    element("verification-code").focus();
  });
  bind(element("verify-form"), "submit", async () => {
    const regulated = pendingDecision?.authenticator;
    const proof = await json(regulated ? "/cloud/v1/invitation/decision-authenticator"
      : "/cloud/v1/invitation/challenge/verify", {
      method: "POST", body: JSON.stringify({code: element("verification-code").value.trim(),
        decisionSha256: pendingDecision?.sha256}),
    });
    if (!regulated) accessProof = proof.accessToken;
    element("verification-code").value = "";
    if (pendingDecision) {
      const pending = pendingDecision;
      pendingDecision = undefined;
      await submitDecision(pending.body, pending.accept);
    } else {
      await follow.start();
    }
  });
  const decide = async (action) => {
    const accept = action === "accept";
    const reason = !accept && approver() ? element("decline-reason").value.trim() : undefined;
    if (reason === "") {
      element("decline-reason").focus();
      throw new Error(messages.invalid_decline_reason);
    }
    let certificateSignature;
    if (accept && view.certificateSha256 && !view.hostedCertificate) {
      const file = element("certificate-signature").files[0];
      if (!certificateRequest || (!cardSignature && (!file || file.size > 3072))) throw new Error(messages.invalid_certificate_signature);
      certificateSignature = {requestId: certificateRequest.requestId, signature: cardSignature || await base64File(file)};
    }
    const body = JSON.stringify({
      revisionId: view.revisionId, pdfSha256: view.pdfSha256, action,
      name: accept ? element("name").value.trim() : null,
      initials: accept && element("initials").required ? element("initials").value.trim() : null,
      priorAcceptanceId: view.priorAcceptance?.receiptId ?? null,
      consentVersion: accept ? view.consentVersion : null,
      consent: accept && element("consent").checked,
      signatureMeaning: view.verifyDecision || view.regulatedRecords
        ? (!accept ? "decline" : view.signatureMeaning ?? (approver() ? "approval" : witness() ? "witness" : "signature"))
        : undefined,
      reason,
      certificateSignature,
      hostedSignatureId: accept && view.hostedCertificate ? hostedSignatureId : undefined,
      signatureDrawing: accept && wantsDrawing() ? pad.strokes : undefined,
      fieldValues: accept && values.length ? values.map(read => read()).filter(item => item.value !== "") : undefined,
    });
    await submitDecision(body, accept);
  };
  const submitDecision = async (body, accept) => {
    closeDialogs();
    sealing = true;
    showView("sealing");
    try {
      await json(base, {method: "POST", body});
      embeddedEvent(accept ? "signed" : "declined");
    } catch (error) {
      if (error.code === "regulated_authenticator_required") {
        sealing = false;
        pendingDecision = {sha256:error.details.decisionSha256, body, accept, authenticator:true};
        verifyView("authenticator", true);
        return;
      }
      if (error.code === "decision_challenge_required") {
        const sha256 = error.details.decisionSha256;
        if (error.details.method === "eid_easy") {
          sealing = false;
          pendingDecision = {sha256, body, accept};
          verifyView("eid_easy", true);
          return;
        }
        try {
          await json("/cloud/v1/invitation/challenge?decisionSha256=" + encodeURIComponent(sha256), {method:"POST"});
          sealing = false;
          pendingDecision = {sha256, body, accept};
          verifyView(error.details.method, true);
          return;
        } catch (challengeError) {
          failure(challengeError);
          return;
        }
      }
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
        await openPdf();
      } catch (error) { failure(error); }
    }
  });
  bind(documentChoice, "change", async () => {
    fieldCursor = "";
    updateFieldGuide();
    await openPdf();
  }, (error) => { if (error) failure(error); });
  for (const [id, offset] of [["previous-document-page", -1], ["next-document-page", 1]]) {
    element(id).addEventListener("click", async () => {
      fieldCursor = "";
      updateFieldGuide();
      try { await openPdf(shownPage + offset); } catch (error) { failure(error); }
    });
  }
  bind(fieldChoice, "change", () => goToInvitationField(fieldEntries().find(entry => entry.key === fieldChoice.value)),
    (error) => { if (error) failure(error); });
  element("invitation-next-field").addEventListener("click", async () => {
    const entries = fieldEntries();
    const index = entries.findIndex(entry => entry.key === fieldCursor);
    const next = [...entries.slice(index + 1), ...entries.slice(0, index + 1)].find(pendingField);
    try { await goToInvitationField(next); } catch (error) { failure(error); }
  });
  element("decision-fields").addEventListener("input", updateFieldGuide);
  element("decision-fields").addEventListener("change", updateFieldGuide);
  fillField.addEventListener("click", () => {
    if (!pdfReady || element("open-sheet").disabled) {
      fieldStatus.textContent = "Open every document before completing your fields.";
      documentChoice.focus();
      return;
    }
    const entry = fieldEntries().find(item => item.key === fieldCursor);
    if (!entry) return;
    updatePreview();
    sheet.showModal();
    const target = formTargets.get(entry.key);
    if (target) target.focus();
    else element(entry.field.mark === "initials" ? "initials" : "name").focus();
  });
  element("open-sheet").addEventListener("click", () => {
    updatePreview();
    sheet.showModal();
    element("name").focus();
  });
  element("close-sheet").addEventListener("click", () => sheet.close());
  element("open-menu").addEventListener("click", () => {
    element("decline-confirm").hidden = true;
    element("delegate-form").hidden = true;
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
  element("delegate-open").addEventListener("click", () => {
    element("menu-list").hidden = true;
    element("delegate-form").reset();
    element("delegate-feedback").textContent = "";
    element("delegate-form").hidden = false;
    element("delegate-email").focus();
  });
  element("delegate-cancel").addEventListener("click", () => menu.close());
  const delegationFeedback = (error) => { element("delegate-feedback").textContent = error?.message ?? ""; };
  bind(element("delegate-form"), "submit", async () => {
    try {
      await json("/cloud/v1/invitation/delegate", {
        method: "POST", body: JSON.stringify({email: element("delegate-email").value.trim()}),
      });
    } catch (error) {
      if (error.code !== "access_challenge_required") throw error;
      failure(error);
      return;
    }
    follow.stop();
    credential = undefined;
    accessProof = undefined;
    clearPreview();
    history.replaceState(null, "", location.pathname + location.search);
    outcome({art: "delegated", title: "Step", rest: "delegated.", body: "We queued an invitation for the new recipient."});
  }, delegationFeedback);
  element("name").addEventListener("input", updatePreview);
  element("initials").addEventListener("input", () => { initialsEdited = true; updatePreview(); });
  element("consent").addEventListener("change", updatePreview);
  element("decision-fields").addEventListener("input", updatePreview);
  element("decision-fields").addEventListener("change", updatePreview);
  bind(element("decision"), "submit", () => decide("accept"));
  bind(element("decline"), "click", () => decide("decline"));
  bind(element("refresh"), "click", () => follow.start());
  bind(element("original"), "click", () => download(originalPath(), "agreement.pdf"));
  downloads(() => base);
  embeddedEvent("ready");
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
