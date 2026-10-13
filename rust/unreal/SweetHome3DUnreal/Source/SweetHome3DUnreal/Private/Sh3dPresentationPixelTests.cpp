#include "Sh3dGameViewportClient.h"

#if WITH_DEV_AUTOMATION_TESTS
#include "CanvasItem.h"
#include "Engine/Canvas.h"
#include "Engine/Engine.h"
#include "Engine/GameEngine.h"
#include "Engine/GameInstance.h"
#include "Engine/LocalPlayer.h"
#include "GameFramework/GameUserSettings.h"
#include "Engine/TextureRenderTarget2D.h"
#include "Engine/World.h"
#include "Framework/Application/SlateApplication.h"
#include "GenericPlatform/GenericWindow.h"
#include "HAL/IConsoleManager.h"
#include "Misc/AutomationTest.h"
#include "Misc/CommandLine.h"
#include "Rendering/SlateDrawBuffer.h"
#include "Rendering/SlateRenderer.h"
#include "RenderingThread.h"
#include "RHICommandList.h"
#include "RHIResources.h"
#include "Sh3dSceneActor.h"
#include "Sh3dViewerHUD.h"
#include "Sh3dViewerPlayerController.h"
#include "Slate/SceneViewport.h"
#include "Slate/SlateViewportProvider.h"
#include "TextureResource.h"
#include "UnrealEngine.h"
#include "UObject/StrongObjectPtr.h"
#include "Widgets/SViewport.h"
#include "Widgets/SWindow.h"

namespace
{
struct FPresentationPixelFixture
{
    FString PreviousCommandLine = FCommandLine::Get();
    decltype(GSystemResolution) PreviousSystemResolution = GSystemResolution;
    IConsoleVariable* SetRes = IConsoleManager::Get().FindConsoleVariable(TEXT("r.SetRes"));
    FString PreviousSetRes = SetRes ? SetRes->GetString() : FString();
    TStrongObjectPtr<UGameEngine> Engine;
    TStrongObjectPtr<UGameInstance> GameInstance;
    TStrongObjectPtr<USh3dGameViewportClient> Client;
    TSharedPtr<SWindow> Window;
    TSharedPtr<FSceneViewport> Viewport;
    UWorld* World = nullptr;

    FPresentationPixelFixture()
    {
        FCommandLine::Set(TEXT("-Sh3dSessionId=0123456789abcdef0123456789abcdef"));
        Engine.Reset(NewObject<UGameEngine>());
        Engine->GameUserSettings = NewObject<UGameUserSettings>();
        // Initialize through the real running engine, as in the established
        // viewport fixture. The separate engine below owns only the resize
        // listener and matching client association under test.
        GameInstance.Reset(NewObject<UGameInstance>(GEngine));
        GameInstance->InitializeStandalone();
        FWorldContext* GlobalContext = GameInstance->GetWorldContext();
        check(GlobalContext);
        World = GlobalContext->World();
        FWorldContext& Context = Engine->CreateNewWorldContext(EWorldType::Game);
        Context.OwningGameInstance = GameInstance.Get();
        Context.SetCurrentWorld(World);
        Client.Reset(NewObject<USh3dGameViewportClient>(Engine.Get()));
        Context.GameViewport = Client.Get();
        GlobalContext->GameViewport = Client.Get();
        Engine->GameViewport = Client.Get();
        Client->Init(Context, GameInstance.Get(), false);
        TSharedRef<SViewport> Widget = SNew(SViewport)
            .RenderDirectlyToWindow(true).EnableGammaCorrection(false);
        Window = SNew(SWindow).ClientSize(FVector2D(704.0, 409.0))
            .UseOSWindowBorder(true).CreateTitleBar(false)[Widget];
        Window->SetAllowFastUpdate(true);
        FSlateApplication::Get().AddWindow(Window.ToSharedRef(), false);
        FSlateApplication::Get().GetRenderer()->CreateViewport(Window.ToSharedRef());
        Viewport = Client->CreateViewport(Widget);
        Window->SetViewport(Viewport.ToSharedRef());
        Engine->SceneViewport = Viewport;
        Engine->GameViewportWindow = Window;
        // Match UGameEngine registration AFTER the viewport factory returns.
        FViewport::ViewportResizedEvent.AddUObject(Engine.Get(), &UGameEngine::OnViewportResized);
    }

