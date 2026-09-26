# Parity fixtures

## User real-world home

The primary non-synthetic comparison home remains external to the workspace and
must never be overwritten by a parity test.

| Field | Value |
| --- | --- |
| Path | `C:\Users\naved\OneDrive\Documents\our-new-home-v2.sh3d` |
| SHA-256 | `D4707153C84C64ABD8C39819AA7FA9CE7CB5DF0343DFFB4C06435EDDCCDCB5B0` |
| File size | 35,243,247 bytes |
| ZIP entries | 160 |
| Uncompressed bytes | 35,214,580 |
| Required entries present | `Home`, `Home.xml`, `ContentDigests` |

The Java oracle reads it as current model version 7400 with 51 top-level (and
51 recursive) furniture items, 21 walls, 7 rooms, 8 dimension lines, no levels,
no polylines, no labels, and no stored cameras. Oracle v1 emits 61,145 UTF-8
bytes with SHA-256
`B6150E0CB7587718C18945CA015598285A5673AE2AE312C63B84BD0F0D1D5287`.

## Reproducible original Java baselines

The original r9047 / Sweet Home 3D 7.5 source builds successfully with the
workspace JDK 8 and Ant using the command in `oracle/java/README.md`. Run these
gates from any directory:

```powershell
& D:\pythonprojects\sweet-home-3d\rust\tools\parity-fixtures\verify-real-project.ps1
& D:\pythonprojects\sweet-home-3d\rust\tools\parity-fixtures\compare-model-v1.ps1
& D:\pythonprojects\sweet-home-3d\rust\oracle\java\run-ui-smoke.ps1
& D:\pythonprojects\sweet-home-3d\rust\oracle\java\run-resolution.ps1
```

Verified on 2026-08-15:

- the fixture gate passed twice-identical Java projections with the fixture and
  oracle hashes above;
- the Java/Rust v1 comparison reported `model-v1 parity: exact semantic match`;
- two isolated cold UI runs produced the clean title
  `our-new-home-v2.sh3d - Sweet Home 3D`, a 1056×818 plan/Java3D capture, 547,655
  PNG bytes, 222 sampled colors spanning luminance 0–255, and identical
  screenshot SHA-256
  `48888618A177B2ACCBBEA3AC4C31BA7A9D19F56796C35DEADCC51245FDA3B0FE`;
- the source Swing host oracle reported `resolutionScale=0.9166667` and
  `Tahoma` plain 11;
- the original Swing furniture CSV exporter in `INCH` mode produced 51 rows,
  2,137 CRLF-only bytes, and SHA-256
  `23043FC4FF4CE03A8553724AD1A8622DD0B3FDF466AFBE03C8B90AA3AF261B37`.

The screenshot digest is a current Windows host/GPU baseline rather than a
portable cross-machine assertion. `run-ui-smoke.ps1` stores its capture under
the ignored oracle build directory, removes its isolated preferences, stops its
own Java process, and verifies the fixture fingerprint before returning.

Use read-only access to the original path. Any save, mutation, repair, damage,
or round-trip test must first copy it to a test-owned temporary directory and
operate only on that disposable copy.

## Bundled regression fixtures

The original Java tests contain binary-only, XML, damaged-content, and multipart
asset homes under `SweetHome3D/test/com/eteks/sweethome3d/junit/resources`.
These remain the compatibility edge-case suite; the user home above is the main
realistic visual, loading, content, and performance fixture.
