#include "Sh3dRuntimeLumenCards.h"

#include "Components/StaticMeshComponent.h"
#include "Engine/StaticMesh.h"
#include "GameFramework/Actor.h"
#include "HAL/IConsoleManager.h"
#include "Materials/MaterialInterface.h"
#include "MeshCardBuild.h"
#include "MeshCardRepresentation.h"
#include "MeshDescription.h"
#include "PrimitiveSceneProxy.h"
#include "StaticMeshAttributes.h"
#include "StaticMeshResources.h"

namespace
{
bool IsOpaqueOrMasked(const UMaterialInterface* Material)
{
    // Unreal substitutes its opaque default surface material for a null slot.
    if (!Material) { return true; }
    const EBlendMode Blend = Material->GetBlendMode();
    return Blend == BLEND_Opaque || Blend == BLEND_Masked;
}

bool ValidBounds(const FBox& Bounds)
{
    if (!Bounds.IsValid || Bounds.ContainsNaN()) { return false; }
    const FVector Size = Bounds.GetSize();
    if (Size.X < 0.0 || Size.Y < 0.0 || Size.Z < 0.0) { return false; }
    // Planar floors and thin walls are valid capture geometry. A line or point
    // has no surface and cannot contribute to the surface cache.
    return FMath::Max3(Size.X * Size.Y, Size.X * Size.Z, Size.Y * Size.Z) > UE_SMALL_NUMBER;
}

bool ValidCards(const FCardRepresentationData* Data)
{
    return Data && ValidBounds(Data->MeshCardsBuildData.Bounds)
        && !Data->ContainsNaN() && Data->MeshCardsBuildData.CardBuildData.Num() > 0;
}

constexpr int32 MaxRuntimeCards = 32; // Renderer lookup uses a uint32 card mask.

struct FSourceTriangle
{
    FVector3f Points[3];
    FVector3f Normal;
    FBox Bounds = FBox(ForceInit);
};

struct FSurfaceEdge
{
    FVector3f A;
    FVector3f B;

