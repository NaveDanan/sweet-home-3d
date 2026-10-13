#include "Sh3dLiveBridge.h"
#include "Sh3dSceneActor.h"
#include "Sh3dSurroundingsVegetation.h"
#include "Sh3dBootstrapLibrary.h"

#if WITH_DEV_AUTOMATION_TESTS
#include "Components/HierarchicalInstancedStaticMeshComponent.h"
#include "Components/StaticMeshComponent.h"
#include "Dom/JsonObject.h"
#include "Engine/StaticMesh.h"
#include "Engine/World.h"
#include "Materials/Material.h"
#include "Materials/MaterialInstanceDynamic.h"
#include "Misc/AutomationTest.h"
#include "MeshCardBuild.h"
#include "MeshCardRepresentation.h"
#include "StaticMeshResources.h"
#include "UObject/Package.h"

namespace
{
TSharedPtr<FJsonObject> VegetationEnvironment()
{
    auto Environment = MakeShared<FJsonObject>();
    const TArray<TSharedPtr<FJsonValue>> Color{
        MakeShared<FJsonValueNumber>(0.5), MakeShared<FJsonValueNumber>(0.5),
        MakeShared<FJsonValueNumber>(0.5)};
    Environment->SetArrayField(TEXT("sky_color_linear"), Color);
    Environment->SetArrayField(TEXT("light_color_linear"), Color);
    Environment->SetArrayField(TEXT("ground_color_linear"), Color);
    Environment->SetStringField(TEXT("surroundings_preset"), TEXT("subron"));
    return Environment;
}

TSharedPtr<FJsonValue> TreeInstance(const TCHAR* Id, const TCHAR* Key, double Scale)
{
    auto Instance = MakeShared<FJsonObject>();
    Instance->SetStringField(TEXT("id"), Id);
    Instance->SetStringField(TEXT("resource_key"), Key);
    Instance->SetArrayField(TEXT("position_cm"), {
        MakeShared<FJsonValueNumber>(-420.0), MakeShared<FJsonValueNumber>(1040.0),
        MakeShared<FJsonValueNumber>(12.5)});
    Instance->SetNumberField(TEXT("yaw_radians"), UE_PI / 2.0);
    Instance->SetNumberField(TEXT("scale"), Scale);
    return MakeShared<FJsonValueObject>(Instance);
}

UHierarchicalInstancedStaticMeshComponent* ExplicitTrees(ASh3dSceneActor& Actor, UStaticMesh& Mesh)
{
    TArray<UHierarchicalInstancedStaticMeshComponent*> Components;
    Actor.GetComponents(Components);
    for (auto* Component : Components)
    {
        if (Component->GetStaticMesh() == &Mesh) return Component;
    }
    return nullptr;
}
}

IMPLEMENT_SIMPLE_AUTOMATION_TEST(FSh3dExplicitSurroundingsVegetationTest,
    "SweetHome3D.LiveViewport.Environment.ExplicitVegetationUsesCookedHismBeforeSubronReturn",
    EAutomationTestFlags::EditorContext | EAutomationTestFlags::EngineFilter)

