# Unreal Live 3D Viewport and External Asset Import

Status: ready-for-agent

## Problem Statement

Home designers need the Live 3D Viewport to remain responsive while they edit a Home Model. The current Unreal integration already renders a scene in a separate embedded process and can retain unchanged object groups, but ordinary interaction still depends on broad scene projection, content hashing, file publication, polling, and runtime mesh reconstruction. Transform, selection, material, light, and environment changes can therefore do more work than the visible edit requires.

Users also need a clear way to find housing-related models and textures in Fab, import downloaded assets into the Furniture Catalog and Textures Catalog, preserve those assets when sharing a home, and review available licence information without giving imported content permission to execute code.

The Live 3D Viewport must provide hardware ray-traced presentation on the agreed Windows hardware baseline without making editing availability depend on Unreal startup or process health. It must minimize Full Scene Rebuilds, preserve a responsive fallback, and keep the Home Model authoritative.

## Solution

Use the separately packaged and embedded Unreal process as the primary Windows Live 3D Viewport. Keep the host authoritative for the Home Model, camera, hit-testing, selection, and editing. Keep wgpu synchronized but idle as a warm fallback, display it immediately during startup or failure, and switch to Unreal only after Unreal reports a Converged Viewport.

Replace live manifest polling with a versioned named-pipe control channel and memory-mapped payloads for large geometry and texture data. Retain complete file snapshots for startup, diagnostics, crash recovery, and protocol fallback. Represent the live scene as stable Scene Objects with local geometry, independently mutable state, and references to content-addressed Visual Assets. Apply State Updates without replacing geometry, and replace only affected object meshes for Geometry Updates.

Use runtime-built Unreal static meshes as the primary geometry representation. Furniture uses movable components so transform changes do not rebuild meshes or ray-tracing acceleration structures. Architecture remains static unless a Geometry Update replaces its affected mesh. Repeated furniture may use instancing only when geometry and material sets are identical.

Use Interactive Quality during continuous input and pending Scene Updates. Use Settled Quality after 250 ms without input and only when the viewport has converged. Settled Quality uses hardware ray-traced Lumen Hit Lighting. The editable runtime geometry limitation for secondary-bounce Lumen lighting is accepted. Rendering must maintain at least 720 internal vertical pixels while the panel is visible.

Add a **Get assets from Fab** action that opens Fab in the system browser. The user downloads an asset and then uses an explicit import action and file picker. Accept data-only GLB/glTF static furniture and PBR image files. Add furniture to the Furniture Catalog, add usable base-color or albedo images to the Textures Catalog, and retain technical maps with the furniture without exposing them as ordinary catalog textures.

Embed imported assets in portable homes. Store available Asset Provenance in an Asset Licence Manifest. Run Asset Licence Review before sharing and on a recipient's first open. Remember accept or decline decisions locally per exact asset and licence identity. Quarantine declined assets behind placeholders until the user revisits and accepts them. Show placeholders for UE-only assets in the wgpu fallback.

## User Stories

