#include "Sh3dSkySystem.h"
#include "Components/DirectionalLightComponent.h"
#include "Components/ExponentialHeightFogComponent.h"
#include "Components/PostProcessComponent.h"
#include "Components/SkyAtmosphereComponent.h"
#include "Components/SkyLightComponent.h"
#include "Components/VolumetricCloudComponent.h"
#include "Dom/JsonObject.h"
#include "GameFramework/Actor.h"
#include "HAL/IConsoleManager.h"
#include "Materials/MaterialInstanceDynamic.h"
#include "Materials/Material.h"
#include "MaterialShared.h"
#include "MaterialDomain.h"
#include "RHI.h"

namespace
{
bool Bounded(double V, double Min, double Max) { return FMath::IsFinite(V) && V >= Min && V <= Max; }
void CVar(const TCHAR* Name, int32 Value)
{
    if (IConsoleVariable* Variable = IConsoleManager::Get().FindConsoleVariable(Name))
        Variable->Set(Value, ECVF_SetByCode);
}
void CachedLightingExposure(float Value)
{
    if (IConsoleVariable* Variable = IConsoleManager::Get().FindConsoleVariable(TEXT("r.EyeAdaptation.CachedLightingPreExposure")))
        Variable->Set(Value, ECVF_SetByCode);
}
double Rad(double Degrees) { return FMath::DegreesToRadians(Degrees); }
bool CloudShaderReady(UMaterialInstanceDynamic* Material)
{
    if (!Material || !Material->GetMaterial()->GetUsageByFlag(MATUSAGE_VolumetricCloud)) return false;
    const FMaterialResource* Resource = Material->GetMaterialResource(GMaxRHIShaderPlatform);
    return Resource && Resource->GetMaterialDomain() == MD_Volume && Resource->IsGameThreadShaderMapComplete();
}
}

bool FSh3dSkySettings::operator==(const FSh3dSkySettings& O) const
{
    return Coverage == O.Coverage && Density == O.Density && BaseKm == O.BaseKm && DepthKm == O.DepthKm
        && WindMps == O.WindMps && WindDegrees == O.WindDegrees && Haze == O.Haze
        && DaylightSpeed == O.DaylightSpeed && Latitude == O.Latitude && Longitude == O.Longitude
        && North == O.North && EpochMillis == O.EpochMillis && Weather == O.Weather
        && AuthoringTimeMillis == O.AuthoringTimeMillis;
}
bool FSh3dSkySettings::IsValid() const
{
    return Bounded(Coverage, 0, 1) && Bounded(Density, 0, 2) && Bounded(BaseKm, 0.3, 8)
        && Bounded(DepthKm, 0.2, 8) && Bounded(WindMps, 0, 80) && Bounded(WindDegrees, 0, 360)
        && Bounded(Haze, 0, 1) && Bounded(DaylightSpeed, 0, 3600)
        && Bounded(Latitude, -90, 90) && Bounded(Longitude, -180, 180) && FMath::IsFinite(North)
        && Bounded(EpochMillis, -2208988800000.0, 4133980799999.0);
}
bool FSh3dSkySettings::Parse(const FJsonObject& Environment, TOptional<FSh3dSkySettings>& Out)
{
    Out.Reset();
    if (!Environment.HasField(TEXT("realistic_sky")) || Environment.HasTypedField<EJson::Null>(TEXT("realistic_sky"))) return true;
    const TSharedPtr<FJsonObject>* Simulation = nullptr;
    const TSharedPtr<FJsonObject>* Authoring = nullptr;
    if (!Environment.TryGetObjectField(TEXT("realistic_sky"), Simulation)
        || !(*Simulation)->TryGetObjectField(TEXT("settings"), Authoring)) return false;
    FSh3dSkySettings S;
    bool Enabled = false;
    if (!(*Authoring)->TryGetBoolField(TEXT("enabled"), Enabled) || !Enabled) return false;
    if (!(*Authoring)->TryGetStringField(TEXT("weather"), S.Weather)
        || !(S.Weather == TEXT("fair") || S.Weather == TEXT("clear") || S.Weather == TEXT("overcast")
            || S.Weather == TEXT("haze") || S.Weather == TEXT("storm"))) return false;
    double AuthoringTime;
    if ((*Authoring)->TryGetNumberField(TEXT("time_epoch_millis"), AuthoringTime))
    {
        if (!Bounded(AuthoringTime, -2208988800000.0, 4133980799999.0)) return false;
        S.AuthoringTimeMillis = AuthoringTime;
    }
    auto Read = [&Authoring](const TCHAR* Key, float& Target) {
        double Value;
        if (!(*Authoring)->TryGetNumberField(Key, Value) || !FMath::IsFinite(Value)) return false;
        Target = static_cast<float>(Value); return FMath::IsFinite(Target);
    };
    if (!Read(TEXT("cloud_coverage"), S.Coverage) || !Read(TEXT("cloud_density"), S.Density)
        || !Read(TEXT("cloud_base_km"), S.BaseKm) || !Read(TEXT("cloud_thickness_km"), S.DepthKm)
        || !Read(TEXT("wind_speed_mps"), S.WindMps) || !Read(TEXT("wind_direction_degrees"), S.WindDegrees)
        || !Read(TEXT("haze"), S.Haze) || !Read(TEXT("daylight_speed"), S.DaylightSpeed)
        || !(*Simulation)->TryGetNumberField(TEXT("latitude_degrees"), S.Latitude)
        || !(*Simulation)->TryGetNumberField(TEXT("longitude_degrees"), S.Longitude)
        || !(*Simulation)->TryGetNumberField(TEXT("north_degrees"), S.North)
        || !(*Simulation)->TryGetNumberField(TEXT("time_epoch_millis"), S.EpochMillis) || !S.IsValid()) return false;
    Out = S; return true;
}

