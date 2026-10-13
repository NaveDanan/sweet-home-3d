#include "Sh3dCinematicCapture.h"

#include "Async/Async.h"
#include "Camera/CameraTypes.h"
#include "DataDrivenShaderPlatformInfo.h"
#include "Dom/JsonObject.h"
#include "Engine/GameViewportClient.h"
#include "Engine/World.h"
#include "HAL/IConsoleManager.h"
#include "ImageUtils.h"
#include "Misc/FileHelper.h"
#include "Misc/Paths.h"
#include "Policies/CondensedJsonPrintPolicy.h"
#include "RenderUtils.h"
#include "RHI.h"
#include "RHIGlobals.h"
#include "SceneManagement.h"
#include "SceneView.h"
#include "SceneViewExtension.h"
#include "Serialization/JsonReader.h"
#include "Serialization/JsonSerializer.h"
#include "Sh3dAsyncJsonPublisher.h"
#include "Slate/SceneViewport.h"
#include "UnrealClient.h"

namespace
{
constexpr int32 CinematicCaptureProtocolVersion = 3;
constexpr double RequestPollSeconds = 0.05;
constexpr double ProgressPublishSeconds = 0.25;
constexpr double SceneReadyTimeoutSeconds = 10.0;
constexpr double ViewportResizeTimeoutSeconds = 10.0;
// Frames stop arriving when the viewer window is not drawn at all; give up
// rather than wait for the full render budget.
constexpr double NoFrameTimeoutSeconds = 6.0;
constexpr double TotalTimeoutSeconds = 20.0 * 60.0;
constexpr double CaptureTimeoutSeconds = 10.0;
// Auto exposure and Lumen need a moment after the view changes before the
// metered exposure means anything.
constexpr double MeteringSeconds = 0.75;
constexpr uint64 MeteringFrames = 30;
constexpr double LockingSeconds = 0.25;
constexpr uint64 LockingFrames = 6;
constexpr uint64 PreparingFrames = 3;
constexpr int32 ConvergedFramesBeforeCapture = 2;
// A captured frame whose accumulation restarted underneath the read back is
// discarded and accumulated again this many times before the capture fails.
constexpr int32 MaximumCaptureRetries = 4;
constexpr int32 MaximumDimension = 8192;
constexpr int32 MaximumSamplesPerPixel = 65536;
constexpr int32 MaximumBounces = 100;
constexpr int32 MaximumWarmupFrames = 2000;
// A common full-frame filmback; the host maps its lens radius through it.
constexpr float SensorWidthMillimetres = 24.576f;
const TCHAR* RequestFileName = TEXT("cinematic-capture-request.json");

FString StillFileName(uint64 Sequence)
{
    return FString::Printf(
        TEXT("cinematic-capture-%016llx.png"),
        static_cast<unsigned long long>(Sequence));
}

bool ReadVector(const TSharedPtr<FJsonObject>& Object, const TCHAR* Name, FVector& Out)
{
    const TArray<TSharedPtr<FJsonValue>>* Values = nullptr;
    if (!Object.IsValid() || !Object->TryGetArrayField(Name, Values) || !Values || Values->Num() != 3)
    {
        return false;
    }
    double Components[3];
    for (int32 Index = 0; Index < 3; ++Index)
    {
        if (!(*Values)[Index].IsValid() || !(*Values)[Index]->TryGetNumber(Components[Index])
            || !FMath::IsFinite(Components[Index]))
        {
            return false;
        }
    }
    Out = FVector(Components[0], Components[1], Components[2]);
    return true;
}

double NumberOr(const TSharedPtr<FJsonObject>& Object, const TCHAR* Name, double Fallback)
{
    double Value = Fallback;
    if (Object.IsValid() && Object->TryGetNumberField(Name, Value) && FMath::IsFinite(Value))
    {
        return Value;
    }
    return Fallback;
}

bool BoolOr(const TSharedPtr<FJsonObject>& Object, const TCHAR* Name, bool bFallback)
{
    bool bValue = bFallback;
    if (Object.IsValid() && Object->TryGetBoolField(Name, bValue))
    {
        return bValue;
    }
    return bFallback;
}

TSharedPtr<FJsonObject> ObjectField(const TSharedPtr<FJsonObject>& Object, const TCHAR* Name)
{
    const TSharedPtr<FJsonObject>* Value = nullptr;
    return Object.IsValid() && Object->TryGetObjectField(Name, Value) && Value ? *Value : nullptr;
}

// Reads the request header; the body is validated separately so an invalid
// request still answers its own sequence with an error.
bool ReadRequest(const FString& Path, FSh3dCinematicCaptureRequest& Out, FString& Error)
{
    FString Json;
    if (!FFileHelper::LoadFileToString(Json, *Path))
    {
        return false;
    }
    TSharedPtr<FJsonObject> Root;
    const TSharedRef<TJsonReader<>> Reader = TJsonReaderFactory<>::Create(Json);
    if (!FJsonSerializer::Deserialize(Reader, Root)
        || !Root.IsValid()
        || !Root->TryGetNumberField(TEXT("sequence"), Out.Sequence)
        || !Root->TryGetNumberField(TEXT("protocol_version"), Out.ProtocolVersion))
    {
        return false;
    }
    Out.bCancel = BoolOr(Root, TEXT("cancel"), false);
    if (Out.bCancel)
    {
        return true;
    }
    if (Out.ProtocolVersion != CinematicCaptureProtocolVersion)
    {
        Error = FString::Printf(TEXT("unsupported cinematic capture protocol %d"), Out.ProtocolVersion);
        return true;
    }
    Out.Width = static_cast<int32>(NumberOr(Root, TEXT("width"), 0.0));
    Out.Height = static_cast<int32>(NumberOr(Root, TEXT("height"), 0.0));
    if (Out.Width <= 0 || Out.Height <= 0 || Out.Width > MaximumDimension || Out.Height > MaximumDimension)
    {
        Error = FString::Printf(
            TEXT("cinematic capture size %dx%d is out of range"), Out.Width, Out.Height);
        return true;
    }
    const TSharedPtr<FJsonObject> Camera = ObjectField(Root, TEXT("camera"));
    if (!ReadVector(Camera, TEXT("position_cm"), Out.Position)
        || !ReadVector(Camera, TEXT("forward"), Out.Forward)
        || !ReadVector(Camera, TEXT("up"), Out.Up)
        || Out.Forward.IsNearlyZero()
        || Out.Up.IsNearlyZero()
        || FVector::Parallel(Out.Forward.GetSafeNormal(), Out.Up.GetSafeNormal()))
    {
        Error = TEXT("cinematic capture camera was invalid");
        return true;
    }
    Out.HorizontalFieldOfViewDegrees =
        static_cast<float>(NumberOr(Camera, TEXT("horizontal_field_of_view_degrees"), 0.0));
    if (Out.HorizontalFieldOfViewDegrees < 1.0f || Out.HorizontalFieldOfViewDegrees > 175.0f)
    {
        Error = TEXT("cinematic capture field of view was out of range");
        return true;
    }
    FVector SunDirection;
    FVector SunColor;
    if (ReadVector(Camera, TEXT("sun_direction"), SunDirection)
        && !SunDirection.IsNearlyZero()
        && ReadVector(Camera, TEXT("sun_color_linear"), SunColor))
    {
        FSh3dCameraSunState Sun;
        Sun.Direction = SunDirection;
        Sun.ColorLinear = FLinearColor(SunColor.X, SunColor.Y, SunColor.Z);
        Sun.bDaylight = BoolOr(Camera, TEXT("daylight"), true);
        Out.Sun = Sun;
    }
    const TSharedPtr<FJsonObject> Projection = ObjectField(Root, TEXT("projection"));
    Out.ProjectionOffset = FVector2D(
        NumberOr(Projection, TEXT("offset_x"), 0.0),
        NumberOr(Projection, TEXT("offset_y"), 0.0));
    const TSharedPtr<FJsonObject> Lens = ObjectField(Root, TEXT("lens"));
    FString LensKind = TEXT("pinhole");
    if (Lens.IsValid())
    {
        Lens->TryGetStringField(TEXT("kind"), LensKind);
    }
    Out.FocusDistanceCm = static_cast<float>(NumberOr(Lens, TEXT("focus_distance_cm"), 0.0));
    Out.LensRadiusCm = static_cast<float>(NumberOr(Lens, TEXT("lens_radius_cm"), 0.0));
    Out.bThinLens = LensKind == TEXT("thin") && Out.FocusDistanceCm > 0.0f && Out.LensRadiusCm > 0.0f;
    const TSharedPtr<FJsonObject> Render = ObjectField(Root, TEXT("render"));
    Out.bPathTracing = BoolOr(Render, TEXT("path_tracing"), true);
    Out.SamplesPerPixel = FMath::Clamp(
        static_cast<int32>(NumberOr(Render, TEXT("samples_per_pixel"), 256.0)), 1, MaximumSamplesPerPixel);
    Out.MaxBounces = FMath::Clamp(
        static_cast<int32>(NumberOr(Render, TEXT("max_bounces"), 8.0)), 1, MaximumBounces);
    Out.bDenoise = BoolOr(Render, TEXT("denoise"), true);
    Out.WarmupFrames = FMath::Clamp(
        static_cast<int32>(NumberOr(Render, TEXT("warmup_frames"), 90.0)), 1, MaximumWarmupFrames);
    Out.bReferenceAtmosphere = BoolOr(Render, TEXT("reference_atmosphere"), false);
    double FixedEV100 = 0.0;
    if (Render.IsValid() && Render->TryGetNumberField(TEXT("fixed_ev100"), FixedEV100)
        && FMath::IsFinite(FixedEV100))
    {
        Out.FixedEV100 = static_cast<float>(FMath::Clamp(FixedEV100, -20.0, 30.0));
    }
    return true;
}

FString CondensedJson(const TSharedRef<FJsonObject>& Root)
{
    FString Json;
    const TSharedRef<TJsonWriter<TCHAR, TCondensedJsonPrintPolicy<TCHAR>>> Writer =
        TJsonWriterFactory<TCHAR, TCondensedJsonPrintPolicy<TCHAR>>::Create(&Json);
    FJsonSerializer::Serialize(Root, Writer);
    return Json;
}

IConsoleVariable* FindConsoleVariable(const TCHAR* Name)
{
    return IConsoleManager::Get().FindConsoleVariable(Name);
}

int32 ConsoleInt(const TCHAR* Name, int32 Fallback)
{
    const IConsoleVariable* Variable = FindConsoleVariable(Name);
    return Variable ? Variable->GetInt() : Fallback;
}

float ConsoleFloat(const TCHAR* Name, float Fallback)
{
    const IConsoleVariable* Variable = FindConsoleVariable(Name);
    return Variable ? Variable->GetFloat() : Fallback;
}

// Anything the viewer guarantees at runtime must be written with
// ECVF_SetByCode, or `[SystemSettings]` silently wins.
void AssertConsoleInt(const TCHAR* Name, int32 Value)
{
    if (IConsoleVariable* Variable = FindConsoleVariable(Name))
    {
        if (Variable->GetInt() != Value)
        {
            Variable->Set(Value, ECVF_SetByCode);
        }
    }
}

void AssertConsoleFloat(const TCHAR* Name, float Value)
{
    if (IConsoleVariable* Variable = FindConsoleVariable(Name))
    {
        if (!FMath::IsNearlyEqual(Variable->GetFloat(), Value))
        {
            Variable->Set(Value, ECVF_SetByCode);
        }
    }
}

// Mirrors LuminanceMaxFromLensAttenuation() in the renderer, which maps
// EV100 to the scene luminance the eye adaptation exposes as middle grey.
float LuminanceMax()
{
    const bool bExtendedRange = ConsoleInt(TEXT("r.DefaultFeature.AutoExposure.ExtendDefaultLuminanceRange"), 0) != 0;
    if (!bExtendedRange)
    {
        return 1.0f;
    }
    const float LensAttenuation = ConsoleFloat(TEXT("r.EyeAdaptation.LensAttenuation"), 0.78f);
    return 0.78f / FMath::Max(LensAttenuation, 0.01f);
}

UGameViewportClient* GameViewportOf(UWorld* World)
{
    return World ? World->GetGameViewport() : nullptr;
}
}