1. As a Windows home designer, I want Unreal to be the primary Live 3D Viewport, so that I can see a high-fidelity hardware ray-traced presentation while I edit.
2. As a home designer, I want the Home Model to remain authoritative, so that rendering cannot create conflicting edits.
3. As a home designer, I want the Live 3D Viewport to remain interactive at 60 FPS during navigation, so that camera movement feels direct.
4. As a home designer, I want camera changes to appear within 100 ms p95, so that navigation does not feel delayed.
5. As a home designer, I want furniture transforms to appear within 100 ms p95, so that moving and rotating furniture feels continuous.
6. As a home designer, I want visibility changes to appear within 100 ms p95, so that hiding and showing objects feels immediate.
7. As a home designer, I want selection changes to appear within 100 ms p95, so that the highlighted object always matches my selection.
8. As a home designer, I want hover changes to appear without rebuilding geometry, so that pointer movement does not make the viewport stutter.
9. As a home designer, I want changes to already-loaded material parameters to appear within 100 ms p95, so that color and finish editing feels immediate.
10. As a home designer, I want individual light changes to appear within 100 ms p95, so that lighting controls feel live.
11. As a home designer, I want environment setting changes to appear within 100 ms p95 when they do not require new assets, so that scene tuning feels responsive.
12. As a home designer, I want affected geometry to update within 250 ms p95, so that structural edits remain understandable.
13. As a home designer, I want new furniture and removed furniture to appear within the Geometry Update budget, so that the Live 3D Viewport follows catalog actions promptly.
14. As a home designer, I want wall, room, opening, and topology changes to update only affected Scene Objects, so that unrelated parts of the home remain stable.
15. As a home designer, I want superseded Geometry Updates discarded, so that the viewport catches up to my latest edit instead of replaying stale states.
16. As a home designer, I want the last complete geometry to remain visible while newer geometry is prepared, so that I never see a partially constructed mesh.
17. As a home designer, I accept short mixed-generation states during active editing, so that ready objects can update without waiting for slower objects.
18. As a home designer, I want every mixed-generation state resolved within 250 ms and never left after settling, so that temporary inconsistencies do not become permanent.
19. As a home designer, I want a Converged Viewport after editing settles, so that all displayed Scene Objects represent the latest Model Generation.
20. As a home designer, I want Interactive Quality during continuous input, so that rendering work does not block editing.
21. As a home designer, I want Settled Quality restored automatically, so that I do not need to manage quality modes manually.
22. As a home designer, I want Settled Quality restored only after 250 ms without input and after convergence, so that quality does not oscillate while the scene catches up.
23. As a home designer, I want hardware ray-traced Lumen Hit Lighting in Settled Quality, so that the final live presentation uses the agreed ray-traced mode.
24. As a home designer, I want the visible viewport to render at no less than 720 internal vertical pixels, so that adaptive quality never becomes excessively blurry.
25. As a home designer using a small panel, I want Unreal to render at least 720 internal vertical pixels and downsample, so that the quality floor remains consistent.
26. As a home designer, I want hidden or minimized 3D panels to suspend rendering, so that the quality floor does not waste GPU work when no image is visible.
27. As a home designer, I accept limited secondary-bounce GI on editable runtime geometry, so that the viewport can meet live update targets.
28. As a home designer, I want shader-family changes to complete within 250 ms p95, so that opaque, masked, translucent, sidedness, and shadow-policy changes remain bounded.
29. As a home designer, I want shader families precompiled, so that changing a material never starts runtime shader compilation.
30. As a home designer, I want previously loaded textures to switch as State Updates, so that repeated texture choices feel immediate.
31. As a home designer, I want loading a new texture treated as a Geometry Update, so that its additional asset work has a clear latency budget.
32. As a home designer, I want repeated identical furniture to share Visual Assets when safe, so that large furnished homes use GPU memory efficiently.
33. As a home designer, I want per-object editable state to remain independent even when Visual Assets are shared, so that changing one object does not change its peers.
34. As a home designer, I want live assets pinned in GPU memory, so that visible objects cannot be evicted.
35. As a home designer, I want unused assets evicted by a bounded LRU policy, so that long editing sessions do not exhaust GPU memory.
36. As a home designer, I want evicted source assets retained in the session disk cache, so that reuse does not require a new Home Model export.
37. As a Windows user, I want wgpu displayed immediately while Unreal starts, so that the 3D panel is never blank.
38. As a Windows user, I want the application to switch to Unreal only after it has converged, so that the handoff never shows an incomplete Unreal scene.
39. As a Windows user, I want the application to return to wgpu within 500 ms after an Unreal crash or hang, so that I can keep editing.
40. As a Windows user, I want Unreal restarted in the background after failure, so that high-fidelity rendering can recover automatically.
41. As a Windows user, I want the application to switch back to Unreal only after recovery and convergence, so that a restarted renderer cannot expose partial state.
42. As a non-Windows user, I want wgpu to remain the normal Live 3D Viewport, so that the application still works on unsupported Unreal embedding platforms.
43. As a home designer, I want the fallback camera to match Unreal, so that switching renderers does not move my viewpoint.
44. As a home designer, I want the host to own embedded camera navigation, so that one camera authority prevents jitter.
45. As a home designer, I want the host to own 3D hit-testing, so that object selection uses the same stable Home Model identities in both renderers.
46. As a home designer, I want Unreal to receive selected and hovered Scene Object identities as State Updates, so that highlights do not change geometry.
47. As a home designer, I want photo and video output to remain unchanged, so that this viewport project does not alter existing export behavior.
48. As a home designer, I want a Get assets from Fab link, so that I can discover housing-related furniture and textures.
49. As a home designer, I want Fab to open in my normal web browser, so that I use Fab's supported authentication and download flow.
50. As a home designer, I want an explicit import button and file picker after download, so that the application does not scan private folders.
51. As a home designer, I want downloaded GLB and glTF static furniture imported into the Furniture Catalog, so that I can reuse it in Home Models.
52. As a home designer, I want standalone PBR image files imported into the Textures Catalog, so that I can apply them to furniture and home surfaces.
53. As a home designer, I want base-color and albedo images embedded in a furniture model added to the Textures Catalog, so that useful surface images can be reused.
54. As a home designer, I want normal, roughness, metallic, opacity, emissive, and occlusion maps hidden from ordinary catalog texture choices, so that technical data is not mistaken for a surface image.
55. As a home designer, I want technical maps preserved with imported furniture, so that its PBR appearance remains intact.
56. As a security-conscious user, I want imported content limited to static meshes, PBR materials, and textures, so that an asset cannot execute code.
57. As a security-conscious user, I want Blueprints, scripts, executables, plugins, skeletal content, and arbitrary Unreal packages rejected, so that imported content remains data-only.
58. As a user without Unreal Editor, I want neutral files to import directly, so that `.uasset` conversion is not required.
59. As a user, I want available source and licence information stored as Asset Provenance, so that I can revisit where an imported asset came from.
60. As a user, I want import to remain possible when source information is unavailable, so that missing metadata does not block legitimate local assets.
61. As a sender, I want imported Visual Assets embedded in a portable home, so that recipients can see the intended design without manually locating every file.
62. As a sender, I want Asset Licence Review before sharing, so that I see which imported assets and source links will travel with the home.
63. As a sender, I want to open each available licence link during review, so that I can inspect its terms.
64. As a sender, I want to accept an asset and move to the next item, so that I can review assets individually.
65. As a sender, I want an explicit accept-all action, so that I can complete review efficiently when I have already checked the listed terms.
66. As a recipient, I want Asset Licence Review on first open, so that embedded third-party assets are not silently trusted.
67. As a recipient, I want each available asset source link shown during review, so that I can read its licence.
68. As a recipient, I want my review choices remembered locally, so that I am not prompted each time I reopen a home.
69. As a recipient, I want the same exact asset and licence recognized across homes, so that I do not repeat an identical decision.
70. As a recipient, I want a changed asset or licence to require a new decision, so that an old acceptance cannot authorize different content.
71. As a recipient, I want closing Asset Licence Review to leave unaccepted assets quarantined, so that dismissal cannot imply consent.
72. As a recipient, I want a declined asset replaced with a clear placeholder, so that the home remains usable without displaying that content.
73. As a recipient, I want quarantined content excluded from catalogs and rendering, so that declined content is not decoded or used indirectly.
74. As a recipient, I want to reopen Asset Licence Review later, so that I can change a previous decline.
75. As a recipient, I want accepting a quarantined asset to replace its placeholder, so that approval has an immediate visible result.
76. As a recipient, I want declining a previously accepted asset to restore the placeholder, so that I can revoke my local choice.
77. As a recipient, I want my local decision excluded from the sender's shared file, so that one user's choice does not become another user's consent.
78. As a user with a UE-only asset, I want Unreal to display the asset when permitted, so that its intended renderer remains available.
79. As a user with a UE-only asset, I want wgpu to display a placeholder, so that the fallback honors the recorded restriction.
80. As a maintainer, I want scene protocol versions negotiated explicitly, so that incompatible host and viewer versions fail clearly.
81. As a maintainer, I want complete snapshots retained for startup and recovery, so that the viewer can recover when it misses a delta generation.
82. As a maintainer, I want Scene Updates to be idempotent and generation-aware, so that retries cannot corrupt the live scene.
83. As a maintainer, I want renderer acknowledgements to identify the applied Model Generation, so that convergence can be measured.
84. As a maintainer, I want diagnostics for applied, retained, rebuilt, pending, and lagging Scene Objects, so that performance regressions can be located.
85. As a maintainer, I want latency and frame telemetry exposed by update class, so that the stated p95 budgets can be enforced.
86. As a maintainer, I want missing ownership to be reported rather than silently forcing routine Full Scene Rebuilds, so that coarse scene grouping cannot hide.
87. As a maintainer, I want cache use and eviction visible in diagnostics, so that GPU memory behavior can be investigated.
88. As a maintainer, I want bridge and viewer failures surfaced explicitly, so that fallback does not hide recurring renderer faults.

