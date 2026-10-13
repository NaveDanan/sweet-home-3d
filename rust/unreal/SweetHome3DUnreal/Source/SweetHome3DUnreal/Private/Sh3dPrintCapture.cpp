#include "Sh3dPrintCapture.h"

#include "Async/Async.h"
#include "Dom/JsonObject.h"
#include "Engine/GameViewportClient.h"
#include "ImageUtils.h"
#include "Misc/FileHelper.h"
#include "Misc/Paths.h"
#include "Policies/CondensedJsonPrintPolicy.h"
#include "Serialization/JsonReader.h"
#include "Serialization/JsonSerializer.h"
#include "Sh3dAsyncJsonPublisher.h"
#include "UnrealClient.h"

namespace
{
constexpr int32 PrintCaptureProtocolVersion = 3;
constexpr double RequestPollSeconds = 0.05;
// A settled view only has to redraw without the HUD and selection outlines;
// an interactive one is switched to settled quality and needs time for
// Lumen and temporal upsampling to converge.
constexpr double SettledPresentationSeconds = 0.25;
constexpr double ConvergencePresentationSeconds = 1.5;
constexpr double ReadyTimeoutSeconds = 4.0;
constexpr double CaptureTimeoutSeconds = 2.0;
const TCHAR* RequestFileName = TEXT("print-capture-request.json");

FString StillFileName(uint64 Sequence)
{
    return FString::Printf(
        TEXT("print-capture-%016llx.png"),
        static_cast<unsigned long long>(Sequence));
}

bool ReadRequest(const FString& Path, uint64& OutSequence, int32& OutProtocolVersion)
{
    FString Json;
    if (!FFileHelper::LoadFileToString(Json, *Path))
    {
        return false;
    }
    TSharedPtr<FJsonObject> Root;
    const TSharedRef<TJsonReader<>> Reader = TJsonReaderFactory<>::Create(Json);
    return FJsonSerializer::Deserialize(Reader, Root)
        && Root.IsValid()
        && Root->TryGetNumberField(TEXT("sequence"), OutSequence)
        && Root->TryGetNumberField(TEXT("protocol_version"), OutProtocolVersion);
}

FString ResultJson(
    uint64 Sequence,
    const FString& File,
    int32 Width,
    int32 Height,
    const FString& Error)
{
    const TSharedRef<FJsonObject> Root = MakeShared<FJsonObject>();
    Root->SetNumberField(TEXT("protocol_version"), PrintCaptureProtocolVersion);
    Root->SetNumberField(TEXT("sequence"), static_cast<double>(Sequence));
    Root->SetStringField(TEXT("file"), File);
    Root->SetNumberField(TEXT("width"), Width);
    Root->SetNumberField(TEXT("height"), Height);
    Root->SetStringField(TEXT("error"), Error);
    FString Json;
    const TSharedRef<TJsonWriter<TCHAR, TCondensedJsonPrintPolicy<TCHAR>>> Writer =
        TJsonWriterFactory<TCHAR, TCondensedJsonPrintPolicy<TCHAR>>::Create(&Json);
    FJsonSerializer::Serialize(Root, Writer);
    return Json;
}
}

FSh3dPrintCapture::FSh3dPrintCapture(const FString& InSessionDirectory)
    : SessionDirectory(InSessionDirectory)
{
    if (SessionDirectory.IsEmpty())
    {
        return;
    }
    ResultPublisher = MakeShared<FSh3dAsyncJsonPublisher, ESPMode::ThreadSafe>(
        SessionDirectory,
        TEXT("print-capture.next.json"),
        TEXT("print-capture.json"));
    // A restarted viewer must not answer a request its predecessor saw.
    int32 IgnoredVersion = 0;
    ReadRequest(FPaths::Combine(SessionDirectory, RequestFileName), LastSequence, IgnoredVersion);
}

FSh3dPrintCapture::~FSh3dPrintCapture()
{
    Unbind();
}

