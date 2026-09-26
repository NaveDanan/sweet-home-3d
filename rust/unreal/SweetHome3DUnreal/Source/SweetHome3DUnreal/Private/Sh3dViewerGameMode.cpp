#include "Sh3dViewerGameMode.h"

#include "Sh3dSceneActor.h"
#include "Sh3dViewerHUD.h"
#include "Sh3dViewerPlayerController.h"
#include "Engine/World.h"

ASh3dViewerGameMode::ASh3dViewerGameMode()
{
    PlayerControllerClass = ASh3dViewerPlayerController::StaticClass();
    HUDClass = ASh3dViewerHUD::StaticClass();
    DefaultPawnClass = nullptr;
}

void ASh3dViewerGameMode::BeginPlay()
{
    Super::BeginPlay();
    GetWorld()->SpawnActor<ASh3dSceneActor>();
}