    ~FPresentationPixelFixture()
    {
        FViewport::ViewportResizedEvent.RemoveAll(Engine.Get());
        Window->UnsetViewport(Viewport.ToSharedRef());
        Engine->SceneViewport.Reset();
        Viewport.Reset();
        FSlateApplication::Get().RequestDestroyWindow(Window.ToSharedRef());
        GameInstance->GetWorldContext()->GameViewport = nullptr;
        Engine->GameViewport = nullptr;
        GameInstance->Shutdown();
        Engine->DestroyWorldContext(World);
        GEngine->DestroyWorldContext(World);
        World->DestroyWorld(false);
        if (SetRes) { SetRes->SetWithCurrentPriority(*PreviousSetRes); }
        GSystemResolution = PreviousSystemResolution;
        FCommandLine::Set(*PreviousCommandLine);
    }

    void ExternalHostResize(FIntPoint Size)
    {
        // Change the real native window without updating SWindow's layout cache,
        // reproducing an attach/restore event preceding Slate's WM_SIZE handler.
        Window->GetNativeWindow()->ReshapeWindow(0, 0, Size.X, Size.Y);
        FSlateApplication::Get().GetRenderer()->RequestResize(Window, Size.X, Size.Y);
    }

    void DrawDiagnosticImage()
    {
        // The game draw path binds the current buffered scene texture before
        // drawing and transitions it for Slate sampling after drawing.
        Viewport->EnqueueBeginRenderFrame(false);
        const FIntPoint Size = Viewport->GetSizeXY();
        FCanvas Canvas(Viewport.Get(), nullptr, World, World->GetFeatureLevel());
        const FLinearColor Colors[] = {FLinearColor::Red, FLinearColor::Green,
            FLinearColor::Blue, FLinearColor::Yellow};
        for (int32 Quadrant = 0; Quadrant < 4; ++Quadrant)
        {
            FCanvasTileItem Tile(FVector2D((Quadrant % 2) * Size.X * .5,
                (Quadrant / 2) * Size.Y * .5), FVector2D(Size.X * .5, Size.Y * .5), Colors[Quadrant]);
            Tile.BlendMode = SE_BLEND_Opaque;
            Canvas.DrawItem(Tile);
        }
        // An asymmetric center landmark distinguishes whole-image fitting from
        // a stretched/cropped uniform clear color.
        FCanvasTileItem Marker(FVector2D(Size.X * .65, Size.Y * .25),
            FVector2D(Size.X * .025, Size.Y * .5), FLinearColor::White);
        Marker.BlendMode = SE_BLEND_Opaque;
        Canvas.DrawItem(Marker);
        Canvas.Flush_GameThread(true);
        Viewport->EnqueueEndRenderFrame(false, false);
        FlushRenderingCommands();
    }

    TArray<FColor> ReadSceneImage(FIntPoint& Size)
    {
        TArray<FColor> Pixels;
        ENQUEUE_RENDER_COMMAND(Sh3dReadScenePresentationImage)(
            [SceneViewport = Viewport.Get(), &Pixels, &Size](FRHICommandListImmediate& RHICmdList)
            {
                if (FRHITexture* Texture = SceneViewport->GetRenderTargetTexture())
                {
                    Size = Texture->GetDesc().Extent;
                    RHICmdList.ReadSurfaceData(Texture, FIntRect(FIntPoint::ZeroValue, Size),
                        Pixels, FReadSurfaceDataFlags(RCM_UNorm));
                }
            });
        FlushRenderingCommands();
        return Pixels;
    }

