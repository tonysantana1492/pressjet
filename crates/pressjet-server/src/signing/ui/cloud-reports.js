"use strict";

const reportForm = document.getElementById("report");
const reportStatus = document.getElementById("report-status");
const result = document.getElementById("report-result");
const labels = {
  sent: "Agreements sent", completed: "Agreements completed", open: "Open agreements",
  declined: "Declined", revoked: "Canceled", expired: "Expired", finalizing: "Finalizing",
  meanCompletionSeconds: "Mean time to complete (seconds)", documentsSent: "Documents sent",
  completionRate: "Completion rate", documentsCompleted: "Documents completed",
  pendingSignatures: "Pending signatures",
};
// Display order for the stat cards; the downloads keep the order of `labels`.
const statOrder = ["sent", "completed", "completionRate", "meanCompletionSeconds",
  "open", "pendingSignatures", "documentsSent", "documentsCompleted"];
const outcomes = [["completed", "good"], ["open", "info"], ["finalizing", "info"],
  ["declined", "bad"], ["revoked", "muted"], ["expired", "warn"]];
function duration(seconds) {
  const minutes = Math.round(seconds / 60);
  if (minutes < 1) return Math.round(seconds) + " s";
  if (minutes < 60) return minutes + " m";
  const hours = Math.floor(minutes / 60);
  if (hours < 48) return hours + " h " + (minutes % 60) + " m";
  return Math.floor(hours / 24) + " d " + (hours % 24) + " h";
}
let report;
let filters;
let workspacesLoaded = false;
const scope = reportForm.elements.scope;
scope.addEventListener("change", async () => {
  const group = document.getElementById("report-workspace");
  group.hidden = scope.value !== "organization";
  if (group.hidden || workspacesLoaded) return;
  try {
    const response = await fetch("/cloud/v1/organization");
    if (!response.ok) throw new Error();
    const organization = await response.json();
    reportForm.elements.workspace.append(
      ...organization.workspaces.map(id => new Option(id, id)),
    );
    workspacesLoaded = true;
  } catch {
    reportStatus.textContent = "Could not load the organization's workspaces.";
  }
});
reportForm.addEventListener("submit", async event => {
  event.preventDefault();
  event.submitter.disabled = true;
  reportStatus.textContent = "Loading the report…";
  result.hidden = true;
  try {
    const values = new FormData(reportForm);
    const params = new URLSearchParams({scope: values.get("scope")});
    const from = values.get("from"), to = values.get("to");
    if (from) params.set("from", from + "T00:00:00Z");
    if (to) {
      const end = new Date(to + "T00:00:00Z");
      end.setUTCDate(end.getUTCDate() + 1);
      params.set("to", end.toISOString());
    }
    const template = values.get("template").trim();
    if (template) params.set("template", template);
    if (scope.value === "organization" && values.get("workspace")) params.set("workspace", values.get("workspace"));
    const response = await fetch("/cloud/v1/reports/envelopes?" + params);
    if (!response.ok) throw new Error("Check the date range and your workspace permissions.");
    report = await response.json();
    filters = {from, to, workspace: params.get("workspace"), template};
    document.getElementById("report-metrics").replaceChildren(...statOrder.map((key, index) => {
      const group = document.createElement("div");
      const term = document.createElement("dt"), description = document.createElement("dd");
      const value = report.metrics[key];
      group.className = index === 0 ? "stat dark" : index < 4 ? "stat" : "stat minor";
      term.textContent = key === "meanCompletionSeconds" ? "Mean time to complete" : labels[key];
      description.textContent = value == null ? "—" :
        key === "completionRate" ? (value * 100).toFixed(1) + "%" :
        key === "meanCompletionSeconds" ? duration(value) : value.toLocaleString();
      group.append(term, description);
      return group;
    }));
    const sent = report.metrics.sent;
    document.getElementById("report-outcomes").replaceChildren(...outcomes.map(([key, tone]) => {
      const row = document.createElement("li");
      const text = document.createElement("span"), name = document.createElement("b");
      const count = document.createElement("span"), share = document.createElement("strong");
      const value = report.metrics[key] ?? 0;
      row.className = "row";
      row.dataset.tone = tone;
      text.className = "grow";
      name.textContent = labels[key];
      count.textContent = value.toLocaleString() + (value === 1 ? " agreement" : " agreements");
      text.append(name, count);
      share.className = "share";
      share.textContent = sent ? Math.round(value / sent * 100) + "%" : "—";
      row.append(text, share);
      return row;
    }));
    result.hidden = false;
    reportStatus.textContent = "";
  } catch (error) {
    reportStatus.textContent = error.message || "Could not load the report.";
  } finally {
    event.submitter.disabled = false;
  }
});

function download(content, type, extension) {
  if (!report) return;
  const url = URL.createObjectURL(new Blob([content], {type}));
  const link = document.createElement("a");
  link.href = url;
  link.download = "pressjet-agreements." + extension;
  link.click();
  setTimeout(() => URL.revokeObjectURL(url), 30000);
}
document.getElementById("report-csv").addEventListener("click", () => {
  const keys = Object.keys(labels);
  download(keys.join(",") + "\r\n" + keys.map(key => report.metrics[key] ?? "").join(",") + "\r\n",
    "text/csv", "csv");
});
document.getElementById("report-json").addEventListener("click", () => {
  download(JSON.stringify({...report, filters}, null, 2), "application/json", "json");
});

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
