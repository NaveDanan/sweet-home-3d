#pragma once

#include "Sh3dLiveBridge.h"

namespace Sh3dSurroundingsVegetation
{
    FString MeshAssetPath(const FString& ResourceKey);
    bool Validate(const TArray<FSh3dSurroundingsVegetationInstance>& Instances, FString& OutError);
    bool Parse(const FJsonObject& Environment,
        TArray<FSh3dSurroundingsVegetationInstance>& OutInstances, FString& OutError);
    FTransform Transform(const FSh3dSurroundingsVegetationInstance& Instance, double MeshGroundZ);
}
