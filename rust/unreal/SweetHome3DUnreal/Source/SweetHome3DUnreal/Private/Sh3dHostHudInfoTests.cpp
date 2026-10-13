#include "Sh3dViewerPlayerController.h"

#if WITH_DEV_AUTOMATION_TESTS
#include "Engine/Engine.h"
#include "Engine/GameInstance.h"
#include "Engine/World.h"
#include "HAL/FileManager.h"
#include "Misc/AutomationTest.h"
#include "Misc/FileHelper.h"
#include "Misc/Guid.h"
#include "Misc/Paths.h"
#include "Sh3dViewerHUD.h"
#include "UObject/StrongObjectPtr.h"

IMPLEMENT_SIMPLE_AUTOMATION_TEST(FSh3dHostInfoStateTest,
    "SweetHome3D.LiveViewport.Presentation.HostInfoStateReachesHudWithoutNativeMouse",
    EAutomationTestFlags::EditorContext | EAutomationTestFlags::ClientContext | EAutomationTestFlags::EngineFilter)

bool FSh3dHostInfoStateTest::RunTest(const FString& Parameters)
{
    TStrongObjectPtr<UGameInstance> Instance(NewObject<UGameInstance>(GEngine));
    Instance->InitializeStandalone();
    UWorld* World = Instance->GetWorldContext()->World();
    ASh3dViewerPlayerController* Controller = World->SpawnActor<ASh3dViewerPlayerController>();
    Controller->ClientSetHUD_Implementation(ASh3dViewerHUD::StaticClass());
    ASh3dViewerHUD* Hud = Cast<ASh3dViewerHUD>(Controller->GetHUD());
    if (!Hud) { AddError(TEXT("native host-info fixture has no HUD")); return false; }
    const FString Directory = FPaths::Combine(FPaths::ProjectSavedDir(), TEXT("Automation/Sh3dHostHudInfo"),
        FGuid::NewGuid().ToString(EGuidFormats::Digits));
    IFileManager::Get().MakeDirectory(*Directory, true);
    Controller->SessionDirectory = Directory;
    const FString StatePath = FPaths::Combine(Directory, TEXT("navigation-state.json"));
    auto PublishAndConsume = [&](int32 Sequence, const TCHAR* OptionalState)
    {
        const FString Json = FString::Printf(
            TEXT("{\"protocol_version\":3,\"sequence\":%d,\"hovered\":\"\",\"pressed\":\"\"%s}"),
            Sequence, OptionalState);
        TestTrue(TEXT("host HUD state is written to the real auxiliary file"),
            FFileHelper::SaveStringToFile(Json, *StatePath, FFileHelper::EEncodingOptions::ForceUTF8WithoutBOM));
        Controller->PollHostNavigationState();
    };
    PublishAndConsume(0, TEXT(""));
    TestFalse(TEXT("a legacy payload keeps the initially closed info panel"), Hud->IsInfoPanelVisible());
    PublishAndConsume(1, TEXT(",\"info_panel_visible\":true"));
    TestTrue(TEXT("a host press opens info without any native mouse event"), Hud->IsInfoPanelVisible());
    Controller->PollHostNavigationState();
    TestTrue(TEXT("re-reading one visible state cannot toggle it closed"), Hud->IsInfoPanelVisible());
    PublishAndConsume(1, TEXT(",\"info_panel_visible\":false"));
    TestTrue(TEXT("a duplicate sequence cannot apply a different visibility"), Hud->IsInfoPanelVisible());
    PublishAndConsume(2, TEXT(",\"info_panel_visible\":false"));
    TestFalse(TEXT("a newer closed state closes the panel"), Hud->IsInfoPanelVisible());
    PublishAndConsume(3, TEXT(",\"info_panel_visible\":true"));
    TestTrue(TEXT("a later press can reopen the panel"), Hud->IsInfoPanelVisible());
    PublishAndConsume(4, TEXT(""));
    TestTrue(TEXT("omitted optional state preserves native legacy visibility"), Hud->IsInfoPanelVisible());
    PublishAndConsume(5, TEXT(",\"info_panel_visible\":false"));
    TestFalse(TEXT("final host state closes the panel"), Hud->IsInfoPanelVisible());

    IFileManager::Get().DeleteDirectory(*Directory, false, true);
    Instance->Shutdown();
    GEngine->DestroyWorldContext(World);
    World->DestroyWorld(false);
    return true;
}
#endif
