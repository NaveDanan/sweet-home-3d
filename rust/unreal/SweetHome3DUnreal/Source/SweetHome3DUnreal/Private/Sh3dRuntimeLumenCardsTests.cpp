#include "Sh3dRuntimeLumenCards.h"

#if WITH_DEV_AUTOMATION_TESTS
#include "Components/StaticMeshComponent.h"
#include "Engine/StaticMesh.h"
#include "Materials/Material.h"
#include "MeshCardBuild.h"
#include "MeshCardRepresentation.h"
#include "MeshDescription.h"
#include "Misc/AutomationTest.h"
#include "StaticMeshAttributes.h"
#include "StaticMeshOperations.h"
#include "StaticMeshResources.h"

namespace
{
UStaticMesh* BuildRuntimeDescription(const FMeshDescription& Description, const TArray<UMaterialInterface*>& Materials)
{
    UStaticMesh* Mesh = NewObject<UStaticMesh>();
    for (int32 Index = 0; Index < Materials.Num(); ++Index)
    {
        Mesh->GetStaticMaterials().Add(FStaticMaterial(Materials[Index],
            FName(*FString::Printf(TEXT("material_%d"), Index))));
    }
    Mesh->bSupportRayTracing = false;
    UStaticMesh::FBuildMeshDescriptionsParams Params;
    Params.bMarkPackageDirty = false;
    Params.bBuildSimpleCollision = false;
    Params.bCommitMeshDescription = false;
    Params.bFastBuild = true;
    const TArray<const FMeshDescription*> Descriptions{&Description};
    return Mesh->BuildFromMeshDescriptions(Descriptions, Params) ? Mesh : nullptr;
}

FPolygonGroupID AddMaterialGroup(FMeshDescription& Description, FStaticMeshAttributes& Attributes, int32 Index)
{
    const FPolygonGroupID Group = Description.CreatePolygonGroup();
    Attributes.GetPolygonGroupMaterialSlotNames()[Group] = FName(*FString::Printf(TEXT("material_%d"), Index));
    return Group;
}

void AppendHorizontalQuad(FMeshDescription& Description, FStaticMeshAttributes& Attributes,
    FPolygonGroupID Group, float Height, float HalfSize, bool bUp = true)
{
    auto Positions = Attributes.GetVertexPositions();
    auto Normals = Attributes.GetVertexInstanceNormals();
    auto Tangents = Attributes.GetVertexInstanceTangents();
    auto Signs = Attributes.GetVertexInstanceBinormalSigns();
    auto UVs = Attributes.GetVertexInstanceUVs();
    UVs.SetNumChannels(1);
    const FVector3f Corners[] = {{-HalfSize,-HalfSize,Height}, {HalfSize,-HalfSize,Height},
        {HalfSize,HalfSize,Height}, {-HalfSize,HalfSize,Height}};
    // Unreal's left-handed mesh normal is edge2 cross edge1. These indices
    // render the upward face with ordinary single-sided surface materials.
    const int32 UpTriangles[][3] = {{0,2,1},{0,3,2}};
    const int32 DownTriangles[][3] = {{0,1,2},{0,2,3}};
    for (int32 Triangle = 0; Triangle < 2; ++Triangle)
    {
        TArray<FVertexInstanceID> Instances;
        for (int32 Corner = 0; Corner < 3; ++Corner)
        {
            // Separate vertices model the duplicated seams in imported OBJ data.
            const FVertexID Vertex = Description.CreateVertex();
            Positions[Vertex] = Corners[bUp ? UpTriangles[Triangle][Corner] : DownTriangles[Triangle][Corner]];
            const FVertexInstanceID Instance = Description.CreateVertexInstance(Vertex);
            Normals[Instance] = FVector3f(0,0,bUp ? 1.0f : -1.0f);
            Tangents[Instance] = FVector3f(1,0,0);
            Signs[Instance] = 1.0f;
            UVs.Set(Instance,0,FVector2f::ZeroVector);
            Instances.Add(Instance);
        }
        Description.CreatePolygon(Group, Instances);
    }
}

bool HasShallowInteriorCapture(const FMeshCardsBuildData& Data, float Height,
    uint8 Direction, float OpposingHeight)
{
    for (const FLumenCardBuildData& Card : Data.CardBuildData)
    {
        if (Card.AxisAlignedDirectionIndex != Direction) { continue; }
        const FVector3f Local = Card.OBB.TransformLocalToCard(FVector3f(0,0,Height));
        const float CameraHeight = (Card.OBB.Origin + Card.OBB.AxisZ * Card.OBB.Extent.Z).Z;
        const bool bStartsInsideRoom = Direction == 5 ? CameraHeight < OpposingHeight : CameraHeight > OpposingHeight;
        if (FMath::Abs(Local.X) <= Card.OBB.Extent.X && FMath::Abs(Local.Y) <= Card.OBB.Extent.Y
            && FMath::Abs(Local.Z) < Card.OBB.Extent.Z - 1.0f
            && Card.OBB.Extent.Z <= 5.01f && bStartsInsideRoom) { return true; }
    }
    return false;
}

UStaticMesh* BuildRuntimeBox(const FBox& Bounds, UMaterialInterface* Material = nullptr)
{
    FMeshDescription Description;
    FStaticMeshAttributes Attributes(Description);
    Attributes.Register();
    auto Positions = Attributes.GetVertexPositions();
    auto Normals = Attributes.GetVertexInstanceNormals();
    auto Tangents = Attributes.GetVertexInstanceTangents();
    auto Signs = Attributes.GetVertexInstanceBinormalSigns();
    auto UVs = Attributes.GetVertexInstanceUVs();
    UVs.SetNumChannels(1);
    const FVector3f Min(Bounds.Min);
    const FVector3f Max(Bounds.Max);
    const FVector3f Corners[] = {
        {Min.X, Min.Y, Min.Z}, {Max.X, Min.Y, Min.Z},
        {Max.X, Max.Y, Min.Z}, {Min.X, Max.Y, Min.Z},
        {Min.X, Min.Y, Max.Z}, {Max.X, Min.Y, Max.Z},
        {Max.X, Max.Y, Max.Z}, {Min.X, Max.Y, Max.Z}};
    TArray<FVertexID> Vertices;
    for (const FVector3f& Corner : Corners)
    {
        FVertexID Vertex = Description.CreateVertex();
        Positions[Vertex] = Corner;
        Vertices.Add(Vertex);
    }
    const int32 Triangles[][3] = {
        {0, 2, 1}, {0, 3, 2}, {4, 5, 6}, {4, 6, 7},
        {0, 1, 5}, {0, 5, 4}, {1, 2, 6}, {1, 6, 5},
        {2, 3, 7}, {2, 7, 6}, {3, 0, 4}, {3, 4, 7}};
    const FPolygonGroupID Group = Description.CreatePolygonGroup();
    const int32 TriangleCount = Min.Z == Max.Z ? 2 : 12;
    for (int32 Index = 0; Index < TriangleCount; ++Index)
    {
        const int32* Triangle = Triangles[Index];
        const FVector3f Normal = FVector3f::CrossProduct(
            Corners[Triangle[1]] - Corners[Triangle[0]],
            Corners[Triangle[2]] - Corners[Triangle[0]]).GetSafeNormal();
        FVector3f Tangent;
        FVector3f Bitangent;
        Normal.FindBestAxisVectors(Tangent, Bitangent);
        TArray<FVertexInstanceID> Instances;
        for (const int32 Corner : {Triangle[0], Triangle[1], Triangle[2]})
        {
            const FVertexInstanceID Instance = Description.CreateVertexInstance(Vertices[Corner]);
            Normals[Instance] = Normal;
            Tangents[Instance] = Tangent;
            Signs[Instance] = 1.0f;
            UVs.Set(Instance, 0, FVector2f::ZeroVector);
            Instances.Add(Instance);
        }
        Description.CreatePolygon(Group, Instances);
    }
    UStaticMesh* Mesh = NewObject<UStaticMesh>();
    Mesh->GetStaticMaterials().Add(FStaticMaterial(Material));
    // These tests validate card payloads and ownership with NullRHI as well as
    // DX12. They do not need to create hardware acceleration structures.
    Mesh->bSupportRayTracing = false;
    UStaticMesh::FBuildMeshDescriptionsParams Params;
    Params.bMarkPackageDirty = false;
    Params.bBuildSimpleCollision = false;
    Params.bCommitMeshDescription = false;
    Params.bFastBuild = true;
    TArray<const FMeshDescription*> Descriptions{&Description};
    return Mesh->BuildFromMeshDescriptions(Descriptions, Params) ? Mesh : nullptr;
}

bool CardsCoverBounds(const FMeshCardsBuildData& Data)
{
    uint32 Directions = 0;
    for (const FLumenCardBuildData& Card : Data.CardBuildData)
    {
        if (Card.AxisAlignedDirectionIndex >= 6 || Card.ContainsNaN()) { return false; }
        Directions |= 1u << Card.AxisAlignedDirectionIndex;
        if (!Card.OBB.AxisZ.Equals(MeshCardRepresentation::GetAxisAlignedDirection(Card.AxisAlignedDirectionIndex), 0.001f))
        {
            return false;
        }
        for (int32 Corner = 0; Corner < 8; ++Corner)
        {
            const FVector3f Point(
                Corner & 1 ? Data.Bounds.Max.X : Data.Bounds.Min.X,
                Corner & 2 ? Data.Bounds.Max.Y : Data.Bounds.Min.Y,
                Corner & 4 ? Data.Bounds.Max.Z : Data.Bounds.Min.Z);
            const FVector3f Local = Card.OBB.TransformLocalToCard(Point).GetAbs();
            if (Local.X > Card.OBB.Extent.X + 0.001f || Local.Y > Card.OBB.Extent.Y + 0.001f
                || Local.Z > Card.OBB.Extent.Z + 0.001f) { return false; }
        }
    }
    return Directions == 63;
}
}

