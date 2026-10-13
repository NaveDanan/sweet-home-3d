#include "Sh3dSceneActor.h"

#if WITH_DEV_AUTOMATION_TESTS
#include "Components/HierarchicalInstancedStaticMeshComponent.h"
#include "Components/PointLightComponent.h"
#include "Components/PostProcessComponent.h"
#include "Components/StaticMeshComponent.h"
#include "Dom/JsonObject.h"
#include "Engine/StaticMesh.h"
#include "Engine/World.h"
#include "HAL/IConsoleManager.h"
#include "MeshCardBuild.h"
#include "MeshCardRepresentation.h"
#include "Misc/AutomationTest.h"
#include "RenderUtils.h"
#include "Sh3dRuntimeLumenCards.h"
#include "StaticMeshResources.h"

namespace
{
// Quality commands mutate process-wide engine settings. Each test leaves the
// editor's settings as it found them, including on a failing assertion.
struct FRestoreViewportConsoleVariables
{
    TArray<TPair<IConsoleVariable*, FString>> Saved;

    FRestoreViewportConsoleVariables()
    {
        for (const TCHAR* Name : {
            TEXT("r.ScreenPercentage"), TEXT("r.DynamicRes.OperationMode"),
            TEXT("r.DynamicRes.MinScreenPercentage"), TEXT("r.DynamicRes.MaxScreenPercentage"),
            TEXT("r.VolumetricFog"), TEXT("r.VolumetricCloud"),
            TEXT("r.Shadow.Virtual.Enable"), TEXT("r.ContactShadows"),
            TEXT("r.MegaLights.Allowed"), TEXT("r.MegaLights.HardwareRayTracing"),
            TEXT("r.RayTracing.ForceAllRayTracingEffects"), TEXT("r.RayTracing.Shadows"),
            TEXT("r.DynamicGlobalIlluminationMethod"),
            TEXT("r.ReflectionMethod"), TEXT("r.Lumen.DiffuseIndirect.Allow"),
            TEXT("r.Lumen.Reflections.Allow"), TEXT("r.Lumen.HardwareRayTracing"),
            TEXT("r.Lumen.Reflections.HardwareRayTracing"),
            TEXT("r.Lumen.ScreenProbeGather.ScreenTraces"), TEXT("r.Lumen.Reflections.ScreenTraces"),
            TEXT("r.Lumen.HardwareRayTracing.LightingMode"),
            TEXT("r.Lumen.HardwareRayTracing.HitLighting.Skylight"),
            TEXT("r.Lumen.ScreenProbeGather.HardwareRayTracing"),
            TEXT("r.Lumen.TranslucencyVolume.HardwareRayTracing"),
            TEXT("r.Lumen.TraceMeshSDFs"), TEXT("r.RayTracing.Culling"),
            TEXT("r.AntiAliasingMethod"), TEXT("r.Lumen.ScreenProbeGather.DownsampleFactor")})
        {
            if (IConsoleVariable* Variable = IConsoleManager::Get().FindConsoleVariable(Name))
            {
                Saved.Emplace(Variable, Variable->GetString());
            }
        }
    }

    ~FRestoreViewportConsoleVariables()
    {
        for (const auto& Entry : Saved)
        {
            Entry.Key->Set(*Entry.Value, ECVF_SetByCode);
        }
    }
};

TArray<TSharedPtr<FJsonValue>> Color(float R, float G, float B)
{
    return {MakeShared<FJsonValueNumber>(R), MakeShared<FJsonValueNumber>(G),
        MakeShared<FJsonValueNumber>(B)};
}
}

IMPLEMENT_SIMPLE_AUTOMATION_TEST(
    FSh3dViewportRetainedShadowQualityTest,
    "SweetHome3D.LiveViewport.Quality.SettlingUpdatesRetainedLightAndSurroundingsShadows",
    EAutomationTestFlags::EditorContext | EAutomationTestFlags::EngineFilter)

