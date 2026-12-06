"use strict";

const prefix = "/cloud/v1/privacy";
const status = document.getElementById("privacy-status");
const search = document.getElementById("privacy-search");
const results = document.getElementById("privacy-results");
const more = document.getElementById("privacy-more");
const download = document.getElementById("privacy-download");
const requests = document.getElementById("privacy-requests");
const moreRequests = document.getElementById("privacy-requests-more");
let page;
let requestCursor;
let email;

async function api(path, method = "GET", input) {
  const response = await fetch(prefix + path, {
    method, headers: {"Content-Type": "application/json", "X-PressJet-Panel": "1"},
    body: input === undefined ? undefined : JSON.stringify(input),
  });
  if (response.status === 204) return;
  const result = await response.json();
  if (!response.ok) {
    const messages = {
      recent_authenticator_required: "Verify your authenticator from Account security, then return here.",
      participant_identity_retained: "This record is held or its retention period has not elapsed.",
    };
    throw new Error(messages[result.error?.code] ?? "Could not complete this request.");
  }
  return result;
}

async function act(button, fn) {
  button.disabled = true;
  status.textContent = "";
  try {
    await fn();
  } catch (error) {
    status.textContent = error.message;
  } finally {
    button.disabled = false;
  }
}
function button(text, callback) {
  const element = document.createElement("button");
  element.type = "button";
  element.className = "secondary";
  element.textContent = text;
  element.addEventListener("click", () => act(element, callback));
  return element;
}
function card(text) {
  const element = document.createElement("div");
  element.className = "row";
  const description = document.createElement("p");
  description.className = "grow";
  description.textContent = text;
  element.append(description);
  return element;
}

async function showResults(after) {
  page = await api("/subjects:export", "POST", {email, after});
  results.replaceChildren(...page.entries.map(item => {
    const row = card(item.envelopeId + " · " + item.role + " · " + item.status + (item.privacyHold ? " · held" : ""));
    row.append(button(item.privacyHold ? "Release hold" : "Place hold", async () => {
      await api("/envelopes/" + encodeURIComponent(item.envelopeId) + "/hold", "PUT", {held: !item.privacyHold});
      await showResults(after);
    }));
    if (item.eligibleForErasure) {
      row.append(button("Schedule erasure", async () => {
        const job = await api("/requests", "POST", {participantId:item.participantId, expectedEmail:item.email});
        await showRequests();
        status.textContent = "Erasure scheduled for " + new Date(job.eligibleAt).toLocaleString() + ".";
      }));
    }
    return row;
  }));
  if (!page.entries.length) status.textContent = "No matching recipient records.";
  more.hidden = !page.after;
  download.hidden = !page.entries.length;
}
async function showRequests(after) {
  const query = after ? "?after=" + encodeURIComponent(after) : "";
  const result = await api("/requests" + query);
  requests.replaceChildren(...result.requests.map(item => {
    const row = card(item.envelopeId + " · " + item.status + " · " + new Date(item.eligibleAt).toLocaleString());
    if (item.status === "pending") {
      row.append(button("Cancel erasure", async () => {
        await api("/requests/" + encodeURIComponent(item.id), "DELETE");
        await showRequests(after);
        status.textContent = "Erasure canceled.";
      }));
    }
    return row;
  }));
  requestCursor = result.after;
  moreRequests.hidden = !requestCursor;
}
search.addEventListener("submit", event => {
  event.preventDefault();
  email = search.elements.email.value.trim();
  act(search.querySelector("button"), () => showResults());
});
more.addEventListener("click", () => act(more, () => showResults(page.after)));
moreRequests.addEventListener("click", () => act(moreRequests, () => showRequests(requestCursor)));
download.addEventListener("click", () => {
  const url = URL.createObjectURL(new Blob([JSON.stringify(page.entries, null, 2)], {type:"application/json"}));
  const link = document.createElement("a");
  link.href = url;
  link.download = "recipient-records.json";
  link.click();
  setTimeout(() => URL.revokeObjectURL(url), 60000);
});
showRequests().catch(error => { status.textContent = error.message; });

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