    TArray<FColor> PaintAndReadPanel(FIntPoint& Size)
    {
        FSlateRenderer* Renderer = FSlateApplication::Get().GetRenderer();
        Window->SlatePrepass();
        FSlateDrawBuffer& Buffer = Renderer->AcquireDrawBuffer();
        FSlateWindowElementList& Elements = Buffer.AddWindowElementList(Window.ToSharedRef());
        Window->PaintWindow(0.0, 0.0f, Elements, FWidgetStyle(), true);
        TArray<FColor> Pixels;
        const FIntPoint PhysicalSize(FMath::RoundToInt(Window->GetSizeInScreen().X),
            FMath::RoundToInt(Window->GetSizeInScreen().Y));
        // Capture the buffer that Slate rendered BEFORE Present rotates the
        // swapchain. Reading GetBackBufferResource after Present reads the next
        // undrawn buffer, which gave a falsely blank fixture at every size.
        Renderer->PrepareToTakeScreenshot(FIntRect(FIntPoint::ZeroValue, PhysicalSize), &Pixels, Window.Get());
        Renderer->DrawWindows(Buffer);
        Renderer->ReleaseDrawBuffer(Buffer);
        FlushRenderingCommands();
        ISlateViewportProvider* Provider = Renderer->GetViewportProvider(*Window);
        ENQUEUE_RENDER_COMMAND(Sh3dReadPresentedPanel)(
            [Provider, &Size](FRHICommandListImmediate& RHICmdList)
            {
                if (Provider)
                {
                    if (FRHITexture* Texture = Provider->GetBackBufferResource())
                    {
                        Size = Texture->GetDesc().Extent;
                    }
                }
            });
        FlushRenderingCommands();
        return Pixels;
    }
};
}

IMPLEMENT_SIMPLE_AUTOMATION_TEST(FSh3dHostPresentationPixelsTest,
    "SweetHome3D.LiveViewport.Presentation.InitialAttachResizeRestoreAndMaximizeKeepWholeImage",
    EAutomationTestFlags::EditorContext | EAutomationTestFlags::ClientContext | EAutomationTestFlags::EngineFilter)

