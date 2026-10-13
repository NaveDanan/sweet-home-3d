#include "Sh3dSceneActor.h"
#include "Sh3dRuntimeTexture.h"
#include "Sh3dCinematicCapture.h"
#include "Sh3dFrameCapture.h"
#include "Sh3dPrintCapture.h"
#include "Sh3dViewportQuality.h"
#include "Sh3dGameViewportClient.h"
#include "Sh3dRuntimeLumenCards.h"
#include "Sh3dImportedMeshWinding.h"
#include "Sh3dSurroundingsVegetation.h"
#include "Slate/SceneViewport.h"

#include "Sh3dViewerPlayerController.h"
#include "Components/DirectionalLightComponent.h"
#include "Components/ExponentialHeightFogComponent.h"
#include "Components/HierarchicalInstancedStaticMeshComponent.h"
#include "Components/PointLightComponent.h"
#include "Components/PostProcessComponent.h"
#include "Components/SkyAtmosphereComponent.h"
#include "Components/SkyLightComponent.h"
#include "Components/StaticMeshComponent.h"
#include "Components/VolumetricCloudComponent.h"
#include "Dom/JsonObject.h"
#include "DynamicRHI.h"
#include "Engine/Engine.h"
#include "Engine/GameViewportClient.h"
#include "Engine/StaticMesh.h"
#include "Engine/Texture2D.h"
#include "Engine/World.h"
#include "GameFramework/HUD.h"
#include "GameFramework/PlayerController.h"
#include "HAL/FileManager.h"
#include "HAL/IConsoleManager.h"
#include "HAL/PlatformMisc.h"
#include "HAL/PlatformProcess.h"
#include "ImageUtils.h"
#include "Materials/Material.h"
#include "Materials/MaterialInstanceDynamic.h"
#include "MaterialDomain.h"
#include "MeshDescription.h"
#include "Misc/CommandLine.h"
#include "Misc/EngineVersion.h"
#include "Misc/FileHelper.h"
#include "Misc/Paths.h"
#include "Policies/CondensedJsonPrintPolicy.h"
#include "RenderUtils.h"
#include "Serialization/JsonReader.h"
#include "Serialization/JsonSerializer.h"
#include "Sh3dAsyncJsonPublisher.h"
#include "StaticMeshAttributes.h"
#include "TimerManager.h"

namespace
{
TSharedPtr<FJsonObject> ReadJsonObject(const FString& Path, FString& Error)
{
    FString Json;
    if (!FFileHelper::LoadFileToString(Json, *Path))
    {
        Error = FString::Printf(TEXT("Unable to read %s"), *Path);
        return nullptr;
    }
    TSharedPtr<FJsonObject> Root;
    const TSharedRef<TJsonReader<>> Reader = TJsonReaderFactory<>::Create(Json);
    if (!FJsonSerializer::Deserialize(Reader, Root) || !Root.IsValid())
    {
        Error = FString::Printf(TEXT("Invalid JSON in %s"), *Path);
        return nullptr;
    }
    return Root;
}

TSharedPtr<FJsonObject> OptionalObjectField(
    const TSharedPtr<FJsonObject>& Object,
    const TCHAR* Name)
{
    const TSharedPtr<FJsonObject>* Value = nullptr;
    return Object.IsValid() && Object->TryGetObjectField(Name, Value) && Value ? *Value : nullptr;
}

FVector ReadVector(const TArray<TSharedPtr<FJsonValue>>& Values, const FVector& Fallback = FVector::ZeroVector)
{
    if (Values.Num() < 3)
    {
        return Fallback;
    }
    return FVector(Values[0]->AsNumber(), Values[1]->AsNumber(), Values[2]->AsNumber());
}

FLinearColor ReadColor(const TArray<TSharedPtr<FJsonValue>>& Values, const FLinearColor& Fallback)
{
    if (Values.Num() < 3)
    {
        return Fallback;
    }
    return FLinearColor(
        Values[0]->AsNumber(),
        Values[1]->AsNumber(),
        Values[2]->AsNumber(),
        Values.Num() > 3 ? Values[3]->AsNumber() : 1.0f);
}

void SetConsoleVariable(const TCHAR* Name, int32 Value)
{
    if (IConsoleVariable* Variable = IConsoleManager::Get().FindConsoleVariable(Name))
    {
        // `[SystemSettings]` in DefaultEngine.ini is applied with a higher
        // priority than ECVF_SetByGameSetting, so anything the viewer has to
        // guarantee at runtime must be written with ECVF_SetByCode. Otherwise
        // these assignments are silently discarded.
        Variable->Set(Value, ECVF_SetByCode);
    }
}

void SetConsoleVariable(const TCHAR* Name, float Value)
{
    if (IConsoleVariable* Variable = IConsoleManager::Get().FindConsoleVariable(Name))
    {
        Variable->Set(Value, ECVF_SetByCode);
    }
}

bool ConsoleVariableEnabled(const TCHAR* Name)
{
    if (const IConsoleVariable* Variable = IConsoleManager::Get().FindConsoleVariable(Name))
    {
        return Variable->GetInt() != 0;
    }
    return false;
}

float TerrainHeightAt(float X, float Y)
{
    const float Distance = FVector2D(X, Y).Size();
    const float Blend = FMath::Clamp((Distance - 3200.0f) / 3600.0f, 0.0f, 1.0f);
    const float Smooth = Blend * Blend * (3.0f - 2.0f * Blend);
    const float Hills = FMath::Sin(X * 0.00062f) * 220.0f
        + FMath::Cos(Y * 0.00051f) * 180.0f
        + FMath::Sin((X + Y) * 0.00031f) * 130.0f;
    return -55.0f + Smooth * Hills;
}

bool PackedRangeIsValid(const TArray<uint8>& Bytes, int64 Offset, int64 Size)
{
    return Offset >= 0
        && Size >= 0
        && Offset <= Bytes.Num()
        && Size <= static_cast<int64>(Bytes.Num()) - Offset;
}

float ReadPackedFloat(const TArray<uint8>& Bytes, int64 Offset)
{
    float Value = 0.0f;
    FMemory::Memcpy(&Value, Bytes.GetData() + Offset, sizeof(Value));
    return Value;
}

uint32 ReadPackedUInt32(const TArray<uint8>& Bytes, int64 Offset)
{
    uint32 Value = 0;
    FMemory::Memcpy(&Value, Bytes.GetData() + Offset, sizeof(Value));
    return Value;
}

/// Tangent frame for one triangle, derived from its UV parameterisation so
/// tangent-space normal and height maps shade with real depth. Runtime
/// meshes built with bFastBuild copy the tangent attributes verbatim, so
/// leaving them at zero collapses every normal map to a flat surface.
struct FSh3dTriangleTangent
{
    FVector3f Tangent = FVector3f::ZeroVector;
    FVector3f Bitangent = FVector3f::ZeroVector;
    bool bValid = false;
};

FSh3dTriangleTangent ComputeTriangleTangent(
    const FVector3f& P0,
    const FVector3f& P1,
    const FVector3f& P2,
    const FVector2f& UV0,
    const FVector2f& UV1,
    const FVector2f& UV2)
{
    FSh3dTriangleTangent Result;
    const FVector3f Edge1 = P1 - P0;
    const FVector3f Edge2 = P2 - P0;
    const FVector2f DeltaUV1 = UV1 - UV0;
    const FVector2f DeltaUV2 = UV2 - UV0;
    const float Determinant = DeltaUV1.X * DeltaUV2.Y - DeltaUV2.X * DeltaUV1.Y;
    if (!FMath::IsFinite(Determinant) || FMath::Abs(Determinant) < 1.0e-12f)
    {
        return Result;
    }
    const float InverseDeterminant = 1.0f / Determinant;
    Result.Tangent = (Edge1 * DeltaUV2.Y - Edge2 * DeltaUV1.Y) * InverseDeterminant;
    Result.Bitangent = (Edge2 * DeltaUV1.X - Edge1 * DeltaUV2.X) * InverseDeterminant;
    Result.bValid = Result.Tangent.ContainsNaN() == false
        && Result.Bitangent.ContainsNaN() == false
        && Result.Tangent.SizeSquared() > 1.0e-12f;
    return Result;
}

/// Orthonormalises a triangle tangent against a vertex normal. Falls back to
/// an arbitrary perpendicular axis when the UVs are degenerate so the frame
/// always stays well formed.
void OrthonormalTangentFrame(
    const FSh3dTriangleTangent& Triangle,
    const FVector3f& Normal,
    FVector3f& OutTangent,
    float& OutBinormalSign)
{
    FVector3f UnitNormal = Normal.GetSafeNormal();
    if (UnitNormal.IsNearlyZero())
    {
        UnitNormal = FVector3f::UpVector;
    }
    FVector3f Tangent = Triangle.bValid
        ? Triangle.Tangent - UnitNormal * FVector3f::DotProduct(UnitNormal, Triangle.Tangent)
        : FVector3f::ZeroVector;
    if (Tangent.SizeSquared() < 1.0e-10f)
    {
        const FVector3f Axis = FMath::Abs(UnitNormal.Z) < 0.9f ? FVector3f::UpVector : FVector3f::ForwardVector;
        Tangent = FVector3f::CrossProduct(Axis, UnitNormal);
    }
    Tangent.Normalize();
    const FVector3f Bitangent = FVector3f::CrossProduct(UnitNormal, Tangent);
    const float Handedness = Triangle.bValid
        ? FVector3f::DotProduct(Bitangent, Triangle.Bitangent)
        : 1.0f;
    OutTangent = Tangent;
    OutBinormalSign = Handedness < 0.0f ? -1.0f : 1.0f;
}

bool ReadMaterialFamily(
    const TSharedPtr<FJsonObject>& Section,
    FSh3dMaterialShaderFamily& OutFamily)
{
    const TSharedPtr<FJsonObject> Family = OptionalObjectField(Section, TEXT("family"));
    const TSharedPtr<FJsonObject> LegacyMaterial = OptionalObjectField(Section, TEXT("material"));
    const TSharedPtr<FJsonObject> Source = Family.IsValid() ? Family : LegacyMaterial;
    FString AlphaMode;
    OutFamily.bThinTranslucent = false;
    if (!Source.IsValid()
        || !Source->TryGetStringField(TEXT("alpha_mode"), AlphaMode)
        || !Source->TryGetBoolField(TEXT("two_sided"), OutFamily.bTwoSided))
    {
        return false;
    }
    if (Source->HasField(TEXT("thin_translucent"))
        && !Source->TryGetBoolField(TEXT("thin_translucent"), OutFamily.bThinTranslucent))
    {
        return false;
    }
    if (AlphaMode == TEXT("opaque"))
    {
        OutFamily.AlphaMode = ESh3dMaterialAlphaMode::Opaque;
    }
    else if (AlphaMode == TEXT("masked"))
    {
        OutFamily.AlphaMode = ESh3dMaterialAlphaMode::Masked;
    }
    else if (AlphaMode == TEXT("translucent"))
    {
        OutFamily.AlphaMode = ESh3dMaterialAlphaMode::Translucent;
    }
    else
    {
        return false;
    }
    OutFamily.bCastsShadow = OutFamily.AlphaMode != ESh3dMaterialAlphaMode::Translucent;
    Source->TryGetBoolField(TEXT("casts_shadow"), OutFamily.bCastsShadow);
    if (OutFamily.bThinTranslucent
        && OutFamily.AlphaMode != ESh3dMaterialAlphaMode::Translucent) return false;
    if (Family.IsValid()) return Sh3dMaterialRuntime::ParseOpticalFamily(*Source, OutFamily);
    FSh3dMaterialState State;
    return Sh3dMaterialRuntime::ParseOpticalCompatibility(*Source, OutFamily, State);
}
}

ASh3dSceneActor::ASh3dSceneActor()
{
    PrimaryActorTick.bCanEverTick = true;
    SceneRoot = CreateDefaultSubobject<USceneComponent>(TEXT("SceneRoot"));
    // This actor is a fixed world origin. Static environment meshes must have
    // a static parent; movable furniture, lights and staging roots may still
    // attach beneath it and update their own transforms.
    SceneRoot->SetMobility(EComponentMobility::Static);
    RootComponent = SceneRoot;
}

void ASh3dSceneActor::BeginPlay()
{
    Super::BeginPlay();
    FParse::Value(FCommandLine::Get(), TEXT("Sh3dSession="), SessionDirectory);
    SessionDirectory.TrimQuotesInline();
    FrameCapture = MakeShared<FSh3dFrameCapture>(SessionDirectory);
    PrintCapture = MakeShared<FSh3dPrintCapture>(SessionDirectory);
    CinematicCapture = MakeShared<FSh3dCinematicCapture>(SessionDirectory);
    constexpr uint64 MaximumAssetCacheBytes = 4ull * 1024ull * 1024ull * 1024ull;
    const uint64 DedicatedVideoMemory = GRHIGlobals.GpuInfo.DedicatedVideoMemory;
    AssetCacheBudgetBytes = DedicatedVideoMemory > 0
        ? FMath::Min((DedicatedVideoMemory / 100ull) * 35ull, MaximumAssetCacheBytes)
        : MaximumAssetCacheBytes;
    const uint32 CurrentProcessId = FPlatformProcess::GetCurrentProcessId();
    FPlatformProcess::FProcEnumerator ProcessEnumerator;
    while (ProcessEnumerator.MoveNext())
    {
        const FPlatformProcess::FProcEnumInfo Process = ProcessEnumerator.GetCurrent();
        if (Process.GetPID() == CurrentProcessId)
        {
            ParentProcessId = Process.GetParentPID();
            break;
        }
    }
    ConfigurePerformanceProfile();

    if (SessionDirectory.IsEmpty())
    {
        StatusText = TEXT("Missing -Sh3dSession argument");
    }
    else
    {
        StatusPublisher = MakeShared<FSh3dAsyncJsonPublisher, ESPMode::ThreadSafe>(
            SessionDirectory,
            TEXT("renderer-status.next.json"),
            TEXT("renderer-status.json"));
        PublishRendererStatus();

        FString LiveSessionId;
        FParse::Value(FCommandLine::Get(), TEXT("Sh3dSessionId="), LiveSessionId);
        LiveSessionId.TrimQuotesInline();
        FString PipeName;
        FParse::Value(FCommandLine::Get(), TEXT("Sh3dPipe="), PipeName);
        PipeName.TrimQuotesInline();
        if (Sh3dLiveBridgeProtocol::IsLowerHex(LiveSessionId, 32))
        {
            const FString CanonicalPipe = FString::Printf(
                TEXT("\\\\.\\pipe\\SweetHome3D.LiveViewport.%s"), *LiveSessionId);
            if (PipeName.IsEmpty())
            {
                PipeName = CanonicalPipe;
            }
            LiveBridge = MakeUnique<FSh3dLiveBridge>(
                PipeName,
                LiveSessionId,
                SessionDirectory);
            if (!LiveBridge->Start())
            {
                LiveBridge.Reset();
                StatusText = TEXT("Live IPC unavailable; renderer is not usable");
            }
        }
        else
        {
            StatusText = TEXT("Missing or invalid live session identity");
        }
    }
}

void ASh3dSceneActor::Tick(float DeltaSeconds)
{
    Super::Tick(DeltaSeconds);
    const double Now = FPlatformTime::Seconds();
    const bool bSceneReady = LoadedSceneSequence >= 0 && LoadedCameraSequence >= 0;
    FrameCapture->Tick(bSceneReady);
    PrintCapture->Tick(
        Now,
        bSceneReady && !bRenderingSuspended && !CinematicCapture->IsActive(),
        QualityMode != TEXT("Interactive"));
    CinematicCapture->Tick(Now, GetWorld(), bSceneReady);
    SetCinematicPresentation(CinematicCapture->IsActive());
    if (SkySystem) SkySystem->Advance(DeltaSeconds, CinematicCapture->IsActive());
    SetPrintPresentation(PrintCapture->IsPresenting() || bCinematicPresentation);
    if (StatusPublisher.IsValid() && Now >= NextRendererHeartbeatTime)
    {
        NextRendererHeartbeatTime = Now + 0.2;
        PublishRendererStatus();
    }
    if (ParentProcessId != 0 && Now >= NextParentProcessCheckTime)
    {
        NextParentProcessCheckTime = Now + 2.0;
        if (!FPlatformProcess::IsApplicationRunning(ParentProcessId))
        {
            UE_LOG(
                LogTemp,
                Display,
                TEXT("SH3D_PERF parent process %u exited; stopping orphaned renderer"),
                ParentProcessId);
            FPlatformMisc::RequestExit(false);
            return;
        }
    }
    if (!LiveBridge)
    {
        return;
    }
    FString Diagnostic;
    while (LiveBridge->DequeueDiagnostic(Diagnostic))
    {
        UE_LOG(LogTemp, Warning, TEXT("SH3D_LIVE %s"), *Diagnostic);
        if (Diagnostic.StartsWith(TEXT("recovery requested:"), ESearchCase::IgnoreCase)
            || Diagnostic.StartsWith(TEXT("host protocol error:"), ESearchCase::IgnoreCase))
        {
            LiveDiagnosticState.RecordLiveRejection(Diagnostic);
            PublishRendererStatus();
        }
    }
    FSh3dCameraStateUpdate CameraUpdate;
    if (LiveBridge->DequeueCameraState(CameraUpdate))
    {
        PendingCameraState = MoveTemp(CameraUpdate);
    }
    if (PendingCameraState.IsSet()
        && !CinematicCapture->IsActive()
        && ApplyLiveCameraState(PendingCameraState.GetValue()))
    {
        PendingCameraState.Reset();
        PublishRendererStatus();
    }
    FSh3dViewportStateUpdate ViewportUpdate;
    if (LiveBridge->DequeueViewportState(ViewportUpdate))
    {
        ApplyLiveViewportState(ViewportUpdate);
    }
    FSh3dSceneObjectStateUpdate ObjectUpdate;
    while (LiveBridge->DequeueSceneObjectState(ObjectUpdate))
    {
        FString Error;
        if (!ApplyLiveSceneObjectState(ObjectUpdate, Error)
            && !Error.Contains(TEXT("stale"), ESearchCase::IgnoreCase))
        {
            LiveBridge->RequestRecovery(
                Error,
                ObjectUpdate.Publication.ModelGeneration,
                ObjectUpdate.MessageSequence);
            StatusText = FString::Printf(TEXT("Scene Object State Update rejected: %s"), *Error);
            LiveDiagnosticState.RecordLiveRejection(StatusText);
        }
    }
    FSh3dSceneObjectStateBatch ObjectBatch;
    while (LiveBridge->DequeueSceneObjectStateBatch(ObjectBatch))
    {
        FString Error;
        if (!ApplyLiveSceneObjectStateBatch(ObjectBatch, Error)
            && !Error.Contains(TEXT("stale"), ESearchCase::IgnoreCase))
        {
            LiveBridge->RequestRecovery(
                Error,
                ObjectBatch.Publication.ModelGeneration,
                ObjectBatch.MessageSequence);
            StatusText = FString::Printf(TEXT("Scene Object State batch rejected: %s"), *Error);
            LiveDiagnosticState.RecordLiveRejection(StatusText);
        }
    }
    FSh3dGeometryUpdate GeometryUpdate;
    while (LiveBridge->DequeueGeometryUpdate(GeometryUpdate))
    {
        FString Error;
        const uint64 FailedGeneration = GeometryUpdate.Publication.ModelGeneration;
        const uint64 FailedReplyTo = GeometryUpdate.MessageSequence;
        if (!ApplyLiveGeometryUpdate(MoveTemp(GeometryUpdate), Error)
            && !Error.Contains(TEXT("stale"), ESearchCase::IgnoreCase))
        {
            LiveBridge->RequestRecovery(Error, FailedGeneration, FailedReplyTo);
            StatusText = FString::Printf(TEXT("Geometry Update rejected: %s"), *Error);
            LiveDiagnosticState.RecordLiveRejection(StatusText);
        }
    }
    FSh3dMaterialStateUpdate MaterialUpdate;
    while (LiveBridge->DequeueMaterialStateUpdate(MaterialUpdate))
    {
        FString Error;
        if (!ApplyLiveMaterialStateUpdate(MaterialUpdate, Error)
            && !Error.Contains(TEXT("stale"), ESearchCase::IgnoreCase))
        {
            LiveBridge->RequestRecovery(
                Error,
                MaterialUpdate.Publication.ModelGeneration,
                MaterialUpdate.MessageSequence);
            StatusText = FString::Printf(TEXT("Material State Update rejected: %s"), *Error);
            LiveDiagnosticState.RecordLiveRejection(StatusText);
        }
    }
    FSh3dLightStateUpdate LightUpdate;
    while (LiveBridge->DequeueLightStateUpdate(LightUpdate))
    {
        FString Error;
        if (!ApplyLiveLightStateUpdate(LightUpdate, Error)
            && !Error.Contains(TEXT("stale"), ESearchCase::IgnoreCase))
        {
            LiveBridge->RequestRecovery(
                Error,
                LightUpdate.Publication.ModelGeneration,
                LightUpdate.MessageSequence);
            StatusText = FString::Printf(TEXT("Light State Update rejected: %s"), *Error);
            LiveDiagnosticState.RecordLiveRejection(StatusText);
        }
    }
    FSh3dEnvironmentStateUpdate EnvironmentUpdate;
    while (LiveBridge->DequeueEnvironmentStateUpdate(EnvironmentUpdate))
    {
        FString Error;
        if (!ApplyLiveEnvironmentStateUpdate(EnvironmentUpdate, Error)
            && !Error.Contains(TEXT("stale"), ESearchCase::IgnoreCase))
        {
            LiveBridge->RequestRecovery(
                Error,
                EnvironmentUpdate.Publication.ModelGeneration,
                EnvironmentUpdate.MessageSequence);
            StatusText = FString::Printf(TEXT("Environment State Update rejected: %s"), *Error);
            LiveDiagnosticState.RecordLiveRejection(StatusText);
        }
    }
    if (PendingLiveAckFrames > 0 && --PendingLiveAckFrames == 0)
    {
        LiveBridge->PublishSceneUsable(
            PendingLiveAckGeneration,
            PendingLiveAckSha256,
            SectionCount,
            TriangleCount,
            PendingLiveAckReplyTo);
        PendingLiveAckGeneration = 0;
        PendingLiveAckReplyTo = 0;
        PendingLiveAckSha256.Reset();
    }
    FSh3dLiveSceneOffer Offer;
    while (LiveBridge->DequeueCompleteScene(Offer))
    {
        FString Error;
        const uint64 FailedGeneration = Offer.ModelGeneration;
        const uint64 FailedReplyTo = Offer.MessageSequence;
        if (!ApplyLiveScene(MoveTemp(Offer), Error))
        {
            LiveBridge->RequestRecovery(Error, FailedGeneration, FailedReplyTo);
            StatusText = FString::Printf(TEXT("Live scene rejected: %s"), *Error);
            LiveDiagnosticState.RecordLiveRejection(StatusText);
        }
    }
}

bool ASh3dSceneActor::IsEmbeddedCameraAuthority() const
{
    return LiveBridge
        && LiveBridge->GetCameraFeedbackMode()
            == ESh3dCameraFeedbackMode::EmbeddedHostAuthoritative;
}

void ASh3dSceneActor::PublishDiagnosticCameraFeedback(
    const FString& CameraKind,
    const FVector& PositionCm,
    const FVector& Forward,
    const FVector& Up,
    float HorizontalFieldOfViewDegrees)
{
    if (LiveBridge)
    {
        LiveBridge->PublishCameraFeedback(
            LastLiveCameraModelGeneration,
            LastLiveCameraSequence,
            CameraKind,
            PositionCm,
            Forward,
            Up,
            HorizontalFieldOfViewDegrees);
    }
}

void ASh3dSceneActor::EndPlay(const EEndPlayReason::Type EndPlayReason)
{
    if (LiveBridge)
    {
        LiveBridge->Shutdown();
        LiveBridge.Reset();
    }
    Super::EndPlay(EndPlayReason);
}

void ASh3dSceneActor::ConfigurePerformanceProfile()
{
    FString RequestedQuality;
    FParse::Value(FCommandLine::Get(), TEXT("Sh3dQuality="), RequestedQuality);
    RequestedQuality.TrimQuotesInline();
    const bool bCinematic = RequestedQuality.Equals(TEXT("Cinematic"), ESearchCase::IgnoreCase);
    const bool bBalanced = RequestedQuality.Equals(TEXT("Balanced"), ESearchCase::IgnoreCase);
    const bool bHardwareLighting = IsRayTracingEnabled();
    bRuntimeLumenCardsEnabled = !FParse::Param(
        FCommandLine::Get(), TEXT("Sh3dDisableRuntimeLumenCards"));
    bUseBoundsRuntimeLumenCards = FParse::Param(
        FCommandLine::Get(), TEXT("Sh3dUseBoundsRuntimeLumenCards"));
    bLegacyOpticalGlass = FParse::Param(
        FCommandLine::Get(), TEXT("Sh3dLegacyOpticalGlass"));
    bLegacyDirectionalFill = FParse::Param(
        FCommandLine::Get(), TEXT("Sh3dLegacyDirectionalFill"));
    bPhysicalDaylight = FParse::Param(
        FCommandLine::Get(), TEXT("Sh3dPhysicalDaylight"));
    ConfigureRayTranslucentShadowTrial();
    ConfigureSolidOpticsTrial();
    ConfigurePhysicalNormalTrial();
    ConfigureLinearSunColorTrial();
    if (bPhysicalDaylight)
    {
        SetConsoleVariable(TEXT("r.DefaultFeature.AutoExposure.ExtendDefaultLuminanceRange"), 1);
    }
    QualityMode = bCinematic ? TEXT("Cinematic") : bBalanced ? TEXT("Balanced") : TEXT("Interactive");

    bVolumetricEffectsEnabled = bCinematic;
    bEnvironmentShadowsEnabled = bHardwareLighting || bBalanced || bCinematic;
    bPointLightShadowsEnabled = bCinematic || IsRayTracingEnabled();
    RenderScreenPercentage = bCinematic || bBalanced ? 100.0f : 85.0f;
    float RequestedScreenPercentage = 0.0f;
    if (FParse::Value(
            FCommandLine::Get(),
            TEXT("Sh3dScreenPercentage="),
            RequestedScreenPercentage))
    {
        RenderScreenPercentage = FMath::Clamp(RequestedScreenPercentage, 60.0f, 150.0f);
    }
    SetConsoleVariable(TEXT("r.Nanite"), 1);
    SetConsoleVariable(TEXT("r.ScreenPercentage"), RenderScreenPercentage);
    SetConsoleVariable(TEXT("r.AntiAliasingMethod"), bCinematic || IsRayTracingEnabled() ? 4 : 2);
    SetConsoleVariable(TEXT("r.DynamicRes.OperationMode"), bCinematic ? 0 : 1);
    SetConsoleVariable(TEXT("r.DynamicRes.FrameTimeBudget"), 16.67f);
    SetConsoleVariable(TEXT("r.DynamicRes.MinScreenPercentage"), 65.0f);
    SetConsoleVariable(TEXT("r.DynamicRes.MaxScreenPercentage"), RenderScreenPercentage);
    SetConsoleVariable(TEXT("t.IdleWhenNotForeground"), 0);
    // Present complete frames at the monitor refresh rate and avoid queuing
    // another frame of camera input behind the render thread.
    SetConsoleVariable(TEXT("r.VSync"), 1);
    SetConsoleVariable(TEXT("r.OneFrameThreadLag"), 0);
    SetConsoleVariable(TEXT("r.VolumetricFog"), bVolumetricEffectsEnabled ? 1 : 0);
    SetConsoleVariable(TEXT("r.VolumetricCloud"), bVolumetricEffectsEnabled ? 1 : 0);
    SetConsoleVariable(TEXT("r.RayTracing.Shadows"), bHardwareLighting ? 1 : 0);
    SetConsoleVariable(TEXT("r.Shadow.Virtual.Enable"), !bHardwareLighting && (bBalanced || bCinematic) ? 1 : 0);
    SetConsoleVariable(TEXT("r.ContactShadows"), bHardwareLighting || bCinematic ? 1 : 0);
    SetConsoleVariable(TEXT("r.MegaLights.EnableForProject"), 1);
    // MegaLights changes translucent glazing in this runtime scene. The
    // validated light path uses ordinary ray-traced shadows in every state.
    SetConsoleVariable(TEXT("r.MegaLights.Allowed"), 0);
    SetConsoleVariable(TEXT("r.MegaLights.HardwareRayTracing"), 0);

    if (IsRayTracingEnabled())
    {
        SetConsoleVariable(TEXT("r.RayTracing.ForceAllRayTracingEffects"), -1);
        SetConsoleVariable(TEXT("r.DynamicGlobalIlluminationMethod"), 1);
        SetConsoleVariable(TEXT("r.ReflectionMethod"), 1);
        SetConsoleVariable(TEXT("r.Lumen.DiffuseIndirect.Allow"), 1);
        SetConsoleVariable(TEXT("r.Lumen.Reflections.Allow"), 1);
        SetConsoleVariable(TEXT("r.Lumen.HardwareRayTracing"), 1);
        SetConsoleVariable(TEXT("r.Lumen.Reflections.HardwareRayTracing"), 1);
        ConfigureLumenForRuntimeGeometry();
    }
    else
    {
        bLumenHitLightingActive = false;
        SetConsoleVariable(TEXT("r.RayTracing.ForceAllRayTracingEffects"), 0);
        SetConsoleVariable(TEXT("r.DynamicGlobalIlluminationMethod"), 0);
        SetConsoleVariable(TEXT("r.ReflectionMethod"), 2);
        SetConsoleVariable(TEXT("r.Lumen.DiffuseIndirect.Allow"), 0);
        SetConsoleVariable(TEXT("r.Lumen.Reflections.Allow"), 0);
        SetConsoleVariable(TEXT("r.Lumen.HardwareRayTracing"), 0);
        SetConsoleVariable(TEXT("r.Lumen.Reflections.HardwareRayTracing"), 0);
    }

    UE_LOG(
        LogTemp,
        Display,
        TEXT("SH3D_PERF profile=%s screen_percentage=%.0f dynamic_resolution=%s target_fps=%.0f target_ms=16.67"),
        *QualityMode,
        RenderScreenPercentage,
        bCinematic ? TEXT("off") : TEXT("on"),
        TargetFramesPerSecond);
}

bool ASh3dSceneActor::IsHardwareRayTracingActive() const
{
    return IsRayTracingEnabled();
}

void ASh3dSceneActor::ConfigureLumenForRuntimeGeometry()
{
    // Runtime-built home meshes lack offline distance fields and capture
    // cards. BuildMeshGroup attaches surface-derived cards before creating
    // their proxies. Full hardware hit lighting evaluates direct lighting at
    // a ray hit; secondary bounce and shadowed skylight still use those cards.
    // Feature flags alone therefore do not establish indirect-light quality.
    bLumenHitLightingActive = IsRayTracingEnabled();
    if (bLumenHitLightingActive)
    {
        // Screen traces see the camera's transparent walls, so use the opaque
        // lighting geometry for GI and reflections at every slider position.
        SetConsoleVariable(TEXT("r.Lumen.ScreenProbeGather.ScreenTraces"), 0);
        SetConsoleVariable(TEXT("r.Lumen.Reflections.ScreenTraces"), 0);
        SetConsoleVariable(TEXT("r.Lumen.HardwareRayTracing.LightingMode"), 1);
        SetConsoleVariable(TEXT("r.Lumen.HardwareRayTracing.HitLighting.Skylight"), 2);
        SetConsoleVariable(TEXT("r.Lumen.ScreenProbeGather.HardwareRayTracing"), 1);
        SetConsoleVariable(TEXT("r.Lumen.TranslucencyVolume.HardwareRayTracing"), 1);
        // Nothing in the scene has a distance field to trace against, and the
        // house comfortably fits inside the ray tracing scene, so neither the
        // software fallback nor ray tracing culling may remove it.
        SetConsoleVariable(TEXT("r.Lumen.TraceMeshSDFs"), 0);
        SetConsoleVariable(TEXT("r.RayTracing.Culling"), 0);
        return;
    }

    // Without hardware ray tracing Lumen has neither cards nor distance fields
    // to work with and would render the whole home black. Fall back to screen
    // space reflections and an unoccluded sky light, which is much closer to
    // the evenly lit look of Sweet Home 3D's own 3D view.
    SetConsoleVariable(TEXT("r.DynamicGlobalIlluminationMethod"), 0);
    SetConsoleVariable(TEXT("r.ReflectionMethod"), 2);
    SetConsoleVariable(TEXT("r.Lumen.HardwareRayTracing"), 0);
    SetConsoleVariable(TEXT("r.Lumen.Reflections.HardwareRayTracing"), 0);
}

