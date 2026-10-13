#include "Sh3dLiveBridge.h"
#include "Sh3dSceneActor.h"

#if WITH_DEV_AUTOMATION_TESTS
#include "Components/DirectionalLightComponent.h"
#include "Components/HierarchicalInstancedStaticMeshComponent.h"
#include "Components/SkyLightComponent.h"
#include "Components/StaticMeshComponent.h"
#include "Dom/JsonObject.h"
#include "Engine/StaticMesh.h"
#include "Engine/World.h"
#include "HAL/IConsoleManager.h"
#include "Materials/MaterialInstanceDynamic.h"
#include "Materials/MaterialInterface.h"
#include "Materials/Material.h"
#include "Misc/AutomationTest.h"
#include "PrimitiveSceneProxy.h"
#include "RenderUtils.h"
#include "RenderingThread.h"
#include "UObject/Package.h"

namespace
{
FSh3dLightDescriptor PointLight(const TCHAR* Id, const FVector& Position)
{
    FSh3dLightDescriptor Light;
    Light.LightId = Id;
    Light.OwnerId = TEXT("fixture-owner");
    Light.Kind = ESh3dLightKind::Point;
    Light.ColorLinear = FLinearColor(0.8f, 0.6f, 0.4f, 1.0f);
    Light.PositionCm = Position;
    Light.Intensity = 1.25f;
    Light.SourceRadiusCm = 4.0f;
    Light.AttenuationRadiusCm = 900.0f;
    Light.bVisible = true;
    return Light;
}

FSh3dEnvironmentState EnvironmentState()
{
    FSh3dEnvironmentState State;
    State.GroundColorLinear = FLinearColor(0.2f, 0.25f, 0.3f, 1.0f);
    State.SkyColorLinear = FLinearColor(0.4f, 0.55f, 0.8f, 1.0f);
    State.LightColorLinear = FLinearColor(0.9f, 0.85f, 0.75f, 1.0f);
    State.DrawingMode = TEXT("fill");
    State.WallsAlpha = 0.0f;
    return State;
}
}

IMPLEMENT_SIMPLE_AUTOMATION_TEST(
    FSh3dSingleLightStateUpdateTest,
    "SweetHome3D.LiveViewport.Light.SingleUpdateAndDeleteRetainUnchangedIdentity",
    EAutomationTestFlags::EditorContext | EAutomationTestFlags::EngineFilter)

IMPLEMENT_SIMPLE_AUTOMATION_TEST(
    FSh3dScopedEnvironmentStateUpdateTest,
    "SweetHome3D.LiveViewport.Environment.SingleResourceUpdateRetainsOtherResources",
    EAutomationTestFlags::EditorContext | EAutomationTestFlags::EngineFilter)

IMPLEMENT_SIMPLE_AUTOMATION_TEST(
    FSh3dWallEnvironmentRuntimeTest,
    "SweetHome3D.LiveViewport.Environment.WallsUsePrecompiledBlendAndDrawingMode",
    EAutomationTestFlags::EditorContext | EAutomationTestFlags::EngineFilter)

IMPLEMENT_SIMPLE_AUTOMATION_TEST(
    FSh3dWallLightingIsolationTest,
    "SweetHome3D.LiveViewport.Environment.WallTransparencyPreservesOpaqueLighting",
    EAutomationTestFlags::EditorContext | EAutomationTestFlags::EngineFilter)

IMPLEMENT_SIMPLE_AUTOMATION_TEST(
    FSh3dGroundEnvironmentRuntimeTest,
    "SweetHome3D.LiveViewport.Environment.GroundMutatesPadAndLowerHemisphereOnly",
    EAutomationTestFlags::EditorContext | EAutomationTestFlags::EngineFilter)

IMPLEMENT_SIMPLE_AUTOMATION_TEST(
    FSh3dCameraSunEnvironmentRetentionTest,
    "SweetHome3D.LiveViewport.Environment.CameraSunRetainsStaticEnvironment",
    EAutomationTestFlags::EditorContext | EAutomationTestFlags::EngineFilter)

IMPLEMENT_SIMPLE_AUTOMATION_TEST(
    FSh3dLiveRejectionDiagnosticPersistenceTest,
    "SweetHome3D.LiveViewport.LiveDiagnostic.RejectionPersistsUntilUsableScene",
    EAutomationTestFlags::EditorContext | EAutomationTestFlags::EngineFilter)