bool FSh3dViewportRetainedShadowQualityTest::RunTest(const FString& Parameters)
{
    FRestoreViewportConsoleVariables Restore;
    UWorld* World = UWorld::CreateWorld(EWorldType::Game, false);
    ASh3dSceneActor* Actor = World->SpawnActor<ASh3dSceneActor>();
    if (!Actor)
    {
        AddError(TEXT("viewport quality fixture could not create its scene"));
        World->DestroyWorld(false);
        return false;
    }

    TSharedPtr<FJsonObject> Environment = MakeShared<FJsonObject>();
    Environment->SetArrayField(TEXT("sky_color_linear"), Color(0.48f, 0.66f, 0.90f));
    Environment->SetArrayField(TEXT("light_color_linear"), Color(1.0f, 1.0f, 1.0f));
    Environment->SetArrayField(TEXT("ground_color_linear"), Color(0.35f, 0.35f, 0.35f));
    Actor->CreateAtmosphere(Environment);

    FSh3dLightDescriptor Descriptor;
    Descriptor.LightId = TEXT("light:room-pendant");
    Descriptor.OwnerId = TEXT("furniture:room-pendant");
    Descriptor.Kind = ESh3dLightKind::Point;
    Descriptor.PositionCm = FVector(0.0f, 0.0f, 230.0f);
    FString Error;
    TestTrue(TEXT("interactive scene creates the pendant light"),
        Actor->ConfigureLiveLights({Descriptor}, Error));
    UPointLightComponent* Point = Cast<UPointLightComponent>(
        Actor->StableLights.FindChecked(Descriptor.LightId).Component);
    TestNotNull(TEXT("pendant has a real point light component"), Point);

    TArray<UHierarchicalInstancedStaticMeshComponent*> Surroundings;
    for (UActorComponent* Component : Actor->EnvironmentComponents)
    {
        if (auto* Instances = Cast<UHierarchicalInstancedStaticMeshComponent>(Component))
        {
            Surroundings.Add(Instances);
        }
    }
    TestTrue(TEXT("authored surroundings create instanced rocks and trees"), Surroundings.Num() >= 3);
    const uint64 Builds = Actor->StaticEnvironmentResourceBuildCount;

    FSh3dViewportStateUpdate Update;
    Update.PhysicalSize = FIntPoint(1280, 720);
    Update.InternalSize = Update.PhysicalSize;
    for (ESh3dViewportQuality Quality : {ESh3dViewportQuality::Settled,
            ESh3dViewportQuality::Interactive, ESh3dViewportQuality::Settled})
    {
        Update.Quality = Quality;
        ++Update.ViewportSequence;
        Actor->ApplyLiveViewportState(Update);
        if (Quality == ESh3dViewportQuality::Settled)
        {
            if (Point) TestTrue(TEXT("settled pendant light casts shadows through the actual component"), Point->CastShadows != 0);
            for (auto* Component : Surroundings)
            {
                TestTrue(TEXT("settled rocks and trees cast shadows through retained components"), Component->CastShadow != 0);
            }
        }
        TestEqual(TEXT("quality changes retain the light component"),
            Actor->StableLights.FindChecked(Descriptor.LightId).Component.Get(),
            static_cast<ULightComponent*>(Point));
        TestEqual(TEXT("quality changes do not rebuild surroundings"),
            Actor->StaticEnvironmentResourceBuildCount, Builds);
    }

    World->DestroyWorld(false);
    return true;
}

IMPLEMENT_SIMPLE_AUTOMATION_TEST(
    FSh3dViewportRealtimeLightingContinuityTest,
    "SweetHome3D.LiveViewport.Quality.NavigationRetainsHardwareRayTracedLighting",
    EAutomationTestFlags::EditorContext | EAutomationTestFlags::EngineFilter)