// Overrides the game view while a capture is active: the host camera, an
// off-centre projection for tiles, the lens, the render quality and a fixed
// exposure. It also observes each rendered frame so the capture can count
// frames, read the metered exposure and follow path tracer convergence. All
// hooks used run on the game thread.
class FSh3dCinematicViewExtension final : public FSceneViewExtensionBase
{
public:
    explicit FSh3dCinematicViewExtension(const FAutoRegister& AutoRegister)
        : FSceneViewExtensionBase(AutoRegister)
    {
    }

    void Activate(const FSh3dCinematicCaptureRequest& InRequest, bool bInPathTracing)
    {
        Request = InRequest;
        bPathTracing = bInPathTracing;
        Rotation = FRotationMatrix::MakeFromXZ(
            Request.Forward.GetSafeNormal(),
            Request.Up.GetSafeNormal()).Rotator();
        // The lens radius is a world-space quantity, so the f-stop follows
        // this capture's (possibly widened tile) field of view.
        FStop = 0.0f;
        if (Request.bThinLens)
        {
            const float HalfFov = FMath::DegreesToRadians(Request.HorizontalFieldOfViewDegrees) * 0.5f;
            const float FocalLengthCm = 0.5f * SensorWidthMillimetres * 0.1f / FMath::Max(FMath::Tan(HalfFov), 0.001f);
            FStop = FMath::Clamp(FocalLengthCm / (2.0f * Request.LensRadiusCm), 0.5f, 64.0f);
        }
        bExposureLocked = false;
        bCameraCutPending = true;
        FrameCount = 0;
        LastExposure = 0.0f;
        LastSampleIndex = 0;
        bActive = true;
    }