bool FSh3dExplicitSurroundingsVegetationTest::RunTest(const FString& Parameters)
{
    auto* Mesh = LoadObject<UStaticMesh>(nullptr,
        TEXT("/Game/Environment/ReferenceVegetation/SM_SH3D_NaniteBroadleafTree.SM_SH3D_NaniteBroadleafTree"));
    TestNotNull(TEXT("shipped whole-tree asset is available"), Mesh);
    if (!Mesh) return false;
    TestTrue(TEXT("whole tree has built Nanite resources"), Mesh->HasValidNaniteData());
    for (const auto& Slot : Mesh->GetStaticMaterials())
    {
        UMaterialInterface* Material = Slot.MaterialInterface;
        if (TestNotNull(TEXT("actual tree section retains its authored material"), Material))
        {
            TestTrue(TEXT("tree section persists Nanite shader usage before game launch"), Material->GetUsageByFlag(MATUSAGE_Nanite));
            TestTrue(TEXT("tree section persists HISM shader usage before game launch"), Material->GetUsageByFlag(MATUSAGE_InstancedStaticMeshes));
        }
    }
    for (const TCHAR* Name : {TEXT("Terrain"), TEXT("Rock"), TEXT("Canopy")})
    {
        const FString Path = FString::Printf(TEXT("/Game/Materials/M_SH3D_%s.M_SH3D_%s"), Name, Name);
        UMaterial* Material = LoadObject<UMaterial>(nullptr, *Path);
        if (TestNotNull(TEXT("procedural Nanite material exists"), Material))
            TestTrue(TEXT("procedural material persists Nanite usage before game launch"), Material->GetUsageByFlag(MATUSAGE_Nanite));
    }
    const int32 CardCount = USh3dBootstrapLibrary::FinishLumenMeshCardBuild(Mesh);
    AddInfo(FString::Printf(TEXT("Actual imported tree Lumen capture cards=%d"), CardCount));
    TestTrue(TEXT("actual imported tree has bounded nonempty Lumen card inputs"),
        CardCount > 0 && CardCount <= 32);
    TestTrue(TEXT("native tree retains hardware ray tracing support"), Mesh->bSupportRayTracing);
    if (CardCount > 0)
    {
        const auto* Cards = Mesh->GetRenderData()->LODResources[0].CardRepresentationData;
        TestTrue(TEXT("actual imported card bounds are finite"),
            Cards->MeshCardsBuildData.Bounds.IsValid
                && !Cards->MeshCardsBuildData.Bounds.Min.ContainsNaN()
                && !Cards->MeshCardsBuildData.Bounds.Max.ContainsNaN());
        TestTrue(TEXT("leaf-dominated tree cards were built from two-sided foliage materials"),
            Cards->MeshCardsBuildData.bMostlyTwoSided);
    }
    const auto Bounds = Mesh->GetBounds();
    AddInfo(FString::Printf(TEXT("Actual tree bounds min=%s max=%s"),
        *(Bounds.Origin - Bounds.BoxExtent).ToString(), *(Bounds.Origin + Bounds.BoxExtent).ToString()));
    TestTrue(TEXT("native tree ground root is zero centimetres"),
        FMath::IsNearlyZero(Bounds.Origin.Z - Bounds.BoxExtent.Z, 0.01));
    TestTrue(TEXT("native tree retains its source natural height"),
        FMath::IsNearlyEqual(Bounds.BoxExtent.Z * 2.0, 456.403748, 0.02));
    UWorld* World = UWorld::CreateWorld(EWorldType::Game, false);
    auto* Actor = World->SpawnActor<ASh3dSceneActor>();
    if (!Actor) { World->DestroyWorld(false); return false; }
    TestTrue(TEXT("scene actor is a static world origin for static environment attachments"),
        Actor->GetRootComponent()->Mobility == EComponentMobility::Static);
    USceneComponent* Staging = Actor->CreateLiveStagingRoot();
    TestTrue(TEXT("production staging root is registered, static and attached to the fixed world root"),
        Staging->IsRegistered() && Staging->Mobility == EComponentMobility::Static
        && Staging->GetAttachParent() == Actor->GetRootComponent());
    USceneComponent* Movable = NewObject<USceneComponent>(Actor);
    Movable->SetMobility(EComponentMobility::Movable);
    Movable->SetupAttachment(Staging);
    Movable->RegisterComponent();
    TestTrue(TEXT("static staging root accepts a registered movable child"),
        Movable->GetAttachParent() == Staging && Movable->Mobility == EComponentMobility::Movable);
    Movable->DestroyComponent();
    Staging->DestroyComponent();
    Actor->bEnvironmentShadowsEnabled = true;
    auto Environment = VegetationEnvironment();
    Environment->SetArrayField(TEXT("surroundings_vegetation_instances"), {
        TreeInstance(TEXT("west-tree-0"), TEXT("broadleaf-tree-small-02"), 1.5),
        TreeInstance(TEXT("west-tree-1"), TEXT("broadleaf-tree-small-02"), 0.8)});
    Actor->CreateAtmosphere(Environment);
    auto* Trees = ExplicitTrees(*Actor, *Mesh);
    TestNotNull(TEXT("explicit trees survive geometry-owned surroundings early return"), Trees);
    if (Trees)
    {
        TestTrue(TEXT("registered static tree actually attaches to scene root"), Trees->GetAttachParent() == Actor->GetRootComponent());
        TestEqual(TEXT("both authored instances share one HISM"), Trees->GetInstanceCount(), 2);
        TestTrue(TEXT("explicit surroundings retain occluding shadows"), Trees->CastShadow);
        TestFalse(TEXT("actual cooked tree uses Nanite"), Trees->bDisallowNanite);
        FTransform Instance;
        TestTrue(TEXT("first instance transform is available"), Trees->GetInstanceTransform(0, Instance));
        TestTrue(TEXT("Home plan axes remain native XY"),
            Instance.GetLocation().Equals(FVector(-420.0, 1040.0,
                12.5 - (Mesh->GetBounds().Origin.Z - Mesh->GetBounds().BoxExtent.Z) * 1.5), 0.01));
        TestTrue(TEXT("uniform scale uses the whole cooked tree"),
            Instance.GetScale3D().Equals(FVector(1.5), 0.001));
        TestTrue(TEXT("positive yaw maps local X onto native Y"),
            Instance.GetRotation().RotateVector(FVector::XAxisVector).Equals(FVector::YAxisVector, 0.001));
        const auto BuildsBeforeSky = Actor->StaticEnvironmentResourceBuildCount;
        FSh3dEnvironmentState SkyChange;
        SkyChange.SkyColorLinear = FLinearColor(0.2f, 0.4f, 0.8f);
        Actor->ApplyEnvironmentResources(SkyChange, {ESh3dEnvironmentResource::Sky});
        TestTrue(TEXT("sky updates retain the actual tree component"), ExplicitTrees(*Actor, *Mesh) == Trees);
        TestEqual(TEXT("sky updates do not rebuild tree resources"),
            Actor->StaticEnvironmentResourceBuildCount, BuildsBeforeSky);
    }
    Actor->ClearEnvironment();
    Environment->SetStringField(TEXT("surroundings_preset"), TEXT("authored"));
    Actor->CreateAtmosphere(Environment);
    TestNotNull(TEXT("authored surroundings retain explicit native vegetation"), ExplicitTrees(*Actor, *Mesh));
    TestNotNull(TEXT("authored surroundings retain the flat ground pad"), Actor->EnvironmentGround.Get());
    if (Actor->EnvironmentGround)
        TestTrue(TEXT("registered static ground actually attaches to scene root"),
            Actor->EnvironmentGround->GetAttachParent() == Actor->GetRootComponent());
    TestNotNull(TEXT("authored surroundings retain the physical sun"), Actor->AtmosphericSun.Get());
    TestFalse(TEXT("authored surroundings omit procedural terrain"), Actor->bTerrainNaniteActive);
    TestFalse(TEXT("authored surroundings omit procedural rock ring"), Actor->bRockNaniteActive);
    TestFalse(TEXT("authored surroundings omit procedural sphere canopies"), Actor->bCanopyNaniteActive);
    Actor->ClearEnvironment();
    Environment->SetStringField(TEXT("surroundings_preset"), TEXT("default"));
    Actor->CreateAtmosphere(Environment);
    int32 StaticMeshes = 0;
    for (const auto& Component : Actor->EnvironmentComponents)
    {
        if (auto* StaticMesh = Cast<UStaticMeshComponent>(Component))
        {
            ++StaticMeshes;
            TestTrue(TEXT("every registered procedural/static environment mesh has its intended attachment"),
                StaticMesh->GetAttachParent() == Actor->GetRootComponent());
        }
    }
    TestTrue(TEXT("procedural attachment control includes terrain, rocks, canopy, trunk and ground"), StaticMeshes >= 5);
    Actor->ClearEnvironment();
    Environment->SetBoolField(TEXT("hide_surroundings"), true);
    Actor->CreateAtmosphere(Environment);
    TestNull(TEXT("hide surroundings suppresses explicit trees even with subron"), ExplicitTrees(*Actor, *Mesh));
    Actor->ClearEnvironment();
    Environment->SetBoolField(TEXT("hide_surroundings"), false);
    Environment->RemoveField(TEXT("surroundings_vegetation_instances"));
    Actor->CreateAtmosphere(Environment);
    TestNull(TEXT("legacy scene defaults to no explicit instances"), ExplicitTrees(*Actor, *Mesh));
    Actor->ClearEnvironment();
    Environment->SetArrayField(TEXT("surroundings_vegetation_instances"), {
        TreeInstance(TEXT("valid"), TEXT("broadleaf-tree-small-02"), 1.0),
        TreeInstance(TEXT("invalid"), TEXT("untrusted-arbitrary-asset-path"), 1.0)});
    Actor->CreateAtmosphere(Environment);
    TestNull(TEXT("unknown key cannot load paths or partially install the batch"), ExplicitTrees(*Actor, *Mesh));
    World->DestroyWorld(false);
    return true;
}

