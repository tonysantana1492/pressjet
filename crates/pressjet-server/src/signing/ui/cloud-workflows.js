"use strict";

const element = (id) => document.getElementById(id);
const notice = (message) => { element("workflow-notice").textContent = message; };
const api = "/cloud/v1";
let published;
let previousRun;
let runGeneration = 0;

async function request(path, data, intent) {
  const headers = {};
  if (data !== undefined) {
    headers["Content-Type"] = "application/json";
    headers["X-PressJet-Panel"] = "1";
  }
  if (intent) headers["Idempotency-Key"] = intent;
  const response = await fetch(path, {method: data === undefined ? "GET" : "POST", headers, body: data});
  const result = await response.json();
  if (!response.ok) throw new Error(result.error?.code?.replaceAll("_", " ") ?? "The request failed.");
  return result;
}

function bind(form, button, action) {
  element(form).addEventListener("submit", async (event) => {
    event.preventDefault();
    element(button).disabled = true;
    try { await action(); } catch (error) { notice(error.message); }
    finally { element(button).disabled = false; }
  });
}

function step(id) {
  const template = JSON.parse(element(id).value);
  return template ? {type: "send", template} : {type: "finish"};
}

async function showResult(location, generation) {
  const result = await request(location);
  if (generation !== runGeneration) return;
  element("workflow-trace").replaceChildren(...result.trace.map((step) => {
    const row = document.createElement("li");
    row.className = "person";
    if (step.type === "condition") row.textContent = step.matched ? "Condition matched." : "Condition did not match.";
    if (step.type === "send") row.textContent = `Send from ${step.template.id} version ${step.template.version}.`;
    if (step.type === "finish") row.textContent = "Finished without a send.";
    return row;
  }));
  if (result.status === "queued" || result.status === "running") {
    notice("Preparing the envelope.");
    setTimeout(() => showResult(location, generation).catch((error) => notice(error.message)), 1000);
  } else if (result.status === "failed") {
    notice(result.result?.error?.code?.replaceAll("_", " ") ?? "The workflow failed.");
  } else {
    notice(result.result?.envelopeId ? `Envelope ${result.result.envelopeId} sent.` : "Workflow completed.");
  }
}

const templates = new Map();
const selection = id => JSON.parse(element(id).value);
const same = (left, right) => left.id === right.id && left.version === right.version;

function field(name, type, required) {
  const label = document.createElement("label");
  const input = document.createElement("input");
  input.name = name;
  input.type = type;
  input.required = required;
  label.append(type === "email" ? name + " email" : name, input);
  return label;
}

async function configureRun(version) {
  const steps = version.definition.steps;
  const condition = steps[version.definition.entry];
  if (condition.type !== "condition" || typeof condition.value !== "number") {
    element("workflow-condition-label").hidden = true;
    element("workflow-condition-value").disabled = true;
    element("workflow-template-fields").replaceChildren();
    element("workflow-template-recipients").replaceChildren();
    notice("This workflow uses a custom graph. Supply inputs under Advanced input.");
    return;
  }
  element("workflow-condition-label").hidden = false;
  const input = element("workflow-condition-value");
  input.disabled = false;
  input.required = true;
  input.name = condition.variable;
  input.value = condition.value;
  input.previousElementSibling.textContent = condition.variable;
  const matches = () => condition.compare === "greaterThan" ? Number(input.value) > condition.value
    : condition.compare === "lessThan" ? Number(input.value) < condition.value : Number(input.value) === condition.value;
  const selected = () => steps[matches() ? condition.yes : condition.no];
  const refs = [steps[condition.yes]?.template, steps[condition.no]?.template].filter(Boolean);
  await Promise.all(refs.map(async ref => {
    const key = JSON.stringify(ref);
    if (!templates.has(key)) templates.set(key, await request(api + "/envelope-templates/" + encodeURIComponent(ref.id) + "/versions/" + ref.version));
  }));
  const draw = () => {
    if (published !== version) return;
    const template = templates.get(JSON.stringify(selected()?.template));
    const body = template?.definition.document?.body ?? "";
    const variables = new Set(Array.from(body.matchAll(/\{\{\s*([A-Za-z0-9_:\-]+)\s*\}\}/g), match => match[1]));
    variables.delete(condition.variable);
    const fields = element("workflow-template-fields"), recipients = element("workflow-template-recipients");
    const values = Object.fromEntries(Array.from(fields.querySelectorAll("input"), input => [input.name, input.value]));
    const emails = Object.fromEntries(Array.from(recipients.querySelectorAll("input"), input => [input.name, input.value]));
    fields.replaceChildren(...Array.from(variables, name => field(name, "text", false)));
    recipients.replaceChildren(...(template?.definition.roles ?? []).map(role => field(role.role, "email", true)));
    for (const input of fields.querySelectorAll("input")) input.value = values[input.name] ?? "";
    for (const input of recipients.querySelectorAll("input")) input.value = emails[input.name] ?? "";
  };
  input.oninput = draw;
  draw();
}

