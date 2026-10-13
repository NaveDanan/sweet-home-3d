#include "Sh3dSkySystem.h"
#include "Sh3dLiveBridge.h"
#if WITH_DEV_AUTOMATION_TESTS
#include "Misc/AutomationTest.h"
#include "Misc/DateTime.h"
#include "Components/DirectionalLightComponent.h"
#include "Components/ExponentialHeightFogComponent.h"
#include "Components/PostProcessComponent.h"
#include "Components/SkyAtmosphereComponent.h"
#include "Components/SkyLightComponent.h"
#include "Components/SceneComponent.h"
#include "Engine/World.h"
#include "GameFramework/Actor.h"
#include "Components/SceneCaptureComponent2D.h"
#include "Engine/TextureRenderTarget2D.h"
#include "ImageUtils.h"
#include "Misc/CommandLine.h"
#include "Misc/FileHelper.h"
#include "Misc/Paths.h"
#include "RenderingThread.h"
#include "TextureResource.h"
#include "AssetCompilingManager.h"
#include "MaterialShared.h"
#include "Materials/Material.h"
#include "RHI.h"
#include "MaterialDomain.h"
#include "ShaderCompiler.h"
#include "Components/VolumetricCloudComponent.h"
#include "Materials/MaterialInstanceDynamic.h"
#include "HAL/IConsoleManager.h"

IMPLEMENT_SIMPLE_AUTOMATION_TEST(FSh3dSkySolarTest, "SweetHome3D.Sky.SolarEphemeris",
    EAutomationTestFlags::EditorContext | EAutomationTestFlags::EngineFilter)
bool FSh3dSkySolarTest::RunTest(const FString&)
{
    const double Noon = FDateTime(2026, 3, 20, 12, 0, 0).ToUnixTimestamp();
    const FVector Day = Sh3dSkyPhysics::SunDirection(Noon, 0, 0, 0);
    const FVector Night = Sh3dSkyPhysics::SunDirection(Noon + 43200, 0, 0, 0);
    TestTrue(TEXT("equinox noon is overhead"), Day.Z > 0.99);
    TestTrue(TEXT("midnight is below the horizon"), Night.Z < -0.99);
    const FVector Morning = Sh3dSkyPhysics::SunDirection(Noon - 14400, 32, 0, 0);
    const FVector Rotated = Sh3dSkyPhysics::SunDirection(Noon - 14400, 32, 0, 90);
    TestTrue(TEXT("morning sun is east"), Morning.X > 0.5);
    TestTrue(TEXT("north rotation rotates sun horizontally"), FMath::Abs(Rotated.X + Morning.Y) < 0.0001
        && FMath::Abs(Rotated.Y - Morning.X) < 0.0001 && FMath::Abs(Rotated.Z - Morning.Z) < 0.0001);
    TestEqual(TEXT("below horizon has no direct solar lux"), Sh3dSkyPhysics::SunIlluminance(-0.01f, 0), 0.0f);
    TestTrue(TEXT("low sun loses illuminance through air mass"), Sh3dSkyPhysics::SunIlluminance(0.03f, .2f) < Sh3dSkyPhysics::SunIlluminance(0.8f, .2f));
    TestTrue(TEXT("haze attenuates sunlight"), Sh3dSkyPhysics::SunIlluminance(0.8f, .9f) < Sh3dSkyPhysics::SunIlluminance(0.8f, .1f));
    TestTrue(TEXT("northward wind is negative plan Y"), Sh3dSkyPhysics::WindVelocity(10, 0, 0).Equals(FVector2D(0, -10), .0001));
    TestTrue(TEXT("rotated north changes wind"), Sh3dSkyPhysics::WindVelocity(10, 0, 90).Equals(FVector2D(10, 0), .0001));
    return true;
}

IMPLEMENT_SIMPLE_AUTOMATION_TEST(FSh3dSkyClockTest, "SweetHome3D.Sky.CloudClockAndCapture",
    EAutomationTestFlags::EditorContext | EAutomationTestFlags::EngineFilter)