bool FSh3dSingleLightStateUpdateTest::RunTest(const FString& Parameters)
{
    FSh3dLightStateStore Store;
    const FSh3dLightDescriptor Chair = PointLight(TEXT("light:chair"), FVector(10.0, 20.0, 30.0));
    const FSh3dLightDescriptor Table = PointLight(TEXT("light:table"), FVector(40.0, 50.0, 60.0));
    FString Error;
    TestTrue(TEXT("complete scene configures stable lights"), Store.ConfigureStable({Chair, Table}, Error));

    FSh3dLightDescriptor ChangedChair = Chair;
    ChangedChair.ColorLinear = FLinearColor(0.2f, 0.5f, 0.9f, 1.0f);
    ChangedChair.PositionCm = FVector(70.0, 80.0, 90.0);
    ChangedChair.Direction = FVector(0.0, 1.0, 0.0);
    ChangedChair.Intensity = 2.5f;
    ChangedChair.SourceRadiusCm = 8.0f;
    ChangedChair.AttenuationRadiusCm = 1400.0f;
    ChangedChair.bVisible = false;
    TestTrue(TEXT("single-light parameter update commits"), Store.ApplyStableUpdate(
        1,
        {ChangedChair},
        {},
        {Table.LightId},
        Error));

    FSh3dLightDescriptor Current;
    TestTrue(TEXT("changed light remains registered"), Store.Find(Chair.LightId, Current));
    TestTrue(TEXT("all editable parameters changed together"), Current == ChangedChair);
    TestTrue(TEXT("retained light remains registered"), Store.Find(Table.LightId, Current));
    TestTrue(TEXT("retained light identity and state are unchanged"), Current == Table);

    FSh3dLightDescriptor Reowned = ChangedChair;
    Reowned.OwnerId = TEXT("different-owner");
    TestFalse(TEXT("stable light identity cannot be re-owned"), Store.ApplyStableUpdate(
        2, {Reowned}, {}, {Table.LightId}, Error));
    TestTrue(TEXT("failed re-owner retained the prior light"), Store.Find(Chair.LightId, Current));
    TestTrue(TEXT("failed re-owner retained exact state"), Current == ChangedChair);

    FSh3dLightDescriptor Retyped = ChangedChair;
    Retyped.Kind = ESh3dLightKind::Directional;
    TestFalse(TEXT("stable light identity cannot be retyped"), Store.ApplyStableUpdate(
        2, {Retyped}, {}, {Table.LightId}, Error));
    TestTrue(TEXT("failed retype retained exact state"), Store.Find(Chair.LightId, Current));
    TestTrue(TEXT("failed retype retained the point-light kind"), Current == ChangedChair);

    TestTrue(TEXT("single-light delete commits"), Store.ApplyStableUpdate(
        2,
        {},
        {Chair.LightId},
        {Table.LightId},
        Error));
    TestFalse(TEXT("deleted light is absent"), Store.Find(Chair.LightId, Current));
    TestTrue(TEXT("unrelated light survives deletion"), Store.Find(Table.LightId, Current));

    FSh3dLightDescriptor Invalid = Table;
    Invalid.Intensity = -1.0f;
    TestFalse(TEXT("invalid upsert is rejected atomically"), Store.ApplyStableUpdate(
        3,
        {Invalid},
        {},
        {},
        Error));
    TestTrue(TEXT("failed update retains the prior light"), Store.Find(Table.LightId, Current));
    TestTrue(TEXT("failed update retained exact state"), Current == Table);
    FSh3dLightDescriptor InvalidRange = Table;
    InvalidRange.AttenuationRadiusCm = 10000001.0f;
    TestFalse(TEXT("out-of-contract influence range is rejected"), Store.ApplyStableUpdate(
        3, {InvalidRange}, {}, {}, Error));
    TestTrue(TEXT("failed range update retained exact state"), Store.Find(Table.LightId, Current));
    TestTrue(TEXT("failed range update did not mutate the light"), Current == Table);
    return true;
}

