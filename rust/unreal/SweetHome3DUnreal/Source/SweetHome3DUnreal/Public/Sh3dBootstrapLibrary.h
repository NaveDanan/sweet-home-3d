#pragma once

#include "CoreMinimal.h"
#include "Kismet/BlueprintFunctionLibrary.h"
#include "Sh3dBootstrapLibrary.generated.h"

UCLASS()
class SWEETHOME3DUNREAL_API USh3dBootstrapLibrary : public UBlueprintFunctionLibrary
{
    GENERATED_BODY()

public:
    UFUNCTION(BlueprintCallable, CallInEditor, Category = "Sweet Home 3D|Bootstrap")
    static bool FinishNaniteBuild(class UStaticMesh* StaticMesh);
};