    void Deactivate()
    {
        bActive = false;
        bExposureLocked = false;
    }

    void LockExposure(float EV100)
    {
        FixedEV100 = EV100;
        bExposureLocked = true;
        // Forcing the adaptation to its target avoids blending frames from
        // the previous exposure into the accumulation.
        bCameraCutPending = true;
    }

    uint64 FramesRendered() const { return FrameCount; }
    float MeteredExposure() const { return LastExposure; }
    uint32 SampleIndex() const { return LastSampleIndex; }

    // The path tracer's sample count right now rather than as the last frame
    // was set up. Meaningful on the game thread once rendering has been
    // flushed, which reading a screenshot back does.
    uint32 CurrentSampleIndex() const
    {
#if RHI_RAYTRACING
        return LastViewState ? LastViewState->GetPathTracingSampleIndex() : 0;
#else
        return 0;
#endif
    }

    virtual void SetupViewFamily(FSceneViewFamily& InViewFamily) override
    {
        if (!bActive)
        {
            return;
        }
        InViewFamily.EngineShowFlags.SetPathTracing(bPathTracing);
        if (bExposureLocked)
        {
            InViewFamily.ExposureSettings.bFixed = true;
            InViewFamily.ExposureSettings.FixedEV100 = FixedEV100;
        }
    }

    virtual void SetupView(FSceneViewFamily& InViewFamily, FSceneView& InView) override
    {
        if (!bActive)
        {
            return;
        }
        if (bCameraCutPending)
        {
            InView.bCameraCut = true;
            bCameraCutPending = false;
        }
        ++FrameCount;
        LastViewState = InView.State;
        if (InView.State)
        {
            LastExposure = InView.State->GetLastEyeAdaptationExposure();
#if RHI_RAYTRACING
            LastSampleIndex = InView.State->GetPathTracingSampleIndex();
#endif
        }
    }

