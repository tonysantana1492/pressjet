const element = id => document.getElementById(id);
const status = element("administration-status");
const policy = element("agreement-policy");
const keyForm = element("integration-key-create");
const reveal = element("integration-key-secret");
let version = 0;
const root = "/cloud/v1/security";
async function request(path, method = "GET", body) {
  const response = await fetch(root + path, {method, headers: {
    "X-PressJet-Panel": "1", ...(body ? {"Content-Type":"application/json"} : {}),
  }, body: body ? JSON.stringify(body) : undefined});
  if (response.status === 204) return;
  const data = await response.json();
  if (!response.ok) throw new Error(data.error?.code?.replaceAll("_", " ") || "Request failed");
  return data;
}
function showError(error) { status.textContent = error.message; }
async function loadPolicy() {
  const configuration = await request("/agreement-policy");
  version = configuration.version;
  policy.elements.consent.value = configuration.consent ?? "";
  policy.elements.regulated.checked = configuration.requireRegulatedRecords;
}
function hideKey() {
  reveal.hidden = true;
  element("integration-key-token").textContent = "";
}
async function loadKeys() {
  const {keys} = await request("/integration-keys");
  element("integration-keys").replaceChildren(...keys.map(key => {
    const item = document.createElement("li");
    item.textContent = key.active
      ? `${key.label} · ${key.scope} · expires ${new Date(key.expiresAt).toLocaleDateString()} `
      : `${key.label} · inactive`;
    if (key.active) {
      const revoke = document.createElement("button");
      revoke.type = "button";
      revoke.className = "secondary";
      revoke.textContent = "Revoke";
      revoke.setAttribute("aria-label", `Revoke ${key.label}`);
      revoke.addEventListener("click", async () => {
        if (!confirm(`Revoke ${key.label}?`)) return;
        revoke.disabled = true;
        try {
          await request("/integration-keys/" + encodeURIComponent(key.id), "DELETE");
          hideKey();
          await loadKeys();
        } catch (error) { showError(error); revoke.disabled = false; }
      });
      item.append(revoke);
    }
    return item;
  }));
}
policy.addEventListener("submit", async event => {
  event.preventDefault();
  try {
    const result = await request("/agreement-policy", "PUT", {version,
      consent: policy.elements.consent.value, requireRegulatedRecords: policy.elements.regulated.checked});
    version = result.version;
    status.textContent = "Agreement policy saved.";
  } catch (error) { showError(error); }
});
keyForm.addEventListener("submit", async event => {
  event.preventDefault();
  hideKey();
  const button = keyForm.querySelector("button");
  button.disabled = true;
  try {
    const created = await request("/integration-keys", "POST", {label:keyForm.elements.label.value,
      scope:keyForm.elements.scope.value,expiresInDays:keyForm.elements.expires.valueAsNumber});
    element("integration-key-token").textContent = created.token;
    reveal.hidden = false;
    keyForm.reset();
    await loadKeys();
  } catch (error) { showError(error); }
  finally { button.disabled = false; }
});
element("integration-key-hide").addEventListener("click", hideKey);
element("release-check").addEventListener("click", async event => {
  const button = event.currentTarget;
  button.disabled = true;
  try {
    const info = await request("/release");
    element("release-result").textContent = info.latestRelease
      ? `Installed ${info.installedVersion}. Latest published release ${info.latestRelease}.`
      : `Installed ${info.installedVersion}. The release feed is unavailable.`;
    const link = element("release-link");
    link.href = info.releaseUrl;
    link.hidden = false;
  } catch (error) { showError(error); }
  finally { button.disabled = false; }
});
loadPolicy().catch(showError);
loadKeys().catch(showError);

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