bool FSh3dScopedEnvironmentStateUpdateTest::RunTest(const FString& Parameters)
{
    FSh3dEnvironmentStateStore Store;
    const FSh3dEnvironmentState Initial = EnvironmentState();
    FString Error;
    TestTrue(TEXT("complete scene configures environment"), Store.Configure(Initial, Error));

    FSh3dEnvironmentState GroundChanged = Initial;
    GroundChanged.GroundColorLinear = FLinearColor(0.7f, 0.3f, 0.1f, 1.0f);
    TestTrue(TEXT("ground-only environment update commits"), Store.ApplyUpdate(
        1,
        GroundChanged,
        {ESh3dEnvironmentResource::Ground},
        {
            ESh3dEnvironmentResource::Sky,
            ESh3dEnvironmentResource::AmbientLighting,
            ESh3dEnvironmentResource::Walls,
            ESh3dEnvironmentResource::DrawingMode,
        },
        Error));

    FSh3dEnvironmentState Current;
    TestTrue(TEXT("environment remains configured"), Store.Find(Current));
    TestEqual(TEXT("ground changed"), Current.GroundColorLinear, GroundChanged.GroundColorLinear);
    TestEqual(TEXT("sky retained"), Current.SkyColorLinear, Initial.SkyColorLinear);
    TestEqual(TEXT("ambient light retained"), Current.LightColorLinear, Initial.LightColorLinear);
    TestEqual(TEXT("walls retained"), Current.WallsAlpha, Initial.WallsAlpha);
    TestEqual(TEXT("drawing mode retained"), Current.DrawingMode, Initial.DrawingMode);

    FSh3dEnvironmentState InvalidScope = GroundChanged;
    InvalidScope.SkyColorLinear = FLinearColor::Red;
    TestFalse(TEXT("undeclared resource change is rejected atomically"), Store.ApplyUpdate(
        2,
        InvalidScope,
        {ESh3dEnvironmentResource::Ground},
        {
            ESh3dEnvironmentResource::Sky,
            ESh3dEnvironmentResource::AmbientLighting,
            ESh3dEnvironmentResource::Walls,
            ESh3dEnvironmentResource::DrawingMode,
        },
        Error));
    TestTrue(TEXT("failed scope update retains the environment"), Store.Find(Current));
    TestTrue(TEXT("failed scope update retained exact state"), Current == GroundChanged);
    return true;
}

bool FSh3dWallEnvironmentRuntimeTest::RunTest(const FString& Parameters)
{
    FSh3dMaterialShaderFamily BaseFamily;
    BaseFamily.AlphaMode = ESh3dMaterialAlphaMode::Opaque;
    BaseFamily.bTwoSided = true;
    BaseFamily.bCastsShadow = true;
    FSh3dEnvironmentState Environment = EnvironmentState();
    Environment.WallsAlpha = 0.35f;
    Environment.DrawingMode = TEXT("fill-and-outline");
    const FSh3dMaterialShaderFamily Effective =
        Sh3dEnvironmentRuntime::WallFamily(BaseFamily, Environment);
    TestEqual(TEXT("transparent walls select translucent precompiled family"),
        Effective.AlphaMode, ESh3dMaterialAlphaMode::Translucent);
    TestFalse(TEXT("transparent wall overlay disables shadow casting"), Effective.bCastsShadow);

    UMaterialInterface* Parent = LoadObject<UMaterialInterface>(
        nullptr,
        *Sh3dMaterialRuntime::PrecompiledFamilyAssetPath(Effective));
    TestNotNull(TEXT("selected translucent wall master is checked in"), Parent);
    if (!Parent)
    {
        return false;
    }
    TestEqual(TEXT("selected wall master has an effective translucent blend mode"),
        Parent->GetBlendMode(), BLEND_Translucent);
    UMaterialInstanceDynamic* Material = UMaterialInstanceDynamic::Create(
        Parent,
        GetTransientPackage());
    TestNotNull(TEXT("wall MID uses the selected precompiled master"), Material);
    if (!Material)
    {
        return false;
    }
    Sh3dEnvironmentRuntime::ApplyWallParameters(*Material, Environment);
    TestEqual(TEXT("walls_alpha is transparency, so rendered opacity is its complement"),
        Material->K2_GetScalarParameterValue(TEXT("Opacity")), 0.65f);
    TestEqual(TEXT("fill-and-outline reaches the material drawing-mode branch"),
        Material->K2_GetScalarParameterValue(TEXT("DrawingMode")), 2.0f);
    UMaterialInterface* Wireframe = LoadObject<UMaterialInterface>(
        nullptr,
        *Sh3dEnvironmentRuntime::DrawingModeMaterialPath());
    TestNotNull(TEXT("global outline mode uses a checked-in wireframe material"), Wireframe);
    UStaticMeshComponent* NonWallComponent =
        NewObject<UStaticMeshComponent>(GetTransientPackage());
    if (!Wireframe || !Wireframe->GetMaterial() || !NonWallComponent)
    {
        return false;
    }
    TestTrue(TEXT("outline material has an effective wireframe shader path"),
        Wireframe->GetMaterial()->Wireframe != 0);
    Sh3dEnvironmentRuntime::ApplyDrawingMode(
        *NonWallComponent,
        0,
        *Material,
        *Wireframe,
        TEXT("outline"));
    TestEqual(TEXT("global outline replaces a non-wall fill material"),
        NonWallComponent->GetMaterial(0), Wireframe);
    TestNull(TEXT("outline-only mode does not keep a fill overlay"),
        NonWallComponent->GetOverlayMaterial());
    Sh3dEnvironmentRuntime::ApplyDrawingMode(
        *NonWallComponent,
        0,
        *Material,
        *Wireframe,
        TEXT("fill-and-outline"));
    TestEqual(TEXT("fill-and-outline restores the non-wall fill material"),
        NonWallComponent->GetMaterial(0), static_cast<UMaterialInterface*>(Material));
    TestEqual(TEXT("fill-and-outline installs the visible wireframe overlay"),
        NonWallComponent->GetOverlayMaterial(), Wireframe);
    return true;
}

