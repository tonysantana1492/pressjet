# Email delivery

Send invitations, reminders and completion notices through your SMTP relay. Part of [PressJet Cloud](../cloud.md).

## Deliver email with an SMTP relay

Set `PRESSJET_SIGNING_EMAIL=smtp` on `pressjet signing serve` and `pressjet signing mail`.
Both processes use the same `PRESSJET_SIGNING_ORIGIN` HTTPS origin, PostgreSQL database and
`PRESSJET_SIGNING_LINK_SECRET`. Any custom signer page in the grants also uses HTTPS.
The signing listener still runs on loopback behind the HTTPS reverse proxy.

The mail worker uses the following settings.

| Setting | Value |
| --- | --- |
| `PRESSJET_SIGNING_SMTP_HOST` | Relay hostname |
| `PRESSJET_SIGNING_SMTP_FROM` | Relay-authorized mailbox, optionally with a display name |
| `PRESSJET_SIGNING_SMTP_USERNAME` | SMTP authentication username |
| `PRESSJET_SIGNING_SMTP_PASSWORD_FILE` | Path to the worker's SMTP password file |
| `PRESSJET_SIGNING_SMTP_TLS` | `starttls` by default, or `implicit` for TLS at connection start |
| `PRESSJET_SIGNING_SMTP_PORT` | Optional override, with defaults of 587 for STARTTLS and 465 for implicit TLS |
| `PRESSJET_SIGNING_SMTP_CA_FILE` | Optional PEM trust certificate for a private relay |

The worker checks the relay certificate against its configured hostname before authenticating.
Invitations, verification codes and completion emails use the durable outbox. Temporary failures
are retried. The panel reports when the relay accepts a message.

Each worker claims only deliveries for its configured mode. The envelope keeps the mode it
was sent with, so existing test messages stay with the `local` worker. Use `.test` addresses
in the local test flow. Upgrade both the server and worker before enabling SMTP.
