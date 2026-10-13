#include "Sh3dViewerPlayerController.h"

#include "Camera/CameraActor.h"
#include "Camera/CameraComponent.h"
#include "Components/InputComponent.h"
#include "Dom/JsonObject.h"
#include "Engine/LocalPlayer.h"
#include "Engine/World.h"
#include "EngineUtils.h"
#include "Misc/CommandLine.h"
#include "Misc/FileHelper.h"
#include "Misc/Paths.h"
#include "Serialization/JsonSerializer.h"
#include "Sh3dAsyncJsonPublisher.h"
#include "Sh3dSceneActor.h"
#include "Sh3dViewerHUD.h"
#include "Sh3dViewerCameraActor.h"
#include "TimerManager.h"

namespace
{
    /// Lowest elevation panning may take the aerial pivot or the observer's
    /// eye to, matching the host's `AERIAL_VIEW_MIN_CENTER_ELEVATION_CM`.
    constexpr float GMinimumViewElevationCm = 10.0f;

    /// Makes the camera project exactly like Sweet Home 3D's own 3D view.
    ///
    /// The host hands over the home camera's *horizontal* field of view, the
    /// angle Java 3D, SunFlow and the GPU raster all keep fixed while the
    /// vertical angle follows the panel's aspect ratio. Unreal's local player
    /// defaults to the opposite (`AspectRatio_MaintainYFOV` in
    /// `BaseEngine.ini`), which reads that same angle as the vertical one:
    /// a 16:9 panel then shows a 95° horizontal view instead of 63°, and the
    /// wide, short panel of a docked 3D card stretches to well over 140°,
    /// smearing everything near the edges diagonally. Overriding the
    /// constraint on the component wins over both the local player and the
    /// configuration layers, so it holds whatever build of the viewer runs.
    ///
    /// The renderer is embedded in a freely resizable Sweet Home 3D panel. A
    /// constrained camera would keep Unreal's default 16:9 filmback and add
    /// pillar/letterbox bars whenever the panel has another aspect ratio, so
    /// the viewport drives the projection instead and Unreal fills the whole
    /// child window while preserving geometry proportions.
    void ConfigureViewportProjection(UCameraComponent& CameraComponent, float HorizontalFovDegrees)
    {
        CameraComponent.SetFieldOfView(HorizontalFovDegrees);
        CameraComponent.SetConstraintAspectRatio(false);
        CameraComponent.bOverrideAspectRatioAxisConstraint = true;
        CameraComponent.SetAspectRatioAxisConstraint(AspectRatio_MaintainXFOV);
    }
}

ASh3dViewerPlayerController::ASh3dViewerPlayerController()
{
    PrimaryActorTick.bCanEverTick = true;
    bShowMouseCursor = true;
    bEnableClickEvents = true;
    bEnableMouseOverEvents = true;
}

