#pragma once

#include "CoreMinimal.h"
#include "GameFramework/Actor.h"
#include "Sh3dLiveBridge.h"
#include "Sh3dSceneActor.generated.h"

class USceneComponent;
class UStaticMeshComponent;

/// Components and bookkeeping of one exported mesh group, which is one home
/// object. Keeping the groups apart is what lets a scene update rebuild a
/// single moved piece of furniture instead of the whole home.
USTRUCT()
struct FSh3dMeshGroup
{
    GENERATED_BODY()

    UPROPERTY()
    TArray<TObjectPtr<UActorComponent>> Components;

    UPROPERTY()
    int32 SectionCount = 0;

    UPROPERTY()
    int64 TriangleCount = 0;

    /// Content hash published by the host, compared as text because a JSON
    /// number cannot round-trip 64 bits.
    UPROPERTY()
    FString Revision;
};

USTRUCT()
struct FSh3dVisualAssetRuntime
{
    GENERATED_BODY()

    UPROPERTY()
    FString GeometryRevision;
    UPROPERTY()
    TArray<TObjectPtr<class UStaticMesh>> Meshes;
    UPROPERTY()
    TArray<uint8> CastShadow;
    UPROPERTY()
    int32 SectionCount = 0;
    UPROPERTY()
    int64 TriangleCount = 0;
    TArray<TSharedPtr<class FJsonValue>> Sections;
    uint64 StaticMeshResourceBuilds = 0;
    uint64 MaterialResourceBuilds = 0;
    uint64 RayTracingGeometryBuilds = 0;
};

struct FSh3dAssetResidency
{
    uint64 EstimatedGpuBytes = 0;
    uint64 LastUse = 0;
    FString DiskPath;
    bool bTexture = false;
};

USTRUCT()
struct FSh3dMaterialBindingRuntime
{
    GENERATED_BODY()

    UPROPERTY()
    TObjectPtr<class UMaterialInstanceDynamic> Material;
    UPROPERTY()
    TObjectPtr<UStaticMeshComponent> Component;
    UPROPERTY()
    int32 MaterialSlot = INDEX_NONE;
    FSh3dMaterialBindingDescriptor Descriptor;
    bool bEnvironmentFamilyOverride = false;
};

USTRUCT()
struct FSh3dLightRuntime
{
    GENERATED_BODY()

    UPROPERTY()
    TObjectPtr<class ULightComponent> Component;
    FSh3dLightDescriptor Descriptor;
};

USTRUCT()
struct FSh3dSceneObjectRuntime
{
    GENERATED_BODY()

    UPROPERTY()
    TObjectPtr<USceneComponent> Root;
    UPROPERTY()
    TArray<TObjectPtr<UStaticMeshComponent>> Components;
    UPROPERTY()
    FString VisualAssetId;
    UPROPERTY()
    FString GeometryRevision;
    UPROPERTY()
    int32 SectionCount = 0;
    UPROPERTY()
    int64 TriangleCount = 0;
};

UCLASS()
class SWEETHOME3DUNREAL_API ASh3dSceneActor : public AActor
{
    GENERATED_BODY()

public:
    ASh3dSceneActor();
    virtual void BeginPlay() override;
    virtual void Tick(float DeltaSeconds) override;
    virtual void EndPlay(const EEndPlayReason::Type EndPlayReason) override;

    const FString& GetStatusText() const { return StatusText; }
    int32 GetSectionCount() const { return SectionCount; }
    int64 GetTriangleCount() const { return TriangleCount; }
    int32 GetLightCount() const { return LightCount; }
    float GetAverageFrameMilliseconds() const { return AverageFrameMilliseconds; }
    float GetPeakFrameMilliseconds() const { return PeakFrameMilliseconds; }
    float GetFramesPerSecond() const { return FramesPerSecond; }
    const FString& GetQualityMode() const { return QualityMode; }
    FIntPoint GetViewportPhysicalSize() const { return ViewportPhysicalSize; }
    bool IsHardwareRayTracingActive() const;
    bool IsLumenActive() const;
    bool IsLumenHitLightingActive() const;
    bool IsNaniteEnvironmentActive() const;
    bool IsMegaLightsActive() const;
    bool IsVirtualShadowMapsActive() const;
    void UpdateFrameTelemetry(float InFramesPerSecond, float InAverageFrameMilliseconds, float InPeakFrameMilliseconds);
    void UpdateFrameDistribution(uint64 Window, const TArray<float>& FrameMilliseconds);
    bool IsEmbeddedCameraAuthority() const;
    bool HasLiveCameraChannel() const { return LiveBridge.IsValid(); }
    void PublishDiagnosticCameraFeedback(
        const FString& CameraKind,
        const FVector& PositionCm,
        const FVector& Forward,
        const FVector& Up,
        float HorizontalFieldOfViewDegrees);

private:
    UPROPERTY()
    TObjectPtr<USceneComponent> SceneRoot;