## Implementation Decisions

- The work must follow the decisions recorded in **Use Unreal for the Live 3D Viewport**, **Stream Incremental Scene Object Updates**, and **Import Fab Assets Through Neutral Files**.
- Unreal is the primary Live 3D Viewport on Windows only. It remains a separately packaged process whose native window is embedded in the application.
- The host owns the Home Model and every editing command. Unreal is a presentation engine and does not become a second editor.
- The host owns camera state in embedded mode. It streams camera updates to Unreal at display rate. Unreal-to-host camera feedback remains limited to standalone or diagnostic use.
- The host owns 3D hit-testing, selection, hover, and drag logic. Unreal receives stable Scene Object identities and renders highlight state without changing mesh content.
- wgpu remains available on all platforms. On Windows it is a warm fallback: its scene resources remain synchronized while its render loop is inactive whenever Unreal is healthy.
- Startup displays wgpu immediately. Handoff to Unreal occurs only when Unreal reports that it has applied the latest requested Model Generation.
- An Unreal crash, hang, protocol failure, or embedding failure triggers wgpu within 500 ms. Unreal restarts in the background and may reclaim the viewport only after convergence.
- Existing photo, video, print, and non-interactive raster output behavior remains unchanged.
- The target baseline is an RTX 3060-class or better Windows GPU with hardware ray tracing enabled.
- The target loaded-home scale is 1,000 Scene Objects and 5 million visible triangles. Larger homes may degrade gracefully but must not corrupt state or fail silently.
- Navigation must sustain 60 FPS on the baseline under the target scene scale.
- State Updates must become visible within 100 ms p95 on the baseline. They include camera, object transform, visibility, selection, hover, already-loaded material parameters and textures, individual light parameters, and environment scalar settings.
- Geometry Updates must become visible within 250 ms p95 on the baseline. They include add/remove, wall and room topology, mesh replacement, shader-family changes, and first load of a texture asset.
- Shader-family changes include opaque, masked, and translucent mode; one-sided and two-sided mode; and shadow-policy changes. They use precompiled master material families and must not compile shaders at runtime.
- Superseded Geometry Updates are coalesced to the newest requested Model Generation. Work that completes for an obsolete generation is discarded.
- Unreal may apply ready Scene Objects independently. During active interaction, related objects may temporarily represent different Model Generations for no more than 250 ms. Settled Quality is forbidden until all required objects converge.
- The live bridge uses a versioned Windows named-pipe control channel.
- Large immutable geometry and texture payloads use versioned memory-mapped storage referenced by bridge messages.
- Complete versioned file snapshots remain available for initial synchronization, diagnostics, viewer restart, missed-generation recovery, and fallback when the live channel is unavailable.
- The protocol distinguishes snapshot, create object, delete object, State Update, Geometry Update, asset publish, asset release, acknowledgement, convergence, health, and recovery requests.
- Every message carries protocol version, session identity, Model Generation, message sequence, and stable Scene Object or Visual Asset identity where applicable.
- Repeated and retried messages must be idempotent. The receiver rejects stale generations and requests a complete snapshot when the required base generation is unavailable.
- Every scene-producing path must publish stable ownership. Missing ownership is a diagnostic error and may use a compatibility fallback, but routine edits must not silently collapse into one whole-scene object.
- Scene Object geometry is expressed in local coordinates. Transform, visibility, selection, and material parameter state are transmitted separately.
- Visual Assets are content-addressed so identical geometry and texture content can be reused across Scene Objects and generations.
- Unreal uses runtime-built static meshes as the default representation for architecture and furniture.
- Furniture components are movable. Transform changes update the component transform and must not rebuild mesh buffers or ray-tracing acceleration geometry.
- Architecture components remain static until their Geometry Update prepares a replacement mesh.
- Genuine geometry replacement prepares a new runtime mesh and swaps it into the affected Scene Object. Unrelated objects and environment resources remain registered.
- Instanced static mesh representations may be used for repeated catalog furniture only when geometry and the complete material family are identical. Per-object editable state must remain independent.
- Dynamic mesh components, procedural mesh components, and a custom render proxy are not the default. A custom proxy is permitted only after profiling proves runtime static-mesh replacement cannot meet the stated budget.
- Runtime-built geometry must participate in hardware ray tracing in all relevant quality states, independently of whether full Settled Quality is currently active.
- Settled Quality uses hardware ray-traced Lumen Hit Lighting, not the Unreal Path Tracer.
- Runtime editable geometry is not required to have Lumen Surface Cache cards, runtime mesh distance fields, or Nanite data. Limited secondary-bounce GI is an accepted consequence.
- Interactive Quality begins immediately when navigation or editing input begins, or while a newer required Model Generation is pending.
- Settled Quality begins only after 250 ms without navigation or editing input and after the Unreal viewport converges.
- Adaptive quality may reduce expensive ray counts, shadows, and internal resolution during interaction, but internal vertical resolution must never fall below 720 pixels while the panel is visible.
- If the visible panel is less than 720 physical pixels tall, Unreal renders at a minimum internal height of 720 pixels with the panel aspect ratio and downsamples.
- Rendering is suspended when the viewport is hidden or minimized.
- Live Visual Assets are pinned in the GPU cache.
- Unused GPU assets use LRU eviction. Bridge-owned GPU assets are limited to 35 percent of dedicated VRAM or 4 GiB, whichever is lower.
- Compressed source assets remain in a session disk cache so a GPU eviction does not require a new export from the Home Model.
- Material colors, roughness, specular values, opacity values within the same shader family, and already-loaded texture references use dynamic material parameters.
- A Get assets from Fab action opens Fab in the system browser. The application does not embed Fab, call private Fab endpoints, or handle Fab authentication.
- A separate Import downloaded asset action opens a file picker. The application does not watch or scan the user's Downloads folder.
- The Fab-oriented flow accepts GLB/glTF static meshes and supported PBR image files. Existing unrelated import capabilities are not removed.
- Imported content is data-only. Blueprints, scripts, executables, code plugins, skeletal assets, animations, and arbitrary Unreal packages are rejected with an explicit error.
- Uncooked `.uasset` files are not supported by this import flow.
- A static furniture model becomes a Furniture Catalog entry.
- Standalone surface images become Textures Catalog entries.
- Embedded base-color or albedo images from imported furniture also become Textures Catalog entries.
- Normal, roughness, metallic, opacity, emissive, and occlusion maps remain attached to the furniture Visual Asset but do not appear as ordinary Textures Catalog entries.
- Asset Provenance stores source URL, licence identity or label, source metadata, content digest, and any UE-only restriction when this information is available.
- Missing Asset Provenance does not block import. The UI must distinguish unavailable information from an affirmative unrestricted licence.
- Portable homes embed imported Visual Assets and an Asset Licence Manifest.
- The Asset Licence Manifest lists asset identity, content digest, available Asset Provenance, licence identity or version, source links, and UE-only restrictions. It does not carry another user's acceptance decision.
- Asset Licence Review occurs before creating a portable/shared home and on first open by a recipient whose local profile has no decision for the exact asset and licence identity.
- Asset Licence Review supports opening available source or licence links, accepting the current asset and moving to the next, explicitly declining the current asset, and an explicit accept-all action.
- Closing Asset Licence Review leaves every undecided asset declined for use and quarantined until revisited.
- Local decisions are keyed by asset content digest and licence identity or version. The same exact pair is remembered across homes on that local user profile.
- A changed content digest or licence identity requires a new review.
- Declined or undecided embedded assets remain quarantined. They are not decoded into live renderer resources and are not added to the Furniture Catalog or Textures Catalog.
- Quarantined Scene Objects render a clear placeholder in the plan and in both 3D renderers.
- The user can reopen Asset Licence Review and change an accepted asset to declined or a declined asset to accepted. The visible asset or placeholder updates accordingly.
- Assets identified as UE-only render in Unreal but use placeholders in wgpu. This applies during startup, fallback, and non-Windows use.
- Import, archive, manifest, and bridge parsing must reject malformed lengths, invalid references, unsupported resource types, unsafe paths, and resource exhaustion with explicit user-visible errors. No imported payload may execute code.
- Existing renderer diagnostics are extended rather than replaced. They report current and desired generation, convergence, State Update and Geometry Update latency, rebuilt and retained Scene Objects, bridge transport health, fallback reason, quality state, internal resolution, frame telemetry, cache use, and eviction.

