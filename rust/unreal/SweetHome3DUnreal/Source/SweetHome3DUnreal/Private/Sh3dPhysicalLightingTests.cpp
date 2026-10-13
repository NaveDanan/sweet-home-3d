#include "Sh3dSceneActor.h"

#if WITH_DEV_AUTOMATION_TESTS
#include "Components/DirectionalLightComponent.h"
#include "Components/PointLightComponent.h"
#include "Components/PostProcessComponent.h"
#include "Dom/JsonObject.h"
#include "Engine/World.h"
#include "Misc/AutomationTest.h"

IMPLEMENT_SIMPLE_AUTOMATION_TEST(FSh3dPhysicalSunDirectionalFillTest,
    "SweetHome3D.LiveViewport.Light.PhysicalSunRetainsAuthoredLightsAndExcludesSyntheticFill",
    EAutomationTestFlags::EditorContext | EAutomationTestFlags::EngineFilter)

bool FSh3dPhysicalSunDirectionalFillTest::RunTest(const FString& Parameters)
{
    UWorld* World = UWorld::CreateWorld(EWorldType::Game, false);
    auto* Actor = World->SpawnActor<ASh3dSceneActor>();
    if (!Actor) { World->DestroyWorld(false); return false; }
    Actor->bLumenHitLightingActive = true;
    auto Environment = MakeShared<FJsonObject>();
    const TArray<TSharedPtr<FJsonValue>> White{MakeShared<FJsonValueNumber>(1.0),
        MakeShared<FJsonValueNumber>(1.0), MakeShared<FJsonValueNumber>(1.0)};
    Environment->SetArrayField(TEXT("ground_color_linear"), White);
    Environment->SetArrayField(TEXT("sky_color_linear"), White);
    Environment->SetArrayField(TEXT("light_color_linear"), White);
    Environment->SetStringField(TEXT("surroundings_preset"), TEXT("subron"));
    Actor->CreateAtmosphere(Environment);
    TestNotNull(TEXT("physical camera sun is available"), Actor->AtmosphericSun.Get());
    if (Actor->AtmosphericSun)
    {
        TestTrue(TEXT("camera sun owns the atmosphere role"), Actor->AtmosphericSun->bAtmosphereSunLight);
        TestEqual(TEXT("camera sun wins translucent and fog forward-light selection"),
            Actor->AtmosphericSun->ForwardShadingPriority, 1);
    }
    const auto Light = [](const FString& Id, ESh3dLightKind Kind)
    {
        FSh3dLightDescriptor Result;
        Result.LightId = Id;
        Result.OwnerId = TEXT("fixture:environment");
        Result.Kind = Kind;
        Result.Intensity = 1.0f;
        Result.ColorLinear = FLinearColor::White;
        if (Kind == ESh3dLightKind::Directional) Result.Direction = FVector(-0.2, -0.8, -1.0);
        if (Kind == ESh3dLightKind::Point) Result.PositionCm = FVector(12, 8, 250);
        return Result;
    };
    TArray<FSh3dLightDescriptor> Lights;
    for (int32 Index = 0; Index < 4; ++Index)
    {
        Lights.Add(Light(FString::Printf(TEXT("scene-light:directional:%d"), Index), ESh3dLightKind::Directional));
    }
    Lights.Add(Light(TEXT("authored:directional:key"), ESh3dLightKind::Directional));
    Lights.Add(Light(TEXT("authored:point:pendant"), ESh3dLightKind::Point));
    Lights.Add(Light(TEXT("authored:ambient:room"), ESh3dLightKind::Ambient));
    Lights.Add(Light(TEXT("scene-light:directional:4"), ESh3dLightKind::Directional));
    FString Error;
    TestTrue(TEXT("canonical light registry configures"), Actor->LightStateStore.ConfigureStable(Lights, Error));
    TestTrue(TEXT("native physical lights configure"), Actor->ConfigureLiveLights(Lights, Error));
    for (int32 Index = 0; Index < 4; ++Index)
    {
        TestNull(TEXT("known shadowless fill has no native component on physical Lumen path"),
            Actor->StableLights.FindChecked(Lights[Index].LightId).Component.Get());
    }
    auto* AuthoredDirectional = Cast<UDirectionalLightComponent>(
        Actor->StableLights.FindChecked(TEXT("authored:directional:key")).Component.Get());
    TestNotNull(TEXT("authored directional light remains rendered"), AuthoredDirectional);
    if (AuthoredDirectional)
    {
        TestFalse(TEXT("authored directional light does not steal the camera atmosphere role"),
            AuthoredDirectional->bAtmosphereSunLight);
        TestEqual(TEXT("authored directional priority remains below the physical sun"),
            AuthoredDirectional->ForwardShadingPriority, 0);
    }
    TestNotNull(TEXT("authored pendant remains rendered"),
        Cast<UPointLightComponent>(Actor->StableLights.FindChecked(TEXT("authored:point:pendant")).Component.Get()));
    TestNotNull(TEXT("a nearby ID outside the four reserved fills remains rendered"),
        Actor->StableLights.FindChecked(TEXT("scene-light:directional:4")).Component.Get());
    TestEqual(TEXT("all descriptor identities remain addressable"), Actor->StableLights.Num(), 8);

    Actor->ActivePublication = {1, FString::ChrN(64, TEXT('a'))};
    FSh3dLightStateUpdate Update;
    Update.MessageSequence = 1;
    Update.LightSequence = 1;
    Update.BasePublication = Actor->ActivePublication;
    Update.Publication = {2, FString::ChrN(64, TEXT('b'))};
    auto Changed = Lights[0];
    Changed.Intensity = 2.0f;
    Update.UpsertedLights.Add(Changed);
    for (int32 Index = 1; Index < Lights.Num(); ++Index) Update.RetainedLightIds.Add(Lights[Index].LightId);
    TestTrue(TEXT("synthetic descriptor updates still acknowledge atomically"),
        Actor->ApplyLiveLightStateUpdate(Update, Error));
    TestNull(TEXT("a descriptor update cannot recreate the excluded fill"),
        Actor->StableLights.FindChecked(Changed.LightId).Component.Get());
    TestEqual(TEXT("excluded descriptor state is retained"),
        Actor->StableLights.FindChecked(Changed.LightId).Descriptor.Intensity, 2.0f);
    TestTrue(TEXT("unrelated authored directional component is retained"),
        Actor->StableLights.FindChecked(TEXT("authored:directional:key")).Component.Get() == AuthoredDirectional);

    Actor->bLegacyDirectionalFill = true;
    TestTrue(TEXT("diagnostic legacy lights configure"), Actor->ConfigureLiveLights(Lights, Error));
    TestNotNull(TEXT("explicit legacy opt-in restores known fill"),
        Actor->StableLights.FindChecked(Lights[0].LightId).Component.Get());
    Actor->bLegacyDirectionalFill = false;
    Actor->bLumenHitLightingActive = false;
    TestTrue(TEXT("software fallback lights configure"), Actor->ConfigureLiveLights(Lights, Error));
    TestNotNull(TEXT("software fallback keeps its existing directional illumination"),
        Actor->StableLights.FindChecked(Lights[0].LightId).Component.Get());
    World->DestroyWorld(false);
    return true;
}

