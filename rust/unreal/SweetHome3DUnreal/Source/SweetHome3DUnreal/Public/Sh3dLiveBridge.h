#pragma once

#include "CoreMinimal.h"
#include "Containers/Queue.h"
#include "HAL/Runnable.h"
#include "Sh3dSkySystem.h"

class FJsonObject;
class UMaterialInstanceDynamic;
class UMaterialInterface;
class UMeshComponent;
class UTexture;
class USkyLightComponent;
class UDirectionalLightComponent;

enum class ESh3dMappedPayloadKind : uint16
{
    GeometryBin = 1,
    TexturePng = 2,
};

struct FSh3dMappedPayloadHeader
{
    uint16 HeaderVersion = 0;
    ESh3dMappedPayloadKind Kind = ESh3dMappedPayloadKind::GeometryBin;
    uint32 PayloadFormatVersion = 0;
    uint64 ModelGeneration = 0;
    FString MappingId;
    FString PublicationSha256;
    FString PayloadSha256;
    uint64 PayloadLength = 0;
};

struct FSh3dLivePayload
{
    FString LogicalName;
    ESh3dMappedPayloadKind Kind = ESh3dMappedPayloadKind::GeometryBin;
    uint16 PayloadFormatVersion = 0;
    FString MappingId;
    FString PayloadSha256;
    TArray<uint8> Bytes;
};

enum class ESh3dCameraFeedbackMode : uint8
{
    EmbeddedHostAuthoritative,
    StandaloneDiagnostic,
};

enum class ESh3dLiveConnectionState : uint8
{
    Stopped,
    Connecting,
    Connected,
    Negotiated,
};

struct FSh3dLiveConnectionSnapshot
{
    ESh3dLiveConnectionState State = ESh3dLiveConnectionState::Stopped;
    uint32 LastWin32Error = 0;
    uint64 ConnectAttempts = 0;
    uint64 ConnectedCount = 0;
    uint64 EnvelopeCount = 0;
};

class SWEETHOME3DUNREAL_API FSh3dLiveConnectionTelemetry
{
public:
    void RecordConnecting();
    void RecordConnectFailure(uint32 Win32Error);
    void RecordConnected();
    void RecordEnvelope();
    void RecordNegotiated();
    void RecordDisconnected(uint32 Win32Error);
    void RecordStopped();
    FSh3dLiveConnectionSnapshot Snapshot() const;

private:
    TAtomic<uint8> State{static_cast<uint8>(ESh3dLiveConnectionState::Stopped)};
    TAtomic<uint32> LastWin32Error{0};
    TAtomic<uint64> ConnectAttempts{0};
    TAtomic<uint64> ConnectedCount{0};
    TAtomic<uint64> EnvelopeCount{0};
};

struct FSh3dCameraSunState
{
    FVector Direction = FVector::UpVector;
    FLinearColor ColorLinear = FLinearColor::White;
    bool bDaylight = true;

    bool operator==(const FSh3dCameraSunState& Other) const;
};

/// Keeps the actionable live-protocol failure until a usable publication clears it.
class SWEETHOME3DUNREAL_API FSh3dLiveDiagnosticState
{
public:
    void RecordLiveRejection(const FString& Error)
    {
        LastLiveRejection = Error;
    }

    void ClearLiveRejection()
    {
        LastLiveRejection.Reset();
    }

    const FString& GetLastLiveRejection() const { return LastLiveRejection; }

private:
    FString LastLiveRejection;
};

struct FSh3dCameraStateUpdate
{
    uint64 ModelGeneration = 0;
    uint64 CameraSequence = 0;
    uint64 MessageSequence = 0;
    FString CameraKind;
    FVector PositionCm = FVector::ZeroVector;
    FVector Forward = FVector::ForwardVector;
    FVector Up = FVector::UpVector;
    float HorizontalFieldOfViewDegrees = 75.0f;
    FVector2D ProjectionOffset = FVector2D::ZeroVector;
    int64 TimeEpochMillis = 0;
    TOptional<FSh3dCameraSunState> Sun;

    bool operator==(const FSh3dCameraStateUpdate& Other) const;
};

