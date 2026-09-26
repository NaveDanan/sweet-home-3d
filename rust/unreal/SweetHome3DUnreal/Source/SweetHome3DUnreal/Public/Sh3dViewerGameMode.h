#pragma once

#include "CoreMinimal.h"
#include "GameFramework/GameModeBase.h"
#include "Sh3dViewerGameMode.generated.h"

UCLASS()
class SWEETHOME3DUNREAL_API ASh3dViewerGameMode : public AGameModeBase
{
    GENERATED_BODY()

public:
    ASh3dViewerGameMode();
    virtual void BeginPlay() override;
};