bool FSh3dHostPresentationPixelsTest::RunTest(const FString& Parameters)
{
    FPresentationPixelFixture Fixture;
    struct FSizeCase { FIntPoint Physical; FIntPoint Image; };
    const FSizeCase Cases[] = {
        {{1564, 447}, {2520, 720}}, {{1564, 459}, {2454, 720}},
        {{704, 409}, {1239, 720}}, {{1564, 720}, {1564, 720}}};
    for (int32 Index = 0; Index < UE_ARRAY_COUNT(Cases); ++Index)
    {
        const FSizeCase& Case = Cases[Index];
        Fixture.ExternalHostResize(Case.Physical);
        TestTrue(TEXT("embedded host presentation accepts its physical/image request"),
            Fixture.Client->ApplyHostPresentation(Case.Physical, Case.Image));
        if (Index == 1)
        {
            // The engine's resize path can replace a fixed RT with window size.
            // Exercise the real RHI replacement, not just requested telemetry.
            Fixture.Viewport->UpdateViewportRHI(false, Case.Physical.X, Case.Physical.Y,
                EWindowMode::Windowed, PF_Unknown);
        }
        Fixture.Client->Tick(0.0f);
        TestEqual(TEXT("actual image target preserves the requested minimum-height render"),
            Fixture.Viewport->GetRenderTargetTextureSizeXY(), Case.Image);
        TestEqual(TEXT("embedded internal pixels never become system/window resolution"),
            FIntPoint(GSystemResolution.ResX, GSystemResolution.ResY),
            FIntPoint(Fixture.PreviousSystemResolution.ResX, Fixture.PreviousSystemResolution.ResY));
        Fixture.DrawDiagnosticImage();
        FIntPoint SourceImageSize = FIntPoint::ZeroValue;
        const TArray<FColor> SourcePixels = Fixture.ReadSceneImage(SourceImageSize);
        TestEqual(TEXT("the real source texture has requested scene-image dimensions"), SourceImageSize, Case.Image);
        if (SourcePixels.Num() == SourceImageSize.X * SourceImageSize.Y && !SourcePixels.IsEmpty())
        {
            const FColor SourceRight = SourcePixels[FMath::RoundToInt(SourceImageSize.Y * .1)
                * SourceImageSize.X + FMath::RoundToInt(SourceImageSize.X * .9)];
            TestTrue(TEXT("the source texture contains the green landmark before Slate fitting"),
                SourceRight.G > 180 && SourceRight.R < 60 && SourceRight.B < 60);
        }
        else { AddError(TEXT("the source scene-image texture had no readable pixels")); }
        FIntPoint PresentedSize = FIntPoint::ZeroValue;
        const TArray<FColor> Pixels = Fixture.PaintAndReadPanel(PresentedSize);
        TestEqual(TEXT("presented backbuffer retains real host dimensions"), PresentedSize, Case.Physical);
        if (Pixels.Num() != PresentedSize.X * PresentedSize.Y || Pixels.IsEmpty())
        {
            AddError(TEXT("presented native window had no readable image"));
            continue;
        }
        auto At = [&](double X, double Y) { return Pixels[
            FMath::Clamp(FMath::RoundToInt(Y * PresentedSize.Y), 0, PresentedSize.Y - 1) * PresentedSize.X
            + FMath::Clamp(FMath::RoundToInt(X * PresentedSize.X), 0, PresentedSize.X - 1)]; };
        const FColor TopLeft = At(.1, .1), TopRight = At(.9, .1);
        const FColor BottomLeft = At(.1, .9), BottomRight = At(.9, .9), Marker = At(.66, .5);
        AddInfo(FString::Printf(TEXT("Physical %dx%d source %dx%d landmarks %s %s %s %s marker %s"),
            PresentedSize.X, PresentedSize.Y, SourceImageSize.X, SourceImageSize.Y,
            *TopLeft.ToString(), *TopRight.ToString(), *BottomLeft.ToString(), *BottomRight.ToString(), *Marker.ToString()));
        TestTrue(TEXT("top-left red landmark remains visible"), TopLeft.R > 180 && TopLeft.G < 60 && TopLeft.B < 60);
        TestTrue(TEXT("top-right green landmark reaches the right edge"), TopRight.G > 180 && TopRight.R < 60 && TopRight.B < 60);
        TestTrue(TEXT("bottom-left blue landmark reaches the bottom edge"), BottomLeft.B > 180 && BottomLeft.R < 60 && BottomLeft.G < 60);
        TestTrue(TEXT("bottom-right yellow landmark remains visible"), BottomRight.R > 180 && BottomRight.G > 180 && BottomRight.B < 60);
        TestTrue(TEXT("asymmetric interior marker keeps its normalized position"), Marker.R > 180 && Marker.G > 180 && Marker.B > 180);
    }
    Fixture.Client->ApplyHostPresentation(Cases[0].Physical, FIntPoint(1920, 1080));
    Fixture.Client->Tick(0.0f);
    TestEqual(TEXT("embedded cinematic image owns its requested dimensions"),
        Fixture.Viewport->GetRenderTargetTextureSizeXY(), FIntPoint(1920, 1080));
    Fixture.Client->ApplyHostPresentation(Cases[0].Physical, FIntPoint::ZeroValue);
    TestFalse(TEXT("cinematic/live release restores geometry-driven rendering"), Fixture.Viewport->HasFixedSize());
    return true;
}

IMPLEMENT_SIMPLE_AUTOMATION_TEST(FSh3dHudPhysicalPixelsTest,
    "SweetHome3D.LiveViewport.Presentation.HudPaintAndHitAreasMatchUpscaledPhysicalPanel",
    EAutomationTestFlags::EditorContext | EAutomationTestFlags::ClientContext | EAutomationTestFlags::EngineFilter)

