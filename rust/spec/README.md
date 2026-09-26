# Sweet Home 3D action manifest

`home-actions.json` is a checked-in, source-derived inventory of all 158
`HomeView.ActionType` constants in the r9047 source snapshot. It records the
authoritative English Swing action labels, popup labels, descriptions,
mnemonics, icons, platform-specific accelerators, construction-time enabled
state, and main-menu / toolbar placements that can be derived without guessing.
Every extracted value and placement carries a source file and line number.

Regenerate from the workspace root with:

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File rust\spec\generate-action-manifest.ps1
```

The generator fails unless it finds exactly 158 unique enum constants. It
writes UTF-8 without a BOM, uses enum order as manifest order, reads Java
property continuations and escapes, and validates the generated JSON by reading
it back. To check determinism, run it twice and compare the SHA-256 hash:

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File rust\spec\generate-action-manifest.ps1
Get-FileHash rust\spec\home-actions.json -Algorithm SHA256
powershell -NoProfile -ExecutionPolicy Bypass -File rust\spec\generate-action-manifest.ps1
Get-FileHash rust\spec\home-actions.json -Algorithm SHA256
```

Scope and gaps are explicit in the JSON. In particular, context popup menus and
runtime-generated recent-home, camera, additional-property, and plug-in actions
are not represented as static `ActionType` placements. All application actions
are disabled when constructed; their later enabled state depends on controllers,
selection, preferences, platform, and document state, so the manifest does not
invent a runtime default.
