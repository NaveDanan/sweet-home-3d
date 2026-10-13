#pragma once

#include "CoreMinimal.h"
#include "Engine/GameViewportClient.h"
#include "Sh3dGameViewportClient.generated.h"

/// Presents the host's internal-resolution image in its independently sized panel.
UCLASS()
class SWEETHOME3DUNREAL_API USh3dGameViewportClient : public UGameViewportClient
{
    GENERATED_BODY()

public:
    virtual TSharedRef<FSceneViewport> CreateViewport(
        TSharedPtr<SViewport> InViewportWidget) override;
    virtual void Tick(float DeltaTime) override;

    /// Physical panel geometry and fixed image pixels have independent owners.
    /// A zero fixed size releases live/cinematic fixed rendering to the window.
    bool ApplyHostPresentation(FIntPoint PhysicalSize, FIntPoint FixedRenderSize);

private:
    bool bEmbeddedPresentation = false;
    bool bHasHostPresentation = false;
    FIntPoint RequestedPhysicalSize = FIntPoint::ZeroValue;
    FIntPoint RequestedFixedRenderSize = FIntPoint::ZeroValue;
    FIntPoint LastPhysicalSwapchainSize = FIntPoint::ZeroValue;
    void ReconcileHostPresentation(bool bRequestChanged);
};
