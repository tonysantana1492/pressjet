"use strict";

const path = "/cloud/v1";
const el = id => document.getElementById(id);
const status = (id, text) => { el(id).textContent = text; };
const selector = el("published-template");
const roleList = el("template-roles");
const formFields = el("visitor-fields");
const publicForm = el("publish-form");
const batchForm = el("batch-form");
let version;
let preview;
let pdfUrl;
const intents = new Map();

async function request(route, method = "GET", data, intent) {
  const headers = {"X-PressJet-Panel": "1"};
  if (data !== undefined) headers["Content-Type"] = "application/json";
  if (intent) headers["Idempotency-Key"] = intent;
  const response = await fetch(path + route, {method, headers, body: data === undefined ? undefined : JSON.stringify(data)});
  if (response.status === 204) return null;
  const reply = await response.json();
  if (!response.ok) throw new Error((reply.error?.code ?? "Request failed").replaceAll("_", " "));
  return reply;
}

async function idempotent(route, body) {
  const key = JSON.stringify(body);
  const previous = intents.get(route);
  const intent = previous?.key === key ? previous.intent : crypto.randomUUID();
  intents.set(route, {key, intent});
  const result = await request(route, "POST", body, intent);
  intents.delete(route);
  return result;
}

function bind(form, statusId, action) {
  form.addEventListener("submit", async event => {
    event.preventDefault();
    const button = event.submitter;
    button.disabled = true;
    status(statusId, "");
    try { await action(form); }
    catch (error) { status(statusId, error.message); }
    finally { button.disabled = false; }
  });
}

function labelled(text, control) {
  const label = document.createElement("label");
  label.append(text, control);
  return label;
}

function input(name, type, value = "") {
  const control = document.createElement("input");
  control.name = name;
  control.type = type;
  control.value = value;
  return control;
}

function select(name, entries) {
  const control = document.createElement("select");
  control.name = name;
  control.replaceChildren(...entries.map(([value, label]) => new Option(label, value)));
  return control;
}

function row(container, children) {
  const section = document.createElement("div");
  section.className = "actions";
  const remove = document.createElement("button");
  remove.type = "button";
  remove.className = "secondary";
  remove.textContent = "Remove";
  remove.addEventListener("click", () => section.remove());
  section.append(...children, remove);
  container.append(section);
}

function addRole(name = "", stage = "", otp = false) {
  if (roleList.children.length >= 128) return;
  const role = input("role", "text", name);
  role.required = true;
  role.pattern = "[A-Za-z0-9_:\\-]+";
  role.maxLength = 64;
  const kind = select("kind", [["signer", "Signer"], ["approver", "Approver"], ["witness", "Witness"], ["reader", "Reader"], ["cc", "Copy"]]);
  const order = input("stage", "number", stage);
  order.min = 0;
  order.max = 128;
  order.required = true;
  const verification = select("auth", [["link", "Invitation link"], ["email_otp", "Email verification code"], ["external_code", "Privately shared code"]]);
  verification.value = otp ? "email_otp" : "link";
  row(roleList, [labelled("Role name", role), labelled("Action", kind), labelled("Stage", order), labelled("Recipient verification", verification)]);
}

function addField(name = "", type = "text", required = true) {
  if (formFields.children.length >= 31) return;
  const key = input("field-key", "text", name);
  key.required = true;
  key.pattern = "[A-Za-z0-9_:\\-]+";
  key.maxLength = 64;
  const label = input("field-label", "text", name);
  label.required = true;
  label.maxLength = 120;
  const kind = select("field-kind", [["text", "Text"], ["email", "Email"], ["number", "Number"], ["checkbox", "Checkbox"]]);
  kind.value = type;
  const checked = input("field-required", "checkbox");
  checked.checked = required;
  const requiredSwitch = labelled("Required", checked);
  requiredSwitch.className = "check switch";
  row(formFields, [labelled("Variable name", key), labelled("What visitors see", label), labelled("Type", kind), requiredSwitch]);
}

