# Sweet Home 3D Rust 1.6.0

This release captures the current Rust desktop application, including terrain
and elevation editing, authored surroundings, drawing exports, material and sky
controls, rendering fixes, and categorized custom furniture under User.

The User catalog now groups imported entrance objects into stonework, doors and
windows, fences and railings, steps and platforms, building parts, and outdoor
equipment. Existing imports and unmatched objects remain available.

Build the Windows executable with:

```powershell
cargo build --locked --release -p sh3d-app --bin sh3d-app
```

The executable is `target/release/sh3d-app.exe`. This is a desktop binary, not a
standalone installer: the current application resolves catalog/localization
resources and the separately packaged Unreal viewer from its build checkout.
Keep that checkout and its runtime resources available when using this build.
The Unreal renderer package is not rebuilt or embedded in this executable.

Project documents, personal catalog preferences, reference PDFs, and local
verification captures are not part of the application release. The entrance
project and its 21 imported catalog objects remain in the user's local files.

Validation: the release build and targeted catalog grouping tests are recorded
with the published executable. This release does not claim full workspace or
Unreal Engine regression coverage.