IMPLEMENT_SIMPLE_AUTOMATION_TEST(
    FSh3dRuntimeWallCardsTest,
    "SweetHome3D.LiveViewport.LumenCards.RuntimeWallHasBoundsDerivedCaptureCards",
    EAutomationTestFlags::EditorContext | EAutomationTestFlags::EngineFilter)

bool FSh3dRuntimeWallCardsTest::RunTest(const FString& Parameters)
{
    const FBox Bounds(FVector(-120, -7.5, 0), FVector(120, 7.5, 330));
    UStaticMesh* Mesh = BuildRuntimeBox(Bounds);
    if (!TestNotNull(TEXT("actual runtime wall built"), Mesh)) { return false; }
    FStaticMeshLODResources& LOD = Mesh->GetRenderData()->LODResources[0];
    const uint32 VertexCount = LOD.GetNumVertices();
    TestNull(TEXT("fast build initially lacks cards"), LOD.CardRepresentationData);
    const auto Result = Sh3dRuntimeLumenCards::AttachToNewRuntimeMesh(*Mesh);
    TestTrue(TEXT("card payload attached"), Result.HasCards());
    TestEqual(TEXT("six capture directions"), Result.CardCount, 6);
    TestTrue(TEXT("bounds come from actual runtime mesh"), Result.LocalBounds.Equals(Bounds, 0.001));
    TestEqual(TEXT("card generation leaves draw geometry intact"), LOD.GetNumVertices(), VertexCount);
    if (TestNotNull(TEXT("LOD owns card payload"), LOD.CardRepresentationData))
    {
        TestTrue(TEXT("all actual OBBs cover the source wall"), CardsCoverBounds(LOD.CardRepresentationData->MeshCardsBuildData));
    }
    return true;
}

