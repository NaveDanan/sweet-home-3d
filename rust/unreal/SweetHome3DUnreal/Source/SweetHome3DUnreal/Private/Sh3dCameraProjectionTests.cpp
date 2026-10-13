#include "Sh3dViewerCameraActor.h"

#if WITH_DEV_AUTOMATION_TESTS
#include "Camera/CameraComponent.h"
#include "Camera/CameraTypes.h"
#include "Camera/PlayerCameraManager.h"
#include "Engine/Engine.h"
#include "Engine/GameInstance.h"
#include "Engine/World.h"
#include "Misc/AutomationTest.h"
#include "Sh3dCinematicCapture.h"
#include "Sh3dLiveBridge.h"
#include "Sh3dViewerPlayerController.h"
#include "UObject/StrongObjectPtr.h"

IMPLEMENT_SIMPLE_AUTOMATION_TEST(FSh3dCameraProjectionViewTest,
    "SweetHome3D.LiveViewport.Camera.ProjectionOffsetReachesCompiledCameraAndCaptureView",
    EAutomationTestFlags::EditorContext | EAutomationTestFlags::ClientContext | EAutomationTestFlags::EngineFilter)

IMPLEMENT_SIMPLE_AUTOMATION_TEST(FSh3dCameraManagerProjectionTest,
    "SweetHome3D.LiveViewport.Camera.ProjectionOffsetReachesPlayerCameraManager",
    EAutomationTestFlags::EditorContext | EAutomationTestFlags::ClientContext | EAutomationTestFlags::EngineFilter)

bool FSh3dCameraManagerProjectionTest::RunTest(const FString& Parameters)
{
    TStrongObjectPtr<UGameInstance> Instance(NewObject<UGameInstance>(GEngine));
    Instance->InitializeStandalone();
    UWorld* World = Instance->GetWorldContext()->World();
    ASh3dViewerCameraActor* Camera = World->SpawnActor<ASh3dViewerCameraActor>();
    ACameraActor* CenteredControl = World->SpawnActor<ACameraActor>();
    ASh3dViewerPlayerController* Controller = World->SpawnActor<ASh3dViewerPlayerController>();
    // Standalone automation worlds do not start play, so construct the same
    // standard manager the controller creates when the viewer starts.
    APlayerCameraManager* Manager = World->SpawnActor<APlayerCameraManager>();
    Controller->PlayerCameraManager = Manager;
    if (Manager)
    {
        // The fixture has no local player. Evaluate the real view target here
        // rather than waiting for replicated client camera updates.
        Manager->bUseClientSideCameraUpdates = false;
        Manager->InitializeFor(Controller);
    }
    if (!Manager)
    {
        AddError(TEXT("camera-manager fixture has no player camera manager"));
    }
    else
    {
        Controller->ViewCamera = Camera;
        auto ReadPlayerView = [&](ACameraActor* ViewTarget)
        {
            Controller->SetViewTarget(ViewTarget);
            TestEqual(TEXT("player view target is the requested camera actor"), Manager->GetViewTarget(), static_cast<AActor*>(ViewTarget));
            Manager->UpdateCamera(0.0f);
            return Manager->GetCameraCacheView();
        };
        const FMinimalViewInfo Initial = ReadPlayerView(Camera);
        const FMinimalViewInfo Control = ReadPlayerView(CenteredControl);
        TestTrue(TEXT("zero-offset player camera matches the standard camera component"), Initial.Equals(Control));

        FSh3dCameraStateUpdate Live;
        Live.CameraSequence = 1;
        Live.CameraKind = TEXT("observer");
        Live.PositionCm = FVector(818.9, 1572.3, 815.0);
        Live.Forward = -FVector::ForwardVector;
        Live.Up = FVector::UpVector;
        Live.HorizontalFieldOfViewDegrees = 90.0f;
        Live.ProjectionOffset = FVector2D(.2, .1);
        TestTrue(TEXT("authoritative shift enters the camera-manager view target"),
            Controller->ApplyAuthoritativeCamera(Live));
        FMinimalViewInfo ComponentView;
        Camera->GetCameraComponent()->GetCameraView(0.0f, ComponentView);
        TestEqual(TEXT("the default component returns the authored shift"),
            ComponentView.OffCenterProjectionOffset, Live.ProjectionOffset);
        TestEqual(TEXT("the default component returns the authoritative position"),
            ComponentView.Location, Live.PositionCm);
        const FMinimalViewInfo Shifted = ReadPlayerView(Camera);
        TestEqual(TEXT("actual player camera cache retains authored shift"),
            Shifted.OffCenterProjectionOffset, Live.ProjectionOffset);
        const FVector4 Clip = Shifted.CalculateProjectionMatrix().TransformFVector4(
            FVector4(0.0, 0.0, 1000.0, 1.0));
        TestTrue(TEXT("player camera matrix moves image center by the signed clip offset"),
            FVector2D(Clip.X / Clip.W, Clip.Y / Clip.W).Equals(FVector2D(-.2, -.1), 1.e-6));
        TestEqual(TEXT("player camera keeps the authoritative position"), Shifted.Location, Live.PositionCm);
        TestEqual(TEXT("player camera keeps horizontal FOV"), Shifted.FOV, 90.0f);

        FSh3dCinematicCaptureRequest Capture;
        Capture.Position = Live.PositionCm;
        Capture.Forward = Live.Forward;
        Capture.Up = Live.Up;
        Capture.HorizontalFieldOfViewDegrees = 90.0f;
        Capture.ProjectionOffset = FVector2D(-.31, .42);
        FMinimalViewInfo CaptureView = Shifted;
        Sh3dCinematicCaptureTest::ApplyRequestView(Capture, CaptureView);
        TestEqual(TEXT("capture overrides the actual player view with the composed tile shift"),
            CaptureView.OffCenterProjectionOffset, Capture.ProjectionOffset);
        Capture.ProjectionOffset = FVector2D::ZeroVector;
        Sh3dCinematicCaptureTest::ApplyRequestView(Capture, CaptureView);
        TestEqual(TEXT("an explicit centered capture overrides a shifted player view"),
            CaptureView.OffCenterProjectionOffset, FVector2D::ZeroVector);
        TestEqual(TEXT("capture does not alter the subsequent player view"),
            ReadPlayerView(Camera).OffCenterProjectionOffset, Live.ProjectionOffset);

        TestTrue(TEXT("legacy external camera resets the player view"),
            Controller->ApplyExternalCamera(Live.PositionCm, Live.Forward, Live.Up,
                90.0f, TEXT("observer"), 1));
        const FMinimalViewInfo Reset = ReadPlayerView(Camera);
        TestEqual(TEXT("player camera resets to centered projection"),
            Reset.OffCenterProjectionOffset, FVector2D::ZeroVector);
        const FVector4 ResetClip = Reset.CalculateProjectionMatrix().TransformFVector4(
            FVector4(0.0, 0.0, 1000.0, 1.0));
        TestTrue(TEXT("the player camera principal point returns to center"),
            FVector2D(ResetClip.X / ResetClip.W, ResetClip.Y / ResetClip.W).IsNearlyZero());
    }
    Instance->Shutdown();
    GEngine->DestroyWorldContext(World);
    World->DestroyWorld(false);
    return true;
}