/// Thread-safe ordered inbox. It retains the newest accepted identity after
/// consumption so an old sample can never become authoritative later.
class SWEETHOME3DUNREAL_API FSh3dCameraStateInbox
{
public:
    bool Submit(const FSh3dCameraStateUpdate& Update, FString& OutError);
    bool ConsumeNewest(FSh3dCameraStateUpdate& OutUpdate);
    uint64 GetLatestAcceptedSequence() const;

private:
    mutable FCriticalSection Mutex;
    TOptional<FSh3dCameraStateUpdate> LatestAccepted;
    TOptional<FSh3dCameraStateUpdate> Pending;
};

enum class ESh3dViewportQuality : uint8
{
    Interactive,
    Settled,
};

struct FSh3dViewportStateUpdate
{
    TArray<FString> CutWalls;
    TArray<FString> HiddenObjects;
    uint64 ModelGeneration = 0;
    uint64 ViewportSequence = 0;
    uint64 MessageSequence = 0;
    uint64 ConvergenceGate = 0;
    ESh3dViewportQuality Quality = ESh3dViewportQuality::Interactive;
    bool bVisible = true;
    bool bRenderSuspended = false;
    FIntPoint PhysicalSize = FIntPoint(1, 1);
    FIntPoint InternalSize = FIntPoint(1, 720);

    bool operator==(const FSh3dViewportStateUpdate& Other) const;
};

class SWEETHOME3DUNREAL_API FSh3dViewportStateInbox
{
public:
    bool Submit(const FSh3dViewportStateUpdate& Update, FString& OutError);
    bool ConsumeNewest(FSh3dViewportStateUpdate& OutUpdate);

private:
    mutable FCriticalSection Mutex;
    TOptional<FSh3dViewportStateUpdate> LatestAccepted;
    TOptional<FSh3dViewportStateUpdate> Pending;
};

namespace Sh3dCameraAuthority
{
    SWEETHOME3DUNREAL_API bool MayPublishFeedback(ESh3dCameraFeedbackMode Mode);
}

enum class ESh3dLightKind : uint8
{
    Ambient,
    Directional,
    Point,
};

struct FSh3dLightDescriptor
{
    FString LightId;
    ESh3dLightKind Kind = ESh3dLightKind::Ambient;
    FString OwnerId;
    FLinearColor ColorLinear = FLinearColor::White;
    TOptional<FVector> PositionCm;
    TOptional<FVector> Direction;
    TOptional<float> SourceRadiusCm;
    TOptional<float> AttenuationRadiusCm;
    float Intensity = 1.0f;
    bool bVisible = true;

    bool operator==(const FSh3dLightDescriptor& Other) const;
};

class SWEETHOME3DUNREAL_API FSh3dLightStateStore
{
public:
    bool ConfigureStable(const TArray<FSh3dLightDescriptor>& Lights, FString& OutError);
    bool ApplyStableUpdate(
        uint64 LightSequence,
        const TArray<FSh3dLightDescriptor>& UpsertedLights,
        const TArray<FString>& DeletedLightIds,
        const TArray<FString>& RetainedLightIds,
        FString& OutError);
    bool Find(const FString& LightId, FSh3dLightDescriptor& OutLight) const;
    void Reset();

private:
    bool Configure(const TArray<FSh3dLightDescriptor>& Lights, FString& OutError);
    bool ApplyUpdate(
        uint64 LightSequence,
        const TArray<FSh3dLightDescriptor>& UpsertedLights,
        const TArray<FString>& DeletedLightIds,
        const TArray<FString>& RetainedLightIds,
        FString& OutError);
    mutable FCriticalSection Mutex;
    TMap<FString, FSh3dLightDescriptor> Lights;
    uint64 LastLightSequence = 0;
};

enum class ESh3dEnvironmentResource : uint8
{
    Ground,
    Sky,
    AmbientLighting,
    Walls,
    DrawingMode,
};

struct FSh3dSurroundingsVegetationInstance
{
    FString Id;
    FString ResourceKey;
    FVector PositionCm = FVector::ZeroVector;
    float YawRadians = 0.0f;
    float Scale = 1.0f;