IMPLEMENT_SIMPLE_AUTOMATION_TEST(
    FSh3dRuntimeFloorCardsTest,
    "SweetHome3D.LiveViewport.LumenCards.PlanarFloorsRemainCapturable",
    EAutomationTestFlags::EditorContext | EAutomationTestFlags::EngineFilter)

bool FSh3dRuntimeFloorCardsTest::RunTest(const FString& Parameters)
{
    const FBox Bounds(FVector(-200, -160, 0), FVector(200, 160, 0));
    UStaticMesh* Mesh = BuildRuntimeBox(Bounds);
    if (!TestNotNull(TEXT("actual planar floor built"), Mesh)) { return false; }
    const auto Result = Sh3dRuntimeLumenCards::AttachToNewRuntimeMesh(*Mesh);
    TestTrue(TEXT("zero thickness does not reject a floor"), Result.HasCards());
    if (TestNotNull(TEXT("floor cards attached"), Mesh->GetRenderData()->LODResources[0].CardRepresentationData))
    {
        const auto& Data = Mesh->GetRenderData()->LODResources[0].CardRepresentationData->MeshCardsBuildData;
        TestTrue(TEXT("flat bounds remain finite and covered"), CardsCoverBounds(Data));
        TestTrue(TEXT("up/down cards have nonzero capture surface"),
            Data.CardBuildData[4].OBB.Extent.X * Data.CardBuildData[4].OBB.Extent.Y > 0.0f
            && Data.CardBuildData[5].OBB.Extent.X * Data.CardBuildData[5].OBB.Extent.Y > 0.0f);
    }
    return true;
}

IMPLEMENT_SIMPLE_AUTOMATION_TEST(
    FSh3dRuntimeCardEligibilityTest,
    "SweetHome3D.LiveViewport.LumenCards.TranslucentAndInvalidGeometryDoNotReceiveCards",
    EAutomationTestFlags::EditorContext | EAutomationTestFlags::EngineFilter)

bool FSh3dRuntimeCardEligibilityTest::RunTest(const FString& Parameters)
{
    UStaticMesh* Empty = NewObject<UStaticMesh>();
    TestFalse(TEXT("unbuilt mesh rejected"), Sh3dRuntimeLumenCards::AttachToNewRuntimeMesh(*Empty).HasCards());
    UMaterial* Glass = NewObject<UMaterial>();
    Glass->BlendMode = BLEND_Translucent;
    UStaticMesh* Mesh = BuildRuntimeBox(FBox(FVector(-50, -5, 0), FVector(50, 5, 250)), Glass);
    if (!TestNotNull(TEXT("glass mesh built"), Mesh)) { return false; }
    const auto GlassResult = Sh3dRuntimeLumenCards::AttachToNewRuntimeMesh(*Mesh);
    TestEqual(TEXT("glass is explicitly ineligible"), GlassResult.Status,
        Sh3dRuntimeLumenCards::EInstallStatus::NoOpaqueOrMaskedMaterial);
    TestNull(TEXT("glass cannot become an opaque cache obstacle"), Mesh->GetRenderData()->LODResources[0].CardRepresentationData);
    Mesh->GetStaticMaterials()[0].MaterialInterface = nullptr;
    Mesh->GetRenderData()->Bounds = FBoxSphereBounds(FBox(FVector::ZeroVector, FVector(100, 0, 0)));
    TestEqual(TEXT("line bounds are rejected"), Sh3dRuntimeLumenCards::AttachToNewRuntimeMesh(*Mesh).Status,
        Sh3dRuntimeLumenCards::EInstallStatus::InvalidBounds);
    return true;
}

