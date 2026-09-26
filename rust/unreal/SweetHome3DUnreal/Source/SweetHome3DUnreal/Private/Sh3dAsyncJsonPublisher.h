#pragma once

#include "CoreMinimal.h"

struct FSh3dAsyncJsonPublisher final
    : public TSharedFromThis<FSh3dAsyncJsonPublisher, ESPMode::ThreadSafe>
{
    FSh3dAsyncJsonPublisher(
        FString InDirectory,
        FString InNextFileName,
        FString InFinalFileName);

    void Queue(FString Json);

private:
    void PublishPending();

    FString Directory;
    FString NextFileName;
    FString FinalFileName;
    FString PendingJson;
    FCriticalSection Mutex;
    bool bHasPendingJson = false;
    bool bWorkerRunning = false;
};
