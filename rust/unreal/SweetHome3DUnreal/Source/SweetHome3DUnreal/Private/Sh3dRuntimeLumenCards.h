#pragma once

#include "CoreMinimal.h"

class UStaticMesh;
class UStaticMeshComponent;
struct FMeshDescription;

namespace Sh3dRuntimeLumenCards
{
enum class EInstallStatus : uint8
{
    Created,
    AlreadyPresent,
    WrongThread,
    MissingGeometry,
    InvalidBounds,
    NoOpaqueOrMaskedMaterial,
    InvalidSourceGeometry,
    InvalidExistingCards,
    InvalidGeneratedCards
};

struct FInstallResult
{
    EInstallStatus Status = EInstallStatus::MissingGeometry;
    int32 CardCount = 0;
    uint32 DataId = 0;
    FBox LocalBounds = FBox(ForceInit);
    int32 GeometryPatchCount = 0;
    bool bGeometryDerived = false;
    bool bCardBudgetLimited = false;

    bool HasCards() const
    {
        return Status == EInstallStatus::Created || Status == EInstallStatus::AlreadyPresent;
    }
};

const TCHAR* StatusName(EInstallStatus Status);

/**
 * Attach real, bounds-derived Lumen capture cards to a newly built runtime mesh.
 * Call on the game thread after BuildFromMeshDescriptions and before creating
 * any component scene proxy for this mesh. LOD0 takes ownership of the payload;
 * do not delete it separately or replace it while proxies reference the mesh.
 * Existing cards are retained. Purely translucent batches are rejected.
 * Mostly-two-sided capture is inferred from triangle-weighted section materials.
 */
FInstallResult AttachToNewRuntimeMesh(UStaticMesh& Mesh);

/**
 * Capture separated connected surfaces from their signed dominant normal.
 * Source geometry must be the description used to build this mesh. Each patch
 * gets a shallow, bounds-fitted card with margin on both depth planes. Two-sided
 * patches get both capture directions. At most 32 cards fit the renderer lookup
 * mask; large patches have priority, with one card reserved per present direction.
 * Full mesh Bounds and the same pre-registration ownership contract are retained.
 */
FInstallResult AttachToNewRuntimeMesh(UStaticMesh& Mesh, const FMeshDescription& SourceGeometry);

struct FPrimitiveEligibility
{
    int32 CardCount = 0;
    bool bHasCards = false;
    bool bMeshSupportsRayTracing = false;
    bool bOpaqueOrMasked = false;
    bool bAffectsDynamicIndirectLighting = false;
    bool bVisibleInRayTracing = false;
    bool bDrawnOrAffectsIndirectWhileHidden = false;
    bool bPassesLumenSizeThreshold = false;
    bool bHasSceneProxy = false;
    bool bProxyHasCards = false;
    bool bProxyVisibleInLumenScene = false;

    /** Structural inputs, not evidence that GPU atlas pages have been captured. */
    bool HasHardwareLumenInputs() const
    {
        return bHasCards && bMeshSupportsRayTracing && bOpaqueOrMasked
            && bAffectsDynamicIndirectLighting && bVisibleInRayTracing
            && bDrawnOrAffectsIndirectWhileHidden && bPassesLumenSizeThreshold;
    }
};

/** Game-thread inspection; proxy fields also expose actual renderer eligibility. */
FPrimitiveEligibility InspectComponent(const UStaticMeshComponent& Component);
}