function rows(container) {
  return Array.from(container.children, item => Object.fromEntries(
    Array.from(item.querySelectorAll("input,select"), node => [node.name, node.type === "checkbox" ? node.checked : node.value]),
  ));
}

async function assignments(container) {
  return Promise.all(Array.from(container.children, async row => {
    const email = row.querySelector('input[type="email"]');
    const expectedName = row.querySelector('[name="expectedName"]')?.value.trim();
    const code = row.querySelector('[name="code"]')?.value.trim();
    const assignment = {role:email.name, email:email.value.trim()};
    if (expectedName) assignment.expectedName = expectedName;
    if (code) {
      const bytes = await crypto.subtle.digest("SHA-256", new TextEncoder().encode(code));
      assignment.accessCodeSha256 = Array.from(new Uint8Array(bytes),
        byte => byte.toString(16).padStart(2, "0")).join("");
    }
    return assignment;
  }));
}

function ref() {
  return {id: version.id, version: version.version};
}

function variables() {
  const body = version?.definition?.document?.body || "";
  return [...new Set(Array.from(body.matchAll(/\{\{\s*([A-Za-z0-9_:\-]+)\s*\}\}/g), match => match[1]))];
}

function fillRecipients(container, omitted) {
  container.replaceChildren(...version.definition.roles.filter(role => role.role !== omitted).map(role => {
    const row = document.createElement("div");
    row.className = "form-fields";
    const email = input(role.role, "email");
    email.required = true;
    email.maxLength = 254;
    row.append(labelled(role.role + " email", email));
    if (container.id !== "send-recipients" || !role.auth || role.auth === "link") return row;
    const name = input("expectedName", "text");
    name.maxLength = 64;
    row.append(labelled(role.role + " full name", name));
    if (role.auth !== "external_code") return row;
    const code = input("code", "text");
    code.required = true;
    code.maxLength = 32;
    code.pattern = "(?:[A-Za-z0-9_]|-){32}";
    code.autocomplete = "off";
    const generate = document.createElement("button");
    generate.type = "button";
    generate.className = "secondary";
    generate.textContent = "Generate code";
    generate.addEventListener("click", () => {
      const bytes = crypto.getRandomValues(new Uint8Array(24));
      code.value = btoa(String.fromCharCode(...bytes)).replaceAll("+", "-").replaceAll("/", "_");
      code.select();
    });
    row.append(labelled(role.role + " private code", code), generate);
    return row;
  }));
}

function clearBatch() {
  preview = null;
  el("send-batch").disabled = true;
  el("batch-rows").replaceChildren();
  status("batch-status", "");
}

async function loadTemplates(selected) {
  const templates = await request("/envelope-templates");
  selector.replaceChildren(new Option("Select a template", ""), ...templates.map(item =>
    new Option(item.id + " · v" + item.version, JSON.stringify(item))));
  if (selected) {
    selector.value = JSON.stringify({id: selected.id, version: selected.version});
    await loadSelected();
  }
}

function draftValues() {
  return Object.fromEntries(Array.from(el("send-values").querySelectorAll("input"), control => [control.name, control.value]));
}

function clearPdf() {
  if (pdfUrl) URL.revokeObjectURL(pdfUrl);
  pdfUrl = undefined;
  el("template-preview").hidden = true;
  el("template-preview").removeAttribute("src");
}

el("template-preview-button").addEventListener("click", async event => {
  const button = event.currentTarget;
  const selected = version;
  button.disabled = true;
  clearPdf();
  status("send-status", "Preparing the preview…");
  try {
    const url = path + "/envelope-templates/" + encodeURIComponent(selected.id) + "/versions/" + selected.version + "/preview";
    const response = await fetch(url, {method: "POST",
      headers: {"Content-Type": "application/json", "X-PressJet-Panel": "1"},
      body: JSON.stringify({variables:draftValues()})});
    if (!response.ok) throw new Error("Could not prepare the preview. Check the template values.");
    const pdf = await response.blob();
    if (version !== selected) return;
    pdfUrl = URL.createObjectURL(pdf);
    el("template-preview").src = pdfUrl;
    el("template-preview").hidden = false;
    status("send-status", "");
  } catch (error) { status("send-status", error.message); }
  finally { button.disabled = false; }
});