IMPLEMENT_SIMPLE_AUTOMATION_TEST(
    FSh3dRuntimeCardLifetimeTest,
    "SweetHome3D.LiveViewport.LumenCards.PayloadIsStableAndOwnedByMeshLOD",
    EAutomationTestFlags::EditorContext | EAutomationTestFlags::EngineFilter)

bool FSh3dRuntimeCardLifetimeTest::RunTest(const FString& Parameters)
{
    UMaterial* TwoSided = NewObject<UMaterial>();
    TwoSided->TwoSided = true;
    UStaticMesh* Mesh = BuildRuntimeBox(FBox(FVector(-50, -20, 0), FVector(50, 20, 100)), TwoSided);
    if (!TestNotNull(TEXT("two-sided runtime mesh built"), Mesh)) { return false; }
    const auto First = Sh3dRuntimeLumenCards::AttachToNewRuntimeMesh(*Mesh);
    FCardRepresentationData* Payload = Mesh->GetRenderData()->LODResources[0].CardRepresentationData;
    const auto Second = Sh3dRuntimeLumenCards::AttachToNewRuntimeMesh(*Mesh);
    TestTrue(TEXT("first install succeeds"), First.HasCards());
    TestEqual(TEXT("second install retains original payload"), Second.Status, Sh3dRuntimeLumenCards::EInstallStatus::AlreadyPresent);
    TestEqual(TEXT("stable payload address"), Mesh->GetRenderData()->LODResources[0].CardRepresentationData, Payload);
    TestEqual(TEXT("stable payload identifier"), First.DataId, Second.DataId);
    if (Payload) { TestTrue(TEXT("two-sided sections preserved"), Payload->MeshCardsBuildData.bMostlyTwoSided); }
    struct FObservedPayload final : FCardRepresentationData
    {
        bool& bDestroyed;
        explicit FObservedPayload(bool& Flag) : bDestroyed(Flag) {}
        ~FObservedPayload() override { bDestroyed = true; }
    };
    bool bPayloadDestroyed = false;
    {
        FStaticMeshLODResources OwnedLOD(false);
        OwnedLOD.CardRepresentationData = new FObservedPayload(bPayloadDestroyed);
    }
    TestTrue(TEXT("engine LOD destructor deletes its owned card payload"), bPayloadDestroyed);
    return true;
}

IMPLEMENT_SIMPLE_AUTOMATION_TEST(
    FSh3dRuntimePrimitiveEligibilityTest,
    "SweetHome3D.LiveViewport.LumenCards.HiddenLightingProxiesRetainHardwareLumenInputs",
    EAutomationTestFlags::EditorContext | EAutomationTestFlags::EngineFilter)

bool FSh3dRuntimePrimitiveEligibilityTest::RunTest(const FString& Parameters)
{
    UStaticMesh* Mesh = BuildRuntimeBox(FBox(FVector(-100, -5, 0), FVector(100, 5, 300)));
    if (!TestNotNull(TEXT("runtime mesh built"), Mesh)) { return false; }
    Sh3dRuntimeLumenCards::AttachToNewRuntimeMesh(*Mesh);
    Mesh->bSupportRayTracing = true;
    UStaticMeshComponent* Component = NewObject<UStaticMeshComponent>();
    Component->SetStaticMesh(Mesh);
    Component->SetAffectDynamicIndirectLighting(true);
    Component->SetVisibleInRayTracing(true);
    auto State = Sh3dRuntimeLumenCards::InspectComponent(*Component);
    TestTrue(TEXT("opaque visible primitive has all structural inputs"), State.HasHardwareLumenInputs());
    TestFalse(TEXT("unregistered component is not claimed to have GPU proxy"), State.bHasSceneProxy);
    Component->SetVisibility(false);
    TestFalse(TEXT("hidden primitive without indirect flag is ineligible"), Sh3dRuntimeLumenCards::InspectComponent(*Component).HasHardwareLumenInputs());
    Component->SetAffectIndirectLightingWhileHidden(true);
    TestTrue(TEXT("hidden lighting wall keeps its indirect contribution"), Sh3dRuntimeLumenCards::InspectComponent(*Component).HasHardwareLumenInputs());
    Component->SetVisibleInRayTracing(false);
    TestFalse(TEXT("ray tracing visibility is necessary"), Sh3dRuntimeLumenCards::InspectComponent(*Component).HasHardwareLumenInputs());
    Component->SetVisibleInRayTracing(true);
    Component->SetAffectDynamicIndirectLighting(false);
    TestFalse(TEXT("dynamic indirect is necessary"), Sh3dRuntimeLumenCards::InspectComponent(*Component).HasHardwareLumenInputs());
    return true;
}

IMPLEMENT_SIMPLE_AUTOMATION_TEST(
    FSh3dRuntimeSeparatedRoomSurfacesTest,
    "SweetHome3D.LiveViewport.LumenCards.GeometryCapturesFloorAndCeilingFromRoomInterior",
    EAutomationTestFlags::EditorContext | EAutomationTestFlags::EngineFilter)

