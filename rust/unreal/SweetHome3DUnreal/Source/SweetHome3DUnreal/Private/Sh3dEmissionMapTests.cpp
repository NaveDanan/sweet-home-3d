#include "Sh3dLiveBridge.h"

#if WITH_DEV_AUTOMATION_TESTS
#include "Components/StaticMeshComponent.h"
#include "Dom/JsonObject.h"
#include "Engine/Texture2D.h"
#include "Engine/World.h"
#include "HAL/FileManager.h"
#include "ImageUtils.h"
#include "Materials/MaterialInstanceDynamic.h"
#include "Misc/AutomationTest.h"
#include "Misc/Paths.h"
#include "Sh3dSceneActor.h"
#include "TextureResource.h"
#include <limits>

namespace
{
// Canonical material binding for furniture:emission-fixture, section 0.
const TCHAR* EmissionBindingId = TEXT("2e0da885b29204d78dae9565b22271068487d402cededbb5e83c0ec0890038cc");

FString MaterialEnvelope(const FString& SessionId, const FString& Technical,
    const FString& AdditionalState = TEXT(""))
{
    return FString::Printf(TEXT(R"JSON({
        "envelope_version":%u,"protocol_version":%u,"session_id":"%s",
        "model_generation":"0000000000000002","message_sequence":"0000000000000001","message":{
          "kind":"material_state_update","payload":{
            "material_sequence":"0000000000000001",
            "base_publication":{"model_generation":"0000000000000001","publication_sha256":"%s"},
            "publication":{"model_generation":"0000000000000002","publication_sha256":"%s"},
            "changed_material_bindings":[{
              "material_binding_id":"%s","scene_object_id":"furniture:emission-fixture",
              "section_index":0,"family":{"alpha_mode":"opaque","two_sided":false,"casts_shadow":true},
              "state":{"base_color_linear":[1,1,1,1],"roughness":0.4,"specular":0.3,
                "metallic":0,"opacity":1,"texture_asset_id":null,"technical_texture_asset_ids":%s%s}
            }]
          }
        }})JSON"),
        Sh3dLiveBridgeProtocol::EnvelopeVersion, Sh3dLiveBridgeProtocol::LiveProtocolVersion,
        *SessionId, *FString::ChrN(64, TEXT('a')), *FString::ChrN(64, TEXT('b')),
        EmissionBindingId, *Technical, *AdditionalState);
}

FSh3dTextureVisualAssetDescriptor ColoredPng(
    FColor Color, TMap<FString, FSh3dLivePayload>& Payloads)
{
    TArray<FColor> Pixels;
    Pixels.Init(Color, 4);
    TArray64<uint8> Png;
    FImageUtils::PNGCompressImageArray(2, 2, MakeArrayView(Pixels), Png);
    FSh3dLivePayload Payload;
    Payload.Kind = ESh3dMappedPayloadKind::TexturePng;
    Payload.Bytes.Append(Png.GetData(), Png.Num());
    Sh3dLiveBridgeProtocol::ComputeSha256(Payload.Bytes, Payload.PayloadSha256);
    FSh3dTextureVisualAssetDescriptor Descriptor;
    Descriptor.TextureAssetId = Payload.PayloadSha256;
    Descriptor.TextureRevision = Payload.PayloadSha256;
    Descriptor.TextureFile = FString::Printf(TEXT("payload-%s.png"), *Payload.PayloadSha256);
    Payloads.Add(Descriptor.TextureFile, MoveTemp(Payload));
    return Descriptor;
}
}

IMPLEMENT_SIMPLE_AUTOMATION_TEST(
    FSh3dEmissionMapProtocolTest,
    "SweetHome3D.LiveViewport.Material.AuthoritativeEmissionRoleDecodesAndRejectsUnknownRoles",
    EAutomationTestFlags::EditorContext | EAutomationTestFlags::EngineFilter)