bool FSh3dCameraProjectionViewTest::RunTest(const FString& Parameters)
{
    TStrongObjectPtr<UGameInstance> Instance(NewObject<UGameInstance>(GEngine));
    Instance->InitializeStandalone();
    UWorld* World = Instance->GetWorldContext()->World();
    ASh3dViewerCameraActor* Camera = World->SpawnActor<ASh3dViewerCameraActor>();
    ACameraActor* CenteredControl = World->SpawnActor<ACameraActor>();
    ASh3dViewerPlayerController* Controller = World->SpawnActor<ASh3dViewerPlayerController>();
    Controller->ViewCamera = Camera;
    // Standalone automation worlds do not begin play or auto-activate cameras.
    Camera->GetCameraComponent()->Activate(true);
    CenteredControl->GetCameraComponent()->Activate(true);

    FMinimalViewInfo Initial, Control;
    Camera->CalcCamera(0.0f, Initial);
    CenteredControl->CalcCamera(0.0f, Control);
    TestTrue(TEXT("zero-offset camera retains the standard camera view"), Initial.Equals(Control));
    const FVector2D ManualOffset(.2, .1);
    TestTrue(TEXT("a finite signed camera offset is accepted"), Camera->SetProjectionOffset(ManualOffset));
    FMinimalViewInfo Shifted;
    Camera->CalcCamera(0.0f, Shifted);
    TestEqual(TEXT("persistent shift reaches actual CalcCamera view"), Shifted.OffCenterProjectionOffset, ManualOffset);
    auto PrincipalPoint = [](const FMinimalViewInfo& View)
    {
        const FVector4 Clip = View.CalculateProjectionMatrix().TransformFVector4(FVector4(0.0, 0.0, 1000.0, 1.0));
        return FVector2D(Clip.X / Clip.W, Clip.Y / Clip.W);
    };
    TestTrue(TEXT("engine matrix moves the principal point by the signed clip offset"),
        PrincipalPoint(Shifted).Equals(FVector2D(-.2, -.1), 1.e-6));
    TestFalse(TEXT("finite doubles outside the float32 camera contract are rejected"),
        Camera->SetProjectionOffset(FVector2D(1.e40, 0.0)));
    TestEqual(TEXT("an invalid direct offset cannot replace valid camera state"),
        Camera->GetProjectionOffset(), ManualOffset);

    const FVector Position(818.9, 1572.3, 815.0);
    const FVector2D LiveOffset(-.12, .18);
    FSh3dCameraStateUpdate Live;
    Live.CameraSequence = 1;
    Live.CameraKind = TEXT("observer");
    Live.PositionCm = Position;
    Live.Forward = -FVector::ForwardVector;
    Live.Up = FVector::UpVector;
    Live.HorizontalFieldOfViewDegrees = 90.0f;
    Live.ProjectionOffset = LiveOffset;
    TestTrue(TEXT("authoritative camera is applied"), Controller->ApplyAuthoritativeCamera(Live));
    TestEqual(TEXT("live camera carries its projection state"), Camera->GetProjectionOffset(), LiveOffset);
    Camera->CalcCamera(0.0f, Shifted);
    TestEqual(TEXT("live projection reaches the rendered camera view"), Shifted.OffCenterProjectionOffset, LiveOffset);
    TestEqual(TEXT("projection does not move the camera"), Shifted.Location, Position);
    TestEqual(TEXT("projection retains the horizontal field of view"), Shifted.FOV, 90.0f);

    Camera->AddActorWorldOffset(FVector(12.0, 4.0, 3.0));
    Camera->AddActorWorldRotation(FRotator(0.0, 15.0, 0.0));
    Camera->GetCameraComponent()->SetFieldOfView(85.0f);
    Camera->CalcCamera(0.0f, Shifted);
    TestEqual(TEXT("pan/rotation/zoom retain camera-local shift"), Shifted.OffCenterProjectionOffset, LiveOffset);
    TestEqual(TEXT("motion keeps the real moved actor location"), Shifted.Location, Camera->GetActorLocation());

    const FVector2D RecoveredOffset(.08, -.14);
    TestTrue(TEXT("external/recovered camera accepts a persistent offset"),
        Controller->ApplyExternalCamera(Position, -FVector::ForwardVector, FVector::UpVector,
            96.0f, TEXT("observer"), 1, RecoveredOffset));
    Camera->CalcCamera(0.0f, Shifted);
    TestEqual(TEXT("external/recovery projection reaches the view"), Shifted.OffCenterProjectionOffset, RecoveredOffset);
    TestTrue(TEXT("legacy external camera remains accepted"),
        Controller->ApplyExternalCamera(Position, -FVector::ForwardVector, FVector::UpVector,
            90.0f, TEXT("observer"), 2));
    TestEqual(TEXT("legacy/default recall resets an earlier shifted view"), Camera->GetProjectionOffset(), FVector2D::ZeroVector);
    TestFalse(TEXT("external float-overflow offset is rejected before applying its pose"),
        Controller->ApplyExternalCamera(Position + FVector(100.0, 0.0, 0.0),
            -FVector::ForwardVector, FVector::UpVector, 63.0f, TEXT("observer"), 3, FVector2D(1.e40, 0.0)));
    TestEqual(TEXT("invalid external projection leaves the prior pose intact"), Camera->GetActorLocation(), Position);
    TestTrue(TEXT("rejected external state does not consume its sequence"),
        Controller->ApplyExternalCamera(Position, -FVector::ForwardVector, FVector::UpVector,
            90.0f, TEXT("observer"), 3, FVector2D::ZeroVector));

    Camera->SetProjectionOffset(ManualOffset);
    Camera->CalcCamera(0.0f, Shifted);
    FSh3dCinematicCaptureRequest Capture;
    Capture.Position = Position;
    Capture.Forward = -FVector::ForwardVector;
    Capture.Up = FVector::UpVector;
    Capture.HorizontalFieldOfViewDegrees = 90.0f;
    // This is already the full-camera/tile composition supplied by Rust.
    Capture.ProjectionOffset = FVector2D(-.31, .42);
    Sh3dCinematicCaptureTest::ApplyRequestView(Capture, Shifted);
    TestEqual(TEXT("explicit capture projection overrides the persistent actor once"),
        Shifted.OffCenterProjectionOffset, Capture.ProjectionOffset);
    TestTrue(TEXT("capture engine matrix uses only the composed request"),
        PrincipalPoint(Shifted).Equals(FVector2D(.31, -.42), 1.e-6));
    TestEqual(TEXT("capture override does not mutate persistent live camera shift"), Camera->GetProjectionOffset(), ManualOffset);

    Instance->Shutdown();
    GEngine->DestroyWorldContext(World);
    World->DestroyWorld(false);
    return true;
}
#endif
