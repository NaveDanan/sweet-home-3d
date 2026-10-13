#pragma once
#include "CoreMinimal.h"

struct FSh3dAsyncJsonPublisher;

// Answers the host's print-capture-request.json with one still of the live
// view, so a printed 3D page shows what Unreal presents. The still is written
// as print-capture-<sequence>.png before print-capture.json names it. The
// owner hides the HUD and selection outlines while IsPresenting() is true.
class FSh3dPrintCapture
{
public:
    explicit FSh3dPrintCapture(const FString& InSessionDirectory);
    ~FSh3dPrintCapture();

    // bSceneReady: the scene and camera are loaded and rendering is not
    // suspended. bQualitySettled: the view already renders at settled
    // quality, so the still needs no convergence time beyond the
    // presentation change.
    void Tick(double Now, bool bSceneReady, bool bQualitySettled);
    bool IsPresenting() const { return Phase != EPhase::Idle; }

private:
    enum class EPhase : uint8
    {
        Idle,
        Preparing,
        Capturing,
    };

    void PollRequest(double Now, bool bQualitySettled);
    void OnScreenshotCaptured(int32 Width, int32 Height, const TArray<FColor>& Colors);
    void OnScreenshotProcessed();
    void Fail(const FString& Error);
    void Unbind();

    FString SessionDirectory;
    TSharedPtr<FSh3dAsyncJsonPublisher, ESPMode::ThreadSafe> ResultPublisher;
    EPhase Phase = EPhase::Idle;
    uint64 LastSequence = 0;
    uint64 PendingSequence = 0;
    double NextPollTime = 0.0;
    double RequestTime = 0.0;
    double CaptureNotBefore = 0.0;
    double SettleSeconds = 0.0;
    double CaptureRequestTime = 0.0;
    FDelegateHandle CapturedHandle;
    FDelegateHandle ProcessedHandle;
};