    UPROPERTY()
    TObjectPtr<USceneComponent> LiveSceneRoot;

    UPROPERTY()
    TObjectPtr<class UDirectionalLightComponent> AtmosphericSun;

    UPROPERTY()
    TObjectPtr<class USkyLightComponent> EnvironmentSkyLight;

    UPROPERTY()
    TObjectPtr<class UExponentialHeightFogComponent> EnvironmentFog;

    UPROPERTY()
    TObjectPtr<class UPostProcessComponent> EnvironmentPostProcess;

    UPROPERTY()
    TObjectPtr<class UStaticMeshComponent> EnvironmentGround;

    UPROPERTY()
    TObjectPtr<class UMaterialInstanceDynamic> EnvironmentGroundMaterial;

    UPROPERTY()
    TObjectPtr<class UMaterialInterface> DrawingModeWireframeMaterial;

    UPROPERTY()
    TArray<TObjectPtr<UActorComponent>> EnvironmentComponents;

    UPROPERTY()
    TArray<TObjectPtr<UActorComponent>> LightComponents;

    UPROPERTY()
    TMap<FString, FSh3dLightRuntime> StableLights;

    UPROPERTY()
    TMap<FString, FSh3dMeshGroup> MeshGroups;

    UPROPERTY()
    TMap<FString, FSh3dVisualAssetRuntime> VisualAssetCache;

    UPROPERTY()
    TMap<FString, FSh3dSceneObjectRuntime> SceneObjects;

    UPROPERTY()
    TArray<TObjectPtr<UTexture2D>> RuntimeTextures;

    UPROPERTY()
    TMap<FString, TObjectPtr<class UMaterialInterface>> RuntimeMaterials;

    UPROPERTY()
    TMap<FString, TObjectPtr<UTexture2D>> RuntimeTextureCache;

    UPROPERTY()
    TMap<FString, TObjectPtr<UTexture2D>> TextureVisualAssetCache;
    TMap<FString, FSh3dTextureVisualAssetDescriptor> TextureVisualAssetDescriptors;
    TMap<FString, FSh3dAssetResidency> AssetResidency;

    UPROPERTY()
    TMap<FString, FSh3dMaterialBindingRuntime> MaterialBindings;

