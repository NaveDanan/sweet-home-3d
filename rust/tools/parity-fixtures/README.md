# Real-project parity fixture gate

`verify-real-project.ps1` validates the user-provided Sweet Home 3D project as a
read-only compatibility fixture. It never copies, writes, renames, or deletes the
fixture.

The gate expects the file at:

```text
C:\Users\naved\OneDrive\Documents\our-new-home-v2.sh3d
```

Run it from any directory:

```powershell
& D:\pythonprojects\sweet-home-3d\rust\tools\parity-fixtures\verify-real-project.ps1
```

The script fails before running semantic checks if the OneDrive file is missing,
unreadable, or differs from the pinned fixture SHA-256. It then opens the archive
with read-only access and requires the `Home`, `Home.xml`, and `ContentDigests`
entries.

Finally, it invokes `rust/oracle/java/run.ps1 file` twice without storing the
projection on disk. Both outputs must be byte-for-byte identical, match the
pinned oracle-output SHA-256, and report these model facts:

- home version: `7400`
- recursive furniture count: `51`
- wall count: `21`
- room count: `7`
- dimension-line count: `8`

Pinned SHA-256 values:

- fixture: `D4707153C84C64ABD8C39819AA7FA9CE7CB5DF0343DFFB4C06435EDDCCDCB5B0`
- oracle projection: `B6150E0CB7587718C18945CA015598285A5673AE2AE312C63B84BD0F0D1D5287`

The Java oracle recompiles its own small helper under its existing ignored build
directory. The external `.sh3d` fixture itself remains read-only throughout the
gate.

## Field-by-field Java/Rust comparison

`compare-model-v1.ps1` runs the same source-built Java oracle, loads the same
input through `sh3d-io`, and compares every field in the v1 schema. It reports
JSON paths for mismatches and compares finite float values by decoded `f32`
bits. Generated IDs in older ID-less XML are paired by traversal position;
explicit IDs and their references remain exact.

The Java projection is created only under the ignored
`oracle\java\build\model-parity` directory and removed before the wrapper
returns.

```powershell
& D:\pythonprojects\sweet-home-3d\rust\tools\parity-fixtures\compare-model-v1.ps1
```

The default input is the pinned real project. The gate also passes the official
`homeTest.xml` and the Java-exported `crates/sh3d-io/tests/fixtures/home1.xml`.
