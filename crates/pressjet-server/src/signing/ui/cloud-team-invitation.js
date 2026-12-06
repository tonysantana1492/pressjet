"use strict";

const token = location.hash.slice(1);
const button = document.getElementById("send-team-confirmation");
const status = document.getElementById("team-invitation-status");
const error = document.getElementById("team-invitation-error");

if (token) {
  history.replaceState(null, "", location.pathname);
  button.hidden = false;
} else {
  error.textContent = "Open the invitation from your work email.";
  error.hidden = false;
}

button.addEventListener("click", async () => {
  button.disabled = true;
  status.hidden = true;
  error.hidden = true;
  try {
    const response = await fetch("/cloud/v1/team/invitations/verify", {
      method: "POST",
      headers: {"Content-Type": "application/json", "X-PressJet-Panel": "1"},
      body: JSON.stringify({token}),
    });
    if (response.status === 202) {
      status.textContent = "Check your work email and open the verification link in this browser.";
      status.hidden = false;
      const em = document.createElement("em");
      em.textContent = "your inbox.";
      document.getElementById("invitation-title").replaceChildren("Check ", em);
      button.textContent = "Resend link";
      return;
    }
    const payload = await response.json();
    const messages = {
      invalid_team_invitation: "This invitation has expired or was revoked. Ask your workspace administrator for a new one.",
      team_invitation_cooldown: "A link was recently sent to this address. Wait a minute and try again.",
    };
    error.textContent = messages[payload.error?.code] ?? "Could not verify the invitation. Try again.";
  } catch {
    error.textContent = "Could not connect. Check your connection and try again.";
  } finally {
    button.disabled = false;
  }
  error.hidden = false;
});