IMPLEMENT_SIMPLE_AUTOMATION_TEST(FSh3dVegetationGeometryStateTest,
    "SweetHome3D.LiveViewport.Environment.VegetationPlacementRequiresGeometryPublication",
    EAutomationTestFlags::EditorContext | EAutomationTestFlags::EngineFilter)

bool FSh3dVegetationGeometryStateTest::RunTest(const FString& Parameters)
{
    FSh3dEnvironmentState Initial;
    Initial.SurroundingsVegetationInstances.Add({TEXT("west-tree-0"),
        TEXT("broadleaf-tree-small-02"), FVector(-420, 1040, 0), 0.28f, 1.0f});
    FSh3dEnvironmentStateStore Store;
    FString Error;
    TestTrue(TEXT("valid explicit instance configures"), Store.Configure(Initial, Error));
    auto Sky = Initial;
    Sky.SkyColorLinear = FLinearColor(0.3f, 0.5f, 0.7f);
    TestTrue(TEXT("sky uniform update retains explicit placements"), Store.ApplyUpdate(1, Sky,
        {ESh3dEnvironmentResource::Sky}, {ESh3dEnvironmentResource::Ground,
            ESh3dEnvironmentResource::AmbientLighting, ESh3dEnvironmentResource::Walls,
            ESh3dEnvironmentResource::DrawingMode}, Error));
    auto Moved = Sky;
    Moved.SurroundingsVegetationInstances[0].PositionCm.Z = 30.0;
    TestFalse(TEXT("instance movement changes environment identity"), Initial == Moved);
    TestFalse(TEXT("uniform environment update cannot move static surroundings"), Store.ApplyUpdate(2, Moved,
        {}, {ESh3dEnvironmentResource::Ground, ESh3dEnvironmentResource::Sky,
            ESh3dEnvironmentResource::AmbientLighting, ESh3dEnvironmentResource::Walls,
            ESh3dEnvironmentResource::DrawingMode}, Error));
    FSh3dEnvironmentState Current;
    Store.Find(Current);
    TestEqual(TEXT("rejected movement retains ground placement"),
        Current.SurroundingsVegetationInstances[0].PositionCm.Z, 0.0);
    auto Invalid = Initial;
    Invalid.SurroundingsVegetationInstances[0].ResourceKey = TEXT("arbitrary-asset-path");
    TestFalse(TEXT("unshipped resource key is rejected before scene install"), Store.Configure(Invalid, Error));
    Invalid = Initial;
    Invalid.SurroundingsVegetationInstances[0].Scale = -1.0f;
    TestFalse(TEXT("mirrored or zero scale is invalid"), Store.Configure(Invalid, Error));
    Invalid = Initial;
    const auto Duplicate = Invalid.SurroundingsVegetationInstances[0];
    Invalid.SurroundingsVegetationInstances.Add(Duplicate);
    TestFalse(TEXT("duplicate stable instance IDs are invalid"), Store.Configure(Invalid, Error));
    return true;
}