bool FSh3dViewportRealtimeLightingContinuityTest::RunTest(const FString& Parameters)
{
    if (!IsRayTracingEnabled())
    {
        AddWarning(TEXT("Hardware ray tracing is required for the lighting continuity test; run with DX12 on an RT-capable GPU"));
        return true;
    }
    AddInfo(TEXT("Checking the real hardware ray-traced path through viewport State Updates"));
    FRestoreViewportConsoleVariables Restore;
    UWorld* World = UWorld::CreateWorld(EWorldType::Game, false);
    ASh3dSceneActor* Actor = World->SpawnActor<ASh3dSceneActor>();
    if (!Actor)
    {
        AddError(TEXT("viewport quality fixture could not create its scene"));
        World->DestroyWorld(false);
        return false;
    }
    TSharedPtr<FJsonObject> Environment = MakeShared<FJsonObject>();
    Environment->SetArrayField(TEXT("sky_color_linear"), Color(0.48f, 0.66f, 0.90f));
    Environment->SetArrayField(TEXT("light_color_linear"), Color(1.0f, 1.0f, 1.0f));
    Environment->SetArrayField(TEXT("ground_color_linear"), Color(0.35f, 0.35f, 0.35f));
    Environment->SetStringField(TEXT("surroundings_preset"), TEXT("subron"));
    Actor->CreateAtmosphere(Environment);

    FSh3dLightDescriptor Descriptor;
    Descriptor.LightId = TEXT("light:room-pendant");
    Descriptor.OwnerId = TEXT("furniture:room-pendant");
    Descriptor.Kind = ESh3dLightKind::Point;
    Descriptor.PositionCm = FVector(0.0f, 0.0f, 230.0f);
    FString Error;
    TestTrue(TEXT("the room contains an actual pendant light"), Actor->ConfigureLiveLights({Descriptor}, Error));
    UPointLightComponent* Point = Cast<UPointLightComponent>(Actor->StableLights.FindChecked(Descriptor.LightId).Component);

    FSh3dViewportStateUpdate Update;
    Update.PhysicalSize = FIntPoint(1920, 1080);
    Update.InternalSize = Update.PhysicalSize;
    int32 SettledProbeSpacing = 0;
    for (ESh3dViewportQuality Quality : {ESh3dViewportQuality::Settled,
            ESh3dViewportQuality::Interactive, ESh3dViewportQuality::Settled})
    {
        Update.Quality = Quality;
        ++Update.ViewportSequence;
        Actor->ApplyLiveViewportState(Update);
        TestTrue(TEXT("navigation and settled views both retain Lumen GI and reflection features"), Actor->IsLumenActive());
        TestTrue(TEXT("runtime geometry always retains full hardware hit lighting"), Actor->IsLumenHitLightingActive());
        TestEqual(TEXT("the camera postprocess retains Lumen GI"),
            Actor->EnvironmentPostProcess->Settings.DynamicGlobalIlluminationMethod,
            EDynamicGlobalIlluminationMethod::Lumen);
        TestEqual(TEXT("the camera postprocess retains Lumen reflections"),
            Actor->EnvironmentPostProcess->Settings.ReflectionMethod, EReflectionMethod::Lumen);
        TestEqual(TEXT("the camera postprocess retains full hit lighting"),
            Actor->EnvironmentPostProcess->Settings.LumenRayLightingMode, ELumenRayLightingModeOverride::HitLighting);
        if (Point) TestTrue(TEXT("navigation keeps room light occluded by walls"), Point->CastShadows != 0);
        TestEqual(TEXT("hardware lighting uses ray-traced shadow occlusion in both quality states"),
            IConsoleManager::Get().FindConsoleVariable(TEXT("r.RayTracing.Shadows"))->GetInt(), 1);
        TestEqual(TEXT("runtime translucent glazing keeps the same validated light path"),
            IConsoleManager::Get().FindConsoleVariable(TEXT("r.MegaLights.Allowed"))->GetInt(), 0);
        TestEqual(TEXT("physical rendering uses stable temporal super resolution"),
            IConsoleManager::Get().FindConsoleVariable(TEXT("r.AntiAliasingMethod"))->GetInt(), 4);
        const int32 ProbeSpacing = IConsoleManager::Get().FindConsoleVariable(
            TEXT("r.Lumen.ScreenProbeGather.DownsampleFactor"))->GetInt();
        if (Quality == ESh3dViewportQuality::Settled)
        {
            SettledProbeSpacing = ProbeSpacing;
            TestEqual(TEXT("settled view restores native resolution"), Actor->RenderScreenPercentage, 100.0f);
        }
        else
        {
            TestTrue(TEXT("navigation bounds probe cost without removing indirect lighting"), ProbeSpacing > SettledProbeSpacing);
            TestTrue(TEXT("navigation lowers resolution while preserving the 720 pixel floor"),
                Actor->RenderScreenPercentage < 100.0f && Actor->RenderScreenPercentage >= 100.0f * 720.0f / 1080.0f);
        }
    }
    World->DestroyWorld(false);
    return true;
}
IMPLEMENT_SIMPLE_AUTOMATION_TEST(
    FSh3dRuntimeMeshLightingCardsTest,
    "SweetHome3D.LiveViewport.LumenCards.ProductionMeshBuildSuppliesOpaqueCaptureCards",
    EAutomationTestFlags::EditorContext | EAutomationTestFlags::EngineFilter)