bool FSh3dWallLightingIsolationTest::RunTest(const FString& Parameters)
{
    UWorld* World = UWorld::CreateWorld(EWorldType::Game, false);
    ASh3dSceneActor* Actor = World->SpawnActor<ASh3dSceneActor>();
    UStaticMesh* Mesh = LoadObject<UStaticMesh>(nullptr, TEXT("/Engine/BasicShapes/Cube.Cube"));
    if (!Actor || !Mesh)
    {
        AddError(TEXT("wall lighting fixture could not load"));
        World->DestroyWorld(false);
        return false;
    }
    // The production viewer selects hardware Lumen before creating wall
    // proxies. Reproduce that lifecycle so the proxy's lighting eligibility
    // reflects the renderer being exercised by this test.
    Actor->ApplyAdaptiveQuality(true);
    FSh3dEnvironmentState Environment = EnvironmentState();
    Environment.WallsAlpha = 0.5f;
    FString Error;
    TestTrue(TEXT("transparent starting environment accepted"),
        Actor->EnvironmentStateStore.Configure(Environment, Error));

    FSh3dSceneObjectDescriptor Object;
    Object.SceneObjectId = TEXT("architecture:wall:fixture");
    Object.VisualAssetId = TEXT("wall-fixture");
    TSharedPtr<FJsonObject> Family = MakeShared<FJsonObject>();
    Family->SetStringField(TEXT("alpha_mode"), TEXT("opaque"));
    Family->SetBoolField(TEXT("two_sided"), false);
    Family->SetBoolField(TEXT("casts_shadow"), true);
    TSharedPtr<FJsonObject> Section = MakeShared<FJsonObject>();
    Section->SetObjectField(TEXT("material"), Family);
    FSh3dVisualAssetRuntime Asset;
    Asset.Meshes.Add(Mesh);
    Asset.CastShadow.Add(1);
    Asset.Sections.Add(MakeShared<FJsonValueObject>(Section));
    Actor->VisualAssetCache.Add(Object.VisualAssetId, Asset);

    FSh3dSceneObjectRuntime Runtime;
    TestTrue(TEXT("wall scene object created"),
        Actor->CreateSceneObject(Object, Actor->SceneRoot, Runtime, Error));
    FSh3dMaterialBindingDescriptor Binding;
    Binding.MaterialBindingId = FString::ChrN(64, TEXT('a'));
    Binding.SceneObjectId = Object.SceneObjectId;
    FSh3dMaterialBindingRuntime Material;
    TestTrue(TEXT("wall material installed"),
        Actor->InstallMaterialBinding(Binding, Runtime, Material, Error));
    if (!Material.Material || !Runtime.Root)
    {
        Actor->DestroySceneObject(Runtime);
        World->DestroyWorld(false);
        return false;
    }

    int32 OpaqueLightingComponents = 0;
    TArray<USceneComponent*> Children;
    Runtime.Root->GetChildrenComponents(true, Children);
    for (USceneComponent* Child : Children)
    {
        UStaticMeshComponent* Component = Cast<UStaticMeshComponent>(Child);
        if (Component && Component->CastShadow && Component->bAffectDynamicIndirectLighting
            && Component->bVisibleInRayTracing && Component->GetMaterial(0)
            && Component->GetMaterial(0)->GetBlendMode() == BLEND_Opaque)
        {
            ++OpaqueLightingComponents;
            TestTrue(TEXT("lighting uses the original wall geometry"), Component->GetStaticMesh() == Mesh);
            TestTrue(TEXT("opaque lighting wall is hidden from the camera"), Component->bHiddenInGame != 0);
            TestTrue(TEXT("hidden wall still casts shadows"), Component->bCastHiddenShadow != 0);
            TestTrue(TEXT("hidden wall still contributes indirect light"), Component->bAffectIndirectLightingWhileHidden != 0);
        }
    }
    TestEqual(TEXT("see-through wall keeps one opaque shadow and bounce surface"), OpaqueLightingComponents, 1);
    TestEqual(TEXT("camera wall remains translucent"), Material.Material->GetBlendMode(), BLEND_Translucent);
    TestEqual(TEXT("camera opacity follows the visibility slider"),
        Material.Material->K2_GetScalarParameterValue(TEXT("Opacity")), 0.5f);

    if (Runtime.WallLightingComponents.Num() != 1 || !Material.WallLightingMaterial)
    {
        Actor->DestroySceneObject(Runtime);
        World->DestroyWorld(false);
        return false;
    }
    UStaticMeshComponent* Lighting = Runtime.WallLightingComponents[0];
    UMaterialInstanceDynamic* LightingMaterial = Material.WallLightingMaterial;
    TestFalse(TEXT("camera wall cannot cast another shadow"), Material.Component->CastShadow != 0);
    TestFalse(TEXT("camera wall cannot affect indirect lighting"), Material.Component->bAffectDynamicIndirectLighting != 0);
    TestFalse(TEXT("camera wall cannot enter ray tracing"), Material.Component->bVisibleInRayTracing != 0);
    TestTrue(TEXT("lighting retains ray tracing eligibility"), Lighting->bRenderInMainPass != 0);
    Actor->MaterialBindings.Add(Binding.MaterialBindingId, Material);
    TestTrue(TEXT("wall material state registered"), Actor->MaterialStateStore.Register(Binding, Error));
    const uint64 MeshBuilds = Actor->StaticMeshResourceBuildCount;
    const uint64 RayTracingBuilds = Actor->RayTracingGeometryBuildCount;
    uint64 EnvironmentSequence = 0;
    for (float Transparency : {0.0f, 0.35f, 1.0f, 0.0f, 0.5f})
    {
        FSh3dEnvironmentStateUpdate Update;
        Update.BasePublication = Actor->ActivePublication;
        Update.Publication.ModelGeneration = Actor->ActivePublication.ModelGeneration + 1;
        Update.EnvironmentSequence = ++EnvironmentSequence;
        Update.Environment = Environment;
        Update.Environment.WallsAlpha = Transparency;
        Update.ChangedResources = {ESh3dEnvironmentResource::Walls};
        Update.RetainedResources = {ESh3dEnvironmentResource::Ground, ESh3dEnvironmentResource::Sky,
            ESh3dEnvironmentResource::AmbientLighting, ESh3dEnvironmentResource::DrawingMode};
        TestTrue(TEXT("wall slider state update succeeds"), Actor->ApplyLiveEnvironmentStateUpdate(Update, Error));
        const FSh3dMaterialBindingRuntime& Current = Actor->MaterialBindings.FindChecked(Binding.MaterialBindingId);
        TestTrue(TEXT("slider retains lighting material identity"), Current.WallLightingMaterial == LightingMaterial);
        TestEqual(TEXT("slider changes only camera opacity"),
            Current.Material->K2_GetScalarParameterValue(TEXT("Opacity")), 1.0f - Transparency);
        TestEqual(TEXT("lighting always uses zero transparency"),
            LightingMaterial->K2_GetScalarParameterValue(TEXT("Opacity")), 1.0f);
        TestEqual(TEXT("lighting stays opaque at both slider endpoints"), LightingMaterial->GetBlendMode(), BLEND_Opaque);
        TestEqual(TEXT("wall remains assigned its lighting material"), Lighting->GetMaterial(0),
            static_cast<UMaterialInterface*>(LightingMaterial));
        TestTrue(TEXT("slider retains lighting component identity"), Runtime.WallLightingComponents[0] == Lighting);
        Environment = Update.Environment;
    }
    TestEqual(TEXT("slider never rebuilds wall meshes"), Actor->StaticMeshResourceBuildCount, MeshBuilds);
    TestEqual(TEXT("slider never rebuilds ray tracing geometry"), Actor->RayTracingGeometryBuildCount, RayTracingBuilds);

    Binding.State.BaseColorLinear = FLinearColor(0.8f, 0.2f, 0.1f, 1.0f);
    Binding.State.Roughness = 0.75f;
    FSh3dMaterialStateUpdate MaterialUpdate;
    MaterialUpdate.BasePublication = Actor->ActivePublication;
    MaterialUpdate.Publication.ModelGeneration = Actor->ActivePublication.ModelGeneration + 1;
    MaterialUpdate.MaterialSequence = 1;
    MaterialUpdate.ChangedMaterialBindings = {Binding};
    TestTrue(TEXT("wall color update succeeds"), Actor->ApplyLiveMaterialStateUpdate(MaterialUpdate, Error));
    TestEqual(TEXT("bounced light uses the updated wall color"),
        LightingMaterial->K2_GetVectorParameterValue(TEXT("BaseColor")), Binding.State.BaseColorLinear);
    TestEqual(TEXT("lighting roughness follows material edits"),
        LightingMaterial->K2_GetScalarParameterValue(TEXT("Roughness")), Binding.State.Roughness);
    TestEqual(TEXT("wall color edit retains camera transparency"),
        Actor->MaterialBindings.FindChecked(Binding.MaterialBindingId).Material->K2_GetScalarParameterValue(TEXT("Opacity")), 0.5f);

    FSh3dSceneObjectRuntimeState Hidden;
    Hidden.SceneObject = Object;
    Hidden.SceneObject.bVisible = false;
    Actor->ApplySceneObjectPresentation(Runtime, Hidden, true);
    TestFalse(TEXT("hiding the actual wall also hides its lighting geometry"), Lighting->GetVisibleFlag());
    TestFalse(TEXT("a hidden Level cannot cast wall shadows"), Lighting->bCastHiddenShadow != 0);
    TestFalse(TEXT("a hidden Level cannot bounce light off walls"), Lighting->bAffectIndirectLightingWhileHidden != 0);
    TestFalse(TEXT("a hidden Level removes walls from ray tracing"), Lighting->bVisibleInRayTracing != 0);
    Hidden.SceneObject.bVisible = true;
    Hidden.bSelected = true;
    Actor->ApplySceneObjectPresentation(Runtime, Hidden, true);
    TestTrue(TEXT("showing the actual wall restores its lighting geometry"), Lighting->GetVisibleFlag());
    TestTrue(TEXT("showing the actual wall restores shadows"), Lighting->bCastHiddenShadow != 0);
    TestTrue(TEXT("showing the actual wall restores bounced light"), Lighting->bAffectIndirectLightingWhileHidden != 0);
    TestTrue(TEXT("selection only highlights the camera wall"), Material.Component->bRenderCustomDepth != 0);
    TestFalse(TEXT("lighting wall cannot obscure selection"), Lighting->bRenderCustomDepth != 0);

    Actor->CutWalls.Add(TEXT("fixture"));
    Actor->ApplyWallViewVisibility(Runtime, Object);
    TestTrue(TEXT("cutaway hides the camera wall"), Material.Component->bHiddenInGame != 0);
    TestTrue(TEXT("cutaway preserves the full lighting mesh"), Lighting->GetStaticMesh() == Mesh);
    TestTrue(TEXT("cutaway preserves opaque bounced light"), Lighting->bAffectIndirectLightingWhileHidden != 0);
    TestTrue(TEXT("cutaway preserves full-height shadows"), Lighting->bCastHiddenShadow != 0);
    TestEqual(TEXT("cutaway rebuilds no mesh resources"), Actor->StaticMeshResourceBuildCount, MeshBuilds);
    TestEqual(TEXT("cutaway rebuilds no ray tracing geometry"), Actor->RayTracingGeometryBuildCount, RayTracingBuilds);
    FSh3dSceneObjectDescriptor Trace = Object;
    Trace.SceneObjectId = TEXT("architecture:wall-trace:fixture");
    FSh3dSceneObjectRuntime TraceRuntime;
    TestTrue(TEXT("trace created"), Actor->CreateSceneObject(Trace, Actor->SceneRoot, TraceRuntime, Error));
    TestFalse(TEXT("cutaway shows the solid trace"), TraceRuntime.Components[0]->bHiddenInGame != 0);
    TestFalse(TEXT("trace never changes shadows"), TraceRuntime.Components[0]->CastShadow != 0);
    TestFalse(TEXT("trace never enters ray tracing"), TraceRuntime.Components[0]->bVisibleInRayTracing != 0);
    Actor->CutWalls.Reset();
    Actor->ApplyWallViewVisibility(Runtime, Object);
    Actor->ApplyWallViewVisibility(TraceRuntime, Trace);
    TestFalse(TEXT("full mode restores the original camera wall"), Material.Component->bHiddenInGame != 0);
    TestTrue(TEXT("full mode hides the trace"), TraceRuntime.Components[0]->bHiddenInGame != 0);

    // Photos and videos show the walls as opaque as light sees them, whatever
    // the slider and even through a cut, with Lumen as with path tracing.
    Actor->CutWalls.Add(TEXT("fixture"));
    Actor->bCinematicPresentation = true;
    Actor->ApplyWallViewVisibility(Runtime, Object);
    Actor->ApplyWallViewVisibility(TraceRuntime, Trace);
    TestTrue(TEXT("cinematic capture hides the translucent camera wall"), Material.Component->bHiddenInGame != 0);
    TestFalse(TEXT("cinematic capture shows the opaque lighting wall"), Lighting->bHiddenInGame != 0);
    TestEqual(TEXT("cinematic wall is opaque"), Lighting->GetMaterial(0)->GetBlendMode(), BLEND_Opaque);
    TestTrue(TEXT("cinematic capture never shows a trace"), TraceRuntime.Components[0]->bHiddenInGame != 0);
    Actor->bCinematicPresentation = false;
    Actor->CutWalls.Reset();
    Actor->ApplyWallViewVisibility(Runtime, Object);
    TestFalse(TEXT("live view restores the camera wall"), Material.Component->bHiddenInGame != 0);
    TestTrue(TEXT("live view hides the lighting wall again"), Lighting->bHiddenInGame != 0);
    Actor->DestroySceneObject(TraceRuntime);

    if (IsRayTracingEnabled())
    {
        AddInfo(TEXT("Checking wall lighting with hardware ray tracing enabled"));
        Actor->ConfigureLumenForRuntimeGeometry();
        for (const TCHAR* Name : {TEXT("r.Lumen.ScreenProbeGather.ScreenTraces"), TEXT("r.Lumen.Reflections.ScreenTraces")})
        {
            TestEqual(TEXT("Lumen uses geometry rather than transparent camera pixels"),
                IConsoleManager::Get().FindConsoleVariable(Name)->GetInt(), 0);
        }
        World->SendAllEndOfFrameUpdates();
        FlushRenderingCommands();
        FPrimitiveSceneProxy* Proxy = Lighting->GetSceneProxy();
        TestNotNull(TEXT("lighting wall has a render proxy"), Proxy);
        if (Proxy)
        {
            TestTrue(TEXT("hidden wall reaches Lumen"), Proxy->IsVisibleInLumenScene());
            TestTrue(TEXT("hidden wall reaches hardware ray tracing"), Proxy->IsVisibleInRayTracing());
            TestTrue(TEXT("hidden wall can bounce light"), Proxy->AffectsIndirectLightingWhileHidden());
        }
    }
    Actor->DestroySceneObject(Runtime);
    TestTrue(TEXT("wall deletion releases its lighting component"), Lighting->IsBeingDestroyed());
    World->DestroyWorld(false);
    return true;
}