    virtual void SetupViewPoint(APlayerController* Player, FMinimalViewInfo& InViewInfo) override
    {
        if (!bActive)
        {
            return;
        }
        InViewInfo.Location = Request.Position;
        InViewInfo.Rotation = Rotation;
        InViewInfo.FOV = Request.HorizontalFieldOfViewDegrees;
        InViewInfo.AspectRatioAxisConstraint = AspectRatio_MaintainXFOV;
        InViewInfo.bConstrainAspectRatio = false;
        InViewInfo.OffCenterProjectionOffset = Request.ProjectionOffset;
        InViewInfo.PostProcessBlendWeight = 1.0f;
        FPostProcessSettings& Settings = InViewInfo.PostProcessSettings;
        // A photograph, not a game frame: no vignette, grain, fringe, flares
        // or motion blur.
        Settings.bOverride_VignetteIntensity = true;
        Settings.VignetteIntensity = 0.0f;
        Settings.bOverride_FilmGrainIntensity = true;
        Settings.FilmGrainIntensity = 0.0f;
        Settings.bOverride_SceneFringeIntensity = true;
        Settings.SceneFringeIntensity = 0.0f;
        Settings.bOverride_MotionBlurAmount = true;
        Settings.MotionBlurAmount = 0.0f;
        Settings.bOverride_LensFlareIntensity = true;
        Settings.LensFlareIntensity = 0.0f;
        Settings.bOverride_PathTracingSamplesPerPixel = true;
        Settings.PathTracingSamplesPerPixel = Request.SamplesPerPixel;
        Settings.bOverride_PathTracingMaxBounces = true;
        Settings.PathTracingMaxBounces = Request.MaxBounces;
        Settings.bOverride_PathTracingEnableDenoiser = true;
        Settings.PathTracingEnableDenoiser = Request.bDenoise ? 1 : 0;
        Settings.bOverride_PathTracingEnableReferenceDOF = true;
        Settings.PathTracingEnableReferenceDOF = Request.bThinLens ? 1 : 0;
        Settings.bOverride_PathTracingEnableReferenceAtmosphere = true;
        Settings.PathTracingEnableReferenceAtmosphere = Request.bReferenceAtmosphere ? 1 : 0;
        Settings.bOverride_PathTracingEnableEmissiveMaterials = true;
        Settings.PathTracingEnableEmissiveMaterials = 1;
        Settings.bOverride_DepthOfFieldFocalDistance = true;
        Settings.bOverride_DepthOfFieldFstop = true;
        Settings.bOverride_DepthOfFieldSensorWidth = true;
        Settings.DepthOfFieldSensorWidth = SensorWidthMillimetres;
        if (Request.bThinLens)
        {
            Settings.DepthOfFieldFocalDistance = Request.FocusDistanceCm;
            Settings.DepthOfFieldFstop = FStop;
        }
        else
        {
            // A focal distance of zero disables depth of field entirely.
            Settings.DepthOfFieldFocalDistance = 0.0f;
            Settings.DepthOfFieldFstop = 32.0f;
        }
        if (!bPathTracing)
        {
            Settings.bOverride_LumenFinalGatherQuality = true;
            Settings.LumenFinalGatherQuality = 4.0f;
            Settings.bOverride_LumenReflectionQuality = true;
            Settings.LumenReflectionQuality = 4.0f;
        }
    }

    virtual bool IsActiveThisFrame_Internal(const FSceneViewExtensionContext& Context) const override
    {
        return bActive;
    }

private:
    FSh3dCinematicCaptureRequest Request;
    FRotator Rotation = FRotator::ZeroRotator;
    float FStop = 0.0f;
    float FixedEV100 = 0.0f;
    bool bActive = false;
    bool bPathTracing = false;
    bool bExposureLocked = false;
    bool bCameraCutPending = false;
    uint64 FrameCount = 0;
    float LastExposure = 0.0f;
    uint32 LastSampleIndex = 0;
    // The player's view state; it outlives every capture.
    FSceneViewStateInterface* LastViewState = nullptr;
};

#if WITH_DEV_AUTOMATION_TESTS
void Sh3dCinematicCaptureTest::ApplyRequestView(
    const FSh3dCinematicCaptureRequest& Request, FMinimalViewInfo& View)
{
    // Exercise the actual registered extension callback, including precedence,
    // without starting a screenshot or changing global capture console state.
    TSharedRef<FSh3dCinematicViewExtension, ESPMode::ThreadSafe> Extension =
        FSceneViewExtensions::NewExtension<FSh3dCinematicViewExtension>();
    Extension->Activate(Request, false);
    Extension->SetupViewPoint(nullptr, View);
    Extension->Deactivate();
}
#endif

FSh3dCinematicCapture::FSh3dCinematicCapture(const FString& InSessionDirectory)
    : SessionDirectory(InSessionDirectory)
{
    if (SessionDirectory.IsEmpty())
    {
        return;
    }
    ResultPublisher = MakeShared<FSh3dAsyncJsonPublisher, ESPMode::ThreadSafe>(
        SessionDirectory,
        TEXT("cinematic-capture.next.json"),
        TEXT("cinematic-capture.json"));
    ProgressPublisher = MakeShared<FSh3dAsyncJsonPublisher, ESPMode::ThreadSafe>(
        SessionDirectory,
        TEXT("cinematic-capture-progress.next.json"),
        TEXT("cinematic-capture-progress.json"));
    // A restarted viewer must not answer a request its predecessor saw.
    FSh3dCinematicCaptureRequest Previous;
    FString IgnoredError;
    if (ReadRequest(FPaths::Combine(SessionDirectory, RequestFileName), Previous, IgnoredError))
    {
        LastSequence = Previous.Sequence;
    }
}

FSh3dCinematicCapture::~FSh3dCinematicCapture()
{
    Unbind();
    if (ViewExtension.IsValid())
    {
        ViewExtension->Deactivate();
    }
    if (UWorld* World = ActiveWorld.Get())
    {
        RestoreRenderSettings(World);
    }
}

bool FSh3dCinematicCapture::IsPathTracingAvailable()
{
    return IsRayTracingEnabled()
        && GRHISupportsRayTracing
        && GRHISupportsRayTracingShaders
        && FDataDrivenShaderPlatformInfo::GetSupportsPathTracing(GMaxRHIShaderPlatform)
        && ConsoleInt(TEXT("r.PathTracing"), 1) != 0;
}