    bool operator==(const FSh3dSurroundingsVegetationInstance& Other) const
    {
        return Id == Other.Id && ResourceKey == Other.ResourceKey
            && PositionCm == Other.PositionCm
            && YawRadians == Other.YawRadians && Scale == Other.Scale;
    }
};

struct FSh3dEnvironmentState
{
    TOptional<FSh3dSkySettings> RealisticSky;
    FLinearColor GroundColorLinear = FLinearColor::Black;
    FLinearColor SkyColorLinear = FLinearColor::Black;
    FLinearColor LightColorLinear = FLinearColor::White;
    FString DrawingMode = TEXT("fill");
    float WallsAlpha = 0.0f;
    bool bTerrainPresented = false;
    bool bHideSurroundings = false;
    TArray<FSh3dSurroundingsVegetationInstance> SurroundingsVegetationInstances;

    bool operator==(const FSh3dEnvironmentState& Other) const;
};

class SWEETHOME3DUNREAL_API FSh3dEnvironmentStateStore
{
public:
    bool Configure(const FSh3dEnvironmentState& Environment, FString& OutError);
    bool ApplyUpdate(
        uint64 EnvironmentSequence,
        const FSh3dEnvironmentState& Environment,
        const TArray<ESh3dEnvironmentResource>& ChangedResources,
        const TArray<ESh3dEnvironmentResource>& RetainedResources,
        FString& OutError);
    bool Find(FSh3dEnvironmentState& OutEnvironment) const;
    void Reset();

private:
    mutable FCriticalSection Mutex;
    FSh3dEnvironmentState Environment;
    uint64 LastEnvironmentSequence = 0;
    bool bConfigured = false;
};

struct FSh3dSceneObjectTransform
{
    FVector TranslationCm = FVector::ZeroVector;
    FQuat Rotation = FQuat::Identity;
    FVector Scale = FVector::OneVector;

    FTransform ToTransform() const;
    bool operator==(const FSh3dSceneObjectTransform& Other) const;
};

struct FSh3dSceneObjectDescriptor
{
    FString SceneObjectId;
    FString VisualAssetId;
    FSh3dSceneObjectTransform Transform;
    bool bVisible = true;

    bool operator==(const FSh3dSceneObjectDescriptor& Other) const;
};

struct FSh3dVisualAssetDescriptor
{
    FString VisualAssetId;
    FString GeometryRevision;
    FString GeometryFile;
    TArray<TSharedPtr<class FJsonValue>> Sections;
};

enum class ESh3dMaterialAlphaMode : uint8
{
    Opaque,
    Masked,
    Translucent,
};

enum class ESh3dOpticalSurface : uint8
{
    None,
    Thin,
    Solid,
};

struct FSh3dMaterialShaderFamily
{
    ESh3dMaterialAlphaMode AlphaMode = ESh3dMaterialAlphaMode::Opaque;
    bool bTwoSided = false;
    bool bCastsShadow = true;

    // Optical glass uses a distinct precompiled shader family; older offers omit it.
    bool bThinTranslucent = false;

    // Explicit scene-format4 intent. None preserves the legacy classifier.
    ESh3dOpticalSurface OpticalSurface = ESh3dOpticalSurface::None;

    bool operator==(const FSh3dMaterialShaderFamily& Other) const;
};

struct FSh3dMaterialState
{
    TMap<FString, FString> TechnicalTextureAssetIds;
    bool bMetallicRoughnessPacked = false;
    FLinearColor BaseColorLinear = FLinearColor::White;
    // Authored OBJ Ke is optional linear HDR radiance. Missing intent keeps
    // emission-map unit gain; explicit black disables mapped emission.
    bool bHasEmissiveColorLinear = false;
    FLinearColor EmissiveColorLinear = FLinearColor::Black;
    float Roughness = 0.5f;
    float Specular = 0.5f;
    float Metallic = 0.0f;
    float Opacity = 1.0f;
    FString TextureAssetId;

    bool bHasIndexOfRefraction = false;
    float IndexOfRefraction = 1.0f;

    bool operator==(const FSh3dMaterialState& Other) const;
};