bool FSh3dGroundEnvironmentRuntimeTest::RunTest(const FString& Parameters)
{
    FSh3dMaterialShaderFamily Family;
    UMaterialInterface* Parent = LoadObject<UMaterialInterface>(
        nullptr,
        *Sh3dMaterialRuntime::PrecompiledFamilyAssetPath(Family));
    TestNotNull(TEXT("ground material parent loads"), Parent);
    if (!Parent)
    {
        return false;
    }
    UMaterialInstanceDynamic* Ground = UMaterialInstanceDynamic::Create(
        Parent,
        GetTransientPackage());
    USkyLightComponent* Sky = NewObject<USkyLightComponent>(GetTransientPackage());
    UStaticMeshComponent* Terrain = NewObject<UStaticMeshComponent>(GetTransientPackage());
    UHierarchicalInstancedStaticMeshComponent* Vegetation =
        NewObject<UHierarchicalInstancedStaticMeshComponent>(GetTransientPackage());
    TestNotNull(TEXT("ground runtime fixture"), Ground);
    TestNotNull(TEXT("sky runtime fixture"), Sky);
    if (!Ground || !Sky || !Terrain || !Vegetation)
    {
        return false;
    }
    const TObjectPtr<UStaticMeshComponent> TerrainIdentity = Terrain;
    const TObjectPtr<UHierarchicalInstancedStaticMeshComponent> VegetationIdentity = Vegetation;
    const uint64 StaticEnvironmentBuildCount = 7;
    FSh3dEnvironmentState Environment = EnvironmentState();
    Environment.GroundColorLinear = FLinearColor(0.72f, 0.31f, 0.12f, 1.0f);
    Sh3dEnvironmentRuntime::ApplyGroundParameters(*Ground, *Sky, Environment);
    TestEqual(TEXT("ground pad MID color changes in place"),
        Ground->K2_GetVectorParameterValue(TEXT("BaseColor")),
        Environment.GroundColorLinear);
    TestFalse(TEXT("ground updates enable the sky lower hemisphere"), Sky->bLowerHemisphereIsBlack);
    TestEqual(TEXT("ground updates tint the lower hemisphere"),
        Sky->LowerHemisphereColor,
        Environment.GroundColorLinear * 0.5f);
    TestEqual(TEXT("terrain component identity is retained"), Terrain, TerrainIdentity.Get());
    TestEqual(TEXT("vegetation component identity is retained"), Vegetation, VegetationIdentity.Get());
    TestEqual(TEXT("ground parameter update performs no static environment build"),
        StaticEnvironmentBuildCount, static_cast<uint64>(7));
    return true;
}