void ASh3dViewerPlayerController::BeginPlay()
{
    Super::BeginPlay();
    SetInputMode(FInputModeGameOnly());
    FParse::Value(FCommandLine::Get(), TEXT("Sh3dSession="), SessionDirectory);
    SessionDirectory.TrimQuotesInline();
    FString LiveSessionId;
    FParse::Value(FCommandLine::Get(), TEXT("Sh3dSessionId="), LiveSessionId);
    LiveSessionId.TrimQuotesInline();
    FString ViewportMode;
    FParse::Value(FCommandLine::Get(), TEXT("Sh3dViewportMode="), ViewportMode);
    ViewportMode.TrimQuotesInline();
    bExplicitDiagnosticMode = ViewportMode.Equals(
        TEXT("StandaloneDiagnostic"), ESearchCase::IgnoreCase);
    bEmbeddedHostAuthority = Sh3dLiveBridgeProtocol::IsLowerHex(LiveSessionId, 32)
        && !bExplicitDiagnosticMode;
    if (!SessionDirectory.IsEmpty() && !bEmbeddedHostAuthority)
    {
        CameraPublisher = MakeShared<FSh3dAsyncJsonPublisher, ESPMode::ThreadSafe>(
            SessionDirectory,
            TEXT("camera-out.next.json"),
            TEXT("camera-out.json"));
    }
    // The embedded child window is click-through, so even when the host owns
    // the camera it still publishes which pad control is hovered or held.
    // Polling that state is purely visual and keeps the HUD pad as responsive
    // as the host-painted one.
    if (!SessionDirectory.IsEmpty())
    {
        GetWorldTimerManager().SetTimer(
            NavigationPollTimer,
            this,
            &ASh3dViewerPlayerController::PollHostNavigationState,
            1.0f / 60.0f,
            true,
            0.0f);
    }

    ViewCamera = GetWorld()->SpawnActor<ASh3dViewerCameraActor>();
    if (ViewCamera)
    {
        ViewCamera->SetActorLocation(FVector(600.0, -900.0, 650.0));
        ViewCamera->SetActorRotation(FRotator(-25.0, 55.0, 0.0));
        ConfigureViewportProjection(*ViewCamera->GetCameraComponent(), CurrentFov);
        SetViewTarget(ViewCamera);
    }
    // Belt and braces for any view that bypasses the camera component (for
    // instance while the view target is being blended or is missing).
    if (ULocalPlayer* LocalPlayer = GetLocalPlayer())
    {
        LocalPlayer->AspectRatioAxisConstraint = AspectRatio_MaintainXFOV;
    }
}

void ASh3dViewerPlayerController::SetupInputComponent()
{
    Super::SetupInputComponent();
    InputComponent->BindAxis(TEXT("MoveForward"), this, &ASh3dViewerPlayerController::SetForward);
    InputComponent->BindAxis(TEXT("MoveRight"), this, &ASh3dViewerPlayerController::SetRight);
    InputComponent->BindAxis(TEXT("MoveUp"), this, &ASh3dViewerPlayerController::SetUp);
    InputComponent->BindAxis(TEXT("Zoom"), this, &ASh3dViewerPlayerController::Zoom);
}

void ASh3dViewerPlayerController::PlayerTick(float DeltaTime)
{
    Super::PlayerTick(DeltaTime);
    RecordFrameTelemetry(DeltaTime);
    if (WasInputKeyJustPressed(EKeys::LeftMouseButton))
    {
        float MouseX = 0.0f;
        float MouseY = 0.0f;
        if (GetHudMousePosition(MouseX, MouseY))
        {
            if (ASh3dViewerHUD* ViewerHUD = Cast<ASh3dViewerHUD>(GetHUD()))
            {
                if (ViewerHUD->IsInfoButtonAt(FVector2D(MouseX, MouseY)))
                {
                    ViewerHUD->ToggleInfoPanel();
                }
            }
        }
    }
    if (!ViewCamera)
    {
        return;
    }

    if (EmbeddedAuthorityActive())
    {
        ForwardAxis = 0.0f;
        RightAxis = 0.0f;
        UpAxis = 0.0f;
        bCameraChanged = false;
        return;
    }

    if (!UpdateHudNavigation() && !bHostOwnsNavigationPointer)
    {
        UpdatePointerNavigation();
    }

    const float Speed = IsInputKeyDown(EKeys::LeftShift) ? 1200.0f : 350.0f;
    FVector Delta = FVector::ZeroVector;
    const FRotator Rotation = ViewCamera->GetActorRotation();
    Delta += Rotation.Vector() * ForwardAxis;
    Delta += FRotationMatrix(Rotation).GetScaledAxis(EAxis::Y) * RightAxis;
    Delta += FVector::UpVector * UpAxis;
    if (!Delta.IsNearlyZero())
    {
        ViewCamera->AddActorWorldOffset(Delta.GetSafeNormal() * Speed * DeltaTime);
        bCameraChanged = true;
    }

    const double Now = FPlatformTime::Seconds();
    if (bCameraChanged && Now - LastCameraPublishTime >= 0.05)
    {
        PublishCameraState();
        LastCameraPublishTime = Now;
        bCameraChanged = false;
    }
}

