#include "Sh3dGameViewportClient.h"

#if WITH_DEV_AUTOMATION_TESTS
#include "Engine/Engine.h"
#include "Engine/GameInstance.h"
#include "Engine/World.h"
#include "Framework/Application/SlateApplication.h"
#include "Misc/AutomationTest.h"
#include "Misc/CommandLine.h"
#include "Rendering/SlateRenderer.h"
#include "RenderingThread.h"
#include "RHIResources.h"
#include "Slate/SceneViewport.h"
#include "Slate/SlateViewportProvider.h"
#include "UObject/StrongObjectPtr.h"
#include "Widgets/SViewport.h"
#include "Widgets/SWindow.h"

namespace
{
class FScopedSh3dViewportCommandLine
{
public:
    explicit FScopedSh3dViewportCommandLine(const TCHAR* CommandLine)
        : Previous(FCommandLine::Get())
    {
        FCommandLine::Set(CommandLine);
    }

    ~FScopedSh3dViewportCommandLine()
    {
        FCommandLine::Set(*Previous);
    }

private:
    FString Previous;
};

FIntPoint NativeBackBufferSize(SWindow& Window)
{
    ISlateViewportProvider* Provider = FSlateApplication::Get().GetRenderer()->GetViewportProvider(Window);
    FIntPoint Size = FIntPoint::ZeroValue;
    ENQUEUE_RENDER_COMMAND(Sh3dReadPanelBackBufferExtent)(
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
    return Size;
}
}

IMPLEMENT_SIMPLE_AUTOMATION_TEST(
    FSh3dEmbeddedViewportPresentationTest,
    "SweetHome3D.LiveViewport.Presentation.InternalResolutionFitsPhysicalPanel",
    EAutomationTestFlags::EditorContext | EAutomationTestFlags::ClientContext
        | EAutomationTestFlags::EngineFilter)

bool FSh3dEmbeddedViewportPresentationTest::RunTest(const FString& Parameters)
{
    // Match the real engine widget and embedded launch argument. The old quality
    // regression constructed SViewport's non-direct default and missed this path.
    FScopedSh3dViewportCommandLine CommandLine(
        TEXT("-Sh3dSessionId=0123456789abcdef0123456789abcdef"));
    TStrongObjectPtr<UGameInstance> GameInstance(NewObject<UGameInstance>(GEngine));
    GameInstance->InitializeStandalone();
    FWorldContext* Context = GameInstance->GetWorldContext();
    UWorld* World = Context->World();
    TStrongObjectPtr<USh3dGameViewportClient> Client(NewObject<USh3dGameViewportClient>(GEngine));
    Context->GameViewport = Client.Get();
    Client->Init(*Context, GameInstance.Get(), false);
    TSharedRef<SViewport> Widget = SNew(SViewport)
        .RenderDirectlyToWindow(true)
        .EnableGammaCorrection(false);
    TSharedRef<SWindow> Window = SNew(SWindow)
        .ClientSize(FVector2D(1564.0, 447.0))
        .SupportsMaximize(false)
        .SupportsMinimize(false)
        [Widget];
    FSlateApplication::Get().AddWindow(Window, false);
    // Hidden automation windows do not get their first swapchain from Paint.
    FSlateApplication::Get().GetRenderer()->CreateViewport(Window);
    const FIntPoint PhysicalBackBufferSize = NativeBackBufferSize(*Window);
    TestTrue(TEXT("the panel owns a real nonempty backbuffer"),
        PhysicalBackBufferSize.X > 0 && PhysicalBackBufferSize.Y > 0);

    {
        TSharedRef<FSceneViewport> Viewport = Client->CreateViewport(Widget);
        TestFalse(TEXT("the embedded image is composited into its physical panel"), Widget->ShouldRenderDirectly());
        TestTrue(TEXT("the scene renders to a separate texture from its first allocation"),
            static_cast<ISlateViewport&>(*Viewport).UseSeparateRenderTarget());
        Viewport->SetFixedViewportSize(2520, 720);
        TestEqual(TEXT("rendering retains the requested internal-resolution image"),
            Viewport->GetSizeXY(), FIntPoint(2520, 720));
        TestEqual(TEXT("internal resolution does not enlarge the physical swapchain"),
            NativeBackBufferSize(*Window), PhysicalBackBufferSize);
        TestTrue(TEXT("Slate permits fitting the full image to the allocated panel"),
            static_cast<ISlateViewport&>(*Viewport).AllowScaling());
    }
    FSlateApplication::Get().RequestDestroyWindow(Window);
    Context->GameViewport = nullptr;
    GameInstance->Shutdown();
    GEngine->DestroyWorldContext(World);
    World->DestroyWorld(false);
    return true;
}

IMPLEMENT_SIMPLE_AUTOMATION_TEST(
    FSh3dViewportCallerPresentationTest,
    "SweetHome3D.LiveViewport.Presentation.PreservesStandaloneAndCallerPresentation",
    EAutomationTestFlags::EditorContext | EAutomationTestFlags::ClientContext
        | EAutomationTestFlags::EngineFilter)

bool FSh3dViewportCallerPresentationTest::RunTest(const FString& Parameters)
{
    TStrongObjectPtr<UGameInstance> GameInstance(NewObject<UGameInstance>(GEngine));
    GameInstance->InitializeStandalone();
    FWorldContext* Context = GameInstance->GetWorldContext();
    UWorld* World = Context->World();
    TStrongObjectPtr<USh3dGameViewportClient> Client(NewObject<USh3dGameViewportClient>(GEngine));
    Context->GameViewport = Client.Get();
    Client->Init(*Context, GameInstance.Get(), false);

    struct FCase
    {
        const TCHAR* Name;
        const TCHAR* CommandLine;
        bool bInitialDirect;
        bool bExpectedDirect;
    };
    const FCase Cases[] = {
        {TEXT("ordinary standalone"), TEXT(""), true, true},
        {TEXT("standalone replay directory"), TEXT("-Sh3dSession=C:/reference/session"), true, true},
        {TEXT("short invalid live ID"), TEXT("-Sh3dSessionId=0123456789abcdef"), true, true},
        {TEXT("uppercase invalid live ID"), TEXT("-Sh3dSessionId=0123456789ABCDEF0123456789ABCDEF"), true, true},
        {TEXT("quoted valid embedded ID"), TEXT("-Sh3dSessionId=\"0123456789abcdef0123456789abcdef\""), true, false},
        {TEXT("caller already uses a separate texture"), TEXT("-Sh3dSession=C:/reference/session"), false, false},
        {TEXT("embedded caller already uses a separate texture"), TEXT("-Sh3dSessionId=0123456789abcdef0123456789abcdef"), false, false},
    };
    for (const FCase& Case : Cases)
    {
        FScopedSh3dViewportCommandLine CommandLine(Case.CommandLine);
        TSharedRef<SViewport> Widget = SNew(SViewport)
            .RenderDirectlyToWindow(Case.bInitialDirect)
            .EnableGammaCorrection(false);
        TSharedRef<FSceneViewport> Viewport = Client->CreateViewport(Widget);
        TestEqual(FString::Printf(TEXT("%s keeps its intended presentation"), Case.Name),
            Widget->ShouldRenderDirectly(), Case.bExpectedDirect);
        TestEqual(FString::Printf(TEXT("%s uses the matching scene target from construction"), Case.Name),
            static_cast<ISlateViewport&>(*Viewport).UseSeparateRenderTarget(), !Case.bExpectedDirect);
    }

    Context->GameViewport = nullptr;
    GameInstance->Shutdown();
    GEngine->DestroyWorldContext(World);
    World->DestroyWorld(false);
    return true;
}
#endif