struct FSh3dTextureVisualAssetDescriptor
{
    FString TextureAssetId;
    FString TextureFile;
    FString TextureRevision;
};

struct FSh3dMaterialBindingDescriptor
{
    FString MaterialBindingId;
    FString SceneObjectId;
    uint32 SectionIndex = 0;
    FSh3dMaterialShaderFamily Family;
    FSh3dMaterialState State;

    bool operator==(const FSh3dMaterialBindingDescriptor& Other) const;
};

namespace Sh3dMaterialRuntime
{
    SWEETHOME3DUNREAL_API bool TexturesAvailable(const FSh3dMaterialState& State, const TSet<FString>& Available);
    SWEETHOME3DUNREAL_API FString PrecompiledFamilyAssetPath(
        const FSh3dMaterialShaderFamily& Family);
    SWEETHOME3DUNREAL_API bool IsValidState(const FSh3dMaterialState& State);
    SWEETHOME3DUNREAL_API bool IsValidBinding(const FSh3dMaterialBindingDescriptor& Binding);
    SWEETHOME3DUNREAL_API bool ParseOpticalFamily(const FJsonObject& Object, FSh3dMaterialShaderFamily& Family);
    SWEETHOME3DUNREAL_API bool ParseOpticalState(const FJsonObject& Object, FSh3dMaterialState& State);
    SWEETHOME3DUNREAL_API bool ParseOpticalCompatibility(
        const FJsonObject& Object,
        FSh3dMaterialShaderFamily& Family,
        FSh3dMaterialState& State);
    // Compatibility and typed descriptors share optional, unclamped linear Ke.
    SWEETHOME3DUNREAL_API bool ParseEmissionIntent(
        const FJsonObject& Object,
        FSh3dMaterialState& State);
    SWEETHOME3DUNREAL_API void ApplyState(
        UMaterialInstanceDynamic& Material,
        const FSh3dMaterialState& State,
        UTexture* Texture);
}

namespace Sh3dEnvironmentRuntime
{
    SWEETHOME3DUNREAL_API FString DrawingModeMaterialPath();
    SWEETHOME3DUNREAL_API FSh3dMaterialShaderFamily WallFamily(
        const FSh3dMaterialShaderFamily& BaseFamily,
        const FSh3dEnvironmentState& Environment);
    SWEETHOME3DUNREAL_API void ApplyWallParameters(
        UMaterialInstanceDynamic& Material,
        const FSh3dEnvironmentState& Environment);
    SWEETHOME3DUNREAL_API void ApplyGroundParameters(
        UMaterialInstanceDynamic& GroundMaterial,
        USkyLightComponent& SkyLight,
        const FSh3dEnvironmentState& Environment);
    SWEETHOME3DUNREAL_API void ApplySunParameters(
        UDirectionalLightComponent& SunLight,
        USkyLightComponent* SkyLight,
        const FSh3dCameraSunState& Sun,
        bool bPhysicalDaylight = false,
        bool bLinearSunColorTrial = false);
    SWEETHOME3DUNREAL_API void ApplyDrawingMode(
        UMeshComponent& Component,
        int32 MaterialSlot,
        UMaterialInterface& BaseMaterial,
        UMaterialInterface& WireframeMaterial,
        const FString& DrawingMode);
}

class SWEETHOME3DUNREAL_API FSh3dMaterialStateStore
{
public:
    bool Register(const FSh3dMaterialBindingDescriptor& Binding, FString& OutError);
    bool ApplyStateUpdate(
        uint64 MaterialSequence,
        const TArray<FSh3dMaterialBindingDescriptor>& ChangedBindings,
        const TSet<FString>& CachedTextureAssetIds,
        FString& OutError);
    bool ValidateGeometryUpdate(
        const TArray<FSh3dMaterialBindingDescriptor>& ChangedBindings,
        const TSet<FString>& AvailableTextureAssetIds,
        FString& OutError) const;
    bool ApplyGeometryUpdate(
        const TArray<FSh3dMaterialBindingDescriptor>& ChangedBindings,
        const TSet<FString>& AvailableTextureAssetIds,
        const TArray<FString>& DeletedSceneObjectIds,
        FString& OutError);
    bool Find(const FString& MaterialBindingId, FSh3dMaterialBindingDescriptor& OutBinding) const;
    void FindForSceneObject(
        const FString& SceneObjectId,
        TArray<FSh3dMaterialBindingDescriptor>& OutBindings) const;
    void Reset();

private:
    mutable FCriticalSection Mutex;
    TMap<FString, FSh3dMaterialBindingDescriptor> Bindings;
    uint64 LastMaterialSequence = 0;
};