bool FSh3dHudPhysicalPixelsTest::RunTest(const FString& Parameters)
{
    FPresentationPixelFixture Fixture;
    ASh3dSceneActor* Scene = Fixture.World->SpawnActor<ASh3dSceneActor>();
    ASh3dViewerHUD* Hud = Fixture.World->SpawnActor<ASh3dViewerHUD>();
    if (!Scene || !Hud) { AddError(TEXT("HUD scene fixture could not spawn")); return false; }
    FSh3dViewportStateUpdate State;
    State.PhysicalSize = FIntPoint(1564, 447);
    State.InternalSize = FIntPoint(2520, 720);
    Scene->ApplyLiveViewportState(State);
    TStrongObjectPtr<UTextureRenderTarget2D> Target(NewObject<UTextureRenderTarget2D>());
    Target->ClearColor = FLinearColor::Black;
    Target->InitCustomFormat(2520, 720, PF_B8G8R8A8, true);
    Target->UpdateResourceImmediate(true);
    FTextureRenderTargetResource* Resource = Target->GameThread_GetRenderTargetResource();
    FCanvas Canvas(Resource, nullptr, Fixture.World, Fixture.World->GetFeatureLevel());
    TStrongObjectPtr<UCanvas> HudCanvas(NewObject<UCanvas>());
    HudCanvas->Init(2520, 720, nullptr, &Canvas);
    Hud->SetCanvas(HudCanvas.Get(), HudCanvas.Get());
    Hud->DrawHUD();
    Canvas.Flush_GameThread(true);
    FlushRenderingCommands();
    TArray<FColor> Pixels;
    Resource->ReadPixels(Pixels);
    int32 PaintedNearExpectedInfoButton = 0;
    // Physical center(1534,30) must map to internal center(2472,48).
    for (int32 Y = 24; Y <= 72; ++Y)
    {
        for (int32 X = 2448; X <= 2496; ++X)
        {
            if (Pixels.IsValidIndex(Y * 2520 + X))
            {
                const FColor P = Pixels[Y * 2520 + X];
                if (FMath::Max3(P.R, P.G, P.B) > 8) { ++PaintedNearExpectedInfoButton; }
            }
        }
    }
    TestTrue(TEXT("the info control is painted at its physical-panel corner after downsampling"),
        PaintedNearExpectedInfoButton > 80);
    TestTrue(TEXT("the same physical info center remains clickable"), Hud->IsInfoButtonAt(FVector2D(1534, 30)));
    TestFalse(TEXT("the obsolete unscaled-canvas center is not a physical hit area"), Hud->IsInfoButtonAt(FVector2D(952, 19)));

    ASh3dViewerPlayerController* Controller = Fixture.World->SpawnActor<ASh3dViewerPlayerController>();
    TStrongObjectPtr<ULocalPlayer> LocalPlayer(NewObject<ULocalPlayer>(GEngine));
    LocalPlayer->ViewportClient = Fixture.Client.Get();
    Controller->Player = LocalPlayer.Get();
    Controller->SceneActor = Scene;
    Fixture.Client->ApplyHostPresentation(State.PhysicalSize, State.InternalSize);
    for (float DpiScale : {1.0f, 1.5f})
    {
        const FGeometry Geometry = FGeometry::MakeRoot(
            FVector2f(1564.0f / DpiScale, 447.0f / DpiScale), FSlateLayoutTransform(DpiScale));
        const FVector2D PhysicalPointer(1534.0, 30.0);
        const FPointerEvent Pointer(0, PhysicalPointer, PhysicalPointer, TSet<FKey>(),
            EKeys::Invalid, 0.0f, FModifierKeysState());
        // Exercise engine Slate-to-image pointer mapping without moving the OS
        // cursor. Then use the exact controller seam called by HUD hit tests.
        Fixture.Viewport->OnMouseEnter(Geometry, Pointer);
        float ImageX = 0.0f, ImageY = 0.0f;
        TestTrue(TEXT("native pointer traverses the actual scene viewport"), Controller->GetMousePosition(ImageX, ImageY));
        TestTrue(TEXT("engine pointer is measured in the larger image"), ImageX > 2400.0f);
        float PhysicalX = 0.0f, PhysicalY = 0.0f;
        TestTrue(TEXT("HUD pointer conversion retains a valid native pointer"),
            Controller->GetHudMousePosition(PhysicalX, PhysicalY));
        TestTrue(TEXT("native pointer reaches the painted physical info control at either DPI"),
            Hud->IsInfoButtonAt(FVector2D(PhysicalX, PhysicalY)));
        TestTrue(TEXT("converted pointer keeps the physical panel coordinates"),
            FMath::Abs(PhysicalX - 1534.0f) < 1.0f && FMath::Abs(PhysicalY - 30.0f) < 1.0f);
    }
    return true;
}
#endif
