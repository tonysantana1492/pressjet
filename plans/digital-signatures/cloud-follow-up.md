# PressJet Cloud signing follow-up

1. Add optional recurring reminders to the existing mail queue. Keep the first reminder delay and the existing behavior for previously sent agreements. Reschedule from confirmed delivery, with a separate delivery identifier for each reminder. Stop when the recipient decides or the agreement closes.
2. Let senders set a signing deadline at send time and edit it on open agreements. Use an expected value to detect concurrent edits. Record the edit in the workspace audit log and apply the deadline to invitations and pending reminders.
3. Add hosted eID Easy identity checks to recipient verification. Match the verified name to the assigned recipient and bind verification to the active invitation and browser. Keep provider credentials and identity numbers out of receipts, logs and exports.
4. Exercise two reminder deliveries and restart recovery, deadline edits and rejection of stale edits, and successful, rejected and replayed identity callbacks. Leave live provider configuration unset.
