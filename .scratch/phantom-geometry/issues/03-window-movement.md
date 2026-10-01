# Stop competing with native window movement

Status: ready-for-agent

Implementation: complete

Dialog builders replayed remembered positions during native moves. Creation bounds now apply only while the viewport is absent. Detached 3D initialization also retried until bounds matched within one point, which cannot converge reliably with decorations, DPI or native constraints. Stop after the first native report, apply the initial outer placement once, and convert egui points to physical pixels. Both regression tests failed before the fixes.

## Comments

2026-10-01: See [verification](../verification.md) for evidence and outputs.
