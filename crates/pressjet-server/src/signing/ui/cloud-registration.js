"use strict";

const registration = document.getElementById("registration");
const submit = registration.querySelector("button");
const registrationError = document.getElementById("registration-error");

registration.addEventListener("submit", async (event) => {
  event.preventDefault();
  submit.disabled = true;
  registrationError.hidden = true;
  try {
    const response = await fetch("/cloud/v1/registration", {
      method: "POST",
      headers: {"Content-Type": "application/json", "X-PressJet-Panel": "1"},
      body: JSON.stringify(Object.fromEntries(new FormData(registration))),
    });
    const payload = await response.json();
    if (response.ok) {
      location.assign(payload.authorizationUrl);
      return;
    }
    registrationError.textContent = payload.error?.code === "invalid_registration_name"
      ? "Enter your name and your company name."
      : "Registration could not start. Try again in a moment.";
  } catch {
    registrationError.textContent = "Registration could not start. Check your connection and try again.";
  }
  registrationError.hidden = false;
  submit.disabled = false;
});