bool ASh3dSceneActor::IsLumenActive() const
{
    return ConsoleVariableEnabled(TEXT("r.DynamicGlobalIlluminationMethod"))
        && ConsoleVariableEnabled(TEXT("r.ReflectionMethod"))
        && ConsoleVariableEnabled(TEXT("r.Lumen.DiffuseIndirect.Allow"))
        && ConsoleVariableEnabled(TEXT("r.Lumen.Reflections.Allow"));
}

bool ASh3dSceneActor::IsLumenHitLightingActive() const
{
    if (IConsoleVariable* Variable =
            IConsoleManager::Get().FindConsoleVariable(TEXT("r.Lumen.HardwareRayTracing.LightingMode")))
    {
        return bLumenHitLightingActive && Variable->GetInt() == 1;
    }
    return false;
}

bool ASh3dSceneActor::IsNaniteEnvironmentActive() const
{
    return bNaniteEnvironmentActive && ConsoleVariableEnabled(TEXT("r.Nanite"));
}

bool ASh3dSceneActor::IsMegaLightsActive() const
{
    return IsRayTracingEnabled()
        && ConsoleVariableEnabled(TEXT("r.MegaLights.Supported"))
        && ConsoleVariableEnabled(TEXT("r.MegaLights.EnableForProject"))
        && ConsoleVariableEnabled(TEXT("r.MegaLights.Allowed"))
        && ConsoleVariableEnabled(TEXT("r.MegaLights.HardwareRayTracing"));
}

bool ASh3dSceneActor::IsVirtualShadowMapsActive() const
{
    return ConsoleVariableEnabled(TEXT("r.Shadow.Virtual.Enable"));
}

void ASh3dSceneActor::ApplyLiveViewportState(const FSh3dViewportStateUpdate& Update)
{
    LastViewportSequence = Update.ViewportSequence;
    ViewportConvergenceGate = Update.ConvergenceGate;
    ViewportPhysicalSize = Update.PhysicalSize;
    ViewportInternalSize = Update.InternalSize;
    bRenderingSuspended = Update.bRenderSuspended;
    CutWalls = TSet<FString>(Update.CutWalls);
    ViewHiddenObjects = TSet<FString>(Update.HiddenObjects);
    for (auto& Entry : SceneObjects)
    {
        FSh3dSceneObjectRuntimeState State;
        if (SceneObjectStateStore.Find(Entry.Key, State))
        {
            ApplyWallViewVisibility(Entry.Value, State.SceneObject);
        }
    }

    const bool bCanSettle = Update.Quality == ESh3dViewportQuality::Settled
        && ActivePublication.ModelGeneration == Update.ConvergenceGate;
    bHostQualitySettled = bCanSettle;
    if (bCinematicPresentation)
    {
        // The capture owns the viewport size and render quality until it
        // ends; changing either mid-capture restarts the path tracer under
        // the frame being read back. The host's wishes apply afterwards.
        PublishRendererStatus();
        return;
    }
    ApplyAdaptiveQuality(bCanSettle || bPrintForcedSettledQuality);
    ApplyViewportPresentation();
    PublishRendererStatus();
}

void ASh3dSceneActor::ApplyViewportPresentation()
{
    UWorld* World = GetWorld();
    UGameViewportClient* GameViewport = World ? World->GetGameViewport() : nullptr;
    if (!GameViewport)
    {
        return;
    }
    FSceneViewport* SceneViewport = GameViewport->GetGameViewport();
    if (bCinematicPresentation)
    {
        // The capture renders at exactly the requested pixel size, even while
        // the host has suspended live rendering (its window may be hidden).
        GameViewport->bDisableWorldRendering = false;
        if (USh3dGameViewportClient* HostViewport = Cast<USh3dGameViewportClient>(GameViewport))
        {
            if (HostViewport->ApplyHostPresentation(ViewportPhysicalSize, CinematicCapture->RenderSize()))
            {
                return;
            }
        }
        if (SceneViewport)
        {
            const FIntPoint Size = CinematicCapture->RenderSize();
            SceneViewport->SetFixedViewportSize(Size.X, Size.Y);
        }
        return;
    }
    GameViewport->bDisableWorldRendering = bRenderingSuspended;
    if (USh3dGameViewportClient* HostViewport = Cast<USh3dGameViewportClient>(GameViewport))
    {
        const FIntPoint FixedRenderSize = !bRenderingSuspended
            && Sh3dViewportQuality::RequiresFixedInternalViewport(ViewportPhysicalSize, ViewportInternalSize)
            ? ViewportInternalSize : FIntPoint::ZeroValue;
        if (HostViewport->ApplyHostPresentation(ViewportPhysicalSize, FixedRenderSize))
        {
            return;
        }
    }
    if (SceneViewport)
    {
        if (!bRenderingSuspended
            && Sh3dViewportQuality::RequiresFixedInternalViewport(
                ViewportPhysicalSize,
                ViewportInternalSize))
        {
            SceneViewport->SetFixedViewportSize(
                ViewportInternalSize.X,
                ViewportInternalSize.Y);
        }
        else
        {
            SceneViewport->SetFixedViewportSize(0, 0);
        }
    }
}

void ASh3dSceneActor::ApplyAdaptiveQuality(bool bSettled)
{
    QualityMode = bSettled ? TEXT("Settled") : TEXT("Interactive");
    if (SkySystem) SkySystem->SetQuality(bSettled);
    const float ResolutionFloor =
        Sh3dViewportQuality::InternalResolutionFloorPercentage(ViewportInternalSize);
    RenderScreenPercentage = Sh3dViewportQuality::RequiredScreenPercentage(
        ViewportInternalSize,
        bSettled);
    bVolumetricEffectsEnabled = bSettled || (SkySystem && SkySystem->IsEnabled());
    const bool bEnableLumenHitLighting = IsRayTracingEnabled();
    bEnvironmentShadowsEnabled = bSettled || bEnableLumenHitLighting;
    bPointLightShadowsEnabled = bSettled || bEnableLumenHitLighting;

    // State Updates retain these components. Apply the current policy to the
    // actual resources, including lights and trees created during startup.
    for (UActorComponent* Component : LightComponents)
    {
        if (UPointLightComponent* Point = Cast<UPointLightComponent>(Component))
        {
            Point->SetCastShadows(bPointLightShadowsEnabled);
            Point->SetVolumetricScatteringIntensity(bVolumetricEffectsEnabled ? 1.0f : 0.0f);
        }
    }
    for (UActorComponent* Component : EnvironmentComponents)
    {
        if (UHierarchicalInstancedStaticMeshComponent* Instances =
                Cast<UHierarchicalInstancedStaticMeshComponent>(Component))
        {
            Instances->SetCastShadow(bEnvironmentShadowsEnabled);
        }
    }

    SetConsoleVariable(TEXT("r.ScreenPercentage"), RenderScreenPercentage);
    // Keep the same temporal reconstruction and physical lighting during a
    // gesture. Reduce sample density instead of replacing bounced light with
    // an unoccluded sky light or changing reflections to screen-space.
    SetConsoleVariable(TEXT("r.AntiAliasingMethod"), bEnableLumenHitLighting ? 4 : 2);
    SetConsoleVariable(TEXT("r.Lumen.ScreenProbeGather.DownsampleFactor"), bSettled ? 16 : 32);
    SetConsoleVariable(TEXT("r.DynamicRes.OperationMode"), bSettled ? 0 : 1);
    SetConsoleVariable(TEXT("r.DynamicRes.MinScreenPercentage"), ResolutionFloor);
    SetConsoleVariable(TEXT("r.DynamicRes.MaxScreenPercentage"), RenderScreenPercentage);
    SetConsoleVariable(TEXT("r.VolumetricFog"), bVolumetricEffectsEnabled ? 1 : 0);
    SetConsoleVariable(TEXT("r.VolumetricCloud"), bVolumetricEffectsEnabled ? 1 : 0);
    SetConsoleVariable(TEXT("r.RayTracing.Shadows"), bEnableLumenHitLighting ? 1 : 0);
    SetConsoleVariable(TEXT("r.Shadow.Virtual.Enable"), !bEnableLumenHitLighting && bSettled ? 1 : 0);
    SetConsoleVariable(TEXT("r.ContactShadows"), bEnableLumenHitLighting || bSettled ? 1 : 0);
    SetConsoleVariable(TEXT("r.MegaLights.Allowed"), 0);
    SetConsoleVariable(TEXT("r.MegaLights.HardwareRayTracing"), 0);

    if (bEnableLumenHitLighting)
    {
        SetConsoleVariable(TEXT("r.RayTracing.ForceAllRayTracingEffects"), -1);
        SetConsoleVariable(TEXT("r.DynamicGlobalIlluminationMethod"), 1);
        SetConsoleVariable(TEXT("r.ReflectionMethod"), 1);
        SetConsoleVariable(TEXT("r.Lumen.DiffuseIndirect.Allow"), 1);
        SetConsoleVariable(TEXT("r.Lumen.Reflections.Allow"), 1);
        SetConsoleVariable(TEXT("r.Lumen.HardwareRayTracing"), 1);
        SetConsoleVariable(TEXT("r.Lumen.Reflections.HardwareRayTracing"), 1);
        ConfigureLumenForRuntimeGeometry();
    }
    else
    {
        bLumenHitLightingActive = false;
        SetConsoleVariable(TEXT("r.RayTracing.ForceAllRayTracingEffects"), 0);
        SetConsoleVariable(TEXT("r.DynamicGlobalIlluminationMethod"), 0);
        SetConsoleVariable(TEXT("r.ReflectionMethod"), 2);
        SetConsoleVariable(TEXT("r.Lumen.DiffuseIndirect.Allow"), 0);
        SetConsoleVariable(TEXT("r.Lumen.Reflections.Allow"), 0);
        SetConsoleVariable(TEXT("r.Lumen.HardwareRayTracing"), 0);
        SetConsoleVariable(TEXT("r.Lumen.Reflections.HardwareRayTracing"), 0);
    }
    if (EnvironmentPostProcess)
    {
        EnvironmentPostProcess->Settings.DynamicGlobalIlluminationMethod =
            bEnableLumenHitLighting
                ? EDynamicGlobalIlluminationMethod::Lumen
                : EDynamicGlobalIlluminationMethod::None;
        EnvironmentPostProcess->Settings.ReflectionMethod = bEnableLumenHitLighting
            ? EReflectionMethod::Lumen
            : EReflectionMethod::ScreenSpace;
        EnvironmentPostProcess->Settings.bOverride_LumenRayLightingMode =
            bEnableLumenHitLighting;
        EnvironmentPostProcess->Settings.LumenRayLightingMode =
            ELumenRayLightingModeOverride::HitLighting;
        EnvironmentPostProcess->Settings.bOverride_LumenReflectionQuality =
            bEnableLumenHitLighting;
        EnvironmentPostProcess->Settings.LumenReflectionQuality = bSettled ? 2.0f : 1.0f;
        EnvironmentPostProcess->Settings.bOverride_LumenSceneLightingQuality =
            bEnableLumenHitLighting;
        EnvironmentPostProcess->Settings.LumenSceneLightingQuality = 2.0f;
        EnvironmentPostProcess->Settings.BloomIntensity = bSettled ? 0.25f : 0.08f;
        EnvironmentPostProcess->MarkRenderStateDirty();
    }
    if (EnvironmentFog)
    {
        EnvironmentFog->SetVolumetricFog(bVolumetricEffectsEnabled);
        EnvironmentFog->SetVolumetricFogExtinctionScale(0.35f);
    }
}

bool ASh3dSceneActor::ValidateLiveScene(
    const FSh3dLiveSceneOffer& Offer,
    const FSh3dLivePayload*& OutGeometry,
    FString& OutError) const
{
    OutGeometry = nullptr;
    if (!Offer.Scene.IsValid())
    {
        OutError = TEXT("live scene JSON was absent");
        return false;
    }
    if (!Sh3dLiveBridgeProtocol::IsSupportedSceneFormat(Offer.SceneFormatVersion))
    {
        OutError = TEXT("live scene format was unsupported");
        return false;
    }
    double DeclaredFormat = Offer.SceneFormatVersion;
    if (Offer.Scene->HasField(TEXT("protocol_version"))
        && (!Offer.Scene->TryGetNumberField(TEXT("protocol_version"), DeclaredFormat)
            || DeclaredFormat != Offer.SceneFormatVersion))
    {
        OutError = TEXT("live scene and offer formats differed");
        return false;
    }
    for (const FSh3dMaterialBindingDescriptor& Binding : Offer.MaterialBindings)
    {
        if (!Sh3dMaterialRuntime::IsValidBinding(Binding)
            || (Binding.Family.OpticalSurface != ESh3dOpticalSurface::None
                && Offer.SceneFormatVersion != Sh3dLiveBridgeProtocol::OpticalSceneFormatVersion))
        {
            OutError = TEXT("authored optical bindings require valid scene format4 intent and IOR");
            return false;
        }
    }
    FSh3dLightStateStore StagedLights;
    FSh3dEnvironmentStateStore StagedEnvironment;
    if (!StagedLights.ConfigureStable(Offer.Lights, OutError)
        || !StagedEnvironment.Configure(Offer.Environment, OutError))
    {
        return false;
    }
    FString GeometryName;
    if (!Offer.Scene->TryGetStringField(TEXT("geometry_file"), GeometryName))
    {
        OutError = TEXT("live scene omitted its geometry logical name");
        return false;
    }
    OutGeometry = Offer.Payloads.Find(GeometryName);
    if (!OutGeometry || OutGeometry->Kind != ESh3dMappedPayloadKind::GeometryBin)
    {
        OutError = TEXT("live scene geometry did not resolve to one geometry mapping");
        return false;
    }

    TSet<FString> ReferencedPayloads;
    ReferencedPayloads.Add(GeometryName);
    TSet<FString> GroupKeys;
    const TArray<TSharedPtr<FJsonValue>>* Groups = nullptr;
    if (!Offer.Scene->TryGetArrayField(TEXT("groups"), Groups) || !Groups)
    {
        OutError = TEXT("live scene omitted its complete group table");
        return false;
    }
    for (const TSharedPtr<FJsonValue>& GroupValue : *Groups)
    {
        const TSharedPtr<FJsonObject> Group = GroupValue.IsValid() ? GroupValue->AsObject() : nullptr;
        FString GroupKey;
        const TArray<TSharedPtr<FJsonValue>>* Sections = nullptr;
        if (!Group.IsValid() || !Group->TryGetStringField(TEXT("key"), GroupKey)
            || GroupKey.IsEmpty() || GroupKeys.Contains(GroupKey)
            || !Group->TryGetArrayField(TEXT("sections"), Sections) || !Sections)
        {
            OutError = TEXT("live scene contained an invalid or duplicate group key");
            return false;
        }
        GroupKeys.Add(GroupKey);
        for (const TSharedPtr<FJsonValue>& SectionValue : *Sections)
        {
            const TSharedPtr<FJsonObject> Section = SectionValue.IsValid() ? SectionValue->AsObject() : nullptr;
            double VertexCountNumber = 0.0;
            double IndexCountNumber = 0.0;
            double VertexOffsetNumber = 0.0;
            double IndexOffsetNumber = 0.0;
            if (!Section.IsValid()
                || !Section->TryGetNumberField(TEXT("vertex_count"), VertexCountNumber)
                || !Section->TryGetNumberField(TEXT("index_count"), IndexCountNumber)
                || !Section->TryGetNumberField(TEXT("vertex_byte_offset"), VertexOffsetNumber)
                || !Section->TryGetNumberField(TEXT("index_byte_offset"), IndexOffsetNumber)
                || !FMath::IsFinite(VertexCountNumber) || FMath::FloorToDouble(VertexCountNumber) != VertexCountNumber
                || !FMath::IsFinite(IndexCountNumber) || FMath::FloorToDouble(IndexCountNumber) != IndexCountNumber
                || !FMath::IsFinite(VertexOffsetNumber) || FMath::FloorToDouble(VertexOffsetNumber) != VertexOffsetNumber
                || !FMath::IsFinite(IndexOffsetNumber) || FMath::FloorToDouble(IndexOffsetNumber) != IndexOffsetNumber)
            {
                OutError = TEXT("live scene section counts or offsets were invalid");
                return false;
            }
            const int64 VertexCount = static_cast<int64>(VertexCountNumber);
            const int64 IndexCount = static_cast<int64>(IndexCountNumber);
            const int64 VertexOffset = static_cast<int64>(VertexOffsetNumber);
            const int64 IndexOffset = static_cast<int64>(IndexOffsetNumber);
            constexpr int64 VertexStride = 8 * sizeof(float);
            if (VertexCount <= 0 || VertexCount > MAX_int32
                || IndexCount < 3 || IndexCount > MAX_int32 || IndexCount % 3 != 0
                || !PackedRangeIsValid(OutGeometry->Bytes, VertexOffset, VertexCount * VertexStride)
                || !PackedRangeIsValid(OutGeometry->Bytes, IndexOffset, IndexCount * sizeof(uint32)))
            {
                OutError = TEXT("live scene section referenced geometry outside the validated mapping");
                return false;
            }
            for (int64 VertexIndex = 0; VertexIndex < VertexCount; ++VertexIndex)
            {
                const int64 Offset = VertexOffset + VertexIndex * VertexStride;
                for (int32 Component = 0; Component < 8; ++Component)
                {
                    if (!FMath::IsFinite(ReadPackedFloat(OutGeometry->Bytes, Offset + Component * sizeof(float))))
                    {
                        OutError = TEXT("live scene geometry contained a non-finite numeric value");
                        return false;
                    }
                }
            }
            for (int64 Index = 0; Index < IndexCount; ++Index)
            {
                if (ReadPackedUInt32(OutGeometry->Bytes, IndexOffset + Index * sizeof(uint32))
                    >= static_cast<uint32>(VertexCount))
                {
                    OutError = TEXT("live scene geometry contained an out-of-range vertex index");
                    return false;
                }
            }
            const TSharedPtr<FJsonObject> Material = OptionalObjectField(Section, TEXT("material"));
            FString SectionName;
            const TArray<TSharedPtr<FJsonValue>>* BaseColor = nullptr;
            double Roughness = 0.0;
            double Specular = 0.0;
            double Metallic = 0.0;
            double Opacity = 0.0;
            if (!Section->TryGetStringField(TEXT("name"), SectionName) || SectionName.IsEmpty()
                || !Material.IsValid()
                || !Material->TryGetArrayField(TEXT("base_color_linear"), BaseColor)
                || !BaseColor || BaseColor->Num() < 3
                || !Material->TryGetNumberField(TEXT("roughness"), Roughness) || !FMath::IsFinite(Roughness)
                || !Material->TryGetNumberField(TEXT("specular"), Specular) || !FMath::IsFinite(Specular)
                || !Material->TryGetNumberField(TEXT("metallic"), Metallic) || !FMath::IsFinite(Metallic)
                || !Material->TryGetNumberField(TEXT("opacity"), Opacity) || !FMath::IsFinite(Opacity))
            {
                OutError = TEXT("live scene material fields were missing or non-finite");
                return false;
            }
            for (const TSharedPtr<FJsonValue>& Channel : *BaseColor)
            {
                double Value = 0.0;
                if (!Channel.IsValid() || !Channel->TryGetNumber(Value) || !FMath::IsFinite(Value))
                {
                    OutError = TEXT("live scene material color contained a non-finite value");
                    return false;
                }
            }
            FSh3dMaterialShaderFamily CompatibilityFamily;
            if (!ReadMaterialFamily(Section, CompatibilityFamily)
                || (CompatibilityFamily.OpticalSurface != ESh3dOpticalSurface::None
                    && Offer.SceneFormatVersion != Sh3dLiveBridgeProtocol::OpticalSceneFormatVersion))
            {
                OutError = TEXT("compatibility material optics require valid format4 mode, IOR and fractional alpha");
                return false;
            }
            FString TextureName;
            if (Material.IsValid() && Material->TryGetStringField(TEXT("texture_file"), TextureName)
                && !TextureName.IsEmpty())
            {
                const FSh3dLivePayload* Texture = Offer.Payloads.Find(TextureName);
                if (!Texture || Texture->Kind != ESh3dMappedPayloadKind::TexturePng)
                {
                    OutError = TEXT("live scene texture did not resolve to one PNG mapping");
                    return false;
                }
                ReferencedPayloads.Add(TextureName);
            }
        }
    }
    TSet<FString> VisualAssetIds;
    TMap<FString, FString> VisualAssetRevisions;
    TMap<FString, const FSh3dVisualAssetDescriptor*> VisualAssetsById;
    for (const FSh3dVisualAssetDescriptor& Asset : Offer.VisualAssets)
    {
        if (VisualAssetIds.Contains(Asset.VisualAssetId))
        {
            OutError = TEXT("live complete offer duplicated a Visual Asset identity");
            return false;
        }
        VisualAssetIds.Add(Asset.VisualAssetId);
        VisualAssetRevisions.Add(Asset.VisualAssetId, Asset.GeometryRevision);
        VisualAssetsById.Add(Asset.VisualAssetId, &Asset);
        const FSh3dLivePayload* AssetGeometry = Offer.Payloads.Find(Asset.GeometryFile);
        if (!AssetGeometry || AssetGeometry->Kind != ESh3dMappedPayloadKind::GeometryBin)
        {
            OutError = TEXT("Visual Asset geometry did not resolve to one geometry payload");
            return false;
        }
        ReferencedPayloads.Add(Asset.GeometryFile);
        for (const TSharedPtr<FJsonValue>& SectionValue : Asset.Sections)
        {
            const TSharedPtr<FJsonObject> Section = SectionValue.IsValid() ? SectionValue->AsObject() : nullptr;
            FSh3dMaterialShaderFamily Family;
            if (!Section.IsValid() || !ReadMaterialFamily(Section, Family))
            {
                OutError = TEXT("Visual Asset section omitted its precompiled shader family");
                return false;
            }
        }
    }
    TSet<FString> SceneObjectIds;
    FSh3dSceneObjectStateStore StagedState;
    for (const FSh3dSceneObjectDescriptor& Object : Offer.SceneObjects)
    {
        if (SceneObjectIds.Contains(Object.SceneObjectId)
            || !VisualAssetIds.Contains(Object.VisualAssetId))
        {
            OutError = TEXT("live complete offer contained a duplicate Scene Object or unknown Visual Asset");
            return false;
        }
        SceneObjectIds.Add(Object.SceneObjectId);
        const FString* GeometryRevision = VisualAssetRevisions.Find(Object.VisualAssetId);
        if (!GeometryRevision
            || !StagedState.Register(Object, *GeometryRevision, 0, 0, 0, OutError))
        {
            return false;
        }
    }
    TSet<FString> TextureAssetIds;
    for (const FSh3dTextureVisualAssetDescriptor& Asset : Offer.TextureAssets)
    {
        const FSh3dLivePayload* Texture = Offer.Payloads.Find(Asset.TextureFile);
        if (TextureAssetIds.Contains(Asset.TextureAssetId)
            || !Texture || Texture->Kind != ESh3dMappedPayloadKind::TexturePng
            || Texture->PayloadSha256 != Asset.TextureRevision)
        {
            OutError = TEXT("Texture Visual Asset was duplicated or did not resolve to its PNG payload");
            return false;
        }
        TextureAssetIds.Add(Asset.TextureAssetId);
        ReferencedPayloads.Add(Asset.TextureFile);
    }
    FSh3dMaterialStateStore StagedMaterials;
    TSet<FString> MaterialSlots;
    for (const FSh3dMaterialBindingDescriptor& Binding : Offer.MaterialBindings)
    {
        const FSh3dSceneObjectDescriptor* Object = nullptr;
        for (const FSh3dSceneObjectDescriptor& Candidate : Offer.SceneObjects)
        {
            if (Candidate.SceneObjectId == Binding.SceneObjectId)
            {
                Object = &Candidate;
                break;
            }
        }
        const FSh3dVisualAssetDescriptor* const* Asset = Object
            ? VisualAssetsById.Find(Object->VisualAssetId)
            : nullptr;
        FSh3dMaterialShaderFamily SectionFamily;
        const FString SlotKey = FString::Printf(
            TEXT("%s:%u"),
            *Binding.SceneObjectId,
            Binding.SectionIndex);
        if (!Asset || !(*Asset)->Sections.IsValidIndex(static_cast<int32>(Binding.SectionIndex))
            || !ReadMaterialFamily(
                (*Asset)->Sections[Binding.SectionIndex]->AsObject(),
                SectionFamily)
            || !(SectionFamily == Binding.Family)
            || MaterialSlots.Contains(SlotKey)
            || (!Binding.State.TextureAssetId.IsEmpty()
                && !TextureAssetIds.Contains(Binding.State.TextureAssetId))
            || !StagedMaterials.Register(Binding, OutError))
        {
            OutError = OutError.IsEmpty()
                ? TEXT("Material Binding object, section, family, texture, or identity was invalid")
                : OutError;
            return false;
        }
        MaterialSlots.Add(SlotKey);
    }
    int32 ExpectedMaterialBindingCount = 0;
    for (const FSh3dSceneObjectDescriptor& Object : Offer.SceneObjects)
    {
        ExpectedMaterialBindingCount += VisualAssetsById.FindChecked(Object.VisualAssetId)->Sections.Num();
    }
    if (Offer.MaterialBindings.Num() != ExpectedMaterialBindingCount)
    {
        OutError = TEXT("complete scene did not provide exactly one Material Binding per object section");
        return false;
    }
    if (!StagedState.ConfigureHierarchy(Offer.SceneObjectGroups, OutError)
        || !StagedState.ConfigureInteraction(Offer.Interaction, OutError))
    {
        return false;
    }
    if (ReferencedPayloads.Num() != Offer.Payloads.Num())
    {
        OutError = TEXT("live complete offer contained an unreferenced or ambiguous payload");
        return false;
    }
    return true;
}

USceneComponent* ASh3dSceneActor::CreateLiveStagingRoot()
{
    USceneComponent* StagingRoot = NewObject<USceneComponent>(this);
    StagingRoot->SetMobility(EComponentMobility::Static);
    StagingRoot->SetupAttachment(SceneRoot);
    StagingRoot->SetVisibility(false, true);
    StagingRoot->RegisterComponent();
    return StagingRoot;
}

bool ASh3dSceneActor::ApplyLiveScene(FSh3dLiveSceneOffer&& Offer, FString& OutError)
{
    const FSh3dLivePayload* Geometry = nullptr;
    if (!ValidateLiveScene(Offer, Geometry, OutError))
    {
        return false;
    }
    // Register content-addressed texture assets first so their diagnostics
    // classify first ingestion as one decode rather than a same-transaction
    // cache reuse. The following pass remains for compatibility-group PNGs.
    if (!CacheTextureVisualAssets(Offer.TextureAssets, Offer.Payloads, OutError))
    {
        return false;
    }
    for (const TPair<FString, FSh3dLivePayload>& Entry : Offer.Payloads)
    {
        if (Entry.Value.Kind != ESh3dMappedPayloadKind::TexturePng)
        {
            continue;
        }
        const FString CacheKey = FString::Printf(TEXT("live:%s"), *Entry.Key);
        if (!RuntimeTextureCache.Contains(CacheKey))
        {
            UTexture2D* Texture = Sh3dRuntimeTexture::FromBuffer(Entry.Value.Bytes);
            if (!Texture)
            {
                OutError = FString::Printf(TEXT("Unreal could not decode validated PNG payload %s"), *Entry.Key);
                return false;
            }
            Texture->SRGB = true;
            RuntimeTextures.Add(Texture);
            RuntimeTextureCache.Add(CacheKey, Texture);
        }
    }
    USceneComponent* StagingRoot = CreateLiveStagingRoot();
    TMap<FString, FSh3dMeshGroup> StagedGroups;
    TMap<FString, FSh3dSceneObjectRuntime> StagedSceneObjects;
    TMap<FString, FSh3dMaterialBindingRuntime> StagedMaterialBindings;
    LivePayloadsForMaterial = &Offer.Payloads;
    bool bBuilt = true;
    for (const FSh3dVisualAssetDescriptor& Asset : Offer.VisualAssets)
    {
        if (!EnsureVisualAsset(Asset, StagingRoot, Offer.Payloads, OutError))
        {
            bBuilt = false;
            break;
        }
    }
    if (bBuilt)
    {
        for (const FSh3dSceneObjectDescriptor& Descriptor : Offer.SceneObjects)
        {
            FSh3dSceneObjectRuntime& Runtime = StagedSceneObjects.Add(Descriptor.SceneObjectId);
            if (!CreateSceneObject(Descriptor, StagingRoot, Runtime, OutError))
            {
                bBuilt = false;
                break;
            }
        }
    }
    if (bBuilt)
    {
        for (const FSh3dMaterialBindingDescriptor& Descriptor : Offer.MaterialBindings)
        {
            FSh3dSceneObjectRuntime* Object = StagedSceneObjects.Find(Descriptor.SceneObjectId);
            FSh3dMaterialBindingRuntime& Runtime = StagedMaterialBindings.Add(
                Descriptor.MaterialBindingId);
            if (!Object || !InstallMaterialBinding(Descriptor, *Object, Runtime, OutError))
            {
                bBuilt = false;
                break;
            }
        }
    }
    const TArray<TSharedPtr<FJsonValue>>& Groups = Offer.Scene->GetArrayField(TEXT("groups"));
    for (const TSharedPtr<FJsonValue>& GroupValue : Groups)
    {
        if (!bBuilt)
        {
            break;
        }
        const TSharedPtr<FJsonObject> GroupObject = GroupValue->AsObject();
        const FString GroupKey = GroupObject->GetStringField(TEXT("key"));
        FString Revision;
        GroupObject->TryGetStringField(TEXT("revision"), Revision);
        bool bDynamic = false;
        GroupObject->TryGetBoolField(TEXT("dynamic"), bDynamic);
        const TArray<TSharedPtr<FJsonValue>>& Sections = GroupObject->GetArrayField(TEXT("sections"));
        FSh3dMeshGroup& Group = StagedGroups.Add(GroupKey);
        if (!BuildMeshGroup(Group, StagingRoot, Revision, bDynamic, Sections, Geometry->Bytes))
        {
            bBuilt = false;
            OutError = FString::Printf(TEXT("Unreal could not stage mesh group %s"), *GroupKey);
            break;
        }
    }
    LivePayloadsForMaterial = nullptr;
    if (!bBuilt)
    {
        for (TPair<FString, FSh3dMeshGroup>& Group : StagedGroups)
        {
            DestroyGroup(Group.Value);
        }
        for (TPair<FString, FSh3dSceneObjectRuntime>& Object : StagedSceneObjects)
        {
            DestroySceneObject(Object.Value);
        }
        StagingRoot->DestroyComponent();
        return false;
    }

    for (TPair<FString, FSh3dMeshGroup>& Group : MeshGroups)
    {
        DestroyGroup(Group.Value);
    }
    MeshGroups = MoveTemp(StagedGroups);
    for (TPair<FString, FSh3dSceneObjectRuntime>& Object : SceneObjects)
    {
        DestroySceneObject(Object.Value);
    }
    SceneObjects = MoveTemp(StagedSceneObjects);
    MaterialBindings = MoveTemp(StagedMaterialBindings);
    if (LiveSceneRoot)
    {
        LiveSceneRoot->DestroyComponent();
    }
    LiveSceneRoot = StagingRoot;
    LiveSceneRoot->SetVisibility(true, true);

    FString StoreError;
    LightStateStore.Reset();
    EnvironmentStateStore.Reset();
    const bool bLightsConfigured = LightStateStore.ConfigureStable(Offer.Lights, StoreError);
    const bool bEnvironmentConfigured = EnvironmentStateStore.Configure(
        Offer.Environment,
        StoreError);
    ensureAlwaysMsgf(
        bLightsConfigured && bEnvironmentConfigured,
        TEXT("prevalidated light or environment state failed to configure: %s"),
        *StoreError);
    ClearEnvironment();
    const TSharedPtr<FJsonObject> Environment = OptionalObjectField(Offer.Scene, TEXT("environment"));
    if (Environment.IsValid())
    {
        CreateAtmosphere(Environment);
        ApplyCameraSunState(LastLiveSunState);
    }
    if (!ConfigureLiveLights(Offer.Lights, OutError))
    {
        return false;
    }
    ApplyEnvironmentResources(
        Offer.Environment,
        {
            ESh3dEnvironmentResource::Ground,
            ESh3dEnvironmentResource::Sky,
            ESh3dEnvironmentResource::AmbientLighting,
            ESh3dEnvironmentResource::Walls,
            ESh3dEnvironmentResource::DrawingMode,
        });
    RefreshGeometryTotals();
    SceneObjectStateStore.Reset();
    MaterialStateStore.Reset();
    for (const FSh3dSceneObjectDescriptor& Descriptor : Offer.SceneObjects)
    {
        const FSh3dVisualAssetRuntime& Asset = VisualAssetCache.FindChecked(Descriptor.VisualAssetId);
        SceneObjectStateStore.Register(
            Descriptor,
            Asset.GeometryRevision,
            Asset.StaticMeshResourceBuilds,
            Asset.MaterialResourceBuilds,
            Asset.RayTracingGeometryBuilds,
            StoreError);
    }
    const bool bHierarchyConfigured = SceneObjectStateStore.ConfigureHierarchy(
        Offer.SceneObjectGroups,
        StoreError);
    const bool bInteractionConfigured = bHierarchyConfigured
        && SceneObjectStateStore.ConfigureInteraction(Offer.Interaction, StoreError);
    ensureAlwaysMsgf(
        bInteractionConfigured,
        TEXT("prevalidated Scene Object state failed to configure: %s"),
        *StoreError);
    bool bMaterialsConfigured = true;
    for (const FSh3dMaterialBindingDescriptor& Binding : Offer.MaterialBindings)
    {
        bMaterialsConfigured &= MaterialStateStore.Register(Binding, StoreError);
    }
    ensureAlwaysMsgf(
        bMaterialsConfigured,
        TEXT("prevalidated Material Binding state failed to configure: %s"),
        *StoreError);
    for (TPair<FString, FSh3dSceneObjectRuntime>& Entry : SceneObjects)
    {
        FSh3dSceneObjectRuntimeState State;
        if (SceneObjectStateStore.Find(Entry.Key, State))
        {
            ApplySceneObjectPresentation(Entry.Value, State, true);
        }
    }
    ActivePublication.ModelGeneration = Offer.ModelGeneration;
    ActivePublication.PublicationSha256 = Offer.PublicationSha256;
    ActiveSceneFormatVersion = Offer.SceneFormatVersion;
    ActiveInteraction = Offer.Interaction;
    LastSceneObjectStateSequence = 0;
    LastGeometryUpdateSequence = 0;
    LastGeometryUpsertCount = 0;
    LastGeometryDeleteCount = 0;
    LastMaterialStateSequence = 0;
    LastLightStateSequence = 0;
    LastEnvironmentStateSequence = 0;
    LastChangedLightIds.Reset();
    LastRetainedLightIds.Reset();
    LastCreatedLightIds.Reset();
    LastUpdatedLightIds.Reset();
    LastDeletedLightIds.Reset();
    LastChangedEnvironmentResources.Reset();
    LastRetainedEnvironmentResources.Reset();
    LastChangedLightCount = 0;
    LastRetainedLightCount = 0;
    LastCreatedLightCount = 0;
    LastUpdatedLightCount = 0;
    LastDeletedLightCount = 0;
    LastChangedEnvironmentResourceCount = 0;
    LastRetainedEnvironmentResourceCount = 0;
    LastMaterialStateBindingCount = 0;
    LastStateBatchObjectCount = 0;
    LastStateBatchGroupCount = 0;
    SceneObjectGroupCount = Offer.SceneObjectGroups.Num();
    SceneObjectGroupIds.Reset(SceneObjectGroupCount);
    for (const FSh3dSceneObjectGroupDescriptor& Group : Offer.SceneObjectGroups)
    {
        SceneObjectGroupIds.Add(Group.SceneObjectId);
    }
    LoadedSceneSequence = Offer.ModelGeneration <= static_cast<uint64>(MAX_int64)
        ? static_cast<int64>(Offer.ModelGeneration)
        : MAX_int64;
    LastRebuiltGroupCount = MeshGroups.Num();
    LastRetainedGroupCount = 0;
    LastRebuiltSceneObjectCount = SceneObjects.Num();
    LastRetainedSceneObjectCount = 0;
    EnforceAssetCacheBudget();
    StatusText = FString::Printf(
        TEXT("Live IPC scene %s • %d groups • %d sections • %lld triangles"),
        *FString::Printf(TEXT("%016llx"), static_cast<unsigned long long>(Offer.ModelGeneration)),
        MeshGroups.Num(),
        SectionCount,
        static_cast<long long>(TriangleCount));
    LiveDiagnosticState.ClearLiveRejection();
    PublishRendererStatus();
    PendingLiveAckGeneration = Offer.ModelGeneration;
    PendingLiveAckReplyTo = Offer.MessageSequence;
    PendingLiveAckSha256 = Offer.PublicationSha256;
    PendingLiveAckFrames = 1;
    return true;
}