bool FSh3dSkyClockTest::RunTest(const FString&)
{
    UWorld* World = UWorld::CreateWorld(EWorldType::Game, false);
    AActor* Actor = World->SpawnActor<AActor>();
    USceneComponent* Root = NewObject<USceneComponent>(Actor); Actor->SetRootComponent(Root); Root->RegisterComponent();
    auto Component = [Actor, Root](UActorComponent* C) {
        if (USceneComponent* S = Cast<USceneComponent>(C)) S->SetupAttachment(Root);
        Actor->AddInstanceComponent(C); C->RegisterComponent();
    };
    USkyAtmosphereComponent* Atmosphere = NewObject<USkyAtmosphereComponent>(Actor); Component(Atmosphere);
    UDirectionalLightComponent* Sun = NewObject<UDirectionalLightComponent>(Actor); Component(Sun);
    USkyLightComponent* Sky = NewObject<USkyLightComponent>(Actor); Component(Sky);
    UExponentialHeightFogComponent* Fog = NewObject<UExponentialHeightFogComponent>(Actor); Component(Fog);
    UPostProcessComponent* Exposure = NewObject<UPostProcessComponent>(Actor); Component(Exposure);
    USh3dSkySystem* System = NewObject<USh3dSkySystem>(Actor); Component(System);
    System->Initialize(Atmosphere, Sun, Sky, Fog, Exposure, nullptr, false);
    FSh3dSkySettings Settings; Settings.EpochMillis = 1774008000000.0; Settings.WindMps = 10; Settings.WindDegrees = 90;
    const float OriginalMie = Atmosphere->MieScatteringScale;
    const float OriginalAbsorption = Atmosphere->MieAbsorptionScale;
    System->Configure(Settings);
    TestTrue(TEXT("haze uses Earth-scale scattering in inverse kilometres"),
        FMath::IsNearlyEqual(Atmosphere->MieScatteringScale, .003996f * 1.6f));
    TestTrue(TEXT("cooked procedural material exists"), System->HasCloudMaterial());
    const double Start = System->SolarEpochSeconds();
    System->Advance(1, false);
    TestEqual(TEXT("paused solar clock does not advance"), System->SolarEpochSeconds(), Start);
    TestTrue(TEXT("wind moves 10 metres in one second"), System->CloudOffsetKm().Equals(FVector2D(.01, 0), .000001));
    Settings.DaylightSpeed = 60; System->Configure(Settings);
    System->Advance(.5f, false);
    TestEqual(TEXT("time lapse advances solar seconds"), System->SolarEpochSeconds(), Start + 30);
    const FVector2D BeforeCapture = System->CloudOffsetKm();
    System->Advance(1, true);
    TestEqual(TEXT("capture freezes solar clock"), System->SolarEpochSeconds(), Start + 30);
    TestTrue(TEXT("capture freezes wind"), BeforeCapture.Equals(System->CloudOffsetKm(), 0));
    FSh3dEnvironmentState A, B; B.RealisticSky = Settings;
    TestFalse(TEXT("sky settings participate in environment equality"), A == B);
    FSh3dEnvironmentStateStore Store; FString Error;
    TestTrue(TEXT("configure existing environment"), Store.Configure(A, Error));
    TestTrue(TEXT("sky update retains all geometry resources"), Store.ApplyUpdate(1, B, {ESh3dEnvironmentResource::Sky},
        {ESh3dEnvironmentResource::Ground, ESh3dEnvironmentResource::AmbientLighting, ESh3dEnvironmentResource::Walls, ESh3dEnvironmentResource::DrawingMode}, Error));
    System->Configure(TOptional<FSh3dSkySettings>());
    TestFalse(TEXT("disable returns to legacy sky"), System->IsEnabled());
    TestEqual(TEXT("disable restores original aerosol scattering"), Atmosphere->MieScatteringScale, OriginalMie);
    TestEqual(TEXT("disable restores original aerosol absorption"), Atmosphere->MieAbsorptionScale, OriginalAbsorption);
    World->DestroyWorld(false);
    return true;
}
// Render daylight, moving clouds, overcast, sunset and moonlit night in real engine frames.
class FSh3dSkyVisualFrames : public IAutomationLatentCommand
{
public:
    FSh3dSkyVisualFrames(FAutomationTestBase* T, UWorld* W, USh3dSkySystem* S,
        USceneCaptureComponent2D* C, UTextureRenderTarget2D* R, const FString& D, const FSh3dSkySettings& Settings)
        : Test(T), World(W), System(S), Capture(C), Target(R), Directory(D), Settings(Settings) {}
    virtual bool Update() override
    {
        if (Frame == 0)
        {
            if (Stage == 1) for (int32 I = 0; I < 120; ++I) System->Advance(1, false);
            if (Stage == 2)
            {
                Settings.Coverage = .96f; Settings.Density = 1.15f; Settings.BaseKm = .8f; Settings.DepthKm = 2;
                System->Configure(Settings);
                const UVolumetricCloudComponent* Clouds = System->GetOwner()->FindComponentByClass<UVolumetricCloudComponent>();
                const UMaterialInstanceDynamic* Material = Clouds ? Cast<UMaterialInstanceDynamic>(Clouds->Material.Get()) : nullptr;
                float Coverage = 0;
                Test->TestTrue(TEXT("overcast updates the cloud material parameter"), Material
                    && Material->GetScalarParameterValue(FMaterialParameterInfo(TEXT("Coverage")), Coverage)
                    && FMath::IsNearlyEqual(Coverage, .96f));
            }
            if (Stage == 3)
            {
                Settings.Coverage = .18f; Settings.Density = .45f; Settings.Haze = .85f;
                Settings.EpochMillis = FDateTime(2026, 7, 1, 16, 0, 0).ToUnixTimestamp() * 1000.0;
                System->Configure(Settings);
                const FVector Sun = Sh3dSkyPhysics::SunDirection(Settings.EpochMillis / 1000.0, Settings.Latitude, Settings.Longitude, Settings.North);
                Capture->SetWorldRotation(FRotator(12, Sun.Rotation().Yaw + 25, 0));
                // A sunset photograph needs four more stops than a noon photograph.
                Capture->PostProcessSettings.DepthOfFieldFstop = 4;
            }
            if (Stage == 4)
            {
                Settings.Coverage = .25f; Settings.Density = .5f; Settings.Haze = .2f;
                Settings.EpochMillis = FDateTime(2026, 7, 1, 22, 0, 0).ToUnixTimestamp() * 1000.0;
                System->Configure(Settings);
                Capture->SetWorldRotation(FRotator(25, -70, 0));
                Capture->PostProcessSettings.DepthOfFieldFstop = 2.8f;
                Capture->PostProcessSettings.CameraISO = 800;
                Capture->PostProcessSettings.CameraShutterSpeed = .25f;
            }
        }
        World->SendAllEndOfFrameUpdates();
        Capture->CaptureScene(); FlushRenderingCommands();
        if (++Frame < 24) return false;
        const TCHAR* Names[] = { TEXT("sky-fair.png"), TEXT("sky-wind.png"), TEXT("sky-overcast.png"), TEXT("sky-sunset.png"), TEXT("sky-night.png") };
        TArray<FColor> Pixels;
        if (!Target->GameThread_GetRenderTargetResource()->ReadPixels(Pixels))
        {
            Test->AddError(TEXT("Could not read rendered sky pixels")); World->DestroyWorld(false); return true;
        }
        TArray64<uint8> Png; FImageUtils::PNGCompressImageArray(960, 540, Pixels, Png);
        Test->TestTrue(TEXT("save rendered sky fixture"), FFileHelper::SaveArrayToFile(Png, *FPaths::Combine(Directory, Names[Stage])));
        int32 Blue = 0, BrightCloud = 0, Warm = 0;
        for (int32 Y = 0; Y < 400; ++Y) for (int32 X = 0; X < 960; ++X)
        {
            const FColor P = Pixels[Y * 960 + X];
            Blue += P.B > P.R + 25 && P.B > P.G + 8;
            BrightCloud += P.R > 130 && FMath::Abs(int32(P.R) - P.B) < 25;
            Warm += P.R > P.B + 20 && P.R > 45;
        }
        Test->AddInfo(FString::Printf(TEXT("%s: blue=%d cloud=%d warm=%d"), Names[Stage], Blue, BrightCloud, Warm));
        if (Stage == 0)
        {
            Test->TestTrue(TEXT("fair sky contains visible blue sky and lit clouds"), Blue > 8000 && BrightCloud > 8000);
        }
        if (Stage == 2) Test->TestTrue(TEXT("overcast hides almost all blue sky"), Blue < 3000);
        if (Stage == 3) Test->TestTrue(TEXT("sunset contains a visible warm sky"), Warm > 8000);
        if (Stage == 4) Test->TestTrue(TEXT("moonlit night contains visible blue light"), Blue > 8000);
        if (!Previous.IsEmpty())
        {
            int64 Difference = 0;
            for (int32 I = 0; I < Pixels.Num(); ++I) Difference += FMath::Abs(int32(Pixels[I].R) - Previous[I].R)
                + FMath::Abs(int32(Pixels[I].G) - Previous[I].G) + FMath::Abs(int32(Pixels[I].B) - Previous[I].B);
            Test->TestTrue(FString::Printf(TEXT("%s differs visibly from previous sky"), Names[Stage]), Difference > Pixels.Num());
        }
        Previous = MoveTemp(Pixels); Frame = 0;
        if (++Stage < 5) return false;
        World->DestroyWorld(false); return true;
    }
private:
    FAutomationTestBase* Test;
    UWorld* World;
    USh3dSkySystem* System;
    USceneCaptureComponent2D* Capture;
    UTextureRenderTarget2D* Target;
    FString Directory;
    FSh3dSkySettings Settings;
    TArray<FColor> Previous;
    int32 Stage = 0, Frame = 0;
};