IMPLEMENT_SIMPLE_AUTOMATION_TEST(FSh3dVegetationJsonParserTest,
    "SweetHome3D.LiveViewport.Environment.VegetationParserRejectsInvalidTypedBatches",
    EAutomationTestFlags::EditorContext | EAutomationTestFlags::EngineFilter)

bool FSh3dVegetationJsonParserTest::RunTest(const FString& Parameters)
{
    auto Environment = VegetationEnvironment();
    TArray<FSh3dSurroundingsVegetationInstance> Instances;
    FString Error;
    TestTrue(TEXT("omitted field defaults empty"), Sh3dSurroundingsVegetation::Parse(*Environment, Instances, Error));
    TestTrue(TEXT("omitted field has no instances"), Instances.IsEmpty());
    Environment->SetArrayField(TEXT("surroundings_vegetation_instances"), {
        TreeInstance(TEXT("tree"), TEXT("broadleaf-tree-small-02"), 1.0)});
    TestTrue(TEXT("valid typed instance parses"), Sh3dSurroundingsVegetation::Parse(*Environment, Instances, Error));
    TestEqual(TEXT("valid typed batch retains all instances"), Instances.Num(), 1);
    Environment->SetStringField(TEXT("surroundings_vegetation_instances"), TEXT("not-an-array"));
    TestFalse(TEXT("incorrect field type rejects safely"), Sh3dSurroundingsVegetation::Parse(*Environment, Instances, Error));
    TestTrue(TEXT("failed parse cannot leave a partial installation"), Instances.IsEmpty());
    Environment->SetArrayField(TEXT("surroundings_vegetation_instances"), {
        TreeInstance(TEXT("valid"), TEXT("broadleaf-tree-small-02"), 1.0),
        TreeInstance(TEXT("invalid"), TEXT("broadleaf-tree-small-02"), 0.0)});
    TestFalse(TEXT("zero scale rejects the entire batch"), Sh3dSurroundingsVegetation::Parse(*Environment, Instances, Error));
    TestTrue(TEXT("valid prefix is not exposed after rejected batch"), Instances.IsEmpty());
    return true;
}

