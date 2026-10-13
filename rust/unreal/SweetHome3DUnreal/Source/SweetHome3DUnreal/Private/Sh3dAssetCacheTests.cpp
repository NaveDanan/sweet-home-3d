#include "Sh3dSceneActor.h"

#if WITH_DEV_AUTOMATION_TESTS
#include "Engine/World.h"
#include "HAL/FileManager.h"
#include "Misc/AutomationTest.h"
#include "Misc/FileHelper.h"
#include "Misc/Paths.h"

IMPLEMENT_SIMPLE_AUTOMATION_TEST(
    FSh3dAssetCacheVerifiedReloadTest,
    "SweetHome3D.LiveViewport.AssetCache.ReloadVerifiesBytesOnWindows",
    EAutomationTestFlags::EditorContext | EAutomationTestFlags::EngineFilter)

bool FSh3dAssetCacheVerifiedReloadTest::RunTest(const FString& Parameters)
{
    UWorld* World = UWorld::CreateWorld(EWorldType::Game, false);
    ASh3dSceneActor* Actor = World->SpawnActor<ASh3dSceneActor>();
    if (!Actor)
    {
        AddError(TEXT("asset cache fixture could not create its scene"));
        World->DestroyWorld(false);
        return false;
    }
    Actor->SessionDirectory = FPaths::Combine(
        FPaths::ProjectSavedDir(), TEXT("Automation/AssetCache"),
        FGuid::NewGuid().ToString(EGuidFormats::Digits));
    const FString Digest = TEXT("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    const TArray<uint8> Source = {0x61, 0x62, 0x63};
    const TArray<uint8> Corrupt = {0x61, 0x62, 0x64};
    for (bool bTexture : {false, true})
    {
        FString Path;
        TArray<uint8> Reloaded;
        TestTrue(TEXT("content-addressed asset is persisted"),
            Actor->PersistAssetSource(Digest, bTexture, Source, Path));
        TestTrue(TEXT("valid cached asset reloads without a platform hash assertion"),
            Actor->ReloadAssetSource(Digest, bTexture, Reloaded, Path));
        TestTrue(TEXT("cached bytes are preserved"), Reloaded == Source);
        TestTrue(TEXT("corruption fixture changes the disk bytes"),
            FFileHelper::SaveArrayToFile(Corrupt, *Path));
        TestFalse(TEXT("digest mismatch rejects corrupted cache bytes"),
            Actor->ReloadAssetSource(Digest, bTexture, Reloaded, Path));
        TestTrue(TEXT("rejected bytes cannot reach a mesh or material"), Reloaded.IsEmpty());
        IFileManager::Get().Delete(*Path);
    }
    IFileManager::Get().DeleteDirectory(*FPaths::Combine(Actor->SessionDirectory, TEXT("asset-cache")));
    IFileManager::Get().DeleteDirectory(*Actor->SessionDirectory);
    World->DestroyWorld(false);
    return true;
}
#endif
