# Team, roles and sign-in

Invite teammates with roles, sign in with OIDC single sign-on, Google, Microsoft or an email link, and open a public workspace for company sign-up. Part of [PressJet Cloud](../cloud.md).

## Workspace members and permissions

The **Manage team** page adds and updates workspace members. Set `teamAdmin: true` on
a workspace's service credential to enable team administration. An organization admin's
credential can also administer members in its own workspace. Use a stable account ID
from your identity system as the member's `externalId`. Each workspace can assign the
same account a different role. The backend can resolve the account with
`GET /cloud/v1/team/members?externalId=...` before issuing its panel link.

| Role | Permissions |
| --- | --- |
| Administrator | Manage members and review access changes, plus the sender's permissions. |
| Sender | Prepare and send agreements, work on their own drafts and manage sent agreements in the workspace. |
| Viewer | Track sent agreements and download available envelope artifacts. |

Unsent revisions and drafts created in a member session belong to that member. Sending an
envelope shares its PDF revisions with the workspace. The draft itself stays private.
Viewers receive document and status details through sent envelopes. Active signer links
remain available to senders. Organization billing and automation configuration use
service credentials with their existing grants.

Use `POST /cloud/v1/team/members/{id}/panel-links` from a trusted backend after it
authenticates the member in your application. The backend uses its team administrator
service credential and redirects the browser to the returned URL. The link is scoped
to the member and workspace and can be used once within five minutes. The resulting
session expires after eight hours. Changing a member's role or activation status
invalidates the member's existing links and sessions. Display-name corrections appear
in existing sessions.

The team API lists and creates members at `/cloud/v1/team/members`. Update a member
with `PUT /cloud/v1/team/members/{id}` and their current `version`. Read changes to
roles and activation at `/cloud/v1/team/events` with the returned pagination cursor.

### Workspace single sign-on

To enable OpenID Connect, set `PRESSJET_SIGNING_PANEL_ORIGIN` to the panel's public HTTPS
origin and point `PRESSJET_SIGNING_OIDC_FILE` at a JSON file readable only by the signing
service. The JSON keys identify provider connections, and their labels appear on the
sign-in page. A connection uses the workspace of its `projectKeyId`, which must name an
enabled secret key with team administration.

```json
{
  "acme": {
    "label": "Acme Workspace",
    "projectKeyId": "acme-team",
    "issuer": "https://id.example.test/realms/acme",
    "authorizationEndpoint": "https://id.example.test/realms/acme/protocol/openid-connect/auth",
    "tokenEndpoint": "https://id.example.test/realms/acme/protocol/openid-connect/token",
    "jwksUri": "https://id.example.test/realms/acme/protocol/openid-connect/certs",
    "clientId": "pressjet-panel",
    "clientSecret": "replace-with-the-provider-client-secret",
    "tokenAuth": "client_secret_basic"
  }
}
```