IMPLEMENT_SIMPLE_AUTOMATION_TEST(FSh3dOpticalParentAssetsTest,
    "SweetHome3D.LiveViewport.Material.OpticalParentsUseThinTranslucentShading",
    EAutomationTestFlags::EditorContext | EAutomationTestFlags::EngineFilter)

bool FSh3dOpticalParentAssetsTest::RunTest(const FString& Parameters)
{
    for (const bool bTwoSided : {false, true})
    {
        FSh3dMaterialShaderFamily Family{ESh3dMaterialAlphaMode::Translucent, bTwoSided, false, true};
        auto* Parent = LoadObject<UMaterialInterface>(nullptr,
            *Sh3dMaterialRuntime::PrecompiledFamilyAssetPath(Family));
        TestNotNull(TEXT("precompiled optical parent is available"), Parent);
        if (!Parent) continue;
        TestTrue(TEXT("optical parent uses actual thin transmission"),
            Parent->GetMaterial()->GetShadingModels().HasShadingModel(MSM_ThinTranslucent));
        TestEqual(TEXT("optical parent retains translucent blend"), Parent->GetBlendMode(), BLEND_Translucent);
        TestEqual(TEXT("optical parent has requested sidedness"), Parent->IsTwoSided(), bTwoSided);
        auto* Material = UMaterialInstanceDynamic::Create(Parent, GetTransientPackage());
        FSh3dMaterialState State;
        State.Opacity = 0.5f;
        State.BaseColorLinear = FLinearColor(0.7f, 0.9f, 1.0f, 0.5f);
        Sh3dMaterialRuntime::ApplyState(*Material, State, nullptr);
        TestEqual(TEXT("optical instance retains authored transmission control"),
            Material->K2_GetScalarParameterValue(TEXT("Opacity")), 0.5f);
        TestEqual(TEXT("optical instance retains authored glass tint"),
            Material->K2_GetVectorParameterValue(TEXT("BaseColor")), State.BaseColorLinear);
    }
    return true;
}
#endif