FVector Sh3dSkyPhysics::SunDirection(double Epoch, double Latitude, double Longitude, double North)
{
    const double Julian = Epoch / 86400.0 + 2440587.5;
    const double T = (Julian - 2451545.0) / 36525.0;
    const double L = FMath::Fmod(280.46646 + T * (36000.76983 + T * 0.0003032), 360.0);
    const double M = Rad(357.52911 + T * (35999.05029 - 0.0001537 * T));
    const double E = 0.016708634 - T * (0.000042037 + 0.0000001267 * T);
    const double C = FMath::Sin(M) * (1.914602 - T * (0.004817 + 0.000014 * T))
        + FMath::Sin(2 * M) * (0.019993 - 0.000101 * T) + FMath::Sin(3 * M) * 0.000289;
    const double Omega = Rad(125.04 - 1934.136 * T);
    const double Lambda = Rad(L + C - 0.00569 - 0.00478 * FMath::Sin(Omega));
    const double Obliquity = Rad(23.0 + (26.0 + (21.448 - T * (46.815 + T * (0.00059 - T * 0.001813))) / 60.0) / 60.0
        + 0.00256 * FMath::Cos(Omega));
    const double Declination = FMath::Asin(FMath::Sin(Obliquity) * FMath::Sin(Lambda));
    const double Y = FMath::Square(FMath::Tan(Obliquity * 0.5));
    const double EqMinutes = 4.0 * FMath::RadiansToDegrees(Y * FMath::Sin(2 * Rad(L)) - 2 * E * FMath::Sin(M)
        + 4 * E * Y * FMath::Sin(M) * FMath::Cos(2 * Rad(L)) - 0.5 * Y * Y * FMath::Sin(4 * Rad(L))
        - 1.25 * E * E * FMath::Sin(2 * M));
    double Minutes = FMath::Fmod(Epoch / 60.0 + EqMinutes + 4 * Longitude, 1440.0);
    if (Minutes < 0) Minutes += 1440.0;
    const double Hour = Rad(Minutes / 4.0 - 180.0), Lat = Rad(Latitude);
    const double Up = FMath::Sin(Lat) * FMath::Sin(Declination) + FMath::Cos(Lat) * FMath::Cos(Declination) * FMath::Cos(Hour);
    const double East = -FMath::Cos(Declination) * FMath::Sin(Hour);
    const double Northward = FMath::Cos(Lat) * FMath::Sin(Declination) - FMath::Sin(Lat) * FMath::Cos(Declination) * FMath::Cos(Hour);
    // Home north is -plan Y at zero rotation. Unreal retains Home X/Y and uses Z up.
    const double N = Rad(North);
    return FVector(East * FMath::Cos(N) + Northward * FMath::Sin(N),
        East * FMath::Sin(N) - Northward * FMath::Cos(N), Up).GetSafeNormal();
}

float Sh3dSkyPhysics::SunIlluminance(float Sine, float Haze)
{
    // Kasten-Young optical air mass and Beer-Lambert extinction. No below-horizon sun.
    if (Sine <= 0.0f) return 0.0f;
    const double Elevation = FMath::RadiansToDegrees(FMath::Asin(FMath::Clamp(double(Sine), 0.0, 1.0)));
    const double AirMass = 1.0 / (Sine + 0.50572 * FMath::Pow(Elevation + 6.07995, -1.6364));
    return 133000.0f * FMath::Exp(-(0.11 + 0.25 * Haze) * AirMass);
}
FVector2D Sh3dSkyPhysics::WindVelocity(float Speed, float Travel, double North)
{
    const double Angle = Rad(Travel + North);
    return FVector2D(FMath::Sin(Angle), -FMath::Cos(Angle)) * Speed;
}

