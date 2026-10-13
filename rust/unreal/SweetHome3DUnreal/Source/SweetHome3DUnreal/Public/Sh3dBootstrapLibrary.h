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

    /// Waits for this mesh's separate editor card build and reports real inputs,
    /// not GPU atlas coverage. In a packaged runtime it only inspects cooked data.
    UFUNCTION(BlueprintCallable, CallInEditor, Category = "Sweet Home 3D|Bootstrap")
    static int32 FinishLumenMeshCardBuild(class UStaticMesh* StaticMesh);
};
