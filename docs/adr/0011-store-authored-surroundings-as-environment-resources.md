# Store authored Surroundings as environment resources

Reference reconstruction needs specific shores, vegetation and distant ground that shipped presets do not contain. Extend Surroundings to include validated model placements owned by `HomeEnvironment`, with separately typed content references that the normal archive writer embeds and remaps. The existing model importer and renderers share their geometry and materials through private projection adapters; the editable Home never acquires artificial furniture for distant banks.

This extends the shipped-only content assumption of ADR-0006 while preserving ADR-0004: ordinary Off-Site Home objects remain excluded from every 3D presentation. The Site retains its own ground and measured boundary. Authored resources must be placed beyond that boundary, and the terrain visibility control also governs them. Shipped presets remain unchanged.

The alternative of tagging distant furniture to evade Off-Site filtering was rejected because it would confuse ownership, floor-plan editing, zoom bounds and site exclusion. Placement metadata uses a validated versioned representation, following the finish and explicit vegetation extensions; model locators remain typed content properties so embedded OBJ siblings and textures retain the ordinary portable archive contract.
