"use strict";

const path = "/cloud/v1/security/authenticator";
const messages = {
  active_signer_authenticator_required: "This member needs an active account with an authenticator.",
  independent_identity_confirmation_required: "Ask a different administrator to confirm your identity.",
  regulated_email_already_confirmed: "That email is already bound to another member.",
  recent_authenticator_required: "Verify your authenticator again before changing the workspace policy.",
  invalid_authenticator_code: "Enter a new authenticator code or an unused recovery code.",
  authenticator_unavailable: "Wait five minutes before trying again. If setup expired, start it again.",
  authenticator_already_enrolled: "An authenticator is already active. Reload to verify your session.",
};
const status = document.getElementById("security-status");
const setup = document.getElementById("authenticator-setup");
const add = document.getElementById("add-authenticator");
const verify = document.getElementById("authenticator-verify");
const proceed = document.getElementById("continue-workspace");
const policy = document.getElementById("workspace-security-policy");
const regulatedAdmin = document.getElementById("regulated-admin");
const regulatedForm = document.getElementById("regulated-confirm");
const identities = "/cloud/v1/security/regulated-signers";

async function refreshIdentities() {
  const {signers} = await api(identities);
  const list = document.getElementById("regulated-accounts");
  list.replaceChildren(...signers.map(signer => {
    const row = document.createElement("li");
    row.textContent = signer.name + " · " + signer.email + " ";
    const revoke = document.createElement("button");
    revoke.type = "button";
    revoke.className = "secondary";
    revoke.textContent = "Withdraw confirmation";
    revoke.addEventListener("click", () => action(revoke, async () => {
      await api(identities + "/" + encodeURIComponent(signer.id), "DELETE");
      await refreshIdentities();
    }));
    row.append(revoke);
    return row;
  }));
}

regulatedForm.addEventListener("submit", event => {
  event.preventDefault();
  action(regulatedForm.querySelector("button"), async () => {
    await api(identities, "PUT", {
      memberId: regulatedForm.elements.member.value, email: regulatedForm.elements.email.value.trim(),
    });
    regulatedForm.reset();
    await refreshIdentities();
    status.textContent = "Signing identity confirmed.";
  });
});

async function showPolicy(account) {
  if (account.workspaceDecisionVerification === null) return;
  policy.hidden = false;
  policy.elements.requireMfa.checked = account.required;
  policy.elements.requireVerifiedDecisions.checked = account.workspaceDecisionVerification;
  if (regulatedAdmin.hidden) {
    const members = [];
    let cursor;
    do {
      const suffix = cursor ? "?after=" + encodeURIComponent(cursor) : "";
      const page = await api("/cloud/v1/team/members" + suffix);
      members.push(...page.members.filter(member => member.active));
      cursor = page.after;
    } while (cursor && members.length < 1000);
    regulatedForm.elements.member.replaceChildren(new Option("Select a member", ""),
      ...members.map(member => new Option(member.displayName,member.id)));
    await refreshIdentities();
    regulatedAdmin.hidden = false;
  }
}
policy.addEventListener("submit", event => {
  event.preventDefault();
  action(policy.querySelector("button"), async () => {
    await api("/cloud/v1/security/policy", "POST", {
      requireMfa: policy.elements.requireMfa.checked,
      requireVerifiedDecisions: policy.elements.requireVerifiedDecisions.checked,
    });
    status.textContent = "Workspace policy saved.";
  });
});

async function api(url, method = "GET", data) {
  const response = await fetch(url, {
    method,
    headers: {"Content-Type": "application/json", "X-PressJet-Panel": "1"},
    body: data === undefined ? undefined : JSON.stringify(data),
  });
  if (response.status === 401) {
    location.replace("/?next=workspace");
    throw new Error("Sign in to manage your account.");
  }
  if (response.status === 204) return;
  const payload = await response.json();
  if (!response.ok) throw new Error(messages[payload.error?.code] ?? "Could not update account security.");
  return payload;
}

async function action(button, work) {
  button.disabled = true;
  status.textContent = "";
  try {
    await work();
  } catch (error) {
    status.textContent = error.message;
  } finally {
    button.disabled = false;
  }
}

add.addEventListener("click", () => action(add, async () => {
  const account = await api(path, "POST");
  document.getElementById("authenticator-key").textContent = account.secret;
  document.getElementById("authenticator-link").href = account.uri;
  setup.hidden = false;
  verify.hidden = false;
  document.getElementById("factor-label").textContent = "Six-digit authenticator code";
  verify.elements.code.focus();
}));
verify.addEventListener("submit", event => {
  event.preventDefault();
  action(verify.querySelector("button"), async () => {
    const result = await api(path + "/verify", "POST", {code: verify.elements.code.value.trim()});
    verify.reset();
    verify.hidden = true;
    setup.hidden = true;
    document.getElementById("authenticator-key").textContent = "";
    document.getElementById("authenticator-link").removeAttribute("href");
    add.hidden = true;
    proceed.hidden = false;
    status.textContent = "Account verified.";
    await showPolicy(await api(path));
    if (result.recoveryCodes.length) {
      document.getElementById("codes").textContent = result.recoveryCodes.join("\n");
      document.getElementById("recovery-codes").hidden = false;
    }
  });
});
const signOut = document.getElementById("security-sign-out");
signOut.addEventListener("click", () => action(signOut, async () => {
  await api("/v1/signing/panel-session", "DELETE");
  location.replace("/?next=workspace");
}));
api(path).then(async account => {
  await showPolicy(account);
  add.hidden = account.enrolled;
  // An enrolled member can also verify again before a sensitive workspace operation.
  verify.hidden = !account.enrolled;
  proceed.hidden = (account.enrolled || account.required) && !account.verified;
  if (!account.enrolled && account.required) status.textContent = "This workspace requires an authenticator.";
}).catch(error => { status.textContent = error.message; });
