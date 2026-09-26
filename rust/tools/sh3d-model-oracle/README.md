# Rust model parity projection

This development-only binary projects a Rust-loaded home into the existing
`sweet-home-3d-java-oracle/v1` JSON schema. It makes the Java/Rust comparison a
field-by-field gate instead of relying on collection counts.

```powershell
cargo run -p sh3d-model-oracle -- dump C:\path\to\home.sh3d
```

The normal entry point is the wrapper in `../parity-fixtures`:

```powershell
& ..\parity-fixtures\compare-model-v1.ps1 C:\path\to\home.sh3d
```

The wrapper runs the source-built Java oracle first, places its JSON in the
ignored `oracle/java/build/model-parity` scratch directory, and asks this binary
to compare every v1 field. It removes the projection before returning. Floating
point values compare by their decoded IEEE-754 `f32` bits. IDs generated while
loading old XML are matched by their corresponding traversal position, but
explicit source IDs and all references remain exact.

The v1 schema intentionally does not cover every persisted field. A passing
result proves parity only for the schema documented in `oracle/java/README.md`;
the XML round-trip and content gates cover additional state.