bool ASh3dViewerPlayerController::ApplyExternalCamera(
    const FVector& Position,
    const FVector& Forward,
    const FVector& Up,
    float HorizontalFieldOfViewDegrees,
    const FString& CameraKind,
    int64 Sequence,
    const FVector2D& ProjectionOffset)
{
    if (!ViewCamera)
    {
        return false;
    }
    if (Sequence <= LastExternalSequence)
    {
        return true;
    }
    if (ASh3dViewerCameraActor* ViewerCamera = Cast<ASh3dViewerCameraActor>(ViewCamera))
    {
        if (!ViewerCamera->SetProjectionOffset(ProjectionOffset))
        {
            return false;
        }
    }
    else if (!ProjectionOffset.IsZero())
    {
        return false;
    }
    LastExternalSequence = Sequence;
    bCameraChanged = false;
    ActiveCameraKind = CameraKind;
    CurrentFov = FMath::Clamp(HorizontalFieldOfViewDegrees, 20.0f, 140.0f);
    ViewCamera->SetActorLocation(Position);
    ViewCamera->SetActorRotation(FRotationMatrix::MakeFromXZ(Forward.GetSafeNormal(), Up.GetSafeNormal()).Rotator());
    bHasOrbitPivot = false;
    if (CameraKind.Equals(TEXT("top"), ESearchCase::IgnoreCase)
        && Forward.Z < -UE_SMALL_NUMBER)
    {
        const float DistanceToGround = -Position.Z / Forward.Z;
        if (DistanceToGround > 0.0f)
        {
            OrbitPivot = Position + Forward * DistanceToGround;
            OrbitDistance = DistanceToGround;
            bHasOrbitPivot = true;
        }
    }
    ConfigureViewportProjection(*ViewCamera->GetCameraComponent(), CurrentFov);
    return true;
}

bool ASh3dViewerPlayerController::ApplyAuthoritativeCamera(
    const FSh3dCameraStateUpdate& Update)
{
    if (!ViewCamera)
    {
        return false;
    }
    if (Update.CameraSequence <= LastAuthoritativeCameraSequence)
    {
        return true;
    }
    if (ASh3dViewerCameraActor* ViewerCamera = Cast<ASh3dViewerCameraActor>(ViewCamera))
    {
        if (!ViewerCamera->SetProjectionOffset(Update.ProjectionOffset))
        {
            return false;
        }
    }
    else if (!Update.ProjectionOffset.IsZero())
    {
        return false;
    }
    LastAuthoritativeCameraSequence = Update.CameraSequence;
    bCameraChanged = false;
    ActiveCameraKind = Update.CameraKind;
    CurrentFov = Update.HorizontalFieldOfViewDegrees;
    const FVector Forward = Update.Forward.GetSafeNormal();
    const FVector Up = Update.Up.GetSafeNormal();
    ViewCamera->SetActorLocation(Update.PositionCm);
    ViewCamera->SetActorRotation(FRotationMatrix::MakeFromXZ(Forward, Up).Rotator());
    bHasOrbitPivot = false;
    if (Update.CameraKind == TEXT("top") && Forward.Z < -UE_SMALL_NUMBER)
    {
        const float DistanceToGround = -Update.PositionCm.Z / Forward.Z;
        if (DistanceToGround > 0.0f)
        {
            OrbitPivot = Update.PositionCm + Forward * DistanceToGround;
            OrbitDistance = DistanceToGround;
            bHasOrbitPivot = true;
        }
    }
    ConfigureViewportProjection(*ViewCamera->GetCameraComponent(), CurrentFov);
    return true;
}

bool ASh3dViewerPlayerController::EmbeddedAuthorityActive()
{
    if (!SceneActor.IsValid())
    {
        for (TActorIterator<ASh3dSceneActor> It(GetWorld()); It; ++It)
        {
            SceneActor = *It;
            break;
        }
    }
    if (SceneActor.IsValid() && SceneActor->HasLiveCameraChannel())
    {
        return SceneActor->IsEmbeddedCameraAuthority();
    }
    return bEmbeddedHostAuthority;
}

void ASh3dViewerPlayerController::SetForward(float Value) { ForwardAxis = Value; }
void ASh3dViewerPlayerController::SetRight(float Value) { RightAxis = Value; }
void ASh3dViewerPlayerController::SetUp(float Value) { UpAxis = Value; }