void USh3dSkySystem::Initialize(USkyAtmosphereComponent* A, UDirectionalLightComponent* S,
    USkyLightComponent* K, UExponentialHeightFogComponent* F, UPostProcessComponent* P,
    UVolumetricCloudComponent* C, bool bVolumetrics)
{
    Atmosphere = A; Sun = S; Sky = K; Fog = F; Exposure = P; Clouds = C;
    bOriginalVolumetrics = bVolumetrics;
    OriginalSunIntensity = Sun->Intensity; bOriginalTemperature = Sun->bUseTemperature;
    OriginalSunColor = Sun->GetLightColor(); OriginalSunRotation = Sun->GetComponentRotation();
    OriginalMieScattering = Atmosphere->MieScatteringScale;
    OriginalMieAbsorption = Atmosphere->MieAbsorptionScale;
    if (Clouds) OriginalCloudMaterial = Clouds->Material.Get();
    if (IConsoleVariable* Variable = IConsoleManager::Get().FindConsoleVariable(TEXT("r.DefaultFeature.AutoExposure.ExtendDefaultLuminanceRange")))
        OriginalExposureExtension = Variable->GetInt();
    if (IConsoleVariable* Variable = IConsoleManager::Get().FindConsoleVariable(TEXT("r.VolumetricRenderTarget.Mode")))
        OriginalCloudRenderMode = Variable->GetInt();
    if (IConsoleVariable* Variable = IConsoleManager::Get().FindConsoleVariable(TEXT("r.EyeAdaptation.CachedLightingPreExposure")))
        OriginalCachedLightingExposure = Variable->GetFloat();
    OriginalMinExposure = Exposure->Settings.AutoExposureMinBrightness;
    OriginalMaxExposure = Exposure->Settings.AutoExposureMaxBrightness;
}