struct FSh3dSceneObjectGroupDescriptor
{
    FString SceneObjectId;
    FString ParentSceneObjectId;
    TArray<FString> ChildSceneObjectIds;
    bool bVisible = true;
};

struct FSh3dSceneInteractionState
{
    FString HoveredSceneObjectId;
    TArray<FString> SelectedSceneObjectIds;
    TArray<FString> HighlightedSceneObjectIds;

    bool operator==(const FSh3dSceneInteractionState& Other) const;
};

struct FSh3dPublicationIdentity
{
    uint64 ModelGeneration = 0;
    FString PublicationSha256;

    bool operator==(const FSh3dPublicationIdentity& Other) const;
};

struct FSh3dLightStateUpdate
{
    uint64 MessageSequence = 0;
    uint64 LightSequence = 0;
    FSh3dPublicationIdentity Publication;
    FSh3dPublicationIdentity BasePublication;
    TArray<FSh3dLightDescriptor> UpsertedLights;
    TArray<FString> DeletedLightIds;
    TArray<FString> RetainedLightIds;
};

struct FSh3dEnvironmentStateUpdate
{
    uint64 MessageSequence = 0;
    uint64 EnvironmentSequence = 0;
    FSh3dPublicationIdentity Publication;
    FSh3dPublicationIdentity BasePublication;
    FSh3dEnvironmentState Environment;
    TArray<ESh3dEnvironmentResource> ChangedResources;
    TArray<ESh3dEnvironmentResource> RetainedResources;
};

struct FSh3dMaterialStateUpdate
{
    uint32 SceneFormatVersion = 3;
    uint64 MessageSequence = 0;
    uint64 MaterialSequence = 0;
    FSh3dPublicationIdentity Publication;
    FSh3dPublicationIdentity BasePublication;
    TArray<FSh3dMaterialBindingDescriptor> ChangedMaterialBindings;
};

struct FSh3dSceneObjectStateUpdate
{
    uint64 MessageSequence = 0;
    uint64 StateSequence = 0;
    FSh3dPublicationIdentity Publication;
    FSh3dPublicationIdentity BasePublication;
    FSh3dSceneObjectDescriptor SceneObject;
};

struct FSh3dSceneObjectStateBatch
{
    uint64 MessageSequence = 0;
    uint64 StateSequence = 0;
    FSh3dPublicationIdentity Publication;
    FSh3dPublicationIdentity BasePublication;
    TArray<FSh3dSceneObjectDescriptor> ChangedSceneObjects;
    TArray<FSh3dSceneObjectGroupDescriptor> ChangedSceneObjectGroups;
    TOptional<TArray<FSh3dSceneObjectGroupDescriptor>> ReplacementSceneObjectGroups;
    FSh3dSceneInteractionState Interaction;
};

struct FSh3dSceneObjectGeometryReplacement
{
    FSh3dSceneObjectDescriptor SceneObject;
    FString GeometryRevision;
    uint64 StaticMeshResourceBuilds = 0;
    uint64 MaterialResourceBuilds = 0;
    uint64 RayTracingGeometryBuilds = 0;
};

struct FSh3dGeometryUpdate
{
    uint32 SceneFormatVersion = 3;
    TOptional<TArray<FSh3dSceneObjectGroupDescriptor>> ReplacementSceneObjectGroups;
    TOptional<FSh3dSceneInteractionState> Interaction;
    uint64 MessageSequence = 0;
    uint64 GeometrySequence = 0;
    FSh3dPublicationIdentity Publication;
    FSh3dPublicationIdentity BasePublication;
    TArray<FSh3dVisualAssetDescriptor> VisualAssets;
    TArray<FSh3dTextureVisualAssetDescriptor> TextureAssets;
    TArray<FSh3dSceneObjectDescriptor> UpsertedSceneObjects;
    TArray<FString> DeletedSceneObjectIds;
    TArray<FSh3dMaterialBindingDescriptor> ChangedMaterialBindings;
    TMap<FString, FSh3dLivePayload> Payloads;
};

