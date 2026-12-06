# Embedded signing

Show the signing page inside your own application in an iframe and react to its events. Part of [PressJet Cloud](../cloud.md).

## Embedded signing

Set the exact HTTPS origins in **Workspace settings** or in `embedOrigins` on the signing
project grant. These origins can host the signing UI. Use HTTP with a loopback IP for local development. Your application's backend
should authorize the current user for the recipient role before calling
`POST /cloud/v1/envelopes/{id}/embed-sessions` with `{"role":"cliente","origin":"https://app.example.com"}`.
The response includes a recipient URL, session ID and remaining lifetime of at most 600 seconds.
Pass the URL to that recipient's browser and use it as the iframe's `src`. The fragment carries
the session credential. Keep the URL out of logs and restrict it to the intended recipient.

```javascript
const signingFrame = document.querySelector("#agreement-signing");
window.addEventListener("message", event => {
  if (event.origin !== "https://sign.example.com" ||
      event.source !== signingFrame.contentWindow ||
      event.data?.type !== "pressjet.signing") return;
  if (event.data.status === "signed" || event.data.status === "declined") refreshAgreement();
});
signingFrame.src = session.url;
```

Use an iframe with a descriptive title. The signing page sends `ready`, `signed` and `declined`
messages. Use the authenticated envelope endpoint or webhook for your application's durable
record, including when later signers are still pending. Email verification applies inside the
iframe when the agreement requires it. Revoke an outstanding session with
`DELETE /cloud/v1/embed-sessions/{id}`.
