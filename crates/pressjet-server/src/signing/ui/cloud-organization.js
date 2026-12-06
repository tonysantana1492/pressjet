"use strict";

const element = (id) => document.getElementById(id);
const endpoint = "/cloud/v1/organization";
const notice = (text) => { element("organization-notice").textContent = text; };
let organization;
let cursor;
let usageGeneration = 0;
const checkoutIntent = crypto.randomUUID();

function showPlan(plan) {
  const summary = element("organization-plan");
  summary.hidden = !plan;
  if (plan) {
    const limit = new Intl.NumberFormat().format(plan.monthlyDocuments);
    const used = new Intl.NumberFormat().format(plan.documentsSent);
    const resets = new Date(plan.resetsAt).toLocaleDateString(undefined, {timeZone: "UTC"});
    summary.textContent = `${plan.id} plan · ${used} of ${limit} documents sent · Resets ${resets} (UTC)`;
  }
}

async function request(path, options = {}) {
  const headers = {...options.headers};
  if (options.method) headers["X-PressJet-Panel"] = "1";
  if (options.body) headers["Content-Type"] = "application/json";
  const response = await fetch(path, {...options, headers});
  const data = await response.json();
  if (!response.ok) throw new Error(data.error?.code?.replaceAll("_", " ") ?? "The request failed.");
  return data;
}

function item(content) {
  const entry = document.createElement("li");
  entry.textContent = content;
  return entry;
}

function bind(node, event, button, action) {
  element(node).addEventListener(event, async (event) => {
    event.preventDefault();
    const control = element(button);
    control.disabled = true;
    notice("");
    try { await action(); } catch (error) { notice(error.message); }
    finally { control.disabled = false; }
  });
}

async function usage() {
  const generation = ++usageGeneration;
  const path = cursor ? `${endpoint}/usage?after=${encodeURIComponent(cursor)}` : `${endpoint}/usage`;
  const data = await request(path);
  if (generation !== usageGeneration) return;
  element("organization-usage").append(...data.entries.map((entry) => {
    const count = entry.documentsSent;
    const label = `${count} ${count === 1 ? "document" : "documents"} · ${entry.workspaceId} · ${new Date(entry.occurredAt).toLocaleString()}`;
    return Object.assign(item(label), {className: "person"});
  }));
  if (!data.entries.length && !cursor) element("organization-usage").append(item("No recorded usage."));
  cursor = data.after;
  element("organization-more").hidden = !cursor;
}

bind("organization-refresh", "click", "organization-refresh", async () => {
  cursor = undefined;
  element("organization-more").hidden = true;
  element("organization-usage").replaceChildren();
  await Promise.all([usage(), request(endpoint).then((info) => showPlan(info.plan))]);
});

bind("organization-settings", "submit", "organization-save", async () => {
  const displayName = element("organization-name").value.trim();
  const result = await request(endpoint, {
    method: "PUT", body: JSON.stringify({displayName, version: organization.version}),
  });
  organization.version = result.version;
  element("organization-name").value = result.displayName;
  notice("Organization name saved.");
});
bind("organization-more", "click", "organization-more", usage);
bind("organization-checkout", "click", "organization-checkout", async () => {
  const checkout = await request(`${endpoint}/checkout`, {
    method: "POST", headers: {"Idempotency-Key": checkoutIntent},
  });
  location.assign(checkout.url);
});

const billingMonth = element("usage-month");
const invoiceButton = element("create-usage-invoice");
const monthStatus = element("usage-invoice-status");
const now = new Date();
billingMonth.value = new Date(Date.UTC(now.getUTCFullYear(), now.getUTCMonth() - 1, 1))
  .toISOString().slice(0, 7);
let reviewedMonth;

function currencyAmount(amount, currency) {
  const format = new Intl.NumberFormat(undefined, {style: "currency", currency});
  // Stripe represents these zero-decimal invoice currencies in hundredths.
  const places = ["isk", "ugx"].includes(currency) ? 2 : format.resolvedOptions().maximumFractionDigits;
  return format.format(amount / 10 ** places);
}

async function reviewUsage(month) {
  const summary = await request(`${endpoint}/usage/months/${encodeURIComponent(month)}`);
  if (month !== billingMonth.value) return;
  reviewedMonth = month;
  const invoice = summary.invoice;
  const total = summary.currency
    ? `${summary.documents} billable documents · ${currencyAmount(summary.amount, summary.currency)} subtotal`
    : "No billable documents in this month.";
  const status = invoice?.state === "draft" ? `Stripe draft ${invoice.stripeInvoiceId}`
    : invoice?.state === "reconciliation_required" ? `Review attempt ${invoice.operationId} in Stripe before proceeding`
    : invoice?.state === "pending" ? "Draft creation pending"
    : !summary.closed ? "Month in progress" : "";
  monthStatus.textContent = [total, status].filter(Boolean).join(" · ");
  invoiceButton.hidden = !organization?.usageInvoiceEnabled || !summary.closed || !summary.documents
    || ["draft", "reconciliation_required"].includes(invoice?.state);
}

billingMonth.addEventListener("change", () => {
  reviewedMonth = undefined;
  invoiceButton.hidden = true;
  monthStatus.textContent = "";
});
bind("usage-month-form", "submit", "preview-usage-month", () => reviewUsage(billingMonth.value));
bind("create-usage-invoice", "click", "create-usage-invoice", async () => {
  const month = reviewedMonth;
  if (!month || month !== billingMonth.value) return;
  try {
    await request(`${endpoint}/usage/months/${encodeURIComponent(month)}`, {method: "POST"});
  } finally {
    // Show the saved draft or pending request when delivery has an uncertain result.
    await reviewUsage(month);
  }
});

request(endpoint).then((info) => {
  organization = info;
  showPlan(info.plan);
  element("organization-name").value = info.displayName;
  element("organization-save").disabled = false;
  element("organization-workspaces").replaceChildren(...info.workspaces.map(item));
  element("organization-subscriptions").replaceChildren(...(
    info.subscriptions.length ? info.subscriptions.map((plan) => item(
      `${plan.status.replaceAll("_", " ")}${plan.needsReconciliation ? " · review pending" : ""}`))
      : [item("No active subscription is recorded.")]
  ));
  element("organization-checkout").hidden = !info.checkoutEnabled
    || info.subscriptions.some((sub) => sub.needsReconciliation || !["canceled", "incomplete_expired"].includes(sub.status));
  return usage();
}).catch((error) => notice(error.message));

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