async function loadSelected() {
  const selected = selector.value;
  version = null;
  el("template-actions").hidden = true;
  clearBatch();
  clearPdf();
  if (!selected) return;
  const {id, version: revision} = JSON.parse(selected);
  const current = await request("/envelope-templates/" + encodeURIComponent(id) + "/versions/" + revision);
  if (selector.value !== selected) return;
  version = current;
  const fields = variables();
  el("send-values").replaceChildren(...fields.map(key => labelled(key, input(key, "text"))));
  fillRecipients(el("send-recipients"));
  const external = current.definition.roles.some(role => role.auth === "external_code");
  const visits = external ? [] : current.definition.roles.filter(role => role.kind === "signer" && role.auth === "email_otp");
  publicForm.elements.visitorRole.replaceChildren(...visits.map(role => new Option(role.role, role.role)));
  publicForm.querySelector('button[type="submit"]').disabled = visits.length === 0;
  fillRecipients(el("form-recipients"), publicForm.elements.visitorRole.value);
  formFields.replaceChildren();
  fields.filter(key => key !== "email").forEach(key => addField(key));
  el("batch-columns").textContent = "CSV columns: " + [...current.definition.roles.flatMap(role => [
    "recipient." + role.role,
    ...(role.auth === "external_code" ? ["recipientName." + role.role, "recipientCodeSha256." + role.role] : []),
  ]),
    ...fields.map(key => "data." + key)].join(", ");
  status("published-status", visits.length ? "" : external
    ? "Templates with privately shared codes are available for direct sends and batches."
    : "A public form needs a signer role that verifies their email.");
  el("template-actions").hidden = false;
}

async function loadForms() {
  const {forms} = await request("/forms");
  el("form-list").replaceChildren(...forms.map(form => {
    const item = document.createElement("li");
    const link = document.createElement("a");
    link.href = form.url;
    link.textContent = form.title;
    const detail = document.createTextNode(" · " + form.submissions + "/" + form.maxSubmissions + " sent");
    item.append(link, detail);
    if (form.active) {
      const close = document.createElement("button");
      close.type = "button";
      close.className = "secondary";
      close.textContent = "Close form";
      close.addEventListener("click", async () => {
        if (!window.confirm("Close this form to new submissions?")) return;
        close.disabled = true;
        try { await request("/forms/" + encodeURIComponent(form.id), "DELETE"); await loadForms(); }
        catch (error) { status("form-list-status", error.message); close.disabled = false; }
      });
      item.append(" ", close);
    } else item.append(" · Closed");
    return item;
  }));
}

async function watch(route, render) {
  for (let i = 0; i < 90; i++) {
    const data = await request(route);
    if (render(data)) return;
    await new Promise(resolve => setTimeout(resolve, 1300));
  }
}

el("add-role").addEventListener("click", () => addRole());
el("add-visitor-field").addEventListener("click", () => addField());
publicForm.elements.visitorRole.addEventListener("change", event => fillRecipients(el("form-recipients"), event.target.value));
selector.addEventListener("change", () => loadSelected().catch(error => status("published-status", error.message)));
batchForm.addEventListener("input", clearBatch);
addRole("customer", 1, true);
addRole("company", 2);

bind(el("template-form"), "template-status", async form => {
  const values = form.elements;
  const roles = rows(roleList).map(item => ({role: item.role, kind: item.kind, stage: Number(item.stage),
    auth:item.auth}));
  const published = await request("/envelope-templates/" + encodeURIComponent(values.key.value.trim()) + "/versions", "POST",
    {document: {title: values.title.value.trim(), body: values.body.value}, roles});
  await loadTemplates(published);
  status("template-status", "Published version " + published.version + ".");
});