bool FSh3dRuntimeSeparatedRoomSurfacesTest::RunTest(const FString& Parameters)
{
    FMeshDescription Source;
    FStaticMeshAttributes Attributes(Source);
    Attributes.Register();
    const FPolygonGroupID Group = AddMaterialGroup(Source, Attributes, 0);
    AppendHorizontalQuad(Source, Attributes, Group, 0, 200, true);
    AppendHorizontalQuad(Source, Attributes, Group, 330, 200, false);
    UStaticMesh* Mesh = BuildRuntimeDescription(Source, {nullptr});
    UStaticMesh* LegacyMesh = BuildRuntimeDescription(Source, {nullptr});
    if (!TestNotNull(TEXT("room surfaces built"), Mesh) || !TestNotNull(TEXT("comparison room built"), LegacyMesh)) { return false; }
    const auto Result = Sh3dRuntimeLumenCards::AttachToNewRuntimeMesh(*Mesh, Source);
    if (!TestTrue(TEXT("geometry payload attached"), Result.HasCards() && Result.bGeometryDerived)) { return false; }
    const auto& Data = Mesh->GetRenderData()->LODResources[0].CardRepresentationData->MeshCardsBuildData;
    TestTrue(TEXT("full mesh bounds retained for primitive lookup"), Data.Bounds.Equals(Mesh->GetRenderData()->Bounds.GetBox(),0.001));
    TestTrue(TEXT("floor captures upward from inside room before the ceiling"), HasShallowInteriorCapture(Data,0,5,330));
    TestTrue(TEXT("ceiling captures downward from inside room before the floor"), HasShallowInteriorCapture(Data,330,4,0));
    TestEqual(TEXT("duplicated seams weld into two distinct surface patches"), Result.GeometryPatchCount,2);
    TestEqual(TEXT("only the two actual one-sided surface directions consume cards"), Result.CardCount,2);
    Sh3dRuntimeLumenCards::AttachToNewRuntimeMesh(*LegacyMesh);
    const auto& Legacy = LegacyMesh->GetRenderData()->LODResources[0].CardRepresentationData->MeshCardsBuildData;
    TestFalse(TEXT("old bounds captures cannot begin between opposing planes"), HasShallowInteriorCapture(Legacy,0,5,330));
    FCardRepresentationData* Payload = Mesh->GetRenderData()->LODResources[0].CardRepresentationData;
    TestEqual(TEXT("geometry reattachment is idempotent"),
        Sh3dRuntimeLumenCards::AttachToNewRuntimeMesh(*Mesh,Source).Status, Sh3dRuntimeLumenCards::EInstallStatus::AlreadyPresent);
    TestEqual(TEXT("geometry payload is retained rather than replaced"),Mesh->GetRenderData()->LODResources[0].CardRepresentationData,Payload);
    return true;
}

IMPLEMENT_SIMPLE_AUTOMATION_TEST(
    FSh3dRuntimeGeometryMaterialsTest,
    "SweetHome3D.LiveViewport.LumenCards.GeometryExcludesGlassAndCapturesBothFabricSides",
    EAutomationTestFlags::EditorContext | EAutomationTestFlags::EngineFilter)

bool FSh3dRuntimeGeometryMaterialsTest::RunTest(const FString& Parameters)
{
    FMeshDescription Source;
    FStaticMeshAttributes Attributes(Source);
    Attributes.Register();
    const FPolygonGroupID FabricGroup = AddMaterialGroup(Source,Attributes,0);
    const FPolygonGroupID GlassGroup = AddMaterialGroup(Source,Attributes,1);
    AppendHorizontalQuad(Source,Attributes,FabricGroup,0,100,true);
    AppendHorizontalQuad(Source,Attributes,GlassGroup,100,100,true);
    UMaterial* Fabric = NewObject<UMaterial>();
    Fabric->TwoSided = true;
    UMaterial* Glass = NewObject<UMaterial>();
    Glass->BlendMode = BLEND_Translucent;
    UStaticMesh* Mesh = BuildRuntimeDescription(Source,{Fabric,Glass});
    if (!TestNotNull(TEXT("mixed material mesh built"),Mesh)) { return false; }
    const auto Result = Sh3dRuntimeLumenCards::AttachToNewRuntimeMesh(*Mesh,Source);
    if (!TestTrue(TEXT("mixed mesh receives fabric cards"),Result.HasCards())) { return false; }
    const auto& Data = Mesh->GetRenderData()->LODResources[0].CardRepresentationData->MeshCardsBuildData;
    TestEqual(TEXT("one two-sided patch receives its two facing capture directions"),Result.CardCount,2);
    TestTrue(TEXT("fabric front has a shallow capture"),HasShallowInteriorCapture(Data,0,5,100));
    TestTrue(TEXT("fabric back has a shallow capture"),HasShallowInteriorCapture(Data,0,4,-100));
    TestTrue(TEXT("transparent geometry remains in full bounds"),Data.Bounds.Max.Z > 99);
    for (const FLumenCardBuildData& Card : Data.CardBuildData)
    {
        TestTrue(TEXT("glass surface is absent from card capture slabs"),FMath::Abs(Card.OBB.Origin.Z) < 0.01f);
    }
    return true;
}

IMPLEMENT_SIMPLE_AUTOMATION_TEST(
    FSh3dRuntimeGeometryCardBudgetTest,
    "SweetHome3D.LiveViewport.LumenCards.SeparatedCushionSurfacesRespectRenderer32CardBudget",
    EAutomationTestFlags::EditorContext | EAutomationTestFlags::EngineFilter)

