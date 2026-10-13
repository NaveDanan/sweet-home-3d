# 15: Persist Asset Provenance and the Asset Licence Manifest

**What to build:** Preserve available source and licence information with imported assets and portable homes without blocking import when metadata is unavailable or treating missing metadata as permission.

**Blocked by:** 14: Import catalog textures and PBR maps.

**Status:** resolved

- [x] Imported Visual Assets can store source URL, source metadata, licence identity or label, licence version when available, content digest, and UE-only restriction.
- [x] The importer reads supported metadata sidecars when present and preserves user-supplied source information.
- [x] Missing Asset Provenance remains explicitly unknown and does not become an unrestricted or redistributable claim.
- [x] Portable homes embed imported Visual Assets and an Asset Licence Manifest that references exact asset content and available licence identity.
- [x] A save/open round trip preserves asset bytes, content digests, catalog relationships, technical texture bindings, and available Asset Provenance.
- [x] The portable home does not embed another user's accept or decline decision.
- [x] Invalid or contradictory manifest references fail explicitly and cannot activate the wrong embedded asset.
- [x] Tests cover full, partial, and missing provenance; changed content; changed licence identity; and portable-home round trips.

## Answer

Imported Fab assets now retain a SHA-256 content identity and optional Asset Provenance loaded from adjacent `.asset-provenance.json` sidecars, merged with user-supplied source information. Missing metadata remains an explicit unknown state and never asserts redistribution permission.

Portable `.sh3d` archives may now carry a versioned, decision-free `AssetLicenceManifest.json`. Saving and opening validate safe archive references, exact embedded bytes, unique asset identities, licence evidence, and technical texture relationships. The archive reader exposes the validated manifest alongside the Home Model, while malformed, missing, changed, or contradictory asset references fail explicitly.

Focused `sh3d-io` manifest tests, Fab import workflow tests, formatting, and the `sh3d-app` binary check pass. The full `sh3d-io` library run has 42 passing tests and two pre-existing mutable real-home fixture count failures; all deterministic archive, recovery, XML, and provenance tests pass.