void FSh3dCinematicCapture::Tick(double Now, UWorld* World, bool bSceneReady)
{
    if (!ResultPublisher.IsValid())
    {
        return;
    }
    if (Now >= NextPollTime)
    {
        NextPollTime = Now + RequestPollSeconds;
        PollRequest(Now, World);
    }
    if (Phase != EPhase::Idle)
    {
        TickActive(Now, World, bSceneReady);
    }
}

void FSh3dCinematicCapture::PollRequest(double Now, UWorld* World)
{
    FSh3dCinematicCaptureRequest Incoming;
    FString Error;
    if (!ReadRequest(FPaths::Combine(SessionDirectory, RequestFileName), Incoming, Error)
        || Incoming.Sequence <= LastSequence)
    {
        return;
    }
    LastSequence = Incoming.Sequence;
    if (Phase != EPhase::Idle)
    {
        // The host moved on; the answer for the old sequence is no longer
        // awaited, but the state must be restored before anything else.
        Fail(TEXT("superseded by a newer cinematic capture request"));
    }
    if (Incoming.bCancel)
    {
        return;
    }
    Request = Incoming;
    if (!Error.IsEmpty())
    {
        Fail(Error);
        return;
    }
    if (!World || !GameViewportOf(World))
    {
        Fail(TEXT("the Unreal Engine 3D view has no viewport"));
        return;
    }
    Start(Now, World);
}

void FSh3dCinematicCapture::Start(double Now, UWorld* World)
{
    if (!ViewExtension.IsValid())
    {
        ViewExtension = FSceneViewExtensions::NewExtension<FSh3dCinematicViewExtension>();
    }
    ActiveWorld = World;
    bPathTracing = Request.bPathTracing && IsPathTracingAvailable();
    ViewExtension->Activate(Request, bPathTracing);
    RequestTime = Now;
    LastObservedFrame = ViewExtension->FramesRendered();
    LastFrameObservedTime = Now;
    LastTickTime = Now;
    ConvergedFrames = 0;
    CaptureRetries = 0;
    LastSamples = 0;
    ExposureEV100 = 0.0f;
    bExposureLocked = false;
    RenderStartTime = 0.0;
    NextProgressTime = 0.0;
    ApplyRenderSettings(World);
    UE_LOG(
        LogTemp,
        Display,
        TEXT("SH3D_CAPTURE start sequence=%llu size=%dx%d path_tracing=%d spp=%d bounces=%d denoise=%d warmup=%d"),
        static_cast<unsigned long long>(Request.Sequence),
        Request.Width,
        Request.Height,
        bPathTracing ? 1 : 0,
        Request.SamplesPerPixel,
        Request.MaxBounces,
        Request.bDenoise ? 1 : 0,
        Request.WarmupFrames);
    EnterPhase(EPhase::Preparing, Now);
    PublishProgress(Now, true);
    // `-Sh3dDebugCaptureStallSeconds=N` blocks the game thread once, the way
    // the first path-traced frame on a machine does while the driver compiles
    // its ray tracing pipeline, so the host's tolerance can be exercised.
    static bool bDebugStallSpent = false;
    float DebugStallSeconds = 0.0f;
    if (!bDebugStallSpent
        && FParse::Value(FCommandLine::Get(), TEXT("Sh3dDebugCaptureStallSeconds="), DebugStallSeconds)
        && DebugStallSeconds > 0.0f)
    {
        bDebugStallSpent = true;
        UE_LOG(LogTemp, Display, TEXT("SH3D_CAPTURE debug stall %.1fs"), DebugStallSeconds);
        FPlatformProcess::Sleep(DebugStallSeconds);
    }
}

void FSh3dCinematicCapture::EnterPhase(EPhase NewPhase, double Now)
{
    Phase = NewPhase;
    PhaseStartTime = Now;
    PhaseStartFrame = ViewExtension.IsValid() ? ViewExtension->FramesRendered() : 0;
    UE_LOG(
        LogTemp,
        Display,
        TEXT("SH3D_CAPTURE phase=%s frame=%llu samples=%u at %.2fs"),
        PhaseName(),
        static_cast<unsigned long long>(PhaseStartFrame),
        LastSamples,
        Now - RequestTime);
}

