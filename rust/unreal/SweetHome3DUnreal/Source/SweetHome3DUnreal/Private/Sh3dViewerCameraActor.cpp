#include "Sh3dViewerCameraActor.h"
#include "Camera/CameraTypes.h"

bool USh3dViewerCameraComponent::SetProjectionOffset(const FVector2D& Offset)
{
    const double MaximumFloat = static_cast<double>(TNumericLimits<float>::Max());
    if (!FMath::IsFinite(Offset.X) || !FMath::IsFinite(Offset.Y)
        || FMath::Abs(Offset.X) > MaximumFloat || FMath::Abs(Offset.Y) > MaximumFloat)
    {
        return false;
    }
    ProjectionOffset = Offset;
    return true;
}

void USh3dViewerCameraComponent::GetCameraView(float DeltaTime, FMinimalViewInfo& DesiredView)
{
    Super::GetCameraView(DeltaTime, DesiredView);
    // PlayerCameraManager reads camera actors through this component directly,
    // bypassing Actor::CalcCamera. A cinematic extension may later override
    // this camera-local clip offset with its composed capture request.
    DesiredView.OffCenterProjectionOffset = ProjectionOffset;
}

ASh3dViewerCameraActor::ASh3dViewerCameraActor(const FObjectInitializer& ObjectInitializer)
    : Super(ObjectInitializer.SetDefaultSubobjectClass<USh3dViewerCameraComponent>(TEXT("CameraComponent")))
{
}

bool ASh3dViewerCameraActor::SetProjectionOffset(const FVector2D& Offset)
{
    return CastChecked<USh3dViewerCameraComponent>(GetCameraComponent())->SetProjectionOffset(Offset);
}

FVector2D ASh3dViewerCameraActor::GetProjectionOffset() const
{
    return CastChecked<USh3dViewerCameraComponent>(GetCameraComponent())->GetProjectionOffset();
}
