# Certificates, remote and qualified signatures

Let signers sign with their own certificates, a remote certificate through CSC, or advanced and qualified signatures and ID cards through eID Easy, and seal completed envelopes with timestamps. Part of [PressJet Cloud](../cloud.md).

## Individual certificate signatures

For certificate signing, send one PDF with one signature box and a separate stage per
signer. Supports up to 128 RSA signers and one PDF of up to 24 MiB. Each stage keeps its signed revision hash and PressJet stores the latest cumulative PDF. Size the worker response budget and provider capacity for the final signed and archived document.
In the sender panel, open **Individual certificates** and assign each signer the
SHA-256 fingerprint of their public DER certificate. Through the API, set
`certificateSha256` on every recipient. Assign the fingerprints before sending.

After viewing the PDF, a signer supplies their public DER certificate and any public
intermediates, downloads the digest and signs it with their own signing tool. The
private key stays with the signer. Upload the raw RSA PKCS#1 v1.5 signature over the
SHA-256 digest. For a local OpenSSL test identity, the digest can be signed as follows.

```sh
openssl pkeyutl -sign -inkey signer.key -in agreement-sha256.bin \
  -pkeyopt digest:sha256 -pkeyopt rsa_padding_mode:pkcs1 -out agreement.sig
```

API clients call `POST /cloud/v1/invitation/certificate/prepare` with the reviewed envelope digest,
signer name and base64 DER public certificates. Submit the returned request ID and the
base64 raw signature as `certificateSignature` on the normal invitation decision. PressJet
checks the signature on the exact prepared bytes before advancing the envelope. Each new
signature adds a PDF revision, preserving the preceding signatures. The completion
certificate and signed evidence identify the resulting PDF. Validate the individual
signatures with the applicable issuing trust anchors.

### Remote certificates through CSC

Configure `PRESSJET_CLOUD_CSC_PROVIDERS_FILE` with an operator-owned JSON file. Each entry
specifies the exact HTTPS `signHash` endpoint and the workspaces that can use it.

```json
{
  "issuer": {
    "signHashUrl": "https://issuer.example.com/csc/v2/signatures/signHash",
    "workspaces": ["workspace-id"]
  }
}
```

