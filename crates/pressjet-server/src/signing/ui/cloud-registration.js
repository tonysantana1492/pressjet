"use strict";

const registration = document.getElementById("registration");
const registrationStatus = document.getElementById("registration-status");
const registrationError = document.getElementById("registration-error");

registration.addEventListener("submit", async (event) => {
  event.preventDefault();
  const method = event.submitter?.value;
  if (!method) return;
  const {companyName, displayName, email} = Object.fromEntries(new FormData(registration));
  if (method !== "oidc" && !email?.trim()) {
    registrationError.textContent = "Enter your email address.";
    registrationError.hidden = false;
    registration.elements.email.focus();
    return;
  }
  const buttons = [...registration.querySelectorAll("button")];
  buttons.forEach(button => { button.disabled = true; });
  registrationError.hidden = true;
  registrationStatus.hidden = true;
  try {
    const byEmail = method === "email";
    const response = await fetch(byEmail ? "/cloud/v1/email-access" : "/cloud/v1/registration", {
      method: "POST",
      headers: {"Content-Type": "application/json", "X-PressJet-Panel": "1"},
      body: JSON.stringify(byEmail
        ? {email, signup: {companyName, displayName}}
        : {companyName, displayName, ...(method === "oidc" ? {} : {method, email})}),
    });
    const payload = await response.json();
    if (response.ok) {
      if (byEmail) {
        registrationStatus.textContent = "Check your email and open the link in this browser.";
        registrationStatus.hidden = false;
      } else {
        location.assign(payload.authorizationUrl);
      }
      return;
    }
    const problems = {
      invalid_registration_name: "Enter your name and your company name.",
      invalid_account_email: "Enter a valid email address.",
    };
    registrationError.textContent = problems[payload.error?.code]
      ?? "Registration could not start. Try again in a moment.";
  } catch {
    registrationError.textContent = "Registration could not start. Check your connection and try again.";
  } finally {
    buttons.forEach(button => { button.disabled = false; });
  }
  registrationError.hidden = false;
});