IMPLEMENT_SIMPLE_AUTOMATION_TEST(
    FSh3dTypedEmissionMapTest,
    "SweetHome3D.LiveViewport.Material.EmissionMapUsesSrgbAndSurvivesCachedUpdateAndRecovery",
    EAutomationTestFlags::EditorContext | EAutomationTestFlags::EngineFilter)

IMPLEMENT_SIMPLE_AUTOMATION_TEST(
    FSh3dEmissionRadianceProtocolTest,
    "SweetHome3D.LiveViewport.Material.AuthoredHdrEmissionDecodesOptionalAndRejectsInvalidRadiance",
    EAutomationTestFlags::EditorContext | EAutomationTestFlags::EngineFilter)

IMPLEMENT_SIMPLE_AUTOMATION_TEST(
    FSh3dEmissionRadianceStateTest,
    "SweetHome3D.LiveViewport.Material.AuthoredHdrEmissionValidationAndIdentity",
    EAutomationTestFlags::EditorContext | EAutomationTestFlags::EngineFilter)

IMPLEMENT_SIMPLE_AUTOMATION_TEST(
    FSh3dAuthoredEmissionRadianceTest,
    "SweetHome3D.LiveViewport.Material.AuthoredEmissionUsesCompiledParentsAndUpdatesWithoutGeometry",
    EAutomationTestFlags::EditorContext | EAutomationTestFlags::EngineFilter)

bool FSh3dEmissionRadianceProtocolTest::RunTest(const FString& Parameters)
{
    const FString SessionId = FString::ChrN(32, TEXT('1'));
    FSh3dLiveBridge Bridge(TEXT(""), SessionId, TEXT(""));
    Bridge.bNegotiated = true;
    auto Decode = [&](const FString& Extra, FSh3dMaterialState& State)
    {
        Bridge.ProcessEnvelope(MaterialEnvelope(SessionId, TEXT("{}"), Extra));
        FSh3dMaterialStateUpdate Update;
        if (!Bridge.DequeueMaterialStateUpdate(Update) || Update.ChangedMaterialBindings.Num() != 1) return false;
        State = Update.ChangedMaterialBindings[0].State;
        return true;
    };
    FSh3dMaterialState State;
    TestTrue(TEXT("legacy missing radiance decodes"), Decode(TEXT(""), State));
    TestFalse(TEXT("legacy missing radiance has no authored Ke"), State.bHasEmissiveColorLinear);
    TestTrue(TEXT("JSON null radiance decodes"), Decode(TEXT(",\"emissive_color_linear\":null"), State));
    TestFalse(TEXT("JSON null is the same absent intent"), State.bHasEmissiveColorLinear);
    TestTrue(TEXT("authored HDR radiance decodes"), Decode(TEXT(",\"emissive_color_linear\":[4,2.92,1.64]"), State));
    TestTrue(TEXT("authored radiance retains presence"), State.bHasEmissiveColorLinear);
    TestEqual(TEXT("linear HDR radiance is neither clamped nor gamma transformed"),
        State.EmissiveColorLinear, FLinearColor(4.0f, 2.92f, 1.64f));
    TestTrue(TEXT("explicit black radiance decodes"), Decode(TEXT(",\"emissive_color_linear\":[0,0,0]"), State));
    TestTrue(TEXT("explicit black remains authored intent"), State.bHasEmissiveColorLinear);
    TestEqual(TEXT("explicit black remains zero"), State.EmissiveColorLinear, FLinearColor::Black);
    for (const TCHAR* Invalid : {TEXT("[]"), TEXT("[1,2]"), TEXT("[1,2,3,4]"),
            TEXT("[-1,0,0]"), TEXT("[1e40,0,0]"), TEXT("\"4\""), TEXT("[1,\"2\",3]")})
    {
        TestFalse(*FString::Printf(TEXT("invalid authored radiance %s is rejected before rendering"), Invalid),
            Decode(FString::Printf(TEXT(",\"emissive_color_linear\":%s"), Invalid), State));
    }
    return true;
}

