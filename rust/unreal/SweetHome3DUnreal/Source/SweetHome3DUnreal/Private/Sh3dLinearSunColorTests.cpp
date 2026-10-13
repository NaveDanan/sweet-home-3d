#include "Sh3dSceneActor.h"

#if WITH_DEV_AUTOMATION_TESTS
#include "Components/DirectionalLightComponent.h"
#include "Components/PostProcessComponent.h"
#include "Components/SkyLightComponent.h"
#include "Dom/JsonObject.h"
#include "Engine/World.h"
#include "Misc/AutomationTest.h"
#include "Misc/CommandLine.h"

IMPLEMENT_SIMPLE_AUTOMATION_TEST(FSh3dLinearSunColorTrialTest,
    "SweetHome3D.LiveViewport.Light.LinearSunColorTrialIsolatesTemperatureFromLuxAndExposure",
    EAutomationTestFlags::EditorContext | EAutomationTestFlags::EngineFilter)

bool FSh3dLinearSunColorTrialTest::RunTest(const FString& Parameters)
{
    const FString SavedCommandLine = FCommandLine::Get();
    for (const bool bTrial : {false, true})
    {
        FCommandLine::Set(bTrial ? TEXT("-Sh3dLinearSunColorTrial") : TEXT(""));
        UWorld* World = UWorld::CreateWorld(EWorldType::Game, false);
        auto* Actor = World->SpawnActor<ASh3dSceneActor>();
        if (!TestNotNull(TEXT("native atmosphere fixture exists"), Actor))
        {
            World->DestroyWorld(false);
            FCommandLine::Set(*SavedCommandLine);
            return false;
        }
        Actor->ConfigureLinearSunColorTrial();
        TestEqual(TEXT("linear RGB experiment is explicit"), Actor->bLinearSunColorTrial, bTrial);
        TestFalse(TEXT("linear RGB experiment does not enable photometric daylight"), Actor->bPhysicalDaylight);
        auto Environment = MakeShared<FJsonObject>();
        const TArray<TSharedPtr<FJsonValue>> White{MakeShared<FJsonValueNumber>(1.0),
            MakeShared<FJsonValueNumber>(1.0), MakeShared<FJsonValueNumber>(1.0)};
        Environment->SetArrayField(TEXT("ground_color_linear"), White);
        Environment->SetArrayField(TEXT("sky_color_linear"), White);
        Environment->SetArrayField(TEXT("light_color_linear"), White);
        Environment->SetStringField(TEXT("surroundings_preset"), TEXT("subron"));
        Actor->CreateAtmosphere(Environment);
        if (TestNotNull(TEXT("native Sun exists"), Actor->AtmosphericSun.Get())
            && TestNotNull(TEXT("native exposure exists"), Actor->EnvironmentPostProcess.Get()))
        {
            FSh3dCameraSunState Sun;
            Sun.Direction = FVector(.2, .9, .387).GetSafeNormal();
            Sun.ColorLinear = FLinearColor(3.9546f, 2.9446f, 1.7897f);
            Sun.bDaylight = true;
            const float SkyIntensity = Actor->EnvironmentSkyLight->Intensity;
            Actor->ApplyCameraSunState(Sun);
            TestEqual(TEXT("default daylight illuminance stays8lux"), Actor->AtmosphericSun->Intensity, 8.0f);
            TestEqual(TEXT("temperature alone changes"), bool(Actor->AtmosphericSun->bUseTemperature), !bTrial);
            TestTrue(TEXT("stored authored RGB preserves normalized chromaticity"),
                Actor->AtmosphericSun->GetLightColor().Equals(FLinearColor(1.0f,
                    Sun.ColorLinear.G / Sun.ColorLinear.R, Sun.ColorLinear.B / Sun.ColorLinear.R), .006f));
            TestEqual(TEXT("sky intensity stays exact"), Actor->EnvironmentSkyLight->Intensity, SkyIntensity);
            TestEqual(TEXT("legacy lower exposure bound stays exact"),
                Actor->EnvironmentPostProcess->Settings.AutoExposureMinBrightness, .05f);
            TestEqual(TEXT("legacy upper exposure bound stays exact"),
                Actor->EnvironmentPostProcess->Settings.AutoExposureMaxBrightness, 2.5f);
            Sun.bDaylight = false;
            Actor->ApplyCameraSunState(Sun);
            TestEqual(TEXT("night intensity stays exact"), Actor->AtmosphericSun->Intensity, .02f);
        }
        World->DestroyWorld(false);
    }
    FCommandLine::Set(*SavedCommandLine);
    return true;
}
#endif
