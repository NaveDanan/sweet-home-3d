# Bound the native plan tessellation

Status: ready-for-agent

Implementation: complete

Closed path unlimited miters and feathering separate earcut triangles generated vertices far beyond the actual wall outline. The minimized outline and thin-triangle tests failed before the fix. Paint polygon fills as one indexed mesh and outlines as open paths with a repeated endpoint so egui bevels sharp joins. The full original-home check went from 69 escaped shapes to zero.

## Comments

2026-10-01: See [verification](../verification.md) for evidence and outputs.
