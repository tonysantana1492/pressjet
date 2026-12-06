// Workspace home: numbers for the last 30 days and the open agreements that need attention.
// Both come from endpoints the reports and agreements pages already use.
const DAY = 24 * 60 * 60 * 1000;

function duration(seconds) {
  const minutes = Math.round(seconds / 60);
  if (minutes < 60) return `${minutes} m`;
  const hours = Math.floor(minutes / 60);
  if (hours < 48) return `${hours} h ${minutes % 60} m`;
  return `${Math.round(hours / 24)} d`;
}

async function loadStats() {
  const params = new URLSearchParams({scope: "workspace", from: new Date(Date.now() - 30 * DAY).toISOString()});
  const response = await fetch("/cloud/v1/reports/envelopes?" + params);
  if (!response.ok) return;
  const {metrics} = await response.json();
  document.getElementById("home-pending").textContent = (metrics.pendingSignatures ?? 0).toLocaleString();
  const open = metrics.open ?? 0;
  document.getElementById("home-pending-note").textContent = `across ${open} open ${open === 1 ? "agreement" : "agreements"}`;
  document.getElementById("home-completed").textContent = (metrics.completed ?? 0).toLocaleString();
  document.getElementById("home-rate").textContent =
    metrics.completionRate == null ? "—" : `${Math.round(metrics.completionRate * 100)}%`;
  const sent = metrics.sent ?? 0;
  document.getElementById("home-rate-note").textContent = `of ${sent} ${sent === 1 ? "agreement" : "agreements"} sent`;
  document.getElementById("home-mean").textContent =
    metrics.meanCompletionSeconds == null ? "—" : duration(metrics.meanCompletionSeconds);
  document.getElementById("home-stats").hidden = false;
}

function attentionRow(agreement) {
  const row = document.createElement("li");
  row.className = "row";
  const tile = document.createElement("span");
  tile.className = "tile";
  tile.textContent = "PDF";
  const detail = document.createElement("span");
  detail.className = "grow";
  const people = document.createElement("b");
  people.textContent = agreement.recipients.join(", ");
  const summary = document.createElement("span");
  const sent = new Date(agreement.createdAt).toLocaleString(undefined, {dateStyle: "medium", timeStyle: "short"});
  const documents = agreement.documentCount === 1 ? "1 PDF" : `${agreement.documentCount} PDFs`;
  summary.textContent = `Sent ${sent} · ${documents} · ${agreement.templateId}`;
  detail.append(people, summary);
  const status = document.createElement("span");
  status.className = "pill warn";
  status.textContent = "Waiting";
  const open = document.createElement("a");
  open.className = "button primary small";
  open.href = "/workspace/signing?agreement=" + encodeURIComponent(agreement.envelopeId);
  open.textContent = "Open";
  row.append(tile, detail, status, open);
  return row;
}

async function loadAttention() {
  const list = document.getElementById("attention-list");
  const response = await fetch("/cloud/v1/envelopes?status=open");
  if (!response.ok) {
    document.getElementById("attention-lede").textContent = "Open the agreements page to follow their progress.";
    return;
  }
  const page = await response.json();
  const waiting = page.envelopes.slice(0, 5);
  list.replaceChildren(...waiting.map(attentionRow));
  document.getElementById("attention-empty").hidden = waiting.length > 0;
  const count = document.getElementById("attention-count");
  count.textContent = `${page.envelopes.length}${page.before ? "+" : ""} open`;
  count.hidden = !waiting.length;
}

loadStats().catch(() => {});
loadAttention().catch(() => {
  document.getElementById("attention-lede").textContent = "Open the agreements page to follow their progress.";
});