void USh3dSkySystem::Configure(const TOptional<FSh3dSkySettings>& In)
{
    const bool WasEnabled = IsEnabled();
    const bool ClockChanged = !Settings.IsSet() || !In.IsSet() || Settings->EpochMillis != In->EpochMillis;
    Settings = In;
    if (!IsEnabled())
    {
        if (!WasEnabled) return;
        if (Clouds) { Clouds->SetVisibility(bOriginalVolumetrics); if (OriginalCloudMaterial) Clouds->SetMaterial(OriginalCloudMaterial); }
        if (Moon) Moon->SetVisibility(false);
        Atmosphere->SetMieScatteringScale(OriginalMieScattering);
        Atmosphere->SetMieAbsorptionScale(OriginalMieAbsorption);
        Sky->SetRealTimeCapture(false);
        Sun->SetIntensity(OriginalSunIntensity); Sun->SetUseTemperature(bOriginalTemperature);
        Sun->SetLightColor(OriginalSunColor); Sun->SetWorldRotation(OriginalSunRotation);
        Sun->bCastCloudShadows = false;
        Exposure->Settings.AutoExposureMinBrightness = OriginalMinExposure;
        Exposure->Settings.AutoExposureMaxBrightness = OriginalMaxExposure;
        Exposure->Settings.bOverride_HistogramLogMin = false;
        Exposure->Settings.bOverride_HistogramLogMax = false;
        Fog->SetFogDensity(0.0035f); Fog->SetVolumetricFog(bOriginalVolumetrics);
        CVar(TEXT("r.VolumetricCloud"), bOriginalVolumetrics ? 1 : 0);
        CVar(TEXT("r.SkyLight.RealTimeReflectionCapture"), 0);
        CVar(TEXT("r.DefaultFeature.AutoExposure.ExtendDefaultLuminanceRange"), OriginalExposureExtension);
        CVar(TEXT("r.VolumetricRenderTarget.Mode"), OriginalCloudRenderMode);
        CachedLightingExposure(OriginalCachedLightingExposure);
        Sky->RecaptureSky(); return;
    }
    if (ClockChanged) SolarSeconds = Settings->EpochMillis / 1000.0;
    AActor* Owner = GetOwner();
    if (!Clouds)
    {
        Clouds = NewObject<UVolumetricCloudComponent>(Owner);
        bOwnClouds = true;
        Clouds->SetupAttachment(Owner->GetRootComponent());
        Owner->AddInstanceComponent(Clouds); Clouds->RegisterComponent();
    }
    if (!CloudMaterial)
    {
        UMaterialInterface* Parent = LoadObject<UMaterialInterface>(nullptr, TEXT("/Game/Materials/M_SH3D_CloudVolume.M_SH3D_CloudVolume"));
        if (Parent)
        {
#if WITH_EDITOR
            // Editor-launched viewers also need to request cloud shader caching;
            // cooked viewers already carry these permutations in their package.
            const FMaterialResource* Resource = Parent->GetMaterialResource(GMaxRHIShaderPlatform);
            if (!Resource || !Resource->IsGameThreadShaderMapComplete()) Parent->ForceRecompileForRendering();
#endif
            CloudMaterial = UMaterialInstanceDynamic::Create(Parent, this); Clouds->SetMaterial(CloudMaterial);
        }
        else UE_LOG(LogTemp, Error, TEXT("Realistic sky cloud material missing; run Content/Python/sky_material.py and package the viewer"));
    }
    const bool bCloudReady = Settings->Coverage > 0 && CloudShaderReady(CloudMaterial);
    Clouds->SetVisibility(bCloudReady);
    if (CloudMaterial) Clouds->SetMaterial(CloudMaterial);
    Clouds->SetLayerBottomAltitude(Settings->BaseKm); Clouds->SetLayerHeight(Settings->DepthKm);
    Clouds->SetViewSampleCountScale(1.5f); Clouds->SetShadowViewSampleCountScale(1.0f);
    Clouds->SetTracingMaxDistance(80.0f); Clouds->SetbUsePerSampleAtmosphericLightTransmittance(true);
    Clouds->SetSkyLightCloudBottomOcclusion(Settings->Coverage * 0.75f);
    if (CloudMaterial)
    {
        CloudMaterial->SetScalarParameterValue(TEXT("Coverage"), Settings->Coverage);
        CloudMaterial->SetScalarParameterValue(TEXT("Density"), Settings->Density);
        CloudMaterial->SetScalarParameterValue(TEXT("BaseKm"), Settings->BaseKm);
        CloudMaterial->SetScalarParameterValue(TEXT("DepthKm"), Settings->DepthKm);
    }
    if (!Moon)
    {
        Moon = NewObject<UDirectionalLightComponent>(Owner);
        Moon->SetupAttachment(Owner->GetRootComponent()); Moon->SetMobility(EComponentMobility::Movable);
        Moon->SetAtmosphereSunLight(true); Moon->SetAtmosphereSunLightIndex(1);
        Moon->SetUseTemperature(false); Moon->SetLightColor(FLinearColor(0.63f, 0.72f, 1.0f));
        Owner->AddInstanceComponent(Moon); Moon->RegisterComponent();
    }
    Moon->SetVisibility(true);
    Sun->SetUseTemperature(false); Sun->SetLightColor(FLinearColor::White);
    Sun->LightSourceAngle = 0.5357f; Sun->bCastCloudShadows = bCloudReady;
    Sun->CloudShadowExtent = 15.0f; Sun->CloudShadowMapResolutionScale = 2.0f;
    Sun->CloudShadowOnSurfaceStrength = 1.0f; Sun->CloudShadowOnAtmosphereStrength = 1.0f;
    Sun->MarkRenderStateDirty();
    // These are absolute inverse-kilometre coefficients, not unitless scales.
    // Scale Earth-like aerosol scattering and absorption together as haze rises.
    const float Aerosols = 0.6f + Settings->Haze * 5.0f;
    Atmosphere->SetMieScatteringScale(0.003996f * Aerosols);
    Atmosphere->SetMieAbsorptionScale(0.000444f * Aerosols);
    Fog->SetFogDensity(0.0005f + Settings->Haze * 0.006f);
    Fog->SetVolumetricFog(true); Fog->SetVolumetricFogExtinctionScale(0.25f);
    Sky->SetRealTimeCapture(true);
    CVar(TEXT("r.DefaultFeature.AutoExposure.ExtendDefaultLuminanceRange"), 1);
    Exposure->Settings.AutoExposureMinBrightness = -4.0f;
    // Keep cached Lumen/skylight values inside float16's usable [-4, 16] EV range.
    CachedLightingExposure(8.0f);
    Exposure->Settings.AutoExposureMaxBrightness = 16.0f;
    Exposure->Settings.bOverride_HistogramLogMin = true; Exposure->Settings.HistogramLogMin = -4.0f;
    Exposure->Settings.bOverride_HistogramLogMax = true; Exposure->Settings.HistogramLogMax = 20.0f;
    CVar(TEXT("r.VolumetricCloud"), 1); CVar(TEXT("r.VolumetricFog"), 1);
    CVar(TEXT("r.SkyLight.RealTimeReflectionCapture"), 1);
    ApplyLighting(Sh3dSkyPhysics::SunDirection(SolarSeconds, Settings->Latitude, Settings->Longitude, Settings->North));
}