IMPLEMENT_SIMPLE_AUTOMATION_TEST(FSh3dSkyVisualTest, "SweetHome3D.Sky.RenderedWeather",
    EAutomationTestFlags::EditorContext | EAutomationTestFlags::EngineFilter)
bool FSh3dSkyVisualTest::RunTest(const FString&)
{
    FString Directory;
    if (!FParse::Value(FCommandLine::Get(), TEXT("Sh3dSkyFixtureDir="), Directory))
    {
        AddInfo(TEXT("Visual fixture skipped: provide -Sh3dSkyFixtureDir=<output directory>"));
        return true;
    }
    UWorld* World = UWorld::CreateWorld(EWorldType::Game, false, NAME_None, nullptr, true, GMaxRHIFeatureLevel);
    AActor* Actor = World->SpawnActor<AActor>();
    USceneComponent* Root = NewObject<USceneComponent>(Actor); Actor->SetRootComponent(Root); Root->RegisterComponent();
    auto Component = [Actor, Root](UActorComponent* C) {
        if (USceneComponent* S = Cast<USceneComponent>(C)) S->SetupAttachment(Root);
        Actor->AddInstanceComponent(C); C->RegisterComponent();
    };
    USkyAtmosphereComponent* Atmosphere = NewObject<USkyAtmosphereComponent>(Actor); Component(Atmosphere);
    UDirectionalLightComponent* Sun = NewObject<UDirectionalLightComponent>(Actor);
    Sun->SetMobility(EComponentMobility::Movable);
    Sun->SetAtmosphereSunLight(true); Sun->SetAtmosphereSunLightIndex(0); Component(Sun);
    USkyLightComponent* Sky = NewObject<USkyLightComponent>(Actor); Component(Sky);
    UExponentialHeightFogComponent* Fog = NewObject<UExponentialHeightFogComponent>(Actor); Component(Fog);
    UPostProcessComponent* Exposure = NewObject<UPostProcessComponent>(Actor); Component(Exposure);
    USh3dSkySystem* System = NewObject<USh3dSkySystem>(Actor); Component(System);
    System->Initialize(Atmosphere, Sun, Sky, Fog, Exposure, nullptr, false);
    USceneCaptureComponent2D* Capture = NewObject<USceneCaptureComponent2D>(Actor); Component(Capture);
    UTextureRenderTarget2D* Target = NewObject<UTextureRenderTarget2D>(Actor);
    Target->InitAutoFormat(960, 540); Capture->TextureTarget = Target;
    Capture->CaptureSource = ESceneCaptureSource::SCS_FinalColorLDR;
    Capture->bCaptureEveryFrame = false; Capture->bCaptureOnMovement = false;
    Capture->bAlwaysPersistRenderingState = true;
    Capture->ShowFlags.SetEyeAdaptation(true);
    Capture->ShowFlags.SetDepthOfField(false);
    Capture->SetWorldLocation(FVector(0, 0, 170)); Capture->SetWorldRotation(FRotator(25, -70, 0)); Capture->FOVAngle = 100;
    Capture->PostProcessSettings.bOverride_AutoExposureMethod = true;
    Capture->PostProcessSettings.AutoExposureMethod = EAutoExposureMethod::AEM_Manual;
    Capture->PostProcessSettings.bOverride_AutoExposureApplyPhysicalCameraExposure = true;
    Capture->PostProcessSettings.AutoExposureApplyPhysicalCameraExposure = true;
    Capture->PostProcessSettings.bOverride_CameraISO = true; Capture->PostProcessSettings.CameraISO = 100;
    Capture->PostProcessSettings.bOverride_CameraShutterSpeed = true; Capture->PostProcessSettings.CameraShutterSpeed = 100;
    Capture->PostProcessSettings.bOverride_DepthOfFieldFstop = true; Capture->PostProcessSettings.DepthOfFieldFstop = 16;
    FSh3dSkySettings S;
    S.EpochMillis = FDateTime(2026, 7, 1, 10, 0, 0).ToUnixTimestamp() * 1000.0;
    S.Latitude = 32; S.Longitude = 35; S.WindMps = 40; S.WindDegrees = 90;
    System->Configure(S);
    FAssetCompilingManager::Get().FinishAllCompilation();
    UMaterial* Material = LoadObject<UMaterial>(nullptr, TEXT("/Game/Materials/M_SH3D_CloudVolume.M_SH3D_CloudVolume"));
    if (Material)
    {
        Material->ForceRecompileForRendering();
        GShaderCompilingManager->FinishAllCompilation();
        FMaterialResource* Resource = Material->GetMaterialResource(GMaxRHIShaderPlatform);
        const bool Ready = Resource && Resource->IsGameThreadShaderMapComplete() && Resource->GetMaterialDomain() == MD_Volume;
        UE_LOG(LogTemp, Display, TEXT("SKY_FIXTURE_SHADER platform=%d feature=%d complete=%d domain=%d"),
            int32(GMaxRHIShaderPlatform), int32(World->GetFeatureLevel()), Resource && Resource->IsGameThreadShaderMapComplete(),
            Resource ? int32(Resource->GetMaterialDomain()) : -1);
        TestTrue(TEXT("cloud shader map compiled for fixture feature level"), Ready);
        if (Resource) for (const FString& Error : Resource->GetCompileErrors()) AddError(Error);
        if (!Ready) { World->DestroyWorld(false); return false; }
    }
    TestTrue(TEXT("capture enables cloud show flag"), Capture->ShowFlags.Cloud != 0);
    TestTrue(TEXT("capture enables atmosphere show flag"), Capture->ShowFlags.Atmosphere != 0);
    System->Advance(0, false);
    if (IConsoleVariable* Mode = IConsoleManager::Get().FindConsoleVariable(TEXT("r.VolumetricRenderTarget.Mode")))
        Mode->Set(3, ECVF_SetByCode);
    // Isolate atmosphere and clouds from a ground-fog tint in this sky-only fixture.
    Fog->SetVisibility(false);
    ADD_LATENT_AUTOMATION_COMMAND(FSh3dSkyVisualFrames(this, World, System, Capture, Target, Directory, S));
    return true;
}
#endif