bool ASh3dViewerPlayerController::GetHudMousePosition(float& MouseX, float& MouseY)
{
    if (!GetMousePosition(MouseX, MouseY))
    {
        return false;
    }
    if (!SceneActor.IsValid() && GetWorld())
    {
        for (TActorIterator<ASh3dSceneActor> It(GetWorld()); It; ++It)
        {
            SceneActor = *It;
            break;
        }
    }
    if (const ASh3dSceneActor* Scene = SceneActor.Get())
    {
        const FIntPoint PhysicalSize = Scene->GetViewportPhysicalSize();
        int32 ImageWidth = 0, ImageHeight = 0;
        GetViewportSize(ImageWidth, ImageHeight);
        if (PhysicalSize.X > 1 && PhysicalSize.Y > 1 && ImageWidth > 0 && ImageHeight > 0)
        {
            // Slate reports pointer positions in scene-image pixels. HUD hit
            // areas and host-forwarded navigation records use panel pixels.
            MouseX *= static_cast<float>(PhysicalSize.X) / ImageWidth;
            MouseY *= static_cast<float>(PhysicalSize.Y) / ImageHeight;
        }
    }
    return true;
}

bool ASh3dViewerPlayerController::UpdateHudNavigation()
{
    ASh3dViewerHUD* ViewerHUD = Cast<ASh3dViewerHUD>(GetHUD());
    if (!ViewerHUD)
    {
        return false;
    }
    if (bHostOwnsNavigationPointer)
    {
        // The embedded child is click-through. The host owns both pointer
        // movement and button repeat, while this controller only mirrors state.
        return false;
    }
    if (!IsInputKeyDown(EKeys::LeftMouseButton))
    {
        ActiveNavigationAction = static_cast<uint8>(ESh3dNavigationAction::None);
        ViewerHUD->SetActiveNavigationAction(ESh3dNavigationAction::None);
        float HoverX = 0.0f;
        float HoverY = 0.0f;
        if (GetHudMousePosition(HoverX, HoverY))
        {
            // Standalone runs do see the pointer, so the pad highlights the
            // control under it exactly like the reference artwork's `:hover`.
            ESh3dNavigationGlyph Hovered = ESh3dNavigationGlyph::Plus;
            const bool bHovered = ViewerHUD->NavigationGlyphAt(FVector2D(HoverX, HoverY), Hovered);
            ViewerHUD->SetNavigationPointerState(bHovered ? &Hovered : nullptr, nullptr);
        }
        return false;
    }

    float MouseX = 0.0f;
    float MouseY = 0.0f;
    if (!GetHudMousePosition(MouseX, MouseY))
    {
        return false;
    }
    const ESh3dNavigationAction HoveredAction =
        ViewerHUD->NavigationActionAt(FVector2D(MouseX, MouseY));
    {
        ESh3dNavigationGlyph Hovered = ESh3dNavigationGlyph::Plus;
        const bool bHovered = ViewerHUD->NavigationGlyphAt(FVector2D(MouseX, MouseY), Hovered);
        ViewerHUD->SetNavigationPointerState(bHovered ? &Hovered : nullptr, nullptr);
    }
    if (WasInputKeyJustPressed(EKeys::LeftMouseButton))
    {
        ActiveNavigationAction = static_cast<uint8>(HoveredAction);
        NextNavigationRepeatTime = FPlatformTime::Seconds() + 0.16;
        if (HoveredAction != ESh3dNavigationAction::None)
        {
            ApplyNavigationAction(ActiveNavigationAction);
        }
    }

    const ESh3dNavigationAction ActiveAction =
        static_cast<ESh3dNavigationAction>(ActiveNavigationAction);
    if (ActiveAction == ESh3dNavigationAction::None)
    {
        return false;
    }
    bTrackingPointer = false;
    const bool bArmed = HoveredAction == ActiveAction;
    ViewerHUD->SetActiveNavigationAction(
        bArmed ? ActiveAction : ESh3dNavigationAction::None);
    const double Now = FPlatformTime::Seconds();
    if (bArmed && Now >= NextNavigationRepeatTime)
    {
        ApplyNavigationAction(ActiveNavigationAction);
        NextNavigationRepeatTime = Now + 0.08;
    }
    return true;
}

