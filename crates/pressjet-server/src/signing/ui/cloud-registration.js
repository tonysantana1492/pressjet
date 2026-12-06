"use strict";

const registration = document.getElementById("registration");
const registrationStatus = document.getElementById("registration-status");
const registrationError = document.getElementById("registration-error");
const svgNS = "http://www.w3.org/2000/svg";
const providerLogos = {
  google: [["path", {fill: "#4285F4", d: "M23.5 12.3c0-.8-.1-1.6-.2-2.3H12v4.5h6.5a5.6 5.6 0 0 1-2.4 3.6v3h3.9c2.3-2.1 3.5-5.2 3.5-8.8z"}],
    ["path", {fill: "#34A853", d: "M12 24c3.2 0 6-1.1 8-2.9l-3.9-3c-1.1.7-2.5 1.2-4.1 1.2-3.1 0-5.8-2.1-6.7-5H1.3v3.1A12 12 0 0 0 12 24z"}],
    ["path", {fill: "#FBBC05", d: "M5.3 14.3a7.2 7.2 0 0 1 0-4.6V6.6H1.3a12 12 0 0 0 0 10.8z"}],
    ["path", {fill: "#EA4335", d: "M12 4.8c1.8 0 3.3.6 4.6 1.8l3.4-3.4A12 12 0 0 0 1.3 6.6l4 3.1c.9-2.9 3.6-4.9 6.7-4.9z"}]],
  microsoft: [["rect", {fill: "#F25022", x: 1, y: 1, width: 10, height: 10}], ["rect", {fill: "#7FBA00", x: 13, y: 1, width: 10, height: 10}],
    ["rect", {fill: "#00A4EF", x: 1, y: 13, width: 10, height: 10}], ["rect", {fill: "#FFB900", x: 13, y: 13, width: 10, height: 10}]],
  arrow: [["path", {d: "M5 12h14M13 6l6 6-6 6", fill: "none", stroke: "currentColor", "stroke-width": 2.4, "stroke-linecap": "round", "stroke-linejoin": "round"}]],
};
function drawing(name, className) {
  const svg = document.createElementNS(svgNS, "svg");
  svg.setAttribute("viewBox", "0 0 24 24");
  svg.setAttribute("aria-hidden", "true");
  svg.setAttribute("class", className);
  for (const [tag, attributes] of providerLogos[name]) {
    const shape = document.createElementNS(svgNS, tag);
    for (const [key, value] of Object.entries(attributes)) shape.setAttribute(key, value);
    svg.append(shape);
  }
  return svg;
}
for (const button of registration.querySelectorAll('button:not([value="email"])')) {
  if (providerLogos[button.value]) button.prepend(drawing(button.value, "logo"));
  button.append(drawing("arrow", "go"));
}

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