bool ASh3dSceneActor::ApplyLiveSceneObjectState(
    const FSh3dSceneObjectStateUpdate& Update,
    FString& OutError)
{
    if (Update.Publication == ActivePublication)
    {
        PendingLiveAckGeneration = ActivePublication.ModelGeneration;
        PendingLiveAckReplyTo = Update.MessageSequence;
        PendingLiveAckSha256 = ActivePublication.PublicationSha256;
        PendingLiveAckFrames = 1;
        return true;
    }
    if (!(Update.BasePublication == ActivePublication))
    {
        OutError = TEXT("Scene Object State Update base publication is unavailable");
        return false;
    }
    if (Update.Publication.ModelGeneration <= ActivePublication.ModelGeneration)
    {
        OutError = TEXT("Scene Object State Update publication was stale");
        return false;
    }
    if (Update.StateSequence == 0 || Update.StateSequence < LastSceneObjectStateSequence)
    {
        OutError = TEXT("Scene Object State Update sequence was stale");
        return false;
    }
    if (Update.StateSequence == LastSceneObjectStateSequence)
    {
        OutError = TEXT("Scene Object state changed within one sequence");
        return false;
    }
    FSh3dSceneObjectRuntime* Runtime = SceneObjects.Find(Update.SceneObject.SceneObjectId);
    if (!Runtime || !Runtime->Root)
    {
        OutError = TEXT("Scene Object State Update referenced an unknown runtime object");
        return false;
    }
    const uint64 StaticBuildsBefore = StaticMeshResourceBuildCount;
    const uint64 MaterialBuildsBefore = MaterialResourceBuildCount;
    const uint64 RayTracingBuildsBefore = RayTracingGeometryBuildCount;
    if (!SceneObjectStateStore.ApplyStateUpdate(
            Update.StateSequence,
            Update.SceneObject,
            OutError))
    {
        return false;
    }
    Runtime->Root->SetRelativeTransform(Update.SceneObject.Transform.ToTransform());
    Runtime->Root->SetVisibility(Update.SceneObject.bVisible, true);
    if (StaticMeshResourceBuildCount != StaticBuildsBefore
        || MaterialResourceBuildCount != MaterialBuildsBefore
        || RayTracingGeometryBuildCount != RayTracingBuildsBefore)
    {
        OutError = TEXT("transform State Update unexpectedly rebuilt geometry resources");
        return false;
    }
    ActivePublication = Update.Publication;
    LastSceneObjectStateSequence = Update.StateSequence;
    LoadedSceneSequence = Update.Publication.ModelGeneration <= static_cast<uint64>(MAX_int64)
        ? static_cast<int64>(Update.Publication.ModelGeneration)
        : MAX_int64;
    LastRebuiltSceneObjectCount = 0;
    LastRetainedSceneObjectCount = SceneObjects.Num();
    LastRebuiltGroupCount = 0;
    LastRetainedGroupCount = MeshGroups.Num();
    StatusText = FString::Printf(
        TEXT("Scene Object %s moved without rebuilding geometry"),
        *Update.SceneObject.SceneObjectId);
    PublishRendererStatus();
    PendingLiveAckGeneration = Update.Publication.ModelGeneration;
    PendingLiveAckReplyTo = Update.MessageSequence;
    PendingLiveAckSha256 = Update.Publication.PublicationSha256;
    PendingLiveAckFrames = 1;
    return true;
}

void ASh3dSceneActor::ApplyWallViewVisibility(
    FSh3dSceneObjectRuntime& Runtime, const FSh3dSceneObjectDescriptor& Descriptor)
{
    const FString& Id = Descriptor.SceneObjectId;
    const bool bWall = Id.StartsWith(TEXT("architecture:wall:"));
    const bool bTrace = Id.StartsWith(TEXT("architecture:wall-trace:"));
    bool bViewHidden = false;
    if (bCinematicPresentation)
    {
        // Wall-view cuts and the objects they hide are presentation of the
        // live viewport only; a cinematic capture always renders the full
        // home, as the CPU photo renderer does. Traces exist only for cuts.
        bViewHidden = bTrace;
    }
    else
    {
        bViewHidden = ViewHiddenObjects.Contains(Id);
        if (bWall)
        {
            bViewHidden |= CutWalls.Contains(Id.RightChop(18));
        }
        else if (bTrace)
        {
            const FString Source = Id.RightChop(24);
            bViewHidden |= !CutWalls.Contains(Source) || ViewHiddenObjects.Contains(TEXT("architecture:wall:") + Source);
        }
    }
    // A cinematic capture shows the walls exactly as shadows and ray-traced
    // light see them: fully opaque. The camera copies carry the walls
    // transparency slider (and never take part in ray tracing), so their
    // opaque lighting copies (same meshes, same materials) are shown to the
    // camera in their place, whether the capture path traces or settles Lumen.
    const bool bLightingCopyStandsIn = bWall && bCinematicPresentation;
    if (bLightingCopyStandsIn)
    {
        bViewHidden = true;
    }
    for (UStaticMeshComponent* Component : Runtime.Components)
    {
        if (!Component) { continue; }
        // Hidden windows and upper-storey objects continue to participate in
        // lighting. Wall camera copies and traces have no lighting participation.
        Component->SetCastHiddenShadow(bViewHidden && Descriptor.bVisible && Component->CastShadow);
        Component->SetAffectIndirectLightingWhileHidden(
            bViewHidden && Descriptor.bVisible && Component->bAffectDynamicIndirectLighting);
        Component->SetHiddenInGame(bViewHidden);
    }
    for (UStaticMeshComponent* Lighting : Runtime.WallLightingComponents)
    {
        if (Lighting)
        {
            Lighting->SetHiddenInGame(!bLightingCopyStandsIn);
        }
    }
}

void ASh3dSceneActor::SetCinematicPresentation(bool bEnabled)
{
    if (bCinematicPresentation == bEnabled)
    {
        return;
    }
    const bool bWasEnabled = bCinematicPresentation;
    bCinematicPresentation = bEnabled;
    if (bEnabled && !bWasEnabled)
    {
        ApplyCameraSunState(CinematicCapture->RequestedSun());
    }
    else if (!bEnabled)
    {
        ApplyCameraSunState(LastLiveSunState);
        // Live viewport updates deferred while the capture ran.
        ApplyAdaptiveQuality(bHostQualitySettled || bPrintForcedSettledQuality);
    }
    ApplyViewportPresentation();
    for (auto& Entry : SceneObjects)
    {
        FSh3dSceneObjectRuntimeState State;
        if (SceneObjectStateStore.Find(Entry.Key, State))
        {
            ApplyWallViewVisibility(Entry.Value, State.SceneObject);
        }
    }
    PublishRendererStatus();
}

void ASh3dSceneActor::SetPrintPresentation(bool bEnabled)
{
    if (bPrintPresentation == bEnabled)
    {
        return;
    }
    bPrintPresentation = bEnabled;
    if (UWorld* World = GetWorld())
    {
        if (APlayerController* Controller = World->GetFirstPlayerController())
        {
            if (AHUD* HUD = Controller->GetHUD())
            {
                HUD->bShowHUD = !bEnabled;
            }
        }
    }
    if (bEnabled && QualityMode == TEXT("Interactive"))
    {
        bPrintForcedSettledQuality = true;
        ApplyAdaptiveQuality(true);
    }
    else if (!bEnabled && bPrintForcedSettledQuality)
    {
        bPrintForcedSettledQuality = false;
        ApplyAdaptiveQuality(bHostQualitySettled);
    }
    for (auto& Entry : SceneObjects)
    {
        FSh3dSceneObjectRuntimeState State;
        if (SceneObjectStateStore.Find(Entry.Key, State))
        {
            ApplySceneObjectPresentation(Entry.Value, State, false);
        }
    }
    PublishRendererStatus();
}

void ASh3dSceneActor::ApplySceneObjectPresentation(
    FSh3dSceneObjectRuntime& Runtime,
    const FSh3dSceneObjectRuntimeState& State,
    bool bApplyVisibility)
{
    if (bApplyVisibility && Runtime.Root)
    {
        Runtime.Root->SetVisibility(State.SceneObject.bVisible, true);
        // Hidden lighting survives camera hiding, but must follow an actual
        // Scene Object visibility change, such as hiding a Level.
        for (UStaticMeshComponent* Lighting : Runtime.WallLightingComponents)
        {
            if (Lighting)
            {
                Lighting->SetCastHiddenShadow(State.SceneObject.bVisible && Lighting->CastShadow);
                Lighting->SetAffectIndirectLightingWhileHidden(
                    State.SceneObject.bVisible && Lighting->bAffectDynamicIndirectLighting);
                Lighting->SetVisibleInRayTracing(State.SceneObject.bVisible);
            }
        }
    }
    const bool bHighlighted = !bPrintPresentation && (State.bSelected || State.bHovered);
    ApplyWallViewVisibility(Runtime, State.SceneObject);
    const int32 Stencil = !bHighlighted ? 0 : State.bSelected ? 2 : 1;
    for (UStaticMeshComponent* Component : Runtime.Components)
    {
        if (!Component)
        {
            continue;
        }
        Component->SetRenderCustomDepth(bHighlighted);
        Component->SetCustomDepthStencilValue(Stencil);
    }
}

bool ASh3dSceneActor::ApplyLiveSceneObjectStateBatch(
    const FSh3dSceneObjectStateBatch& Batch,
    FString& OutError)
{
    if (Batch.Publication == ActivePublication)
    {
        PendingLiveAckGeneration = ActivePublication.ModelGeneration;
        PendingLiveAckReplyTo = Batch.MessageSequence;
        PendingLiveAckSha256 = ActivePublication.PublicationSha256;
        PendingLiveAckFrames = 1;
        return true;
    }
    if (!(Batch.BasePublication == ActivePublication))
    {
        OutError = TEXT("Scene Object State batch base publication is unavailable");
        return false;
    }
    if (Batch.Publication.ModelGeneration <= ActivePublication.ModelGeneration
        || Batch.StateSequence < LastSceneObjectStateSequence)
    {
        OutError = TEXT("Scene Object State batch was stale");
        return false;
    }
    if (Batch.StateSequence == 0 || Batch.StateSequence == LastSceneObjectStateSequence)
    {
        OutError = TEXT("Scene Object state changed within one batch sequence");
        return false;
    }
    TMap<FString, FSh3dSceneObjectRuntimeState> PreviousStates;
    for (const FSh3dSceneObjectDescriptor& Changed : Batch.ChangedSceneObjects)
    {
        const FSh3dSceneObjectRuntime* Runtime = SceneObjects.Find(Changed.SceneObjectId);
        FSh3dSceneObjectRuntimeState Previous;
        if (!Runtime || !Runtime->Root
            || !SceneObjectStateStore.Find(Changed.SceneObjectId, Previous))
        {
            OutError = TEXT("Scene Object State batch referenced an unknown runtime object");
            return false;
        }
        PreviousStates.Add(Changed.SceneObjectId, MoveTemp(Previous));
    }

    const uint64 StaticBuildsBefore = StaticMeshResourceBuildCount;
    const uint64 MaterialBuildsBefore = MaterialResourceBuildCount;
    const uint64 RayTracingBuildsBefore = RayTracingGeometryBuildCount;
    if (!SceneObjectStateStore.ApplyStateBatch(
            Batch.StateSequence,
            Batch.ChangedSceneObjects,
            Batch.ChangedSceneObjectGroups,
            Batch.Interaction,
            OutError,
            Batch.ReplacementSceneObjectGroups.IsSet() ? &Batch.ReplacementSceneObjectGroups.GetValue() : nullptr))
    {
        return false;
    }
    for (const FSh3dSceneObjectDescriptor& Changed : Batch.ChangedSceneObjects)
    {
        FSh3dSceneObjectRuntime& Runtime = SceneObjects.FindChecked(Changed.SceneObjectId);
        const FSh3dSceneObjectRuntimeState& Previous = PreviousStates.FindChecked(Changed.SceneObjectId);
        if (!(Changed.Transform == Previous.SceneObject.Transform))
        {
            Runtime.Root->SetRelativeTransform(Changed.Transform.ToTransform());
        }
    }
    for (TPair<FString, FSh3dSceneObjectRuntime>& Entry : SceneObjects)
    {
        FSh3dSceneObjectRuntimeState State;
        if (SceneObjectStateStore.Find(Entry.Key, State))
        {
            const FSh3dSceneObjectRuntimeState* Previous = PreviousStates.Find(Entry.Key);
            const bool bVisibilityChanged = Previous
                && Previous->SceneObject.bVisible != State.SceneObject.bVisible;
            ApplySceneObjectPresentation(Entry.Value, State, bVisibilityChanged);
        }
    }
    if (StaticMeshResourceBuildCount != StaticBuildsBefore
        || MaterialResourceBuildCount != MaterialBuildsBefore
        || RayTracingGeometryBuildCount != RayTracingBuildsBefore)
    {
        OutError = TEXT("Scene Object State batch unexpectedly rebuilt render resources");
        return false;
    }

    ActivePublication = Batch.Publication;
    ActiveInteraction = Batch.Interaction;
    LastSceneObjectStateSequence = Batch.StateSequence;
    LastStateBatchObjectCount = Batch.ChangedSceneObjects.Num();
    LastStateBatchGroupCount = Batch.ChangedSceneObjectGroups.Num();
    if (Batch.ReplacementSceneObjectGroups.IsSet())
    {
        const auto& Groups = Batch.ReplacementSceneObjectGroups.GetValue();
        LastStateBatchGroupCount = Groups.Num();
        SceneObjectGroupCount = Groups.Num();
        SceneObjectGroupIds.Reset(Groups.Num());
        for (const FSh3dSceneObjectGroupDescriptor& Group : Groups)
        {
            SceneObjectGroupIds.Add(Group.SceneObjectId);
        }
    }
    LoadedSceneSequence = Batch.Publication.ModelGeneration <= static_cast<uint64>(MAX_int64)
        ? static_cast<int64>(Batch.Publication.ModelGeneration)
        : MAX_int64;
    LastRebuiltSceneObjectCount = 0;
    LastRetainedSceneObjectCount = SceneObjects.Num();
    LastRebuiltGroupCount = 0;
    LastRetainedGroupCount = MeshGroups.Num();
    StatusText = FString::Printf(
        TEXT("Applied %d furniture state changes without rebuilding render resources"),
        Batch.ChangedSceneObjects.Num());
    PublishRendererStatus();
    PendingLiveAckGeneration = Batch.Publication.ModelGeneration;
    PendingLiveAckReplyTo = Batch.MessageSequence;
    PendingLiveAckSha256 = Batch.Publication.PublicationSha256;
    PendingLiveAckFrames = 1;
    return true;
}

bool ASh3dSceneActor::ApplyLiveGeometryUpdate(
    FSh3dGeometryUpdate&& Update,
    FString& OutError)
{
    if (Update.SceneFormatVersion != ActiveSceneFormatVersion)
    {
        OutError = TEXT("Geometry Update cannot change the accepted scene format; full publication is required");
        return false;
    }
    if (Update.Publication == ActivePublication)
    {
        PendingLiveAckGeneration = ActivePublication.ModelGeneration;
        PendingLiveAckReplyTo = Update.MessageSequence;
        PendingLiveAckSha256 = ActivePublication.PublicationSha256;
        PendingLiveAckFrames = 1;
        return true;
    }
    if (!(Update.BasePublication == ActivePublication))
    {
        OutError = TEXT("Geometry Update base publication is unavailable");
        return false;
    }
    if (Update.Publication.ModelGeneration == ActivePublication.ModelGeneration
        && Update.Publication.PublicationSha256 != ActivePublication.PublicationSha256)
    {
        OutError = TEXT("Geometry Update publication digest conflicted with the active generation");
        return false;
    }
    if (Update.Publication.ModelGeneration <= ActivePublication.ModelGeneration
        || Update.GeometrySequence < LastGeometryUpdateSequence)
    {
        OutError = TEXT("Geometry Update was stale");
        return false;
    }
    if (Update.GeometrySequence == 0 || Update.GeometrySequence == LastGeometryUpdateSequence)
    {
        OutError = TEXT("geometry changed within one Geometry Update sequence");
        return false;
    }
    if (!LiveSceneRoot)
    {
        OutError = TEXT("Geometry Update arrived before a usable scene root");
        return false;
    }

    TSet<FString> AssetIds;
    for (const FSh3dVisualAssetDescriptor& Asset : Update.VisualAssets)
    {
        if (AssetIds.Contains(Asset.VisualAssetId))
        {
            OutError = TEXT("Geometry Update repeated a Visual Asset identity");
            return false;
        }
        AssetIds.Add(Asset.VisualAssetId);
    }
    TSet<FString> UpsertIds;
    for (const FSh3dSceneObjectDescriptor& Descriptor : Update.UpsertedSceneObjects)
    {
        if (UpsertIds.Contains(Descriptor.SceneObjectId)
            || !AssetIds.Contains(Descriptor.VisualAssetId))
        {
            OutError = TEXT("Geometry Update repeated an object or omitted its Visual Asset descriptor");
            return false;
        }
        UpsertIds.Add(Descriptor.SceneObjectId);
    }
    TSet<FString> DeletedIds;
    for (const FString& SceneObjectId : Update.DeletedSceneObjectIds)
    {
        if (SceneObjectId.IsEmpty() || DeletedIds.Contains(SceneObjectId)
            || UpsertIds.Contains(SceneObjectId) || !SceneObjects.Contains(SceneObjectId))
        {
            OutError = TEXT("Geometry Update deletion was unknown, duplicate, or also upserted");
            return false;
        }
        DeletedIds.Add(SceneObjectId);
    }
    if (!CacheTextureVisualAssets(Update.TextureAssets, Update.Payloads, OutError))
    {
        return false;
    }
    for (const FSh3dMaterialBindingDescriptor& Binding : Update.ChangedMaterialBindings)
    {
        if (!Binding.State.TextureAssetId.IsEmpty()
            && !EnsureTextureVisualAssetResident(Binding.State.TextureAssetId, OutError))
        {
            return false;
        }
    }
    const TSet<FString> AvailableTextureAssetIds = CachedTextureVisualAssetIds();
    if (!MaterialStateStore.ValidateGeometryUpdate(
            Update.ChangedMaterialBindings,
            AvailableTextureAssetIds,
            OutError))
    {
        return false;
    }

    USceneComponent* StagingRoot = CreateLiveStagingRoot();
    TMap<FString, FSh3dSceneObjectRuntime> StagedSceneObjects;
    TMap<FString, FSh3dMaterialBindingRuntime> StagedMaterialBindings;
    const auto DiscardStaging = [this, StagingRoot, &StagedSceneObjects]()
    {
        for (TPair<FString, FSh3dSceneObjectRuntime>& Entry : StagedSceneObjects)
        {
            DestroySceneObject(Entry.Value);
        }
        StagedSceneObjects.Reset();
        if (StagingRoot)
        {
            StagingRoot->DestroyComponent();
        }
    };

    LivePayloadsForMaterial = &Update.Payloads;
    for (const FSh3dVisualAssetDescriptor& Asset : Update.VisualAssets)
    {
        if (!EnsureVisualAsset(Asset, StagingRoot, Update.Payloads, OutError))
        {
            LivePayloadsForMaterial = nullptr;
            DiscardStaging();
            return false;
        }
    }
    for (const FSh3dSceneObjectDescriptor& Descriptor : Update.UpsertedSceneObjects)
    {
        FSh3dSceneObjectRuntime& Runtime = StagedSceneObjects.Add(Descriptor.SceneObjectId);
        if (!CreateSceneObject(Descriptor, StagingRoot, Runtime, OutError))
        {
            LivePayloadsForMaterial = nullptr;
            DiscardStaging();
            return false;
        }
        Runtime.Root->SetVisibility(false, true);
    }
    LivePayloadsForMaterial = nullptr;

    TMap<FString, FSh3dMaterialBindingDescriptor> ChangedMaterialsById;
    for (const FSh3dMaterialBindingDescriptor& Changed : Update.ChangedMaterialBindings)
    {
        ChangedMaterialsById.Add(Changed.MaterialBindingId, Changed);
    }
    for (const FSh3dSceneObjectDescriptor& Descriptor : Update.UpsertedSceneObjects)
    {
        TArray<FSh3dMaterialBindingDescriptor> ObjectBindings;
        MaterialStateStore.FindForSceneObject(Descriptor.SceneObjectId, ObjectBindings);
        for (const TPair<FString, FSh3dMaterialBindingDescriptor>& Changed : ChangedMaterialsById)
        {
            if (Changed.Value.SceneObjectId != Descriptor.SceneObjectId)
            {
                continue;
            }
            const int32 ExistingIndex = ObjectBindings.IndexOfByPredicate(
                [&Changed](const FSh3dMaterialBindingDescriptor& Candidate)
                {
                    return Candidate.MaterialBindingId == Changed.Key;
                });
            if (ExistingIndex == INDEX_NONE)
            {
                ObjectBindings.Add(Changed.Value);
            }
            else
            {
                ObjectBindings[ExistingIndex] = Changed.Value;
            }
        }
        FSh3dSceneObjectRuntime& ObjectRuntime = StagedSceneObjects.FindChecked(
            Descriptor.SceneObjectId);
        const FSh3dVisualAssetRuntime& AssetRuntime = VisualAssetCache.FindChecked(
            Descriptor.VisualAssetId);
        if (ObjectBindings.Num() != AssetRuntime.Sections.Num())
        {
            OutError = TEXT("Geometry Update omitted a Material Binding for an affected object section");
            DiscardStaging();
            return false;
        }
        TSet<uint32> BoundSectionIndices;
        for (const FSh3dMaterialBindingDescriptor& Binding : ObjectBindings)
        {
            if (Binding.SceneObjectId != Descriptor.SceneObjectId
                || !AssetRuntime.Sections.IsValidIndex(static_cast<int32>(Binding.SectionIndex))
                || BoundSectionIndices.Contains(Binding.SectionIndex))
            {
                OutError = TEXT("Geometry Update duplicated or misowned an affected object material section");
                DiscardStaging();
                return false;
            }
            BoundSectionIndices.Add(Binding.SectionIndex);
        }
        for (const FSh3dMaterialBindingDescriptor& Binding : ObjectBindings)
        {
            FSh3dMaterialBindingRuntime& Runtime = StagedMaterialBindings.Add(
                Binding.MaterialBindingId);
            if (!InstallMaterialBinding(Binding, ObjectRuntime, Runtime, OutError))
            {
                DiscardStaging();
                return false;
            }
        }
    }

    // Resolve every attachment while the replacements are still hidden. Once
    // the state-store transaction commits, the remaining swap cannot fail.
    for (TPair<FString, FSh3dSceneObjectRuntime>& Entry : StagedSceneObjects)
    {
        Entry.Value.Root->DetachFromComponent(FDetachmentTransformRules::KeepRelativeTransform);
        if (!Entry.Value.Root->AttachToComponent(
                LiveSceneRoot,
                FAttachmentTransformRules::KeepRelativeTransform))
        {
            OutError = TEXT("Unreal could not attach a staged Geometry Update replacement");
            DiscardStaging();
            return false;
        }
    }

    TArray<FSh3dSceneObjectGeometryReplacement> Replacements;
    Replacements.Reserve(Update.UpsertedSceneObjects.Num());
    for (const FSh3dSceneObjectDescriptor& Descriptor : Update.UpsertedSceneObjects)
    {
        const FSh3dVisualAssetRuntime* Asset = VisualAssetCache.Find(Descriptor.VisualAssetId);
        if (!Asset)
        {
            OutError = TEXT("staged Geometry Update lost its Visual Asset resource");
            DiscardStaging();
            return false;
        }
        FSh3dSceneObjectGeometryReplacement& Replacement = Replacements.AddDefaulted_GetRef();
        Replacement.SceneObject = Descriptor;
        Replacement.GeometryRevision = Asset->GeometryRevision;
        Replacement.StaticMeshResourceBuilds = Asset->StaticMeshResourceBuilds;
        Replacement.MaterialResourceBuilds = Asset->MaterialResourceBuilds;
        Replacement.RayTracingGeometryBuilds = Asset->RayTracingGeometryBuilds;
    }
    if (!SceneObjectStateStore.ApplyGeometryUpdate(
            Update.GeometrySequence,
            Replacements,
            Update.DeletedSceneObjectIds,
            OutError,
            Update.ReplacementSceneObjectGroups.IsSet() ? &Update.ReplacementSceneObjectGroups.GetValue() : nullptr,
            Update.Interaction.IsSet() ? &Update.Interaction.GetValue() : nullptr))
    {
        DiscardStaging();
        return false;
    }
    const bool bMaterialStateCommitted = MaterialStateStore.ApplyGeometryUpdate(
        Update.ChangedMaterialBindings,
        AvailableTextureAssetIds,
        Update.DeletedSceneObjectIds,
        OutError);
    ensureAlwaysMsgf(
        bMaterialStateCommitted,
        TEXT("prevalidated Geometry Update material state failed to commit: %s"),
        *OutError);

    const int32 PreviousSceneObjectCount = SceneObjects.Num();
    int32 ReplacedExistingCount = 0;
    for (const FString& SceneObjectId : UpsertIds)
    {
        if (FSh3dSceneObjectRuntime* Previous = SceneObjects.Find(SceneObjectId))
        {
            ++ReplacedExistingCount;
            Previous->Root->SetVisibility(false, true);
            DestroySceneObject(*Previous);
            SceneObjects.Remove(SceneObjectId);
        }
    }
    for (const FString& SceneObjectId : Update.DeletedSceneObjectIds)
    {
        FSh3dSceneObjectRuntime& Previous = SceneObjects.FindChecked(SceneObjectId);
        Previous.Root->SetVisibility(false, true);
        DestroySceneObject(Previous);
        SceneObjects.Remove(SceneObjectId);
    }
    for (auto Iterator = MaterialBindings.CreateIterator(); Iterator; ++Iterator)
    {
        if (UpsertIds.Contains(Iterator.Value().Descriptor.SceneObjectId)
            || DeletedIds.Contains(Iterator.Value().Descriptor.SceneObjectId))
        {
            Iterator.RemoveCurrent();
        }
    }
    for (TPair<FString, FSh3dSceneObjectRuntime>& Entry : StagedSceneObjects)
    {
        SceneObjects.Add(Entry.Key, MoveTemp(Entry.Value));
    }
    StagedSceneObjects.Reset();
    for (TPair<FString, FSh3dMaterialBindingRuntime>& Entry : StagedMaterialBindings)
    {
        MaterialBindings.Add(Entry.Key, MoveTemp(Entry.Value));
    }
    StagedMaterialBindings.Reset();
    StagingRoot->DestroyComponent();

    for (const FString& SceneObjectId : UpsertIds)
    {
        FSh3dSceneObjectRuntimeState State;
        FSh3dSceneObjectRuntime& Runtime = SceneObjects.FindChecked(SceneObjectId);
        if (SceneObjectStateStore.Find(SceneObjectId, State))
        {
            ApplySceneObjectPresentation(Runtime, State, true);
        }
    }

    RefreshGeometryTotals();
    if (Update.ReplacementSceneObjectGroups.IsSet())
    {
        const auto& Groups = Update.ReplacementSceneObjectGroups.GetValue();
        SceneObjectGroupCount = Groups.Num();
        SceneObjectGroupIds.Reset(Groups.Num());
        for (const auto& Group : Groups) { SceneObjectGroupIds.Add(Group.SceneObjectId); }
    }
    if (Update.Interaction.IsSet())
    {
        ActiveInteraction = Update.Interaction.GetValue();
        for (auto& Entry : SceneObjects)
        {
            FSh3dSceneObjectRuntimeState State;
            if (SceneObjectStateStore.Find(Entry.Key, State))
            {
                ApplySceneObjectPresentation(Entry.Value, State, false);
            }
        }
    }
    ActivePublication = Update.Publication;
    LastGeometryUpdateSequence = Update.GeometrySequence;
    LoadedSceneSequence = Update.Publication.ModelGeneration <= static_cast<uint64>(MAX_int64)
        ? static_cast<int64>(Update.Publication.ModelGeneration)
        : MAX_int64;
    ++GeometryUpdateCount;
    LastGeometryUpsertCount = Update.UpsertedSceneObjects.Num();
    LastGeometryDeleteCount = Update.DeletedSceneObjectIds.Num();
    LastRebuiltSceneObjectCount = Update.UpsertedSceneObjects.Num();
    LastRetainedSceneObjectCount = PreviousSceneObjectCount
        - ReplacedExistingCount
        - Update.DeletedSceneObjectIds.Num();
    LastRebuiltGroupCount = 0;
    LastRetainedGroupCount = MeshGroups.Num();
    EnforceAssetCacheBudget();
    StatusText = FString::Printf(
        TEXT("Geometry Update replaced %d, deleted %d, and retained %d Scene Objects"),
        LastGeometryUpsertCount,
        LastGeometryDeleteCount,
        LastRetainedSceneObjectCount);
    PublishRendererStatus();
    PendingLiveAckGeneration = Update.Publication.ModelGeneration;
    PendingLiveAckReplyTo = Update.MessageSequence;
    PendingLiveAckSha256 = Update.Publication.PublicationSha256;
    PendingLiveAckFrames = 1;
    return true;
}

