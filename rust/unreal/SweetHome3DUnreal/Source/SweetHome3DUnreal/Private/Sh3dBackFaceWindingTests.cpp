#include "Sh3dSceneActor.h"

#if WITH_DEV_AUTOMATION_TESTS
#include "Components/StaticMeshComponent.h"
#include "Dom/JsonObject.h"
#include "Engine/StaticMesh.h"
#include "Engine/World.h"
#include "MeshCardBuild.h"
#include "MeshCardRepresentation.h"
#include "Misc/AutomationTest.h"
#include "RHICommandList.h"
#include "RenderingThread.h"
#include "SceneInterface.h"
#include "StaticMeshResources.h"
#include "StaticMeshSceneProxy.h"

IMPLEMENT_SIMPLE_AUTOMATION_TEST(FSh3dBackFaceWindingCompositionTest,
    "SweetHome3D.LiveViewport.Winding.AuthoredBackFaceNormalsComposeWithMirroredPlacement",
    EAutomationTestFlags::EditorContext | EAutomationTestFlags::EngineFilter)

bool FSh3dBackFaceWindingCompositionTest::RunTest(const FString& Parameters)
{
    UWorld* World = UWorld::CreateWorld(EWorldType::Game, false);
    ASh3dSceneActor* Actor = World->SpawnActor<ASh3dSceneActor>();
    if (!Actor)
    {
        AddError(TEXT("back-face import fixture could not create its scene"));
        World->DestroyWorld(false);
        return false;
    }
    for (const bool bMirrored : {false, true})
    {
        for (const bool bBackFaceShown : {false, true})
        {
            // Paired with the real Rust Home/OBJ publication regression. Front
            // culling reverses corners for mirrored XOR authored back faces;
            // only authored back faces negate the packed shading normal.
            const float NormalZ = bBackFaceShown ? -1.0f : 1.0f;
            const float Vertices[] = {
                0, 0, 0, 0, 0, NormalZ, 0, 0,
                200, 0, 0, 0, 0, NormalZ, 1, 0,
                200, 200, 0, 0, 0, NormalZ, 1, 1,
                0, 200, 0, 0, 0, NormalZ, 0, 1};
            uint32 Indices[] = {0, 2, 1, 0, 3, 2};
            if (bMirrored ^ bBackFaceShown)
            {
                Swap(Indices[1], Indices[2]);
                Swap(Indices[4], Indices[5]);
            }
            TArray<uint8> Geometry;
            Geometry.Append(reinterpret_cast<const uint8*>(Vertices), sizeof(Vertices));
            Geometry.Append(reinterpret_cast<const uint8*>(Indices), sizeof(Indices));
            TSharedPtr<FJsonObject> Family = MakeShared<FJsonObject>();
            Family->SetStringField(TEXT("alpha_mode"), TEXT("opaque"));
            Family->SetBoolField(TEXT("two_sided"), false);
            Family->SetBoolField(TEXT("casts_shadow"), true);
            TSharedPtr<FJsonObject> Section = MakeShared<FJsonObject>();
            Section->SetObjectField(TEXT("family"), Family);
            Section->SetStringField(TEXT("name"), TEXT("one-sided-panel"));
            Section->SetNumberField(TEXT("vertex_count"), 4);
            Section->SetNumberField(TEXT("index_count"), 6);
            Section->SetNumberField(TEXT("vertex_byte_offset"), 0);
            Section->SetNumberField(TEXT("index_byte_offset"), sizeof(Vertices));
            const uint64 CorrectionsBefore = Actor->ImportedTriangleWindingCorrectionCount;
            FSh3dMeshGroup Group;
            TestTrue(TEXT("production decoder builds the authored selected side"),
                Actor->BuildMeshGroup(Group, Actor->SceneRoot, TEXT("back-face-panel"), true,
                    {MakeShared<FJsonValueObject>(Section)}, Geometry));
            TestEqual(TEXT("coherent correction belongs to local mirror compensation, not back-face selection"),
                Actor->ImportedTriangleWindingCorrectionCount - CorrectionsBefore,
                bMirrored ? uint64(2) : uint64(0));
            int32 CardCount = 0;
            int32 ComponentCount = 0;
            for (UActorComponent* Resource : Group.Components)
            {
                UStaticMeshComponent* Component = Cast<UStaticMeshComponent>(Resource);
                const UStaticMesh* Mesh = Component ? Component->GetStaticMesh() : nullptr;
                if (!Mesh || !Mesh->GetRenderData()) continue;
                ++ComponentCount;
                const FCardRepresentationData* Cards = Mesh->GetRenderData()->LODResources[0].CardRepresentationData;
                if (Cards)
                {
                    for (const FLumenCardBuildData& Card : Cards->MeshCardsBuildData.CardBuildData)
                    {
                        ++CardCount;
                        TestTrue(TEXT("actual decoded mesh captures the intended normal hemisphere"),
                            Card.OBB.AxisZ.Dot(FVector3f(0, 0, NormalZ)) > 0.99f);
                    }
                }
                Component->SetRelativeScale3D(FVector(bMirrored ? -1.0 : 1.0, 1.0, 1.0));
                World->SendAllEndOfFrameUpdates();
                FlushRenderingCommands();
                const FStaticMeshSceneProxy* Proxy = static_cast<const FStaticMeshSceneProxy*>(Component->GetSceneProxy());
                if (TestNotNull(TEXT("production component has its registered render proxy"), Proxy))
                {
                    bool bHasMeshBatch = false;
                    bool bReversesCulling = false;
                    bool bUsesReversedIndices = false;
                    const FStaticMeshLODResources* LOD = &Mesh->GetRenderData()->LODResources[0];
                    FSceneInterface* Scene = World->Scene;
                    ENQUEUE_RENDER_COMMAND(Sh3dInspectBackFaceMeshBatch)(
                        [Proxy, LOD, Scene, &bHasMeshBatch, &bReversesCulling, &bUsesReversedIndices](FRHICommandListImmediate& RHICmdList)
                        {
                            // Private automation worlds have no drawn view to
                            // commit additions and queued placement updates.
                            Scene->UpdateAllPrimitiveSceneInfos(RHICmdList);
                            FMeshBatch Batch;
                            bHasMeshBatch = Proxy->GetMeshElement(0, 0, 0, SDPG_World, false, false, Batch);
                            if (bHasMeshBatch)
                            {
                                bReversesCulling = Batch.ReverseCulling;
                                bUsesReversedIndices = LOD->AdditionalIndexBuffers
                                    && Batch.Elements[0].IndexBuffer == &LOD->AdditionalIndexBuffers->ReversedIndexBuffer;
                            }
                        });
                    FlushRenderingCommands();
                    TestTrue(TEXT("actual engine proxy emits a raster mesh batch"), bHasMeshBatch);
                    const bool bCompensatesMirroring = bReversesCulling ^ bUsesReversedIndices;
                    TestEqual(TEXT("engine component mirroring compensates winding exactly once"),
                        bCompensatesMirroring, bMirrored);
                }
            }
            TestEqual(TEXT("a single-sided panel retains one scene component"), ComponentCount, 1);
            TestEqual(TEXT("a single-sided panel captures exactly its selected side"), CardCount, 1);
            Actor->DestroyGroup(Group);
        }
    }
    World->DestroyWorld(false);
    return true;
}
#endif