/// Reads the pad's pointer state from the host. The embedded child window is
/// click-through, so this process never sees the pointer: without this channel
/// the pad could never light a control up on hover or while it is held.
void ASh3dViewerPlayerController::PollHostNavigationState()
{
    if (SessionDirectory.IsEmpty())
    {
        return;
    }

    const FString Path = FPaths::Combine(SessionDirectory, TEXT("navigation-state.json"));
    FString Json;
    if (!FFileHelper::LoadFileToString(Json, *Path))
    {
        return;
    }
    if (Json == LastNavigationStateJson)
    {
        return;
    }
    TSharedPtr<FJsonObject> Root;
    const TSharedRef<TJsonReader<>> Reader = TJsonReaderFactory<>::Create(Json);
    if (!FJsonSerializer::Deserialize(Reader, Root) || !Root.IsValid())
    {
        return;
    }

    ASh3dViewerHUD* ViewerHUD = Cast<ASh3dViewerHUD>(GetHUD());
    if (!ViewerHUD)
    {
        return;
    }
    bHostOwnsNavigationPointer = true;
    const int64 Sequence = static_cast<int64>(Root->GetNumberField(TEXT("sequence")));
    if (Sequence == LastNavigationStateSequence)
    {
        LastNavigationStateJson = MoveTemp(Json);
        return;
    }
    LastNavigationStateSequence = Sequence;
    LastNavigationStateJson = MoveTemp(Json);

    // The embedded HWND is click-through. The host owns this visibility;
    // omission retains the legacy standalone/native toggle behavior.
    bool bInfoPanelVisible = false;
    if (Root->TryGetBoolField(TEXT("info_panel_visible"), bInfoPanelVisible))
    {
        ViewerHUD->SetInfoPanelVisible(bInfoPanelVisible);
    }

    ESh3dNavigationGlyph Hovered = ESh3dNavigationGlyph::Plus;
    ESh3dNavigationGlyph Pressed = ESh3dNavigationGlyph::Plus;
    FString HoveredName;
    FString PressedName;
    Root->TryGetStringField(TEXT("hovered"), HoveredName);
    Root->TryGetStringField(TEXT("pressed"), PressedName);
    const bool bHovered = ASh3dViewerHUD::NavigationGlyphFromBridgeName(HoveredName, Hovered);
    const bool bPressed = ASh3dViewerHUD::NavigationGlyphFromBridgeName(PressedName, Pressed);
    ViewerHUD->SetNavigationPointerState(bHovered ? &Hovered : nullptr, bPressed ? &Pressed : nullptr);
}

void ASh3dViewerPlayerController::RecordFrameTelemetry(float DeltaTime)
{
    const float BoundedDeltaTime = FMath::Clamp(DeltaTime, 0.0f, 1.0f);
    TelemetryElapsedSeconds += BoundedDeltaTime;
    TelemetryFrameSeconds += BoundedDeltaTime;
    TelemetryPeakFrameSeconds = FMath::Max(TelemetryPeakFrameSeconds, BoundedDeltaTime);
    ++TelemetryFrameCount;
    TelemetryFrameMilliseconds.Add(DeltaTime * 1000.0f);
    if (TelemetryElapsedSeconds < 1.0 || TelemetryFrameCount == 0)
    {
        return;
    }

    if (!SceneActor.IsValid())
    {
        for (TActorIterator<ASh3dSceneActor> It(GetWorld()); It; ++It)
        {
            SceneActor = *It;
            break;
        }
    }
    if (SceneActor.IsValid() && TelemetryFrameSeconds > UE_SMALL_NUMBER)
    {
        SceneActor->UpdateFrameDistribution(++TelemetryWindowSequence, TelemetryFrameMilliseconds);
        SceneActor->UpdateFrameTelemetry(
            static_cast<float>(TelemetryFrameCount / TelemetryFrameSeconds),
            static_cast<float>(TelemetryFrameSeconds * 1000.0 / TelemetryFrameCount),
            TelemetryPeakFrameSeconds * 1000.0f);
    }
    TelemetryElapsedSeconds = 0.0;
    TelemetryFrameSeconds = 0.0;
    TelemetryPeakFrameSeconds = 0.0f;
    TelemetryFrameCount = 0;
    TelemetryFrameMilliseconds.Reset();
}

