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
struct FOpticsTrialScope
{
    FString CommandLine = FCommandLine::Get();
    TArray<TPair<IConsoleVariable*, int32>> Values;
    FOpticsTrialScope()
    {
        for (const TCHAR* Name : {TEXT("r.RayTracedTranslucency.Allowed"),
            TEXT("r.RayTracedTranslucency.UseRayTracedRefraction"),
            TEXT("r.RayTracedTranslucency.ForceOpaque"),
            TEXT("r.RayTracedTranslucency.MaxPrimaryHitEvents"),
            TEXT("r.RayTracedTranslucency.MaxSecondaryHitEvents")})
        {
            IConsoleVariable* Variable = IConsoleManager::Get().FindConsoleVariable(Name);
            if (Variable) Values.Emplace(Variable, Variable->GetInt());
        }
    }
    ~FOpticsTrialScope()
    {
        FCommandLine::Set(*CommandLine);
        for (const auto& Value : Values) Value.Key->Set(Value.Value, ECVF_SetByCode);
    }
};
}

IMPLEMENT_SIMPLE_AUTOMATION_TEST(FSh3dAuthoredOpticalSurfaceTest,
    "SweetHome3D.LiveViewport.Optics.AuthoredIorParentsComposeWithLegacyAndShadowFamilies",
    EAutomationTestFlags::EditorContext | EAutomationTestFlags::EngineFilter)