    FString SessionDirectory;
    FString StatusText = TEXT("Waiting for Sweet Home 3D scene…");
    FString QualityMode = TEXT("Interactive");
    uint64 FrameTelemetryWindow = 0;
    TArray<float> FrameTelemetrySamples;
    float P95FrameMilliseconds = 0.0f;
    float P99FrameMilliseconds = 0.0f;
    uint64 LastViewportSequence = 0;
    uint64 ViewportConvergenceGate = 0;
    FIntPoint ViewportPhysicalSize = FIntPoint(1, 1);
    FIntPoint ViewportInternalSize = FIntPoint(1, 720);
    bool bRenderingSuspended = false;
    int64 LoadedSceneSequence = -1;
    int64 LoadedCameraSequence = -1;
    uint64 LastLiveCameraSequence = 0;
    uint64 LastLiveCameraModelGeneration = 0;
    int64 LastCameraTimeEpochMillis = 0;
    int32 SectionCount = 0;
    int64 TriangleCount = 0;
    int32 LightCount = 0;
    bool bNaniteEnvironmentActive = false;
    bool bTerrainNaniteActive = false;
    bool bRockNaniteActive = false;
    bool bCanopyNaniteActive = false;
    bool bLumenHitLightingActive = false;
    bool bVolumetricEffectsEnabled = false;
    bool bEnvironmentShadowsEnabled = false;
    bool bPointLightShadowsEnabled = false;
    float RenderScreenPercentage = 85.0f;
    float TargetFramesPerSecond = 60.0f;
    float FramesPerSecond = 0.0f;
    float AverageFrameMilliseconds = 0.0f;
    float PeakFrameMilliseconds = 0.0f;
    double LastSceneBuildMilliseconds = 0.0;
    double LastPerformanceLogTime = 0.0;
    double NextRendererHeartbeatTime = 0.0;
    int32 LastRebuiltGroupCount = 0;
    int32 LastRetainedGroupCount = 0;
    int32 LastRebuiltSceneObjectCount = 0;
    int32 LastRetainedSceneObjectCount = 0;
    int32 LastStateBatchObjectCount = 0;
    int32 LastStateBatchGroupCount = 0;
    int32 LastGeometryUpsertCount = 0;
    int32 LastGeometryDeleteCount = 0;
    int32 GeometryUpdateCount = 0;
    int32 GeometryUpdateFullSceneRebuildCount = 0;
    int32 LastMaterialStateBindingCount = 0;
    int32 MaterialStateUpdateCount = 0;
    int32 TextureVisualAssetDecodeCount = 0;
    int32 TextureVisualAssetReuseCount = 0;
    uint64 AssetCacheClock = 0;
    uint64 AssetCacheBudgetBytes = 0;
    uint64 AssetCacheResidentBytes = 0;
    uint64 AssetCacheDiskBytes = 0;
    int32 AssetCacheReuseCount = 0;
    int32 AssetCacheEvictionCount = 0;
    int32 AssetCacheReloadCount = 0;
    TArray<FString> LastEvictedAssetIds;
    TArray<FString> LastReloadedAssetIds;
    int32 LightStateUpdateCount = 0;
    int32 LastChangedLightCount = 0;
    int32 LastRetainedLightCount = 0;
    int32 LastCreatedLightCount = 0;
    int32 LastUpdatedLightCount = 0;
    int32 LastDeletedLightCount = 0;
    int32 EnvironmentStateUpdateCount = 0;
    int32 LastChangedEnvironmentResourceCount = 0;
    int32 LastRetainedEnvironmentResourceCount = 0;
    uint64 StaticEnvironmentResourceBuildCount = 0;
    uint64 EnvironmentWallMaterialBuildCount = 0;
    TArray<FString> LastChangedEnvironmentResources;
    TArray<FString> LastRetainedEnvironmentResources;
    TArray<FString> LastChangedLightIds;
    TArray<FString> LastRetainedLightIds;
    TArray<FString> LastCreatedLightIds;
    TArray<FString> LastUpdatedLightIds;
    TArray<FString> LastDeletedLightIds;
    int32 SceneObjectGroupCount = 0;
    TArray<FString> SceneObjectGroupIds;
    uint64 StaticMeshResourceBuildCount = 0;
    uint64 MaterialResourceBuildCount = 0;
    uint64 RayTracingGeometryBuildCount = 0;
    uint64 LastSceneObjectStateSequence = 0;
    uint64 LastGeometryUpdateSequence = 0;
    uint64 LastMaterialStateSequence = 0;
    uint64 LastLightStateSequence = 0;
    uint64 LastEnvironmentStateSequence = 0;
    FSh3dPublicationIdentity ActivePublication;
    FSh3dSceneInteractionState ActiveInteraction;
    FSh3dSceneObjectStateStore SceneObjectStateStore;
    FSh3dMaterialStateStore MaterialStateStore;
    FSh3dLightStateStore LightStateStore;
    FSh3dEnvironmentStateStore EnvironmentStateStore;
    FSh3dLiveDiagnosticState LiveDiagnosticState;
    uint32 ParentProcessId = 0;
    double NextParentProcessCheckTime = 0.0;
    FVector LastSunDirection = FVector::ZeroVector;
    FLinearColor LastSunColor = FLinearColor::Black;
    bool bLastDaylight = true;
    bool bHasSunState = false;
    TSharedPtr<struct FSh3dAsyncJsonPublisher, ESPMode::ThreadSafe> StatusPublisher;
    TUniquePtr<FSh3dLiveBridge> LiveBridge;
    const TMap<FString, FSh3dLivePayload>* LivePayloadsForMaterial = nullptr;
    uint64 PendingLiveAckGeneration = 0;
    uint64 PendingLiveAckReplyTo = 0;
    FString PendingLiveAckSha256;
    int32 PendingLiveAckFrames = 0;
    TOptional<FSh3dCameraStateUpdate> PendingCameraState;
    TOptional<FSh3dCameraSunState> LastLiveSunState;

