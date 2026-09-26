#pragma once
#include "CoreMinimal.h"

// Opt-in stationary-frame comparison. GPU readback perturbs frame timing, so
// this diagnostic must run separately from the 60 Hz performance measurement.
class FSh3dFrameCapture
{
public:
    explicit FSh3dFrameCapture(const FString& InDirectory);
    ~FSh3dFrameCapture();
    void Tick(bool bReady);

private:
    void OnFrame(int32 Width, int32 Height, const TArray<FColor>& Colors);
    FString Directory;
    int32 TargetFrames = 0;
    int32 CapturedFrames = 0;
    double ReadyAt = 0;
    bool bPending = false;
    FDelegateHandle CaptureHandle;
    TArray<FColor> Previous;
    TArray<double> MeanDifferences;
    TArray<double> ChangedFractions;
};