void FSh3dCinematicCapture::TickActive(double Now, UWorld* World, bool bSceneReady)
{
    if (World != ActiveWorld.Get())
    {
        Fail(TEXT("the Unreal Engine 3D view was replaced while rendering"));
        return;
    }
    const uint64 Frames = ViewExtension->FramesRendered();
    if (Frames != LastObservedFrame)
    {
        LastObservedFrame = Frames;
        LastFrameObservedTime = Now;
    }
    else if (Now - LastTickTime > NoFrameTimeoutSeconds * 0.5)
    {
        // The game thread itself was blocked (a ray tracing pipeline compile
        // stalls it for tens of seconds); that isn't a renderer that stopped.
        LastFrameObservedTime = Now;
    }
    else if (Phase != EPhase::Capturing && Now - LastFrameObservedTime > NoFrameTimeoutSeconds)
    {
        Fail(TEXT("the Unreal Engine 3D view stopped rendering frames"));
        return;
    }
    LastTickTime = Now;
    if (Now - RequestTime > TotalTimeoutSeconds)
    {
        Fail(TEXT("Unreal Engine ran out of time rendering the image"));
        return;
    }
    // The owner's quality logic or a late live update may rewrite these at
    // any point, including the frame being read back, so they are re-asserted
    // every frame of the capture.
    ApplyRenderSettings(World);
    const uint64 PhaseFrames = Frames - PhaseStartFrame;
    const double PhaseSeconds = Now - PhaseStartTime;
    UGameViewportClient* GameViewport = GameViewportOf(World);
    switch (Phase)
    {
    case EPhase::Idle:
        return;
    case EPhase::Preparing:
    {
        PublishProgress(Now, false);
        if (!bSceneReady)
        {
            if (PhaseSeconds > SceneReadyTimeoutSeconds)
            {
                Fail(TEXT("the Unreal Engine 3D view isn't showing the home"));
            }
            return;
        }
        const FSceneViewport* SceneViewport = GameViewport ? GameViewport->GetGameViewport() : nullptr;
        const FIntPoint ViewportSize = SceneViewport ? SceneViewport->GetSizeXY() : FIntPoint::ZeroValue;
        if (ViewportSize != RenderSize())
        {
            if (PhaseSeconds > ViewportResizeTimeoutSeconds)
            {
                Fail(FString::Printf(
                    TEXT("Unreal Engine couldn't render at %dx%d"),
                    Request.Width,
                    Request.Height));
            }
            // Frames at the wrong size don't count towards settling.
            PhaseStartFrame = Frames;
            return;
        }
        if (PhaseFrames < PreparingFrames)
        {
            return;
        }
        if (Request.FixedEV100.IsSet())
        {
            ExposureEV100 = Request.FixedEV100.GetValue();
            bExposureLocked = true;
            ViewExtension->LockExposure(ExposureEV100);
            EnterPhase(EPhase::Locking, Now);
        }
        else
        {
            EnterPhase(EPhase::Metering, Now);
        }
        return;
    }
    case EPhase::Metering:
    {
        PublishProgress(Now, false);
        if (PhaseFrames < MeteringFrames || PhaseSeconds < MeteringSeconds)
        {
            return;
        }
        const float Exposure = ViewExtension->MeteredExposure();
        if (Exposure > 0.0f && FMath::IsFinite(Exposure))
        {
            // Exposure scale = 1 / (LuminanceMax * 2^EV100), see the fixed
            // exposure path of the eye adaptation pass.
            ExposureEV100 = -FMath::Log2(Exposure * LuminanceMax());
            bExposureLocked = true;
            ViewExtension->LockExposure(ExposureEV100);
        }
        UE_LOG(
            LogTemp,
            Display,
            TEXT("SH3D_CAPTURE metered exposure=%g locked=%d ev100=%.3f"),
            Exposure,
            bExposureLocked ? 1 : 0,
            ExposureEV100);
        EnterPhase(EPhase::Locking, Now);
        return;
    }
    case EPhase::Locking:
    {
        PublishProgress(Now, false);
        if (PhaseFrames < LockingFrames || PhaseSeconds < LockingSeconds)
        {
            return;
        }
        RenderStartTime = Now;
        EnterPhase(bPathTracing ? EPhase::Accumulating : EPhase::Warmup, Now);
        PublishProgress(Now, true);
        return;
    }
    case EPhase::Warmup:
    {
        PublishProgress(Now, false);
        if (PhaseFrames >= static_cast<uint64>(Request.WarmupFrames))
        {
            RequestScreenshot(Now);
        }
        return;
    }
    case EPhase::Accumulating:
    {
        LastSamples = ViewExtension->SampleIndex();
        PublishProgress(Now, false);
        if (LastSamples >= static_cast<uint32>(Request.SamplesPerPixel))
        {
            // The denoised frame is presented a frame after convergence.
            if (++ConvergedFrames >= ConvergedFramesBeforeCapture)
            {
                RequestScreenshot(Now);
            }
        }
        else
        {
            ConvergedFrames = 0;
        }
        return;
    }
    case EPhase::Capturing:
        if (Now - CaptureRequestTime > CaptureTimeoutSeconds)
        {
            Fail(TEXT("Unreal Engine didn't capture the rendered image in time"));
        }
        return;
    }
}

void FSh3dCinematicCapture::ApplyRenderSettings(UWorld* World)
{
    if (!bSettingsApplied)
    {
        SavedVSync = ConsoleInt(TEXT("r.VSync"), 1);
        SavedProgressDisplay = ConsoleInt(TEXT("r.PathTracing.ProgressDisplay"), 1);
        SavedDenoiserAsset = ConsoleInt(TEXT("NNEDenoiser.Asset"), 0);
        SavedScreenPercentage = ConsoleFloat(TEXT("r.ScreenPercentage"), 100.0f);
        SavedDynamicResolutionMode = ConsoleInt(TEXT("r.DynamicRes.OperationMode"), 0);
        bSettingsApplied = true;
    }
    // The owner's quality logic may rewrite these while a capture runs, so
    // they are re-asserted every frame.
    AssertConsoleInt(TEXT("r.VSync"), 0);
    AssertConsoleInt(TEXT("r.PathTracing.ProgressDisplay"), 0);
    AssertConsoleFloat(TEXT("r.ScreenPercentage"), 100.0f);
    AssertConsoleInt(TEXT("r.DynamicRes.OperationMode"), 0);
    if (bPathTracing && Request.bDenoise)
    {
        // 3 selects the high quality OIDN network shipped with NNEDenoiser.
        AssertConsoleInt(TEXT("NNEDenoiser.Asset"), 3);
    }
    if (UGameViewportClient* GameViewport = GameViewportOf(World))
    {
        if (GameViewport->EngineShowFlags.PathTracing != bPathTracing)
        {
            GameViewport->EngineShowFlags.SetPathTracing(bPathTracing);
        }
    }
}

