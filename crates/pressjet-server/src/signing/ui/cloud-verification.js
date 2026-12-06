"use strict";

const form = document.getElementById("verify-document");
const status = document.getElementById("verify-status");
const picked = document.getElementById("verify-file");
form.elements.pdf.addEventListener("change", () => {
  const file = form.elements.pdf.files[0];
  picked.hidden = !file;
  if (!file) return;
  picked.querySelector(".name").textContent = file.name;
  picked.querySelector(".size").textContent = `${Math.max(1, Math.round(file.size / 1024))} KB`;
});
form.addEventListener("submit", async event => {
  event.preventDefault();
  const button = event.submitter;
  const file = form.elements.pdf.files[0];
  status.dataset.result = "";
  delete status.dataset.sha;
  if (!file || file.size > 32 * 1024 * 1024) {
    status.textContent = "Choose a PDF up to 32 MB.";
    return;
  }
  button.disabled = true;
  status.textContent = "Checking the file…";
  try {
    const digest = await crypto.subtle.digest("SHA-256", await file.arrayBuffer());
    const sha256 = Array.from(new Uint8Array(digest), byte => byte.toString(16).padStart(2, "0")).join("");
    const response = await fetch("/cloud/v1/verify", {method: "POST",
      headers: {"Content-Type": "application/json", "X-PressJet-Panel": "1"},
      body: JSON.stringify({sha256})});
    if (!response.ok) throw new Error("Verification is temporarily unavailable.");
    const result = await response.json();
    status.dataset.result = result.verified ? "match" : "nomatch";
    status.dataset.sha = `${sha256.slice(0, 4)}…${sha256.slice(-4)}`;
    status.textContent = result.verified
      ? "This file matches a signed PDF registered with PressJet."
      : "No public match. The owner may have disabled public verification, or the file may differ from the signed copy.";
  } catch (error) { status.textContent = error.message; }
  finally { button.disabled = false; }
});