## Testing Decisions

- Good tests assert externally visible behavior through public workflows and protocol contracts. They must not assert private worker structure, internal collection choice, thread names, exact file layout, Unreal component allocation order, or other replaceable implementation details.
- The primary automated seam is the application workflow layer with a fake Unreal peer implementing the versioned bridge. It drives Home Model mutations, viewport actions, imports, save/open flows, and local licence decisions.
- The fake peer records messages, publishes acknowledgements and health, simulates missed generations and restarts, and controls convergence. Tests assert user-visible state and protocol outcomes rather than private serializer helpers.
- The second seam is a packaged-Unreal acceptance and performance suite on the RTX 3060-class baseline. It covers behaviors that cannot be proved by a fake peer: native embedding, actual runtime mesh swaps, ray-tracing participation, Lumen mode, frame rate, internal resolution, and measured p95 latency.
- Existing incremental scene export tests are prior art for retained objects, changed objects, deletion, environment revisions, light revisions, and missed-base recovery.
- Existing Unreal viewport tests are prior art for scene-export coalescing, camera queueing, bridge recovery, payload cleanup, and complete-snapshot requests.
- Existing raster ownership tests are prior art for stable per-object grouping.
- Existing furniture and texture import controller tests are prior art for catalog import workflows and archive persistence.
- Existing ignored real-home timing and packaged-viewer smoke tests are prior art for the hardware acceptance suite and should be converted into repeatable fixtures where licensing permits.
- Automated protocol tests cover initial snapshot, protocol negotiation, unsupported versions, create, delete, State Update, Geometry Update, asset publish, asset reuse, asset release, acknowledgement, stale generation rejection, duplicate message idempotence, and recovery snapshot requests.
- Automated tests verify that a camera, transform, visibility, hover, selection, light parameter, environment scalar, material parameter, or cached texture change emits no geometry payload.
- Automated tests verify that one furniture transform changes only that Scene Object state and preserves its Visual Asset identity.
- Automated tests verify that a shader-family change is classified as a Geometry Update and references a precompiled family.
- Automated tests verify that adding, removing, or changing one Scene Object does not republish unrelated object geometry.
- Automated tests verify that repeated identical furniture can share Visual Assets while retaining independent transforms, visibility, selection, and material state.
- Automated tests verify that superseded Geometry Updates are coalesced and that obsolete completions never replace the newest requested state.
- Automated tests simulate independently applied dependent objects and verify that the application does not enter Settled Quality until all required objects reach the newest Model Generation.
- Automated tests verify that a mixed-generation state exceeding 250 ms is diagnosed and keeps the viewport in Interactive Quality.
- Automated tests verify that a missed base generation requests one complete snapshot and does not loop on repeated requests.
- Automated tests verify that startup shows wgpu, Unreal handoff waits for convergence, Unreal failure returns to wgpu, camera state remains stable, and recovered Unreal waits for convergence.
- Automated tests verify that UE-only assets use placeholders whenever wgpu is visible.
- Automated tests verify live cache pinning, bounded unused-asset eviction, content-addressed reuse, and session disk-cache reload after GPU eviction.
- Automated tests verify that hidden or minimized viewports suspend render requests.
- Automated tests verify the Get assets from Fab action opens the configured Fab URL in the system browser and does not perform a direct download.
- Automated tests verify the import action requires explicit file selection and does not inspect the Downloads folder.
- Automated tests verify GLB/glTF furniture enters the Furniture Catalog and supported standalone images enter the Textures Catalog.
- Automated tests verify embedded base-color or albedo images enter the Textures Catalog while technical maps remain attached and hidden.
- Automated tests verify unsupported executable, script, Blueprint, plugin, skeletal, animation, and Unreal package payloads fail explicitly and leave catalogs unchanged.
- Automated tests verify malformed archives, unsafe paths, invalid resource references, unsupported image data, and excessive resource declarations fail without partial catalog entries.
- Automated tests verify imported assets round-trip through portable-home save and open with unchanged content digests and Asset Licence Manifest entries.
- Automated tests verify available Asset Provenance is preserved and missing provenance does not become an unrestricted licence claim.
- Automated tests verify sender review occurs before portable sharing.
- Automated tests verify recipient review occurs only when the local profile lacks a decision for the exact asset and licence identity.
- Automated tests verify accept-and-next, explicit decline, accept-all, and closing the dialog.
- Automated tests verify closing review quarantines undecided assets.
- Automated tests verify declined assets are not decoded, rendered, or added to catalogs and instead display placeholders.
- Automated tests verify a local decision is reused for the exact asset and licence across homes, while changed content or licence triggers review again.
- Automated tests verify review decisions are absent from the shared home and remain local to the recipient profile.
- Automated tests verify revisiting a decline activates the asset and revisiting an acceptance restores the placeholder.
- Packaged-Unreal tests measure 60 FPS navigation at the target scene scale and quality state.
- Packaged-Unreal tests measure p95 State Update latency at or below 100 ms for each State Update class.
- Packaged-Unreal tests measure p95 Geometry Update latency at or below 250 ms for representative furniture, wall, room, opening, and shader-family changes.
- Packaged-Unreal tests verify runtime furniture transforms do not replace the static mesh or rebuild its ray-tracing acceleration geometry.
- Packaged-Unreal tests verify geometry replacement affects only named Scene Objects and keeps unrelated environment, lights, textures, and meshes alive.
- Packaged-Unreal tests verify Settled Quality reports hardware ray tracing, Lumen Hit Lighting, and an internal vertical resolution of at least 720 pixels.
- Packaged-Unreal tests verify a visible panel shorter than 720 physical pixels still renders at the minimum internal height.
- Performance acceptance reports scene size, GPU, driver, quality state, sample count, p50, p95, and peak values so results are reproducible.

