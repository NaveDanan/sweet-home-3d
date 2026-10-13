#include "Sh3dSurroundingsVegetation.h"

#include "Dom/JsonObject.h"

namespace Sh3dSurroundingsVegetation
{
FString MeshAssetPath(const FString& ResourceKey)
{
    return ResourceKey == TEXT("broadleaf-tree-small-02")
        ? TEXT("/Game/Environment/ReferenceVegetation/SM_SH3D_NaniteBroadleafTree.SM_SH3D_NaniteBroadleafTree")
        : FString();
}

bool Validate(const TArray<FSh3dSurroundingsVegetationInstance>& Instances, FString& OutError)
{
    TSet<FString> Ids;
    for (const auto& Instance : Instances)
    {
        if (Instance.Id.TrimStartAndEnd().IsEmpty() || Ids.Contains(Instance.Id)
            || MeshAssetPath(Instance.ResourceKey).IsEmpty()
            || Instance.PositionCm.ContainsNaN()
            || !FMath::IsFinite(static_cast<float>(Instance.PositionCm.X))
            || !FMath::IsFinite(static_cast<float>(Instance.PositionCm.Y))
            || !FMath::IsFinite(static_cast<float>(Instance.PositionCm.Z))
            || !FMath::IsFinite(Instance.YawRadians)
            || !FMath::IsFinite(Instance.Scale) || Instance.Scale <= 0.0f)
        {
            OutError = TEXT("surroundings vegetation requires unique nonempty IDs, shipped resources, finite placement and positive scale");
            return false;
        }
        Ids.Add(Instance.Id);
    }
    OutError.Reset();
    return true;
}

bool Parse(const FJsonObject& Environment,
    TArray<FSh3dSurroundingsVegetationInstance>& OutInstances, FString& OutError)
{
    OutInstances.Reset();
    if (!Environment.HasField(TEXT("surroundings_vegetation_instances")))
    {
        OutError.Reset();
        return true;
    }
    const TArray<TSharedPtr<FJsonValue>>* Values = nullptr;
    if (!Environment.TryGetArrayField(TEXT("surroundings_vegetation_instances"), Values) || !Values)
    {
        OutError = TEXT("surroundings vegetation instances must be an array");
        return false;
    }
    TArray<FSh3dSurroundingsVegetationInstance> Parsed;
    for (const auto& Value : *Values)
    {
        const TSharedPtr<FJsonObject>* Object = nullptr;
        const TArray<TSharedPtr<FJsonValue>>* Position = nullptr;
        FSh3dSurroundingsVegetationInstance Instance;
        double X, Y, Z, Yaw, Scale;
        if (!Value.IsValid() || !Value->TryGetObject(Object) || !Object || !Object->IsValid()
            || !(*Object)->TryGetStringField(TEXT("id"), Instance.Id)
            || !(*Object)->TryGetStringField(TEXT("resource_key"), Instance.ResourceKey)
            || !(*Object)->TryGetArrayField(TEXT("position_cm"), Position) || !Position || Position->Num() != 3
            || !(*Position)[0].IsValid() || !(*Position)[0]->TryGetNumber(X)
            || !(*Position)[1].IsValid() || !(*Position)[1]->TryGetNumber(Y)
            || !(*Position)[2].IsValid() || !(*Position)[2]->TryGetNumber(Z)
            || !(*Object)->TryGetNumberField(TEXT("yaw_radians"), Yaw)
            || !(*Object)->TryGetNumberField(TEXT("scale"), Scale))
        {
            OutError = TEXT("surroundings vegetation instance has missing or invalid typed fields");
            return false;
        }
        Instance.PositionCm = FVector(X, Y, Z);
        Instance.YawRadians = static_cast<float>(Yaw);
        Instance.Scale = static_cast<float>(Scale);
        Parsed.Add(MoveTemp(Instance));
    }
    if (!Validate(Parsed, OutError)) return false;
    OutInstances = MoveTemp(Parsed);
    return true;
}

FTransform Transform(const FSh3dSurroundingsVegetationInstance& Instance, double MeshGroundZ)
{
    // The publication already uses native X=plan X, Y=plan Y, Z=elevation.
    // Elevation is explicit ground height, not the procedural background terrain.
    FVector Root = Instance.PositionCm;
    Root.Z -= MeshGroundZ * Instance.Scale;
    return FTransform(FQuat(FVector::UpVector, Instance.YawRadians), Root, FVector(Instance.Scale));
}
}
