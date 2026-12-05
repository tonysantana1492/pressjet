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
    document.getElementById("report-metrics").replaceChildren(...Object.entries(labels).flatMap(([key, label]) => {
      const term = document.createElement("dt"), description = document.createElement("dd");
      const value = report.metrics[key];
      term.textContent = label;
      description.textContent = value == null ? "—" :
        key === "completionRate" ? (value * 100).toFixed(1) + "%" : value.toLocaleString();
      return [term, description];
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
