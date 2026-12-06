"use strict";

const form = document.getElementById("email-request");
const confirm = document.getElementById("email-confirm");
const status = document.getElementById("email-access-status");
const error = document.getElementById("email-access-error");
const token = location.hash.slice(1);
const title = document.getElementById("email-title");
function retitle(lead, emphasis) {
  const em = document.createElement("em");
  em.textContent = emphasis;
  title.replaceChildren(lead + " ", em);
}
if (new URLSearchParams(location.search).get("verify") === "1") {
  retitle("Verify", "your email.");
  status.textContent = "Open the verification link in this browser to create your workspace.";
  status.hidden = false;
  form.hidden = true;
}
if (token) {
  history.replaceState(null, "", location.pathname);
  form.hidden = true;
  confirm.hidden = false;
  status.hidden = true;
  retitle("Finish", "signing in.");
}

async function submit(button, path, data) {
  button.disabled = true;
  status.hidden = true;
  error.hidden = true;
  try {
    const response = await fetch(path, {
      method: "POST",
      headers: {"Content-Type": "application/json", "X-PressJet-Panel": "1"},
      body: JSON.stringify(data),
    });
    if (response.status === 204) {
      location.replace("/workspace");
      return;
    }
    if (response.status === 202) {
      status.textContent = "If this email can access PressJet Cloud, you’ll receive a link. Open it in this browser.";
      status.hidden = false;
      retitle("Check", "your inbox.");
      form.querySelector("button").textContent = "Resend link";
      return;
    }
    const payload = await response.json();
    const problems = {
      invalid_email_access_link: "Open the link in the browser that requested it, or request a new link.",
      invalid_team_invitation: "This team invitation has expired or was revoked. Ask your workspace administrator to send a new one.",
      member_already_exists: "You already have an account in this workspace. Sign in with your work email.",
      invalid_account_email: "Enter a valid email address.",
    };
    error.textContent = problems[payload.error?.code] ?? "Could not finish. Try again in a moment.";
  } catch {
    error.textContent = "Could not connect. Check your connection and try again.";
  } finally {
    button.disabled = false;
  }
  error.hidden = false;
}

form.addEventListener("submit", event => {
  event.preventDefault();
  submit(form.querySelector("button"), "/cloud/v1/email-access", {email: form.elements.email.value});
});
confirm.addEventListener("click", () => {
  submit(confirm, "/cloud/v1/email-access/confirm", {token});
});
