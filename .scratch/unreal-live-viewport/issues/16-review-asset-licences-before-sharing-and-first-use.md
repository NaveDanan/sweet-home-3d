# 16: Review asset licences before sharing and first use

**What to build:** Give senders and recipients a clear Asset Licence Review for embedded imports, with available source links and remembered local decisions for exact asset and licence identities.

**Blocked by:** 15: Persist Asset Provenance and the Asset Licence Manifest.

**Status:** resolved

- [x] Creating a portable or shared home starts Asset Licence Review for embedded imports before the share operation completes.
- [x] Opening a received home starts review when the local profile has no decision for the exact asset content digest and licence identity.
- [x] Each review item shows the asset identity, preview or placeholder, available source and licence links, and an explicit unknown state when metadata is unavailable.
- [x] The user can open an available link, accept the current asset and continue, explicitly decline it, or use an explicit accept-all action.
- [x] Closing or dismissing review does not imply acceptance and leaves every undecided asset unavailable for use.
- [x] Decisions are stored only in the local user profile and are reused for the exact asset and licence identity across homes.
- [x] Changed asset content or changed licence identity requires a new review.
- [x] Workflow tests cover sender review, recipient first open, accept-and-next, decline, accept-all, dismissal, remembered decisions, and re-review after change.

## Answer

The application now has an Asset Licence Review workflow keyed by the exact SHA-256 asset digest and licence label/version/link identity. Portable saves with embedded imports pause at the sender review gate and resume only after every item is accepted; declining or dismissing cancels that pending portable save. Opening a received portable home starts recipient review only for exact pairs without a local decision.

The review dialog presents asset identity, digest, an embedded-preview placeholder, available source and licence links, UE-only warnings, and explicit partial or unknown provenance. It supports accept-and-next, decline, accept-all, link opening, and dismissal without implicit acceptance.

Accept and decline decisions are atomically stored in the local preferences profile, never in the shared manifest, and are reused across homes only for the same content/licence pair. The app retains validated manifests across background open and portable re-save. Focused review and manifest tests, the 35-test live viewport workflow suite, formatting, and the application binary check pass. The broader app library run has 229 passing tests and one unrelated environment-sensitive Workshop model-installation failure.
