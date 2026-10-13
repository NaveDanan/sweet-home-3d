#pragma once

#include "CoreMinimal.h"
#include "Camera/CameraActor.h"
#include "Camera/CameraComponent.h"
#include "Sh3dViewerCameraActor.generated.h"

/** Supplies the same projection to actor and player-camera-manager views. */
UCLASS()
class SWEETHOME3DUNREAL_API USh3dViewerCameraComponent : public UCameraComponent
{
    GENERATED_BODY()

public:
    virtual void GetCameraView(float DeltaTime, FMinimalViewInfo& DesiredView) override;
    bool SetProjectionOffset(const FVector2D& Offset);
    FVector2D GetProjectionOffset() const { return ProjectionOffset; }

private:
    FVector2D ProjectionOffset = FVector2D::ZeroVector;
};

/** Standard movable camera with a persistent, camera-local projection offset. */
UCLASS()
class SWEETHOME3DUNREAL_API ASh3dViewerCameraActor : public ACameraActor
{
    GENERATED_BODY()

public:
    ASh3dViewerCameraActor(const FObjectInitializer& ObjectInitializer);
    bool SetProjectionOffset(const FVector2D& Offset);
    FVector2D GetProjectionOffset() const;
};