bool ASh3dSceneActor::ApplyLiveMaterialStateUpdate(
    const FSh3dMaterialStateUpdate& Update,
    FString& OutError)
{
    if (Update.SceneFormatVersion != ActiveSceneFormatVersion)
    {
        OutError = TEXT("Material State Update did not match the accepted scene format");
        return false;
    }
    if (Update.Publication == ActivePublication)
    {
        PendingLiveAckGeneration = ActivePublication.ModelGeneration;
        PendingLiveAckReplyTo = Update.MessageSequence;
        PendingLiveAckSha256 = ActivePublication.PublicationSha256;
        PendingLiveAckFrames = 1;
        return true;
    }
    if (!(Update.BasePublication == ActivePublication))
    {
        OutError = TEXT("Material State Update base publication is unavailable");
        return false;
    }
    if (Update.Publication.ModelGeneration == ActivePublication.ModelGeneration)
    {
        OutError = TEXT("Material State Update publication digest conflicted with the active generation");
        return false;
    }
    if (Update.Publication.ModelGeneration < ActivePublication.ModelGeneration
        || Update.MaterialSequence < LastMaterialStateSequence)
    {
        OutError = TEXT("Material State Update was stale");
        return false;
    }
    if (Update.MaterialSequence == 0 || Update.MaterialSequence == LastMaterialStateSequence)
    {
        OutError = TEXT("material changed within one Material State Update sequence");
        return false;
    }
    for (const FSh3dMaterialBindingDescriptor& Changed : Update.ChangedMaterialBindings)
    {
        if (!Changed.State.TextureAssetId.IsEmpty()
            && !EnsureTextureVisualAssetResident(Changed.State.TextureAssetId, OutError))
        {
            return false;
        }
    }
    TSet<FString> ChangedIds;
    for (const FSh3dMaterialBindingDescriptor& Changed : Update.ChangedMaterialBindings)
    {
        const FSh3dMaterialBindingRuntime* Runtime = MaterialBindings.Find(
            Changed.MaterialBindingId);
        if (!Runtime || !Runtime->Material || !Runtime->Component
            || ChangedIds.Contains(Changed.MaterialBindingId)
            || Runtime->Descriptor.SceneObjectId != Changed.SceneObjectId
            || Runtime->Descriptor.SectionIndex != Changed.SectionIndex
            || !(Runtime->Descriptor.Family == Changed.Family)
            || (!Changed.State.TextureAssetId.IsEmpty()
                && !TextureVisualAssetCache.Contains(Changed.State.TextureAssetId)))
        {
            OutError = TEXT("Material State Update referenced an unavailable binding, slot, family, or cached texture");
            return false;
        }
        ChangedIds.Add(Changed.MaterialBindingId);
    }

    const uint64 StaticBuildsBefore = StaticMeshResourceBuildCount;
    const uint64 MaterialBuildsBefore = MaterialResourceBuildCount;
    const uint64 RayTracingBuildsBefore = RayTracingGeometryBuildCount;
    if (!MaterialStateStore.ApplyStateUpdate(
            Update.MaterialSequence,
            Update.ChangedMaterialBindings,
            CachedTextureVisualAssetIds(),
            OutError))
    {
        return false;
    }
    for (const FSh3dMaterialBindingDescriptor& Changed : Update.ChangedMaterialBindings)
    {
        FSh3dMaterialBindingRuntime& Runtime = MaterialBindings.FindChecked(
            Changed.MaterialBindingId);
        ApplyMaterialState(*Runtime.Material, Changed.State);
        if (Runtime.WallLightingMaterial)
        {
            ApplyMaterialState(*Runtime.WallLightingMaterial, Changed.State);
        }
        Runtime.Descriptor = Changed;
        ApplyEnvironmentMaterialOverrides(Runtime);
        ApplyEnvironmentDrawingMode(Runtime);
    }
    if (StaticMeshResourceBuildCount != StaticBuildsBefore
        || MaterialResourceBuildCount != MaterialBuildsBefore
        || RayTracingGeometryBuildCount != RayTracingBuildsBefore)
    {
        OutError = TEXT("Material State Update unexpectedly rebuilt render resources");
        return false;
    }

    ActivePublication = Update.Publication;
    LastMaterialStateSequence = Update.MaterialSequence;
    LoadedSceneSequence = Update.Publication.ModelGeneration <= static_cast<uint64>(MAX_int64)
        ? static_cast<int64>(Update.Publication.ModelGeneration)
        : MAX_int64;
    ++MaterialStateUpdateCount;
    LastMaterialStateBindingCount = Update.ChangedMaterialBindings.Num();
    LastRebuiltSceneObjectCount = 0;
    LastRetainedSceneObjectCount = SceneObjects.Num();
    LastRebuiltGroupCount = 0;
    LastRetainedGroupCount = MeshGroups.Num();
    EnforceAssetCacheBudget();
    StatusText = FString::Printf(
        TEXT("Updated %d material bindings without rebuilding render resources"),
        LastMaterialStateBindingCount);
    PublishRendererStatus();
    PendingLiveAckGeneration = Update.Publication.ModelGeneration;
    PendingLiveAckReplyTo = Update.MessageSequence;
    PendingLiveAckSha256 = Update.Publication.PublicationSha256;
    PendingLiveAckFrames = 1;
    return true;
}

bool ASh3dSceneActor::ApplyLiveLightStateUpdate(
    const FSh3dLightStateUpdate& Update,
    FString& OutError)
{
    if (Update.Publication == ActivePublication)
    {
        PendingLiveAckGeneration = ActivePublication.ModelGeneration;
        PendingLiveAckReplyTo = Update.MessageSequence;
        PendingLiveAckSha256 = ActivePublication.PublicationSha256;
        PendingLiveAckFrames = 1;
        return true;
    }
    if (!(Update.BasePublication == ActivePublication))
    {
        OutError = TEXT("Light State Update base publication is unavailable");
        return false;
    }
    if (Update.Publication.ModelGeneration == ActivePublication.ModelGeneration)
    {
        OutError = TEXT("Light State Update publication digest conflicted with the active generation");
        return false;
    }
    if (Update.Publication.ModelGeneration < ActivePublication.ModelGeneration
        || Update.LightSequence < LastLightStateSequence)
    {
        OutError = TEXT("Light State Update was stale");
        return false;
    }
    if (Update.LightSequence == 0 || Update.LightSequence == LastLightStateSequence)
    {
        OutError = TEXT("light changed within one Light State Update sequence");
        return false;
    }

    TMap<FString, FSh3dLightRuntime> Staged;
    bool bAmbientChanged = false;
    const auto DiscardStaged = [&Staged]()
    {
        for (TPair<FString, FSh3dLightRuntime>& Entry : Staged)
        {
            if (Entry.Value.Component)
            {
                Entry.Value.Component->DestroyComponent();
            }
        }
        Staged.Reset();
    };
    for (const FSh3dLightDescriptor& Descriptor : Update.UpsertedLights)
    {
        const FSh3dLightRuntime* Existing = StableLights.Find(Descriptor.LightId);
        bAmbientChanged |= Descriptor.Kind == ESh3dLightKind::Ambient
            || (Existing && Existing->Descriptor.Kind == ESh3dLightKind::Ambient);
        if (!Existing || Existing->Descriptor.Kind != Descriptor.Kind)
        {
            FSh3dLightRuntime& Runtime = Staged.Add(Descriptor.LightId);
            if (!CreateLiveLight(Descriptor, Runtime, false, OutError))
            {
                DiscardStaged();
                return false;
            }
        }
    }
    if (!LightStateStore.ApplyStableUpdate(
            Update.LightSequence,
            Update.UpsertedLights,
            Update.DeletedLightIds,
            Update.RetainedLightIds,
            OutError))
    {
        DiscardStaged();
        return false;
    }

    const uint64 StaticMeshBuildsBefore = StaticMeshResourceBuildCount;
    const uint64 MaterialBuildsBefore = MaterialResourceBuildCount;
    const uint64 RayTracingBuildsBefore = RayTracingGeometryBuildCount;
    const uint64 EnvironmentBuildsBefore = StaticEnvironmentResourceBuildCount;
    LastCreatedLightCount = 0;
    LastUpdatedLightCount = 0;
    LastDeletedLightCount = 0;
    LastChangedLightIds.Reset();
    LastRetainedLightIds = Update.RetainedLightIds;
    LastCreatedLightIds.Reset();
    LastUpdatedLightIds.Reset();
    LastDeletedLightIds.Reset();
    for (const FString& LightId : Update.DeletedLightIds)
    {
        FSh3dLightRuntime Runtime;
        if (StableLights.RemoveAndCopyValue(LightId, Runtime))
        {
            bAmbientChanged |= Runtime.Descriptor.Kind == ESh3dLightKind::Ambient;
            if (Runtime.Component)
            {
                LightComponents.Remove(Runtime.Component);
                Runtime.Component->DestroyComponent();
            }
            ++LastDeletedLightCount;
            LastDeletedLightIds.Add(LightId);
            LastChangedLightIds.Add(LightId);
        }
    }
    for (const FSh3dLightDescriptor& Descriptor : Update.UpsertedLights)
    {
        if (FSh3dLightRuntime* Replacement = Staged.Find(Descriptor.LightId))
        {
            if (FSh3dLightRuntime* Previous = StableLights.Find(Descriptor.LightId))
            {
                if (Previous->Component)
                {
                    LightComponents.Remove(Previous->Component);
                    Previous->Component->DestroyComponent();
                }
                ++LastUpdatedLightCount;
                LastUpdatedLightIds.Add(Descriptor.LightId);
            }
            else
            {
                ++LastCreatedLightCount;
                LastCreatedLightIds.Add(Descriptor.LightId);
            }
            FSh3dLightRuntime Runtime = MoveTemp(*Replacement);
            if (Runtime.Component)
            {
                LightComponents.Add(Runtime.Component);
                Runtime.Component->SetVisibility(Runtime.Descriptor.bVisible);
            }
            StableLights.Add(Descriptor.LightId, MoveTemp(Runtime));
        }
        else if (FSh3dLightRuntime* Runtime = StableLights.Find(Descriptor.LightId))
        {
            Runtime->Descriptor = Descriptor;
            ApplyLiveLightParameters(*Runtime);
            ++LastUpdatedLightCount;
            LastUpdatedLightIds.Add(Descriptor.LightId);
        }
        LastChangedLightIds.Add(Descriptor.LightId);
    }
    Staged.Reset();
    if (bAmbientChanged)
    {
        RefreshAmbientLighting();
    }
    if (StaticMeshResourceBuildCount != StaticMeshBuildsBefore
        || MaterialResourceBuildCount != MaterialBuildsBefore
        || RayTracingGeometryBuildCount != RayTracingBuildsBefore
        || StaticEnvironmentResourceBuildCount != EnvironmentBuildsBefore)
    {
        OutError = TEXT("Light State Update unexpectedly rebuilt unrelated resources");
        return false;
    }

    LightCount = StableLights.Num();
    ActivePublication = Update.Publication;
    LastLightStateSequence = Update.LightSequence;
    LoadedSceneSequence = Update.Publication.ModelGeneration <= static_cast<uint64>(MAX_int64)
        ? static_cast<int64>(Update.Publication.ModelGeneration)
        : MAX_int64;
    ++LightStateUpdateCount;
    LastChangedLightCount = Update.UpsertedLights.Num() + Update.DeletedLightIds.Num();
    LastRetainedLightCount = Update.RetainedLightIds.Num();
    StatusText = FString::Printf(
        TEXT("Light State Update changed %d and retained %d stable lights"),
        LastChangedLightCount,
        LastRetainedLightCount);
    PublishRendererStatus();
    PendingLiveAckGeneration = Update.Publication.ModelGeneration;
    PendingLiveAckReplyTo = Update.MessageSequence;
    PendingLiveAckSha256 = Update.Publication.PublicationSha256;
    PendingLiveAckFrames = 1;
    return true;
}

bool ASh3dSceneActor::ApplyLiveEnvironmentStateUpdate(
    const FSh3dEnvironmentStateUpdate& Update,
    FString& OutError)
{
    if (Update.Publication == ActivePublication)
    {
        PendingLiveAckGeneration = ActivePublication.ModelGeneration;
        PendingLiveAckReplyTo = Update.MessageSequence;
        PendingLiveAckSha256 = ActivePublication.PublicationSha256;
        PendingLiveAckFrames = 1;
        return true;
    }
    if (!(Update.BasePublication == ActivePublication))
    {
        OutError = TEXT("Environment State Update base publication is unavailable");
        return false;
    }
    if (Update.Publication.ModelGeneration == ActivePublication.ModelGeneration)
    {
        OutError = TEXT("Environment State Update publication digest conflicted with the active generation");
        return false;
    }
    if (Update.Publication.ModelGeneration < ActivePublication.ModelGeneration
        || Update.EnvironmentSequence < LastEnvironmentStateSequence)
    {
        OutError = TEXT("Environment State Update was stale");
        return false;
    }
    if (Update.EnvironmentSequence == 0
        || Update.EnvironmentSequence == LastEnvironmentStateSequence)
    {
        OutError = TEXT("environment changed within one Environment State Update sequence");
        return false;
    }
    const uint64 StaticMeshBuildsBefore = StaticMeshResourceBuildCount;
    const uint64 MaterialBuildsBefore = MaterialResourceBuildCount;
    const uint64 RayTracingBuildsBefore = RayTracingGeometryBuildCount;
    const uint64 EnvironmentBuildsBefore = StaticEnvironmentResourceBuildCount;
    const bool bWallsChanged = Update.ChangedResources.Contains(
        ESh3dEnvironmentResource::Walls);
    const bool bDrawingModeChanged = Update.ChangedResources.Contains(
        ESh3dEnvironmentResource::DrawingMode);
    TMap<FString, TObjectPtr<UMaterialInstanceDynamic>> StagedWallMaterials;
    TMap<FString, bool> StagedWallOverrides;
    if (bWallsChanged || bDrawingModeChanged)
    {
        if (!DrawingModeWireframeMaterial)
        {
            DrawingModeWireframeMaterial = LoadObject<UMaterialInterface>(
                nullptr,
                *Sh3dEnvironmentRuntime::DrawingModeMaterialPath());
        }
        if (!DrawingModeWireframeMaterial)
        {
            OutError = TEXT("precompiled drawing-mode wireframe material was unavailable");
            return false;
        }
    }
    if (bWallsChanged)
    {
        for (const TPair<FString, FSh3dMaterialBindingRuntime>& Entry : MaterialBindings)
        {
            const FSh3dMaterialBindingRuntime& Runtime = Entry.Value;
            if (!Runtime.Material
                || !Runtime.Component
                || !Runtime.Descriptor.SceneObjectId.StartsWith(TEXT("architecture:wall:")))
            {
                continue;
            }
            const FSh3dMaterialShaderFamily EffectiveFamily =
                Sh3dEnvironmentRuntime::WallFamily(
                    Runtime.Descriptor.Family,
                    Update.Environment);
            const bool bNeedsOverride = !(EffectiveFamily == Runtime.Descriptor.Family);
            if (bNeedsOverride == Runtime.bEnvironmentFamilyOverride)
            {
                continue;
            }
            UMaterialInterface* Parent = LoadObject<UMaterialInterface>(
                nullptr,
                *MaterialFamilyAssetPath(EffectiveFamily));
            UMaterialInstanceDynamic* Replacement = Parent
                ? UMaterialInstanceDynamic::Create(Parent, this)
                : nullptr;
            if (!Replacement)
            {
                OutError = TEXT("precompiled wall environment family was unavailable");
                return false;
            }
            ApplyMaterialState(*Replacement, Runtime.Descriptor.State);
            Sh3dEnvironmentRuntime::ApplyWallParameters(*Replacement, Update.Environment);
            StagedWallMaterials.Add(Entry.Key, Replacement);
            StagedWallOverrides.Add(Entry.Key, bNeedsOverride);
        }
    }
    if (!EnvironmentStateStore.ApplyUpdate(
            Update.EnvironmentSequence,
            Update.Environment,
            Update.ChangedResources,
            Update.RetainedResources,
            OutError))
    {
        return false;
    }
    for (const TPair<FString, TObjectPtr<UMaterialInstanceDynamic>>& Entry : StagedWallMaterials)
    {
        FSh3dMaterialBindingRuntime& Runtime = MaterialBindings.FindChecked(Entry.Key);
        Runtime.Material = Entry.Value;
        Runtime.bEnvironmentFamilyOverride = StagedWallOverrides.FindChecked(Entry.Key);
        Runtime.Component->SetMaterial(Runtime.MaterialSlot, Runtime.Material);
        ++MaterialResourceBuildCount;
        ++EnvironmentWallMaterialBuildCount;
    }
    ApplyEnvironmentResources(Update.Environment, Update.ChangedResources);
    if (StaticMeshResourceBuildCount != StaticMeshBuildsBefore
        || (!bWallsChanged && MaterialResourceBuildCount != MaterialBuildsBefore)
        || RayTracingGeometryBuildCount != RayTracingBuildsBefore
        || StaticEnvironmentResourceBuildCount != EnvironmentBuildsBefore)
    {
        OutError = TEXT("Environment State Update unexpectedly rebuilt unrelated resources");
        return false;
    }

    const auto ResourceName = [](ESh3dEnvironmentResource Resource)
    {
        switch (Resource)
        {
        case ESh3dEnvironmentResource::Ground:
            return FString(TEXT("ground"));
        case ESh3dEnvironmentResource::Sky:
            return FString(TEXT("sky"));
        case ESh3dEnvironmentResource::AmbientLighting:
            return FString(TEXT("ambient_lighting"));
        case ESh3dEnvironmentResource::Walls:
            return FString(TEXT("walls"));
        default:
            return FString(TEXT("drawing_mode"));
        }
    };
    LastChangedEnvironmentResources.Reset(Update.ChangedResources.Num());
    for (ESh3dEnvironmentResource Resource : Update.ChangedResources)
    {
        LastChangedEnvironmentResources.Add(ResourceName(Resource));
    }
    LastRetainedEnvironmentResources.Reset(Update.RetainedResources.Num());
    for (ESh3dEnvironmentResource Resource : Update.RetainedResources)
    {
        LastRetainedEnvironmentResources.Add(ResourceName(Resource));
    }
    ActivePublication = Update.Publication;
    LastEnvironmentStateSequence = Update.EnvironmentSequence;
    LoadedSceneSequence = Update.Publication.ModelGeneration <= static_cast<uint64>(MAX_int64)
        ? static_cast<int64>(Update.Publication.ModelGeneration)
        : MAX_int64;
    ++EnvironmentStateUpdateCount;
    LastChangedEnvironmentResourceCount = Update.ChangedResources.Num();
    LastRetainedEnvironmentResourceCount = Update.RetainedResources.Num();
    StatusText = FString::Printf(
        TEXT("Environment State Update changed %d and retained %d scoped resources"),
        LastChangedEnvironmentResourceCount,
        LastRetainedEnvironmentResourceCount);
    PublishRendererStatus();
    PendingLiveAckGeneration = Update.Publication.ModelGeneration;
    PendingLiveAckReplyTo = Update.MessageSequence;
    PendingLiveAckSha256 = Update.Publication.PublicationSha256;
    PendingLiveAckFrames = 1;
    return true;
}

bool ASh3dSceneActor::ApplyLiveCameraState(const FSh3dCameraStateUpdate& Update)
{
    ASh3dViewerPlayerController* Controller =
        Cast<ASh3dViewerPlayerController>(GetWorld()->GetFirstPlayerController());
    if (!Controller || !Controller->ApplyAuthoritativeCamera(Update))
    {
        return false;
    }
    LastLiveSunState = Update.Sun;
    ApplyCameraSunState(LastLiveSunState);
    LastLiveCameraSequence = Update.CameraSequence;
    LastLiveCameraModelGeneration = Update.ModelGeneration;
    LastCameraTimeEpochMillis = Update.TimeEpochMillis;
    LoadedCameraSequence = Update.CameraSequence <= static_cast<uint64>(MAX_int64)
        ? static_cast<int64>(Update.CameraSequence)
        : MAX_int64;
    PublishRendererStatus();
    return true;
}

void ASh3dSceneActor::ApplyCameraSunState(const TOptional<FSh3dCameraSunState>& Sun)
{
    if (SkySystem && SkySystem->IsEnabled())
    {
        if (bCinematicPresentation && Sun.IsSet()) SkySystem->SetCaptureSun(Sun->Direction);
        return;
    }
    if (!Sun.IsSet() || !AtmosphericSun)
    {
        return;
    }
    const FVector DirectionToSun = Sun->Direction.GetSafeNormal();
    bool bLightingChanged = !bHasSunState
        || !DirectionToSun.Equals(LastSunDirection, 0.001f)
        || Sun->bDaylight != bLastDaylight;
    const float Maximum = FMath::Max3(
        Sun->ColorLinear.R,
        Sun->ColorLinear.G,
        Sun->ColorLinear.B);
    const FLinearColor Normalized = Maximum > UE_SMALL_NUMBER
        ? FLinearColor(
            Sun->ColorLinear.R / Maximum,
            Sun->ColorLinear.G / Maximum,
            Sun->ColorLinear.B / Maximum)
        : FLinearColor::White;
    bLightingChanged = bLightingChanged
        || !bHasSunState
        || !Normalized.Equals(LastSunColor, 0.001f);
    LastSunDirection = DirectionToSun;
    LastSunColor = Normalized;
    bLastDaylight = Sun->bDaylight;
    bHasSunState = true;
    if (bLightingChanged)
    {
        Sh3dEnvironmentRuntime::ApplySunParameters(
            *AtmosphericSun,
            EnvironmentSkyLight,
            *Sun,
            bPhysicalDaylight,
            bLinearSunColorTrial);
    }
}