The integrating application obtains the public certificate and completes the provider's
credential authorization for the prepared digest. With the same invitation and any required
email verification proof, send `provider`, `requestId`, `credentialId`, `accessToken` and `sad`
to `POST /cloud/v1/invitation/certificate/csc`. Submit its response as `certificateSignature` on
the invitation decision. The adapter uses synchronous RSA PKCS#1 v1.5 and SHA-256
`signHash`. PressJet verifies the returned signature against the pinned certificate before
finalizing the PDF. An already returned signature can be retrieved with the same authorization
for that request. If the provider result is uncertain, obtain a fresh SAD before retrying.
PressJet saves an authorization digest for idempotency and passes the access token and SAD
to the provider on demand. See the [CSC API specification](https://cloudsignatureconsortium.org/wp-content/uploads/2025/11/csc-api.pdf).

To let the invited signer authorize a CSC signature from the PressJet signing page, add
an `oauth` entry to the provider configuration. It contains `label`, `authorizeUrl`,
`tokenUrl`, `clientId`, optional `clientSecret` for a client using the token request body,
and `credentials` keyed by the signer's public certificate SHA-256 fingerprint. Each
credential contains `credentialId`, the base64 DER `certificate` and an optional DER
`chain`. Register the exact callback `{panelOrigin}/cloud/csc/callback/{provider}`
with the provider.

The signer reviews the PDF, selects the provider, and authorizes one signature in a new
tab. PressJet uses OAuth authorization code with PKCE and the CSC `credential` scope,
bound to the digest of the prepared revision. The callback exchanges the code and uses
the credential-scoped token as the bearer for `signHash`. The invitation session reads
the signature result and submits the decision through the regular signing flow. An
installation can leave this option off and continue to use the service-token and SAD API.

### Hosted recipient identity through eID Easy

Enable the hosted identity check by placing a private JSON file at
`PRESSJET_CLOUD_EIDEASY_IDENTITY_FILE` on every signing HTTP replica. Register
`{panelOrigin}/cloud/eid/callback` with your eID Easy application and enable the national
eID or mobile identity methods you want to accept. Use the method codes returned in
`current_login_method`. Use `https://test.eideasy.com` for sandbox and
`https://id.eideasy.com` for production.

```json
{
  "origin": "https://test.eideasy.com",
  "clientId": "your-client-id",
  "clientSecret": "your-client-secret",
  "workspaces": ["workspace-id"],
  "methods": ["ee-id-login"]
}
```

Choose **Verify signers' legal names with eID Easy** in the sender panel, or send
`auth: "eid_easy"` with the correct `expectedName` for the decision maker. The recipient
uses the hosted identity page and returns to the PressJet invitation. PressJet checks the
provider-reported given and family name against the expected name, allowing case and
whitespace differences. The verified session is bound to the same browser and invitation
for 20 minutes. If the workspace requires verification at the point of decision, the
recipient verifies again against the exact decision digest. Receipts include the
verification method. Identity numbers, dates of birth and provider tokens are transient.
Keep names as they appear on the identity credential. This option is for the first-party
signing page and verifies identity for the agreement; personal certificate signing has its own controls.
See the [eID Easy hosted identity flow](https://docs.eideasy.com/authentication/eideasy-authentication-page-flow).

### Hosted advanced and qualified signatures through eID Easy

Create an eID Easy signing application and authorize the signing return URL
`{panelOrigin}/cloud/eid-sign/callback`. Provision its client credentials and operator-approved
issuer certificates in a private JSON file referenced by `PRESSJET_CLOUD_EIDEASY_SIGNING_FILE`.

```json
{
  "origin": "https://test.eideasy.com",
  "clientId": "",
  "secret": "",
  "workspaces": ["workspace-id"],
  "assuranceAnchorsFile": "/private/eid-easy-issuers.pem"
}
```

Set `PRESSJET_CLOUD_PERSONAL_ARCHIVE_LEVEL=B-LTA`, the timestamp service, the archive trust
bundle and revocation access. Confirm that the signing methods enabled for the provider's app
return detached CAdES signatures compatible with the approved issuers. Choose **eID Easy** and the
advanced or qualified policy in the sender panel, or set `certificateProvider: "eid_easy"` and
`certificatePolicy: "advanced"` or `"qualified"` on an API request. Send one PDF, list certificate
signers in individual sequential stages, and specify their legal names. The provider issues or selects
the certificate as part of the hosted session.

PressJet prepares the PDF and supplies its signing digest and a generic filename to eID Easy.
When the recipient returns to the original browser, PressJet verifies the returned signature and
the certificate's name and chain. The qualified policy also checks the certificate's ETSI qualification
and signing-device statements. The sealing worker verifies the archive before release.
The existing direct certificate, CSC and card workflows remain available.
[eID Easy detached PDF signing](https://docs.eideasy.com/electronic-signatures/api-flow-with-file-hashes-pdf.html)

### ID cards through eID Easy

Set `PRESSJET_CLOUD_EIDEASY_WIDGET_URL` to the configured eID Easy URL for your client and
RSA-compatible method, in the form `https://id.eideasy.com/signatures/integration/{client_id}/{method}`.
A certificate signer can then select **Use an eID card** after reviewing the PDF and consenting.
The widget reads the public certificate and signs the prepared digest using the signer's device.
The recipient submits the decision to PressJet, which verifies the certificate pin and signature.
Use your eID Easy account's domain and method settings and confirm the supported device in its
sandbox before production. See the [embedded ID card documentation](https://docs.eideasy.com/embedded-id-card-signatures/).

The `pressjet signatures prepare` and `complete` commands also support offline signing.
The request file contains the prepared PDF. Keep it under the caller's control between
preparation and completion. Its `signingDigest` field is the base64 digest to sign.
## Timestamped Cloud seals

Set `PRESSJET_CLOUD_SEAL_LEVEL` on the sealing worker for ordinary envelopes to `B-B`
(default), `B-T`, `B-LT` or `B-LTA`. Levels above B-B require
`PRESSJET_TSA_URL` and can use `PRESSJET_TSA_AUTHORIZATION`. B-LT and B-LTA also
require trusted PEM anchors in `PRESSJET_TRUST_ANCHORS` and an explicit
`PRESSJET_REVOCATION_HOSTS` allowlist. Run sealing replicas with the same profile and
trust configuration. The worker publishes the envelope only after it completes the
selected profile for every PDF. The signed evidence records the final fingerprints
and the applied profile. Individual certificate envelopes keep the signatures already
applied by the signers.
