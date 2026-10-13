# 17: Quarantine declined and UE-only assets

**What to build:** Keep a received home usable without activating declined content, let users revisit their choices, and honor UE-only restrictions whenever the wgpu fallback is visible.

**Blocked by:** 11: Hand off through a warm wgpu fallback; 16: Review asset licences before sharing and first use.

**Status:** resolved

- [x] Declined and undecided embedded assets remain quarantined and are not decoded into live renderer resources or added to either catalog.
- [x] Every Scene Object that depends on quarantined content uses a clear, stable placeholder in the plan, Unreal, and wgpu.
- [x] The home remains editable, saveable, and shareable while placeholders are active.
- [x] The user can reopen Asset Licence Review and accept a quarantined asset, replacing all of its placeholders with the real asset.
- [x] The user can decline a previously accepted asset, releasing its live resources and restoring its placeholders.
- [x] Assets identified as UE-only render in Unreal after acceptance but remain placeholders during wgpu startup, fallback, and non-Windows use.
- [x] Local decisions never alter the sender's Asset Licence Manifest or another user's decision.
- [x] Workflow tests prove no decode-before-accept, reversible decisions, placeholder stability, UE-only fallback behavior, and safe save/open.

## Answer

Declined and undecided imports now project to stable licence placeholders before scene decoding. Furniture models, surface and environment textures, and plan background images reject quarantined locators without invoking their content resolvers, so unavailable bytes cannot enter either renderer or a catalog. The same placeholder projection remains editable and survives portable save/open with the original Asset Licence Manifest and embedded source bytes intact.

Asset Licence Review can be reopened from the Workshop menu. Accepting or declining an exact asset/licence identity immediately rebuilds the presentation projection, replacing or restoring all dependent placeholders without modifying manifest evidence. Accepted UE-only models use a separate Unreal projection while wgpu, startup fallback, and non-Unreal platforms retain the placeholder.

Formatting, focused quarantine and save/open tests, all 35 live viewport workflow tests, and `cargo check -p sh3d-app --all-targets` pass. The scene and I/O suites pass apart from six pre-existing assertions tied to mutable local real-home fixtures whose object and archive counts differ from their checked-in expectations.