    void PublishRendererStatus();
    void ConfigurePerformanceProfile();
    TSharedPtr<class FSh3dFrameCapture> FrameCapture;
    void ApplyLiveViewportState(const FSh3dViewportStateUpdate& Update);
    void ApplyAdaptiveQuality(bool bSettled);
    void ConfigureLumenForRuntimeGeometry();
    bool ApplyLiveScene(FSh3dLiveSceneOffer&& Offer, FString& OutError);
    bool ApplyLiveCameraState(const FSh3dCameraStateUpdate& Update);
    bool ApplyLiveSceneObjectState(const FSh3dSceneObjectStateUpdate& Update, FString& OutError);
    bool ApplyLiveSceneObjectStateBatch(const FSh3dSceneObjectStateBatch& Batch, FString& OutError);
    bool ApplyLiveGeometryUpdate(FSh3dGeometryUpdate&& Update, FString& OutError);
    bool ApplyLiveMaterialStateUpdate(const FSh3dMaterialStateUpdate& Update, FString& OutError);
    bool ApplyLiveLightStateUpdate(const FSh3dLightStateUpdate& Update, FString& OutError);
    bool ApplyLiveEnvironmentStateUpdate(
        const FSh3dEnvironmentStateUpdate& Update,
        FString& OutError);
    void ApplySceneObjectPresentation(
        FSh3dSceneObjectRuntime& Runtime,
        const FSh3dSceneObjectRuntimeState& State,
        bool bApplyVisibility);
    void ApplyCameraSunState(const TOptional<FSh3dCameraSunState>& Sun);
    bool ValidateLiveScene(
        const FSh3dLiveSceneOffer& Offer,
        const FSh3dLivePayload*& OutGeometry,
        FString& OutError) const;
    void ClearRuntimeScene();
    void ClearEnvironment();
    void ClearLights();
    void DestroyGroup(FSh3dMeshGroup& Group);
    void DestroySceneObject(FSh3dSceneObjectRuntime& Object);
    void RefreshGeometryTotals();
    void CreateAtmosphere(const TSharedPtr<class FJsonObject>& Environment);
    void CreateMeshGroup(
        const FString& GroupKey,
        const FString& Revision,
        bool bDynamic,
        const TArray<TSharedPtr<class FJsonValue>>& Sections,
        const TArray<uint8>& GeometryBytes);
    bool BuildMeshGroup(
        FSh3dMeshGroup& OutGroup,
        class USceneComponent* Parent,
        const FString& Revision,
        bool bDynamic,
        const TArray<TSharedPtr<class FJsonValue>>& Sections,
        const TArray<uint8>& GeometryBytes);
    bool EnsureVisualAsset(
        const FSh3dVisualAssetDescriptor& Asset,
        USceneComponent* StagingParent,
        const TMap<FString, FSh3dLivePayload>& Payloads,
        FString& OutError);
    bool CreateSceneObject(
        const FSh3dSceneObjectDescriptor& Descriptor,
        USceneComponent* StagingParent,
        FSh3dSceneObjectRuntime& OutRuntime,
        FString& OutError);
    bool InstallMaterialBinding(
        const FSh3dMaterialBindingDescriptor& Descriptor,
        FSh3dSceneObjectRuntime& SceneObject,
        FSh3dMaterialBindingRuntime& OutRuntime,
        FString& OutError);
    void ApplyMaterialState(
        class UMaterialInstanceDynamic& Material,
        const FSh3dMaterialState& State);
    bool CacheTextureVisualAssets(
        const TArray<FSh3dTextureVisualAssetDescriptor>& TextureAssets,
        const TMap<FString, FSh3dLivePayload>& Payloads,
        FString& OutError);
    bool EnsureTextureVisualAssetResident(
        const FString& TextureAssetId,
        FString& OutError);
    TSet<FString> CachedTextureVisualAssetIds() const;
    FString AssetCachePath(const FString& Digest, bool bTexture) const;
    bool PersistAssetSource(
        const FString& Digest,
        bool bTexture,
        const TArray<uint8>& Bytes,
        FString& OutPath);
    bool ReloadAssetSource(
        const FString& Digest,
        bool bTexture,
        TArray<uint8>& OutBytes,
        FString& OutPath) const;
    void RecordResidentAsset(
        const FString& AssetId,
        bool bTexture,
        uint64 EstimatedGpuBytes,
        const FString& DiskPath);
    void TouchResidentAsset(const FString& AssetId, bool bTexture);
    void EnforceAssetCacheBudget();
    TSet<FString> PinnedAssetKeys() const;
    void CreateLights(const TArray<TSharedPtr<class FJsonValue>>& Lights);
    bool ConfigureLiveLights(
        const TArray<FSh3dLightDescriptor>& Lights,
        FString& OutError);
    bool CreateLiveLight(
        const FSh3dLightDescriptor& Descriptor,
        FSh3dLightRuntime& OutRuntime,
        bool bInitiallyVisible,
        FString& OutError);
    void ApplyLiveLightParameters(FSh3dLightRuntime& Runtime);
    void RefreshAmbientLighting();
    void ApplyEnvironmentResources(
        const FSh3dEnvironmentState& Environment,
        const TArray<ESh3dEnvironmentResource>& ChangedResources);
    void ApplyEnvironmentMaterialOverrides(FSh3dMaterialBindingRuntime& Runtime);
    void ApplyEnvironmentDrawingMode(FSh3dMaterialBindingRuntime& Runtime);
    class UMaterialInterface* CreateMaterial(
        const TSharedPtr<class FJsonObject>& MaterialObject);
};