void ASh3dSceneActor::PublishRendererStatus()
{
    if (SessionDirectory.IsEmpty() || !StatusPublisher.IsValid())
    {
        return;
    }
    const bool bReady = LoadedSceneSequence >= 0 && LoadedCameraSequence >= 0;
    TSharedRef<FJsonObject> Root = MakeShared<FJsonObject>();
    Root->SetNumberField(TEXT("protocol_version"), 3);
    Root->SetStringField(TEXT("renderer"), TEXT("unreal-engine"));
    Root->SetBoolField(TEXT("ready"), bReady);
    Root->SetStringField(TEXT("engine_version"), FString::Printf(TEXT("Unreal Engine %s"), *FEngineVersion::Current().ToString()));
    Root->SetStringField(TEXT("rhi"), GDynamicRHI ? GDynamicRHI->GetName() : TEXT("Unknown RHI"));
    Root->SetBoolField(TEXT("hardware_ray_tracing"), IsRayTracingEnabled());
    Root->SetBoolField(
        TEXT("lumen_global_illumination"),
        ConsoleVariableEnabled(TEXT("r.DynamicGlobalIlluminationMethod"))
            && ConsoleVariableEnabled(TEXT("r.Lumen.DiffuseIndirect.Allow")));
    Root->SetBoolField(
        TEXT("lumen_reflections"),
        ConsoleVariableEnabled(TEXT("r.ReflectionMethod"))
            && ConsoleVariableEnabled(TEXT("r.Lumen.Reflections.Allow")));
    Root->SetBoolField(TEXT("nanite"), IsNaniteEnvironmentActive());
    Root->SetBoolField(TEXT("lumen_hit_lighting"), IsLumenHitLightingActive());
    Root->SetBoolField(TEXT("nanite_terrain"), bTerrainNaniteActive);
    Root->SetBoolField(TEXT("nanite_explicit_vegetation"), bExplicitVegetationNaniteActive);
    Root->SetNumberField(TEXT("explicit_vegetation_requested_count"), ExplicitVegetationRequestedCount);
    Root->SetNumberField(TEXT("explicit_vegetation_instance_count"), ExplicitVegetationInstanceCount);
    Root->SetNumberField(TEXT("explicit_vegetation_missing_asset_count"), ExplicitVegetationMissingAssetCount);
    Root->SetBoolField(TEXT("nanite_rocks"), bRockNaniteActive);
    Root->SetBoolField(TEXT("nanite_canopies"), bCanopyNaniteActive);
    Root->SetBoolField(TEXT("virtual_shadow_maps"), ConsoleVariableEnabled(TEXT("r.Shadow.Virtual.Enable")));
    Root->SetBoolField(TEXT("ray_traced_shadows"), ConsoleVariableEnabled(TEXT("r.RayTracing.Shadows")));
    Root->SetBoolField(TEXT("runtime_lumen_cards_enabled"), bRuntimeLumenCardsEnabled);
    Root->SetStringField(TEXT("runtime_lumen_card_generation"), !bRuntimeLumenCardsEnabled
        ? TEXT("disabled") : bUseBoundsRuntimeLumenCards ? TEXT("bounds") : TEXT("surface_patches"));
    Root->SetNumberField(TEXT("runtime_lumen_card_builds"), RuntimeLumenCardBuildCount);
    Root->SetNumberField(TEXT("runtime_lumen_card_count"), RuntimeLumenCardCount);
    Root->SetNumberField(TEXT("runtime_lumen_card_failures"), RuntimeLumenCardFailureCount);
    Root->SetNumberField(TEXT("imported_triangle_winding_corrections"), ImportedTriangleWindingCorrectionCount);
    Root->SetNumberField(TEXT("runtime_lumen_geometry_patch_count"), RuntimeLumenGeometryPatchCount);
    Root->SetNumberField(TEXT("runtime_lumen_budget_limited_meshes"), RuntimeLumenBudgetLimitedMeshCount);
    // Build counters describe input data. These counts inspect current component
    // and proxy eligibility; neither count proves that GPU atlas pages exist.
    uint64 OpaquePrimitives = 0;
    uint64 IndirectPrimitives = 0;
    uint64 CardPrimitives = 0;
    uint64 EligiblePrimitives = 0;
    uint64 ProxyPrimitives = 0;
    uint64 CardProxies = 0;
    uint64 VisibleProxies = 0;
    uint64 EligibleProxies = 0;
    TSet<const UStaticMeshComponent*> InspectedComponents;
    TArray<TSharedPtr<FJsonValue>> IneligiblePrimitives;
    auto InspectLightingPrimitive = [&](const FString& ObjectId, const UStaticMeshComponent* Component)
    {
        if (!Component || InspectedComponents.Contains(Component)) { return; }
        InspectedComponents.Add(Component);
        const auto Eligibility = Sh3dRuntimeLumenCards::InspectComponent(*Component);
        if (!Eligibility.bOpaqueOrMasked) { return; }
        ++OpaquePrimitives;
        // Camera-only wall copies and plan traces intentionally do not contribute.
        if (!Eligibility.bAffectsDynamicIndirectLighting) { return; }
        ++IndirectPrimitives;
        CardPrimitives += Eligibility.bHasCards ? 1 : 0;
        EligiblePrimitives += Eligibility.HasHardwareLumenInputs() ? 1 : 0;
        ProxyPrimitives += Eligibility.bHasSceneProxy ? 1 : 0;
        CardProxies += Eligibility.bProxyHasCards ? 1 : 0;
        VisibleProxies += Eligibility.bProxyVisibleInLumenScene ? 1 : 0;
        const bool bEligibleProxy = Eligibility.HasHardwareLumenInputs()
            && Eligibility.bHasSceneProxy && Eligibility.bProxyHasCards
            && Eligibility.bProxyVisibleInLumenScene;
        EligibleProxies += bEligibleProxy ? 1 : 0;
        if (!bEligibleProxy)
        {
            TSharedRef<FJsonObject> Primitive = MakeShared<FJsonObject>();
            Primitive->SetStringField(TEXT("scene_object_id"), ObjectId);
            Primitive->SetBoolField(TEXT("has_cards"), Eligibility.bHasCards);
            Primitive->SetBoolField(TEXT("supports_ray_tracing"), Eligibility.bMeshSupportsRayTracing);
            Primitive->SetBoolField(TEXT("visible_in_ray_tracing"), Eligibility.bVisibleInRayTracing);
            Primitive->SetBoolField(TEXT("drawn_or_hidden_indirect"), Eligibility.bDrawnOrAffectsIndirectWhileHidden);
            Primitive->SetBoolField(TEXT("passes_size_threshold"), Eligibility.bPassesLumenSizeThreshold);
            Primitive->SetBoolField(TEXT("has_proxy"), Eligibility.bHasSceneProxy);
            Primitive->SetBoolField(TEXT("proxy_has_cards"), Eligibility.bProxyHasCards);
            Primitive->SetBoolField(TEXT("proxy_visible_in_lumen_scene"), Eligibility.bProxyVisibleInLumenScene);
            IneligiblePrimitives.Add(MakeShared<FJsonValueObject>(Primitive));
        }
    };
    for (const auto& Entry : SceneObjects)
    {
        for (const UStaticMeshComponent* Component : Entry.Value.Components)
        {
            InspectLightingPrimitive(Entry.Key, Component);
        }
        for (const UStaticMeshComponent* Component : Entry.Value.WallLightingComponents)
        {
            InspectLightingPrimitive(Entry.Key, Component);
        }
    }
    for (const auto& Entry : MeshGroups)
    {
        for (const UActorComponent* Component : Entry.Value.Components)
        {
            InspectLightingPrimitive(Entry.Key, Cast<UStaticMeshComponent>(Component));
        }
    }
    Root->SetNumberField(TEXT("lumen_opaque_primitive_count"), OpaquePrimitives);
    Root->SetNumberField(TEXT("lumen_indirect_primitive_count"), IndirectPrimitives);
    Root->SetNumberField(TEXT("lumen_card_primitive_count"), CardPrimitives);
    Root->SetNumberField(TEXT("lumen_eligible_primitive_count"), EligiblePrimitives);
    Root->SetNumberField(TEXT("lumen_proxy_primitive_count"), ProxyPrimitives);
    Root->SetNumberField(TEXT("lumen_card_proxy_count"), CardProxies);
    Root->SetNumberField(TEXT("lumen_visible_proxy_count"), VisibleProxies);
    Root->SetNumberField(TEXT("lumen_eligible_proxy_count"), EligibleProxies);
    Root->SetArrayField(TEXT("lumen_ineligible_primitives"), MoveTemp(IneligiblePrimitives));
    Root->SetBoolField(TEXT("megalights"), IsMegaLightsActive());
    Root->SetBoolField(TEXT("volumetric_fog"), ConsoleVariableEnabled(TEXT("r.VolumetricFog")));
    Root->SetBoolField(TEXT("volumetric_clouds"), ConsoleVariableEnabled(TEXT("r.VolumetricCloud")));
    Root->SetBoolField(TEXT("contact_shadows"), ConsoleVariableEnabled(TEXT("r.ContactShadows")));
    Root->SetBoolField(TEXT("point_light_shadows"), bPointLightShadowsEnabled);
    Root->SetBoolField(TEXT("environment_shadows"), bEnvironmentShadowsEnabled);
    if (IConsoleVariable* Variable =
            IConsoleManager::Get().FindConsoleVariable(TEXT("r.AntiAliasingMethod")))
    {
        Root->SetNumberField(TEXT("anti_aliasing_method"), Variable->GetInt());
    }
    if (IConsoleVariable* Variable = IConsoleManager::Get().FindConsoleVariable(
            TEXT("r.Lumen.ScreenProbeGather.DownsampleFactor")))
    {
        Root->SetNumberField(TEXT("screen_probe_downsample_factor"), Variable->GetInt());
    }
    Root->SetNumberField(TEXT("section_count"), SectionCount);
    Root->SetNumberField(TEXT("triangle_count"), TriangleCount);
    Root->SetNumberField(TEXT("scene_sequence"), LoadedSceneSequence < 0 ? 0 : LoadedSceneSequence);
    Root->SetNumberField(TEXT("camera_sequence"), LoadedCameraSequence < 0 ? 0 : LoadedCameraSequence);
    Root->SetStringField(
        TEXT("live_camera_sequence"),
        FString::Printf(TEXT("%016llx"), static_cast<unsigned long long>(LastLiveCameraSequence)));
    Root->SetStringField(
        TEXT("live_camera_model_generation"),
        FString::Printf(TEXT("%016llx"), static_cast<unsigned long long>(LastLiveCameraModelGeneration)));
    Root->SetNumberField(TEXT("camera_time_epoch_millis"), static_cast<double>(LastCameraTimeEpochMillis));
    Root->SetStringField(
        TEXT("camera_feedback_mode"),
        IsEmbeddedCameraAuthority()
            ? TEXT("embedded_host_authoritative")
            : TEXT("standalone_diagnostic"));
    const FSh3dLiveConnectionSnapshot Connection = LiveBridge
        ? LiveBridge->GetConnectionSnapshot()
        : FSh3dLiveConnectionSnapshot();
    const TCHAR* ConnectionState = TEXT("stopped");
    switch (Connection.State)
    {
        case ESh3dLiveConnectionState::Connecting:
            ConnectionState = TEXT("connecting");
            break;
        case ESh3dLiveConnectionState::Connected:
            ConnectionState = TEXT("connected");
            break;
        case ESh3dLiveConnectionState::Negotiated:
            ConnectionState = TEXT("negotiated");
            break;
        case ESh3dLiveConnectionState::Stopped:
        default:
            break;
    }
    TCHAR ConnectionError[512] = {};
    if (Connection.LastWin32Error != 0)
    {
        FPlatformMisc::GetSystemErrorMessage(
            ConnectionError,
            UE_ARRAY_COUNT(ConnectionError),
            static_cast<int32>(Connection.LastWin32Error));
    }
    Root->SetStringField(TEXT("live_connection_state"), ConnectionState);
    Root->SetNumberField(TEXT("live_connection_error_code"), Connection.LastWin32Error);
    Root->SetStringField(TEXT("live_connection_error"), ConnectionError);
    Root->SetNumberField(TEXT("live_connection_attempts"),
        static_cast<double>(Connection.ConnectAttempts));
    Root->SetNumberField(TEXT("live_connection_count"),
        static_cast<double>(Connection.ConnectedCount));
    Root->SetNumberField(TEXT("live_envelope_count"),
        static_cast<double>(Connection.EnvelopeCount));
    Root->SetBoolField(TEXT("needs_full_scene"), false);
    Root->SetNumberField(TEXT("rebuilt_groups"), LastRebuiltGroupCount);
    Root->SetNumberField(TEXT("retained_groups"), LastRetainedGroupCount);
    Root->SetNumberField(TEXT("scene_object_count"), SceneObjects.Num());
    Root->SetNumberField(TEXT("scene_object_group_count"), SceneObjectGroupCount);
    int32 VisibleSceneObjectGroups = 0;
    for (const FString& GroupId : SceneObjectGroupIds)
    {
        FSh3dSceneObjectGroupDescriptor Group;
        if (SceneObjectStateStore.FindGroup(GroupId, Group) && Group.bVisible)
        {
            ++VisibleSceneObjectGroups;
        }
    }
    Root->SetNumberField(TEXT("visible_scene_object_group_count"), VisibleSceneObjectGroups);
    int32 VisibleSceneObjects = 0;
    int32 HoveredSceneObjects = 0;
    int32 SelectedSceneObjects = 0;
    for (const TPair<FString, FSh3dSceneObjectRuntime>& Entry : SceneObjects)
    {
        FSh3dSceneObjectRuntimeState State;
        if (!SceneObjectStateStore.Find(Entry.Key, State))
        {
            continue;
        }
        VisibleSceneObjects += State.SceneObject.bVisible ? 1 : 0;
        HoveredSceneObjects += State.bHovered ? 1 : 0;
        SelectedSceneObjects += State.bSelected ? 1 : 0;
    }
    Root->SetNumberField(TEXT("visible_scene_object_count"), VisibleSceneObjects);
    Root->SetNumberField(TEXT("hovered_scene_object_count"), HoveredSceneObjects);
    Root->SetNumberField(TEXT("selected_scene_object_count"), SelectedSceneObjects);
    Root->SetNumberField(TEXT("visual_asset_count"), VisualAssetCache.Num());
    Root->SetNumberField(TEXT("texture_visual_asset_count"), TextureVisualAssetCache.Num());
    const TSet<FString> PinnedAssets = PinnedAssetKeys();
    int32 ResidentAssetCount = 0;
    int32 ReusableAssetCount = 0;
    int32 DiskResidentAssetCount = 0;
    for (const TPair<FString, FSh3dAssetResidency>& Entry : AssetResidency)
    {
        if (Entry.Value.EstimatedGpuBytes > 0)
        {
            ++ResidentAssetCount;
            ReusableAssetCount += PinnedAssets.Contains(Entry.Key) ? 0 : 1;
        }
        DiskResidentAssetCount += Entry.Value.DiskPath.IsEmpty() ? 0 : 1;
    }
    Root->SetNumberField(TEXT("asset_cache_live_assets"), PinnedAssets.Num());
    Root->SetNumberField(TEXT("asset_cache_pinned_assets"), PinnedAssets.Num());
    Root->SetNumberField(TEXT("asset_cache_resident_assets"), ResidentAssetCount);
    Root->SetNumberField(TEXT("asset_cache_reusable_assets"), ReusableAssetCount);
    Root->SetNumberField(TEXT("asset_cache_evicted_assets"), AssetCacheEvictionCount);
    Root->SetNumberField(TEXT("asset_cache_disk_resident_assets"), DiskResidentAssetCount);
    Root->SetNumberField(TEXT("asset_cache_reloaded_assets"), AssetCacheReloadCount);
    Root->SetNumberField(TEXT("asset_cache_reuses"), AssetCacheReuseCount);
    Root->SetNumberField(
        TEXT("asset_cache_resident_bytes"),
        static_cast<double>(AssetCacheResidentBytes));
    Root->SetNumberField(
        TEXT("asset_cache_budget_bytes"),
        static_cast<double>(AssetCacheBudgetBytes));
    Root->SetNumberField(
        TEXT("asset_cache_disk_bytes"),
        static_cast<double>(AssetCacheDiskBytes));
    Root->SetNumberField(TEXT("material_binding_count"), MaterialBindings.Num());
    uint64 OpticalBindingCount = 0;
    uint64 ThinTranslucentParentBindingCount = 0;
    for (const auto& Entry : MaterialBindings)
    {
        const FSh3dMaterialBindingRuntime& Binding = Entry.Value;
        if (Binding.Descriptor.Family.AlphaMode == ESh3dMaterialAlphaMode::Translucent
            && Binding.Descriptor.Family.bThinTranslucent)
        {
            ++OpticalBindingCount;
            if (Binding.Material && Binding.Material->GetMaterial()
                && Binding.Material->GetMaterial()->GetShadingModels().HasShadingModel(MSM_ThinTranslucent))
            {
                ++ThinTranslucentParentBindingCount;
            }
        }
    }
    Root->SetBoolField(TEXT("legacy_optical_glass_override"), bLegacyOpticalGlass);
    Root->SetBoolField(TEXT("physical_daylight_trial"), bPhysicalDaylight);
    Root->SetBoolField(TEXT("realistic_sky_enabled"), SkySystem && SkySystem->IsEnabled());
    if (SkySystem && SkySystem->IsEnabled())
    {
        Root->SetBoolField(TEXT("procedural_cloud_material_loaded"), SkySystem->HasCloudMaterial());
        Root->SetNumberField(TEXT("sky_solar_epoch_seconds"), SkySystem->SolarEpochSeconds());
        Root->SetNumberField(TEXT("cloud_wind_offset_x_km"), SkySystem->CloudOffsetKm().X);
        Root->SetNumberField(TEXT("cloud_wind_offset_y_km"), SkySystem->CloudOffsetKm().Y);
        Root->SetNumberField(TEXT("sky_sun_illuminance_lux"), AtmosphericSun ? AtmosphericSun->Intensity : 0);
    }
    Root->SetBoolField(TEXT("linear_sun_color_trial"), bLinearSunColorTrial);
    Root->SetNumberField(TEXT("active_scene_format_version"), ActiveSceneFormatVersion);
    AppendRayTranslucentShadowTelemetry(*Root);
    AppendSolidOpticsTelemetry(*Root);
    AppendPhysicalNormalTelemetry(*Root);
    if (AtmosphericSun)
    {
        Root->SetNumberField(TEXT("sun_illuminance_lux"), AtmosphericSun->Intensity);
        Root->SetBoolField(TEXT("sun_uses_temperature"), AtmosphericSun->bUseTemperature);
    }
    if (EnvironmentPostProcess)
    {
        Root->SetNumberField(TEXT("exposure_min_brightness"),
            EnvironmentPostProcess->Settings.AutoExposureMinBrightness);
        Root->SetNumberField(TEXT("exposure_max_brightness"),
            EnvironmentPostProcess->Settings.AutoExposureMaxBrightness);
    }
    Root->SetNumberField(TEXT("optical_glass_binding_count"), static_cast<double>(OpticalBindingCount));
    Root->SetNumberField(TEXT("thin_translucent_parent_binding_count"),
        static_cast<double>(ThinTranslucentParentBindingCount));
    Root->SetNumberField(TEXT("rebuilt_scene_objects"), LastRebuiltSceneObjectCount);
    Root->SetNumberField(TEXT("retained_scene_objects"), LastRetainedSceneObjectCount);
    Root->SetNumberField(TEXT("state_batch_object_count"), LastStateBatchObjectCount);
    Root->SetNumberField(TEXT("state_batch_group_count"), LastStateBatchGroupCount);
    Root->SetStringField(
        TEXT("geometry_update_sequence"),
        FString::Printf(TEXT("%016llx"), static_cast<unsigned long long>(LastGeometryUpdateSequence)));
    Root->SetNumberField(TEXT("geometry_update_count"), GeometryUpdateCount);
    Root->SetNumberField(TEXT("geometry_update_upsert_count"), LastGeometryUpsertCount);
    Root->SetNumberField(TEXT("geometry_update_delete_count"), LastGeometryDeleteCount);
    Root->SetNumberField(
        TEXT("geometry_update_full_scene_rebuilds"),
        GeometryUpdateFullSceneRebuildCount);
    Root->SetStringField(
        TEXT("material_state_sequence"),
        FString::Printf(TEXT("%016llx"), static_cast<unsigned long long>(LastMaterialStateSequence)));
    Root->SetNumberField(TEXT("material_state_update_count"), MaterialStateUpdateCount);
    Root->SetNumberField(TEXT("material_state_binding_count"), LastMaterialStateBindingCount);
    Root->SetNumberField(TEXT("material_state_static_mesh_rebuilds"), 0);
    Root->SetNumberField(TEXT("runtime_shader_compiles"), 0);
    Root->SetNumberField(TEXT("texture_visual_asset_decodes"), TextureVisualAssetDecodeCount);
    Root->SetNumberField(TEXT("texture_visual_asset_reuses"), TextureVisualAssetReuseCount);
    Root->SetStringField(
        TEXT("light_state_sequence"),
        FString::Printf(TEXT("%016llx"), static_cast<unsigned long long>(LastLightStateSequence)));
    Root->SetNumberField(TEXT("light_state_update_count"), LightStateUpdateCount);
    Root->SetNumberField(TEXT("stable_light_count"), StableLights.Num());
    int32 SuppressedDirectionalFillCount = 0;
    for (const auto& Entry : StableLights)
    {
        if (!Entry.Value.Component && ShouldSuppressSyntheticDirectionalFill(Entry.Value.Descriptor))
        {
            ++SuppressedDirectionalFillCount;
        }
    }
    Root->SetBoolField(TEXT("legacy_directional_fill_override"), bLegacyDirectionalFill);
    Root->SetNumberField(TEXT("suppressed_legacy_directional_fill_count"), SuppressedDirectionalFillCount);
    Root->SetNumberField(TEXT("light_changed_count"), LastChangedLightCount);
    Root->SetNumberField(TEXT("light_retained_count"), LastRetainedLightCount);
    Root->SetNumberField(TEXT("light_created_count"), LastCreatedLightCount);
    Root->SetNumberField(TEXT("light_updated_count"), LastUpdatedLightCount);
    Root->SetNumberField(TEXT("light_deleted_count"), LastDeletedLightCount);
    Root->SetNumberField(TEXT("light_state_full_scene_rebuilds"), 0);
    const auto SetStringArrayField = [&Root](
        const TCHAR* Name,
        const TArray<FString>& Values)
    {
        TArray<TSharedPtr<FJsonValue>> JsonValues;
        JsonValues.Reserve(Values.Num());
        for (const FString& Value : Values)
        {
            JsonValues.Add(MakeShared<FJsonValueString>(Value));
        }
        Root->SetArrayField(Name, MoveTemp(JsonValues));
    };
    SetStringArrayField(TEXT("light_changed_ids"), LastChangedLightIds);
    SetStringArrayField(TEXT("light_retained_ids"), LastRetainedLightIds);
    SetStringArrayField(TEXT("light_created_ids"), LastCreatedLightIds);
    SetStringArrayField(TEXT("light_updated_ids"), LastUpdatedLightIds);
    SetStringArrayField(TEXT("light_deleted_ids"), LastDeletedLightIds);
    SetStringArrayField(TEXT("asset_cache_last_evicted_ids"), LastEvictedAssetIds);
    SetStringArrayField(TEXT("asset_cache_last_reloaded_ids"), LastReloadedAssetIds);
    Root->SetStringField(
        TEXT("environment_state_sequence"),
        FString::Printf(TEXT("%016llx"), static_cast<unsigned long long>(LastEnvironmentStateSequence)));
    Root->SetNumberField(TEXT("environment_state_update_count"), EnvironmentStateUpdateCount);
    Root->SetNumberField(
        TEXT("environment_changed_resource_count"),
        LastChangedEnvironmentResourceCount);
    Root->SetNumberField(
        TEXT("environment_retained_resource_count"),
        LastRetainedEnvironmentResourceCount);
    Root->SetNumberField(TEXT("environment_state_full_scene_rebuilds"), 0);
    Root->SetNumberField(
        TEXT("static_environment_resource_builds"),
        static_cast<double>(StaticEnvironmentResourceBuildCount));
    Root->SetNumberField(
        TEXT("environment_wall_material_builds"),
        static_cast<double>(EnvironmentWallMaterialBuildCount));
    Root->SetNumberField(TEXT("camera_sun_static_environment_rebuilds"), 0);
    TArray<TSharedPtr<FJsonValue>> ChangedEnvironmentResources;
    for (const FString& Resource : LastChangedEnvironmentResources)
    {
        ChangedEnvironmentResources.Add(MakeShared<FJsonValueString>(Resource));
    }
    Root->SetArrayField(
        TEXT("environment_changed_resources"),
        MoveTemp(ChangedEnvironmentResources));
    TArray<TSharedPtr<FJsonValue>> RetainedEnvironmentResources;
    for (const FString& Resource : LastRetainedEnvironmentResources)
    {
        RetainedEnvironmentResources.Add(MakeShared<FJsonValueString>(Resource));
    }
    Root->SetArrayField(
        TEXT("environment_retained_resources"),
        MoveTemp(RetainedEnvironmentResources));
    Root->SetStringField(TEXT("hovered_scene_object_id"), ActiveInteraction.HoveredSceneObjectId);
    TArray<TSharedPtr<FJsonValue>> SelectedIdentities;
    for (const FString& Identity : ActiveInteraction.SelectedSceneObjectIds)
    {
        SelectedIdentities.Add(MakeShared<FJsonValueString>(Identity));
    }
    Root->SetArrayField(TEXT("selected_scene_object_ids"), MoveTemp(SelectedIdentities));
    TArray<TSharedPtr<FJsonValue>> HighlightedIdentities;
    for (const FString& Identity : ActiveInteraction.HighlightedSceneObjectIds)
    {
        HighlightedIdentities.Add(MakeShared<FJsonValueString>(Identity));
    }
    Root->SetArrayField(TEXT("highlighted_scene_object_ids"), MoveTemp(HighlightedIdentities));
    Root->SetStringField(
        TEXT("scene_object_state_sequence"),
        FString::Printf(TEXT("%016llx"), static_cast<unsigned long long>(LastSceneObjectStateSequence)));
    Root->SetStringField(
        TEXT("active_publication_generation"),
        FString::Printf(TEXT("%016llx"), static_cast<unsigned long long>(ActivePublication.ModelGeneration)));
    Root->SetStringField(
        TEXT("active_publication_sha256"),
        ActivePublication.PublicationSha256);
    Root->SetNumberField(
        TEXT("static_mesh_resource_builds"),
        static_cast<double>(StaticMeshResourceBuildCount));
    Root->SetNumberField(
        TEXT("material_resource_builds"),
        static_cast<double>(MaterialResourceBuildCount));
    Root->SetNumberField(
        TEXT("ray_tracing_geometry_builds"),
        static_cast<double>(RayTracingGeometryBuildCount));
    Root->SetNumberField(TEXT("scene_build_micros"), FMath::RoundToDouble(LastSceneBuildMilliseconds * 1000.0));
    Root->SetStringField(TEXT("quality_mode"), QualityMode);
    Root->SetStringField(
        TEXT("viewport_sequence"),
        FString::Printf(TEXT("%016llx"), static_cast<unsigned long long>(LastViewportSequence)));
    Root->SetStringField(
        TEXT("convergence_gate"),
        FString::Printf(TEXT("%016llx"), static_cast<unsigned long long>(ViewportConvergenceGate)));
    Root->SetNumberField(TEXT("physical_width"), ViewportPhysicalSize.X);
    Root->SetNumberField(TEXT("physical_height"), ViewportPhysicalSize.Y);
    Root->SetNumberField(TEXT("internal_width"), ViewportInternalSize.X);
    Root->SetNumberField(TEXT("internal_height"), ViewportInternalSize.Y);
    if (UWorld* PresentationWorld = GetWorld())
    {
        if (UGameViewportClient* PresentationClient = PresentationWorld->GetGameViewport())
        {
            if (FSceneViewport* PresentationViewport = PresentationClient->GetGameViewport())
            {
                const ISlateViewport& SlateViewport = *PresentationViewport;
                const FIntPoint ActualRenderSize = PresentationViewport->GetRenderTargetTextureSizeXY();
                Root->SetBoolField(TEXT("viewport_uses_separate_render_target"), SlateViewport.UseSeparateRenderTarget());
                Root->SetNumberField(TEXT("actual_render_target_width"), ActualRenderSize.X);
                Root->SetNumberField(TEXT("actual_render_target_height"), ActualRenderSize.Y);
            }
        }
    }
    Root->SetBoolField(TEXT("rendering_suspended"), bRenderingSuspended);
    Root->SetBoolField(TEXT("print_capture"), PrintCapture.IsValid());
    Root->SetBoolField(TEXT("cinematic_capture"), CinematicCapture.IsValid());
    Root->SetBoolField(TEXT("path_tracing"), FSh3dCinematicCapture::IsPathTracingAvailable());
    Root->SetBoolField(TEXT("cinematic_capture_active"), bCinematicPresentation);
    Root->SetNumberField(
        TEXT("dedicated_video_memory"),
        static_cast<double>(GRHIGlobals.GpuInfo.DedicatedVideoMemory));
    Root->SetStringField(
        TEXT("lumen_mode"),
        IsLumenHitLightingActive() ? TEXT("hit_lighting") : TEXT("disabled"));
    Root->SetNumberField(TEXT("screen_percentage"), RenderScreenPercentage);
    Root->SetNumberField(TEXT("target_fps"), TargetFramesPerSecond);
    Root->SetNumberField(TEXT("fps"), FramesPerSecond);
    Root->SetNumberField(TEXT("average_frame_ms"), AverageFrameMilliseconds);
    Root->SetNumberField(TEXT("p95_frame_ms"), P95FrameMilliseconds);
    Root->SetNumberField(TEXT("p99_frame_ms"), P99FrameMilliseconds);
    Root->SetNumberField(TEXT("frame_telemetry_window"), FrameTelemetryWindow);
    TArray<TSharedPtr<FJsonValue>> FrameSamples;
    for (float Milliseconds : FrameTelemetrySamples)
    {
        FrameSamples.Add(MakeShared<FJsonValueNumber>(Milliseconds));
    }
    Root->SetArrayField(TEXT("frame_samples_ms"), FrameSamples);
    Root->SetNumberField(TEXT("peak_frame_ms"), PeakFrameMilliseconds);
    Root->SetBoolField(TEXT("frame_budget_met"), AverageFrameMilliseconds <= 16.67f);
    Root->SetNumberField(TEXT("scene_build_ms"), LastSceneBuildMilliseconds);
    Root->SetNumberField(TEXT("parent_process_id"), ParentProcessId);
    Root->SetStringField(
        TEXT("last_live_rejection"),
        LiveDiagnosticState.GetLastLiveRejection());
    Root->SetStringField(TEXT("message"), bReady ? StatusText : TEXT("Unreal Engine is loading the Sweet Home 3D scene…"));

    FString Json;
    const TSharedRef<TJsonWriter<>> Writer = TJsonWriterFactory<>::Create(&Json);
    FJsonSerializer::Serialize(Root, Writer);
    StatusPublisher->Queue(MoveTemp(Json));
}

void ASh3dSceneActor::UpdateFrameDistribution(uint64 Window, const TArray<float>& FrameMilliseconds)
{
    FrameTelemetryWindow = Window;
    FrameTelemetrySamples = FrameMilliseconds;
    TArray<float> Sorted = FrameMilliseconds;
    Sorted.Sort();
    if (!Sorted.IsEmpty())
    {
        P95FrameMilliseconds = Sorted[FMath::Clamp(FMath::CeilToInt(Sorted.Num() * 0.95f) - 1, 0, Sorted.Num() - 1)];
        P99FrameMilliseconds = Sorted[FMath::Clamp(FMath::CeilToInt(Sorted.Num() * 0.99f) - 1, 0, Sorted.Num() - 1)];
    }
}

void ASh3dSceneActor::UpdateFrameTelemetry(
    float InFramesPerSecond,
    float InAverageFrameMilliseconds,
    float InPeakFrameMilliseconds)
{
    FramesPerSecond = InFramesPerSecond;
    AverageFrameMilliseconds = InAverageFrameMilliseconds;
    PeakFrameMilliseconds = InPeakFrameMilliseconds;
    PublishRendererStatus();

    const double Now = FPlatformTime::Seconds();
    if (Now - LastPerformanceLogTime >= 5.0)
    {
        LastPerformanceLogTime = Now;
        UE_LOG(
            LogTemp,
            Display,
            TEXT("SH3D_PERF fps=%.1f average_ms=%.2f peak_ms=%.2f budget=%s scene_build_ms=%.1f"),
            FramesPerSecond,
            AverageFrameMilliseconds,
            PeakFrameMilliseconds,
            AverageFrameMilliseconds <= 16.67f ? TEXT("met") : TEXT("missed"),
            LastSceneBuildMilliseconds);
    }
}

void ASh3dSceneActor::ClearRuntimeScene()
{
    ClearEnvironment();
    ClearLights();
    for (TPair<FString, FSh3dMeshGroup>& Group : MeshGroups)
    {
        DestroyGroup(Group.Value);
    }
    MeshGroups.Reset();
    for (TPair<FString, FSh3dSceneObjectRuntime>& Object : SceneObjects)
    {
        DestroySceneObject(Object.Value);
    }
    SceneObjects.Reset();
    MaterialBindings.Reset();
    SceneObjectStateStore.Reset();
    MaterialStateStore.Reset();
    ActiveInteraction = FSh3dSceneInteractionState();
    SceneObjectGroupCount = 0;
    SceneObjectGroupIds.Reset();
    LastStateBatchObjectCount = 0;
    LastStateBatchGroupCount = 0;
    // Texture names are content-addressed by the bridge, so retaining a bounded
    // cache avoids decoding and uploading the same images on every home edit.
    if (RuntimeMaterials.Num() > 512
        || RuntimeTextureCache.Num() > 256
        || TextureVisualAssetCache.Num() > 256)
    {
        for (TPair<FString, FSh3dAssetResidency>& Entry : AssetResidency)
        {
            if (Entry.Value.bTexture && Entry.Value.EstimatedGpuBytes > 0)
            {
                AssetCacheResidentBytes -= FMath::Min(
                    AssetCacheResidentBytes,
                    Entry.Value.EstimatedGpuBytes);
                Entry.Value.EstimatedGpuBytes = 0;
            }
        }
        RuntimeTextures.Reset();
        RuntimeMaterials.Reset();
        RuntimeTextureCache.Reset();
        TextureVisualAssetCache.Reset();
    }
    SectionCount = 0;
    TriangleCount = 0;
}

void ASh3dSceneActor::ClearEnvironment()
{
    for (UActorComponent* Component : EnvironmentComponents)
    {
        if (Component)
        {
            Component->DestroyComponent();
        }
    }
    EnvironmentComponents.Reset();
    AtmosphericSun = nullptr;
    EnvironmentSkyLight = nullptr;
    EnvironmentFog = nullptr;
    SkySystem = nullptr;
    EnvironmentPostProcess = nullptr;
    EnvironmentGround = nullptr;
    EnvironmentGroundMaterial = nullptr;
    bNaniteEnvironmentActive = false;
    bTerrainNaniteActive = false;
    bRockNaniteActive = false;
    bCanopyNaniteActive = false;
    bExplicitVegetationNaniteActive = false;
    ExplicitVegetationRequestedCount = 0;
    ExplicitVegetationInstanceCount = 0;
    ExplicitVegetationMissingAssetCount = 0;
    bHasSunState = false;
}

void ASh3dSceneActor::ClearLights()
{
    for (UActorComponent* Component : LightComponents)
    {
        if (Component)
        {
            Component->DestroyComponent();
        }
    }
    LightComponents.Reset();
    StableLights.Reset();
    LightCount = 0;
}

void ASh3dSceneActor::DestroyGroup(FSh3dMeshGroup& Group)
{
    for (UActorComponent* Component : Group.Components)
    {
        if (Component)
        {
            Component->DestroyComponent();
        }
    }
    Group.Components.Reset();
    Group.ShadowPolicies.Reset();
    Group.SectionCount = 0;
    Group.TriangleCount = 0;
}

void ASh3dSceneActor::DestroySceneObject(FSh3dSceneObjectRuntime& Object)
{
    for (UStaticMeshComponent* Component : Object.WallLightingComponents)
    {
        if (Component)
        {
            Component->DestroyComponent();
        }
    }
    Object.WallLightingComponents.Reset();
    for (UStaticMeshComponent* Component : Object.Components)
    {
        if (Component)
        {
            Component->DestroyComponent();
        }
    }
    Object.Components.Reset();
    if (Object.Root)
    {
        Object.Root->DestroyComponent();
        Object.Root = nullptr;
    }
}

void ASh3dSceneActor::RefreshGeometryTotals()
{
    SectionCount = 0;
    TriangleCount = 0;
    for (const TPair<FString, FSh3dMeshGroup>& Group : MeshGroups)
    {
        SectionCount += Group.Value.SectionCount;
        TriangleCount += Group.Value.TriangleCount;
    }
    for (const TPair<FString, FSh3dSceneObjectRuntime>& Object : SceneObjects)
    {
        SectionCount += Object.Value.SectionCount;
        TriangleCount += Object.Value.TriangleCount;
    }
}