bool FSh3dEmissionRadianceStateTest::RunTest(const FString& Parameters)
{
    FSh3dMaterialState Absent;
    FSh3dMaterialState Authored = Absent;
    Authored.bHasEmissiveColorLinear = true;
    Authored.EmissiveColorLinear = FLinearColor(4.0f, 2.92f, 1.64f);
    TestTrue(TEXT("finite nonnegative HDR radiance is a valid material state"), Sh3dMaterialRuntime::IsValidState(Authored));
    TestFalse(TEXT("authored radiance changes material state identity"), Absent == Authored);
    FSh3dMaterialState Black = Authored;
    Black.EmissiveColorLinear = FLinearColor::Black;
    TestFalse(TEXT("explicit black intent differs from absent unit-gain intent"), Absent == Black);
    TestFalse(TEXT("radiance-only edits change identity"), Authored == Black);
    for (const float Invalid : {-1.0f, std::numeric_limits<float>::infinity(), std::numeric_limits<float>::quiet_NaN()})
    {
        auto InvalidState = Authored;
        InvalidState.EmissiveColorLinear.G = Invalid;
        TestFalse(TEXT("negative or nonfinite authored radiance is invalid"), Sh3dMaterialRuntime::IsValidState(InvalidState));
    }
    return true;
}

bool FSh3dEmissionMapProtocolTest::RunTest(const FString& Parameters)
{
    const FString SessionId = FString::ChrN(32, TEXT('1'));
    const FString TextureId = FString::ChrN(64, TEXT('c'));
    FSh3dLiveBridge Bridge(TEXT(""), SessionId, TEXT(""));
    Bridge.bNegotiated = true;
    FSh3dMaterialStateUpdate Update;
    TestTrue(TEXT("authoritative envelope is processed"), Bridge.ProcessEnvelope(
        MaterialEnvelope(SessionId, FString::Printf(TEXT("{\"emissive\":\"%s\"}"), *TextureId))));
    const bool bDecoded = Bridge.DequeueMaterialStateUpdate(Update);
    TestTrue(TEXT("emission binding reaches the typed material update queue"), bDecoded);
    if (bDecoded && TestEqual(TEXT("one typed binding decoded"), Update.ChangedMaterialBindings.Num(), 1))
    {
        TestEqual(TEXT("content-addressed emission role is retained"),
            Update.ChangedMaterialBindings[0].State.TechnicalTextureAssetIds.FindRef(TEXT("emissive")), TextureId);
    }
    TestTrue(TEXT("legacy empty maps are processed"), Bridge.ProcessEnvelope(MaterialEnvelope(SessionId, TEXT("{}"))));
    TestTrue(TEXT("legacy empty maps still decode"), Bridge.DequeueMaterialStateUpdate(Update));
    TestTrue(TEXT("legacy map is empty"), Update.ChangedMaterialBindings.IsEmpty()
        || Update.ChangedMaterialBindings[0].State.TechnicalTextureAssetIds.IsEmpty());
    TestTrue(TEXT("unknown role envelope is handled"), Bridge.ProcessEnvelope(
        MaterialEnvelope(SessionId, FString::Printf(TEXT("{\"not-a-material-role\":\"%s\"}"), *TextureId))));
    TestFalse(TEXT("unknown role never reaches render state"), Bridge.DequeueMaterialStateUpdate(Update));
    return true;
}