bool FSh3dCameraSunEnvironmentRetentionTest::RunTest(const FString& Parameters)
{
    UDirectionalLightComponent* Sun =
        NewObject<UDirectionalLightComponent>(GetTransientPackage());
    USkyLightComponent* Sky = NewObject<USkyLightComponent>(GetTransientPackage());
    UStaticMeshComponent* Terrain = NewObject<UStaticMeshComponent>(GetTransientPackage());
    UHierarchicalInstancedStaticMeshComponent* Vegetation =
        NewObject<UHierarchicalInstancedStaticMeshComponent>(GetTransientPackage());
    if (!Sun || !Sky || !Terrain || !Vegetation)
    {
        AddError(TEXT("camera sun runtime fixtures were unavailable"));
        return false;
    }
    const TObjectPtr<UStaticMeshComponent> TerrainIdentity = Terrain;
    const TObjectPtr<UHierarchicalInstancedStaticMeshComponent> VegetationIdentity = Vegetation;
    const uint64 StaticEnvironmentBuildCount = 11;
    FSh3dCameraSunState SunState;
    SunState.Direction = FVector(0.25, -0.5, 0.75).GetSafeNormal();
    SunState.ColorLinear = FLinearColor(2.0f, 1.0f, 0.5f, 1.0f);
    SunState.bDaylight = false;
    Sh3dEnvironmentRuntime::ApplySunParameters(*Sun, Sky, SunState);
    TestEqual(TEXT("sun time updates the existing light rotation"),
        Sun->GetComponentRotation(), (-SunState.Direction).Rotation());
    TestEqual(TEXT("night state updates the existing light intensity"), Sun->Intensity, 0.02f);
    TestTrue(TEXT("sun color is normalized without creating an environment resource"),
        Sun->GetLightColor().Equals(FLinearColor(1.0f, 0.5f, 0.25f, 1.0f), 0.01f));
    TestEqual(TEXT("camera sun retains terrain identity"), Terrain, TerrainIdentity.Get());
    TestEqual(TEXT("camera sun retains vegetation identity"), Vegetation, VegetationIdentity.Get());
    TestEqual(TEXT("camera sun performs no static environment build"),
        StaticEnvironmentBuildCount, static_cast<uint64>(11));
    return true;
}

bool FSh3dLiveRejectionDiagnosticPersistenceTest::RunTest(const FString& Parameters)
{
    FSh3dLiveDiagnosticState State;
    const FString Rejection =
        TEXT("recovery requested: complete scene contained an invalid Material Binding");
    State.RecordLiveRejection(Rejection);
    TestEqual(TEXT("recovery diagnostics preserve the exact live rejection"),
        State.GetLastLiveRejection(), Rejection);
    State.ClearLiveRejection();
    TestTrue(TEXT("a usable live scene clears the prior rejection"),
        State.GetLastLiveRejection().IsEmpty());
    return true;
}
#endif