## Out of Scope

- Embedding Unreal on macOS or Linux.
- Replacing wgpu on unsupported platforms.
- Hosting Unreal Engine inside the Rust process.
- Making Unreal a second Home Model editor.
- Unreal-owned object picking or embedded camera authority.
- Changing saved photo, video, print, or existing offline render behavior.
- Using Unreal Path Tracer in the Live 3D Viewport.
- Adding a new Unreal Path Tracer photo or video export.
- Guaranteeing accurate multi-bounce Lumen GI for runtime-built editable geometry.
- Runtime generation of Nanite data, mesh distance fields, or Lumen Surface Cache cards.
- Requiring every topology change to complete within 100 ms.
- Displaying every intermediate Geometry Update in order.
- Atomic application of every dependent Scene Object during active interaction.
- Adopting a custom GPU-buffer render proxy before profiling proves it necessary.
- Implementing an in-app Fab browser, Fab authentication client, or unsupported Fab API client.
- Automatically downloading Fab assets.
- Watching or scanning the user's Downloads folder.
- Importing uncooked `.uasset` files.
- Importing Blueprints, scripts, executables, plugins, skeletal meshes, or animations through the Fab-oriented flow.
- Bundling Epic, Fab, Marketplace, or Megascans source assets with the GPL application.
- Shipping a separately licensed cooked Unreal content marketplace.
- Syncing Asset Licence Review decisions through an online account.
- Making a legal determination that a particular asset may be redistributed.
- Removing existing non-Fab import formats or unrelated catalog features.