Copy the issuer and endpoints from the provider's discovery document. Register a
confidential client for the authorization code flow with PKCE S256, RS256 ID tokens and
the `openid` scope. Register `https://sign.example.test/v1/signing/oidc/acme/callback`
using your panel origin and connection ID. The service also accepts `client_secret_post`
as `tokenAuth`. Loopback HTTP endpoints are available when the panel also runs on loopback.
Configure your proxy to omit callback query strings from access logs.
[OpenID Connect Core](https://openid.net/specs/openid-connect-core-1_0.html) ·
[PKCE](https://www.rfc-editor.org/rfc/rfc7636.html)

In **Manage team**, add or edit a member, choose the provider, and enter the account's
exact `sub` claim for this client. The service matches issuer, client and subject within
that workspace. It uses the existing team's roles without auto-enrolling accounts.
Changing or removing a member's connection invalidates their current panel credentials.
Existing drafts and agreement access stay with the same member record. Signing out ends
the PressJet session. The identity provider controls its own session.

The team API accepts `"oidc": {"provider": "acme", "subject": "provider-subject"}` on
creation or update. Use `"oidc": null` on update to unlink an account, or omit it to keep
the current connection. `externalId` may be omitted when creating a member with OIDC.
`oidcLinked` reports whether a member is linked, and `oidcChanged` identifies changes in
the audit feed. Removing the connection from the service configuration invalidates its
outstanding authorization attempts and OIDC sessions after restart.
## Public company registration

Configure public access in `PRESSJET_SIGNING_OIDC_FILE`. A generic public provider
uses the workspace example above with `publicSignup` in place of `projectKeyId`.
Its RS256 ID token must report a verified email. Register the callback using the
panel origin and the provider's configuration ID.
[OpenID Connect claims](https://openid.net/specs/openid-connect-core-1_0.html#StandardClaims)

### Google and Microsoft sign-in

Register a web OAuth client with each provider. Add them to
`PRESSJET_SIGNING_OIDC_FILE` using the client ID and secret supplied by each portal.
PressJet uses the provider's authorize, token and signing-key endpoints directly.

```json
{
  "google": {
    "publicProvider": "google",
    "publicSignup": true,
    "clientId": "example.apps.googleusercontent.com",
    "clientSecret": "replace-with-the-google-client-secret"
  },
  "microsoft": {
    "publicProvider": "microsoft",
    "publicSignup": true,
    "clientId": "replace-with-the-microsoft-client-id",
    "clientSecret": "replace-with-the-microsoft-client-secret"
  }
}
```

With a panel origin of `https://sign.example.test`, register these web redirect URIs:

- Google uses `https://sign.example.test/v1/signing/oidc/google/callback`.
- Microsoft uses `https://sign.example.test/v1/signing/oidc/microsoft/callback`.
  Select an app registration supporting accounts in any organizational directory and
  personal Microsoft accounts to permit both through the common endpoint.

[Google OpenID Connect](https://developers.google.com/identity/openid-connect/openid-connect) ·
[Microsoft OpenID Connect](https://learn.microsoft.com/en-us/entra/identity-platform/v2-protocols-oidc)

On `/register`, the administrator enters the company name, their name and work email.
After the provider authenticates their account, PressJet delivers a one-time verification
link using its signing mail worker. Opening the link in the same browser creates the
private workspace and administrator. Enable signing email delivery and run
`pressjet signing mail` for direct signups. Returning accounts use their original
provider and its signed issuer and subject to reopen the workspace. Microsoft accounts
are scoped by tenant. Set `publicSignup` to `false` on each connection to pause new
registrations while keeping sign-in available.

### Email sign-in

For passwordless email, set `PRESSJET_CLOUD_EMAIL_ACCESS=signup` in both the signing
server and the `pressjet signing mail` worker. Configure `PRESSJET_SIGNING_PANEL_ORIGIN`
on the server and use the existing SMTP settings and shared signing link secret.
The `signin` setting pauses new email registrations and keeps returning email sign-in
available. Set `off` to disable email access and its sessions. A link expires after
10 minutes and is confirmed once from the browser that requested it. The server limits
delivery to one email per address per minute. Email accounts opened directly in PressJet
use their own verified mailbox identity. Use the original method when returning to an
existing workspace.

### Using a public workspace

The administrator can upload a PDF from **Send for signature**, choose how many people
must sign, assign their signature fields, send the agreement and view organization usage.
Public registration creates the workspace owner. Configure Stripe customers and usage rates separately.

### Invite teammates to a public workspace

With `PRESSJET_CLOUD_EMAIL_ACCESS=signin` or `signup` and the signing mail worker running,
the owner or an administrator opens **Manage team** and enters the teammate's name,
work email and role. The invitation expires after seven days and can be revoked while
pending. The invitee opens it, requests a verification link and confirms that link
in the same browser. PressJet creates the membership once and records the inviter in
**Access history**. Returning teammates use **Sign in with email**.

The same verified mailbox can hold different roles in distinct workspaces. The workspace
picker appears when the email session has access to more than one. Access follows the
selected workspace, and switching preserves the session's expiration. Changing a member's
role or activation invalidates their session. The workspace owner retains administrator
access and controls the public organization's billing settings.

For integrations, use `GET` and `POST /cloud/v1/team/invitations` to list and queue
workspace invitations and `DELETE /cloud/v1/team/invitations/{id}` to revoke one.
The recipient starts browser verification at `POST /cloud/v1/team/invitations/verify`
and confirms the emailed proof at `POST /cloud/v1/email-access/confirm`.