bool FSh3dRuntimeGeometryCardBudgetTest::RunTest(const FString& Parameters)
{
    FMeshDescription Source;
    FStaticMeshAttributes Attributes(Source);
    Attributes.Register();
    const FPolygonGroupID Group = AddMaterialGroup(Source,Attributes,0);
    for (int32 Index = 0; Index < 40; ++Index)
    {
        AppendHorizontalQuad(Source,Attributes,Group,Index*20.0f,20.0f+Index,true);
    }
    // Degenerate source triangles must not create patches or consume budget.
    AppendHorizontalQuad(Source,Attributes,Group,900,0,true);
    UStaticMesh* Mesh = BuildRuntimeDescription(Source,{nullptr});
    if (!TestNotNull(TEXT("separated layered surfaces built"),Mesh)) { return false; }
    const auto Result = Sh3dRuntimeLumenCards::AttachToNewRuntimeMesh(*Mesh,Source);
    if (!TestTrue(TEXT("layered geometry receives cards"),Result.HasCards())) { return false; }
    TestEqual(TEXT("degenerate triangles do not create a surface patch"),Result.GeometryPatchCount,40);
    TestTrue(TEXT("bounded atlas choice is reported"),Result.bCardBudgetLimited);
    TestEqual(TEXT("32-bit lookup capacity is respected"),Result.CardCount,32);
    const auto& Data = Mesh->GetRenderData()->LODResources[0].CardRepresentationData->MeshCardsBuildData;
    TestTrue(TEXT("largest separated top surface remains captured"),HasShallowInteriorCapture(Data,780,5,1000));
    for (const FLumenCardBuildData& Card : Data.CardBuildData)
    {
        TestTrue(TEXT("layers have shallow slabs rather than whole-furniture depth"),Card.OBB.Extent.Z <= 5.01f);
        TestTrue(TEXT("axis index stays valid"),Card.AxisAlignedDirectionIndex < 6);
        TestFalse(TEXT("card geometry is finite"),Card.ContainsNaN());
    }
    return true;
}
IMPLEMENT_SIMPLE_AUTOMATION_TEST(
    FSh3dRuntimeGeometryEngineWindingTest,
    "SweetHome3D.LiveViewport.LumenCards.CaptureFacesMatchEngineComputedTriangleNormals",
    EAutomationTestFlags::EditorContext | EAutomationTestFlags::EngineFilter)

bool FSh3dRuntimeGeometryEngineWindingTest::RunTest(const FString& Parameters)
{
    FMeshDescription Source;
    FStaticMeshAttributes Attributes(Source);
    Attributes.Register();
    const FPolygonGroupID Group = AddMaterialGroup(Source,Attributes,0);
    auto Positions = Attributes.GetVertexPositions();
    auto Normals = Attributes.GetVertexInstanceNormals();
    auto Tangents = Attributes.GetVertexInstanceTangents();
    auto Signs = Attributes.GetVertexInstanceBinormalSigns();
    auto UVs = Attributes.GetVertexInstanceUVs();
    UVs.SetNumChannels(1);
    const FVector3f Points[] = {{0,0,0},{0,100,20},{100,0,0}};
    TArray<FVertexInstanceID> Instances;
    for (int32 Index = 0; Index < 3; ++Index)
    {
        const FVertexID Vertex = Source.CreateVertex();
        Positions[Vertex] = Points[Index];
        const FVertexInstanceID Instance = Source.CreateVertexInstance(Vertex);
        // Imported shading normals may be inconsistent. Rasterized front faces
        // and capture directions are determined by indexed geometry instead.
        Normals[Instance] = FVector3f(0,0,-1);
        Tangents[Instance] = FVector3f(1,0,0);
        Signs[Instance] = 1.0f;
        UVs.Set(Instance,0,FVector2f(Index == 2 ? 1.0f : 0.0f,Index == 1 ? 1.0f : 0.0f));
        Instances.Add(Instance);
    }
    Source.CreatePolygon(Group,Instances);
    FStaticMeshOperations::ComputeTriangleTangentsAndNormals(Source);
    const FVector3f EngineNormal = Attributes.GetTriangleNormals()[*Source.Triangles().GetElementIDs().begin()];
    TestTrue(TEXT("engine-computed tilted triangle faces upward"),EngineNormal.Z > 0.9f);
    UStaticMesh* Mesh = BuildRuntimeDescription(Source,{nullptr});
    if (!TestNotNull(TEXT("engine-normal fixture built"),Mesh)) { return false; }
    const auto Result = Sh3dRuntimeLumenCards::AttachToNewRuntimeMesh(*Mesh,Source);
    if (!TestTrue(TEXT("engine-normal fixture receives cards"),Result.HasCards())) { return false; }
    const auto& Cards = Mesh->GetRenderData()->LODResources[0].CardRepresentationData->MeshCardsBuildData.CardBuildData;
    TestEqual(TEXT("one-sided tilted face receives one card"),Cards.Num(),1);
    if (Cards.Num() == 1)
    {
        TestTrue(TEXT("capture looks at the engine-computed raster front face"),
            FVector3f::DotProduct(Cards[0].OBB.AxisZ,EngineNormal) > 0.9f);
        TestEqual(TEXT("the upward raster face uses positive Z lookup direction"),Cards[0].AxisAlignedDirectionIndex,uint8(5));
    }
    return true;
}
IMPLEMENT_SIMPLE_AUTOMATION_TEST(
    FSh3dRuntimeGeometryScaledMarginTest,
    "SweetHome3D.LiveViewport.LumenCards.NormalizedFurnitureCaptureMarginStaysInsideOpposingSurfaces",
    EAutomationTestFlags::EditorContext | EAutomationTestFlags::EngineFilter)