    bool operator==(const FSurfaceEdge& Other) const { return A == Other.A && B == Other.B; }
    friend uint32 GetTypeHash(const FSurfaceEdge& Edge)
    {
        return HashCombine(GetTypeHash(Edge.A), GetTypeHash(Edge.B));
    }
};

bool PositionLess(const FVector3f& A, const FVector3f& B)
{
    return A.X != B.X ? A.X < B.X : A.Y != B.Y ? A.Y < B.Y : A.Z < B.Z;
}

FSurfaceEdge SurfaceEdge(const FVector3f& A, const FVector3f& B)
{
    const auto WeldPosition = [](const FVector3f& P)
    {
        // Imported furniture is normalized before component scale. Quantized
        // local positions would weld distinct thin layers. Match only the exact
        // source positions across duplicated UV/normal seams; canonicalize zero
        // because vector hashing observes its sign bit while equality does not.
        return FVector3f(P.X == 0.0f ? 0.0f : P.X,
            P.Y == 0.0f ? 0.0f : P.Y, P.Z == 0.0f ? 0.0f : P.Z);
    };
    FSurfaceEdge Edge{WeldPosition(A), WeldPosition(B)};
    if (PositionLess(Edge.B, Edge.A)) { Swap(Edge.A, Edge.B); }
    return Edge;
}

int32 FindRoot(TArray<int32>& Parents, int32 Index)
{
    int32 Root = Index;
    while (Parents[Root] != Root) { Root = Parents[Root]; }
    while (Parents[Index] != Index)
    {
        const int32 Next = Parents[Index];
        Parents[Index] = Root;
        Index = Next;
    }
    return Root;
}

struct FSurfacePatch
{
    FBox Bounds = FBox(ForceInit);
    uint8 Direction = 0;
    float ProjectedArea = 0.0f;
};

bool BuildGeometryCards(const UStaticMesh& Mesh, const FMeshDescription& Source,
    FMeshCardsBuildData& Output, Sh3dRuntimeLumenCards::FInstallResult& Result)
{
    const FStaticMeshConstAttributes Attributes(Source);
    const auto Positions = Attributes.GetVertexPositions();
    const auto MaterialNames = Attributes.GetPolygonGroupMaterialSlotNames();
    TArray<FSourceTriangle> Triangles;
    TArray<int32> DirectionTriangles[6];
    FBox SourceBounds(ForceInit);
    for (const FTriangleID Id : Source.Triangles().GetElementIDs())
    {
        const FPolygonGroupID Group = Source.GetTrianglePolygonGroup(Id);
        const FName SlotName = MaterialNames[Group];
        int32 MaterialIndex = Mesh.GetMaterialIndex(SlotName);
        if (MaterialIndex == INDEX_NONE) { MaterialIndex = Mesh.GetMaterialIndexFromImportedMaterialSlotName(SlotName); }
        if (MaterialIndex == INDEX_NONE) { MaterialIndex = Group.GetValue(); }
        if (!Mesh.GetStaticMaterials().IsValidIndex(MaterialIndex)) { continue; }
        const UMaterialInterface* Material = Mesh.GetMaterial(MaterialIndex);
        if (!IsOpaqueOrMasked(Material)) { continue; }
        const TArrayView<const FVertexID> Vertices = Source.GetTriangleVertices(Id);
        if (Vertices.Num() != 3) { continue; }
        FSourceTriangle Triangle;
        for (int32 Corner = 0; Corner < 3; ++Corner)
        {
            Triangle.Points[Corner] = Positions[Vertices[Corner]];
            if (Triangle.Points[Corner].ContainsNaN()) { return false; }
            Triangle.Bounds += FVector(Triangle.Points[Corner]);
        }
        // Match FStaticMeshOperations: Unreal's left-handed mesh convention
        // uses edge2 cross edge1. The surface-cache camera must face the actual
        // rasterized front side rather than an imported shading normal.
        // Compute and normalize in double precision. A finite normalized leaf
        // can become centimetres after placement, so a fixed float-area cutoff
        // cannot distinguish a valid small face from a degenerate triangle.
        const FVector Cross = FVector::CrossProduct(
            FVector(Triangle.Points[2]) - FVector(Triangle.Points[0]),
            FVector(Triangle.Points[1]) - FVector(Triangle.Points[0]));
        const double CrossSquared = Cross.SizeSquared();
        if (Cross.ContainsNaN() || !FMath::IsFinite(CrossSquared)) { return false; }
        if (CrossSquared == 0.0) { continue; }
        Triangle.Normal = FVector3f(Cross / FMath::Sqrt(CrossSquared));
        const FVector3f AbsNormal = Triangle.Normal.GetAbs();
        const int32 Axis = AbsNormal.X >= AbsNormal.Y && AbsNormal.X >= AbsNormal.Z
            ? 0 : AbsNormal.Y >= AbsNormal.Z ? 1 : 2;
        const int32 Direction = Axis * 2 + (Triangle.Normal[Axis] > 0.0f ? 1 : 0);
        const int32 Index = Triangles.Add(Triangle);
        DirectionTriangles[Direction].Add(Index);
        if (Material && Material->IsTwoSided()) { DirectionTriangles[Direction ^ 1].Add(Index); }
        SourceBounds += Triangle.Bounds;
    }
    if (Triangles.Num() == 0 || !ValidBounds(SourceBounds)) { return false; }
    // A stale or unrelated description cannot silently attach misleading cards.
    // Render bounds may include transparent sections or unused vertices, so the
    // opaque source bounds need containment rather than exact equality.
    if (!Output.Bounds.IsInsideOrOn(SourceBounds.Min) || !Output.Bounds.IsInsideOrOn(SourceBounds.Max))
    {
        const FBox TolerantBounds = Output.Bounds.ExpandBy(0.1);
        if (!TolerantBounds.IsInsideOrOn(SourceBounds.Min) || !TolerantBounds.IsInsideOrOn(SourceBounds.Max)) { return false; }
    }

    TArray<FSurfacePatch> Patches;
    for (int32 Direction = 0; Direction < 6; ++Direction)
    {
        const TArray<int32>& Indices = DirectionTriangles[Direction];
        TArray<int32> Parents;
        Parents.SetNumUninitialized(Indices.Num());
        for (int32 Index = 0; Index < Parents.Num(); ++Index) { Parents[Index] = Index; }
        TMap<FSurfaceEdge, int32> EdgeOwners;
        for (int32 LocalIndex = 0; LocalIndex < Indices.Num(); ++LocalIndex)
        {
            const FSourceTriangle& Triangle = Triangles[Indices[LocalIndex]];
            for (int32 EdgeIndex = 0; EdgeIndex < 3; ++EdgeIndex)
            {
                const FSurfaceEdge Edge = SurfaceEdge(Triangle.Points[EdgeIndex], Triangle.Points[(EdgeIndex + 1) % 3]);
                if (const int32* Previous = EdgeOwners.Find(Edge))
                {
                    // Preserve sharp folds and perpendicular surfaces rather
                    // than growing a whole-object capture around an interior.
                    const FSourceTriangle& Other = Triangles[Indices[*Previous]];
                    if (FVector3f::DotProduct(Triangle.Normal, Other.Normal) > 0.95f)
                    {
                        const int32 RootA = FindRoot(Parents, LocalIndex);
                        const int32 RootB = FindRoot(Parents, *Previous);
                        Parents[FMath::Max(RootA, RootB)] = FMath::Min(RootA, RootB);
                    }
                }
                else { EdgeOwners.Add(Edge, LocalIndex); }
            }
        }
        TMap<int32, int32> PatchForRoot;
        for (int32 LocalIndex = 0; LocalIndex < Indices.Num(); ++LocalIndex)
        {
            const int32 Root = FindRoot(Parents, LocalIndex);
            int32* PatchIndex = PatchForRoot.Find(Root);
            if (!PatchIndex)
            {
                const int32 NewIndex = Patches.AddDefaulted();
                Patches[NewIndex].Direction = static_cast<uint8>(Direction);
                PatchIndex = &PatchForRoot.Add(Root, NewIndex);
            }
            Patches[*PatchIndex].Bounds += Triangles[Indices[LocalIndex]].Bounds;
        }
    }
    for (FSurfacePatch& Patch : Patches)
    {
        const FVector Size = Patch.Bounds.GetSize();
        const int32 Axis = Patch.Direction / 2;
        Patch.ProjectedArea = static_cast<float>(Size[(Axis + 1) % 3] * Size[(Axis + 2) % 3]);
    }
    Patches.Sort([](const FSurfacePatch& A, const FSurfacePatch& B)
    {
        if (A.ProjectedArea != B.ProjectedArea) { return A.ProjectedArea > B.ProjectedArea; }
        if (A.Direction != B.Direction) { return A.Direction < B.Direction; }
        const FVector CenterA = A.Bounds.GetCenter();
        const FVector CenterB = B.Bounds.GetCenter();
        return CenterA.X != CenterB.X ? CenterA.X < CenterB.X
            : CenterA.Y != CenterB.Y ? CenterA.Y < CenterB.Y : CenterA.Z < CenterB.Z;
    });
    Result.GeometryPatchCount = Patches.Num();
    Result.bCardBudgetLimited = Patches.Num() > MaxRuntimeCards;
    TArray<int32> Selected;
    uint32 Directions = 0;
    // Retain every represented normal direction even when small detail exceeds
    // the budget. Then spend remaining captures on the largest surface patches.
    for (int32 Index = 0; Index < Patches.Num(); ++Index)
    {
        const uint32 Bit = 1u << Patches[Index].Direction;
        if (!(Directions & Bit)) { Selected.Add(Index); Directions |= Bit; }
    }
    for (int32 Index = 0; Index < Patches.Num() && Selected.Num() < MaxRuntimeCards; ++Index)
    {
        if (!Selected.Contains(Index)) { Selected.Add(Index); }
    }
    // Furniture assets use unit-sized local coordinates and acquire their
    // centimetre dimensions through component scale. A fixed five local-unit
    // margin would become metres and capture beyond opposing furniture faces.
    // Keep the engine-sized margin on architecture, but bound small local
    // meshes to five percent of their greatest half-extent.
    const float DepthMargin = FMath::Min(5.0f,
        0.05f*static_cast<float>(Output.Bounds.GetExtent().GetMax()));
    for (const int32 Index : Selected)
    {
        const FSurfacePatch& Patch = Patches[Index];
        FMeshCardsBuildData PatchCards;
        PatchCards.Bounds = Patch.Bounds;
        MeshCardRepresentation::SetCardsFromBounds(PatchCards);
        FLumenCardBuildData Card = PatchCards.CardBuildData[Patch.Direction];
        // Engine bounds utility puts the far plane exactly on the last surface.
        // Symmetric margin puts a planar surface inside the depth slab, and
        // starts an interior floor capture below the opposing ceiling.
        Card.OBB.Origin = FVector3f(Patch.Bounds.GetCenter());
        Card.OBB.Extent.Z = static_cast<float>(Patch.Bounds.GetExtent()[Patch.Direction/2])+DepthMargin;
        if (Card.OBB.Extent.X <= 0.0f || Card.OBB.Extent.Y <= 0.0f) { continue; }
        Output.CardBuildData.Add(Card);
    }
    Result.bGeometryDerived = true;
    return Output.CardBuildData.Num() > 0 && Output.CardBuildData.Num() <= MaxRuntimeCards;
}

}

