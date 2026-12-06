"use strict";

const form = document.getElementById("workspace-settings");
const notice = document.getElementById("settings-status");
const button = form.querySelector('button[type="submit"]');
const route = "/cloud/v1/workspace/settings";
let version;

async function load() {
  const response = await fetch(route);
  if (!response.ok) throw new Error("Could not load workspace settings.");
  const config = await response.json();
  version = config.version;
  form.elements.brandName.value = config.brandName;
  form.elements.accent.value = config.accent;
  form.elements.embedOrigins.value = config.embedOrigins.join("\n");
  form.elements.publicVerification.checked = config.publicVerification;
  form.elements.artifactRetentionDays.value = config.artifactRetentionDays ?? "";
  form.elements.logo.value = "";
  form.elements.removeLogo.checked = false;
  const preview = document.getElementById("workspace-logo-preview");
  preview.hidden = !config.logoUrl;
  document.getElementById("remove-logo-label").hidden = !config.logoUrl;
  if (config.logoUrl) preview.src = config.logoUrl;
  else preview.removeAttribute("src");
  const managed = document.getElementById("managed-origins");
  managed.hidden = config.managedEmbedOrigins.length === 0;
  managed.textContent = "Configured on the server: " + config.managedEmbedOrigins.join(", ");
  button.disabled = false;
}

form.addEventListener("submit", async event => {
  event.preventDefault();
  button.disabled = true;
  notice.textContent = "Saving…";
  try {
    const input = form.elements;
    const logo = input.logo.files[0];
    if (logo && logo.size > 128 * 1024) throw new Error("Choose a PNG file up to 128 KB.");
    if (logo && input.removeLogo.checked) throw new Error("Choose a new logo or remove the old one.");
    const png = logo ? new Uint8Array(await logo.arrayBuffer()) : null;
    let encoded;
    if (png) {
      let binary = "";
      for (let i = 0; i < png.length; i += 8192) {
        binary += String.fromCharCode(...png.subarray(i, i + 8192));
      }
      encoded = btoa(binary);
    }
    const response = await fetch(route, {
      method: "PUT", headers: {"Content-Type": "application/json", "X-PressJet-Panel": "1"},
      body: JSON.stringify({version, brandName: input.brandName.value, accent: input.accent.value,
        embedOrigins: input.embedOrigins.value.split(/\s+/).filter(Boolean),
        publicVerification: input.publicVerification.checked,
        logoPng: encoded, removeLogo: input.removeLogo.checked,
        artifactRetentionDays: input.artifactRetentionDays.value ? input.artifactRetentionDays.valueAsNumber : null}),
    });
    if (response.status === 409) throw new Error("Someone changed these settings. Reload the page to open the latest version.");
    if (!response.ok) throw new Error("Could not save. Check that each origin is a distinct HTTPS address without a path.");
    await load();
    notice.textContent = "Settings saved.";
  } catch (error) { notice.textContent = error.message; }
  finally { button.disabled = false; }
});
load().catch(error => { notice.textContent = error.message; });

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
