#include "Sh3dFrameCapture.h"
#include "Dom/JsonObject.h"
#include "Engine/GameViewportClient.h"
#include "ImageUtils.h"
#include "Misc/CommandLine.h"
#include "Misc/FileHelper.h"
#include "Misc/Paths.h"
#include "Serialization/JsonSerializer.h"
#include "UnrealClient.h"

FSh3dFrameCapture::FSh3dFrameCapture(const FString& InDirectory) : Directory(InDirectory)
{
    FParse::Value(FCommandLine::Get(), TEXT("Sh3dCaptureFrames="), TargetFrames);
    TargetFrames = FMath::Clamp(TargetFrames, 0, 120);
    if (TargetFrames >= 2 && !Directory.IsEmpty())
    {
        CaptureHandle = UGameViewportClient::OnScreenshotCaptured().AddRaw(this, &FSh3dFrameCapture::OnFrame);
    }
}

FSh3dFrameCapture::~FSh3dFrameCapture()
{
    UGameViewportClient::OnScreenshotCaptured().Remove(CaptureHandle);
}

void FSh3dFrameCapture::Tick(bool bReady)
{
    if (!CaptureHandle.IsValid() || CapturedFrames >= TargetFrames || bPending || !bReady) { return; }
    const double Now = FPlatformTime::Seconds();
    if (ReadyAt == 0) { ReadyAt = Now; }
    if (Now - ReadyAt < 8.0) { return; }
    bPending = true;
    FScreenshotRequest::RequestScreenshot(FPaths::Combine(Directory, TEXT("visual-frame.png")), false, false);
}

void FSh3dFrameCapture::OnFrame(int32 Width, int32 Height, const TArray<FColor>& Colors)
{
    if (!bPending) { return; }
    bPending = false;
    ++CapturedFrames;
    if (Previous.Num() == Colors.Num())
    {
        double Difference = 0;
        int32 Changed = 0;
        for (int32 Index = 0; Index < Colors.Num(); ++Index)
        {
            const FColor A = Previous[Index], B = Colors[Index];
            const int32 R = FMath::Abs(int32(A.R) - B.R);
            const int32 G = FMath::Abs(int32(A.G) - B.G);
            const int32 Blue = FMath::Abs(int32(A.B) - B.B);
            Difference += (R + G + Blue) / 3.0;
            Changed += FMath::Max3(R, G, Blue) > 16;
        }
        MeanDifferences.Add(Difference / Colors.Num());
        ChangedFractions.Add(double(Changed) / Colors.Num());
    }
    Previous = Colors;
    if (CapturedFrames == 1 || CapturedFrames == TargetFrames)
    {
        TArray64<uint8> Png;
        FImageUtils::PNGCompressImageArray(Width, Height, Colors, Png);
        FFileHelper::SaveArrayToFile(Png, *FPaths::Combine(Directory,
            CapturedFrames == 1 ? TEXT("visual-first.png") : TEXT("visual-last.png")));
    }
    if (CapturedFrames == TargetFrames)
    {
        const TSharedRef<FJsonObject> Result = MakeShared<FJsonObject>();
        Result->SetNumberField(TEXT("frames"), CapturedFrames);
        Result->SetNumberField(TEXT("width"), Width);
        Result->SetNumberField(TEXT("height"), Height);
        TArray<TSharedPtr<FJsonValue>> Means, Fractions;
        for (double Value : MeanDifferences) { Means.Add(MakeShared<FJsonValueNumber>(Value)); }
        for (double Value : ChangedFractions) { Fractions.Add(MakeShared<FJsonValueNumber>(Value)); }
        Result->SetArrayField(TEXT("mean_absolute_rgb_difference"), Means);
        Result->SetArrayField(TEXT("fraction_changing_more_than_16"), Fractions);
        FString Json;
        FJsonSerializer::Serialize(Result, TJsonWriterFactory<>::Create(&Json));
        FFileHelper::SaveStringToFile(Json, *FPaths::Combine(Directory, TEXT("visual-stability.json")));
        Previous.Empty();
    }
}