bool FSh3dRuntimeMeshLightingCardsTest::RunTest(const FString& Parameters)
{
    FRestoreViewportConsoleVariables Restore;
    UWorld* World = UWorld::CreateWorld(EWorldType::Game, false);
    ASh3dSceneActor* Actor = World->SpawnActor<ASh3dSceneActor>();
    if (!Actor)
    {
        AddError(TEXT("runtime mesh fixture could not create its scene"));
        World->DestroyWorld(false);
        return false;
    }
    Actor->ApplyAdaptiveQuality(true);
    const float Vertices[] = {
        0, 0, 0, 0, 0, 1, 0, 0,
        200, 0, 0, 0, 0, 1, 1, 0,
        200, 200, 0, 0, 0, 1, 1, 1,
        0, 200, 0, 0, 0, 1, 0, 1};
    const uint32 Indices[] = {0, 1, 2, 0, 2, 3};
    TArray<uint8> Geometry;
    Geometry.Append(reinterpret_cast<const uint8*>(Vertices), sizeof(Vertices));
    Geometry.Append(reinterpret_cast<const uint8*>(Indices), sizeof(Indices));
    TArray<TSharedPtr<FJsonValue>> Sections;
    for (bool bOpaque : {true, false})
    {
        TSharedPtr<FJsonObject> Family = MakeShared<FJsonObject>();
        Family->SetStringField(TEXT("alpha_mode"), bOpaque ? TEXT("opaque") : TEXT("translucent"));
        Family->SetBoolField(TEXT("two_sided"), false);
        Family->SetBoolField(TEXT("casts_shadow"), bOpaque);
        TSharedPtr<FJsonObject> Section = MakeShared<FJsonObject>();
        Section->SetObjectField(TEXT("family"), Family);
        Section->SetStringField(TEXT("name"), bOpaque ? TEXT("floor") : TEXT("glazing"));
        Section->SetNumberField(TEXT("vertex_count"), 4);
        Section->SetNumberField(TEXT("index_count"), 6);
        Section->SetNumberField(TEXT("vertex_byte_offset"), 0);
        Section->SetNumberField(TEXT("index_byte_offset"), sizeof(Vertices));
        Sections.Add(MakeShared<FJsonValueObject>(Section));
    }
    FSh3dMeshGroup Group;
    TestTrue(TEXT("production decoder builds opaque and translucent primitives"),
        Actor->BuildMeshGroup(Group, Actor->SceneRoot, TEXT("lighting-fixture"), true, Sections, Geometry));
    int32 OpaqueWithCards = 0;
    int32 TransparentWithoutCards = 0;
    for (UActorComponent* Resource : Group.Components)
    {
        if (UStaticMeshComponent* Component = Cast<UStaticMeshComponent>(Resource))
        {
            const auto Eligibility = Sh3dRuntimeLumenCards::InspectComponent(*Component);
            if (Component->CastShadow)
            {
                TestTrue(TEXT("real runtime opaque geometry supplies surface-cache inputs"), Eligibility.bHasCards);
                TestEqual(TEXT("one-sided production floor has one surface-facing capture"), Eligibility.CardCount, 1);
                if (const UStaticMesh* Mesh = Component->GetStaticMesh())
                {
                    const FCardRepresentationData* Cards = Mesh->GetRenderData()->LODResources[0].CardRepresentationData;
                    bool bCapturesFloorInsideDepthSlab = false;
                    if (Cards)
                    {
                        const FVector3f FloorCenter(100, 100, 0);
                        for (const FLumenCardBuildData& Card : Cards->MeshCardsBuildData.CardBuildData)
                        {
                            const FVector3f Relative = FloorCenter - Card.OBB.Origin;
                            bCapturesFloorInsideDepthSlab |= Card.OBB.AxisZ.Dot(FVector3f::ZAxisVector) > 0.99f
                                && FMath::Abs(Relative.Dot(Card.OBB.AxisZ)) < Card.OBB.Extent.Z - 0.1f;
                        }
                    }
                    TestTrue(TEXT("floor surface lies inside its upward capture depth slab"), bCapturesFloorInsideDepthSlab);
                }
                OpaqueWithCards += Eligibility.bHasCards ? 1 : 0;
            }
            else
            {
                TestFalse(TEXT("transparent glazing cannot create a GI occluder"), Eligibility.bHasCards);
                ++TransparentWithoutCards;
            }
        }
    }
    TestEqual(TEXT("one opaque primitive carries cards"), OpaqueWithCards, 1);
    TestEqual(TEXT("one transparent primitive stays outside the cache"), TransparentWithoutCards, 1);
    Actor->DestroyGroup(Group);

    // A second production decode represents the convention already used by
    // architecture. The floor and wall must keep their outward faces even when
    // another imported model in the same scene required winding correction.
    const float ArchitectureVertices[] = {
        0, 0, 0, 0, 0, 1, 0, 0,
        200, 0, 0, 0, 0, 1, 1, 0,
        200, 200, 0, 0, 0, 1, 1, 1,
        0, 200, 0, 0, 0, 1, 0, 1,
        300, 0, 0, 1, 0, 0, 0, 0,
        300, 0, 200, 1, 0, 0, 0, 1,
        300, 200, 200, 1, 0, 0, 1, 1,
        300, 200, 0, 1, 0, 0, 1, 0};
    const uint32 ArchitectureIndices[] = {0, 2, 1, 0, 3, 2, 4, 5, 6, 4, 6, 7};
    TArray<uint8> ArchitectureGeometry;
    ArchitectureGeometry.Append(reinterpret_cast<const uint8*>(ArchitectureVertices), sizeof(ArchitectureVertices));
    ArchitectureGeometry.Append(reinterpret_cast<const uint8*>(ArchitectureIndices), sizeof(ArchitectureIndices));
    TSharedPtr<FJsonObject> ArchitectureSection = MakeShared<FJsonObject>(*Sections[0]->AsObject());
    ArchitectureSection->SetNumberField(TEXT("vertex_count"), 8);
    ArchitectureSection->SetNumberField(TEXT("index_count"), 12);
    ArchitectureSection->SetNumberField(TEXT("index_byte_offset"), sizeof(ArchitectureVertices));
    const uint64 CorrectionsBeforeArchitecture = Actor->ImportedTriangleWindingCorrectionCount;
    FSh3dMeshGroup ArchitectureGroup;
    TestTrue(TEXT("production decoder builds correctly wound architecture"),
        Actor->BuildMeshGroup(ArchitectureGroup, Actor->SceneRoot, TEXT("architecture-fixture"), true,
            {MakeShared<FJsonValueObject>(ArchitectureSection)}, ArchitectureGeometry));
    bool bFloorFacesUp = false;
    bool bWallFacesOut = false;
    for (UActorComponent* Resource : ArchitectureGroup.Components)
    {
        const auto* Component = Cast<UStaticMeshComponent>(Resource);
        const UStaticMesh* Mesh = Component ? Component->GetStaticMesh() : nullptr;
        if (!Mesh || !Mesh->GetRenderData()) continue;
        const FCardRepresentationData* Cards = Mesh->GetRenderData()->LODResources[0].CardRepresentationData;
        if (!Cards) continue;
        for (const FLumenCardBuildData& Card : Cards->MeshCardsBuildData.CardBuildData)
        {
            bFloorFacesUp |= Card.OBB.AxisZ.Dot(FVector3f::ZAxisVector) > 0.99f;
            bWallFacesOut |= Card.OBB.AxisZ.Dot(FVector3f::XAxisVector) > 0.99f;
        }
    }
    TestTrue(TEXT("architecture floor retains its upward capture face"), bFloorFacesUp);
    TestTrue(TEXT("architecture wall retains its outward capture face"), bWallFacesOut);
    TestEqual(TEXT("already consistent floor and wall triangles are preserved"),
        Actor->ImportedTriangleWindingCorrectionCount, CorrectionsBeforeArchitecture);
    Actor->DestroyGroup(ArchitectureGroup);

    // Both panels have a minority shading-normal outlier across a duplicated
    // UV seam. One panel uses mirrored imported indices, the other already
    // follows Unreal. Each connected panel must retain one coherent face.
    const float FoldVertices[] = {
        0, 0, 0, 0, 0, 1, 0, 0,
        200, 0, 0, 0, 0, 1, 1, 0,
        200, 200, 0, 0, 0, 1, 1, 1,
        0, 0, 0, 0, 0, -1, 0, 0,
        200, 200, 0, 0, 0, -1, 1, 1,
        0, 50, 0, 0, 0, -1, 0, 0.25f,
        400, 0, 0, 0, 0, 1, 0, 0,
        600, 0, 0, 0, 0, 1, 1, 0,
        600, 200, 0, 0, 0, 1, 1, 1,
        400, 0, 0, 0, 0, -1, 0, 0,
        600, 200, 0, 0, 0, -1, 1, 1,
        400, 50, 0, 0, 0, -1, 0, 0.25f};
    const uint32 FoldIndices[] = {0, 1, 2, 3, 4, 5, 6, 8, 7, 9, 11, 10};
    TArray<uint8> FoldGeometry;
    FoldGeometry.Append(reinterpret_cast<const uint8*>(FoldVertices), sizeof(FoldVertices));
    FoldGeometry.Append(reinterpret_cast<const uint8*>(FoldIndices), sizeof(FoldIndices));
    TSharedPtr<FJsonObject> FoldSection = MakeShared<FJsonObject>(*Sections[0]->AsObject());
    FoldSection->SetNumberField(TEXT("vertex_count"), 12);
    FoldSection->SetNumberField(TEXT("index_count"), 12);
    FoldSection->SetNumberField(TEXT("index_byte_offset"), sizeof(FoldVertices));
    FSh3dMeshGroup FoldGroup;
    TestTrue(TEXT("production decoder builds disconnected panels with smooth-normal outliers"),
        Actor->BuildMeshGroup(FoldGroup, Actor->SceneRoot, TEXT("fold-fixture"), true,
            {MakeShared<FJsonValueObject>(FoldSection)}, FoldGeometry));
    int32 FoldCardCount = 0;
    bool bAllFoldFacesUp = true;
    for (UActorComponent* Resource : FoldGroup.Components)
    {
        const auto* Component = Cast<UStaticMeshComponent>(Resource);
        const UStaticMesh* Mesh = Component ? Component->GetStaticMesh() : nullptr;
        if (!Mesh || !Mesh->GetRenderData()) continue;
        const FCardRepresentationData* Cards = Mesh->GetRenderData()->LODResources[0].CardRepresentationData;
        if (!Cards) continue;
        for (const FLumenCardBuildData& Card : Cards->MeshCardsBuildData.CardBuildData)
        {
            ++FoldCardCount;
            bAllFoldFacesUp &= Card.OBB.AxisZ.Dot(FVector3f::ZAxisVector) > 0.99f;
        }
    }
    TestEqual(TEXT("duplicated seam vertices connect each panel into one capture surface"), FoldCardCount, 2);
    TestTrue(TEXT("normal outliers cannot reverse isolated triangles in otherwise coherent panels"), bAllFoldFacesUp);
    Actor->DestroyGroup(FoldGroup);
    World->DestroyWorld(false);
    return true;
}
#endif