struct FSh3dLiveSceneOffer
{
    uint32 SceneFormatVersion = 3;
    uint64 ModelGeneration = 0;
    uint64 MessageSequence = 0;
    FString PublicationSha256;
    TSharedPtr<class FJsonObject> Scene;
    TMap<FString, FSh3dLivePayload> Payloads;
    TArray<FSh3dVisualAssetDescriptor> VisualAssets;
    TArray<FSh3dTextureVisualAssetDescriptor> TextureAssets;
    TArray<FSh3dSceneObjectDescriptor> SceneObjects;
    TArray<FSh3dSceneObjectGroupDescriptor> SceneObjectGroups;
    FSh3dSceneInteractionState Interaction;
    TArray<FSh3dMaterialBindingDescriptor> MaterialBindings;
    TArray<FSh3dLightDescriptor> Lights;
    FSh3dEnvironmentState Environment;
};

struct FSh3dSceneObjectRuntimeState
{
    FSh3dSceneObjectDescriptor SceneObject;
    FString GeometryRevision;
    uint64 LastStateSequence = 0;
    uint64 StaticMeshResourceBuilds = 0;
    uint64 MaterialResourceBuilds = 0;
    uint64 RayTracingGeometryBuilds = 0;
    bool bHovered = false;
    bool bSelected = false;
};

/// Atomic state guard shared by the parser tests and runtime component registry.
class SWEETHOME3DUNREAL_API FSh3dSceneObjectStateStore
{
public:
    bool Register(
        const FSh3dSceneObjectDescriptor& SceneObject,
        const FString& GeometryRevision,
        uint64 StaticMeshResourceBuilds,
        uint64 MaterialResourceBuilds,
        uint64 RayTracingGeometryBuilds,
        FString& OutError);
    bool ConfigureHierarchy(
        const TArray<FSh3dSceneObjectGroupDescriptor>& SceneObjectGroups,
        FString& OutError);
    bool ConfigureInteraction(
        const FSh3dSceneInteractionState& Interaction,
        FString& OutError);
    bool ApplyStateUpdate(
        uint64 StateSequence,
        const FSh3dSceneObjectDescriptor& SceneObject,
        FString& OutError);
    bool ApplyStateBatch(
        uint64 StateSequence,
        const TArray<FSh3dSceneObjectDescriptor>& ChangedSceneObjects,
        const TArray<FSh3dSceneObjectGroupDescriptor>& ChangedSceneObjectGroups,
        const FSh3dSceneInteractionState& Interaction,
        FString& OutError,
        const TArray<FSh3dSceneObjectGroupDescriptor>* ReplacementGroups = nullptr);
    bool Find(const FString& SceneObjectId, FSh3dSceneObjectRuntimeState& OutState) const;
    bool FindGroup(const FString& SceneObjectId, FSh3dSceneObjectGroupDescriptor& OutGroup) const;
    bool ApplyGeometryUpdate(
        uint64 GeometrySequence,
        const TArray<FSh3dSceneObjectGeometryReplacement>& Replacements,
        const TArray<FString>& DeletedSceneObjectIds,
        FString& OutError,
        const TArray<FSh3dSceneObjectGroupDescriptor>* ReplacementGroups = nullptr,
        const FSh3dSceneInteractionState* NewInteraction = nullptr);
    void Reset();

private:
    mutable FCriticalSection Mutex;
    TMap<FString, FSh3dSceneObjectRuntimeState> States;
    TMap<FString, FSh3dSceneObjectGroupDescriptor> Groups;
    FSh3dSceneInteractionState Interaction;
    uint64 LastBatchSequence = 0;
    uint64 LastGeometrySequence = 0;
};

