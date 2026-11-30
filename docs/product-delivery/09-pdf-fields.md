# 09 · Add fillable PDF fields

A recipient should be able to type a name or select a checkbox in a PDF, save it, reopen it and print the chosen value. Start with an intake sheet supplied by a pilot team and synthetic sample entries.

1. Add a proposed native `field` node with `kind` equal to `text` or `checkbox`, a globally unique name, accessible label, initial value, required/read-only flags and explicit bounds. Reuse page coordinates and style handling. Reject duplicate names and incompatible value types with the source pointer.
2. Carry the field rectangle through pagination into the page widget. Write its normal appearance and checked/unchecked appearances as applicable. Include fonts needed for supported text. Preserve existing signature widgets when both appear in the same document.
3. Build a two-page intake example including a read-only field, an unchecked box and a long value. Specify tab order, clipping/overflow behavior, accessible name and printing behavior. Add radio groups and selection lists as separate follow-up slices after a recipient demonstrates a need.
4. Deliver the schema change, SDK examples, native CLI fixture and a support matrix covering viewers, writing systems, signing and requested PDF profiles. Reject combinations whose validity has not been established.

**Acceptance.** Use two independent viewers to edit, save, reopen and print. An independent PDF reader must recover the field names and saved values. Verify labels, keyboard order, correct widget pages, visible appearances and coexistence with ordinary signing. Non-interactive baseline documents pass 01. Keep the feature opt-in until a pilot recipient completes the actual intake process.

[Release baseline](01-release-baseline.md)