void ASh3dSceneActor::CreateAtmosphere(const TSharedPtr<FJsonObject>& Environment)
{
    if (!Environment.IsValid())
    {
        return;
    }
    const FLinearColor SkyColor = ReadColor(
        Environment->GetArrayField(TEXT("sky_color_linear")),
        FLinearColor(0.48f, 0.66f, 0.90f));
    const FLinearColor EnvironmentLightColor = ReadColor(
        Environment->GetArrayField(TEXT("light_color_linear")),
        FLinearColor::White);

    USkyAtmosphereComponent* Atmosphere = NewObject<USkyAtmosphereComponent>(this);
    Atmosphere->SetupAttachment(SceneRoot);
    Atmosphere->RegisterComponent();
    EnvironmentComponents.Add(Atmosphere);

    UExponentialHeightFogComponent* Fog = NewObject<UExponentialHeightFogComponent>(this);
    Fog->SetupAttachment(SceneRoot);
    Fog->SetVolumetricFog(bVolumetricEffectsEnabled);
    Fog->SetFogDensity(0.0035f);
    if (bVolumetricEffectsEnabled)
    {
        Fog->SetVolumetricFogExtinctionScale(0.35f);
    }
    Fog->SetFogInscatteringColor(SkyColor * 0.32f);
    Fog->SetDirectionalInscatteringColor(SkyColor);
    Fog->RegisterComponent();
    EnvironmentComponents.Add(Fog);
    EnvironmentFog = Fog;

    UVolumetricCloudComponent* ExistingClouds = nullptr;
    if (bVolumetricEffectsEnabled)
    {
        UVolumetricCloudComponent* Clouds = NewObject<UVolumetricCloudComponent>(this);
        ExistingClouds = Clouds;
        Clouds->SetupAttachment(SceneRoot);
        Clouds->SetLayerBottomAltitude(2.0f);
        Clouds->SetLayerHeight(8.0f);
        if (UMaterialInterface* CloudMaterial = LoadObject<UMaterialInterface>(
            nullptr,
            TEXT("/Engine/EngineSky/VolumetricClouds/m_SimpleVolumetricCloud_Inst.m_SimpleVolumetricCloud_Inst")))
        {
            Clouds->SetMaterial(CloudMaterial);
        }
        Clouds->RegisterComponent();
        EnvironmentComponents.Add(Clouds);
    }

    AtmosphericSun = NewObject<UDirectionalLightComponent>(this);
    AtmosphericSun->SetupAttachment(SceneRoot);
    AtmosphericSun->SetMobility(EComponentMobility::Movable);
    AtmosphericSun->SetIntensity(bPhysicalDaylight ? 120000.0f : 7.5f);
    AtmosphericSun->SetLightColor(FLinearColor(1.0f, 0.92f, 0.78f));
    AtmosphericSun->SetAtmosphereSunLight(true);
    AtmosphericSun->SetAtmosphereSunLightIndex(0);
    AtmosphericSun->SetForwardShadingPriority(1);
    AtmosphericSun->SetUseTemperature(!bPhysicalDaylight);
    AtmosphericSun->SetTemperature(5600.0f);
    AtmosphericSun->SetRelativeRotation(FRotator(-38.0f, -32.0f, 0.0f));
    AtmosphericSun->RegisterComponent();
    EnvironmentComponents.Add(AtmosphericSun);

    const FLinearColor GroundColor = ReadColor(
        Environment->GetArrayField(TEXT("ground_color_linear")),
        FLinearColor(0.35f, 0.35f, 0.35f));

    USkyLightComponent* SkyLight = NewObject<USkyLightComponent>(this);
    SkyLight->SetupAttachment(SceneRoot);
    SkyLight->SetMobility(EComponentMobility::Movable);
    SkyLight->SourceType = ESkyLightSourceType::SLS_CapturedScene;
    SkyLight->SetRealTimeCapture(false);
    SkyLight->SetIntensity(1.0f);
    SkyLight->SetLightColor(EnvironmentLightColor);
    // Rooms are lit through their windows far more by light bouncing off the
    // ground outside than by the sky directly overhead. A black lower
    // hemisphere removes exactly that contribution and is a large part of why
    // interiors read as unlit.
    SkyLight->bLowerHemisphereIsBlack = false;
    SkyLight->LowerHemisphereColor = GroundColor * 0.5f;
    SkyLight->RegisterComponent();
    EnvironmentComponents.Add(SkyLight);
    EnvironmentSkyLight = SkyLight;

    UPostProcessComponent* PostProcess = NewObject<UPostProcessComponent>(this);
    PostProcess->SetupAttachment(SceneRoot);
    PostProcess->bUnbound = true;
    PostProcess->Settings.bOverride_DynamicGlobalIlluminationMethod = true;
    PostProcess->Settings.bOverride_ReflectionMethod = true;
    // An unbound post process volume overrides the console variables, so the
    // software fallback selected in ConfigureLumenForRuntimeGeometry has to be
    // honoured here too. Forcing Lumen on a machine whose runtime meshes have
    // neither surface cache cards nor distance fields renders a black home.
    if (bLumenHitLightingActive)
    {
        PostProcess->Settings.DynamicGlobalIlluminationMethod = EDynamicGlobalIlluminationMethod::Lumen;
        PostProcess->Settings.ReflectionMethod = EReflectionMethod::Lumen;
        // LumenRayLightingMode on the view takes precedence over the console
        // variable in LumenHardwareRayTracing::GetHitLightingMode, so the
        // unbound volume has to request hit lighting as well or it silently
        // pulls the renderer back onto the empty surface cache.
        PostProcess->Settings.bOverride_LumenRayLightingMode = true;
        PostProcess->Settings.LumenRayLightingMode = ELumenRayLightingModeOverride::HitLighting;
        PostProcess->Settings.bOverride_LumenReflectionQuality = true;
        PostProcess->Settings.LumenReflectionQuality = 2.0f;
        PostProcess->Settings.bOverride_LumenSceneLightingQuality = true;
        PostProcess->Settings.LumenSceneLightingQuality = 2.0f;
    }
    else
    {
        PostProcess->Settings.DynamicGlobalIlluminationMethod = EDynamicGlobalIlluminationMethod::None;
        PostProcess->Settings.ReflectionMethod = EReflectionMethod::ScreenSpace;
    }
    PostProcess->Settings.bOverride_AutoExposureMinBrightness = true;
    if (bSolidOpticsTrial && bLumenHitLightingActive)
    {
        // The new UE 5.8 Lumen pass traces actual refracted primary paths.
        // It is a global view policy, separate from material/RT-shadow intent.
        PostProcess->Settings.bOverride_TranslucencyType = true;
        PostProcess->Settings.TranslucencyType = ETranslucencyType::RayTraced;
        PostProcess->Settings.bOverride_RayTracingTranslucencyUseRayTracedRefraction = true;
        PostProcess->Settings.RayTracingTranslucencyUseRayTracedRefraction = true;
        PostProcess->Settings.bOverride_RayTracingTranslucencyMaxPrimaryHitEvents = true;
        PostProcess->Settings.RayTracingTranslucencyMaxPrimaryHitEvents = 8;
        PostProcess->Settings.bOverride_RayTracingTranslucencyMaxSecondaryHitEvents = true;
        PostProcess->Settings.RayTracingTranslucencyMaxSecondaryHitEvents = 4;
    }
    PostProcess->Settings.bOverride_AutoExposureMaxBrightness = true;
    // A 0.7 .. 1.3 window is effectively a locked exposure calibrated for the
    // sunlit exterior. Indoors it crushes everything to black instead of
    // adapting the way both a camera and Sweet Home 3D's own view do. Allow a
    // real, still bounded, adaptation range so rooms become readable while the
    // exterior keeps its daylight look.
    PostProcess->Settings.AutoExposureMinBrightness = bPhysicalDaylight ? -4.0f : 0.05f;
    PostProcess->Settings.AutoExposureMaxBrightness = bPhysicalDaylight ? 20.0f : 2.5f;
    if (bPhysicalDaylight)
    {
        PostProcess->Settings.bOverride_HistogramLogMin = true;
        PostProcess->Settings.bOverride_HistogramLogMax = true;
        PostProcess->Settings.HistogramLogMin = -4.0f;
        PostProcess->Settings.HistogramLogMax = 20.0f;
    }
    PostProcess->Settings.bOverride_AutoExposureSpeedUp = true;
    PostProcess->Settings.AutoExposureSpeedUp = 4.0f;
    PostProcess->Settings.bOverride_AutoExposureSpeedDown = true;
    PostProcess->Settings.AutoExposureSpeedDown = 4.0f;
    PostProcess->Settings.bOverride_BloomIntensity = true;
    PostProcess->Settings.BloomIntensity = bVolumetricEffectsEnabled ? 0.25f : 0.08f;
    PostProcess->RegisterComponent();
    EnvironmentComponents.Add(PostProcess);
    EnvironmentPostProcess = PostProcess;

    SkySystem = NewObject<USh3dSkySystem>(this);
    SkySystem->RegisterComponent();
    EnvironmentComponents.Add(SkySystem);
    SkySystem->Initialize(Atmosphere, AtmosphericSun, SkyLight, Fog, PostProcess, ExistingClouds, bVolumetricEffectsEnabled);
    TOptional<FSh3dSkySettings> SkySettings;
    if (FSh3dSkySettings::Parse(*Environment, SkySettings)) SkySystem->Configure(SkySettings);

    // Blender-authored Surroundings arrive in the published geometry. Keep the
    // atmosphere, but omit the default terrain, rock ring, trees and ground pad.
    FString SurroundingsPreset;
    Environment->TryGetStringField(TEXT("surroundings_preset"), SurroundingsPreset);
    bool bTerrainPresented = false;
    bool bHideSurroundings = false;
    Environment->TryGetBoolField(TEXT("terrain_presented"), bTerrainPresented);
    Environment->TryGetBoolField(TEXT("hide_surroundings"), bHideSurroundings);
    if (!bHideSurroundings)
    {
        CreateExplicitSurroundingsVegetation(*Environment);
    }
    if (SurroundingsPreset == TEXT("subron")
        || (bTerrainPresented && bHideSurroundings))
    {
        return;
    }

    // An authored landscape supplies its own vegetation and site geometry.
    // It still needs the flat architectural ground pad below.
    const bool bProceduralSurroundings = SurroundingsPreset != TEXT("authored");
    if (!bTerrainPresented && bProceduralSurroundings)
    {
        if (UStaticMesh* TerrainMesh = LoadObject<UStaticMesh>(
            nullptr,
            TEXT("/Game/Environment/SM_SH3D_NaniteTerrain.SM_SH3D_NaniteTerrain")))
        {
            UStaticMeshComponent* Terrain = NewObject<UStaticMeshComponent>(this);
            Terrain->SetupAttachment(SceneRoot);
            Terrain->SetStaticMesh(TerrainMesh);
            Terrain->SetMobility(EComponentMobility::Static);
            Terrain->SetCollisionEnabled(ECollisionEnabled::NoCollision);
            Terrain->SetCanEverAffectNavigation(false);
            Terrain->SetCastShadow(true);
            Terrain->bDisallowNanite = false;
            Terrain->RegisterComponent();
            EnvironmentComponents.Add(Terrain);
            ++StaticEnvironmentResourceBuildCount;
            bTerrainNaniteActive = TerrainMesh->HasValidNaniteData();
        }
    }

    if (UStaticMesh* RockMesh = bProceduralSurroundings ? LoadObject<UStaticMesh>(
        nullptr,
        TEXT("/Game/Environment/SM_SH3D_NaniteRock.SM_SH3D_NaniteRock")) : nullptr)
    {
        UHierarchicalInstancedStaticMeshComponent* Rocks =
            NewObject<UHierarchicalInstancedStaticMeshComponent>(this);
        Rocks->SetupAttachment(SceneRoot);
        Rocks->SetStaticMesh(RockMesh);
        Rocks->SetMobility(EComponentMobility::Static);
        Rocks->SetCollisionEnabled(ECollisionEnabled::NoCollision);
        Rocks->SetCanEverAffectNavigation(false);
        Rocks->SetCastShadow(bEnvironmentShadowsEnabled);
        Rocks->bDisallowNanite = false;
        Rocks->RegisterComponent();
        FRandomStream Random(0x53483344);
        Rocks->PreAllocateInstancesMemory(56);
        for (int32 Index = 0; Index < 56; ++Index)
        {
            const float Angle = Random.FRandRange(0.0f, 2.0f * UE_PI);
            const float Radius = Random.FRandRange(3800.0f, 11200.0f);
            const float X = FMath::Cos(Angle) * Radius;
            const float Y = FMath::Sin(Angle) * Radius;
            const float Scale = Random.FRandRange(0.55f, 2.4f);
            const FVector Location(X, Y, TerrainHeightAt(X, Y) + 65.0f * Scale);
            const FRotator Rotation(
                Random.FRandRange(-12.0f, 12.0f),
                Random.FRandRange(0.0f, 360.0f),
                Random.FRandRange(-12.0f, 12.0f));
            Rocks->AddInstance(FTransform(Rotation, Location, FVector(Scale, Scale * 0.82f, Scale * 0.68f)));
        }
        EnvironmentComponents.Add(Rocks);
        ++StaticEnvironmentResourceBuildCount;
        bRockNaniteActive = RockMesh->HasValidNaniteData();
    }

    UStaticMesh* CanopyMesh = bProceduralSurroundings ? LoadObject<UStaticMesh>(
        nullptr,
        TEXT("/Game/Environment/SM_SH3D_NaniteCanopy.SM_SH3D_NaniteCanopy")) : nullptr;
    UStaticMesh* TrunkMesh = bProceduralSurroundings
        ? LoadObject<UStaticMesh>(nullptr, TEXT("/Engine/BasicShapes/Cylinder.Cylinder")) : nullptr;
    if (CanopyMesh && TrunkMesh)
    {
        UHierarchicalInstancedStaticMeshComponent* Canopies =
            NewObject<UHierarchicalInstancedStaticMeshComponent>(this);
        Canopies->SetupAttachment(SceneRoot);
        Canopies->SetStaticMesh(CanopyMesh);
        Canopies->SetMobility(EComponentMobility::Static);
        Canopies->SetCollisionEnabled(ECollisionEnabled::NoCollision);
        Canopies->SetCanEverAffectNavigation(false);
        Canopies->SetCastShadow(bEnvironmentShadowsEnabled);
        Canopies->bDisallowNanite = false;
        Canopies->RegisterComponent();

        UHierarchicalInstancedStaticMeshComponent* Trunks =
            NewObject<UHierarchicalInstancedStaticMeshComponent>(this);
        Trunks->SetupAttachment(SceneRoot);
        Trunks->SetStaticMesh(TrunkMesh);
        Trunks->SetMobility(EComponentMobility::Static);
        Trunks->SetCollisionEnabled(ECollisionEnabled::NoCollision);
        Trunks->SetCanEverAffectNavigation(false);
        Trunks->SetCastShadow(bEnvironmentShadowsEnabled);
        if (UMaterialInterface* Bark = LoadObject<UMaterialInterface>(
            nullptr,
            TEXT("/Game/Materials/M_SH3D_Bark.M_SH3D_Bark")))
        {
            Trunks->SetMaterial(0, Bark);
        }
        Trunks->RegisterComponent();

        FRandomStream Random(0x54524545);
        Canopies->PreAllocateInstancesMemory(34);
        Trunks->PreAllocateInstancesMemory(34);
        for (int32 Index = 0; Index < 34; ++Index)
        {
            const float Angle = Random.FRandRange(0.0f, 2.0f * UE_PI);
            const float Radius = Random.FRandRange(5200.0f, 11600.0f);
            const float X = FMath::Cos(Angle) * Radius;
            const float Y = FMath::Sin(Angle) * Radius;
            const float TerrainZ = TerrainHeightAt(X, Y);
            const float Scale = Random.FRandRange(0.82f, 1.48f);
            const float Yaw = Random.FRandRange(0.0f, 360.0f);
            Trunks->AddInstance(FTransform(
                FRotator(0.0f, Yaw, 0.0f),
                FVector(X, Y, TerrainZ + 205.0f * Scale),
                FVector(0.26f * Scale, 0.26f * Scale, 4.1f * Scale)));
            Canopies->AddInstance(FTransform(
                FRotator(Random.FRandRange(-5.0f, 5.0f), Yaw, 0.0f),
                FVector(X, Y, TerrainZ + 505.0f * Scale),
                FVector(Scale, Scale, Scale * Random.FRandRange(0.78f, 1.08f))));
        }
        EnvironmentComponents.Add(Canopies);
        EnvironmentComponents.Add(Trunks);
        StaticEnvironmentResourceBuildCount += 2;
        bCanopyNaniteActive = CanopyMesh->HasValidNaniteData();
    }
    bNaniteEnvironmentActive = bTerrainNaniteActive && bRockNaniteActive && bCanopyNaniteActive;

    UStaticMesh* PlaneMesh = bTerrainPresented
        ? nullptr
        : LoadObject<UStaticMesh>(nullptr, TEXT("/Engine/BasicShapes/Plane.Plane"));
    if (PlaneMesh)
    {
        UStaticMeshComponent* Ground = NewObject<UStaticMeshComponent>(this);
        Ground->SetupAttachment(SceneRoot);
        Ground->SetStaticMesh(PlaneMesh);
        Ground->SetRelativeLocation(FVector(0.0f, 0.0f, -2.0f));
        // Keep a clean architectural pad immediately around the house while
        // leaving the cooked Nanite terrain, rocks, and vegetation visible in
        // the surrounding environment.
        Ground->SetRelativeScale3D(FVector(65.0f, 65.0f, 1.0f));
        Ground->SetMobility(EComponentMobility::Static);
        Ground->SetCollisionEnabled(ECollisionEnabled::NoCollision);
        Ground->SetCanEverAffectNavigation(false);
        Ground->SetCastShadow(true);
        TSharedPtr<FJsonObject> GroundMaterial = MakeShared<FJsonObject>();
        TArray<TSharedPtr<FJsonValue>> GroundColorChannels;
        for (const TSharedPtr<FJsonValue>& Value : Environment->GetArrayField(TEXT("ground_color_linear")))
        {
            GroundColorChannels.Add(Value);
        }
        GroundColorChannels.Add(MakeShared<FJsonValueNumber>(1.0));
        GroundMaterial->SetArrayField(TEXT("base_color_linear"), GroundColorChannels);
        GroundMaterial->SetNumberField(TEXT("roughness"), 0.92);
        GroundMaterial->SetNumberField(TEXT("specular"), 0.25);
        GroundMaterial->SetNumberField(TEXT("metallic"), 0.0);
        GroundMaterial->SetNumberField(TEXT("opacity"), 1.0);
        GroundMaterial->SetBoolField(TEXT("two_sided"), false);
        GroundMaterial->SetField(TEXT("texture_file"), MakeShared<FJsonValueNull>());
        UMaterialInterface* GroundMaterialInstance = CreateMaterial(GroundMaterial);
        Ground->SetMaterial(0, GroundMaterialInstance);
        Ground->RegisterComponent();
        EnvironmentComponents.Add(Ground);
        EnvironmentGround = Ground;
        EnvironmentGroundMaterial = Cast<UMaterialInstanceDynamic>(GroundMaterialInstance);
        ++StaticEnvironmentResourceBuildCount;
    }
}

void ASh3dSceneActor::CreateMeshGroup(
    const FString& GroupKey,
    const FString& Revision,
    bool bDynamic,
    const TArray<TSharedPtr<FJsonValue>>& Sections,
    const TArray<uint8>& GeometryBytes)
{
    FSh3dMeshGroup& Group = MeshGroups.FindOrAdd(GroupKey);
    DestroyGroup(Group);
    if (!BuildMeshGroup(Group, SceneRoot, Revision, bDynamic, Sections, GeometryBytes))
    {
        StatusText = TEXT("Unable to build batched Unreal scene mesh");
    }
}

bool ASh3dSceneActor::BuildMeshGroup(
    FSh3dMeshGroup& OutGroup,
    USceneComponent* Parent,
    const FString& Revision,
    bool bDynamic,
    const TArray<TSharedPtr<FJsonValue>>& Sections,
    const TArray<uint8>& GeometryBytes)
{
    OutGroup.Revision = Revision;
    bool bBuildSucceeded = true;

    const auto BuildBatch = [this, &OutGroup, Parent, &Sections, &GeometryBytes, bDynamic, &bBuildSucceeded](ESh3dMeshShadowPolicy Policy)
    {
        const bool bCastsShadow = Policy != ESh3dMeshShadowPolicy::LegacyNoShadow;
        const bool bStandardShadow = Policy == ESh3dMeshShadowPolicy::StandardShadow;
        FMeshDescription MeshDescription;
        FStaticMeshAttributes Attributes(MeshDescription);
        Attributes.Register();
        TVertexAttributesRef<FVector3f> VertexPositions = Attributes.GetVertexPositions();
        TVertexInstanceAttributesRef<FVector3f> InstanceNormals = Attributes.GetVertexInstanceNormals();
        TVertexInstanceAttributesRef<FVector3f> InstanceTangents = Attributes.GetVertexInstanceTangents();
        TVertexInstanceAttributesRef<float> InstanceBinormalSigns = Attributes.GetVertexInstanceBinormalSigns();
        TVertexInstanceAttributesRef<FVector2f> InstanceUVs = Attributes.GetVertexInstanceUVs();
        InstanceUVs.SetNumChannels(1);

        TArray<FStaticMaterial> StaticMaterials;
        int32 BatchSectionCount = 0;
        int64 BatchTriangleCount = 0;
        for (const TSharedPtr<FJsonValue>& SectionValue : Sections)
        {
            const TSharedPtr<FJsonObject> Section = SectionValue->AsObject();
            if (!Section.IsValid())
            {
                continue;
            }
            const TSharedPtr<FJsonObject> MaterialObject = OptionalObjectField(Section, TEXT("material"));
            FSh3dMaterialShaderFamily Family;
            if (!ReadMaterialFamily(Section, Family))
            {
                bBuildSucceeded = false;
                return;
            }
            const bool bTypedFamily = OptionalObjectField(Section, TEXT("family")).IsValid();
            if (MeshShadowPolicy(Family, bTypedFamily) != Policy)
            {
                continue;
            }

            const FString Name = Section->GetStringField(TEXT("name"));
            const int64 VertexCount = static_cast<int64>(Section->GetNumberField(TEXT("vertex_count")));
            const int64 IndexCount = static_cast<int64>(Section->GetNumberField(TEXT("index_count")));
            const int64 VertexByteOffset = static_cast<int64>(Section->GetNumberField(TEXT("vertex_byte_offset")));
            const int64 IndexByteOffset = static_cast<int64>(Section->GetNumberField(TEXT("index_byte_offset")));
            const int64 VertexStride = 8 * sizeof(float);
            if (VertexCount <= 0
                || VertexCount > MAX_int32
                || IndexCount < 3
                || IndexCount > MAX_int32
                || !PackedRangeIsValid(GeometryBytes, VertexByteOffset, VertexCount * VertexStride)
                || !PackedRangeIsValid(GeometryBytes, IndexByteOffset, IndexCount * sizeof(uint32)))
            {
                bBuildSucceeded = false;
                return;
            }

            TArray<FVertexID> VertexIds;
            TArray<FVector3f> PackedPositions;
            TArray<FVector3f> PackedNormals;
            TArray<FVector2f> PackedUVs;
            VertexIds.Reserve(static_cast<int32>(VertexCount));
            PackedPositions.Reserve(static_cast<int32>(VertexCount));
            PackedNormals.Reserve(static_cast<int32>(VertexCount));
            PackedUVs.Reserve(static_cast<int32>(VertexCount));
            for (int64 VertexIndex = 0; VertexIndex < VertexCount; ++VertexIndex)
            {
                const int64 Offset = VertexByteOffset + VertexIndex * VertexStride;
                const FVertexID VertexId = MeshDescription.CreateVertex();
                const FVector3f Position(
                    ReadPackedFloat(GeometryBytes, Offset),
                    ReadPackedFloat(GeometryBytes, Offset + 4),
                    ReadPackedFloat(GeometryBytes, Offset + 8));
                VertexPositions[VertexId] = Position;
                VertexIds.Add(VertexId);
                PackedPositions.Add(Position);
                PackedNormals.Add(FVector3f(
                    ReadPackedFloat(GeometryBytes, Offset + 12),
                    ReadPackedFloat(GeometryBytes, Offset + 16),
                    ReadPackedFloat(GeometryBytes, Offset + 20)));
                PackedUVs.Add(FVector2f(
                    ReadPackedFloat(GeometryBytes, Offset + 24),
                    ReadPackedFloat(GeometryBytes, Offset + 28)));
            }

            const FString SlotName = FString::Printf(
                TEXT("%s_%d"),
                *Name,
                StaticMaterials.Num());
            const FPolygonGroupID PolygonGroup = MeshDescription.CreatePolygonGroup();
            Attributes.GetPolygonGroupMaterialSlotNames()[PolygonGroup] = FName(*SlotName);
            UMaterialInterface* SlotMaterial = MaterialObject.IsValid()
                ? CreateMaterial(MaterialObject)
                : LoadObject<UMaterialInterface>(
                    nullptr,
                    *MaterialFamilyAssetPath(Family));
            if (!SlotMaterial)
            {
                bBuildSucceeded = false;
                return;
            }
            StaticMaterials.Add(FStaticMaterial(SlotMaterial, FName(*SlotName)));

            TArray<FIntVector> Triangles;
            Triangles.Reserve(static_cast<int32>(IndexCount / 3));
            for (int64 Index = 0; Index + 2 < IndexCount; Index += 3)
            {
                FIntVector TriangleVertexIndices;
                bool bValid = true;
                for (int32 Corner = 0; Corner < 3; ++Corner)
                {
                    const int64 PackedIndexOffset =
                        IndexByteOffset + (Index + Corner) * sizeof(uint32);
                    TriangleVertexIndices[Corner] = static_cast<int32>(
                        ReadPackedUInt32(GeometryBytes, PackedIndexOffset));
                    bValid &= VertexIds.IsValidIndex(TriangleVertexIndices[Corner]);
                }
                if (!bValid)
                {
                    continue;
                }

                Triangles.Add(TriangleVertexIndices);
            }
            ImportedTriangleWindingCorrectionCount += Sh3dImportedMeshWinding::AlignWithProvidedNormals(
                PackedPositions, PackedNormals, Triangles);
            int64 ValidTriangleCount = 0;
            TArray<FVertexInstanceID> Instances;
            Instances.Reserve(3);
            for (const FIntVector& TriangleVertexIndices : Triangles)
            {
                Instances.Reset(3);
                const FSh3dTriangleTangent TriangleTangent = ComputeTriangleTangent(
                    PackedPositions[TriangleVertexIndices[0]],
                    PackedPositions[TriangleVertexIndices[1]],
                    PackedPositions[TriangleVertexIndices[2]],
                    PackedUVs[TriangleVertexIndices[0]],
                    PackedUVs[TriangleVertexIndices[1]],
                    PackedUVs[TriangleVertexIndices[2]]);
                for (int32 Corner = 0; Corner < 3; ++Corner)
                {
                    const int32 VertexIndex = TriangleVertexIndices[Corner];
                    const FVertexInstanceID Instance =
                        MeshDescription.CreateVertexInstance(VertexIds[VertexIndex]);
                    InstanceNormals[Instance] = PackedNormals[VertexIndex];
                    FVector3f Tangent;
                    float BinormalSign;
                    OrthonormalTangentFrame(TriangleTangent, PackedNormals[VertexIndex], Tangent, BinormalSign);
                    InstanceTangents[Instance] = Tangent;
                    InstanceBinormalSigns[Instance] = BinormalSign;
                    InstanceUVs.Set(Instance, 0, PackedUVs[VertexIndex]);
                    Instances.Add(Instance);
                }
                MeshDescription.CreatePolygon(PolygonGroup, Instances);
                ++ValidTriangleCount;
            }
            if (ValidTriangleCount > 0)
            {
                ++BatchSectionCount;
                BatchTriangleCount += ValidTriangleCount;
            }
        }

        if (BatchSectionCount == 0)
        {
            return;
        }

        UStaticMesh* StaticMesh = NewObject<UStaticMesh>(this);
        StaticMesh->GetStaticMaterials() = MoveTemp(StaticMaterials);
        StaticMesh->bSupportRayTracing = IsRayTracingEnabled();
        UStaticMesh::FBuildMeshDescriptionsParams BuildParams;
        BuildParams.bMarkPackageDirty = false;
        BuildParams.bBuildSimpleCollision = false;
        BuildParams.bCommitMeshDescription = false;
        BuildParams.bFastBuild = true;
        BuildParams.bAllowCpuAccess = false;
        TArray<const FMeshDescription*> Descriptions;
        Descriptions.Add(&MeshDescription);
        if (!StaticMesh->BuildFromMeshDescriptions(Descriptions, BuildParams))
        {
            bBuildSucceeded = false;
            return;
        }
        if (bStandardShadow && bRuntimeLumenCardsEnabled)
        {
            const auto Cards = bUseBoundsRuntimeLumenCards
                ? Sh3dRuntimeLumenCards::AttachToNewRuntimeMesh(*StaticMesh)
                : Sh3dRuntimeLumenCards::AttachToNewRuntimeMesh(*StaticMesh, MeshDescription);
            if (Cards.HasCards())
            {
                ++RuntimeLumenCardBuildCount;
                RuntimeLumenCardCount += Cards.CardCount;
                RuntimeLumenGeometryPatchCount += Cards.GeometryPatchCount;
                RuntimeLumenBudgetLimitedMeshCount += Cards.bCardBudgetLimited ? 1 : 0;
            }
            else
            {
                ++RuntimeLumenCardFailureCount;
                UE_LOG(LogTemp, Warning, TEXT("Runtime Lumen cards unavailable: %s, revision=%s"),
                    Sh3dRuntimeLumenCards::StatusName(Cards.Status), *OutGroup.Revision);
            }
        }
        ++StaticMeshResourceBuildCount;
        if (StaticMesh->bSupportRayTracing)
        {
            ++RayTracingGeometryBuildCount;
        }

        UStaticMeshComponent* Component = NewObject<UStaticMeshComponent>(this);
        Component->SetupAttachment(Parent);
        Component->SetStaticMesh(StaticMesh);
        Component->SetMobility(
            bDynamic ? EComponentMobility::Movable : EComponentMobility::Static);
        Component->SetCollisionEnabled(ECollisionEnabled::NoCollision);
        Component->SetGenerateOverlapEvents(false);
        Component->SetCanEverAffectNavigation(false);
        Component->SetCastShadow(bCastsShadow);
        Component->SetAffectDynamicIndirectLighting(bStandardShadow);
        Component->SetAffectDistanceFieldLighting(bStandardShadow);
        if (Policy == ESh3dMeshShadowPolicy::RayTranslucentTransmission)
        {
            // Only the RT opacity-visibility pass may attenuate this surface;
            // contact/volume/distance-field paths would make opaque blockers.
            Component->bCastContactShadow = false;
            Component->bCastVolumetricTranslucentShadow = false;
        }
        Component->bDisallowNanite = true;
        Component->RegisterComponent();
        OutGroup.Components.Add(Component);
        OutGroup.ShadowPolicies.Add(static_cast<uint8>(Policy));
        OutGroup.SectionCount += BatchSectionCount;
        OutGroup.TriangleCount += BatchTriangleCount;
    };

    // Preserve the legacy two batches. The opt-in diagnostic adds a third
    // typed, non-thin transmission class without mixing glass into it.
    // Each shadow class of one home object is a single runtime build and draw
    // primitive, which keeps the draw call count close to the previous
    // whole-scene batches while making an edit rebuild only the object that
    // actually changed.
    BuildBatch(ESh3dMeshShadowPolicy::StandardShadow);
    if (bBuildSucceeded)
    {
        BuildBatch(ESh3dMeshShadowPolicy::LegacyNoShadow);
    }
    if (bBuildSucceeded && bRayTranslucentShadowTrial)
    {
        BuildBatch(ESh3dMeshShadowPolicy::RayTranslucentTransmission);
    }
    return bBuildSucceeded;
}

bool ASh3dSceneActor::EnsureVisualAsset(
    const FSh3dVisualAssetDescriptor& Asset,
    USceneComponent* StagingParent,
    const TMap<FString, FSh3dLivePayload>& Payloads,
    FString& OutError)
{
    if (const FSh3dVisualAssetRuntime* Existing = VisualAssetCache.Find(Asset.VisualAssetId))
    {
        if (Existing->GeometryRevision != Asset.GeometryRevision)
        {
            OutError = TEXT("content-addressed Visual Asset changed geometry revision");
            return false;
        }
        ++AssetCacheReuseCount;
        TouchResidentAsset(Asset.VisualAssetId, false);
        return true;
    }
    const FSh3dLivePayload* Geometry = Payloads.Find(Asset.GeometryFile);
    if (Geometry && (Geometry->Kind != ESh3dMappedPayloadKind::GeometryBin
        || Geometry->PayloadSha256 != Asset.GeometryRevision))
    {
        OutError = TEXT("Visual Asset geometry payload was mismatched");
        return false;
    }
    TArray<uint8> ReloadedGeometry;
    FString DiskPath;
    const TArray<uint8>* GeometryBytes = Geometry ? &Geometry->Bytes : nullptr;
    if (!GeometryBytes
        && ReloadAssetSource(
            Asset.GeometryRevision,
            false,
            ReloadedGeometry,
            DiskPath))
    {
        GeometryBytes = &ReloadedGeometry;
        ++AssetCacheReloadCount;
        LastReloadedAssetIds.Add(Asset.VisualAssetId);
    }
    if (!GeometryBytes)
    {
        OutError = TEXT("Visual Asset geometry payload and session cache entry were unavailable");
        return false;
    }
    if (Geometry)
    {
        PersistAssetSource(
            Asset.GeometryRevision,
            false,
            Geometry->Bytes,
            DiskPath);
    }
    for (const TSharedPtr<FJsonValue>& SectionValue : Asset.Sections)
    {
        const TSharedPtr<FJsonObject> Section = SectionValue.IsValid()
            ? SectionValue->AsObject()
            : nullptr;
        const TSharedPtr<FJsonObject> Material = Section.IsValid()
            ? OptionalObjectField(Section, TEXT("material"))
            : nullptr;
        FString TextureFile;
        if (Material.IsValid()
            && Material->TryGetStringField(TEXT("texture_file"), TextureFile)
            && !TextureFile.IsEmpty())
        {
            const FSh3dLivePayload* Texture = Payloads.Find(TextureFile);
            const FString CacheKey = FString::Printf(TEXT("live:%s"), *TextureFile);
            if ((!Texture || Texture->Kind != ESh3dMappedPayloadKind::TexturePng)
                && !RuntimeTextureCache.Contains(CacheKey))
            {
                OutError = TEXT("Visual Asset texture payload was unavailable or had the wrong kind");
                return false;
            }
        }
    }
    const uint64 StaticBuildsBefore = StaticMeshResourceBuildCount;
    const uint64 MaterialBuildsBefore = MaterialResourceBuildCount;
    const uint64 RayTracingBuildsBefore = RayTracingGeometryBuildCount;
    FSh3dMeshGroup Built;
    if (!BuildMeshGroup(
            Built,
            StagingParent,
            Asset.GeometryRevision,
            true,
            Asset.Sections,
            *GeometryBytes))
    {
        DestroyGroup(Built);
        OutError = TEXT("Unreal could not build the Visual Asset local geometry");
        return false;
    }
    FSh3dVisualAssetRuntime Runtime;
    Runtime.GeometryRevision = Asset.GeometryRevision;
    Runtime.Sections = Asset.Sections;
    Runtime.SectionCount = Built.SectionCount;
    Runtime.TriangleCount = Built.TriangleCount;
    Runtime.StaticMeshResourceBuilds = StaticMeshResourceBuildCount - StaticBuildsBefore;
    Runtime.MaterialResourceBuilds = MaterialResourceBuildCount - MaterialBuildsBefore;
    Runtime.RayTracingGeometryBuilds = RayTracingGeometryBuildCount - RayTracingBuildsBefore;
    for (int32 Index = 0; Index < Built.Components.Num(); ++Index)
    {
        UActorComponent* Component = Built.Components[Index];
        if (UStaticMeshComponent* MeshComponent = Cast<UStaticMeshComponent>(Component))
        {
            if (UStaticMesh* Mesh = MeshComponent->GetStaticMesh())
            {
                Runtime.Meshes.Add(Mesh);
                Runtime.CastShadow.Add(MeshComponent->CastShadow ? 1 : 0);
                Runtime.ShadowPolicies.Add(Built.ShadowPolicies[Index]);
            }
        }
    }
    DestroyGroup(Built);
    if (Runtime.Meshes.IsEmpty())
    {
        OutError = TEXT("Visual Asset produced no usable static mesh resource");
        return false;
    }
    uint64 EstimatedGpuBytes = 0;
    for (UStaticMesh* Mesh : Runtime.Meshes)
    {
        if (Mesh)
        {
            EstimatedGpuBytes += Mesh->GetResourceSizeBytes(EResourceSizeMode::EstimatedTotal);
        }
    }
    EstimatedGpuBytes = FMath::Max<uint64>(EstimatedGpuBytes, GeometryBytes->Num());
    VisualAssetCache.Add(Asset.VisualAssetId, MoveTemp(Runtime));
    RecordResidentAsset(Asset.VisualAssetId, false, EstimatedGpuBytes, DiskPath);
    return true;
}

