#pragma once

#include "CoreMinimal.h"
#include "GameFramework/PlayerController.h"
#include "Sh3dViewerPlayerController.generated.h"

UCLASS()
class SWEETHOME3DUNREAL_API ASh3dViewerPlayerController : public APlayerController
{
    GENERATED_BODY()

public:
    ASh3dViewerPlayerController();

    virtual void BeginPlay() override;
    virtual void PlayerTick(float DeltaTime) override;
    virtual void SetupInputComponent() override;

    bool ApplyExternalCamera(
        const FVector& Position,
        const FVector& Forward,
        const FVector& Up,
        float HorizontalFieldOfViewDegrees,
        const FString& CameraKind,
        int64 Sequence,
        const FVector2D& ProjectionOffset = FVector2D::ZeroVector);
    bool ApplyAuthoritativeCamera(const struct FSh3dCameraStateUpdate& Update);

private:
    friend class FSh3dHudPhysicalPixelsTest;
    friend class FSh3dHostInfoStateTest;
    friend class FSh3dCameraProjectionViewTest;
    friend class FSh3dCameraManagerProjectionTest;
    UPROPERTY()
    TObjectPtr<class ACameraActor> ViewCamera;

    float ForwardAxis = 0.0f;
    float RightAxis = 0.0f;
    float UpAxis = 0.0f;
    float CurrentFov = 75.0f;
    FVector OrbitPivot = FVector::ZeroVector;
    float OrbitDistance = 0.0f;
    bool bHasOrbitPivot = false;
    int64 LastExternalSequence = -1;
    uint64 LastAuthoritativeCameraSequence = 0;
    uint64 FeedbackSequence = 0;
    FString ActiveCameraKind = TEXT("top");
    FString SessionDirectory;
    double LastCameraPublishTime = 0.0;
    bool bCameraChanged = false;
    bool bEmbeddedHostAuthority = false;
    bool bExplicitDiagnosticMode = false;
    FVector2D LastPointerPosition = FVector2D::ZeroVector;
    bool bTrackingPointer = false;
    uint8 ActiveNavigationAction = 0;
    double NextNavigationRepeatTime = 0.0;
    /// Set once the host has published a navigation state, which means it owns
    /// the pointer and this process must not drive the pad itself.
    bool bHostOwnsNavigationPointer = false;
    int64 LastNavigationStateSequence = -1;
    FString LastNavigationStateJson;
    FTimerHandle NavigationPollTimer;
    TSharedPtr<struct FSh3dAsyncJsonPublisher, ESPMode::ThreadSafe> CameraPublisher;
    TWeakObjectPtr<class ASh3dSceneActor> SceneActor;
    double TelemetryElapsedSeconds = 0.0;
    double TelemetryFrameSeconds = 0.0;
    float TelemetryPeakFrameSeconds = 0.0f;
    int32 TelemetryFrameCount = 0;
    TArray<float> TelemetryFrameMilliseconds;
    uint64 TelemetryWindowSequence = 0;

    void SetForward(float Value);
    void SetRight(float Value);
    void SetUp(float Value);
    void Zoom(float Value);
    bool UpdateHudNavigation();
    bool GetHudMousePosition(float& MouseX, float& MouseY);
    void PollHostNavigationState();
    void RecordFrameTelemetry(float DeltaTime);
    void ApplyNavigationAction(uint8 Action);
    void UpdatePointerNavigation();
    void ApplyPointerDrag(float DeltaX, float DeltaY);
    void PanCamera(float DeltaX, float DeltaY);
    void DollyCamera(float DeltaCentimeters);
    void RotateCamera(float YawDegrees, float PitchDegrees);
    void PublishCameraState();
    bool EmbeddedAuthorityActive();
};
