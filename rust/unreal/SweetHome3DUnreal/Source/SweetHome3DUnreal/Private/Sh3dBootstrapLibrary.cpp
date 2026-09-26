#include "Sh3dBootstrapLibrary.h"

#include "Engine/StaticMesh.h"

#if WITH_EDITOR
#include "StaticMeshCompiler.h"
#endif

bool USh3dBootstrapLibrary::FinishNaniteBuild(UStaticMesh* StaticMesh)
{
    if (!StaticMesh)
    {
        return false;
    }

#if WITH_EDITOR
    FStaticMeshCompilingManager::Get().FinishCompilation({ StaticMesh });
#endif

    return StaticMesh->HasValidNaniteData();
}