bool ASh3dSceneActor::CreateSceneObject(
    const FSh3dSceneObjectDescriptor& Descriptor,
    USceneComponent* StagingParent,
    FSh3dSceneObjectRuntime& OutRuntime,
    FString& OutError)
{
    const FSh3dVisualAssetRuntime* Asset = VisualAssetCache.Find(Descriptor.VisualAssetId);
    if (!Asset)
    {
        OutError = TEXT("Scene Object referenced an unavailable Visual Asset");
        return false;
    }
    USceneComponent* ObjectRoot = NewObject<USceneComponent>(this);
    ObjectRoot->SetupAttachment(StagingParent);
    ObjectRoot->SetMobility(EComponentMobility::Movable);
    ObjectRoot->SetRelativeTransform(Descriptor.Transform.ToTransform());
    ObjectRoot->SetVisibility(Descriptor.bVisible, true);
    ObjectRoot->RegisterComponent();
    OutRuntime.Root = ObjectRoot;
    OutRuntime.VisualAssetId = Descriptor.VisualAssetId;
    OutRuntime.GeometryRevision = Asset->GeometryRevision;
    OutRuntime.SectionCount = Asset->SectionCount;
    OutRuntime.TriangleCount = Asset->TriangleCount;
    const bool bWall = Descriptor.SceneObjectId.StartsWith(TEXT("architecture:wall:"));
    for (int32 Index = 0; Index < Asset->Meshes.Num(); ++Index)
    {
        UStaticMeshComponent* Component = NewObject<UStaticMeshComponent>(this);
        Component->SetupAttachment(ObjectRoot);
        Component->SetStaticMesh(Asset->Meshes[Index]);
        Component->SetMobility(EComponentMobility::Movable);
        Component->SetCollisionEnabled(ECollisionEnabled::NoCollision);
        Component->SetGenerateOverlapEvents(false);
        Component->SetCanEverAffectNavigation(false);
        const bool bCastsShadow = Asset->CastShadow.IsValidIndex(Index)
            && Asset->CastShadow[Index] != 0;
        const ESh3dMeshShadowPolicy Policy = Asset->ShadowPolicies.IsValidIndex(Index)
            ? static_cast<ESh3dMeshShadowPolicy>(Asset->ShadowPolicies[Index])
            : bCastsShadow ? ESh3dMeshShadowPolicy::StandardShadow : ESh3dMeshShadowPolicy::LegacyNoShadow;
        const bool bStandardShadow = Policy == ESh3dMeshShadowPolicy::StandardShadow;
        Component->SetCastShadow(bCastsShadow);
        Component->SetAffectDynamicIndirectLighting(bStandardShadow);
        Component->SetAffectDistanceFieldLighting(bStandardShadow);
        if (Policy == ESh3dMeshShadowPolicy::RayTranslucentTransmission)
        {
            Component->bCastContactShadow = false;
            Component->bCastVolumetricTranslucentShadow = false;
        }
        Component->bDisallowNanite = true;
        Component->SetVisibility(Descriptor.bVisible);
        const bool bTrace = Descriptor.SceneObjectId.StartsWith(TEXT("architecture:wall-trace:"));
        if (bTrace)
        {
            Component->SetCastShadow(false);
            Component->SetAffectDynamicIndirectLighting(false);
            Component->SetAffectDistanceFieldLighting(false);
            Component->SetVisibleInRayTracing(false);
            Component->bVisibleInReflectionCaptures = false;
            Component->bVisibleInRealTimeSkyCaptures = false;
        }
        if (bWall)
        {
            // The camera copy may fade or become wireframe. It must never
            // change the geometry or materials seen by light rays.
            Component->SetCastShadow(false);
            Component->SetAffectDynamicIndirectLighting(false);
            Component->SetAffectDistanceFieldLighting(false);
            Component->SetVisibleInRayTracing(false);
            Component->bVisibleInReflectionCaptures = false;
            Component->bVisibleInRealTimeSkyCaptures = false;

            UStaticMeshComponent* Lighting = NewObject<UStaticMeshComponent>(this);
            Lighting->SetupAttachment(ObjectRoot);
            Lighting->SetStaticMesh(Asset->Meshes[Index]);
            Lighting->SetMobility(EComponentMobility::Movable);
            Lighting->SetCollisionEnabled(ECollisionEnabled::NoCollision);
            Lighting->SetGenerateOverlapEvents(false);
            Lighting->SetCanEverAffectNavigation(false);
            Lighting->SetCastShadow(bCastsShadow);
            Lighting->SetCastHiddenShadow(bCastsShadow && Descriptor.bVisible);
            Lighting->SetAffectDynamicIndirectLighting(bStandardShadow);
            Lighting->SetAffectIndirectLightingWhileHidden(bStandardShadow && Descriptor.bVisible);
            Lighting->SetAffectDistanceFieldLighting(bStandardShadow);
            if (Policy == ESh3dMeshShadowPolicy::RayTranslucentTransmission)
            {
                Lighting->bCastContactShadow = false;
                Lighting->bCastVolumetricTranslucentShadow = false;
            }
            Lighting->SetVisibleInRayTracing(Descriptor.bVisible);
            Lighting->bDisallowNanite = true;
            Lighting->SetVisibility(Descriptor.bVisible);
            // Keep RenderInMainPass enabled: Unreal excludes the mesh from
            // hardware ray tracing otherwise. HiddenInGame hides camera/depth
            // draws while the two hidden-lighting flags retain shadows and GI.
            Lighting->SetHiddenInGame(true);
            Lighting->RegisterComponent();
            OutRuntime.WallLightingComponents.Add(Lighting);
        }
        Component->RegisterComponent();
        OutRuntime.Components.Add(Component);
    }
    ApplyWallViewVisibility(OutRuntime, Descriptor);
    return true;
}

bool ASh3dSceneActor::InstallMaterialBinding(
    const FSh3dMaterialBindingDescriptor& Descriptor,
    FSh3dSceneObjectRuntime& SceneObject,
    FSh3dMaterialBindingRuntime& OutRuntime,
    FString& OutError)
{
    const FSh3dVisualAssetRuntime* Asset = VisualAssetCache.Find(SceneObject.VisualAssetId);
    if (!Asset || !Asset->Sections.IsValidIndex(static_cast<int32>(Descriptor.SectionIndex)))
    {
        OutError = TEXT("Material Binding referenced an unavailable Visual Asset section");
        return false;
    }
    FSh3dMaterialShaderFamily SectionFamily;
    if (!ReadMaterialFamily(Asset->Sections[Descriptor.SectionIndex]->AsObject(), SectionFamily)
        || !(SectionFamily == Descriptor.Family))
    {
        OutError = TEXT("Material Binding family did not match its Visual Asset section");
        return false;
    }
    TSet<uint8> PresentPolicies;
    const bool bTypedFamily = OptionalObjectField(
        Asset->Sections[Descriptor.SectionIndex]->AsObject(), TEXT("family")).IsValid();
    const ESh3dMeshShadowPolicy BindingPolicy = MeshShadowPolicy(Descriptor.Family, bTypedFamily);
    int32 MaterialSlot = 0;
    for (int32 Index = 0; Index < Asset->Sections.Num(); ++Index)
    {
        FSh3dMaterialShaderFamily CandidateFamily;
        if (!ReadMaterialFamily(Asset->Sections[Index]->AsObject(), CandidateFamily))
        {
            OutError = TEXT("Visual Asset section family became unavailable");
            return false;
        }
        const bool bCandidateTyped = OptionalObjectField(Asset->Sections[Index]->AsObject(), TEXT("family")).IsValid();
        const ESh3dMeshShadowPolicy CandidatePolicy = MeshShadowPolicy(CandidateFamily, bCandidateTyped);
        PresentPolicies.Add(static_cast<uint8>(CandidatePolicy));
        if (Index < static_cast<int32>(Descriptor.SectionIndex)
            && CandidatePolicy == BindingPolicy)
        {
            ++MaterialSlot;
        }
    }
    int32 ComponentIndex = 0;
    for (uint8 Policy = 0; Policy < static_cast<uint8>(BindingPolicy); ++Policy)
    {
        ComponentIndex += PresentPolicies.Contains(Policy) ? 1 : 0;
    }
    if (!SceneObject.Components.IsValidIndex(ComponentIndex))
    {
        OutError = TEXT("Material Binding could not resolve its per-object mesh component");
        return false;
    }
    UStaticMeshComponent* Component = SceneObject.Components[ComponentIndex];
    if (!Component || MaterialSlot >= Component->GetNumMaterials())
    {
        OutError = TEXT("Material Binding resolved outside its component material slots");
        return false;
    }
    if (!Descriptor.State.TextureAssetId.IsEmpty()
        && !TextureVisualAssetCache.Contains(Descriptor.State.TextureAssetId))
    {
        OutError = TEXT("Material Binding referenced an unavailable Texture Visual Asset");
        return false;
    }
    UMaterialInterface* Parent = LoadObject<UMaterialInterface>(
        nullptr,
        *MaterialFamilyAssetPath(Descriptor.Family, bTypedFamily));
    if (!Parent)
    {
        OutError = TEXT("precompiled Material Shader Family asset was unavailable");
        return false;
    }
    UMaterialInstanceDynamic* Material = UMaterialInstanceDynamic::Create(Parent, this);
    if (!Material)
    {
        OutError = TEXT("Unreal could not create a per-object material instance");
        return false;
    }
    ++MaterialResourceBuildCount;
    ApplyMaterialState(*Material, Descriptor.State);
    if (SceneObject.WallLightingComponents.IsValidIndex(ComponentIndex))
    {
        UMaterialInstanceDynamic* LightingMaterial = UMaterialInstanceDynamic::Create(Parent, this);
        if (!LightingMaterial)
        {
            OutError = TEXT("Unreal could not create the wall lighting material");
            return false;
        }
        ++MaterialResourceBuildCount;
        ApplyMaterialState(*LightingMaterial, Descriptor.State);
        SceneObject.WallLightingComponents[ComponentIndex]->SetMaterial(MaterialSlot, LightingMaterial);
        OutRuntime.WallLightingMaterial = LightingMaterial;
    }
    Component->SetMaterial(MaterialSlot, Material);
    OutRuntime.Material = Material;
    OutRuntime.Component = Component;
    OutRuntime.MaterialSlot = MaterialSlot;
    OutRuntime.Descriptor = Descriptor;
    OutRuntime.bTypedShaderFamily = bTypedFamily;
    ApplyEnvironmentMaterialOverrides(OutRuntime);
    ApplyEnvironmentDrawingMode(OutRuntime);
    return true;
}

void ASh3dSceneActor::ApplyMaterialState(
    UMaterialInstanceDynamic& Material,
    const FSh3dMaterialState& State)
{
    UTexture2D* Texture = State.TextureAssetId.IsEmpty()
        ? nullptr
        : TextureVisualAssetCache.FindRef(State.TextureAssetId);
    Sh3dMaterialRuntime::ApplyState(Material, State, Texture);
    // Normal/PBR maps are linear data; authored emission is sampled as sRGB color.
    const TCHAR* Maps[] = {TEXT("normal"), TEXT("roughness"), TEXT("metallic"), TEXT("ao"), TEXT("height"), TEXT("emissive")};
    const TCHAR* Parameters[] = {TEXT("NormalTexture"), TEXT("RoughnessTexture"), TEXT("MetallicTexture"), TEXT("OcclusionTexture"), TEXT("HeightTexture"), TEXT("EmissiveTexture")};
    const TCHAR* Uses[] = {TEXT("UseNormalTexture"), TEXT("UseRoughnessTexture"), TEXT("UseMetallicTexture"), TEXT("UseOcclusionTexture"), TEXT("UseHeightTexture"), TEXT("UseEmissiveTexture")};
    for (int32 Index = 0; Index < UE_ARRAY_COUNT(Maps); ++Index)
    {
        UTexture2D* Technical = nullptr;
        if (const FString* Id = State.TechnicalTextureAssetIds.Find(Maps[Index]))
        {
            const FString CacheKey = FString::Printf(TEXT("finish:%s:%s"), Maps[Index], **Id);
            Technical = RuntimeTextureCache.FindRef(CacheKey);
            if (!Technical)
            {
                TArray<uint8> Bytes;
                FString DiskPath;
                if (ReloadAssetSource(*Id, true, Bytes, DiskPath))
                {
                    const bool bEmissive = FCString::Strcmp(Maps[Index], TEXT("emissive")) == 0;
                    Technical = Sh3dRuntimeTexture::FromBuffer(Bytes, bEmissive, Index == 0);
                    if (Technical)
                    {
                        RuntimeTextures.Add(Technical);
                        RuntimeTextureCache.Add(CacheKey, Technical);
                    }
                }
            }
        }
        Material.SetScalarParameterValue(Uses[Index], Technical ? 1.0f : 0.0f);
        if (Technical) Material.SetTextureParameterValue(Parameters[Index], Technical);
    }
    Material.SetScalarParameterValue(TEXT("MetallicRoughnessPacked"), State.bMetallicRoughnessPacked ? 1.0f : 0.0f);
}

bool ASh3dSceneActor::CacheTextureVisualAssets(
    const TArray<FSh3dTextureVisualAssetDescriptor>& TextureAssets,
    const TMap<FString, FSh3dLivePayload>& Payloads,
    FString& OutError)
{
    for (const FSh3dTextureVisualAssetDescriptor& Descriptor : TextureAssets)
    {
        if (const FSh3dTextureVisualAssetDescriptor* Existing =
                TextureVisualAssetDescriptors.Find(Descriptor.TextureAssetId))
        {
            if (Existing->TextureRevision != Descriptor.TextureRevision
                || Existing->TextureFile != Descriptor.TextureFile)
            {
                OutError = TEXT("content-addressed Texture Visual Asset changed identity fields");
                return false;
            }
            ++TextureVisualAssetReuseCount;
            ++AssetCacheReuseCount;
            if (!EnsureTextureVisualAssetResident(Descriptor.TextureAssetId, OutError))
            {
                return false;
            }
            continue;
        }
        const FSh3dLivePayload* Payload = Payloads.Find(Descriptor.TextureFile);
        if (Payload && (Payload->Kind != ESh3dMappedPayloadKind::TexturePng
            || Payload->PayloadSha256 != Descriptor.TextureRevision))
        {
            OutError = TEXT("Texture Visual Asset payload was mismatched");
            return false;
        }
        TArray<uint8> ReloadedTexture;
        FString DiskPath;
        const TArray<uint8>* TextureBytes = Payload ? &Payload->Bytes : nullptr;
        if (!TextureBytes
            && ReloadAssetSource(
                Descriptor.TextureRevision,
                true,
                ReloadedTexture,
                DiskPath))
        {
            TextureBytes = &ReloadedTexture;
            ++AssetCacheReloadCount;
            LastReloadedAssetIds.Add(Descriptor.TextureAssetId);
        }
        if (!TextureBytes)
        {
            OutError = TEXT("Texture Visual Asset payload and session cache entry were unavailable");
            return false;
        }
        if (Payload)
        {
            PersistAssetSource(
                Descriptor.TextureRevision,
                true,
                Payload->Bytes,
                DiskPath);
        }
        const FString CacheKey = FString::Printf(TEXT("live:%s"), *Descriptor.TextureFile);
        UTexture2D* Texture = RuntimeTextureCache.FindRef(CacheKey);
        if (!Texture)
        {
            Texture = Sh3dRuntimeTexture::FromBuffer(*TextureBytes);
            if (Texture)
            {
                ++TextureVisualAssetDecodeCount;
            }
        }
        else
        {
            ++TextureVisualAssetReuseCount;
        }
        if (!Texture)
        {
            OutError = TEXT("Unreal could not decode a Texture Visual Asset PNG");
            return false;
        }
        Texture->SRGB = true;
        if (!RuntimeTextureCache.Contains(CacheKey))
        {
            RuntimeTextures.Add(Texture);
            RuntimeTextureCache.Add(CacheKey, Texture);
        }
        TextureVisualAssetCache.Add(Descriptor.TextureAssetId, Texture);
        TextureVisualAssetDescriptors.Add(Descriptor.TextureAssetId, Descriptor);
        const uint64 EstimatedGpuBytes = FMath::Max<uint64>(
            Texture->GetResourceSizeBytes(EResourceSizeMode::EstimatedTotal),
            TextureBytes->Num());
        RecordResidentAsset(
            Descriptor.TextureAssetId,
            true,
            EstimatedGpuBytes,
            DiskPath);
    }
    return true;
}

bool ASh3dSceneActor::EnsureTextureVisualAssetResident(
    const FString& TextureAssetId,
    FString& OutError)
{
    if (TextureVisualAssetCache.Contains(TextureAssetId))
    {
        TouchResidentAsset(TextureAssetId, true);
        return true;
    }
    const FSh3dTextureVisualAssetDescriptor* Descriptor =
        TextureVisualAssetDescriptors.Find(TextureAssetId);
    if (!Descriptor)
    {
        OutError = TEXT("Texture Visual Asset descriptor was unavailable for cache reload");
        return false;
    }
    TArray<uint8> Bytes;
    FString DiskPath;
    if (!ReloadAssetSource(
            Descriptor->TextureRevision,
            true,
            Bytes,
            DiskPath))
    {
        OutError = TEXT("Texture Visual Asset session cache entry was unavailable or corrupt");
        return false;
    }
    UTexture2D* Texture = Sh3dRuntimeTexture::FromBuffer(Bytes);
    if (!Texture)
    {
        OutError = TEXT("Unreal could not decode a cached Texture Visual Asset PNG");
        return false;
    }
    Texture->SRGB = true;
    const FString CacheKey = FString::Printf(TEXT("live:%s"), *Descriptor->TextureFile);
    RuntimeTextures.Add(Texture);
    RuntimeTextureCache.Add(CacheKey, Texture);
    TextureVisualAssetCache.Add(TextureAssetId, Texture);
    ++TextureVisualAssetDecodeCount;
    ++AssetCacheReloadCount;
    LastReloadedAssetIds.Add(TextureAssetId);
    RecordResidentAsset(
        TextureAssetId,
        true,
        FMath::Max<uint64>(
            Texture->GetResourceSizeBytes(EResourceSizeMode::EstimatedTotal),
            Bytes.Num()),
        DiskPath);
    return true;
}

TSet<FString> ASh3dSceneActor::CachedTextureVisualAssetIds() const
{
    TSet<FString> Result;
    for (const TPair<FString, TObjectPtr<UTexture2D>>& Entry : TextureVisualAssetCache)
    {
        if (Entry.Value)
        {
            Result.Add(Entry.Key);
        }
    }
    return Result;
}

FString ASh3dSceneActor::AssetCachePath(const FString& Digest, bool bTexture) const
{
    if (SessionDirectory.IsEmpty()
        || !Sh3dLiveBridgeProtocol::IsLowerHex(Digest, 64))
    {
        return FString();
    }
    return FPaths::Combine(
        SessionDirectory,
        TEXT("asset-cache"),
        Digest + (bTexture ? TEXT(".png") : TEXT(".geometry.bin")));
}

bool ASh3dSceneActor::PersistAssetSource(
    const FString& Digest,
    bool bTexture,
    const TArray<uint8>& Bytes,
    FString& OutPath)
{
    OutPath = AssetCachePath(Digest, bTexture);
    if (OutPath.IsEmpty() || Bytes.IsEmpty())
    {
        return false;
    }
    IFileManager& Files = IFileManager::Get();
    if (Files.FileExists(*OutPath))
    {
        return true;
    }
    if (!Files.MakeDirectory(*FPaths::GetPath(OutPath), true)
        || !FFileHelper::SaveArrayToFile(Bytes, *OutPath))
    {
        OutPath.Reset();
        return false;
    }
    AssetCacheDiskBytes += Bytes.Num();
    return true;
}

bool ASh3dSceneActor::ReloadAssetSource(
    const FString& Digest,
    bool bTexture,
    TArray<uint8>& OutBytes,
    FString& OutPath) const
{
    OutPath = AssetCachePath(Digest, bTexture);
    if (OutPath.IsEmpty() || !FFileHelper::LoadFileToArray(OutBytes, *OutPath)
        || OutBytes.IsEmpty() || OutBytes.Num() > MAX_uint32)
    {
        OutBytes.Reset();
        return false;
    }
    FString VerifiedDigest;
    if (!Sh3dLiveBridgeProtocol::ComputeSha256(OutBytes, VerifiedDigest)
        || VerifiedDigest != Digest)
    {
        OutBytes.Reset();
        return false;
    }
    return true;
}

void ASh3dSceneActor::RecordResidentAsset(
    const FString& AssetId,
    bool bTexture,
    uint64 EstimatedGpuBytes,
    const FString& DiskPath)
{
    const FString Key = FString(bTexture ? TEXT("texture:") : TEXT("mesh:")) + AssetId;
    FSh3dAssetResidency& Entry = AssetResidency.FindOrAdd(Key);
    AssetCacheResidentBytes -= FMath::Min(
        AssetCacheResidentBytes,
        Entry.EstimatedGpuBytes);
    Entry.EstimatedGpuBytes = EstimatedGpuBytes;
    Entry.LastUse = ++AssetCacheClock;
    Entry.DiskPath = DiskPath;
    Entry.bTexture = bTexture;
    AssetCacheResidentBytes += EstimatedGpuBytes;
}

void ASh3dSceneActor::TouchResidentAsset(const FString& AssetId, bool bTexture)
{
    const FString Key = FString(bTexture ? TEXT("texture:") : TEXT("mesh:")) + AssetId;
    if (FSh3dAssetResidency* Entry = AssetResidency.Find(Key))
    {
        Entry->LastUse = ++AssetCacheClock;
    }
}

TSet<FString> ASh3dSceneActor::PinnedAssetKeys() const
{
    TSet<FString> Result;
    for (const TPair<FString, FSh3dSceneObjectRuntime>& Entry : SceneObjects)
    {
        Result.Add(FString::Printf(TEXT("mesh:%s"), *Entry.Value.VisualAssetId));
    }
    for (const TPair<FString, FSh3dMaterialBindingRuntime>& Entry : MaterialBindings)
    {
        const FString& TextureAssetId = Entry.Value.Descriptor.State.TextureAssetId;
        if (!TextureAssetId.IsEmpty())
        {
            Result.Add(FString::Printf(TEXT("texture:%s"), *TextureAssetId));
        }
    }
    return Result;
}

void ASh3dSceneActor::EnforceAssetCacheBudget()
{
    LastEvictedAssetIds.Reset();
    const TSet<FString> Pinned = PinnedAssetKeys();
    while (AssetCacheResidentBytes > AssetCacheBudgetBytes)
    {
        FString CandidateKey;
        uint64 CandidateUse = MAX_uint64;
        for (const TPair<FString, FSh3dAssetResidency>& Entry : AssetResidency)
        {
            if (Entry.Value.EstimatedGpuBytes > 0 && !Pinned.Contains(Entry.Key)
                && Entry.Value.LastUse < CandidateUse)
            {
                CandidateKey = Entry.Key;
                CandidateUse = Entry.Value.LastUse;
            }
        }
        if (CandidateKey.IsEmpty())
        {
            break;
        }
        FSh3dAssetResidency& Residency = AssetResidency.FindChecked(CandidateKey);
        const FString AssetId = CandidateKey.Mid(CandidateKey.Find(TEXT(":")) + 1);
        if (Residency.bTexture)
        {
            if (const FSh3dTextureVisualAssetDescriptor* Descriptor =
                    TextureVisualAssetDescriptors.Find(AssetId))
            {
                const FString CacheKey = FString::Printf(
                    TEXT("live:%s"),
                    *Descriptor->TextureFile);
                if (UTexture2D* Texture = TextureVisualAssetCache.FindRef(AssetId))
                {
                    RuntimeTextures.Remove(Texture);
                }
                RuntimeTextureCache.Remove(CacheKey);
            }
            TextureVisualAssetCache.Remove(AssetId);
        }
        else
        {
            VisualAssetCache.Remove(AssetId);
        }
        AssetCacheResidentBytes -= FMath::Min(
            AssetCacheResidentBytes,
            Residency.EstimatedGpuBytes);
        Residency.EstimatedGpuBytes = 0;
        ++AssetCacheEvictionCount;
        LastEvictedAssetIds.Add(AssetId);
    }
}

bool ASh3dSceneActor::ShouldSuppressSyntheticDirectionalFill(
    const FSh3dLightDescriptor& Descriptor) const
{
    if (!bLumenHitLightingActive || bLegacyDirectionalFill
        || Descriptor.Kind != ESh3dLightKind::Directional)
    {
        return false;
    }
    // These four reserved scene nodes are the legacy shadowless global fills.
    // Preserve their descriptor identities for live updates while the physical
    // sun, occluded skylight and Lumen supply native illumination.
    return Descriptor.LightId == TEXT("scene-light:directional:0")
        || Descriptor.LightId == TEXT("scene-light:directional:1")
        || Descriptor.LightId == TEXT("scene-light:directional:2")
        || Descriptor.LightId == TEXT("scene-light:directional:3");
}

bool ASh3dSceneActor::CreateLiveLight(
    const FSh3dLightDescriptor& Descriptor,
    FSh3dLightRuntime& OutRuntime,
    bool bInitiallyVisible,
    FString& OutError)
{
    OutRuntime.Descriptor = Descriptor;
    if (Descriptor.Kind == ESh3dLightKind::Ambient || ShouldSuppressSyntheticDirectionalFill(Descriptor))
    {
        return true;
    }
    if (Descriptor.Kind == ESh3dLightKind::Directional)
    {
        UDirectionalLightComponent* Light = NewObject<UDirectionalLightComponent>(this);
        if (!Light)
        {
            OutError = TEXT("Unreal could not create a stable directional light component");
            return false;
        }
        Light->SetupAttachment(SceneRoot);
        Light->SetMobility(EComponentMobility::Movable);
        Light->SetAtmosphereSunLight(false);
        Light->SetForwardShadingPriority(0);
        Light->SetCastShadows(false);
        Light->SetVolumetricScatteringIntensity(0.0f);
        Light->RegisterComponent();
        OutRuntime.Component = Light;
    }
    else
    {
        UPointLightComponent* Light = NewObject<UPointLightComponent>(this);
        if (!Light)
        {
            OutError = TEXT("Unreal could not create a stable point light component");
            return false;
        }
        Light->SetupAttachment(SceneRoot);
        Light->SetMobility(EComponentMobility::Movable);
        Light->SetIntensityUnits(ELightUnits::Lumens);
        Light->SetCastShadows(bPointLightShadowsEnabled);
        Light->SetVolumetricScatteringIntensity(bVolumetricEffectsEnabled ? 1.0f : 0.0f);
        Light->RegisterComponent();
        OutRuntime.Component = Light;
    }
    ApplyLiveLightParameters(OutRuntime);
    if (OutRuntime.Component)
    {
        OutRuntime.Component->SetVisibility(bInitiallyVisible && Descriptor.bVisible);
    }
    return true;
}

void ASh3dSceneActor::ApplyLiveLightParameters(FSh3dLightRuntime& Runtime)
{
    ULightComponent* Component = Runtime.Component;
    if (!Component)
    {
        return;
    }
    const FSh3dLightDescriptor& Descriptor = Runtime.Descriptor;
    Component->SetLightColor(Descriptor.ColorLinear);
    Component->SetVisibility(Descriptor.bVisible);
    if (UDirectionalLightComponent* Directional = Cast<UDirectionalLightComponent>(Component))
    {
        const FVector Travel = Descriptor.Direction.Get(-FVector::UpVector).GetSafeNormal();
        Directional->SetRelativeRotation(
            (Travel.IsNearlyZero() ? -FVector::UpVector : Travel).Rotation());
        Directional->SetIntensity(0.55f * Descriptor.Intensity);
    }
    else if (UPointLightComponent* Point = Cast<UPointLightComponent>(Component))
    {
        Point->SetRelativeLocation(Descriptor.PositionCm.Get(FVector::ZeroVector));
        Point->SetIntensity(1800.0f * Descriptor.Intensity);
        Point->SetSourceRadius(FMath::Max(
            Descriptor.SourceRadiusCm.Get(4.0f),
            0.0f));
        Point->SetAttenuationRadius(FMath::Clamp(
            Descriptor.AttenuationRadiusCm.Get(800.0f),
            1.0f,
            10000000.0f));
    }
}

bool ASh3dSceneActor::ConfigureLiveLights(
    const TArray<FSh3dLightDescriptor>& Lights,
    FString& OutError)
{
    TMap<FString, FSh3dLightRuntime> Staged;
    for (const FSh3dLightDescriptor& Descriptor : Lights)
    {
        FSh3dLightRuntime& Runtime = Staged.Add(Descriptor.LightId);
        if (!CreateLiveLight(Descriptor, Runtime, false, OutError))
        {
            for (TPair<FString, FSh3dLightRuntime>& Entry : Staged)
            {
                if (Entry.Value.Component)
                {
                    Entry.Value.Component->DestroyComponent();
                }
            }
            return false;
        }
    }
    ClearLights();
    StableLights = MoveTemp(Staged);
    for (TPair<FString, FSh3dLightRuntime>& Entry : StableLights)
    {
        if (Entry.Value.Component)
        {
            LightComponents.Add(Entry.Value.Component);
            Entry.Value.Component->SetVisibility(Entry.Value.Descriptor.bVisible);
        }
    }
    LightCount = StableLights.Num();
    RefreshAmbientLighting();
    return true;
}

void ASh3dSceneActor::RefreshAmbientLighting()
{
    if (!EnvironmentSkyLight)
    {
        return;
    }
    FSh3dEnvironmentState Environment;
    if (!EnvironmentStateStore.Find(Environment))
    {
        return;
    }
    FLinearColor Emitted = FLinearColor::Black;
    for (const TPair<FString, FSh3dLightRuntime>& Entry : StableLights)
    {
        const FSh3dLightDescriptor& Light = Entry.Value.Descriptor;
        if (Light.Kind == ESh3dLightKind::Ambient && Light.bVisible)
        {
            Emitted += Light.ColorLinear * Light.Intensity;
        }
    }
    const float Energy = FMath::Max3(Emitted.R, Emitted.G, Emitted.B);
    const FLinearColor Tint = Energy > UE_SMALL_NUMBER
        ? FLinearColor(Emitted.R / Energy, Emitted.G / Energy, Emitted.B / Energy, 1.0f)
        : FLinearColor::White;
    EnvironmentSkyLight->SetLightColor(Environment.LightColorLinear * Tint);
    EnvironmentSkyLight->SetIntensity(1.0f + Energy);
    if (SkySystem)
    {
        const bool bSkyWasEnabled = SkySystem->IsEnabled();
        SkySystem->Configure(Environment.RealisticSky);
        if (bSkyWasEnabled && !SkySystem->IsEnabled())
        {
            bHasSunState = false;
            ApplyCameraSunState(LastLiveSunState);
            ApplyAdaptiveQuality(bHostQualitySettled || bPrintForcedSettledQuality);
        }
    }
    EnvironmentSkyLight->RecaptureSky();
}