void FSh3dCinematicCapture::RestoreRenderSettings(UWorld* World)
{
    if (!bSettingsApplied)
    {
        return;
    }
    bSettingsApplied = false;
    AssertConsoleInt(TEXT("r.VSync"), SavedVSync);
    AssertConsoleInt(TEXT("r.PathTracing.ProgressDisplay"), SavedProgressDisplay);
    AssertConsoleInt(TEXT("NNEDenoiser.Asset"), SavedDenoiserAsset);
    AssertConsoleFloat(TEXT("r.ScreenPercentage"), SavedScreenPercentage);
    AssertConsoleInt(TEXT("r.DynamicRes.OperationMode"), SavedDynamicResolutionMode);
    if (UGameViewportClient* GameViewport = GameViewportOf(World))
    {
        GameViewport->EngineShowFlags.SetPathTracing(false);
    }
}

void FSh3dCinematicCapture::RequestScreenshot(double Now)
{
    if (FScreenshotRequest::IsScreenshotRequested())
    {
        // Another still is in flight (the print capture, say); try next frame.
        return;
    }
    CapturedHandle = UGameViewportClient::OnScreenshotCaptured().AddRaw(
        this,
        &FSh3dCinematicCapture::OnScreenshotCaptured);
    ProcessedHandle = FScreenshotRequest::OnScreenshotRequestProcessed().AddRaw(
        this,
        &FSh3dCinematicCapture::OnScreenshotProcessed);
    EnterPhase(EPhase::Capturing, Now);
    CaptureRequestTime = Now;
    PublishProgress(Now, true);
    UE_LOG(
        LogTemp,
        Display,
        TEXT("SH3D_CAPTURE screenshot requested frame=%llu samples=%u retries=%d"),
        static_cast<unsigned long long>(ViewExtension->FramesRendered()),
        LastSamples,
        CaptureRetries);
    FScreenshotRequest::RequestScreenshot(
        FPaths::Combine(SessionDirectory, StillFileName(Request.Sequence)),
        false,
        false);
}

void FSh3dCinematicCapture::OnScreenshotCaptured(
    int32 Width,
    int32 Height,
    const TArray<FColor>& Colors)
{
    if (Phase != EPhase::Capturing)
    {
        return;
    }
    if (Width <= 0 || Height <= 0 || Colors.Num() != Width * Height)
    {
        Fail(TEXT("Unreal Engine returned an empty image"));
        return;
    }
    if (Width != Request.Width || Height != Request.Height)
    {
        Fail(FString::Printf(
            TEXT("Unreal Engine rendered %dx%d instead of %dx%d"),
            Width,
            Height,
            Request.Width,
            Request.Height));
        return;
    }
    // Reading the frame back flushed rendering, so the path tracer's sample
    // count now describes the frame in hand. Anything that restarted the
    // accumulation during that frame (a resolution or light change, a new
    // ray tracing pipeline) leaves a single noisy sample behind; that frame
    // is discarded and accumulated again rather than handed to the host.
    const uint32 CapturedSamples = ViewExtension->CurrentSampleIndex();
    if (bPathTracing && CapturedSamples < static_cast<uint32>(Request.SamplesPerPixel))
    {
        UE_LOG(
            LogTemp,
            Warning,
            TEXT("SH3D_CAPTURE frame read back with %u of %d samples; accumulating again (retry %d)"),
            CapturedSamples,
            Request.SamplesPerPixel,
            CaptureRetries + 1);
        if (++CaptureRetries > MaximumCaptureRetries)
        {
            Fail(TEXT("the Unreal Engine path tracer kept restarting while the image was captured"));
            return;
        }
        Unbind();
        ConvergedFrames = 0;
        EnterPhase(EPhase::Accumulating, FPlatformTime::Seconds());
        PublishProgress(FPlatformTime::Seconds(), true);
        return;
    }
    if (bPathTracing)
    {
        LastSamples = CapturedSamples;
    }
    UE_LOG(
        LogTemp,
        Display,
        TEXT("SH3D_CAPTURE captured sequence=%llu %dx%d samples=%u render_seconds=%.2f"),
        static_cast<unsigned long long>(Request.Sequence),
        Width,
        Height,
        CapturedSamples,
        RenderStartTime > 0.0 ? FPlatformTime::Seconds() - RenderStartTime : 0.0);
    // Leave the viewer usable immediately; PNG compression of a large frame
    // runs off the game thread and the result is published once the still is
    // on disk.
    const FString FileName = StillFileName(Request.Sequence);
    const FString Path = FPaths::Combine(SessionDirectory, FileName);
    const FString SuccessJson = ResultJson(FileName, Width, Height, FString());
    const FString SaveErrorJson = ResultJson(FString(), 0, 0, TEXT("Unreal Engine couldn't save the rendered image"));
    Finish(FString());
    const TSharedRef<FSh3dAsyncJsonPublisher, ESPMode::ThreadSafe> Publisher = ResultPublisher.ToSharedRef();
    AsyncTask(
        ENamedThreads::AnyBackgroundThreadNormalTask,
        [Publisher, Pixels = TArray<FColor>(Colors), Path, Width, Height, SuccessJson, SaveErrorJson]()
        {
            TArray64<uint8> Png;
            FImageUtils::PNGCompressImageArray(Width, Height, Pixels, Png);
            if (Png.IsEmpty() || !FFileHelper::SaveArrayToFile(Png, *Path))
            {
                Publisher->Queue(SaveErrorJson);
                return;
            }
            Publisher->Queue(SuccessJson);
        });
}

void FSh3dCinematicCapture::OnScreenshotProcessed()
{
    // The capture delegate runs first; still capturing means the read back
    // of the viewport failed.
    if (Phase == EPhase::Capturing)
    {
        Fail(TEXT("Unreal Engine couldn't read the rendered image back"));
    }
}

