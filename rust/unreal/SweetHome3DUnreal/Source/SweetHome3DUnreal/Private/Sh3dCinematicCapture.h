#pragma once
#include "CoreMinimal.h"
#include "UObject/WeakObjectPtr.h"
#include "Sh3dLiveBridge.h"

struct FSh3dAsyncJsonPublisher;
class FSh3dCinematicViewExtension;
class UWorld;

#if WITH_DEV_AUTOMATION_TESTS
struct FMinimalViewInfo;
struct FSh3dCinematicCaptureRequest;
namespace Sh3dCinematicCaptureTest
{
    void ApplyRequestView(const FSh3dCinematicCaptureRequest& Request, FMinimalViewInfo& View);
}
#endif

/// One parsed cinematic-capture-request.json.
struct FSh3dCinematicCaptureRequest
{
    uint64 Sequence = 0;
    int32 ProtocolVersion = 0;
    bool bCancel = false;
    // Output size; the viewport renders exactly this size while active.
    int32 Width = 0;
    int32 Height = 0;
    FVector Position = FVector::ZeroVector;
    FVector Forward = FVector::ForwardVector;
    FVector Up = FVector::UpVector;
    float HorizontalFieldOfViewDegrees = 63.0f;
    TOptional<FSh3dCameraSunState> Sun;
    // Off-centre projection offset in clip units; (0,0) is a centred frame.
    FVector2D ProjectionOffset = FVector2D::ZeroVector;
    bool bThinLens = false;
    float FocusDistanceCm = 0.0f;
    float LensRadiusCm = 0.0f;
    bool bPathTracing = true;
    int32 SamplesPerPixel = 256;
    int32 MaxBounces = 8;
    bool bDenoise = true;
    int32 WarmupFrames = 90;
    bool bReferenceAtmosphere = false;
    TOptional<float> FixedEV100;
};

// Answers the host's cinematic-capture-request.json with one converged still
// of the home from a host-specified camera: the view is resized to the
// requested pixel size, exposure is metered and locked, the path tracer
// accumulates the requested samples (or Lumen settles for a warm-up), and the
// frame is written as cinematic-capture-<sequence>.png before
// cinematic-capture.json names it. Progress goes to
// cinematic-capture-progress.json. The owner hides the HUD, forces settled
// quality, applies RenderSize() as the fixed viewport size and applies
// RequestedSun() while IsActive() is true.
class FSh3dCinematicCapture
{
public:
    explicit FSh3dCinematicCapture(const FString& InSessionDirectory);
    ~FSh3dCinematicCapture();

    // bSceneReady: the scene and camera are loaded.
    void Tick(double Now, UWorld* World, bool bSceneReady);
    bool IsActive() const { return Phase != EPhase::Idle; }
    FIntPoint RenderSize() const { return FIntPoint(Request.Width, Request.Height); }
    const TOptional<FSh3dCameraSunState>& RequestedSun() const { return Request.Sun; }
    // True while the active capture renders with the path tracer.
    bool IsPathTracing() const { return IsActive() && bPathTracing; }
    static bool IsPathTracingAvailable();

private:
    enum class EPhase : uint8
    {
        Idle,
        Preparing,
        Metering,
        Locking,
        Warmup,
        Accumulating,
        Capturing,
    };

    void PollRequest(double Now, UWorld* World);
    void Start(double Now, UWorld* World);
    void EnterPhase(EPhase NewPhase, double Now);
    void TickActive(double Now, UWorld* World, bool bSceneReady);
    void ApplyRenderSettings(UWorld* World);
    void RestoreRenderSettings(UWorld* World);
    void RequestScreenshot(double Now);
    void OnScreenshotCaptured(int32 Width, int32 Height, const TArray<FColor>& Colors);
    void OnScreenshotProcessed();
    void PublishProgress(double Now, bool bForce);
    void Finish(const FString& Error);
    void Fail(const FString& Error);
    void Unbind();
    FString ResultJson(const FString& File, int32 Width, int32 Height, const FString& Error) const;
    const TCHAR* PhaseName() const;
    float ProgressFraction() const;

    FString SessionDirectory;
    TSharedPtr<FSh3dAsyncJsonPublisher, ESPMode::ThreadSafe> ResultPublisher;
    TSharedPtr<FSh3dAsyncJsonPublisher, ESPMode::ThreadSafe> ProgressPublisher;
    TSharedPtr<FSh3dCinematicViewExtension, ESPMode::ThreadSafe> ViewExtension;
    TWeakObjectPtr<UWorld> ActiveWorld;
    FSh3dCinematicCaptureRequest Request;
    EPhase Phase = EPhase::Idle;
    uint64 LastSequence = 0;
    double NextPollTime = 0.0;
    double RequestTime = 0.0;
    double PhaseStartTime = 0.0;
    uint64 PhaseStartFrame = 0;
    uint64 LastObservedFrame = 0;
    double LastFrameObservedTime = 0.0;
    double LastTickTime = 0.0;
    double RenderStartTime = 0.0;
    double CaptureRequestTime = 0.0;
    double NextProgressTime = 0.0;
    int32 ConvergedFrames = 0;
    int32 CaptureRetries = 0;
    uint32 LastSamples = 0;
    bool bPathTracing = false;
    bool bSettingsApplied = false;
    float ExposureEV100 = 0.0f;
    bool bExposureLocked = false;
    // Console variable values to restore after a capture.
    int32 SavedVSync = 1;
    int32 SavedProgressDisplay = 1;
    int32 SavedDenoiserAsset = 0;
    float SavedScreenPercentage = 100.0f;
    int32 SavedDynamicResolutionMode = 0;
    FDelegateHandle CapturedHandle;
    FDelegateHandle ProcessedHandle;
};