## Further Notes

- The current codebase already has a renderer-neutral scene graph, stable source identities, per-object raster ownership groups, asynchronous export and bridge workers, complete snapshots, incremental file deltas, renderer acknowledgements, Unreal process supervision, Windows embedding, and wgpu rendering. The implementation should evolve these seams rather than create a parallel scene model.
- The current scene projection bakes world-space positions and selection color into triangle data. Local geometry, separate transforms, and state-based highlights are the highest-value changes for avoiding unnecessary geometry work.
- Unreal 5.8 packaged runtime mesh builds can participate in hardware ray tracing but cannot generate the editor-cooked Nanite, mesh distance field, or Lumen card data used by cooked assets. This is why the specification selects runtime static meshes plus Hit Lighting and explicitly accepts the secondary-bounce limitation.
- Fab browsing and authentication are supported through Epic's editor tooling, not a packaged third-party application API. The external-browser and explicit-neutral-file import flow is intentional.
- Epic and Fab licensing constraints require legal review before release. The Asset Licence Manifest and review workflow provide product controls and traceability; they are not legal advice and do not grant rights that the user does not have.
- Performance acceptance must use representative licensed or project-owned fixtures. Third-party source assets must not be committed only to make benchmark fixtures convenient.
- The feature is ready for implementation planning under the `ready-for-agent` triage state.
