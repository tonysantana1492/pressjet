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
  element("workflow-run").hidden = false;
});

bind("workflow-run-form", "workflow-start", async () => {
  const body = JSON.stringify({variables: JSON.parse(element("workflow-variables").value),
    recipients: JSON.parse(element("workflow-recipients").value)});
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
  if (!templates.length) notice("Publish an envelope template via the Cloud API to add a send action.");
}).catch((error) => notice(error.message));
