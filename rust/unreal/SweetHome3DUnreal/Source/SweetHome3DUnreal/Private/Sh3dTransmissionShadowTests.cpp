#include "Sh3dSceneActor.h"

#if WITH_DEV_AUTOMATION_TESTS
#include "Components/StaticMeshComponent.h"
#include "Dom/JsonObject.h"
#include "Engine/World.h"
#include "HAL/IConsoleManager.h"
#include "Materials/Material.h"
#include "Materials/MaterialInstanceDynamic.h"
#include "Misc/AutomationTest.h"
#include "Misc/CommandLine.h"

namespace
{
struct FTransmissionTrialScope
{
    FString CommandLine = FCommandLine::Get();
    IConsoleVariable* Variable = IConsoleManager::Get().FindConsoleVariable(TEXT("r.RayTracing.Shadows.Translucency"));
    int32 Value = Variable ? Variable->GetInt() : 0;
    ~FTransmissionTrialScope()
    {
        FCommandLine::Set(*CommandLine);
        if (Variable) Variable->Set(Value, ECVF_SetByCode);
    }
};
}

IMPLEMENT_SIMPLE_AUTOMATION_TEST(FSh3dRayTranslucentShadowTrialTest,
    "SweetHome3D.LiveViewport.TransmissionShadows.OptInPreservesOpticalAndNoShadowFamilies",
    EAutomationTestFlags::EditorContext | EAutomationTestFlags::EngineFilter)

