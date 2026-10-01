# Remove the outdoor ceiling sheets in corrected copies

Status: ready-for-agent

Implementation: complete

The gray sheet is saved room ceiling geometry at 270 cm. Disable only explicit outdoor room ceilings in separate portable copies. The original requires one ceiling flag change; the current working copy requires three. Indoor ceilings remain. Saving and reloading assert exact model equality after content locator normalization, and reversing only those flags restores the source model.

## Comments

2026-10-01: See [verification](../verification.md) for evidence and outputs.
