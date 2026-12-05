"use strict";

const form = document.getElementById("verify-document");
const status = document.getElementById("verify-status");
form.addEventListener("submit", async event => {
  event.preventDefault();
  const button = event.submitter;
  const file = form.elements.pdf.files[0];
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
    status.textContent = result.verified
      ? "This file matches a signed PDF registered with PressJet."
      : "No public match. The owner may have disabled public verification, or the file may differ from the signed copy.";
  } catch (error) { status.textContent = error.message; }
  finally { button.disabled = false; }
});