bind(el("send-from-template"), "send-status", async () => {
  const submitted = await idempotent("/envelopes:generate-and-send",
    {envelopeTemplate: ref(), variables: draftValues(), recipients: await assignments(el("send-recipients"))});
  await watch("/operations/" + submitted.operationId, data => {
    const finished = ["available", "failed"].includes(data.status);
    status("send-status", data.status === "available" ? "Agreement sent. Find it under Agreements." :
      data.status === "failed" ? "Agreement failed: " + (data.result?.error?.code ?? "Contact the workspace administrator.") : "Preparing your agreement…");
    return finished;
  });
});

bind(publicForm, "public-form-status", async form => {
  const fields = rows(formFields).map(field => ({key: field["field-key"], label: field["field-label"],
    kind: field["field-kind"], required: field["field-required"]}));
  if (!fields.some(field => field.key === "email")) {
    fields.unshift({key: "email", label: "Your email", kind: "email", required: true});
  }
  const {url} = await request("/forms", "POST", {title: form.elements.title.value.trim(), templateId: version.id,
    templateVersion: version.version, visitorRole: form.elements.visitorRole.value, fields, emailField: "email",
    recipients: await assignments(el("form-recipients")), expiresInHours: Number(form.elements.hours.value),
    maxSubmissions: Number(form.elements.limit.value)});
  const link = document.createElement("a");
  link.href = url;
  link.textContent = url;
  el("public-form-status").replaceChildren("Published. Share this link: ", link);
  await loadForms();
});

bind(batchForm, "batch-status", async form => {
  clearBatch();
  const file = form.elements.file.files[0];
  if (file?.size > 524288) throw new Error("Choose a CSV file smaller than 512 KB.");
  const template = ref();
  const csv = file ? await file.text() : form.elements.csv.value;
  const body = {envelopeTemplate: template, csv};
  const result = await request("/batches:preview", "POST", body);
  if (!version || version.version !== template.version || version.id !== template.id) return;
  const valid = result.rows.filter(item => item.valid).length;
  el("batch-rows").replaceChildren(...result.rows.map(item => {
    const row = document.createElement("li");
    row.textContent = item.valid ? "Ready to send" : (item.error?.code ?? "Invalid row").replaceAll("_", " ");
    return row;
  }));
  status("batch-status", valid + " of " + result.rows.length + " rows are ready.");
  if (valid) { preview = body; el("send-batch").disabled = false; }
});

el("send-batch").addEventListener("click", async event => {
  const button = event.currentTarget;
  const body = preview;
  if (!body) return;
  button.disabled = true;
  try {
    const batch = await idempotent("/batches", body);
    preview = null;
    await watch("/batches/" + batch.batchId, data => {
      const finished = data.rows.every(row => ["available", "failed"].includes(row.status));
      el("batch-rows").replaceChildren(...data.rows.map(item => {
        const row = document.createElement("li");
        row.textContent = item.error?.code ? item.error.code.replaceAll("_", " ") : item.status;
        return row;
      }));
      status("batch-status", finished ? "Batch complete." : "Sending batch…");
      return finished;
    });
  } catch (error) {
    status("batch-status", error.message);
    if (preview === body) button.disabled = false;
  }
});

loadTemplates().catch(error => status("published-status", error.message));
loadForms().catch(error => status("form-list-status", error.message));

// The sidebar's sign-out key ends the panel session for this browser.
document.getElementById("cloud-sign-out").addEventListener("click", async event => {
  const button = event.currentTarget;
  button.disabled = true;
  const response = await fetch("/v1/signing/panel-session", {method: "DELETE", headers: {"X-PressJet-Panel": "1"}}).catch(() => null);
  if (response?.ok) {
    location.replace("/?next=workspace");
    return;
  }
  button.disabled = false;
  button.textContent = "Sign-out failed. Try again";
});