bool FSh3dRayTranslucentShadowTrialTest::RunTest(const FString& Parameters)
{
    FTransmissionTrialScope Scope;
    if (!TestNotNull(TEXT("engine exposes real translucent RT visibility gate"), Scope.Variable)) return false;
    const TArray<FSh3dMaterialShaderFamily> Families = {
        {ESh3dMaterialAlphaMode::Translucent, false, false, false},
        {ESh3dMaterialAlphaMode::Translucent, true, false, true},
        {ESh3dMaterialAlphaMode::Opaque, false, true, false},
        {ESh3dMaterialAlphaMode::Translucent, true, false, false},
        {ESh3dMaterialAlphaMode::Masked, true, true, false},
        {ESh3dMaterialAlphaMode::Opaque, false, false, false}};
    const float Vertices[] = {
        0, 0, 0, 0, 0, 1, 0, 0,
        100, 0, 0, 0, 0, 1, 1, 0,
        100, 100, 0, 0, 0, 1, 1, 1,
        0, 100, 0, 0, 0, 1, 0, 1};
    const uint32 Indices[] = {0, 2, 1, 0, 3, 2};
    FSh3dLivePayload Geometry;
    Geometry.LogicalName = TEXT("transmission-card.bin");
    Geometry.Bytes.Append(reinterpret_cast<const uint8*>(Vertices), sizeof(Vertices));
    Geometry.Bytes.Append(reinterpret_cast<const uint8*>(Indices), sizeof(Indices));
    if (!TestTrue(TEXT("fixture hashes real geometry"),
        Sh3dLiveBridgeProtocol::ComputeSha256(Geometry.Bytes, Geometry.PayloadSha256))) return false;
    FSh3dVisualAssetDescriptor Asset;
    Asset.VisualAssetId = FString::ChrN(64, TEXT('a'));
    Asset.GeometryRevision = Geometry.PayloadSha256;
    Asset.GeometryFile = Geometry.LogicalName;
    for (const FSh3dMaterialShaderFamily& Family : Families)
    {
        auto JsonFamily = MakeShared<FJsonObject>();
        JsonFamily->SetStringField(TEXT("alpha_mode"), Family.AlphaMode == ESh3dMaterialAlphaMode::Translucent
            ? TEXT("translucent") : Family.AlphaMode == ESh3dMaterialAlphaMode::Masked ? TEXT("masked") : TEXT("opaque"));
        JsonFamily->SetBoolField(TEXT("two_sided"), Family.bTwoSided);
        JsonFamily->SetBoolField(TEXT("casts_shadow"), Family.bCastsShadow);
        JsonFamily->SetBoolField(TEXT("thin_translucent"), Family.bThinTranslucent);
        auto Section = MakeShared<FJsonObject>();
        Section->SetObjectField(TEXT("family"), JsonFamily);
        Section->SetStringField(TEXT("name"), TEXT("typed-shadow-control"));
        Section->SetNumberField(TEXT("vertex_count"), 4);
        Section->SetNumberField(TEXT("index_count"), 6);
        Section->SetNumberField(TEXT("vertex_byte_offset"), 0);
        Section->SetNumberField(TEXT("index_byte_offset"), sizeof(Vertices));
        Asset.Sections.Add(MakeShared<FJsonValueObject>(Section));
    }
    TMap<FString, FSh3dLivePayload> Payloads;
    Payloads.Add(Geometry.LogicalName, Geometry);
    for (bool bTrial : {false, true})
    {
        Scope.Variable->Set(0, ECVF_SetByCode);
        FCommandLine::Set(bTrial ? TEXT("-Sh3dRayTranslucentShadowTrial") : TEXT(""));
        UWorld* World = UWorld::CreateWorld(EWorldType::Game, false);
        ASh3dSceneActor* Actor = World->SpawnActor<ASh3dSceneActor>();
        if (!TestNotNull(TEXT("actual importer scene exists"), Actor))
        {
            World->DestroyWorld(false);
            return false;
        }
        Actor->ConfigureRayTranslucentShadowTrial();
        TestEqual(TEXT("command-line gate is opt-in"), Actor->bRayTranslucentShadowTrial, bTrial);
        TestEqual(TEXT("opt-in opens RT visibility cvar; default leaves it alone"), Scope.Variable->GetInt(), bTrial ? 1 : 0);
        FString Error;
        if (!TestTrue(TEXT("production asset builder caches distinct shadow classes"),
            Actor->EnsureVisualAsset(Asset, Actor->SceneRoot, Payloads, Error)))
        {
            AddError(Error);
            World->DestroyWorld(false);
            return false;
        }
        FSh3dSceneObjectDescriptor Object;
        Object.SceneObjectId = TEXT("furniture:transmission-control");
        Object.VisualAssetId = Asset.VisualAssetId;
        FSh3dSceneObjectRuntime Runtime;
        if (!TestTrue(TEXT("production cache recreates real components"),
            Actor->CreateSceneObject(Object, Actor->SceneRoot, Runtime, Error)))
        {
            AddError(Error);
            World->DestroyWorld(false);
            return false;
        }
        TestEqual(TEXT("default has two classes; trial adds only transmission class"), Runtime.Components.Num(), bTrial ? 3 : 2);
        Actor->SceneObjects.Add(Object.SceneObjectId, Runtime);
        UStaticMeshComponent* FabricComponent = nullptr;
        for (int32 Index = 0; Index < Families.Num(); ++Index)
        {
            FSh3dMaterialBindingDescriptor Binding;
            Binding.MaterialBindingId = FString::Printf(TEXT("shadow-control-%d"), Index);
            Binding.SceneObjectId = Object.SceneObjectId;
            Binding.SectionIndex = Index;
            Binding.Family = Families[Index];
            Binding.State.Opacity = Index == 0 || Index == 3 ? 0.62f : Index == 1 ? 0.08f : 1.0f;
            FSh3dMaterialBindingRuntime Installed;
            if (!TestTrue(TEXT("production material-slot mapping resolves all three classes"),
                Actor->InstallMaterialBinding(Binding, Runtime, Installed, Error)))
            {
                AddError(Error);
                World->DestroyWorld(false);
                return false;
            }
            const bool bFabric = Index == 0 || Index == 3;
            const bool bStandard = Index == 2 || Index == 4;
            TestEqual(TEXT("only eligible typed translucent components gain shadow casting"),
                bool(Installed.Component->CastShadow), bStandard || (bTrial && bFabric));
            TestEqual(TEXT("actual parent opens RT only for the opt-in non-thin family"),
                Installed.Material->CastsRayTracedShadows(), bTrial && bFabric ? true : Index != 0 && Index != 1 && Index != 3);
            if (bFabric)
            {
                float Opacity = 0;
                Installed.Material->GetScalarParameterValue(FMaterialParameterInfo(TEXT("Opacity")), Opacity);
                TestEqual(TEXT("authored uniform opacity remains 0.62"), Opacity, 0.62f);
                UMaterial* ParentBefore = Installed.Material->GetMaterial();
                UStaticMeshComponent* ComponentBefore = Installed.Component;
                const int32 SlotBefore = Installed.MaterialSlot;
                FSh3dMaterialState Edited = Binding.State;
                Edited.Opacity = 0.4f;
                Actor->ApplyMaterialState(*Installed.Material, Edited);
                Installed.Material->GetScalarParameterValue(FMaterialParameterInfo(TEXT("Opacity")), Opacity);
                TestEqual(TEXT("real state application updates scalar transmission"), Opacity, 0.4f);
                Actor->ApplyMaterialState(*Installed.Material, Binding.State);
                Installed.Material->GetScalarParameterValue(FMaterialParameterInfo(TEXT("Opacity")), Opacity);
                TestEqual(TEXT("scalar state recovery restores authored transmission"), Opacity, 0.62f);
                TestEqual(TEXT("scalar edits retain component identity"), Installed.Component.Get(), ComponentBefore);
                TestEqual(TEXT("scalar edits retain material parent identity"), Installed.Material->GetMaterial(), ParentBefore);
                TestEqual(TEXT("scalar edits retain exact material slot"), Installed.MaterialSlot, SlotBefore);
                TestEqual(TEXT("parent retains non-thin translucent shading"), Installed.Material->GetBlendMode(), BLEND_Translucent);
                if (FabricComponent) TestEqual(TEXT("two-sided variants share the transmission class"), Installed.Component.Get(), FabricComponent);
                FabricComponent = Installed.Component;
                if (bTrial)
                {
                    TestEqual(TEXT("scalar transmission control adds no refraction/caustic term"),
                        static_cast<ERefractionMode>(Installed.Material->GetMaterial()->RefractionMethod), RM_None);
                    TestFalse(TEXT("transmission does not enter distance-field lighting"), bool(Installed.Component->bAffectDistanceFieldLighting));
                    TestFalse(TEXT("transmission does not become an opaque indirect-lighting card"), bool(Installed.Component->bAffectDynamicIndirectLighting));
                    TestFalse(TEXT("contact shadows cannot turn transmission into an opaque blocker"), bool(Installed.Component->bCastContactShadow));
                    TestFalse(TEXT("unsupported Fourier-map flag remains disabled"), bool(Installed.Component->bCastVolumetricTranslucentShadow));
                }
            }
            TestTrue(TEXT("trial leaves typed wire descriptor unchanged"), Installed.Descriptor.Family == Binding.Family);
            Actor->MaterialBindings.Add(Binding.MaterialBindingId, Installed);
        }
        TestEqual(TEXT("legacy/environment non-thin material path is preserved"),
            Actor->MaterialFamilyAssetPath(Families[0], false), Sh3dMaterialRuntime::PrecompiledFamilyAssetPath(Families[0]));
        auto LegacySection = MakeShared<FJsonObject>(*Asset.Sections[0]->AsObject());
        LegacySection->RemoveField(TEXT("family"));
        auto LegacyMaterial = MakeShared<FJsonObject>();
        LegacyMaterial->SetStringField(TEXT("alpha_mode"), TEXT("translucent"));
        LegacyMaterial->SetBoolField(TEXT("two_sided"), false);
        LegacyMaterial->SetNumberField(TEXT("opacity"), 0.62);
        LegacyMaterial->SetNumberField(TEXT("roughness"), 0.65);
        LegacyMaterial->SetNumberField(TEXT("specular"), 0.5);
        LegacyMaterial->SetNumberField(TEXT("metallic"), 0.0);
        LegacyMaterial->SetArrayField(TEXT("base_color_linear"), {
            MakeShared<FJsonValueNumber>(1.0), MakeShared<FJsonValueNumber>(1.0),
            MakeShared<FJsonValueNumber>(1.0), MakeShared<FJsonValueNumber>(0.62)});
        LegacySection->SetObjectField(TEXT("material"), LegacyMaterial);
        FSh3dMeshGroup LegacyGroup;
        if (TestTrue(TEXT("legacy/environment material builds through its original path"),
            Actor->BuildMeshGroup(LegacyGroup, Actor->SceneRoot, TEXT("legacy-water-control"), true,
                {MakeShared<FJsonValueObject>(LegacySection)}, Geometry.Bytes)))
        {
            TestEqual(TEXT("legacy water-like sheet retains one non-shadow primitive"), LegacyGroup.Components.Num(), 1);
            UStaticMeshComponent* LegacyComponent = Cast<UStaticMeshComponent>(LegacyGroup.Components[0]);
            TestFalse(TEXT("legacy water-like primitive still casts no shadows"), bool(LegacyComponent->CastShadow));
            TestFalse(TEXT("legacy water-like parent still casts no RT shadows"), LegacyComponent->GetMaterial(0)->CastsRayTracedShadows());
        }
        Actor->DestroyGroup(LegacyGroup);
        Actor->bLegacyOpticalGlass = true;
        FSh3dMaterialShaderFamily LegacyOptical = Families[1];
        LegacyOptical.bThinTranslucent = false;
        TestEqual(TEXT("optical legacy override never enters transmission trial"),
            Actor->MaterialFamilyAssetPath(Families[1]), Sh3dMaterialRuntime::PrecompiledFamilyAssetPath(LegacyOptical));
        FJsonObject Telemetry;
        Actor->AppendRayTranslucentShadowTelemetry(Telemetry);
        TestEqual(TEXT("telemetry preserves declared trial bit"), Telemetry.GetBoolField(TEXT("ray_translucent_shadow_trial")), bTrial);
        TestEqual(TEXT("telemetry counts only two eligible bindings"), Telemetry.GetNumberField(TEXT("ray_translucent_shadow_eligible_bindings")), 2.0);
        TestEqual(TEXT("telemetry confirms actual loaded shadow-enabled parents"), Telemetry.GetNumberField(TEXT("ray_translucent_shadow_parent_bindings")), bTrial ? 2.0 : 0.0);
        TestEqual(TEXT("telemetry confirms actual component gates"), Telemetry.GetNumberField(TEXT("ray_translucent_shadow_enabled_bindings")), bTrial ? 2.0 : 0.0);
        TestEqual(TEXT("telemetry counts unique transmission primitive"), Telemetry.GetNumberField(TEXT("ray_translucent_shadow_components")), bTrial ? 1.0 : 0.0);
        World->DestroyWorld(false);
    }
    return true;
}
#endif
