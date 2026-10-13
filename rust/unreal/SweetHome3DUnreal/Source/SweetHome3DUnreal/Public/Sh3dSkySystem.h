#pragma once

#include "CoreMinimal.h"
#include "Components/ActorComponent.h"
#include "Sh3dSkySystem.generated.h"

class FJsonObject;
class USkyAtmosphereComponent;
class USkyLightComponent;
class UDirectionalLightComponent;
class UExponentialHeightFogComponent;
class UPostProcessComponent;
class UVolumetricCloudComponent;
class UMaterialInstanceDynamic;

struct SWEETHOME3DUNREAL_API FSh3dSkySettings
{
    float Coverage = 0.42f, Density = 0.7f, BaseKm = 1.4f, DepthKm = 2.5f;
    float WindMps = 8.0f, WindDegrees = 75.0f, Haze = 0.2f, DaylightSpeed = 0.0f;
    double Latitude = 0.0, Longitude = 0.0, North = 0.0, EpochMillis = 0.0;
    FString Weather = TEXT("fair");
    TOptional<double> AuthoringTimeMillis;
    bool operator==(const FSh3dSkySettings& Other) const;
    bool IsValid() const;
    static bool Parse(const FJsonObject& Environment, TOptional<FSh3dSkySettings>& Out);
};

namespace Sh3dSkyPhysics
{
    /// NOAA-style geocentric solar ephemeris; UTC seconds and degrees.
    SWEETHOME3DUNREAL_API FVector SunDirection(double EpochSeconds, double Latitude, double Longitude, double North);
    SWEETHOME3DUNREAL_API float SunIlluminance(float ElevationSine, float Haze);
    SWEETHOME3DUNREAL_API FVector2D WindVelocity(float SpeedMps, float TravelDegrees, double NorthDegrees);
}

/// A single clock drives volume density, solar lighting and captured skylight.
UCLASS()
class SWEETHOME3DUNREAL_API USh3dSkySystem : public UActorComponent
{
    GENERATED_BODY()
public:
    void Initialize(USkyAtmosphereComponent* Atmosphere, UDirectionalLightComponent* Sun,
        USkyLightComponent* Sky, UExponentialHeightFogComponent* Fog, UPostProcessComponent* Exposure,
        UVolumetricCloudComponent* ExistingClouds, bool bOriginalVolumetrics);
    void Configure(const TOptional<FSh3dSkySettings>& InSettings);
    void Advance(float DeltaSeconds, bool bCaptureActive);
    void SetQuality(bool bSettled);
    bool IsEnabled() const { return Settings.IsSet(); }
    bool HasCloudMaterial() const { return CloudMaterial != nullptr; }
    double SolarEpochSeconds() const { return SolarSeconds; }
    FVector2D CloudOffsetKm() const { return OffsetKm; }
    /// Photo/video camera sunlight temporarily overrides the live solar clock.
    void SetCaptureSun(const FVector& Direction);
    virtual void OnComponentDestroyed(bool bDestroyingHierarchy) override;

private:
    void ApplyLighting(const FVector& Direction);
    UPROPERTY() TObjectPtr<USkyAtmosphereComponent> Atmosphere;
    UPROPERTY() TObjectPtr<UDirectionalLightComponent> Sun;
    UPROPERTY() TObjectPtr<UDirectionalLightComponent> Moon;
    UPROPERTY() TObjectPtr<USkyLightComponent> Sky;
    UPROPERTY() TObjectPtr<UExponentialHeightFogComponent> Fog;
    UPROPERTY() TObjectPtr<UPostProcessComponent> Exposure;
    UPROPERTY() TObjectPtr<UVolumetricCloudComponent> Clouds;
    UPROPERTY() TObjectPtr<UMaterialInstanceDynamic> CloudMaterial;
    TOptional<FSh3dSkySettings> Settings;
    bool bOriginalVolumetrics = false;
    bool bOwnClouds = false;
    bool bCaptureWasActive = false;
    bool bOriginalTemperature = false;
    float OriginalSunIntensity = 8.0f;
    float OriginalMieScattering = 0.003996f, OriginalMieAbsorption = 0.000444f;
    float OriginalMinExposure = 0.05f, OriginalMaxExposure = 2.5f;
    int32 OriginalExposureExtension = 0;
    int32 OriginalCloudRenderMode = 0;
    float OriginalCachedLightingExposure = 4.0f;
    FLinearColor OriginalSunColor;
    FRotator OriginalSunRotation;
    UPROPERTY() TObjectPtr<class UMaterialInterface> OriginalCloudMaterial;
    double SolarSeconds = 0.0, EvolutionSeconds = 0.0, LightingAccumulator = 0.0;
    FVector2D OffsetKm = FVector2D::ZeroVector;
};