async function listWorkflows(selected) {
  const versions = await request(api + "/workflows");
  const choice = element("workflow-existing");
  choice.replaceChildren(new Option("Choose a workflow", ""), ...versions.map(item => new Option(item.id + " · v" + item.version, JSON.stringify(item))));
  if (selected) choice.value = JSON.stringify({id:selected.id, version:selected.version});
}

element("workflow-existing").addEventListener("change", async event => {
  if (!event.target.value) return;
  const choice = selection("workflow-existing");
  try {
    published = await request(api + "/workflows/" + encodeURIComponent(choice.id) + "/versions/" + choice.version);
    const condition = published.definition.steps[published.definition.entry];
    if (condition.type === "condition" && typeof condition.value === "number") {
      element("workflow-id").value = choice.id;
      element("workflow-variable").value = condition.variable;
      element("workflow-compare").value = condition.compare;
      element("workflow-value").value = condition.value;
      for (const [control, branch] of [["workflow-yes",condition.yes],["workflow-no",condition.no]]) {
        const ref = published.definition.steps[branch]?.template;
        const select = element(control);
        if (ref && !Array.from(select.options).some(option => option.value && option.value !== "null" && same(JSON.parse(option.value), ref))) {
          select.add(new Option(ref.id + " · v" + ref.version, JSON.stringify(ref)));
        }
        select.value = JSON.stringify(ref ?? null);
      }
    }
    await configureRun(published);
    element("workflow-run").hidden = false;
  } catch (error) { notice(error.message); }
});

bind("workflow-form", "workflow-publish", async () => {
  const key = encodeURIComponent(element("workflow-id").value.trim());
  const graph = {
    entry: "condition",
    steps: {
      condition: {type: "condition", variable: element("workflow-variable").value.trim(),
        compare: element("workflow-compare").value, value: Number(element("workflow-value").value), yes: "match", no: "otherwise"},
      match: step("workflow-yes"),
      otherwise: step("workflow-no"),
    },
  };
  published = await request(`${api}/workflows/${key}/versions`, JSON.stringify(graph));
  notice(`Published ${published.id} version ${published.version}.`);
  await listWorkflows(published);
  await configureRun(published);
  element("workflow-run").hidden = false;
});

bind("workflow-run-form", "workflow-start", async () => {
  const variables = Object.fromEntries(Array.from(element("workflow-template-fields").querySelectorAll("input"), control => [control.name, control.value]));
  const condition = element("workflow-condition-value");
  if (!element("workflow-condition-label").hidden) variables[condition.name] = condition.valueAsNumber;
  const recipients = Array.from(element("workflow-template-recipients").querySelectorAll("input"), control => ({role:control.name, email:control.value.trim()}));
  const explicit = JSON.parse(element("workflow-recipients").value);
  const body = JSON.stringify({variables: {...variables, ...JSON.parse(element("workflow-variables").value)},
    recipients: explicit.length ? explicit : recipients});
  const path = `${api}/workflows/${encodeURIComponent(published.id)}/versions/${published.version}/runs`;
  if (previousRun?.body !== body || previousRun.path !== path) previousRun = {path, body, intent: crypto.randomUUID()};
  const run = await request(path, body, previousRun.intent);
  await showResult(run.location, ++runGeneration);
});

request(`${api}/envelope-templates`).then((templates) => {
  for (const field of ["workflow-yes", "workflow-no"]) {
    element(field).replaceChildren(new Option("Finish without sending", "null"), ...templates.map((template) =>
      new Option(`Send ${template.id} · version ${template.version}`, JSON.stringify(template))));
  }
  if (!templates.length) notice("Publish an agreement template from the workspace to add a send action.");
}).catch((error) => notice(error.message));

listWorkflows().catch(error => notice(error.message));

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
