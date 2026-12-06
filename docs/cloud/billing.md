# Organizations, plans and billing

Administer organizations, set monthly plan limits and bill subscriptions and usage through Stripe. Part of [PressJet Cloud](../cloud.md).

## Organization administration and subscription billing

Set `organization` on the signing grants for workspaces that belong together. An existing
grant without an organization creates a group named after its project. Grants with
`organizationAdmin: true` can read the workspace list, update the group's display name
with a version check, and read its usage ledger through `/cloud/v1/organization`.
Document and envelope routes continue to use the workspace in the caller's grant.

The usage ledger records each sent envelope exactly once, with its workspace and document
count. Use those records to reconcile document usage with a billing system.

### Monthly plan limits

Set `PRESSJET_CLOUD_PLANS_FILE` to an optional JSON file that assigns a configured
organization to a named plan.

```json
{
  "plans": {"starter": {"monthlyDocuments": 100}},
  "organizations": {"acme": "starter"}
}
```

The limit counts Cloud documents sent across the organization's workspaces during the
current UTC calendar month. A successful retry of an existing send uses the same ledger
entry. A new send that exceeds the remaining allowance returns `422 usage_limit_reached`.
The same rule applies to drafts, direct sends and automation. In-flight signing, access
to evidence and cancellation remain available. The organization response includes the
plan, documents sent, remaining allowance and next reset. Plans and customer assignments
stay in the operator's configuration. Assign none to leave limits disabled.

To connect subscription billing, first associate a Stripe Customer by setting
`stripeCustomerId` in an organization grant. In a Stripe sandbox, configure
`PRESSJET_CLOUD_STRIPE_WEBHOOK_SECRET` for `/cloud/v1/billing/stripe/webhook`. Checkout
also uses `PRESSJET_CLOUD_STRIPE_KEY`, `PRESSJET_CLOUD_STRIPE_PRICE_ID`, and the HTTPS
`PRESSJET_CLOUD_STRIPE_RETURN_URL`. The default mode accepts Stripe test events.
The organization admin creates hosted Checkout links through
`POST /cloud/v1/organization/checkout`. Signed webhook events are deduplicated, and a
clearly older event cannot replace a newer subscription state. Simultaneous, conflicting
events mark the subscription for reconciliation.

### Usage invoices

PressJet calculates document usage from its own ledger. Set
`PRESSJET_CLOUD_USAGE_RATES_FILE` to a JSON file that maps organization IDs to
the price of each sent document. `unitAmount` uses the currency's minor unit.
The first rated send of a UTC month fixes the price and currency for that
organization until the following month. Sends recorded before pricing was
enabled remain in the usage ledger.

```json
{
  "acme": {"currency": "usd", "unitAmount": 25}
}
```

An organization administrator can review a month in **Usage invoices** or call
`GET /cloud/v1/organization/usage/months/{month}` with a `YYYY-MM` month. The
preview shows the billable documents, rate and subtotal. Set
`PRESSJET_CLOUD_STRIPE_INVOICING_KEY` to a restricted Stripe key with invoice and
invoice-item access in the configured Stripe mode. The organization needs
its own existing Stripe Customer.

After the UTC month closes, an administrator can export a Stripe draft using
**Create Stripe draft** or `POST` on the same path. The draft contains one item
with the local subtotal. Review and finalize the invoice in Stripe when ready
to collect payment. Set aside the applicable sales tax or VAT configuration
during Stripe invoice review.
[Stripe draft invoices](https://docs.stripe.com/api/invoices/create) ·
[Stripe Tax on invoices](https://docs.stripe.com/tax/invoicing)

The organization, month and Stripe mode identify a single saved invoice. PressJet
records the operation and reuses its Stripe idempotency keys after a timeout or
restart. If one step stays unresolved for 23 hours, look up the operation ID
shown in the panel under the `pressjet_usage` metadata in Stripe before
reconciling it. Use separate Stripe keys and databases for sandbox and production.
[Stripe idempotent requests](https://docs.stripe.com/api/idempotent_requests)