bool FSh3dTypedEmissionMapTest::RunTest(const FString& Parameters)
{
    UWorld* World = UWorld::CreateWorld(EWorldType::Game, false);
    ASh3dSceneActor* Actor = World->SpawnActor<ASh3dSceneActor>();
    ASh3dSceneActor* Recovered = World->SpawnActor<ASh3dSceneActor>();
    if (!TestNotNull(TEXT("material fixture scene exists"), Actor)
        || !TestNotNull(TEXT("recovery fixture scene exists"), Recovered))
    {
        World->DestroyWorld(false);
        return false;
    }
    Actor->SessionDirectory = FPaths::Combine(FPaths::ProjectSavedDir(), TEXT("Automation/EmissionMap"),
        FGuid::NewGuid().ToString(EGuidFormats::Digits));
    Recovered->SessionDirectory = Actor->SessionDirectory;
    FString Error;
    TMap<FString, FSh3dLivePayload> Payloads;
    const FColor FirstColor(128, 64, 32, 255), SecondColor(16, 96, 192, 255);
    const auto First = ColoredPng(FirstColor, Payloads);
    const auto Second = ColoredPng(SecondColor, Payloads);
    TestTrue(TEXT("complete typed texture assets are cached"),
        Actor->CacheTextureVisualAssets({First, Second}, Payloads, Error));
    FSh3dMaterialBindingDescriptor Binding;
    Binding.MaterialBindingId = EmissionBindingId;
    Binding.SceneObjectId = TEXT("furniture:emission-fixture");
    Binding.Family = {ESh3dMaterialAlphaMode::Opaque, false, true};
    Binding.State.BaseColorLinear = FLinearColor::White;
    Binding.State.TechnicalTextureAssetIds.Add(TEXT("emissive"), First.TextureAssetId);
    UMaterialInterface* Parent = LoadObject<UMaterialInterface>(nullptr,
        *Sh3dMaterialRuntime::PrecompiledFamilyAssetPath(Binding.Family));
    UMaterialInstanceDynamic* Material = Parent ? UMaterialInstanceDynamic::Create(Parent, Actor) : nullptr;
    if (!TestNotNull(TEXT("real compiled emission parent loads"), Material))
    {
        World->DestroyWorld(false);
        return false;
    }
    Actor->ApplyMaterialState(*Material, Binding.State);
    auto VerifyEmission = [this](UMaterialInstanceDynamic& Instance, FColor Expected, const TCHAR* Stage)
    {
        TestEqual(*FString::Printf(TEXT("%s enables authored emission map"), Stage),
            Instance.K2_GetScalarParameterValue(TEXT("UseEmissiveTexture")), 1.0f);
        UTexture2D* Texture = Cast<UTexture2D>(Instance.K2_GetTextureParameterValue(TEXT("EmissiveTexture")));
        if (!TestNotNull(*FString::Printf(TEXT("%s binds the real RGB texture"), Stage), Texture)) return;
        TestTrue(*FString::Printf(TEXT("%s uses sRGB color sampling"), Stage), Texture->SRGB);
        const FTexture2DMipMap& Mip = Texture->GetPlatformData()->Mips[0];
        const FColor Pixel = *static_cast<const FColor*>(Mip.BulkData.LockReadOnly());
        Mip.BulkData.Unlock();
        TestEqual(*FString::Printf(TEXT("%s preserves authored RGB bytes"), Stage), Pixel, Expected);
    };
    VerifyEmission(*Material, FirstColor, TEXT("complete install"));
    TestTrue(TEXT("typed material state registers"), Actor->MaterialStateStore.Register(Binding, Error));
    auto& Runtime = Actor->MaterialBindings.Add(Binding.MaterialBindingId);
    Runtime.Descriptor = Binding;
    Runtime.Material = Material;
    Runtime.MaterialSlot = 0;
    Runtime.Component = NewObject<UStaticMeshComponent>(Actor);
    Actor->ActivePublication = {1, FString::ChrN(64, TEXT('a'))};
    FSh3dMaterialStateUpdate Update;
    Update.BasePublication = Actor->ActivePublication;
    Update.Publication = {2, FString::ChrN(64, TEXT('b'))};
    Update.MaterialSequence = 1;
    auto Changed = Binding;
    Changed.State.TechnicalTextureAssetIds[TEXT("emissive")] = Second.TextureAssetId;
    Update.ChangedMaterialBindings = {Changed};
    TestTrue(TEXT("cached emission-only update commits without geometry publication"),
        Actor->ApplyLiveMaterialStateUpdate(Update, Error));
    TestEqual(TEXT("cached update retains the material instance"), Runtime.Material.Get(), Material);
    VerifyEmission(*Material, SecondColor, TEXT("cached update"));
    TestEqual(TEXT("cached update builds no static geometry"), Actor->StaticMeshResourceBuildCount, uint64(0));
    TestEqual(TEXT("cached update builds no material resources"), Actor->MaterialResourceBuildCount, uint64(0));
    TestEqual(TEXT("cached update builds no ray tracing geometry"), Actor->RayTracingGeometryBuildCount, uint64(0));
    Update.BasePublication = Update.Publication;
    Update.Publication = {3, FString::ChrN(64, TEXT('d'))};
    Update.MaterialSequence = 2;
    Update.ChangedMaterialBindings[0].State.TechnicalTextureAssetIds[TEXT("emissive")] = FString::ChrN(64, TEXT('e'));
    TestFalse(TEXT("uncached emission asset is rejected atomically"), Actor->ApplyLiveMaterialStateUpdate(Update, Error));
    VerifyEmission(*Material, SecondColor, TEXT("rejected update"));
    TestTrue(TEXT("immutable recovery reloads verified PNGs without mapped payloads"),
        Recovered->CacheTextureVisualAssets({First, Second}, {}, Error));
    UMaterialInstanceDynamic* RecoveryMaterial = UMaterialInstanceDynamic::Create(Parent, Recovered);
    Recovered->ApplyMaterialState(*RecoveryMaterial, Changed.State);
    VerifyEmission(*RecoveryMaterial, SecondColor, TEXT("immutable recovery"));
    Changed.State.TechnicalTextureAssetIds.Reset();
    Recovered->ApplyMaterialState(*RecoveryMaterial, Changed.State);
    TestEqual(TEXT("removing emission intent disables the old map"),
        RecoveryMaterial->K2_GetScalarParameterValue(TEXT("UseEmissiveTexture")), 0.0f);
    for (const auto& Descriptor : {First, Second})
        IFileManager::Get().Delete(*Actor->AssetCachePath(Descriptor.TextureRevision, true));
    IFileManager::Get().DeleteDirectory(*FPaths::Combine(Actor->SessionDirectory, TEXT("asset-cache")));
    IFileManager::Get().DeleteDirectory(*Actor->SessionDirectory);
    World->DestroyWorld(false);
    return true;
}