void ASh3dViewerPlayerController::ApplyNavigationAction(uint8 Action)
{
    const bool bShiftDown = IsInputKeyDown(EKeys::LeftShift) || IsInputKeyDown(EKeys::RightShift);
    // Every pad control moves the camera towards the side it sits on. The
    // observer turns in place, so its yaw and pitch follow the loops directly;
    // the aerial camera orbits its pivot the opposite way round, so the left
    // loop swings it left and the top loop lifts it, like the host does.
    const bool bTop = ActiveCameraKind.Equals(TEXT("top"), ESearchCase::IgnoreCase) && bHasOrbitPivot;
    const float TurnSign = bTop ? -1.0f : 1.0f;
    // Grab-style drag pixels per step. The aerial camera pans a fixed share of
    // the viewport per step, which `PanCamera` turns into the same share of
    // the visible scene at any zoom, matching the host's
    // `AERIAL_PAD_PAN_VIEW_FRACTION`.
    float PanPixels = bShiftDown ? 10.0f : 2.0f;
    if (bTop)
    {
        int32 ViewportWidth = 0;
        int32 ViewportHeight = 0;
        GetViewportSize(ViewportWidth, ViewportHeight);
        if (ViewportWidth > 0)
        {
            PanPixels = static_cast<float>(ViewportWidth) * 0.03f * (bShiftDown ? 1.0f : 0.2f);
        }
    }
    switch (static_cast<ESh3dNavigationAction>(Action))
    {
        case ESh3dNavigationAction::TurnLeft:
            RotateCamera(TurnSign * (bShiftDown ? -5.0f : -1.0f), 0.0f);
            break;
        case ESh3dNavigationAction::GoForward:
            DollyCamera(bShiftDown ? 12.5f : 2.5f);
            break;
        case ESh3dNavigationAction::TurnRight:
            RotateCamera(TurnSign * (bShiftDown ? 5.0f : 1.0f), 0.0f);
            break;
        case ESh3dNavigationAction::GoBackward:
            DollyCamera(bShiftDown ? -12.5f : -2.5f);
            break;
        case ESh3dNavigationAction::TurnUp:
            RotateCamera(0.0f, TurnSign * 1.8f);
            break;
        case ESh3dNavigationAction::TurnDown:
            RotateCamera(0.0f, TurnSign * -1.8f);
            break;
        // `PanCamera` takes grab-style drag pixels: positive X drags the scene
        // right (strafing left) and positive Y raises the camera, matching the
        // host's `NavigationButton` translation deltas.
        case ESh3dNavigationAction::StrafeLeft:
            PanCamera(PanPixels, 0.0f);
            break;
        case ESh3dNavigationAction::StrafeRight:
            PanCamera(-PanPixels, 0.0f);
            break;
        case ESh3dNavigationAction::ElevateUp:
            PanCamera(0.0f, PanPixels);
            break;
        case ESh3dNavigationAction::ElevateDown:
            PanCamera(0.0f, -PanPixels);
            break;
        case ESh3dNavigationAction::None:
        default:
            break;
    }
}

