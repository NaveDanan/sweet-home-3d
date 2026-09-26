#include "Sh3dAsyncJsonPublisher.h"

#include "Async/Async.h"
#include "HAL/PlatformFileManager.h"
#include "Misc/FileHelper.h"
#include "Misc/Paths.h"
#include "Misc/ScopeLock.h"
#if PLATFORM_WINDOWS
#include "Windows/WindowsHWrapper.h"
#endif

FSh3dAsyncJsonPublisher::FSh3dAsyncJsonPublisher(
    FString InDirectory,
    FString InNextFileName,
    FString InFinalFileName)
    : Directory(MoveTemp(InDirectory))
    , NextFileName(MoveTemp(InNextFileName))
    , FinalFileName(MoveTemp(InFinalFileName))
{
}

void FSh3dAsyncJsonPublisher::Queue(FString Json)
{
    bool bStartWorker = false;
    {
        FScopeLock Lock(&Mutex);
        PendingJson = MoveTemp(Json);
        bHasPendingJson = true;
        if (!bWorkerRunning)
        {
            bWorkerRunning = true;
            bStartWorker = true;
        }
    }

    if (bStartWorker)
    {
        const TSharedRef<FSh3dAsyncJsonPublisher, ESPMode::ThreadSafe> Self = AsShared();
        AsyncTask(ENamedThreads::AnyBackgroundThreadNormalTask, [Self]()
        {
            Self->PublishPending();
        });
    }
}

void FSh3dAsyncJsonPublisher::PublishPending()
{
    const FString NextPath = FPaths::Combine(Directory, NextFileName);
    const FString FinalPath = FPaths::Combine(Directory, FinalFileName);
    while (true)
    {
        FString Json;
        {
            FScopeLock Lock(&Mutex);
            if (!bHasPendingJson)
            {
                bWorkerRunning = false;
                return;
            }
            Json = MoveTemp(PendingJson);
            bHasPendingJson = false;
        }

        // The bridge is a UTF-8 protocol. SaveStringToFile silently switches to
        // UTF-16 as soon as the payload contains a non-ASCII character, and a
        // single "•" in a status message is enough - which left the host unable
        // to parse the viewer's report at all, so it never learned which scene
        // generation was live.
        if (!FFileHelper::SaveStringToFile(
            Json,
            *NextPath,
            FFileHelper::EEncodingOptions::ForceUTF8WithoutBOM))
        {
            UE_LOG(LogTemp, Warning, TEXT("Unable to write bridge file %s"), *NextPath);
            continue;
        }
#if PLATFORM_WINDOWS
        const bool bPublished = ::MoveFileExW(
            *NextPath,
            *FinalPath,
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH) != 0;
#else
        IPlatformFile& PlatformFile = FPlatformFileManager::Get().GetPlatformFile();
        PlatformFile.DeleteFile(*FinalPath);
        const bool bPublished = PlatformFile.MoveFile(*FinalPath, *NextPath);
#endif
        if (!bPublished)
        {
            UE_LOG(LogTemp, Warning, TEXT("Unable to publish bridge file %s"), *FinalPath);
        }
    }
}