bool FSh3dAuthoredEmissionRadianceTest::RunTest(const FString& Parameters)
{
    UWorld* World = UWorld::CreateWorld(EWorldType::Game, false);
    ASh3dSceneActor* Actor = World->SpawnActor<ASh3dSceneActor>();
    ASh3dSceneActor* Recovered = World->SpawnActor<ASh3dSceneActor>();
    if (!TestNotNull(TEXT("authored radiance fixture exists"), Actor)
        || !TestNotNull(TEXT("authored radiance recovery fixture exists"), Recovered))
    {
        World->DestroyWorld(false);
        return false;
    }
    Actor->SessionDirectory = FPaths::Combine(FPaths::ProjectSavedDir(), TEXT("Automation/EmissionRadiance"),
        FGuid::NewGuid().ToString(EGuidFormats::Digits));
    Recovered->SessionDirectory = Actor->SessionDirectory;
    TMap<FString, FSh3dLivePayload> Payloads;
    const auto Map = ColoredPng(FColor(128, 64, 32), Payloads);
    FString Error;
    TestTrue(TEXT("authored emission map has a verified payload"), Actor->CacheTextureVisualAssets({Map}, Payloads, Error));
    FSh3dMaterialBindingDescriptor Binding;
    Binding.MaterialBindingId = EmissionBindingId;
    Binding.SceneObjectId = TEXT("furniture:emission-fixture");
    Binding.Family = {ESh3dMaterialAlphaMode::Opaque, false, true};
    Binding.State.bHasEmissiveColorLinear = true;
    Binding.State.EmissiveColorLinear = FLinearColor(4.0f, 2.92f, 1.64f);
    UMaterialInterface* Parent = LoadObject<UMaterialInterface>(nullptr,
        *Sh3dMaterialRuntime::PrecompiledFamilyAssetPath(Binding.Family));
    UMaterialInstanceDynamic* Material = Parent ? UMaterialInstanceDynamic::Create(Parent, Actor) : nullptr;
    if (!TestNotNull(TEXT("authored radiance uses a real compiled parent"), Material))
    {
        World->DestroyWorld(false);
        return false;
    }
    Actor->ApplyMaterialState(*Material, Binding.State);
    TestEqual(TEXT("Ke-only surfaces emit their unclamped linear RGB"),
        Material->K2_GetVectorParameterValue(TEXT("EmissiveColor")), Binding.State.EmissiveColorLinear);
    TestEqual(TEXT("Ke-only surfaces do not enable a map"), Material->K2_GetScalarParameterValue(TEXT("UseEmissiveTexture")), 0.0f);
    Binding.State.TechnicalTextureAssetIds.Add(TEXT("emissive"), Map.TextureAssetId);
    Actor->ApplyMaterialState(*Material, Binding.State);
    TestEqual(TEXT("authored Ke multiplies mapped linear color"),
        Material->K2_GetVectorParameterValue(TEXT("EmissiveTextureMultiplier")), Binding.State.EmissiveColorLinear);
    TestEqual(TEXT("authored mapped emission stays enabled"), Material->K2_GetScalarParameterValue(TEXT("UseEmissiveTexture")), 1.0f);
    TestTrue(TEXT("authored emission state registers"), Actor->MaterialStateStore.Register(Binding, Error));
    auto& Runtime = Actor->MaterialBindings.Add(Binding.MaterialBindingId);
    Runtime.Descriptor = Binding;
    Runtime.Material = Material;
    Runtime.Component = NewObject<UStaticMeshComponent>(Actor);
    Runtime.MaterialSlot = 0;
    Actor->ActivePublication = {1, FString::ChrN(64, TEXT('a'))};
    FSh3dMaterialStateUpdate Update;
    Update.BasePublication = Actor->ActivePublication;
    Update.Publication = {2, FString::ChrN(64, TEXT('b'))};
    Update.MaterialSequence = 1;
    auto Changed = Binding;
    Changed.State.EmissiveColorLinear = FLinearColor(2.0f, 1.0f, .5f);
    Update.ChangedMaterialBindings = {Changed};
    TestTrue(TEXT("radiance-only update commits on the existing publication"), Actor->ApplyLiveMaterialStateUpdate(Update, Error));
    TestEqual(TEXT("radiance-only edit retains the compiled material instance"), Runtime.Material.Get(), Material);
    TestEqual(TEXT("radiance-only edit reaches the mapped color multiplier"),
        Material->K2_GetVectorParameterValue(TEXT("EmissiveTextureMultiplier")), Changed.State.EmissiveColorLinear);
    TestEqual(TEXT("radiance-only edit builds no geometry"), Actor->StaticMeshResourceBuildCount, uint64(0));
    TestEqual(TEXT("radiance-only edit builds no material resources"), Actor->MaterialResourceBuildCount, uint64(0));
    Update.BasePublication = Update.Publication;
    Update.Publication = {3, FString::ChrN(64, TEXT('c'))};
    Update.MaterialSequence = 2;
    Update.ChangedMaterialBindings[0].State.EmissiveColorLinear.G = -1.0f;
    TestFalse(TEXT("invalid authored radiance is rejected atomically"), Actor->ApplyLiveMaterialStateUpdate(Update, Error));
    TestEqual(TEXT("rejected radiance leaves the previous multiplier intact"),
        Material->K2_GetVectorParameterValue(TEXT("EmissiveTextureMultiplier")), Changed.State.EmissiveColorLinear);
    TestTrue(TEXT("recovery reloads the emission map without new mapped payloads"),
        Recovered->CacheTextureVisualAssets({Map}, {}, Error));
    UMaterialInstanceDynamic* RecoveryMaterial = UMaterialInstanceDynamic::Create(Parent, Recovered);
    Recovered->ApplyMaterialState(*RecoveryMaterial, Changed.State);
    TestEqual(TEXT("immutable recovery preserves authored HDR multiplier"),
        RecoveryMaterial->K2_GetVectorParameterValue(TEXT("EmissiveTextureMultiplier")), Changed.State.EmissiveColorLinear);
    Changed.State.EmissiveColorLinear = FLinearColor::Black;
    Recovered->ApplyMaterialState(*RecoveryMaterial, Changed.State);
    TestEqual(TEXT("explicit black disables mapped radiance without losing its texture"),
        RecoveryMaterial->K2_GetVectorParameterValue(TEXT("EmissiveTextureMultiplier")), FLinearColor::Black);
    TestEqual(TEXT("explicit black keeps the authored map binding"), RecoveryMaterial->K2_GetScalarParameterValue(TEXT("UseEmissiveTexture")), 1.0f);
    Changed.State.bHasEmissiveColorLinear = false;
    Recovered->ApplyMaterialState(*RecoveryMaterial, Changed.State);
    TestEqual(TEXT("map-only legacy state returns to unit gain"),
        RecoveryMaterial->K2_GetVectorParameterValue(TEXT("EmissiveTextureMultiplier")), FLinearColor::White);
    TestEqual(TEXT("removing authored Ke clears prior constant emission"),
        RecoveryMaterial->K2_GetVectorParameterValue(TEXT("EmissiveColor")), FLinearColor::Black);

    auto Compatibility = MakeShared<FJsonObject>();
    Compatibility->SetStringField(TEXT("alpha_mode"), TEXT("opaque"));
    Compatibility->SetArrayField(TEXT("base_color_linear"), {MakeShared<FJsonValueNumber>(1),
        MakeShared<FJsonValueNumber>(1), MakeShared<FJsonValueNumber>(1), MakeShared<FJsonValueNumber>(1)});
    Compatibility->SetNumberField(TEXT("roughness"), .4);
    Compatibility->SetNumberField(TEXT("specular"), .3);
    Compatibility->SetNumberField(TEXT("metallic"), 0);
    Compatibility->SetArrayField(TEXT("emissive_color_linear"), {MakeShared<FJsonValueNumber>(4),
        MakeShared<FJsonValueNumber>(2.92), MakeShared<FJsonValueNumber>(1.64)});
    Compatibility->SetStringField(TEXT("emissive_texture_file"), Map.TextureFile);
    Actor->LivePayloadsForMaterial = &Payloads;
    UMaterialInstanceDynamic* CompatibilityMaterial = Cast<UMaterialInstanceDynamic>(Actor->CreateMaterial(Compatibility));
    Actor->LivePayloadsForMaterial = nullptr;
    if (TestNotNull(TEXT("compatibility emission parent loads"), CompatibilityMaterial))
    {
        TestEqual(TEXT("compatibility descriptor preserves authored linear HDR"),
            CompatibilityMaterial->K2_GetVectorParameterValue(TEXT("EmissiveColor")), Binding.State.EmissiveColorLinear);
        TestEqual(TEXT("compatibility descriptor uses the same map multiplier"),
            CompatibilityMaterial->K2_GetVectorParameterValue(TEXT("EmissiveTextureMultiplier")), Binding.State.EmissiveColorLinear);
        TestEqual(TEXT("compatibility descriptor retains its real map"),
            CompatibilityMaterial->K2_GetScalarParameterValue(TEXT("UseEmissiveTexture")), 1.0f);
    }
    IFileManager::Get().Delete(*Actor->AssetCachePath(Map.TextureRevision, true));
    IFileManager::Get().DeleteDirectory(*FPaths::Combine(Actor->SessionDirectory, TEXT("asset-cache")));
    IFileManager::Get().DeleteDirectory(*Actor->SessionDirectory);
    World->DestroyWorld(false);
    return true;
}
#endif