bool FSh3dRuntimeGeometryScaledMarginTest::RunTest(const FString& Parameters)
{
    FMeshDescription Normalized;
    FStaticMeshAttributes Attributes(Normalized);
    Attributes.Register();
    const FPolygonGroupID Group = AddMaterialGroup(Normalized,Attributes,0);
    AppendHorizontalQuad(Normalized,Attributes,Group,0,0.5f,true);
    AppendHorizontalQuad(Normalized,Attributes,Group,0.2f,0.5f,false);
    UStaticMesh* Mesh = BuildRuntimeDescription(Normalized,{nullptr});
    if (!TestNotNull(TEXT("normalized furniture surfaces built"),Mesh)) { return false; }
    const auto Result = Sh3dRuntimeLumenCards::AttachToNewRuntimeMesh(*Mesh,Normalized);
    if (!TestTrue(TEXT("normalized furniture receives geometry cards"),Result.HasCards())) { return false; }
    const auto& Data = Mesh->GetRenderData()->LODResources[0].CardRepresentationData->MeshCardsBuildData;
    const FTransform Placement(FQuat::Identity,FVector::ZeroVector,FVector(200,80,200));
    TestEqual(TEXT("opposing furniture faces receive separate cards"),Data.CardBuildData.Num(),2);
    for (const FLumenCardBuildData& Card : Data.CardBuildData)
    {
        const float CameraWorldZ = Placement.TransformPosition(FVector(
            Card.OBB.Origin+Card.OBB.AxisZ*Card.OBB.Extent.Z)).Z;
        const float WorldDepthMargin = Placement.TransformVector(FVector(Card.OBB.AxisZ*Card.OBB.Extent.Z)).Size();
        TestTrue(TEXT("normalized card camera starts between opposing furniture faces in world space"),
            CameraWorldZ > 0.1f && CameraWorldZ < 39.9f);
        TestTrue(TEXT("normalized shallow face has five centimetre world margin rather than ten metres"),
            WorldDepthMargin > 4.99f && WorldDepthMargin < 5.01f);
        TestTrue(TEXT("card keeps the face inside its depth slab"),Card.OBB.Extent.Z > 0.001f);
    }
    FMeshDescription Architecture;
    FStaticMeshAttributes ArchitectureAttributes(Architecture);
    ArchitectureAttributes.Register();
    const FPolygonGroupID ArchitectureGroup = AddMaterialGroup(Architecture,ArchitectureAttributes,0);
    AppendHorizontalQuad(Architecture,ArchitectureAttributes,ArchitectureGroup,0,100,true);
    AppendHorizontalQuad(Architecture,ArchitectureAttributes,ArchitectureGroup,40,100,false);
    UStaticMesh* ArchitectureMesh = BuildRuntimeDescription(Architecture,{nullptr});
    if (!TestNotNull(TEXT("centimetre architecture control built"),ArchitectureMesh)) { return false; }
    if (!TestTrue(TEXT("architecture control receives cards"),
        Sh3dRuntimeLumenCards::AttachToNewRuntimeMesh(*ArchitectureMesh,Architecture).HasCards())) { return false; }
    const auto& ArchitectureData = ArchitectureMesh->GetRenderData()->LODResources[0].CardRepresentationData->MeshCardsBuildData;
    for (const FLumenCardBuildData& Card : ArchitectureData.CardBuildData)
    {
        TestTrue(TEXT("centimetre architecture retains the five centimetre depth margin"),
            FMath::Abs(Card.OBB.Extent.Z-5.0f) < 0.001f);
        TestTrue(TEXT("centimetre architecture preserves full projected card area"),
            FMath::Abs(Card.OBB.Extent.X-100.0f) < 0.001f && FMath::Abs(Card.OBB.Extent.Y-100.0f) < 0.001f);
    }
    return true;
}
IMPLEMENT_SIMPLE_AUTOMATION_TEST(
    FSh3dRuntimeFiniteSmallSurfaceTest,
    "SweetHome3D.LiveViewport.LumenCards.FiniteNormalizedFiveMillimetreLeafFaceIsNotDegenerate",
    EAutomationTestFlags::EditorContext | EAutomationTestFlags::EngineFilter)