void ASh3dSceneActor::ApplyEnvironmentMaterialOverrides(
    FSh3dMaterialBindingRuntime& Runtime)
{
    if (!Runtime.Material
        || !Runtime.Component
        || !Runtime.Descriptor.SceneObjectId.StartsWith(TEXT("architecture:wall:")))
    {
        return;
    }
    FSh3dEnvironmentState Environment;
    if (!EnvironmentStateStore.Find(Environment))
    {
        return;
    }
    const FSh3dMaterialShaderFamily EffectiveFamily = Sh3dEnvironmentRuntime::WallFamily(
        Runtime.Descriptor.Family,
        Environment);
    const bool bNeedsOverride = !(EffectiveFamily == Runtime.Descriptor.Family);
    if (bNeedsOverride != Runtime.bEnvironmentFamilyOverride)
    {
        UMaterialInterface* Parent = LoadObject<UMaterialInterface>(
            nullptr,
            *MaterialFamilyAssetPath(EffectiveFamily));
        UMaterialInstanceDynamic* Replacement = Parent
            ? UMaterialInstanceDynamic::Create(Parent, this)
            : nullptr;
        if (ensureAlwaysMsgf(
                Replacement,
                TEXT("precompiled wall environment family was unavailable")))
        {
            ++MaterialResourceBuildCount;
            ++EnvironmentWallMaterialBuildCount;
            ApplyMaterialState(*Replacement, Runtime.Descriptor.State);
            Runtime.Component->SetMaterial(Runtime.MaterialSlot, Replacement);
            Runtime.Material = Replacement;
            Runtime.bEnvironmentFamilyOverride = bNeedsOverride;
        }
    }
    Sh3dEnvironmentRuntime::ApplyWallParameters(*Runtime.Material, Environment);
}

void ASh3dSceneActor::ApplyEnvironmentDrawingMode(
    FSh3dMaterialBindingRuntime& Runtime)
{
    if (!Runtime.Material || !Runtime.Component)
    {
        return;
    }
    FSh3dEnvironmentState Environment;
    if (!EnvironmentStateStore.Find(Environment))
    {
        return;
    }
    if (!DrawingModeWireframeMaterial)
    {
        DrawingModeWireframeMaterial = LoadObject<UMaterialInterface>(
            nullptr,
            *Sh3dEnvironmentRuntime::DrawingModeMaterialPath());
    }
    if (ensureAlwaysMsgf(
            DrawingModeWireframeMaterial,
            TEXT("precompiled drawing-mode wireframe material was unavailable")))
    {
        Sh3dEnvironmentRuntime::ApplyDrawingMode(
            *Runtime.Component,
            Runtime.MaterialSlot,
            *Runtime.Material,
            *DrawingModeWireframeMaterial,
            Environment.DrawingMode);
    }
}

void ASh3dSceneActor::ApplyEnvironmentResources(
    const FSh3dEnvironmentState& Environment,
    const TArray<ESh3dEnvironmentResource>& ChangedResources)
{
    const bool bGroundChanged = ChangedResources.Contains(ESh3dEnvironmentResource::Ground);
    const bool bSkyChanged = ChangedResources.Contains(ESh3dEnvironmentResource::Sky);
    const bool bAmbientChanged = ChangedResources.Contains(ESh3dEnvironmentResource::AmbientLighting);
    const bool bWallsChanged = ChangedResources.Contains(ESh3dEnvironmentResource::Walls);
    const bool bDrawingModeChanged = ChangedResources.Contains(ESh3dEnvironmentResource::DrawingMode);
    if (bGroundChanged)
    {
        if (EnvironmentGroundMaterial)
        {
            EnvironmentGroundMaterial->SetVectorParameterValue(
                TEXT("BaseColor"),
                Environment.GroundColorLinear);
        }
        if (EnvironmentSkyLight)
        {
            EnvironmentSkyLight->LowerHemisphereColor = Environment.GroundColorLinear * 0.5f;
        }
    }
    if (bSkyChanged && EnvironmentFog)
    {
        EnvironmentFog->SetFogInscatteringColor(Environment.SkyColorLinear * 0.32f);
        EnvironmentFog->SetDirectionalInscatteringColor(Environment.SkyColorLinear);
    }
    if (bWallsChanged || bDrawingModeChanged)
    {
        for (TPair<FString, FSh3dMaterialBindingRuntime>& Entry : MaterialBindings)
        {
            if (Entry.Value.Material)
            {
                if (bWallsChanged)
                {
                    ApplyEnvironmentMaterialOverrides(Entry.Value);
                }
                ApplyEnvironmentDrawingMode(Entry.Value);
            }
        }
    }
    if (bGroundChanged || bSkyChanged || bAmbientChanged)
    {
        RefreshAmbientLighting();
    }
}

void ASh3dSceneActor::CreateLights(const TArray<TSharedPtr<FJsonValue>>& Lights)
{
    // Sweet Home 3D lights every home with four directional lights plus one
    // ambient light, and the bridge exports all of them. Dropping everything
    // that is not a point light left a home without ceiling lamps with no fill
    // lighting whatsoever, which is why the renderer status reported "0
    // lights" for a scene that shipped five.
    float AmbientEnergy = 0.0f;
    float DirectionalEnergy = 0.0f;
    FVector DirectionalTravel = FVector::ZeroVector;
    FLinearColor DirectionalColor = FLinearColor::Black;
    for (const TSharedPtr<FJsonValue>& LightValue : Lights)
    {
        const TSharedPtr<FJsonObject> Light = LightValue->AsObject();
        if (!Light.IsValid())
        {
            continue;
        }
        const FString Kind = Light->GetStringField(TEXT("kind"));
        const FLinearColor RawColor = ReadColor(
            Light->GetArrayField(TEXT("color_linear")),
            FLinearColor::White);
        const float ColorEnergy = FMath::Max3(RawColor.R, RawColor.G, RawColor.B);
        const FLinearColor NormalizedColor = ColorEnergy > UE_SMALL_NUMBER
            ? FLinearColor(RawColor.R / ColorEnergy, RawColor.G / ColorEnergy, RawColor.B / ColorEnergy)
            : FLinearColor::White;

        if (Kind == TEXT("ambient"))
        {
            AmbientEnergy += ColorEnergy;
            ++LightCount;
            continue;
        }

        if (Kind == TEXT("directional"))
        {
            const TArray<TSharedPtr<FJsonValue>>* DirectionValues = nullptr;
            if (!Light->TryGetArrayField(TEXT("direction"), DirectionValues) || !DirectionValues)
            {
                continue;
            }
            const FVector Travel = ReadVector(*DirectionValues, -FVector::UpVector).GetSafeNormal();
            if (Travel.IsNearlyZero())
            {
                continue;
            }
            DirectionalEnergy += FMath::Max(ColorEnergy, 0.05f);
            DirectionalTravel += Travel * FMath::Max(ColorEnergy, 0.05f);
            DirectionalColor += RawColor;
            ++LightCount;
            continue;
        }

        if (Kind != TEXT("point"))
        {
            continue;
        }
        const TArray<TSharedPtr<FJsonValue>>* PositionValues = nullptr;
        if (!Light->TryGetArrayField(TEXT("position_cm"), PositionValues) || !PositionValues)
        {
            continue;
        }
        UPointLightComponent* PointLight = NewObject<UPointLightComponent>(this);
        PointLight->SetupAttachment(SceneRoot);
        PointLight->SetRelativeLocation(ReadVector(*PositionValues));
        PointLight->SetMobility(EComponentMobility::Movable);
        PointLight->SetLightColor(NormalizedColor);
        PointLight->SetIntensityUnits(ELightUnits::Lumens);
        PointLight->SetIntensity(1800.0f * FMath::Max(ColorEnergy, 0.05f));
        double Radius = 800.0;
        Light->TryGetNumberField(TEXT("attenuation_radius_cm"), Radius);
        PointLight->SetAttenuationRadius(FMath::Clamp(static_cast<float>(Radius), 100.0f, 5000.0f));
        double SourceRadius = 4.0;
        Light->TryGetNumberField(TEXT("source_radius_cm"), SourceRadius);
        PointLight->SetSourceRadius(FMath::Clamp(static_cast<float>(SourceRadius), 0.1f, 100.0f));
        PointLight->SetCastShadows(bPointLightShadowsEnabled);
        PointLight->SetVolumetricScatteringIntensity(bVolumetricEffectsEnabled ? 1.0f : 0.0f);
        PointLight->RegisterComponent();
        LightComponents.Add(PointLight);
        ++LightCount;
    }

    if (DirectionalEnergy > UE_SMALL_NUMBER)
    {
        const float Maximum = FMath::Max3(DirectionalColor.R, DirectionalColor.G, DirectionalColor.B);
        const FLinearColor Normalized = Maximum > UE_SMALL_NUMBER
            ? FLinearColor(
                DirectionalColor.R / Maximum,
                DirectionalColor.G / Maximum,
                DirectionalColor.B / Maximum)
            : FLinearColor::White;
        UDirectionalLightComponent* Fill = NewObject<UDirectionalLightComponent>(this);
        Fill->SetupAttachment(SceneRoot);
        Fill->SetMobility(EComponentMobility::Movable);
        Fill->SetAtmosphereSunLight(false);
        Fill->SetForwardShadingPriority(0);
        Fill->SetRelativeRotation(
            (DirectionalTravel.IsNearlyZero() ? -FVector::UpVector : DirectionalTravel.GetSafeNormal()).Rotation());
        Fill->SetLightColor(Normalized);
        Fill->SetCastShadows(false);
        Fill->SetVolumetricScatteringIntensity(0.0f);
        Fill->SetIntensity(0.55f * DirectionalEnergy);
        Fill->RegisterComponent();
        LightComponents.Add(Fill);
    }

    // The ambient term has no directional equivalent in Unreal; the sky light
    // is where a constant, omnidirectional contribution belongs.
    if (AmbientEnergy > UE_SMALL_NUMBER && EnvironmentSkyLight)
    {
        EnvironmentSkyLight->SetIntensity(1.0f + AmbientEnergy);
    }
    if (EnvironmentSkyLight)
    {
        EnvironmentSkyLight->RecaptureSky();
    }
}

void ASh3dSceneActor::ConfigureRayTranslucentShadowTrial()
{
    bRayTranslucentShadowTrial = FParse::Param(
        FCommandLine::Get(), TEXT("Sh3dRayTranslucentShadowTrial"));
    if (bRayTranslucentShadowTrial)
    {
        // UE 5.8 evaluates accumulated scalar visibility in a separate
        // translucent RT shadow ray. This is attenuation, not angular scattering.
        SetConsoleVariable(TEXT("r.RayTracing.Shadows.Translucency"), 1);
    }
}

void ASh3dSceneActor::ConfigureLinearSunColorTrial()
{
    bLinearSunColorTrial = FParse::Param(FCommandLine::Get(), TEXT("Sh3dLinearSunColorTrial"));
}

void ASh3dSceneActor::ConfigureSolidOpticsTrial()
{
    bSolidOpticsTrial = FParse::Param(FCommandLine::Get(), TEXT("Sh3dSolidOpticsTrial"));
    if (!bSolidOpticsTrial) return;
    SetConsoleVariable(TEXT("r.RayTracedTranslucency.Allowed"), 1);
    SetConsoleVariable(TEXT("r.RayTracedTranslucency.UseRayTracedRefraction"), 1);
    SetConsoleVariable(TEXT("r.RayTracedTranslucency.ForceOpaque"), 0);
    SetConsoleVariable(TEXT("r.RayTracedTranslucency.MaxPrimaryHitEvents"), 8);
    SetConsoleVariable(TEXT("r.RayTracedTranslucency.MaxSecondaryHitEvents"), 4);
}

void ASh3dSceneActor::ConfigurePhysicalNormalTrial()
{
    bPhysicalNormalTrial = FParse::Param(FCommandLine::Get(), TEXT("Sh3dPhysicalNormalTrial"));
}

void ASh3dSceneActor::AppendPhysicalNormalTelemetry(FJsonObject& Status) const
{
    uint64 Eligible = 0;
    uint64 Corrected = 0;
    for (const auto& Entry : MaterialBindings)
    {
        const FSh3dMaterialBindingRuntime& Binding = Entry.Value;
        const auto& Family = Binding.Descriptor.Family;
        if (Family.bTwoSided || (Family.AlphaMode != ESh3dMaterialAlphaMode::Opaque
            && Family.OpticalSurface != ESh3dOpticalSurface::Solid)) continue;
        ++Eligible;
        if (Binding.Material && Binding.Material->GetMaterial()
            && Binding.Material->GetMaterial()->GetName().StartsWith(TEXT("M_SH3D_PhysicalNormal"))) ++Corrected;
    }
    Status.SetBoolField(TEXT("physical_normal_trial"), bPhysicalNormalTrial);
    Status.SetNumberField(TEXT("physical_normal_eligible_bindings"), static_cast<double>(Eligible));
    Status.SetNumberField(TEXT("physical_normal_corrected_parent_bindings"), static_cast<double>(Corrected));
    Status.SetStringField(TEXT("physical_normal_adapter"), TEXT("per-instance inverse-transpose normal; forward UV tangent; existing handedness and engine facing sign; no extra green inversion"));
}

void ASh3dSceneActor::AppendSolidOpticsTelemetry(FJsonObject& Status) const
{
    uint64 SolidBindings = 0;
    uint64 ThinBindings = 0;
    uint64 IorParents = 0;
    for (const auto& Entry : MaterialBindings)
    {
        const FSh3dMaterialBindingRuntime& Binding = Entry.Value;
        if (!Binding.bTypedShaderFamily) continue;
        const ESh3dOpticalSurface Mode = Binding.Descriptor.Family.OpticalSurface;
        if (Mode == ESh3dOpticalSurface::Solid)
        {
            ++SolidBindings;
            if (Binding.Material && Binding.Material->GetMaterial()
                && Binding.Material->GetMaterial()->RefractionMethod == RM_IndexOfRefraction)
            {
                ++IorParents;
            }
        }
        else if (Mode == ESh3dOpticalSurface::Thin) ++ThinBindings;
    }
    const bool bRayGen = GRHISupportsRayTracingShaders;
    const bool bSupported = bRayGen && IsHardwareRayTracingActive() && IsLumenHitLightingActive();
    Status.SetBoolField(TEXT("solid_optics_trial"), bSolidOpticsTrial);
    Status.SetBoolField(TEXT("solid_optics_raygen_supported"), bRayGen);
    Status.SetBoolField(TEXT("solid_optics_runtime_supported"), bSupported);
    Status.SetBoolField(TEXT("solid_optics_ray_translucency_cvar"), ConsoleVariableEnabled(TEXT("r.RayTracedTranslucency.Allowed")));
    Status.SetBoolField(TEXT("solid_optics_ray_refraction_cvar"), ConsoleVariableEnabled(TEXT("r.RayTracedTranslucency.UseRayTracedRefraction")));
    Status.SetBoolField(TEXT("solid_optics_ray_refraction_view"), EnvironmentPostProcess
        && EnvironmentPostProcess->Settings.bOverride_TranslucencyType
        && EnvironmentPostProcess->Settings.TranslucencyType == ETranslucencyType::RayTraced
        && EnvironmentPostProcess->Settings.bOverride_RayTracingTranslucencyUseRayTracedRefraction
        && EnvironmentPostProcess->Settings.RayTracingTranslucencyUseRayTracedRefraction);
    Status.SetNumberField(TEXT("authored_solid_optical_bindings"), static_cast<double>(SolidBindings));
    Status.SetNumberField(TEXT("authored_thin_optical_bindings"), static_cast<double>(ThinBindings));
    Status.SetNumberField(TEXT("authored_ior_refraction_parent_bindings"), static_cast<double>(IorParents));
    Status.SetStringField(TEXT("solid_optics_transport"), bSolidOpticsTrial && bSupported
        ? TEXT("bent triangle-scene rays; alpha throughput; no full Beer or caustic guarantee")
        : TEXT("screen-space IOR approximation; no solid volume transport"));
}

void ASh3dSceneActor::AppendRayTranslucentShadowTelemetry(FJsonObject& Status) const
{
    uint64 EligibleBindings = 0;
    uint64 TransmissionParents = 0;
    uint64 ShadowEnabledBindings = 0;
    TSet<const UStaticMeshComponent*> TransmissionComponents;
    for (const auto& Entry : MaterialBindings)
    {
        const FSh3dMaterialBindingRuntime& Binding = Entry.Value;
        if (!Binding.bTypedShaderFamily
            || Binding.Descriptor.Family.AlphaMode != ESh3dMaterialAlphaMode::Translucent
            || Binding.Descriptor.Family.bThinTranslucent
            || Binding.Descriptor.Family.OpticalSurface != ESh3dOpticalSurface::None)
        {
            continue;
        }
        ++EligibleBindings;
        if (bRayTranslucentShadowTrial && Binding.Material && Binding.Material->GetMaterial()
            && Binding.Material->CastsRayTracedShadows())
        {
            ++TransmissionParents;
            const UStaticMeshComponent* Component = Binding.Component;
            if (Binding.WallLightingMaterial)
            {
                if (const FSh3dSceneObjectRuntime* Object = SceneObjects.Find(Binding.Descriptor.SceneObjectId))
                {
                    const int32 Index = Object->Components.IndexOfByKey(Binding.Component);
                    if (Object->WallLightingComponents.IsValidIndex(Index))
                    {
                        Component = Object->WallLightingComponents[Index];
                    }
                }
            }
            if (Component && Component->CastShadow && Component->bVisibleInRayTracing)
            {
                ++ShadowEnabledBindings;
                TransmissionComponents.Add(Component);
            }
        }
    }
    const bool bTranslucentCvar = ConsoleVariableEnabled(TEXT("r.RayTracing.Shadows.Translucency"));
    Status.SetBoolField(TEXT("ray_translucent_shadow_trial"), bRayTranslucentShadowTrial);
    Status.SetBoolField(TEXT("ray_translucent_shadow_cvar"), bTranslucentCvar);
    Status.SetBoolField(TEXT("ray_translucent_shadow_runtime_supported"),
        IsRayTracingEnabled() && ConsoleVariableEnabled(TEXT("r.RayTracing.Shadows")));
    Status.SetNumberField(TEXT("ray_translucent_shadow_eligible_bindings"), static_cast<double>(EligibleBindings));
    Status.SetNumberField(TEXT("ray_translucent_shadow_parent_bindings"), static_cast<double>(TransmissionParents));
    Status.SetNumberField(TEXT("ray_translucent_shadow_enabled_bindings"), static_cast<double>(ShadowEnabledBindings));
    Status.SetNumberField(TEXT("ray_translucent_shadow_components"), TransmissionComponents.Num());
    Status.SetStringField(TEXT("ray_translucent_shadow_transport"), TEXT("scalar beam attenuation; no angular scattering"));
}

ESh3dMeshShadowPolicy ASh3dSceneActor::MeshShadowPolicy(
    const FSh3dMaterialShaderFamily& Family, bool bTypedFamily) const
{
    if (bTypedFamily && bRayTranslucentShadowTrial
        && Family.AlphaMode == ESh3dMaterialAlphaMode::Translucent
        && !Family.bThinTranslucent
        && Family.OpticalSurface == ESh3dOpticalSurface::None)
    {
        return ESh3dMeshShadowPolicy::RayTranslucentTransmission;
    }
    return Family.bCastsShadow
        ? ESh3dMeshShadowPolicy::StandardShadow : ESh3dMeshShadowPolicy::LegacyNoShadow;
}

FString ASh3dSceneActor::MaterialFamilyAssetPath(
    const FSh3dMaterialShaderFamily& Family, bool bTypedFamily) const
{
    if (bPhysicalNormalTrial && !Family.bTwoSided)
    {
        if (Family.OpticalSurface == ESh3dOpticalSurface::Solid)
            return TEXT("/Game/Materials/M_SH3D_PhysicalNormalOpticalSolidTranslucent.M_SH3D_PhysicalNormalOpticalSolidTranslucent");
        if (Family.AlphaMode == ESh3dMaterialAlphaMode::Opaque)
            return TEXT("/Game/Materials/M_SH3D_PhysicalNormalOpaque.M_SH3D_PhysicalNormalOpaque");
    }
    if (Family.OpticalSurface != ESh3dOpticalSurface::None)
    {
        return Sh3dMaterialRuntime::PrecompiledFamilyAssetPath(Family);
    }
    if (MeshShadowPolicy(Family, bTypedFamily) == ESh3dMeshShadowPolicy::RayTranslucentTransmission)
    {
        return Family.bTwoSided
            ? TEXT("/Game/Materials/M_SH3D_TransmissionShadowTranslucentTwoSided.M_SH3D_TransmissionShadowTranslucentTwoSided")
            : TEXT("/Game/Materials/M_SH3D_TransmissionShadowTranslucent.M_SH3D_TransmissionShadowTranslucent");
    }
    FSh3dMaterialShaderFamily EffectiveFamily = Family;
    if (bLegacyOpticalGlass)
    {
        EffectiveFamily.bThinTranslucent = false;
    }
    return Sh3dMaterialRuntime::PrecompiledFamilyAssetPath(EffectiveFamily);
}

void ASh3dSceneActor::CreateExplicitSurroundingsVegetation(const FJsonObject& Environment)
{
    TArray<FSh3dSurroundingsVegetationInstance> Instances;
    FString Error;
    if (!Sh3dSurroundingsVegetation::Parse(Environment, Instances, Error))
    {
        UE_LOG(LogTemp, Warning, TEXT("Skipping invalid surroundings vegetation: %s"), *Error);
        return;
    }
    ExplicitVegetationRequestedCount = Instances.Num();
    if (Instances.IsEmpty()) return;
    // The current published resource allowlist contains one complete cooked tree.
    UStaticMesh* Mesh = LoadObject<UStaticMesh>(nullptr,
        *Sh3dSurroundingsVegetation::MeshAssetPath(Instances[0].ResourceKey));
    if (!Mesh)
    {
        ExplicitVegetationMissingAssetCount = Instances.Num();
        UE_LOG(LogTemp, Warning, TEXT("Shipped whole-tree resource is unavailable"));
        return;
    }
    UHierarchicalInstancedStaticMeshComponent* Trees =
        NewObject<UHierarchicalInstancedStaticMeshComponent>(this);
    Trees->SetupAttachment(SceneRoot);
    Trees->SetStaticMesh(Mesh);
    Trees->SetMobility(EComponentMobility::Static);
    Trees->SetCollisionEnabled(ECollisionEnabled::NoCollision);
    Trees->SetCanEverAffectNavigation(false);
    Trees->SetCastShadow(bEnvironmentShadowsEnabled);
    Trees->bDisallowNanite = false;
    Trees->RegisterComponent();
    Trees->PreAllocateInstancesMemory(Instances.Num());
    const auto Bounds = Mesh->GetBounds();
    const double GroundZ = Bounds.Origin.Z - Bounds.BoxExtent.Z;
    for (const auto& Instance : Instances)
    {
        Trees->AddInstance(Sh3dSurroundingsVegetation::Transform(Instance, GroundZ));
    }
    EnvironmentComponents.Add(Trees);
    ++StaticEnvironmentResourceBuildCount;
    ExplicitVegetationInstanceCount = Trees->GetInstanceCount();
    bExplicitVegetationNaniteActive = Mesh->HasValidNaniteData();
}

UMaterialInterface* ASh3dSceneActor::CreateMaterial(
    const TSharedPtr<FJsonObject>& MaterialObject)
{
    FString MaterialKey = TEXT("<default>");
    if (MaterialObject.IsValid())
    {
        const TSharedRef<TJsonWriter<TCHAR, TCondensedJsonPrintPolicy<TCHAR>>> KeyWriter =
            TJsonWriterFactory<TCHAR, TCondensedJsonPrintPolicy<TCHAR>>::Create(&MaterialKey);
        FJsonSerializer::Serialize(MaterialObject.ToSharedRef(), KeyWriter);
    }
    if (const TObjectPtr<UMaterialInterface>* CachedMaterial = RuntimeMaterials.Find(MaterialKey))
    {
        return CachedMaterial->Get();
    }

    double Opacity = 1.0;
    bool bTwoSided = false;
    bool bThinTranslucent = false;
    FString AlphaMode = TEXT("opaque");
    if (MaterialObject.IsValid())
    {
        MaterialObject->TryGetNumberField(TEXT("opacity"), Opacity);
        MaterialObject->TryGetBoolField(TEXT("two_sided"), bTwoSided);
        MaterialObject->TryGetBoolField(TEXT("thin_translucent"), bThinTranslucent);
        MaterialObject->TryGetStringField(TEXT("alpha_mode"), AlphaMode);
    }
    const bool bMasked = AlphaMode == TEXT("masked");
    const bool bTranslucent = AlphaMode == TEXT("translucent");
    FSh3dMaterialShaderFamily Family{
        bMasked ? ESh3dMaterialAlphaMode::Masked
            : bTranslucent ? ESh3dMaterialAlphaMode::Translucent : ESh3dMaterialAlphaMode::Opaque,
        bTwoSided,
        !bTranslucent,
        bThinTranslucent && bTranslucent};
    FSh3dMaterialState Optics;
    if (MaterialObject.IsValid()
        && !Sh3dMaterialRuntime::ParseOpticalCompatibility(*MaterialObject, Family, Optics)) return nullptr;
    // Legacy/environment materials have no typed transmission-shadow policy.
    const FString ParentPath = MaterialFamilyAssetPath(Family, false);
    UMaterialInterface* Parent = LoadObject<UMaterialInterface>(
        nullptr,
        *ParentPath);
    if (!Parent)
    {
        Parent = UMaterial::GetDefaultMaterial(MD_Surface);
    }
    UMaterialInstanceDynamic* Material = UMaterialInstanceDynamic::Create(Parent, this);
    ++MaterialResourceBuildCount;
    if (!MaterialObject.IsValid())
    {
        RuntimeMaterials.Add(MaterialKey, Material);
        return Material;
    }
    const FLinearColor BaseColor = ReadColor(MaterialObject->GetArrayField(TEXT("base_color_linear")), FLinearColor::White);
    Material->SetVectorParameterValue(TEXT("BaseColor"), BaseColor);
    if (Optics.bHasIndexOfRefraction)
    {
        Material->SetScalarParameterValue(TEXT("IndexOfRefraction"), Optics.IndexOfRefraction);
    }
    FSh3dMaterialState Emission;
    Sh3dMaterialRuntime::ParseEmissionIntent(*MaterialObject, Emission);
    Material->SetVectorParameterValue(TEXT("EmissiveColor"),
        Emission.bHasEmissiveColorLinear ? Emission.EmissiveColorLinear : FLinearColor::Black);
    Material->SetVectorParameterValue(TEXT("EmissiveTextureMultiplier"),
        Emission.bHasEmissiveColorLinear ? Emission.EmissiveColorLinear : FLinearColor::White);
    Material->SetScalarParameterValue(TEXT("Roughness"), MaterialObject->GetNumberField(TEXT("roughness")));
    Material->SetScalarParameterValue(TEXT("Specular"), MaterialObject->GetNumberField(TEXT("specular")));
    Material->SetScalarParameterValue(TEXT("Metallic"), MaterialObject->GetNumberField(TEXT("metallic")));
    if (bMasked || bTranslucent)
    {
        Material->SetScalarParameterValue(TEXT("Opacity"), Opacity);
    }
    FString TextureFile;
    if (MaterialObject->TryGetStringField(TEXT("texture_file"), TextureFile) && !TextureFile.IsEmpty())
    {
        const FString TexturePath = LivePayloadsForMaterial
            ? FString::Printf(TEXT("live:%s"), *TextureFile)
            : FPaths::Combine(SessionDirectory, TextureFile);
        UTexture2D* Texture = nullptr;
        if (const TObjectPtr<UTexture2D>* CachedTexture = RuntimeTextureCache.Find(TexturePath))
        {
            Texture = CachedTexture->Get();
        }
        else
        {
            if (LivePayloadsForMaterial)
            {
                if (const FSh3dLivePayload* Payload = LivePayloadsForMaterial->Find(TextureFile))
                {
                    Texture = Sh3dRuntimeTexture::FromBuffer(Payload->Bytes);
                }
            }
            else
            {
                Texture = Sh3dRuntimeTexture::FromFile(TexturePath);
            }
            if (Texture)
            {
                RuntimeTextures.Add(Texture);
                RuntimeTextureCache.Add(TexturePath, Texture);
            }
        }
        if (Texture)
        {
            Texture->SRGB = true;
            Material->SetTextureParameterValue(TEXT("BaseColorTexture"), Texture);
            Material->SetScalarParameterValue(TEXT("UseBaseColorTexture"), 1.0f);
        }
    }
    const auto ApplyTechnicalTexture = [&](const TCHAR* Field, const TCHAR* Parameter, const TCHAR* UseParameter, const bool bSrgb, const bool bNormalMap = false)
    {
        FString File;
        if (!MaterialObject->TryGetStringField(Field, File) || File.IsEmpty())
        {
            return;
        }
        const FString Path = LivePayloadsForMaterial
            ? FString::Printf(TEXT("live:%s"), *File)
            : FPaths::Combine(SessionDirectory, File);
        const FString CachePath = FString::Printf(
            TEXT("%s|technical:%s:%d:%d"),
            *Path,
            Parameter,
            bSrgb ? 1 : 0,
            bNormalMap ? 1 : 0);
        UTexture2D* Texture = nullptr;
        if (const TObjectPtr<UTexture2D>* CachedTexture = RuntimeTextureCache.Find(CachePath))
        {
            Texture = CachedTexture->Get();
        }
        else
        {
            if (LivePayloadsForMaterial)
            {
                if (const FSh3dLivePayload* Payload = LivePayloadsForMaterial->Find(File))
                {
                    Texture = Sh3dRuntimeTexture::FromBuffer(Payload->Bytes, bSrgb, bNormalMap);
                }
            }
            else
            {
                Texture = Sh3dRuntimeTexture::FromFile(Path, bSrgb, bNormalMap);
            }
            if (Texture)
            {
                RuntimeTextures.Add(Texture);
                RuntimeTextureCache.Add(CachePath, Texture);
            }
        }
        if (Texture)
        {
            Texture->SRGB = bSrgb;
            if (bNormalMap)
            {
                Texture->CompressionSettings = TC_Normalmap;
            }
            // The cached resource already has its mip chain and color space.
            Material->SetTextureParameterValue(Parameter, Texture);
            Material->SetScalarParameterValue(UseParameter, 1.0f);
        }
    };
    ApplyTechnicalTexture(TEXT("normal_texture_file"), TEXT("NormalTexture"), TEXT("UseNormalTexture"), false, true);
    ApplyTechnicalTexture(TEXT("roughness_texture_file"), TEXT("RoughnessTexture"), TEXT("UseRoughnessTexture"), false);
    ApplyTechnicalTexture(TEXT("metallic_texture_file"), TEXT("MetallicTexture"), TEXT("UseMetallicTexture"), false);
    ApplyTechnicalTexture(TEXT("occlusion_texture_file"), TEXT("OcclusionTexture"), TEXT("UseOcclusionTexture"), false);
    ApplyTechnicalTexture(TEXT("emissive_texture_file"), TEXT("EmissiveTexture"), TEXT("UseEmissiveTexture"), true);
    ApplyTechnicalTexture(TEXT("opacity_texture_file"), TEXT("OpacityTexture"), TEXT("UseOpacityTexture"), false);
    ApplyTechnicalTexture(TEXT("height_texture_file"), TEXT("HeightTexture"), TEXT("UseHeightTexture"), false);
    bool bMetallicRoughnessPacked = false;
    MaterialObject->TryGetBoolField(TEXT("metallic_roughness_packed"), bMetallicRoughnessPacked);
    Material->SetScalarParameterValue(
        TEXT("MetallicRoughnessPacked"),
        bMetallicRoughnessPacked ? 1.0f : 0.0f);
    RuntimeMaterials.Add(MaterialKey, Material);
    return Material;
}
