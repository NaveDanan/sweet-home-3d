#include "Sh3dBootstrapLibrary.h"

#include "Engine/StaticMesh.h"
#include "MeshCardBuild.h"
#include "MeshCardRepresentation.h"
#include "StaticMeshResources.h"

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

int32 USh3dBootstrapLibrary::FinishLumenMeshCardBuild(UStaticMesh* StaticMesh)
{
    if (!StaticMesh) return 0;
#if WITH_EDITOR
    if (GCardRepresentationAsyncQueue)
    {
        GCardRepresentationAsyncQueue->BlockUntilBuildComplete(StaticMesh, false);
    }
#endif
    const FStaticMeshRenderData* RenderData = StaticMesh->GetRenderData();
    if (!RenderData || !RenderData->LODResources.IsValidIndex(0)) return 0;
    const FCardRepresentationData* Cards = RenderData->LODResources[0].CardRepresentationData;
    return Cards ? Cards->MeshCardsBuildData.CardBuildData.Num() : 0;
}
