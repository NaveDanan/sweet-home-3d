# Sweet Home 3D

The desktop application is a Rust workspace with an Unreal Engine viewer. The
original Java application remains beside it as the reference implementation and
the source of some bundled artwork.

## Repository layout

| Path | Purpose |
| --- | --- |
| [`rust/crates/`](rust/crates/) | Application code and shared Rust libraries. |
| [`rust/tools/`](rust/tools/) | Development, acceptance, benchmark, and parity tools. |
| [`rust/assets/`](rust/assets/) | Assets shipped with the Rust application. |
| [`rust/unreal/`](rust/unreal/) | Unreal viewer source and packaging tools. |
| [`rust/oracle/`](rust/oracle/) and [`rust/spec/`](rust/spec/) | Reference tooling and generated parity specifications. |
| [`rust/docs/`](rust/docs/) | Parity status and fixture documentation. |
| [`docs/`](docs/) and [`CONTEXT.md`](CONTEXT.md) | Repository conventions, architecture decisions, and domain terminology. |
| [`.scratch/`](.scratch/) | Local Markdown issue tracker and feature specifications. Keep these files. |
| [`testing-workshop/`](testing-workshop/) | Workshop reference images. |
| [`sweethome3d-code-r9047-trunk/`](sweethome3d-code-r9047-trunk/) | Original Java reference source, libraries, and resources. |

The Rust code uses relative paths into the Java reference tree. Keep its current
location when organizing the repository.

## Build and run

Run from the repository root:

```powershell
cd rust
cargo run -p sh3d-app
cargo test --workspace
```

See [`rust/README.md`](rust/README.md) for the application modules and Unreal
viewer setup.

## Build output and temporary files

Use the default `rust/target/` directory for ordinary Cargo builds. All workspace
crates share it, and Cargo keeps development and release artifacts in separate
subdirectories. Reusing the cache avoids recompiling dependencies for each task.

Folders such as `target-acceptance-regression` and `target-nav-runtime-final`
were task-specific build caches or copies of executables. They are not required
by the workspace. Avoid creating more sibling `target-*` directories. If a check
needs a separate Cargo cache, use `rust/target/isolated/<task>/` and clean it when
the check finishes. Put temporary executable copies in `rust/tmp/<task>/`.

| Local path | Contents |
| --- | --- |
| `rust/target/` | Rebuildable Cargo output, dependency caches, and generated test artifacts. |
| `rust/tmp/<task>/` | Disposable files used by Rust development checks. |
| `tmp/<task>/` | Other temporary working files. |
| `output/<task>/` | Local exports and verification captures to retain for review. |
| `.tools/` | Local tool installations. |

These locations are ignored by Git. Keep source code, required test fixtures,
and shipped assets in their documented source directories. Put findings and
reproduction steps in the issue tracker rather than only in a build directory.

Close applications running from a build directory and wait for builds to finish
before cleaning it. From `rust/`, preview the default cache cleanup with
`cargo clean --dry-run`; use `cargo clean` to remove it. Cargo rebuilds the needed
artifacts on the next build, which will take longer.

The incremental compiler cache in `rust/target/debug/incremental/` can grow large
across repeated builds. When no Cargo or Rust compiler process is running, this
directory can be removed on its own. The application executable and compiled
dependencies remain available; the next compilation recreates the cache and
may take longer. Use `cargo clean --release` to remove an unused release cache.

Keep verification reports and captures needed for future review in `output/`.
Remove disposable task exports, captures, and copied executables after verifying
the implementation. An ignored directory can contain useful local files, so
inspect its contents before deleting it. Keep any executable or packaged Unreal
viewer used by a running application. The small `sh3d-*-jdk-service` and
`sh3d-java-plugin-host` directories are generated runtime helpers, not old tasks.