void FSh3dPrintCapture::Tick(double Now, bool bSceneReady, bool bQualitySettled)
{
    if (!ResultPublisher.IsValid())
    {
        return;
    }
    switch (Phase)
    {
    case EPhase::Idle:
        if (Now >= NextPollTime)
        {
            NextPollTime = Now + RequestPollSeconds;
            PollRequest(Now, bQualitySettled);
        }
        return;
    case EPhase::Preparing:
        if (!bSceneReady)
        {
            CaptureNotBefore = Now + SettleSeconds;
        }
        if (Now - RequestTime > ReadyTimeoutSeconds)
        {
            Fail(bSceneReady
                ? TEXT("Unreal Engine was busy capturing another image")
                : TEXT("the Unreal Engine 3D view isn't showing the home"));
            return;
        }
        if (!bSceneReady || Now < CaptureNotBefore || FScreenshotRequest::IsScreenshotRequested())
        {
            return;
        }
        CapturedHandle = UGameViewportClient::OnScreenshotCaptured().AddRaw(
            this,
            &FSh3dPrintCapture::OnScreenshotCaptured);
        ProcessedHandle = FScreenshotRequest::OnScreenshotRequestProcessed().AddRaw(
            this,
            &FSh3dPrintCapture::OnScreenshotProcessed);
        Phase = EPhase::Capturing;
        CaptureRequestTime = Now;
        FScreenshotRequest::RequestScreenshot(
            FPaths::Combine(SessionDirectory, StillFileName(PendingSequence)),
            false,
            false);
        return;
    case EPhase::Capturing:
        if (Now - CaptureRequestTime > CaptureTimeoutSeconds)
        {
            Fail(TEXT("Unreal Engine didn't capture the 3D view in time"));
        }
        return;
    }
}

void FSh3dPrintCapture::PollRequest(double Now, bool bQualitySettled)
{
    uint64 Sequence = 0;
    int32 ProtocolVersion = 0;
    if (!ReadRequest(FPaths::Combine(SessionDirectory, RequestFileName), Sequence, ProtocolVersion)
        || Sequence <= LastSequence)
    {
        return;
    }
    LastSequence = Sequence;
    PendingSequence = Sequence;
    if (ProtocolVersion != PrintCaptureProtocolVersion)
    {
        Fail(FString::Printf(
            TEXT("unsupported print capture protocol %d"),
            ProtocolVersion));
        return;
    }
    Phase = EPhase::Preparing;
    RequestTime = Now;
    SettleSeconds = bQualitySettled ? SettledPresentationSeconds : ConvergencePresentationSeconds;
    CaptureNotBefore = Now + SettleSeconds;
}

void FSh3dPrintCapture::OnScreenshotCaptured(
    int32 Width,
    int32 Height,
    const TArray<FColor>& Colors)
{
    if (Phase != EPhase::Capturing)
    {
        return;
    }
    Unbind();
    Phase = EPhase::Idle;
    if (Width <= 0 || Height <= 0 || Colors.Num() != Width * Height)
    {
        ResultPublisher->Queue(ResultJson(
            PendingSequence,
            FString(),
            0,
            0,
            TEXT("Unreal Engine returned an empty 3D view")));
        return;
    }
    // PNG compression of a full viewport takes long enough to hitch the live
    // view, so it runs off the game thread. The result is published only once
    // the still is on disk.
    const TSharedRef<FSh3dAsyncJsonPublisher, ESPMode::ThreadSafe> Publisher =
        ResultPublisher.ToSharedRef();
    const uint64 Sequence = PendingSequence;
    const FString FileName = StillFileName(Sequence);
    const FString Path = FPaths::Combine(SessionDirectory, FileName);
    AsyncTask(
        ENamedThreads::AnyBackgroundThreadNormalTask,
        [Publisher, Pixels = TArray<FColor>(Colors), Path, FileName, Width, Height, Sequence]()
        {
            TArray64<uint8> Png;
            FImageUtils::PNGCompressImageArray(Width, Height, Pixels, Png);
            if (Png.IsEmpty() || !FFileHelper::SaveArrayToFile(Png, *Path))
            {
                Publisher->Queue(ResultJson(
                    Sequence,
                    FString(),
                    0,
                    0,
                    TEXT("Unreal Engine couldn't save the 3D view")));
                return;
            }
            Publisher->Queue(ResultJson(Sequence, FileName, Width, Height, FString()));
        });
}

void FSh3dPrintCapture::OnScreenshotProcessed()
{
    // The capture delegate runs first; still capturing means the read back
    // of the viewport failed.
    if (Phase == EPhase::Capturing)
    {
        Fail(TEXT("Unreal Engine couldn't read the 3D view back"));
    }
}

void FSh3dPrintCapture::Fail(const FString& Error)
{
    Unbind();
    Phase = EPhase::Idle;
    ResultPublisher->Queue(ResultJson(PendingSequence, FString(), 0, 0, Error));
}

void FSh3dPrintCapture::Unbind()
{
    if (CapturedHandle.IsValid())
    {
        UGameViewportClient::OnScreenshotCaptured().Remove(CapturedHandle);
        CapturedHandle.Reset();
    }
    if (ProcessedHandle.IsValid())
    {
        FScreenshotRequest::OnScreenshotRequestProcessed().Remove(ProcessedHandle);
        ProcessedHandle.Reset();
    }
}