namespace Sh3dLiveBridgeProtocol
{
    inline constexpr uint16 EnvelopeVersion = 1;
    inline constexpr uint16 LiveProtocolVersion = 1;
    inline constexpr uint16 MappedHeaderVersion = 1;
    inline constexpr uint16 PayloadFormatVersion = 1;
    inline constexpr uint16 SnapshotFormatVersion = 1;
    inline constexpr uint32 SceneFormatVersion = 3;
    inline constexpr uint32 OpticalSceneFormatVersion = 4;
    inline bool IsSupportedSceneFormat(uint32 Version)
    {
        return Version == SceneFormatVersion || Version == OpticalSceneFormatVersion;
    }
    inline constexpr int32 MappedHeaderSize = 128;
    // Geometry updates for grouped homes may contain thousands of sections.
    // Mesh/texture bytes still use mappings. Matches Rust's control-frame bound.
    inline constexpr uint32 MaximumControlJsonBytes = 16 * 1024 * 1024;

    SWEETHOME3DUNREAL_API bool ComputeSha256(
        TConstArrayView<uint8> Bytes,
        FString& OutHex);
    SWEETHOME3DUNREAL_API bool ParseFixedHex64(const FString& Text, uint64& OutValue);
    SWEETHOME3DUNREAL_API bool IsLowerHex(const FString& Text, int32 Length);
    SWEETHOME3DUNREAL_API bool ParseMappedHeader(
        TConstArrayView<uint8> Bytes,
        FSh3dMappedPayloadHeader& OutHeader,
        FString& OutError);
    SWEETHOME3DUNREAL_API bool ValidateMappedHeader(
        const FSh3dMappedPayloadHeader& Header,
        ESh3dMappedPayloadKind ExpectedKind,
        uint16 ExpectedPayloadFormatVersion,
        uint64 ExpectedGeneration,
        const FString& ExpectedMappingId,
        const FString& ExpectedPublicationSha256,
        const FString& ExpectedPayloadSha256,
        uint64 ExpectedPayloadLength,
        FString& OutError);
}

/// Windows client for the host-owned Live 3D Viewport named pipe.
///
/// The worker thread performs framing, negotiation and memory-map validation.
/// The game thread dequeues only complete, immutable offers whose payloads have
/// already passed header, identity, length and SHA-256 checks.
class SWEETHOME3DUNREAL_API FSh3dLiveBridge final : public FRunnable
{
    friend class FSh3dEmissionMapProtocolTest;
    friend class FSh3dEmissionRadianceProtocolTest;
    friend class FSh3dCameraProjectionProtocolTest;
public:
    FSh3dLiveBridge(FString InPipeName, FString InSessionId, FString InSessionDirectory);
    virtual ~FSh3dLiveBridge() override;

    bool Start();
    void Shutdown();
    bool DequeueCompleteScene(FSh3dLiveSceneOffer& OutOffer);
    bool DequeueCameraState(FSh3dCameraStateUpdate& OutUpdate);
    bool DequeueViewportState(FSh3dViewportStateUpdate& OutUpdate);
    bool DequeueSceneObjectState(FSh3dSceneObjectStateUpdate& OutUpdate);
    bool DequeueSceneObjectStateBatch(FSh3dSceneObjectStateBatch& OutBatch);
    bool DequeueGeometryUpdate(FSh3dGeometryUpdate& OutUpdate);
    bool DequeueMaterialStateUpdate(FSh3dMaterialStateUpdate& OutUpdate);
    bool DequeueLightStateUpdate(FSh3dLightStateUpdate& OutUpdate);
    bool DequeueEnvironmentStateUpdate(FSh3dEnvironmentStateUpdate& OutUpdate);
    bool DequeueDiagnostic(FString& OutMessage);
    ESh3dCameraFeedbackMode GetCameraFeedbackMode() const;
    FSh3dLiveConnectionSnapshot GetConnectionSnapshot() const;

    void PublishSceneUsable(
        uint64 ModelGeneration,
        const FString& PublicationSha256,
        int32 SectionCount,
        int64 TriangleCount,
        uint64 ReplyToMessageSequence);
    void RequestRecovery(
        const FString& Reason,
        uint64 ModelGeneration,
        uint64 ReplyToMessageSequence);
    void PublishCameraFeedback(
        uint64 ModelGeneration,
        uint64 SourceCameraSequence,
        const FString& CameraKind,
        const FVector& PositionCm,
        const FVector& Forward,
        const FVector& Up,
        float HorizontalFieldOfViewDegrees);