IMPLEMENT_SIMPLE_AUTOMATION_TEST(FSh3dPhysicalDaylightExposureTest,
    "SweetHome3D.LiveViewport.Light.PhysicalDaylightTrialPairsLuxAndExposure",
    EAutomationTestFlags::EditorContext | EAutomationTestFlags::EngineFilter)

bool FSh3dPhysicalDaylightExposureTest::RunTest(const FString& Parameters)
{
    UWorld* World = UWorld::CreateWorld(EWorldType::Game, false);
    auto* Actor = World->SpawnActor<ASh3dSceneActor>();
    if (!Actor) { World->DestroyWorld(false); return false; }
    Actor->bPhysicalDaylight = true;
    auto Environment = MakeShared<FJsonObject>();
    const TArray<TSharedPtr<FJsonValue>> White{MakeShared<FJsonValueNumber>(1.0),
        MakeShared<FJsonValueNumber>(1.0), MakeShared<FJsonValueNumber>(1.0)};
    Environment->SetArrayField(TEXT("ground_color_linear"), White);
    Environment->SetArrayField(TEXT("sky_color_linear"), White);
    Environment->SetArrayField(TEXT("light_color_linear"), White);
    Environment->SetStringField(TEXT("surroundings_preset"), TEXT("authored"));
    Actor->CreateAtmosphere(Environment);
    TestNotNull(TEXT("physical sun exists"), Actor->AtmosphericSun.Get());
    TestNotNull(TEXT("physical exposure exists"), Actor->EnvironmentPostProcess.Get());
    if (Actor->AtmosphericSun && Actor->EnvironmentPostProcess)
    {
        FSh3dCameraSunState Sun;
        Sun.Direction = FVector(0.2, 0.9, 0.387).GetSafeNormal();
        Sun.ColorLinear = FLinearColor(0.8f, 0.9f, 1.0f);
        Sun.bDaylight = true;
        Actor->ApplyCameraSunState(Sun);
        TestEqual(TEXT("solar illuminance is photometric"), Actor->AtmosphericSun->Intensity, 120000.0f);
        TestFalse(TEXT("atmospheric RGB is not tinted again by temperature"), Actor->AtmosphericSun->bUseTemperature);
        const auto& Exposure = Actor->EnvironmentPostProcess->Settings;
        TestEqual(TEXT("interior lower exposure limit"), Exposure.AutoExposureMinBrightness, -4.0f);
        TestEqual(TEXT("exterior upper exposure limit"), Exposure.AutoExposureMaxBrightness, 20.0f);
        TestEqual(TEXT("histogram retains bright daylight"), Exposure.HistogramLogMax, 20.0f);
        Sun.bDaylight = false;
        Actor->ApplyCameraSunState(Sun);
        TestEqual(TEXT("night keeps existing behavior"), Actor->AtmosphericSun->Intensity, 0.02f);
        // The default remains a controlled baseline until multi-view review.
        Sh3dEnvironmentRuntime::ApplySunParameters(*Actor->AtmosphericSun, nullptr, Sun, false);
        Sun.bDaylight = true;
        Sh3dEnvironmentRuntime::ApplySunParameters(*Actor->AtmosphericSun, nullptr, Sun, false);
        TestEqual(TEXT("legacy day illuminance is preserved"), Actor->AtmosphericSun->Intensity, 8.0f);
    }
    World->DestroyWorld(false);
    return true;
}
#endif
