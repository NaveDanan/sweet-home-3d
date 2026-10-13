#include "Sh3dSceneActor.h"

#if WITH_DEV_AUTOMATION_TESTS
#include "Sh3dRuntimeTexture.h"
#include "Components/SceneCaptureComponent2D.h"
#include "Components/StaticMeshComponent.h"
#include "Dom/JsonObject.h"
#include "Engine/StaticMesh.h"
#include "Engine/Texture2D.h"
#include "Engine/TextureRenderTarget2D.h"
#include "Engine/World.h"
#include "ImageCore.h"
#include "Materials/MaterialInstanceDynamic.h"
#include "Materials/Material.h"
#include "Misc/AutomationTest.h"
#include "Misc/CommandLine.h"
#include "RenderingThread.h"
#include "ShaderCompiler.h"
#include "TextureResource.h"

IMPLEMENT_SIMPLE_AUTOMATION_TEST(FSh3dPhysicalNormalTransformTest,
    "SweetHome3D.LiveViewport.Normals.PhysicalInstanceBasisGpuReadbackPreservesSharedResources",
    EAutomationTestFlags::EditorContext | EAutomationTestFlags::EngineFilter)

bool FSh3dPhysicalNormalTransformTest::RunTest(const FString& Parameters)
{
    const FString SavedCommandLine = FCommandLine::Get();
    for (const bool bTrial : {false, true})
    {
        FCommandLine::Set(bTrial ? TEXT("-Sh3dPhysicalNormalTrial") : TEXT(""));
        UWorld* World = UWorld::CreateWorld(EWorldType::Game, false);
        auto* Actor = World->SpawnActor<ASh3dSceneActor>();
        Actor->ConfigurePhysicalNormalTrial();
        TestEqual(TEXT("normal correction has explicit default-off intent"), Actor->bPhysicalNormalTrial, bTrial);
        for (const ESh3dMaterialAlphaMode Mode : {ESh3dMaterialAlphaMode::Masked, ESh3dMaterialAlphaMode::Translucent})
        {
            FSh3dMaterialShaderFamily Family;
            Family.AlphaMode = Mode;
            TestEqual(TEXT("unrelated alpha families preserve legacy parent identity"),
                Actor->MaterialFamilyAssetPath(Family), Sh3dMaterialRuntime::PrecompiledFamilyAssetPath(Family));
        }
        FSh3dMaterialShaderFamily TwoSided;
        TwoSided.bTwoSided = true;
        TestEqual(TEXT("two-sided opaque remains outside bounded prototype"),
            Actor->MaterialFamilyAssetPath(TwoSided), Sh3dMaterialRuntime::PrecompiledFamilyAssetPath(TwoSided));
        FSh3dMaterialShaderFamily Thin;
        Thin.AlphaMode = ESh3dMaterialAlphaMode::Translucent;
        Thin.bThinTranslucent = true;
        Thin.OpticalSurface = ESh3dOpticalSurface::Thin;
        TestEqual(TEXT("explicit thin optics keeps its existing parent"),
            Actor->MaterialFamilyAssetPath(Thin), Sh3dMaterialRuntime::PrecompiledFamilyAssetPath(Thin));
        auto* CaptureOwner = World->SpawnActor<AActor>();
        auto* Capture = NewObject<USceneCaptureComponent2D>(CaptureOwner);
        CaptureOwner->SetRootComponent(Capture);
        Capture->RegisterComponent();
        Capture->bCaptureEveryFrame = false;
        Capture->bCaptureOnMovement = false;
        Capture->CaptureSource = SCS_Normal;
        Capture->PrimitiveRenderMode = ESceneCapturePrimitiveRenderMode::PRM_UseShowOnlyList;
        Capture->FOVAngle = 40;
        auto* Target = NewObject<UTextureRenderTarget2D>(Capture);
        Target->InitCustomFormat(64, 64, PF_FloatRGBA, true);
        Capture->TextureTarget = Target;
        const auto ReadNormal = [&](UStaticMeshComponent* Component, const FVector& MacroNormal)
        {
            Capture->ShowOnlyComponents.Reset();
            Capture->ShowOnlyComponent(Component);
            const FVector Centre = Component->GetComponentTransform().TransformPosition(FVector::ZeroVector);
            Capture->SetWorldLocation(Centre + MacroNormal * 150);
            Capture->SetWorldRotation(FRotationMatrix::MakeFromX(-MacroNormal).Rotator());
            World->SendAllEndOfFrameUpdates();
            FlushRenderingCommands();
            Capture->CaptureScene();
            FlushRenderingCommands();
            TArray<FFloat16Color> Pixels;
            if (!Target->GameThread_GetRenderTargetResource()->ReadFloat16Pixels(Pixels) || Pixels.Num() != 4096)
            {
                AddError(TEXT("actual GBuffer normal readback failed"));
                return FVector::ZeroVector;
            }
            FVector Result = FVector::ZeroVector;
            for (int32 Y = 30; Y < 35; ++Y) for (int32 X = 30; X < 35; ++X)
            {
                const auto& Pixel = Pixels[Y * 64 + X];
                Result += FVector(Pixel.R.GetFloat(), Pixel.G.GetFloat(), Pixel.B.GetFloat());
            }
            return (Result / 25).GetSafeNormal();
        };
        FImage Image(4, 4, ERawImageFormat::BGRA8, EGammaSpace::Linear);
        for (int32 Offset = 0; Offset < Image.RawData.Num(); Offset += 4)
        {
            Image.RawData[Offset] = 230;
            Image.RawData[Offset + 1] = 204;
            Image.RawData[Offset + 2] = 128;
            Image.RawData[Offset + 3] = 255;
        }
        UTexture2D* NormalTexture = Sh3dRuntimeTexture::FromImage(Image, false, true);
        const FString NormalId = FString::ChrN(64, TEXT('e'));
        Actor->TextureVisualAssetCache.Add(NormalId, NormalTexture);
        Actor->RuntimeTextureCache.Add(TEXT("finish:normal:") + NormalId, NormalTexture);
        Actor->ActivePublication.ModelGeneration = 1;
        Actor->ActivePublication.PublicationSha256 = FString::ChrN(64, TEXT('c'));
        uint64 MaterialSequence = 0;
        uint64 TransformSequence = 0;
        const auto NextPublication = [&]()
        {
            FSh3dPublicationIdentity Result;
            Result.ModelGeneration = Actor->ActivePublication.ModelGeneration + 1;
            Result.PublicationSha256 = FString::Printf(TEXT("%064llx"), static_cast<unsigned long long>(Result.ModelGeneration));
            return Result;
        };
        const FVector MapNormal = FVector(128.0 / 127.5 - 1, (255.0 - 204) / 127.5 - 1, 230.0 / 127.5 - 1).GetSafeNormal();
        for (const bool bBack : {false, true})
        {
            const float Side = bBack ? -1 : 1;
            const float S = 0.70710678118f * Side;
            const float Vertices[] = {-.5f,-.5f,-.5f, 0,-S,S, 0,0,
                .5f,-.5f,-.5f, 0,-S,S, 1,0, .5f,.5f,.5f, 0,-S,S, 1,1,
                -.5f,.5f,.5f, 0,-S,S, 0,1};
            const uint32 Indices[] = {0,2,1, 0,3,2};
            FSh3dLivePayload Payload;
            Payload.LogicalName = bBack ? TEXT("physical-normal-back.bin") : TEXT("physical-normal-front.bin");
            Payload.Bytes.Append(reinterpret_cast<const uint8*>(Vertices), sizeof(Vertices));
            Payload.Bytes.Append(reinterpret_cast<const uint8*>(Indices), sizeof(Indices));
            Sh3dLiveBridgeProtocol::ComputeSha256(Payload.Bytes, Payload.PayloadSha256);
            FSh3dVisualAssetDescriptor Asset;
            Asset.VisualAssetId = FString::ChrN(64, bBack ? TEXT('b') : TEXT('a'));
            Asset.GeometryRevision = Payload.PayloadSha256;
            Asset.GeometryFile = Payload.LogicalName;
            auto Family = MakeShared<FJsonObject>();
            Family->SetStringField(TEXT("alpha_mode"), TEXT("opaque"));
            Family->SetBoolField(TEXT("two_sided"), false);
            Family->SetBoolField(TEXT("casts_shadow"), true);
            auto Section = MakeShared<FJsonObject>();
            Section->SetObjectField(TEXT("family"), Family);
            Section->SetStringField(TEXT("name"), TEXT("sloped-normal-map-control"));
            Section->SetNumberField(TEXT("vertex_count"), 4);
            Section->SetNumberField(TEXT("index_count"), 6);
            Section->SetNumberField(TEXT("vertex_byte_offset"), 0);
            Section->SetNumberField(TEXT("index_byte_offset"), sizeof(Vertices));
            Asset.Sections.Add(MakeShared<FJsonValueObject>(Section));
            TMap<FString, FSh3dLivePayload> Payloads;
            Payloads.Add(Payload.LogicalName, Payload);
            FString Error;
            TestTrue(TEXT("real shared visual asset is built"), Actor->EnsureVisualAsset(Asset, Actor->SceneRoot, Payloads, Error));
            UStaticMesh* Shared = nullptr;
            for (int32 Index = 0; Index < 4; ++Index)
            {
                FSh3dSceneObjectDescriptor Object;
                Object.SceneObjectId = FString::Printf(TEXT("furniture:normal-%d-%d"), bBack, Index);
                Object.VisualAssetId = Asset.VisualAssetId;
                Object.Transform.Scale = Index == 0 ? FVector(110) : Index == 1 ? FVector(110,100,180)
                    : Index == 2 ? FVector(-110,100,180) : FVector(90,140,80);
                Object.Transform.TranslationCm = FVector(Index * 400, 0, bBack * 500);
                if (Index == 3) Object.Transform.Rotation = FRotator(15,25,10).Quaternion();
                FSh3dSceneObjectRuntime Runtime;
                if (!TestTrue(TEXT("real differently scaled scene instance is created"), Actor->CreateSceneObject(Object, Actor->SceneRoot, Runtime, Error))) continue;
                Actor->SceneObjects.Add(Object.SceneObjectId, Runtime);
                TestTrue(TEXT("production state store registers the shared instance"),
                    Actor->SceneObjectStateStore.Register(Object, Asset.GeometryRevision, 0, 0, 0, Error));
                TestTrue(TEXT("movable scene object remains attached beneath static world root"),
                    Runtime.Root && Runtime.Root->GetAttachParent() == Actor->GetRootComponent());
                FSh3dMaterialBindingDescriptor Binding;
                Binding.MaterialBindingId = FString::ChrN(64, TEXT('0') + bBack * 4 + Index);
                Binding.SceneObjectId = Object.SceneObjectId;
                Binding.State.Opacity = 1;
                FSh3dMaterialBindingRuntime Installed;
                if (!TestTrue(TEXT("actual shader binding installs"), Actor->InstallMaterialBinding(Binding, Runtime, Installed, Error))) continue;
                if (GShaderCompilingManager) GShaderCompilingManager->FinishAllCompilation();
                // A component registered while its first parent shader was loading
                // may still hold a fallback proxy. Recreate that proxy after the
                // synchronous test shader warmup before reading actual normals.
                Installed.Component->MarkRenderStateDirty();
                World->SendAllEndOfFrameUpdates();
                FlushRenderingCommands();
                TestTrue(TEXT("capture component uses installed MID"), Installed.Component->GetMaterial(Installed.MaterialSlot) == Installed.Material);
                Actor->MaterialBindings.Add(Binding.MaterialBindingId, Installed);
                TestTrue(TEXT("production material store registers the binding"), Actor->MaterialStateStore.Register(Binding, Error));
                if (!Error.IsEmpty()) AddInfo(TEXT("binding registration rejection: ") + Error + TEXT(" id=") + Binding.MaterialBindingId);
                const auto CommitMaterial = [&]()
                {
                    FSh3dMaterialStateUpdate Update;
                    Update.MaterialSequence = ++MaterialSequence;
                    Update.BasePublication = Actor->ActivePublication;
                    Update.Publication = NextPublication();
                    Update.ChangedMaterialBindings.Add(Binding);
                    const bool bApplied = Actor->ApplyLiveMaterialStateUpdate(Update, Error);
                    if (!bApplied) AddInfo(TEXT("material update rejection: ") + Error);
                    return bApplied;
                };
                UStaticMesh* Mesh = Installed.Component->GetStaticMesh();
                if (!Shared) Shared = Mesh;
                TestTrue(TEXT("differently scaled instances share exact mesh resource"), Mesh == Shared);
                TestTrue(TEXT("trial selects only new bounded opaque parent"),
                    Installed.Material->GetMaterial()->GetName() == (bTrial ? TEXT("M_SH3D_PhysicalNormalOpaque") : TEXT("M_SH3D_Opaque")));
                const FVector Scale = Object.Transform.Scale;
                const FVector N = Object.Transform.Rotation.RotateVector(FVector(0, -Side / Scale.Y, Side / Scale.Z).GetSafeNormal());
                const FVector T = Object.Transform.Rotation.RotateVector(FVector(Scale.X < 0 ? -1 : 1, 0, 0));
                const float Handedness = Side * (Scale.X < 0 ? -1 : 1);
                const FVector B = FVector::CrossProduct(N, T) * Handedness;
                Installed.Material->SetScalarParameterValue(TEXT("UseNormalTexture"), 0);
                const FVector FlatActual = ReadNormal(Installed.Component, N);
                const FVector FlatExpected = bTrial ? N : Object.Transform.Rotation.RotateVector(FVector(0,-Side,Side).GetSafeNormal());
                AddInfo(FString::Printf(TEXT("normal trial=%d back=%d instance=%d scale=%s flat=%s expected=%s"),
                    bTrial, bBack, Index, *Scale.ToString(), *FlatActual.ToString(), *FlatExpected.ToString()));
                TestTrue(TEXT("actual flat GBuffer normal follows selected default or physical transform"), FlatActual.Equals(FlatExpected, .035));
                Binding.State.TechnicalTextureAssetIds.Add(TEXT("normal"), NormalId);
                TestTrue(TEXT("actual material state update activates the cached normal map"), CommitMaterial());
                float MapEnabled = 0;
                TestTrue(TEXT("mapped state reaches actual shader scalar"), Installed.Material->GetScalarParameterValue(FMaterialParameterInfo(TEXT("UseNormalTexture")), MapEnabled));
                TestEqual(TEXT("mapped state enables texture"), MapEnabled, 1.0f);
                const FVector MappedActual = ReadNormal(Installed.Component, N);
                if (bTrial)
                {
                    const FVector Expected = (T * MapNormal.X + B * MapNormal.Y + N * MapNormal.Z).GetSafeNormal();
                    AddInfo(FString::Printf(TEXT("mapped=%s expected=%s"), *MappedActual.ToString(), *Expected.ToString()));
                    TestTrue(TEXT("actual normal map uses corrected tangent basis, mirror/back side and one GL conversion"), MappedActual.Equals(Expected, .04));
                }
                const uint64 StaticBefore = Actor->StaticMeshResourceBuildCount;
                const uint64 RayBefore = Actor->RayTracingGeometryBuildCount;
                const uint64 MaterialBefore = Actor->MaterialResourceBuildCount;
                Binding.State.TechnicalTextureAssetIds.Reset();
                TestTrue(TEXT("actual material state update restores flat normal"), CommitMaterial());
                FSh3dSceneObjectStateUpdate TransformUpdate;
                TransformUpdate.StateSequence = ++TransformSequence;
                TransformUpdate.BasePublication = Actor->ActivePublication;
                TransformUpdate.Publication = NextPublication();
                TransformUpdate.SceneObject = Object;
                TransformUpdate.SceneObject.Transform.Scale = FVector(120,80,160);
                TestTrue(TEXT("production transform update changes only the instance matrix"),
                    Actor->ApplyLiveSceneObjectState(TransformUpdate, Error));
                const FVector UpdatedN = Object.Transform.Rotation.RotateVector(FVector(0,-Side/80,Side/160).GetSafeNormal());
                const FVector UpdatedActual = ReadNormal(Installed.Component, UpdatedN);
                if (bTrial) AddInfo(FString::Printf(TEXT("updated=%s expected=%s"), *UpdatedActual.ToString(), *UpdatedN.ToString()));
                if (bTrial) TestTrue(TEXT("new instance matrix affects actual normal without rebuilding resources"), UpdatedActual.Equals(UpdatedN, .035));
                TestEqual(TEXT("normal matrix update retains static mesh builds"), Actor->StaticMeshResourceBuildCount, StaticBefore);
                TestEqual(TEXT("normal matrix update retains RT geometry builds"), Actor->RayTracingGeometryBuildCount, RayBefore);
                TestEqual(TEXT("normal map/state update retains MID resource"), Actor->MaterialResourceBuildCount, MaterialBefore);
                TestTrue(TEXT("normal map/state update retains shared mesh pointer"), Installed.Component->GetStaticMesh() == Shared);
            }
        }
        FJsonObject Status;
        Actor->AppendPhysicalNormalTelemetry(Status);
        TestEqual(TEXT("telemetry reports installed corrected parent count"), Status.GetNumberField(TEXT("physical_normal_corrected_parent_bindings")), bTrial ? 8.0 : 0.0);
        Capture->DestroyComponent();
        World->DestroyWorld(false);
    }
    FCommandLine::Set(*SavedCommandLine);
    return true;
}
#endif