bool FSh3dAuthoredOpticalSurfaceTest::RunTest(const FString& Parameters)
{
    FOpticsTrialScope Scope;
    TestEqual(TEXT("installed5.8 exposes all new ray-translucency controls"), Scope.Values.Num(), 5);
    const TArray<FSh3dMaterialShaderFamily> Families = {
        {ESh3dMaterialAlphaMode::Translucent, false, false, false, ESh3dOpticalSurface::Solid},
        {ESh3dMaterialAlphaMode::Translucent, false, false, true, ESh3dOpticalSurface::Thin},
        {ESh3dMaterialAlphaMode::Translucent, true, false, true},
        {ESh3dMaterialAlphaMode::Translucent, true, false, false},
        {ESh3dMaterialAlphaMode::Masked, true, true, false},
        {ESh3dMaterialAlphaMode::Opaque, false, true, false},
        {ESh3dMaterialAlphaMode::Opaque, false, false, false}};
    const float Vertices[] = {0,0,0, 0,0,1, 0,0, 100,0,0, 0,0,1, 1,0,
        100,100,0, 0,0,1, 1,1, 0,100,0, 0,0,1, 0,1};
    const uint32 Indices[] = {0,2,1, 0,3,2};
    FSh3dLivePayload Geometry;
    Geometry.LogicalName = TEXT("authored-optics-card.bin");
    Geometry.Bytes.Append(reinterpret_cast<const uint8*>(Vertices), sizeof(Vertices));
    Geometry.Bytes.Append(reinterpret_cast<const uint8*>(Indices), sizeof(Indices));
    if (!TestTrue(TEXT("real geometry is content addressed"),
        Sh3dLiveBridgeProtocol::ComputeSha256(Geometry.Bytes, Geometry.PayloadSha256))) return false;
    FSh3dVisualAssetDescriptor Asset;
    Asset.VisualAssetId = FString::ChrN(64, TEXT('c'));
    Asset.GeometryRevision = Geometry.PayloadSha256;
    Asset.GeometryFile = Geometry.LogicalName;
    for (const auto& Family : Families)
    {
        auto JsonFamily = MakeShared<FJsonObject>();
        JsonFamily->SetStringField(TEXT("alpha_mode"), Family.AlphaMode == ESh3dMaterialAlphaMode::Translucent
            ? TEXT("translucent") : Family.AlphaMode == ESh3dMaterialAlphaMode::Masked ? TEXT("masked") : TEXT("opaque"));
        JsonFamily->SetBoolField(TEXT("two_sided"), Family.bTwoSided);
        JsonFamily->SetBoolField(TEXT("casts_shadow"), Family.bCastsShadow);
        JsonFamily->SetBoolField(TEXT("thin_translucent"), Family.bThinTranslucent);
        if (Family.OpticalSurface != ESh3dOpticalSurface::None)
            JsonFamily->SetStringField(TEXT("optical_surface"), Family.OpticalSurface == ESh3dOpticalSurface::Solid ? TEXT("solid") : TEXT("thin"));
        auto Section = MakeShared<FJsonObject>();
        Section->SetObjectField(TEXT("family"), JsonFamily);
        Section->SetStringField(TEXT("name"), TEXT("mixed-optics"));
        Section->SetNumberField(TEXT("vertex_count"), 4);
        Section->SetNumberField(TEXT("index_count"), 6);
        Section->SetNumberField(TEXT("vertex_byte_offset"), 0);
        Section->SetNumberField(TEXT("index_byte_offset"), sizeof(Vertices));
        Asset.Sections.Add(MakeShared<FJsonValueObject>(Section));
    }
    TMap<FString, FSh3dLivePayload> Payloads;
    Payloads.Add(Geometry.LogicalName, Geometry);
    {
        FJsonObject JsonFamily;
        FJsonObject JsonState;
        JsonFamily.SetField(TEXT("optical_surface"), MakeShared<FJsonValueNull>());
        JsonState.SetField(TEXT("index_of_refraction"), MakeShared<FJsonValueNull>());
        FSh3dMaterialBindingDescriptor Parsed;
        Parsed.Family = Families[3];
        Parsed.State.Opacity = .24f;
        TestTrue(TEXT("null optional mode is absent like Rust Option"),
            Sh3dMaterialRuntime::ParseOpticalFamily(JsonFamily, Parsed.Family));
        TestTrue(TEXT("null optional Ni is absent like Rust Option"),
            Sh3dMaterialRuntime::ParseOpticalState(JsonState, Parsed.State));
        TestTrue(TEXT("paired null optics preserve a valid legacy binding"), Sh3dMaterialRuntime::IsValidBinding(Parsed));
        JsonFamily.SetStringField(TEXT("optical_surface"), TEXT("solid"));
        TestTrue(TEXT("typed solid mode parses"), Sh3dMaterialRuntime::ParseOpticalFamily(JsonFamily, Parsed.Family));
        TestFalse(TEXT("mode present with null Ni remains invalid"), Sh3dMaterialRuntime::IsValidBinding(Parsed));
        JsonFamily.SetField(TEXT("optical_surface"), MakeShared<FJsonValueNull>());
        JsonState.SetNumberField(TEXT("index_of_refraction"), 1.5);
        Sh3dMaterialRuntime::ParseOpticalFamily(JsonFamily, Parsed.Family);
        Sh3dMaterialRuntime::ParseOpticalState(JsonState, Parsed.State);
        TestFalse(TEXT("null mode with present Ni remains invalid"), Sh3dMaterialRuntime::IsValidBinding(Parsed));
    }
    for (const bool bTrial : {false, true})
    {
        FCommandLine::Set(bTrial ? TEXT("-Sh3dSolidOpticsTrial -Sh3dRayTranslucentShadowTrial") : TEXT(""));
        for (const auto& Value : Scope.Values) Value.Key->Set(Value.Value, ECVF_SetByCode);
        UWorld* World = UWorld::CreateWorld(EWorldType::Game, false);
        auto* Actor = World->SpawnActor<ASh3dSceneActor>();
        if (!Actor) { World->DestroyWorld(false); return false; }
        Actor->ConfigureSolidOpticsTrial();
        TestEqual(TEXT("actual trial flag is explicit"), Actor->bSolidOpticsTrial, bTrial);
        for (const auto& Value : Scope.Values)
        {
            const FString Name = IConsoleManager::Get().FindConsoleObjectName(Value.Key);
            const int32 Expected = !bTrial ? Value.Value : Name.EndsWith(TEXT("MaxPrimaryHitEvents")) ? 8
                : Name.EndsWith(TEXT("MaxSecondaryHitEvents")) ? 4 : Name.EndsWith(TEXT("ForceOpaque")) ? 0 : 1;
            TestEqual(TEXT("default preserves cvar; trial requests actual new engine path"), Value.Key->GetInt(), Expected);
        }
        Actor->bRayTranslucentShadowTrial = bTrial;
        FString Error;
        if (!TestTrue(TEXT("production asset cache builds mixed section families"), Actor->EnsureVisualAsset(Asset, Actor->SceneRoot, Payloads, Error)))
        { AddError(Error); World->DestroyWorld(false); return false; }
        FSh3dSceneObjectDescriptor Object;
        Object.SceneObjectId = TEXT("furniture:authored-optics-control");
        Object.VisualAssetId = Asset.VisualAssetId;
        FSh3dSceneObjectRuntime Runtime;
        if (!TestTrue(TEXT("production importer recreates actual components"), Actor->CreateSceneObject(Object, Actor->SceneRoot, Runtime, Error)))
        { AddError(Error); World->DestroyWorld(false); return false; }
        Actor->SceneObjects.Add(Object.SceneObjectId, Runtime);
        for (int32 Index = 0; Index < Families.Num(); ++Index)
        {
            FSh3dMaterialBindingDescriptor Binding;
            Binding.MaterialBindingId = FString::Printf(TEXT("optical-state-%d"), Index);
            Binding.SceneObjectId = Object.SceneObjectId;
            Binding.SectionIndex = Index;
            Binding.Family = Families[Index];
            Binding.State.Opacity = Index < 4 ? .24f : 1.0f;
            Binding.State.bHasIndexOfRefraction = Index < 2;
            Binding.State.IndexOfRefraction = 1.5f;
            TestTrue(TEXT("mode and IOR form a valid typed binding"), Sh3dMaterialRuntime::IsValidBinding(Binding));
            FSh3dMaterialBindingRuntime Installed;
            if (!TestTrue(TEXT("actual material slots resolve mixed classes"), Actor->InstallMaterialBinding(Binding, Runtime, Installed, Error)))
            { AddError(Error); World->DestroyWorld(false); return false; }
            const UMaterial* Parent = Installed.Material->GetMaterial();
            if (Index < 2)
            {
                TestEqual(TEXT("solid has actual IOR refraction; thin has no volume bending"),
                    static_cast<ERefractionMode>(Parent->RefractionMethod), Index == 0 ? RM_IndexOfRefraction : RM_None);
                TestEqual(TEXT("explicit solid uses DefaultLit; explicit thin uses ThinTranslucent"),
                    Parent->GetShadingModels().HasShadingModel(MSM_ThinTranslucent), Index == 1);
                TestFalse(TEXT("optical glass is excluded from the independent cloth shadow policy"), bool(Installed.Component->CastShadow));
                TestFalse(TEXT("new optical parent does not cast opaque RT shadows"), Installed.Material->CastsRayTracedShadows());
                UStaticMeshComponent* Component = Installed.Component;
                const int32 Slot = Installed.MaterialSlot;
                for (const float Ior : {1.5f, 1.33f, 1.5f})
                {
                    Binding.State.IndexOfRefraction = Ior;
                    Actor->ApplyMaterialState(*Installed.Material, Binding.State);
                    float ActualIor = 0;
                    TestTrue(TEXT("actual parent exposes Ni scalar"), Installed.Material->GetScalarParameterValue(FMaterialParameterInfo(TEXT("IndexOfRefraction")), ActualIor));
                    TestEqual(TEXT("state updates and recovery install exact authored Ni"), ActualIor, Ior);
                    TestTrue(TEXT("Ni state update retains component and material slot"), Installed.Component == Component && Installed.MaterialSlot == Slot);
                }
            }
            else
            {
                TestEqual(TEXT("unannotated legacy parent path stays exact"),
                    Parent->GetPathName(), Actor->MaterialFamilyAssetPath(Families[Index]));
            }
            Actor->MaterialBindings.Add(Binding.MaterialBindingId, Installed);
        }
        FJsonObject Status;
        Actor->AppendSolidOpticsTelemetry(Status);
        TestEqual(TEXT("telemetry identifies one authored solid"), Status.GetNumberField(TEXT("authored_solid_optical_bindings")), 1.0);
        TestEqual(TEXT("telemetry identifies one authored thin sheet"), Status.GetNumberField(TEXT("authored_thin_optical_bindings")), 1.0);
        TestEqual(TEXT("telemetry verifies loaded actual IOR parent"), Status.GetNumberField(TEXT("authored_ior_refraction_parent_bindings")), 1.0);
        FSh3dMaterialBindingDescriptor Bad;
        Bad.Family = Families[0];
        Bad.State.Opacity = .24f;
        TestFalse(TEXT("explicit optics without Ni is invalid"), Sh3dMaterialRuntime::IsValidBinding(Bad));
        Bad.State.bHasIndexOfRefraction = true;
        Bad.State.IndexOfRefraction = .9f;
        TestFalse(TEXT("invalid Ni is rejected"), Sh3dMaterialRuntime::IsValidBinding(Bad));
        Bad.State.IndexOfRefraction = 1.5f;
        Bad.State.Opacity = 1.0f;
        TestFalse(TEXT("opaque d1 cannot silently become solid glass"), Sh3dMaterialRuntime::IsValidBinding(Bad));
        Bad.State.Opacity = .24f;
        Bad.Family.bThinTranslucent = true;
        TestFalse(TEXT("contradictory thin and solid intents are rejected"), Sh3dMaterialRuntime::IsValidBinding(Bad));
        {
            auto Compatibility = MakeShared<FJsonObject>();
            Compatibility->SetStringField(TEXT("alpha_mode"), TEXT("translucent"));
            Compatibility->SetBoolField(TEXT("two_sided"), false);
            Compatibility->SetBoolField(TEXT("thin_translucent"), false);
            Compatibility->SetNumberField(TEXT("opacity"), .24);
            Compatibility->SetNumberField(TEXT("roughness"), .04);
            Compatibility->SetNumberField(TEXT("specular"), .5);
            Compatibility->SetNumberField(TEXT("metallic"), 0);
            Compatibility->SetArrayField(TEXT("base_color_linear"), {
                MakeShared<FJsonValueNumber>(.9), MakeShared<FJsonValueNumber>(.94),
                MakeShared<FJsonValueNumber>(.96), MakeShared<FJsonValueNumber>(.24)});
            auto Optical = MakeShared<FJsonObject>();
            Optical->SetStringField(TEXT("mode"), TEXT("solid"));
            Optical->SetNumberField(TEXT("index_of_refraction"), 1.5);
            Compatibility->SetObjectField(TEXT("optical_surface"), Optical);
            auto CompatibilitySection = MakeShared<FJsonObject>(*Asset.Sections[0]->AsObject());
            CompatibilitySection->RemoveField(TEXT("family"));
            CompatibilitySection->SetObjectField(TEXT("material"), Compatibility);
            auto GroupJson = MakeShared<FJsonObject>();
            GroupJson->SetStringField(TEXT("key"), TEXT("compatibility-optics-control"));
            GroupJson->SetArrayField(TEXT("sections"), {MakeShared<FJsonValueObject>(CompatibilitySection)});
            FSh3dLiveSceneOffer Wrapped;
            Wrapped.SceneFormatVersion = 4;
            Wrapped.Scene = MakeShared<FJsonObject>();
            Wrapped.Scene->SetNumberField(TEXT("protocol_version"), 4);
            Wrapped.Scene->SetStringField(TEXT("geometry_file"), Geometry.LogicalName);
            Wrapped.Scene->SetArrayField(TEXT("groups"), {MakeShared<FJsonValueObject>(GroupJson)});
            Wrapped.Payloads = Payloads;
            const FSh3dLivePayload* ValidatedGeometry = nullptr;
            FString CompatibilityError;
            TestTrue(TEXT("wrapped world-space format4 validates before resource installation"),
                Actor->ValidateLiveScene(Wrapped, ValidatedGeometry, CompatibilityError));
            TestTrue(TEXT("wrapper consumes its authoritative geometry payload"), ValidatedGeometry == Wrapped.Payloads.Find(Geometry.LogicalName));
            Wrapped.SceneFormatVersion = 3;
            Wrapped.Scene->SetNumberField(TEXT("protocol_version"), 3);
            TestFalse(TEXT("compatibility optics cannot enter a format3 wrapper"),
                Actor->ValidateLiveScene(Wrapped, ValidatedGeometry, CompatibilityError));
            Wrapped.SceneFormatVersion = 4;
            Wrapped.Scene->SetNumberField(TEXT("protocol_version"), 4);
            FSh3dMeshGroup CompatibilityGroup;
            if (TestTrue(TEXT("real legacy mesh path builds explicit optics"),
                Actor->BuildMeshGroup(CompatibilityGroup, Actor->SceneRoot, TEXT("compatibility-solid"), true,
                    {MakeShared<FJsonValueObject>(CompatibilitySection)}, Geometry.Bytes)))
            {
                TestEqual(TEXT("compatibility solid retains one non-shadow component"), CompatibilityGroup.Components.Num(), 1);
                UStaticMeshComponent* Component = Cast<UStaticMeshComponent>(CompatibilityGroup.Components[0]);
                UMaterialInstanceDynamic* Material = Component ? Cast<UMaterialInstanceDynamic>(Component->GetMaterial(0)) : nullptr;
                if (TestNotNull(TEXT("compatibility mesh installs actual dynamic material"), Material))
                {
                    TestEqual(TEXT("compatibility solid uses the same explicit typed parent"),
                        Material->GetMaterial()->GetPathName(), Sh3dMaterialRuntime::PrecompiledFamilyAssetPath(Families[0]));
                    float Ior = 0;
                    TestTrue(TEXT("compatibility Ni is consumed by actual parent"),
                        Material->GetScalarParameterValue(FMaterialParameterInfo(TEXT("IndexOfRefraction")), Ior));
                    TestEqual(TEXT("compatibility parent receives exact Ni"), Ior, 1.5f);
                    TestFalse(TEXT("compatibility optics stays excluded from cloth shadow trial"), bool(Component->CastShadow));
                    Optical->SetNumberField(TEXT("index_of_refraction"), 1.33);
                    UMaterialInstanceDynamic* Changed = Cast<UMaterialInstanceDynamic>(Actor->CreateMaterial(Compatibility));
                    TestTrue(TEXT("different compatibility Ni cannot collapse material cache entries"), Changed && Changed != Material);
                    if (Changed)
                    {
                        Changed->GetScalarParameterValue(FMaterialParameterInfo(TEXT("IndexOfRefraction")), Ior);
                        TestEqual(TEXT("new compatibility state installs updated Ni"), Ior, 1.33f);
                    }
                }
            }
            Actor->DestroyGroup(CompatibilityGroup);
            Optical->SetField(TEXT("index_of_refraction"), MakeShared<FJsonValueNull>());
            TestFalse(TEXT("null Ni inside present descriptor rejects before installation"),
                Actor->ValidateLiveScene(Wrapped, ValidatedGeometry, CompatibilityError));
            TestNull(TEXT("direct material construction cannot silently ignore invalid optics"), Actor->CreateMaterial(Compatibility));
            Optical->SetNumberField(TEXT("index_of_refraction"), .9);
            TestFalse(TEXT("compatibility out-of-range Ni rejects before installation"),
                Actor->ValidateLiveScene(Wrapped, ValidatedGeometry, CompatibilityError));
            Optical->SetNumberField(TEXT("index_of_refraction"), 1.5);
            Compatibility->SetNumberField(TEXT("opacity"), 1.0);
            TestFalse(TEXT("compatibility opaque alpha cannot opt into solid glass"),
                Actor->ValidateLiveScene(Wrapped, ValidatedGeometry, CompatibilityError));
            Compatibility->SetNumberField(TEXT("opacity"), .24);
            Optical->SetStringField(TEXT("mode"), TEXT("unsupported"));
            TestFalse(TEXT("unknown compatibility optical mode rejects before installation"),
                Actor->ValidateLiveScene(Wrapped, ValidatedGeometry, CompatibilityError));
            Optical->SetStringField(TEXT("mode"), TEXT("thin"));
            Compatibility->SetBoolField(TEXT("thin_translucent"), true);
            Actor->bLegacyOpticalGlass = true;
            UMaterialInstanceDynamic* Thin = Cast<UMaterialInstanceDynamic>(Actor->CreateMaterial(Compatibility));
            if (TestNotNull(TEXT("compatibility explicit thin constructs actual parent"), Thin))
            {
                TestEqual(TEXT("legacy optical override cannot erase explicit compatibility thin intent"),
                    Thin->GetMaterial()->GetPathName(), Sh3dMaterialRuntime::PrecompiledFamilyAssetPath(Families[1]));
            }
            Actor->bLegacyOpticalGlass = false;
            Compatibility->SetField(TEXT("optical_surface"), MakeShared<FJsonValueNull>());
            UMaterialInstanceDynamic* Legacy = Cast<UMaterialInstanceDynamic>(Actor->CreateMaterial(Compatibility));
            if (TestNotNull(TEXT("compatibility optional null retains legacy material"), Legacy))
            {
                FSh3dMaterialShaderFamily LegacyFamily = Families[1];
                LegacyFamily.OpticalSurface = ESh3dOpticalSurface::None;
                TestEqual(TEXT("compatibility optional null preserves legacy thin parent"),
                    Legacy->GetMaterial()->GetPathName(), Sh3dMaterialRuntime::PrecompiledFamilyAssetPath(LegacyFamily));
            }
        }
        Actor->ActiveSceneFormatVersion = 3;
        FSh3dMaterialStateUpdate WrongFormat;
        WrongFormat.SceneFormatVersion = 4;
        TestFalse(TEXT("a scalar update cannot introduce format4 on format3"), Actor->ApplyLiveMaterialStateUpdate(WrongFormat, Error));
        FSh3dGeometryUpdate WrongGeometry;
        WrongGeometry.SceneFormatVersion = 4;
        TestFalse(TEXT("a targeted update cannot introduce format4 on format3"), Actor->ApplyLiveGeometryUpdate(MoveTemp(WrongGeometry), Error));
        World->DestroyWorld(false);
    }
    return true;
}
#endif