void USh3dSkySystem::ApplyLighting(const FVector& Direction)
{
    if (!IsEnabled()) return;
    Sun->SetWorldRotation((-Direction).Rotation());
    // Atmosphere lights use illuminance ABOVE the atmosphere. Unreal applies
    // wavelength-dependent transmittance itself; attenuating here doubles it.
    // Retain the source through civil twilight so scattering survives sunset.
    const float Twilight = FMath::Clamp(float((Direction.Z + 0.104528) / 0.104528), 0.0f, 1.0f);
    Sun->SetIntensity(133000.0f * Twilight);
    // A modest full-moon approximation keeps night distinct without artificial daylight.
    Moon->SetWorldRotation(Direction.Rotation());
    Moon->SetIntensity(Direction.Z < 0 ? 0.15f : 0.0f);
    const float Day = FMath::Clamp(float((Direction.Z + 0.12) / 0.22), 0.0f, 1.0f);
    Sky->SetIntensity(0.08f + Day * 0.92f);
}
void USh3dSkySystem::SetCaptureSun(const FVector& Direction)
{
    if (Settings.IsSet() && !Settings->AuthoringTimeMillis.IsSet()) ApplyLighting(Direction.GetSafeNormal());
}
void USh3dSkySystem::SetQuality(bool bSettled)
{
    if (!IsEnabled() || !Clouds) return;
    Clouds->SetViewSampleCountScale(bSettled ? 1.5f : 0.6f);
    Clouds->SetShadowViewSampleCountScale(bSettled ? 1.0f : 0.5f);
    CVar(TEXT("r.VolumetricRenderTarget.Mode"), bSettled ? 1 : 0);
}
void USh3dSkySystem::OnComponentDestroyed(bool bDestroyingHierarchy)
{
    if (IsEnabled())
    {
        CVar(TEXT("r.DefaultFeature.AutoExposure.ExtendDefaultLuminanceRange"), OriginalExposureExtension);
        CVar(TEXT("r.VolumetricRenderTarget.Mode"), OriginalCloudRenderMode);
        CachedLightingExposure(OriginalCachedLightingExposure);
    }
    if (Moon) Moon->DestroyComponent();
    if (bOwnClouds && Clouds) Clouds->DestroyComponent();
    Super::OnComponentDestroyed(bDestroyingHierarchy);
}
void USh3dSkySystem::Advance(float DeltaSeconds, bool bCapture)
{
    if (!IsEnabled() || !FMath::IsFinite(DeltaSeconds)) return;
    if (bCapture) { bCaptureWasActive = true; return; }
    const bool bCloudReady = Settings->Coverage > 0 && CloudShaderReady(CloudMaterial);
    if (Clouds && Clouds->IsVisible() != bCloudReady)
    {
        Clouds->SetVisibility(bCloudReady);
        Sun->bCastCloudShadows = bCloudReady;
        Sun->MarkRenderStateDirty();
    }
    const double Dt = FMath::Clamp(double(DeltaSeconds), 0.0, 1.0);
    SolarSeconds += Dt * Settings->DaylightSpeed;
    const FVector2D Velocity = Sh3dSkyPhysics::WindVelocity(Settings->WindMps, Settings->WindDegrees, Settings->North);
    OffsetKm += Velocity * (Dt / 1000.0);
    EvolutionSeconds += Dt;
    if (CloudMaterial)
    {
        CloudMaterial->SetVectorParameterValue(TEXT("WindOffsetKm"), FLinearColor(OffsetKm.X, OffsetKm.Y, 0, 0));
        CloudMaterial->SetScalarParameterValue(TEXT("Evolution"), EvolutionSeconds);
    }
    LightingAccumulator += Dt;
    if (bCaptureWasActive || (Settings->DaylightSpeed > 0 && LightingAccumulator >= 0.1))
    {
        ApplyLighting(Sh3dSkyPhysics::SunDirection(SolarSeconds, Settings->Latitude, Settings->Longitude, Settings->North));
        LightingAccumulator = 0; bCaptureWasActive = false;
    }
}