void ASh3dViewerPlayerController::UpdatePointerNavigation()
{
    const bool bPrimaryDown = IsInputKeyDown(EKeys::LeftMouseButton);
    const bool bMiddleDown = IsInputKeyDown(EKeys::MiddleMouseButton);
    if (!bPrimaryDown && !bMiddleDown)
    {
        bTrackingPointer = false;
        return;
    }

    float MouseX = 0.0f;
    float MouseY = 0.0f;
    if (!GetMousePosition(MouseX, MouseY))
    {
        bTrackingPointer = false;
        return;
    }
    const FVector2D Pointer(MouseX, MouseY);
    if (!bTrackingPointer
        || WasInputKeyJustPressed(EKeys::LeftMouseButton)
        || WasInputKeyJustPressed(EKeys::MiddleMouseButton))
    {
        LastPointerPosition = Pointer;
        bTrackingPointer = true;
        return;
    }
    const FVector2D Delta = Pointer - LastPointerPosition;
    LastPointerPosition = Pointer;
    if (!Delta.IsNearlyZero())
    {
        ApplyPointerDrag(Delta.X, Delta.Y);
    }
}

void ASh3dViewerPlayerController::ApplyPointerDrag(float DeltaX, float DeltaY)
{
    if (IsInputKeyDown(EKeys::LeftMouseButton))
    {
        const bool bAltDown = IsInputKeyDown(EKeys::LeftAlt) || IsInputKeyDown(EKeys::RightAlt);
        const bool bShiftDown = IsInputKeyDown(EKeys::LeftShift) || IsInputKeyDown(EKeys::RightShift);
        if (bAltDown)
        {
            // Java uses 1.25 * (previousY - currentY); Shift multiplies the
            // dolly delta by five. TopCameraState then applies its own x5
            // distance scale, which DollyCamera preserves below.
            DollyCamera(-DeltaY * 1.25f * (bShiftDown ? 5.0f : 1.0f));
        }
        else
        {
            // ANGLE_FACTOR is 0.005 radians per pixel. Shift accelerates yaw
            // only; Sweet Home 3D deliberately leaves pitch unscaled.
            const float YawScale = bShiftDown ? 5.0f : 1.0f;
            RotateCamera(DeltaX * 0.2864789f * YawScale, -DeltaY * 0.2864789f);
        }
    }
    else if (IsInputKeyDown(EKeys::MiddleMouseButton))
    {
        PanCamera(DeltaX, DeltaY);
    }
}

void ASh3dViewerPlayerController::Zoom(float Value)
{
    if (ViewCamera && !FMath::IsNearlyZero(Value))
    {
        const float Scale = IsInputKeyDown(EKeys::LeftShift) || IsInputKeyDown(EKeys::RightShift) ? 5.0f : 1.0f;
        DollyCamera(Value * 2.5f * Scale);
    }
}

void ASh3dViewerPlayerController::PanCamera(float DeltaX, float DeltaY)
{
    if (!ViewCamera)
    {
        return;
    }
    float CentimetersPerPixel = 1.25f;
    if (ActiveCameraKind.Equals(TEXT("top"), ESearchCase::IgnoreCase) && bHasOrbitPivot)
    {
        int32 ViewportWidth = 0;
        int32 ViewportHeight = 0;
        GetViewportSize(ViewportWidth, ViewportHeight);
        if (ViewportWidth > 0)
        {
            CentimetersPerPixel = 2.0f * OrbitDistance
                * FMath::Tan(FMath::DegreesToRadians(CurrentFov) * 0.5f)
                / static_cast<float>(ViewportWidth);
        }
    }
    const FVector VerticalAxis = ActiveCameraKind.Equals(TEXT("top"), ESearchCase::IgnoreCase)
        ? ViewCamera->GetActorUpVector()
        : FVector::UpVector;
    FVector Offset = (-ViewCamera->GetActorRightVector() * DeltaX
        + VerticalAxis * DeltaY) * CentimetersPerPixel;
    // Panning never sinks the view under the ground. The aerial camera never
    // sits below its pivot, so flooring the pivot keeps the camera above the
    // ground too; the observer's eye is floored directly. Either one may keep
    // an elevation already below the floor, so the view never jumps.
    const float Floored = bHasOrbitPivot ? OrbitPivot.Z : ViewCamera->GetActorLocation().Z;
    Offset.Z = FMath::Max(Offset.Z, FMath::Min(Floored, GMinimumViewElevationCm) - Floored);
    ViewCamera->AddActorWorldOffset(Offset);
    if (bHasOrbitPivot)
    {
        OrbitPivot += Offset;
    }
    bCameraChanged = true;
}