void FSh3dCinematicCapture::PublishProgress(double Now, bool bForce)
{
    if (!ProgressPublisher.IsValid() || (!bForce && Now < NextProgressTime))
    {
        return;
    }
    NextProgressTime = Now + ProgressPublishSeconds;
    const TSharedRef<FJsonObject> Root = MakeShared<FJsonObject>();
    Root->SetNumberField(TEXT("protocol_version"), CinematicCaptureProtocolVersion);
    Root->SetNumberField(TEXT("sequence"), static_cast<double>(Request.Sequence));
    Root->SetStringField(TEXT("phase"), PhaseName());
    Root->SetNumberField(TEXT("fraction"), ProgressFraction());
    Root->SetNumberField(TEXT("samples"), bPathTracing ? static_cast<double>(LastSamples) : 0.0);
    Root->SetNumberField(
        TEXT("target_samples"),
        bPathTracing ? static_cast<double>(Request.SamplesPerPixel) : 0.0);
    Root->SetBoolField(TEXT("path_traced"), bPathTracing);
    ProgressPublisher->Queue(CondensedJson(Root));
}

const TCHAR* FSh3dCinematicCapture::PhaseName() const
{
    switch (Phase)
    {
    case EPhase::Idle: return TEXT("idle");
    case EPhase::Preparing: return TEXT("preparing");
    case EPhase::Metering: return TEXT("metering");
    case EPhase::Locking: return TEXT("locking");
    case EPhase::Warmup: return TEXT("warmup");
    case EPhase::Accumulating: return TEXT("accumulating");
    case EPhase::Capturing: return TEXT("capturing");
    }
    return TEXT("idle");
}

float FSh3dCinematicCapture::ProgressFraction() const
{
    switch (Phase)
    {
    case EPhase::Idle:
        return 0.0f;
    case EPhase::Preparing:
    case EPhase::Metering:
    case EPhase::Locking:
        return 0.02f;
    case EPhase::Warmup:
    {
        const uint64 Frames = ViewExtension.IsValid() ? ViewExtension->FramesRendered() - PhaseStartFrame : 0;
        return 0.05f + 0.93f * FMath::Clamp(
            static_cast<float>(Frames) / static_cast<float>(FMath::Max(Request.WarmupFrames, 1)),
            0.0f,
            1.0f);
    }
    case EPhase::Accumulating:
        return 0.05f + 0.93f * FMath::Clamp(
            static_cast<float>(LastSamples) / static_cast<float>(FMath::Max(Request.SamplesPerPixel, 1)),
            0.0f,
            1.0f);
    case EPhase::Capturing:
        return 0.99f;
    }
    return 0.0f;
}

FString FSh3dCinematicCapture::ResultJson(
    const FString& File,
    int32 Width,
    int32 Height,
    const FString& Error) const
{
    const TSharedRef<FJsonObject> Root = MakeShared<FJsonObject>();
    Root->SetNumberField(TEXT("protocol_version"), CinematicCaptureProtocolVersion);
    Root->SetNumberField(TEXT("sequence"), static_cast<double>(Request.Sequence));
    Root->SetStringField(TEXT("file"), File);
    Root->SetNumberField(TEXT("width"), Width);
    Root->SetNumberField(TEXT("height"), Height);
    Root->SetStringField(TEXT("error"), Error);
    Root->SetBoolField(TEXT("path_traced"), bPathTracing);
    Root->SetNumberField(
        TEXT("samples_per_pixel"),
        bPathTracing ? static_cast<double>(LastSamples) : 0.0);
    Root->SetBoolField(TEXT("exposure_locked"), bExposureLocked);
    Root->SetNumberField(TEXT("exposure_ev100"), ExposureEV100);
    Root->SetNumberField(
        TEXT("render_seconds"),
        RenderStartTime > 0.0 ? FPlatformTime::Seconds() - RenderStartTime : 0.0);
    return CondensedJson(Root);
}

// Ends the active capture and restores the live view. An empty error means
// the still was captured; the caller publishes the result once it is saved.
void FSh3dCinematicCapture::Finish(const FString& Error)
{
    Unbind();
    if (ViewExtension.IsValid())
    {
        ViewExtension->Deactivate();
    }
    if (UWorld* World = ActiveWorld.Get())
    {
        RestoreRenderSettings(World);
    }
    Phase = EPhase::Idle;
    if (ProgressPublisher.IsValid())
    {
        const TSharedRef<FJsonObject> Root = MakeShared<FJsonObject>();
        Root->SetNumberField(TEXT("protocol_version"), CinematicCaptureProtocolVersion);
        Root->SetNumberField(TEXT("sequence"), static_cast<double>(Request.Sequence));
        Root->SetStringField(TEXT("phase"), Error.IsEmpty() ? TEXT("done") : TEXT("failed"));
        Root->SetNumberField(TEXT("fraction"), 1.0);
        Root->SetNumberField(TEXT("samples"), static_cast<double>(LastSamples));
        Root->SetNumberField(TEXT("target_samples"), bPathTracing ? static_cast<double>(Request.SamplesPerPixel) : 0.0);
        Root->SetBoolField(TEXT("path_traced"), bPathTracing);
        ProgressPublisher->Queue(CondensedJson(Root));
    }
}

void FSh3dCinematicCapture::Fail(const FString& Error)
{
    UE_LOG(
        LogTemp,
        Warning,
        TEXT("SH3D_CAPTURE failed sequence=%llu phase=%s: %s"),
        static_cast<unsigned long long>(Request.Sequence),
        PhaseName(),
        *Error);
    Finish(Error);
    ResultPublisher->Queue(ResultJson(FString(), 0, 0, Error));
}

void FSh3dCinematicCapture::Unbind()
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
