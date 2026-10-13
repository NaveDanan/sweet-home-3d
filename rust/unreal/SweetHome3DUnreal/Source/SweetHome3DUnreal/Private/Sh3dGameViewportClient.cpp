#include "Sh3dGameViewportClient.h"

#include "Engine/GameEngine.h"
#include "Framework/Application/SlateApplication.h"
#include "Misc/CommandLine.h"
#include "Misc/Parse.h"
#include "Rendering/SlateRenderer.h"
#include "Sh3dLiveBridge.h"
#include "Widgets/SViewport.h"
#include "Widgets/SWindow.h"

TSharedRef<FSceneViewport> USh3dGameViewportClient::CreateViewport(
    TSharedPtr<SViewport> InViewportWidget)
{
    FString SessionId;
    FParse::Value(FCommandLine::Get(), TEXT("Sh3dSessionId="), SessionId);
    SessionId.TrimQuotesInline();
    bEmbeddedPresentation = Sh3dLiveBridgeProtocol::IsLowerHex(SessionId, 32);
    if (InViewportWidget.IsValid() && bEmbeddedPresentation)
    {
        // FSceneViewport snapshots this choice in its constructor. A separate
        // texture lets Slate fit the full internal image into the host panel.
        InViewportWidget->SetRenderDirectlyToWindow(false);
    }
    return Super::CreateViewport(InViewportWidget);
}

bool USh3dGameViewportClient::ApplyHostPresentation(
    FIntPoint PhysicalSize, FIntPoint FixedRenderSize)
{
    if (!bEmbeddedPresentation)
    {
        return false;
    }
    const FIntPoint FixedSize = FixedRenderSize.X > 0 && FixedRenderSize.Y > 0
        ? FixedRenderSize : FIntPoint::ZeroValue;
    const bool bChanged = !bHasHostPresentation
        || RequestedPhysicalSize != PhysicalSize || RequestedFixedRenderSize != FixedSize;
    RequestedPhysicalSize = PhysicalSize;
    RequestedFixedRenderSize = FixedSize;
    bHasHostPresentation = true;
    ReconcileHostPresentation(bChanged);
    return true;
}

void USh3dGameViewportClient::Tick(float DeltaTime)
{
    Super::Tick(DeltaTime);
    if (bEmbeddedPresentation && bHasHostPresentation)
    {
        // Engine startup and OS resize callbacks can run after the host request.
        // Reconcile before rendering, without reallocating an unchanged target.
        ReconcileHostPresentation(false);
    }
}

void USh3dGameViewportClient::ReconcileHostPresentation(bool bRequestChanged)
{
    FSceneViewport* SceneViewport = GetGameViewport();
    if (!SceneViewport)
    {
        return;
    }
    if (UGameEngine* GameEngine = Cast<UGameEngine>(GetOuter()))
    {
        // This engine listener synchronizes a main viewport's pixels to r.SetRes.
        // Embedded image pixels belong to the host/capture, while the HWND is
        // sized by the host. Retain all listeners owned by other objects.
        FViewport::ViewportResizedEvent.RemoveAll(GameEngine);
    }
    TSharedPtr<SWindow> PresentationWindow = SceneViewport->FindWindow();
    if (!PresentationWindow.IsValid() || !PresentationWindow->GetNativeWindow().IsValid())
    {
        // A capture may supply its valid session and image before HWND attachment.
        // Keep that request for the next pre-render tick.
        return;
    }

    const FVector2f PreviousCachedSize = PresentationWindow->GetSizeInScreen();
    // On Windows this public API queries the HWND's real client rectangle before
    // updating the cache. It changes no native geometry and repairs a lost or
    // early attach/restore event before Slate registered the window.
    PresentationWindow->SetCachedSize(PreviousCachedSize);
    const FVector2f ActualPhysicalSize = PresentationWindow->GetSizeInScreen();
    const FIntPoint PhysicalSize(FMath::RoundToInt(ActualPhysicalSize.X),
        FMath::RoundToInt(ActualPhysicalSize.Y));
    if (PhysicalSize.X <= 0 || PhysicalSize.Y <= 0)
    {
        return;
    }
    const bool bPhysicalChanged = LastPhysicalSwapchainSize != PhysicalSize
        || PreviousCachedSize != ActualPhysicalSize;
    if (bPhysicalChanged)
    {
        PresentationWindow->SetViewportSizeDrivenByWindow(true);
        FSlateApplication::Get().GetRenderer()->RequestResize(PresentationWindow, PhysicalSize.X, PhysicalSize.Y);
        LastPhysicalSwapchainSize = PhysicalSize;
    }

    bool bTargetChanged = false;
    const FIntPoint ActualImageSize = SceneViewport->GetRenderTargetTextureSizeXY();
    if (RequestedFixedRenderSize.X > 0)
    {
        if (!SceneViewport->HasFixedSize() || ActualImageSize != RequestedFixedRenderSize)
        {
            SceneViewport->SetFixedViewportSize(RequestedFixedRenderSize.X, RequestedFixedRenderSize.Y);
            bTargetChanged = true;
        }
    }
    else if (SceneViewport->HasFixedSize() || ActualImageSize != PhysicalSize)
    {
        // Allocate the correct live image before releasing fixed rendering;
        // otherwise the first Paint could replace a just-rendered capture image.
        if (ActualImageSize != PhysicalSize)
        {
            SceneViewport->SetFixedViewportSize(PhysicalSize.X, PhysicalSize.Y);
        }
        SceneViewport->SetFixedViewportSize(0, 0);
        bTargetChanged = true;
    }
    if (bRequestChanged || bPhysicalChanged || bTargetChanged)
    {
        if (TSharedPtr<SViewport> Widget = SceneViewport->GetViewportWidget().Pin())
        {
            Widget->Invalidate(EInvalidateWidgetReason::Layout | EInvalidateWidgetReason::Paint);
        }
        PresentationWindow->Invalidate(EInvalidateWidgetReason::Layout | EInvalidateWidgetReason::Paint);
    }
}