void ASh3dViewerPlayerController::DollyCamera(float DeltaCentimeters)
{
    if (!ViewCamera || FMath::IsNearlyZero(DeltaCentimeters))
    {
        return;
    }
    if (ActiveCameraKind.Equals(TEXT("top"), ESearchCase::IgnoreCase) && bHasOrbitPivot)
    {
        // TopCameraState.moveCamera scales its incoming delta by five and
        // moves on the camera-to-aerial-center line.
        const float RequestedDistance = OrbitDistance - DeltaCentimeters * 5.0f;
        OrbitDistance = FMath::Max(2.5f, RequestedDistance);
        ViewCamera->SetActorLocation(
            OrbitPivot - ViewCamera->GetActorForwardVector() * OrbitDistance);
    }
    else
    {
        FVector HorizontalForward = ViewCamera->GetActorForwardVector();
        HorizontalForward.Z = 0.0f;
        ViewCamera->AddActorWorldOffset(HorizontalForward.GetSafeNormal() * DeltaCentimeters);
    }
    bCameraChanged = true;
}

void ASh3dViewerPlayerController::RotateCamera(float YawDegrees, float PitchDegrees)
{
    if (!ViewCamera)
    {
        return;
    }
    FRotator Rotation = ViewCamera->GetActorRotation();
    Rotation.Yaw += YawDegrees;
    const float MinimumPitch = ActiveCameraKind.Equals(TEXT("top"), ESearchCase::IgnoreCase)
        ? -89.9f
        : -89.0f;
    const float MaximumPitch = ActiveCameraKind.Equals(TEXT("top"), ESearchCase::IgnoreCase)
        ? 0.0f
        : 89.0f;
    Rotation.Pitch = FMath::Clamp(Rotation.Pitch + PitchDegrees, MinimumPitch, MaximumPitch);
    Rotation.Roll = 0.0f;
    ViewCamera->SetActorRotation(Rotation);
    if (bHasOrbitPivot)
    {
        ViewCamera->SetActorLocation(OrbitPivot - Rotation.Vector() * OrbitDistance);
    }
    bCameraChanged = true;
}

void ASh3dViewerPlayerController::PublishCameraState()
{
    if (!ViewCamera || EmbeddedAuthorityActive())
    {
        return;
    }
    const FVector Position = ViewCamera->GetActorLocation();
    const FVector Forward = ViewCamera->GetActorForwardVector();
    const FVector Up = ViewCamera->GetActorUpVector();
    if (SceneActor.IsValid())
    {
        SceneActor->PublishDiagnosticCameraFeedback(
            ActiveCameraKind,
            Position,
            Forward,
            Up,
            CurrentFov);
    }
    if (!CameraPublisher.IsValid())
    {
        return;
    }
    TSharedRef<FJsonObject> Root = MakeShared<FJsonObject>();
    Root->SetNumberField(TEXT("protocol_version"), 3);
    Root->SetNumberField(TEXT("sequence"), ++FeedbackSequence);
    Root->SetNumberField(TEXT("source_sequence"), LastExternalSequence);
    Root->SetStringField(TEXT("kind"), ActiveCameraKind);
    auto VectorArray = [](const FVector& Value)
    {
        TArray<TSharedPtr<FJsonValue>> Result;
        Result.Add(MakeShared<FJsonValueNumber>(Value.X));
        Result.Add(MakeShared<FJsonValueNumber>(Value.Y));
        Result.Add(MakeShared<FJsonValueNumber>(Value.Z));
        return Result;
    };
    Root->SetArrayField(TEXT("position_cm"), VectorArray(Position));
    Root->SetArrayField(TEXT("forward"), VectorArray(Forward));
    Root->SetArrayField(TEXT("up"), VectorArray(Up));
    Root->SetNumberField(TEXT("horizontal_field_of_view_degrees"), CurrentFov);

    FString Json;
    const TSharedRef<TJsonWriter<>> Writer = TJsonWriterFactory<>::Create(&Json);
    FJsonSerializer::Serialize(Root, Writer);
    CameraPublisher->Queue(MoveTemp(Json));
}
