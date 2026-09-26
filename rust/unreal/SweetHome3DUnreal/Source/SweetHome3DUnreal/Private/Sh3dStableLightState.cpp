#include "Sh3dLiveBridge.h"

namespace
{
bool HasCanonicalInfluenceRange(const FSh3dLightDescriptor& Light)
{
    return !Light.AttenuationRadiusCm.IsSet()
        || (Light.AttenuationRadiusCm.GetValue() >= 1.0f
            && Light.AttenuationRadiusCm.GetValue() <= 10000000.0f);
}
}

bool FSh3dLightStateStore::ConfigureStable(
    const TArray<FSh3dLightDescriptor>& InLights,
    FString& OutError)
{
    for (const FSh3dLightDescriptor& Light : InLights)
    {
        if (!HasCanonicalInfluenceRange(Light))
        {
            OutError = TEXT("complete scene light attenuation radius was outside [1, 10000000] cm");
            return false;
        }
    }
    return Configure(InLights, OutError);
}

bool FSh3dLightStateStore::ApplyStableUpdate(
    uint64 LightSequence,
    const TArray<FSh3dLightDescriptor>& UpsertedLights,
    const TArray<FString>& DeletedLightIds,
    const TArray<FString>& RetainedLightIds,
    FString& OutError)
{
    for (const FSh3dLightDescriptor& Light : UpsertedLights)
    {
        FSh3dLightDescriptor Existing;
        if (Find(Light.LightId, Existing)
            && (Existing.OwnerId != Light.OwnerId || Existing.Kind != Light.Kind))
        {
            OutError = TEXT("Light State Update cannot re-own or retype a stable light identity");
            return false;
        }
        if (!HasCanonicalInfluenceRange(Light))
        {
            OutError = TEXT("Light State Update attenuation radius was outside [1, 10000000] cm");
            return false;
        }
    }
    return ApplyUpdate(
        LightSequence,
        UpsertedLights,
        DeletedLightIds,
        RetainedLightIds,
        OutError);
}