    virtual uint32 Run() override;
    virtual void Stop() override;

private:
    struct FAppliedPublication
    {
        uint64 ModelGeneration = 0;
        FString PublicationSha256;
        int32 SectionCount = 0;
        int64 TriangleCount = 0;
    };

    FString PipeName;
    FString SessionId;
    FString SessionDirectory;
    TAtomic<bool> bStopping = false;
    TAtomic<bool> bNegotiated = false;
    TAtomic<uint64> NextMessageSequence = 1;
    TAtomic<uint64> NextCameraFeedbackSequence = 1;
    TAtomic<uint8> CameraFeedbackMode =
        static_cast<uint8>(ESh3dCameraFeedbackMode::EmbeddedHostAuthoritative);
    TUniquePtr<class FRunnableThread> Thread;
    void* PipeHandle = nullptr;
    FCriticalSection PipeHandleMutex;
    FCriticalSection AppliedMutex;
    FAppliedPublication Applied;
    TOptional<TPair<uint64, FString>> PendingPublication;
    TOptional<uint64> RecoveryRequestedGeneration;
    TQueue<FString, EQueueMode::Mpsc> OutboundJson;
    TQueue<FSh3dLiveSceneOffer, EQueueMode::Spsc> CompleteScenes;
    FSh3dCameraStateInbox CameraInbox;
    FSh3dViewportStateInbox ViewportInbox;
    TQueue<FSh3dSceneObjectStateUpdate, EQueueMode::Spsc> SceneObjectStates;
    TQueue<FSh3dSceneObjectStateBatch, EQueueMode::Spsc> SceneObjectStateBatches;
    TQueue<FSh3dGeometryUpdate, EQueueMode::Spsc> GeometryUpdates;
    TQueue<FSh3dMaterialStateUpdate, EQueueMode::Spsc> MaterialStateUpdates;
    TQueue<FSh3dLightStateUpdate, EQueueMode::Spsc> LightStateUpdates;
    TQueue<FSh3dEnvironmentStateUpdate, EQueueMode::Spsc> EnvironmentStateUpdates;
    TQueue<FString, EQueueMode::Mpsc> Diagnostics;
    FSh3dLiveConnectionTelemetry ConnectionTelemetry;

    bool Connect();
    void Disconnect();
    bool PumpConnection();
    bool ReadFrame(FString& OutJson);
    bool WriteFrame(const FString& Json);
    bool ProcessEnvelope(const FString& Json);
    bool ProcessHostHello(
        const TSharedPtr<FJsonObject>& Envelope,
        const TSharedPtr<FJsonObject>& Payload,
        uint64 MessageSequence);
    bool ProcessCompleteScene(
        const TSharedPtr<FJsonObject>& Envelope,
        const TSharedPtr<FJsonObject>& Payload,
        uint64 ModelGeneration,
        uint64 MessageSequence);
    bool ValidateAndCopyPayload(
        const TSharedPtr<FJsonObject>& Reference,
        uint64 ModelGeneration,
        const FString& PublicationSha256,
        FSh3dLivePayload& OutPayload,
        FString& OutError);
    bool ValidateFileSnapshotReference(
        const TSharedPtr<FJsonObject>& Reference,
        uint64 ModelGeneration,
        const FString& PublicationSha256,
        FString& OutError,
        FSh3dLiveSceneOffer* OutOffer = nullptr) const;
    void QueueViewerMessage(
        const FString& Kind,
        const TSharedRef<FJsonObject>& Payload,
        uint16 ProtocolVersion,
        uint64 ModelGeneration,
        TOptional<uint64> ReplyTo);
    void QueueProtocolError(
        const FString& Code,
        const FString& Detail,
        uint64 ModelGeneration,
        TOptional<uint64> ReplyTo);
    void QueueCurrentSceneUsable(uint64 ReplyToMessageSequence);
};
