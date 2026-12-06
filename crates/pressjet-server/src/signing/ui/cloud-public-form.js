"use strict";

const form = document.getElementById("public-form");
const status = document.getElementById("form-status");
const route = "/cloud/v1/public-forms/" + encodeURIComponent(location.pathname.split("/").pop());
const receiptKey = "pressjet-form:" + route;
let fields;
let lastBody;
let intent;

async function waitForAgreement(location) {
  form.hidden = true;
  status.textContent = "Preparing your agreement…";
  for (let attempt = 0; attempt < 60; attempt++) {
    const response = await fetch(location);
    if (!response.ok) throw new Error("Could not open this submission.");
    const {status: progress} = await response.json();
    if (progress === "available" || progress === "failed") {
      status.textContent = progress === "available"
        ? "Your agreement is ready. Check your email for the next step."
        : "The agreement could not be prepared. Contact the form owner.";
      status.dataset.state = progress === "available" ? "ready" : "failed";
      return;
    }
    await new Promise(resolve => setTimeout(resolve, 1500));
  }
  status.textContent = "Your submission is queued. You can come back to this page or check your email.";
}

async function load() {
  const saved = sessionStorage.getItem(receiptKey);
  if (saved) return waitForAgreement(saved);
  const response = await fetch(route);
  if (!response.ok) throw new Error("This agreement form is closed or unavailable.");
  const definition = await response.json();
  fields = definition.fields;
  const words = definition.title.trim().split(/\s+/);
  const tail = words.splice(words.length <= 3 ? 1 : Math.ceil(words.length / 2));
  const title = document.getElementById("form-title");
  title.textContent = words.join(" ");
  if (tail.length) {
    const em = document.createElement("em");
    em.textContent = tail.join(" ");
    title.append(" ", em);
  }
  document.getElementById("form-fields").replaceChildren(...fields.map(field => {
    const label = document.createElement("label");
    const input = document.createElement("input");
    label.textContent = field.label;
    input.name = field.key;
    input.type = field.kind;
    input.required = field.required;
    if (field.kind === "number") input.step = "any";
    if (field.kind === "text") input.maxLength = 4096;
    if (field.kind === "email") input.maxLength = 254;
    if (field.kind === "checkbox") label.className = "check switch";
    label.append(input);
    return label;
  }));
  form.hidden = false;
  status.textContent = "";
}
form.addEventListener("submit", async event => {
  event.preventDefault();
  const button = event.submitter;
  button.disabled = true;
  status.textContent = "Submitting…";
  try {
    const values = Object.fromEntries(fields.flatMap(field => {
      const input = form.elements.namedItem(field.key);
      if (field.kind === "checkbox") return [[field.key, input.checked]];
      if (!input.value.trim()) return [];
      return [[field.key, field.kind === "number" ? input.valueAsNumber : input.value.trim()]];
    }));
    const body = JSON.stringify({values});
    if (body !== lastBody) intent = crypto.randomUUID();
    lastBody = body;
    const response = await fetch(route, {
      method: "POST",
      headers: {"Content-Type": "application/json", "X-PressJet-Panel": "1", "Idempotency-Key": intent},
      body,
    });
    const reply = await response.json();
    if (!response.ok) {
      if (response.status === 404 || reply.error?.code === "public_form_limit_reached") {
        throw new Error("This agreement form is closed.");
      }
      throw new Error("We couldn't submit the form. Check the values and try again.");
    }
    sessionStorage.setItem(receiptKey, reply.location);
    await waitForAgreement(reply.location);
  } catch (error) {
    status.textContent = error.message;
  } finally {
    button.disabled = false;
  }
});
load().catch(error => { status.textContent = error.message; });