namespace Sh3dRuntimeLumenCards
{
const TCHAR* StatusName(EInstallStatus Status)
{
    switch (Status)
    {
    case EInstallStatus::Created: return TEXT("created");
    case EInstallStatus::AlreadyPresent: return TEXT("already_present");
    case EInstallStatus::WrongThread: return TEXT("wrong_thread");
    case EInstallStatus::MissingGeometry: return TEXT("missing_geometry");
    case EInstallStatus::InvalidBounds: return TEXT("invalid_bounds");
    case EInstallStatus::NoOpaqueOrMaskedMaterial: return TEXT("no_opaque_or_masked_material");
    case EInstallStatus::InvalidSourceGeometry: return TEXT("invalid_source_geometry");
    case EInstallStatus::InvalidExistingCards: return TEXT("invalid_existing_cards");
    case EInstallStatus::InvalidGeneratedCards: return TEXT("invalid_generated_cards");
    }
    return TEXT("unknown");
}

static FInstallResult AttachToNewRuntimeMeshInternal(UStaticMesh& Mesh, const FMeshDescription* SourceGeometry)
{
    FInstallResult Result;
    if (!IsInGameThread())
    {
        Result.Status = EInstallStatus::WrongThread;
        return Result;
    }
    FStaticMeshRenderData* RenderData = Mesh.GetRenderData();
    if (!RenderData || RenderData->LODResources.Num() == 0
        || RenderData->LODResources[0].GetNumVertices() == 0)
    {
        return Result;
    }
    FStaticMeshLODResources& LOD = RenderData->LODResources[0];
    Result.LocalBounds = RenderData->Bounds.GetBox();
    if (LOD.CardRepresentationData)
    {
        // Proxies retain this pointer. Replacing/deleting it here could leave a
        // render-thread reader dangling; geometry rebuilds must create a new mesh.
        Result.Status = ValidCards(LOD.CardRepresentationData)
            ? EInstallStatus::AlreadyPresent : EInstallStatus::InvalidExistingCards;
        Result.CardCount = LOD.CardRepresentationData->MeshCardsBuildData.CardBuildData.Num();
        Result.DataId = LOD.CardRepresentationData->CardRepresentationDataId.Value;
        return Result;
    }
    if (!ValidBounds(Result.LocalBounds))
    {
        Result.Status = EInstallStatus::InvalidBounds;
        return Result;
    }
    uint64 OpaqueTriangles = 0;
    uint64 TwoSidedTriangles = 0;
    for (const FStaticMeshSection& Section : LOD.Sections)
    {
        const UMaterialInterface* Material = Mesh.GetMaterial(Section.MaterialIndex);
        if (IsOpaqueOrMasked(Material))
        {
            OpaqueTriangles += Section.NumTriangles;
            if (Material && Material->IsTwoSided()) { TwoSidedTriangles += Section.NumTriangles; }
        }
    }
    if (OpaqueTriangles == 0)
    {
        Result.Status = EInstallStatus::NoOpaqueOrMaskedMaterial;
        return Result;
    }
    TUniquePtr<FCardRepresentationData> Cards = MakeUnique<FCardRepresentationData>();
    Cards->MeshCardsBuildData.Bounds = Result.LocalBounds;
    Cards->MeshCardsBuildData.bMostlyTwoSided = TwoSidedTriangles > OpaqueTriangles / 2;
    if (SourceGeometry)
    {
        if (!BuildGeometryCards(Mesh, *SourceGeometry, Cards->MeshCardsBuildData, Result))
        {
            Result.Status = EInstallStatus::InvalidSourceGeometry;
            return Result;
        }
    }
    else { MeshCardRepresentation::SetCardsFromBounds(Cards->MeshCardsBuildData); }
    if (!ValidCards(Cards.Get()))
    {
        Result.Status = EInstallStatus::InvalidGeneratedCards;
        return Result;
    }
    Result.CardCount = Cards->MeshCardsBuildData.CardBuildData.Num();
    Result.DataId = Cards->CardRepresentationDataId.Value;
    // FStaticMeshLODResources::~FStaticMeshLODResources deletes this payload only
    // after the owning static-mesh rendering resources have completed release.
    LOD.CardRepresentationData = Cards.Release();
    Result.Status = EInstallStatus::Created;
    return Result;
}

FInstallResult AttachToNewRuntimeMesh(UStaticMesh& Mesh)
{
    return AttachToNewRuntimeMeshInternal(Mesh, nullptr);
}

FInstallResult AttachToNewRuntimeMesh(UStaticMesh& Mesh, const FMeshDescription& SourceGeometry)
{
    return AttachToNewRuntimeMeshInternal(Mesh, &SourceGeometry);
}

FPrimitiveEligibility InspectComponent(const UStaticMeshComponent& Component)
{
    FPrimitiveEligibility Result;
    if (!IsInGameThread()) { return Result; }
    const UStaticMesh* Mesh = Component.GetStaticMesh();
    if (!Mesh) { return Result; }
    const FStaticMeshRenderData* RenderData = Mesh->GetRenderData();
    if (!RenderData || RenderData->LODResources.Num() == 0) { return Result; }
    const FStaticMeshLODResources& LOD = RenderData->LODResources[0];
    Result.bHasCards = ValidCards(LOD.CardRepresentationData);
    if (LOD.CardRepresentationData)
    {
        Result.CardCount = LOD.CardRepresentationData->MeshCardsBuildData.CardBuildData.Num();
    }
    Result.bMeshSupportsRayTracing = Mesh->bSupportRayTracing;
    for (const FStaticMeshSection& Section : LOD.Sections)
    {
        if (Section.NumTriangles > 0 && IsOpaqueOrMasked(Component.GetMaterial(Section.MaterialIndex)))
        {
            Result.bOpaqueOrMasked = true;
            break;
        }
    }
    Result.bAffectsDynamicIndirectLighting = Component.bAffectDynamicIndirectLighting;
    Result.bVisibleInRayTracing = Component.bVisibleInRayTracing;
    const AActor* Owner = Component.GetOwner();
    const bool bDrawn = Component.GetVisibleFlag() && !Component.bHiddenInGame
        && (!Owner || !Owner->IsHidden());
    Result.bDrawnOrAffectsIndirectWhileHidden = bDrawn
        || (Component.bAffectDynamicIndirectLighting && Component.bAffectIndirectLightingWhileHidden);
    const FVector Size = RenderData->Bounds.GetBox().GetSize() * Component.GetComponentScale().GetAbs();
    const double LargestFaceArea = FMath::Max3(Size.X * Size.Y, Size.X * Size.Z, Size.Y * Size.Z);
    const IConsoleVariable* MinSizeVariable = IConsoleManager::Get().FindConsoleVariable(
        TEXT("r.LumenScene.SurfaceCache.MeshCardsMinSize"));
    const float MinSize = MinSizeVariable ? MinSizeVariable->GetFloat() : 10.0f;
    const double MinArea = FMath::Square(MinSize) * (Component.bEmissiveLightSource ? 0.2 : 1.0);
    Result.bPassesLumenSizeThreshold = LargestFaceArea > MinArea;
    if (const FPrimitiveSceneProxy* Proxy = Component.GetSceneProxy())
    {
        Result.bHasSceneProxy = true;
        Result.bProxyHasCards = ValidCards(Proxy->GetMeshCardRepresentation());
        Result.bProxyVisibleInLumenScene = Proxy->IsVisibleInLumenScene();
    }
    return Result;
}
}