bool FSh3dRuntimeFiniteSmallSurfaceTest::RunTest(const FString& Parameters)
{
    FMeshDescription Source;
    FStaticMeshAttributes Attributes(Source);
    Attributes.Register();
    const FPolygonGroupID Group = AddMaterialGroup(Source,Attributes,0);
    auto Positions = Attributes.GetVertexPositions();
    auto Normals = Attributes.GetVertexInstanceNormals();
    auto Tangents = Attributes.GetVertexInstanceTangents();
    auto Signs = Attributes.GetVertexInstanceBinormalSigns();
    auto UVs = Attributes.GetVertexInstanceUVs();
    UVs.SetNumChannels(1);
    const FVector3f Points[] = {{0,0,0},{0,0.000625f,0},{0.000625f,0,0}};
    TArray<FVertexInstanceID> Instances;
    for (int32 Index = 0; Index < 3; ++Index)
    {
        const FVertexID Vertex = Source.CreateVertex();
        Positions[Vertex] = Points[Index];
        const FVertexInstanceID Instance = Source.CreateVertexInstance(Vertex);
        Normals[Instance] = FVector3f(0,0,1);
        Tangents[Instance] = FVector3f(1,0,0);
        Signs[Instance] = 1.0f;
        UVs.Set(Instance,0,FVector2f::ZeroVector);
        Instances.Add(Instance);
    }
    Source.CreatePolygon(Group,Instances);
    TestTrue(TEXT("the authored finite edge becomes five millimetres under tree placement"),
        FMath::Abs((Points[1]-Points[0]).Size()*800.0f-0.5f) < 0.0001f);
    UStaticMesh* Mesh = BuildRuntimeDescription(Source,{nullptr});
    if (!TestNotNull(TEXT("finite normalized leaf face built"),Mesh)) { return false; }
    const auto Result = Sh3dRuntimeLumenCards::AttachToNewRuntimeMesh(*Mesh,Source);
    if (!TestTrue(TEXT("finite small source face is not rejected as degenerate"),Result.HasCards())) { return false; }
    TestEqual(TEXT("small valid face creates one patch"),Result.GeometryPatchCount,1);
    TestEqual(TEXT("small one-sided face creates one finite capture card"),Result.CardCount,1);
    const auto& Card = Mesh->GetRenderData()->LODResources[0].CardRepresentationData->MeshCardsBuildData.CardBuildData[0];
    TestEqual(TEXT("small face preserves upward lookup direction"),Card.AxisAlignedDirectionIndex,uint8(5));
    TestFalse(TEXT("small face payload remains finite"),Card.ContainsNaN());
    // Primitive world-size eligibility is a separate renderer check. Tiny
    // triangles must remain so connected full-size leaves can form a patch.
    return true;
}

IMPLEMENT_SIMPLE_AUTOMATION_TEST(
    FSh3dRuntimeExactSeamWeldingTest,
    "SweetHome3D.LiveViewport.LumenCards.ExactDuplicatedSeamsJoinWithoutWeldingNearbyThinLayers",
    EAutomationTestFlags::EditorContext | EAutomationTestFlags::EngineFilter)

bool FSh3dRuntimeExactSeamWeldingTest::RunTest(const FString& Parameters)
{
    FMeshDescription Source;
    FStaticMeshAttributes Attributes(Source);
    Attributes.Register();
    const FPolygonGroupID Group = AddMaterialGroup(Source,Attributes,0);
    AppendHorizontalQuad(Source,Attributes,Group,0,0.5f,true);
    AppendHorizontalQuad(Source,Attributes,Group,0.004f,0.5f,true);
    // A duplicate seam may differ only in the floating-point zero sign. It is
    // the same source position and must have the same exact-position hash.
    auto Positions = Attributes.GetVertexPositions();
    int32 VertexIndex = 0;
    for (const FVertexID Vertex : Source.Vertices().GetElementIDs())
    {
        if (VertexIndex >= 3 && VertexIndex < 6) { Positions[Vertex].Z = -0.0f; }
        ++VertexIndex;
    }
    UStaticMesh* Mesh = BuildRuntimeDescription(Source,{nullptr});
    if (!TestNotNull(TEXT("separate thin layers with duplicated seams built"),Mesh)) { return false; }
    const auto Result = Sh3dRuntimeLumenCards::AttachToNewRuntimeMesh(*Mesh,Source);
    if (!TestTrue(TEXT("thin separated layers receive cards"),Result.HasCards())) { return false; }
    TestEqual(TEXT("exact duplicate triangle seams join into two actual layers"),Result.GeometryPatchCount,2);
    TestEqual(TEXT("nearby distinct layers keep their separate cards"),Result.CardCount,2);
    const auto& Data = Mesh->GetRenderData()->LODResources[0].CardRepresentationData->MeshCardsBuildData;
    bool bLower = false;
    bool bUpper = false;
    for (const FLumenCardBuildData& Card : Data.CardBuildData)
    {
        bLower |= FMath::Abs(Card.OBB.Origin.Z) < 0.00001f;
        bUpper |= FMath::Abs(Card.OBB.Origin.Z-0.004f) < 0.00001f;
        TestTrue(TEXT("seam weld preserves each layer's full projected area"),
            FMath::Abs(Card.OBB.Extent.X-0.5f) < 0.00001f && FMath::Abs(Card.OBB.Extent.Y-0.5f) < 0.00001f);
    }
    TestTrue(TEXT("no quantized middle plane replaces the actual separated layers"),bLower && bUpper);
    return true;
}
#endif
