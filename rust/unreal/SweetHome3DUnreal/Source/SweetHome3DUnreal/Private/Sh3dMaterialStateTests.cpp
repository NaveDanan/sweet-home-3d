#include "Sh3dLiveBridge.h"

#if WITH_DEV_AUTOMATION_TESTS
#include "Engine/Texture2D.h"
#include "Engine/World.h"
#include "Materials/MaterialInstanceDynamic.h"
#include "Misc/AutomationTest.h"
#include "UObject/Package.h"
#include "Sh3dSceneActor.h"

namespace
{
FSh3dMaterialBindingDescriptor MaterialBinding(
    const TCHAR* BindingId,
    const TCHAR* SceneObjectId,
    ESh3dMaterialAlphaMode AlphaMode,
    bool bTwoSided,
    bool bCastsShadow,
    const TCHAR* TextureAssetId = TEXT(""))
{
    FSh3dMaterialBindingDescriptor Binding;
    Binding.MaterialBindingId = BindingId;
    Binding.SceneObjectId = SceneObjectId;
    Binding.SectionIndex = 0;
    Binding.Family.AlphaMode = AlphaMode;
    Binding.Family.bTwoSided = bTwoSided;
    Binding.Family.bCastsShadow = bCastsShadow;
    Binding.State.BaseColorLinear = FLinearColor(0.25f, 0.5f, 0.75f, 1.0f);
    Binding.State.Roughness = 0.4f;
    Binding.State.Specular = 0.3f;
    Binding.State.Metallic = 0.2f;
    Binding.State.Opacity = AlphaMode == ESh3dMaterialAlphaMode::Translucent ? 0.8f : 1.0f;
    Binding.State.TextureAssetId = TextureAssetId;
    return Binding;
}
}

IMPLEMENT_SIMPLE_AUTOMATION_TEST(
    FSh3dPrecompiledMaterialFamiliesTest,
    "SweetHome3D.LiveViewport.Material.PrecompiledFamiliesCoverAlphaAndSidedness",
    EAutomationTestFlags::EditorContext | EAutomationTestFlags::EngineFilter)

IMPLEMENT_SIMPLE_AUTOMATION_TEST(
    FSh3dMaterialStateUpdateTest,
    "SweetHome3D.LiveViewport.Material.ParameterUpdateIsAtomicAndKeepsFamily",
    EAutomationTestFlags::EditorContext | EAutomationTestFlags::EngineFilter)

IMPLEMENT_SIMPLE_AUTOMATION_TEST(
    FSh3dDynamicMaterialParametersTest,
    "SweetHome3D.LiveViewport.Material.DynamicInstanceReceivesPbrParameters",
    EAutomationTestFlags::EditorContext | EAutomationTestFlags::EngineFilter)

IMPLEMENT_SIMPLE_AUTOMATION_TEST(
    FSh3dMaterialGeometryUpdateTest,
    "SweetHome3D.LiveViewport.Material.GeometryUpdateChangesFamilyAndDeletesOnlyTargetBindings",
    EAutomationTestFlags::EditorContext | EAutomationTestFlags::EngineFilter)

IMPLEMENT_SIMPLE_AUTOMATION_TEST(
    FSh3dOpticalGlassFamilyTest,
    "SweetHome3D.LiveViewport.Material.OpticalGlassIsASeparateAtomicShaderFamily",
    EAutomationTestFlags::EditorContext | EAutomationTestFlags::EngineFilter)

bool FSh3dOpticalGlassFamilyTest::RunTest(const FString& Parameters)
{
    const FString BindingId = FString::ChrN(64, TEXT('f'));
    const auto Legacy = MaterialBinding(*BindingId, TEXT("furniture:window"),
        ESh3dMaterialAlphaMode::Translucent, false, false);
    TestFalse(TEXT("omitted optical intent retains legacy family"), Legacy.Family.bThinTranslucent);
    auto Optical = Legacy;
    Optical.Family.bThinTranslucent = true;
    Optical.State.Opacity = 0.5f;
    TestFalse(TEXT("optical intent changes shader family identity"), Legacy.Family == Optical.Family);
    TestEqual(TEXT("optical glass selects its one-sided parent"),
        Sh3dMaterialRuntime::PrecompiledFamilyAssetPath(Optical.Family),
        FString(TEXT("/Game/Materials/M_SH3D_ThinTranslucent.M_SH3D_ThinTranslucent")));
    auto TwoSided = Optical.Family;
    TwoSided.bTwoSided = true;
    TestEqual(TEXT("optical glass selects its two-sided parent"),
        Sh3dMaterialRuntime::PrecompiledFamilyAssetPath(TwoSided),
        FString(TEXT("/Game/Materials/M_SH3D_ThinTranslucentTwoSided.M_SH3D_ThinTranslucentTwoSided")));

    FSh3dMaterialStateStore Store;
    FString Error;
    TestTrue(TEXT("legacy binding registers"), Store.Register(Legacy, Error));
    TestFalse(TEXT("a scalar update cannot replace the glass shader"),
        Store.ApplyStateUpdate(1, {Optical}, {}, Error));
    FSh3dMaterialBindingDescriptor Current;
    TestTrue(TEXT("binding survives rejected scalar update"), Store.Find(BindingId, Current));
    TestFalse(TEXT("rejected update retains legacy optical intent"), Current.Family.bThinTranslucent);
    TestEqual(TEXT("rejected update retains opacity"), Current.State.Opacity, Legacy.State.Opacity);
    TestTrue(TEXT("geometry update may change the shader family"),
        Store.ApplyGeometryUpdate({Optical}, {}, {}, Error));
    TestTrue(TEXT("replacement binding is available"), Store.Find(BindingId, Current));
    TestTrue(TEXT("replacement keeps optical intent"), Current.Family.bThinTranslucent);

    auto Invalid = Optical;
    Invalid.MaterialBindingId = FString::ChrN(64, TEXT('e'));
    Invalid.Family.AlphaMode = ESh3dMaterialAlphaMode::Opaque;
    Invalid.State.Opacity = 1.0f;
    TestFalse(TEXT("optical intent requires a translucent binding"), Store.Register(Invalid, Error));

    UWorld* World = UWorld::CreateWorld(EWorldType::Game, false);
    ASh3dSceneActor* Actor = World->SpawnActor<ASh3dSceneActor>();
    TestNotNull(TEXT("scene fixture is available"), Actor);
    if (Actor)
    {
        TestEqual(TEXT("scene selects the optical shader family"),
            Actor->MaterialFamilyAssetPath(Optical.Family),
            Sh3dMaterialRuntime::PrecompiledFamilyAssetPath(Optical.Family));
        Actor->bLegacyOpticalGlass = true;
        TestEqual(TEXT("diagnostic override selects the original shader without changing descriptors"),
            Actor->MaterialFamilyAssetPath(Optical.Family),
            Sh3dMaterialRuntime::PrecompiledFamilyAssetPath(Legacy.Family));
        TestTrue(TEXT("diagnostic leaves optical descriptor unchanged"), Optical.Family.bThinTranslucent);
    }
    World->DestroyWorld(false);
    return true;
}

bool FSh3dPrecompiledMaterialFamiliesTest::RunTest(const FString& Parameters)
{
    TestEqual(TEXT("opaque one-sided"), Sh3dMaterialRuntime::PrecompiledFamilyAssetPath(
        {ESh3dMaterialAlphaMode::Opaque, false, true}),
        FString(TEXT("/Game/Materials/M_SH3D_Opaque.M_SH3D_Opaque")));
    TestEqual(TEXT("opaque two-sided"), Sh3dMaterialRuntime::PrecompiledFamilyAssetPath(
        {ESh3dMaterialAlphaMode::Opaque, true, true}),
        FString(TEXT("/Game/Materials/M_SH3D_OpaqueTwoSided.M_SH3D_OpaqueTwoSided")));
    TestEqual(TEXT("masked one-sided"), Sh3dMaterialRuntime::PrecompiledFamilyAssetPath(
        {ESh3dMaterialAlphaMode::Masked, false, true}),
        FString(TEXT("/Game/Materials/M_SH3D_Masked.M_SH3D_Masked")));
    TestEqual(TEXT("masked two-sided"), Sh3dMaterialRuntime::PrecompiledFamilyAssetPath(
        {ESh3dMaterialAlphaMode::Masked, true, true}),
        FString(TEXT("/Game/Materials/M_SH3D_MaskedTwoSided.M_SH3D_MaskedTwoSided")));
    TestEqual(TEXT("translucent one-sided"), Sh3dMaterialRuntime::PrecompiledFamilyAssetPath(
        {ESh3dMaterialAlphaMode::Translucent, false, false}),
        FString(TEXT("/Game/Materials/M_SH3D_Translucent.M_SH3D_Translucent")));
    TestEqual(TEXT("translucent two-sided"), Sh3dMaterialRuntime::PrecompiledFamilyAssetPath(
        {ESh3dMaterialAlphaMode::Translucent, true, false}),
        FString(TEXT("/Game/Materials/M_SH3D_TranslucentTwoSided.M_SH3D_TranslucentTwoSided")));
    return true;
}

bool FSh3dMaterialStateUpdateTest::RunTest(const FString& Parameters)
{
    const FString BindingId = FString::ChrN(64, TEXT('a'));
    const FString CachedTexture = FString::ChrN(64, TEXT('c'));
    FSh3dMaterialStateStore Store;
    FString Error;
    FSh3dMaterialBindingDescriptor InvalidOpaque = MaterialBinding(
        *FString::ChrN(64, TEXT('e')),
        TEXT("furniture:invalid"),
        ESh3dMaterialAlphaMode::Opaque,
        false,
        true);
    InvalidOpaque.State.Opacity = 0.8f;
    TestFalse(TEXT("opaque binding rejects fractional opacity"),
        Store.Register(InvalidOpaque, Error));
    TestTrue(TEXT("complete scene registers binding"), Store.Register(
        MaterialBinding(*BindingId, TEXT("furniture:chair"),
            ESh3dMaterialAlphaMode::Translucent, false, true),
        Error));

    FSh3dMaterialBindingDescriptor Changed = MaterialBinding(
        *BindingId,
        TEXT("furniture:chair"),
        ESh3dMaterialAlphaMode::Translucent,
        false,
        true,
        *CachedTexture);
    Changed.State.BaseColorLinear = FLinearColor(0.8f, 0.2f, 0.1f, 1.0f);
    Changed.State.Roughness = 0.15f;
    Changed.State.Specular = 0.65f;
    Changed.State.Metallic = 0.35f;
    Changed.State.Opacity = 0.6f;
    TestTrue(TEXT("parameter and cached-texture update commits"), Store.ApplyStateUpdate(
        1, {Changed}, {CachedTexture}, Error));

    FSh3dMaterialBindingDescriptor Current;
    TestTrue(TEXT("updated binding remains available"), Store.Find(BindingId, Current));
    TestEqual(TEXT("base color changed"), Current.State.BaseColorLinear, Changed.State.BaseColorLinear);
    TestEqual(TEXT("roughness changed"), Current.State.Roughness, 0.15f);
    TestEqual(TEXT("specular changed"), Current.State.Specular, 0.65f);
    TestEqual(TEXT("metallic changed"), Current.State.Metallic, 0.35f);
    TestEqual(TEXT("opacity changed"), Current.State.Opacity, 0.6f);
    TestEqual(TEXT("cached texture changed"), Current.State.TextureAssetId, CachedTexture);
    TestTrue(TEXT("shader family stayed translucent"), Current.Family == Changed.Family);

    FSh3dMaterialBindingDescriptor WrongFamily = Changed;
    WrongFamily.Family.AlphaMode = ESh3dMaterialAlphaMode::Opaque;
    TestFalse(TEXT("family change is rejected from Material State Update"), Store.ApplyStateUpdate(
        2, {WrongFamily}, {CachedTexture}, Error));
    TestTrue(TEXT("failed batch leaves prior state"), Store.Find(BindingId, Current));
    TestTrue(TEXT("failed family batch did not mutate family"), Current.Family == Changed.Family);

    FSh3dMaterialBindingDescriptor WrongShadowPolicy = Changed;
    WrongShadowPolicy.Family.bCastsShadow = false;
    TestFalse(TEXT("shadow-policy change is rejected from Material State Update"), Store.ApplyStateUpdate(
        2, {WrongShadowPolicy}, {CachedTexture}, Error));
    TestTrue(TEXT("failed shadow batch leaves prior state"), Store.Find(BindingId, Current));
    TestTrue(TEXT("failed shadow batch did not mutate family"), Current.Family == Changed.Family);

    FSh3dMaterialBindingDescriptor MissingTexture = Changed;
    MissingTexture.State.TextureAssetId = FString::ChrN(64, TEXT('d'));
    TestFalse(TEXT("uncached texture is rejected from Material State Update"), Store.ApplyStateUpdate(
        2, {MissingTexture}, {CachedTexture}, Error));
    TestTrue(TEXT("failed texture batch leaves prior state"), Store.Find(BindingId, Current));
    TestEqual(TEXT("failed texture batch retained cached reference"), Current.State.TextureAssetId, CachedTexture);
    return true;
}

bool FSh3dDynamicMaterialParametersTest::RunTest(const FString& Parameters)
{
    const FSh3dMaterialShaderFamily Family{
        ESh3dMaterialAlphaMode::Translucent,
        true,
        true};
    UMaterialInterface* Parent = LoadObject<UMaterialInterface>(
        nullptr,
        *Sh3dMaterialRuntime::PrecompiledFamilyAssetPath(Family));
    TestNotNull(TEXT("precompiled translucent two-sided material loads"), Parent);
    if (!Parent)
    {
        return false;
    }
    TArray<FMaterialParameterInfo> TextureParameters;
    TArray<FGuid> TextureParameterIds;
    Parent->GetAllTextureParameterInfo(TextureParameters, TextureParameterIds);
    TArray<FMaterialParameterInfo> ScalarParameters;
    TArray<FGuid> ScalarParameterIds;
    Parent->GetAllScalarParameterInfo(ScalarParameters, ScalarParameterIds);
    for (const FName Name : {
        FName(TEXT("NormalTexture")),
        FName(TEXT("RoughnessTexture")),
        FName(TEXT("MetallicTexture")),
        FName(TEXT("OcclusionTexture")),
        FName(TEXT("EmissiveTexture")),
        FName(TEXT("OpacityTexture")),
        FName(TEXT("HeightTexture"))})
    {
        TestTrue(*FString::Printf(TEXT("precompiled parent exposes %s"), *Name.ToString()),
            TextureParameters.ContainsByPredicate(
                [Name](const FMaterialParameterInfo& Parameter) { return Parameter.Name == Name; }));
        const FName UseName(*FString::Printf(TEXT("Use%s"), *Name.ToString()));
        TestTrue(*FString::Printf(TEXT("precompiled parent exposes %s"), *UseName.ToString()),
            ScalarParameters.ContainsByPredicate(
                [UseName](const FMaterialParameterInfo& Parameter) { return Parameter.Name == UseName; }));
    }
    TestTrue(TEXT("precompiled parent exposes HeightScale"),
        ScalarParameters.ContainsByPredicate(
            [](const FMaterialParameterInfo& Parameter)
            {
                return Parameter.Name == FName(TEXT("HeightScale"));
            }));
    TestTrue(TEXT("precompiled parent exposes MetallicRoughnessPacked"),
        ScalarParameters.ContainsByPredicate(
            [](const FMaterialParameterInfo& Parameter)
            {
                return Parameter.Name == FName(TEXT("MetallicRoughnessPacked"));
            }));
    UMaterialInstanceDynamic* Material = UMaterialInstanceDynamic::Create(
        Parent,
        GetTransientPackage());
    TestNotNull(TEXT("dynamic instance is created from precompiled parent"), Material);
    if (!Material)
    {
        return false;
    }
    FSh3dMaterialState State;
    State.BaseColorLinear = FLinearColor(0.8f, 0.2f, 0.1f, 0.6f);
    State.Roughness = 0.15f;
    State.Specular = 0.65f;
    State.Metallic = 0.35f;
    State.Opacity = 0.6f;
    State.TextureAssetId = FString::ChrN(64, TEXT('c'));
    UTexture2D* CachedTexture = UTexture2D::CreateTransient(1, 1);
    TestNotNull(TEXT("cached texture fixture is available"), CachedTexture);
    Sh3dMaterialRuntime::ApplyState(*Material, State, CachedTexture);

    TestEqual(TEXT("base color parameter"),
        Material->K2_GetVectorParameterValue(TEXT("BaseColor")),
        State.BaseColorLinear);
    TestEqual(TEXT("roughness parameter"),
        Material->K2_GetScalarParameterValue(TEXT("Roughness")),
        State.Roughness);
    TestEqual(TEXT("specular parameter"),
        Material->K2_GetScalarParameterValue(TEXT("Specular")),
        State.Specular);
    TestEqual(TEXT("metallic parameter"),
        Material->K2_GetScalarParameterValue(TEXT("Metallic")),
        State.Metallic);
    TestEqual(TEXT("opacity parameter"),
        Material->K2_GetScalarParameterValue(TEXT("Opacity")),
        State.Opacity);
    TestEqual(TEXT("cached texture reference parameter"),
        Material->K2_GetTextureParameterValue(TEXT("BaseColorTexture")),
        static_cast<UTexture*>(CachedTexture));
    TestEqual(TEXT("texture enabled with cached asset"),
        Material->K2_GetScalarParameterValue(TEXT("UseBaseColorTexture")),
        1.0f);
    return true;
}

bool FSh3dMaterialGeometryUpdateTest::RunTest(const FString& Parameters)
{
    const FString ChairBindingId = FString::ChrN(64, TEXT('a'));
    const FString TableBindingId = FString::ChrN(64, TEXT('b'));
    const FString CachedTexture = FString::ChrN(64, TEXT('c'));
    FSh3dMaterialStateStore Store;
    FString Error;
    TestTrue(TEXT("complete scene registers chair binding"), Store.Register(
        MaterialBinding(*ChairBindingId, TEXT("furniture:chair"),
            ESh3dMaterialAlphaMode::Opaque, false, true),
        Error));
    TestTrue(TEXT("complete scene registers unrelated table binding"), Store.Register(
        MaterialBinding(*TableBindingId, TEXT("furniture:table"),
            ESh3dMaterialAlphaMode::Opaque, false, true),
        Error));

    FSh3dMaterialBindingDescriptor ChangedChair = MaterialBinding(
        *ChairBindingId,
        TEXT("furniture:chair"),
        ESh3dMaterialAlphaMode::Translucent,
        true,
        false,
        *CachedTexture);
    TestTrue(TEXT("geometry path validates family and cached-texture transition"),
        Store.ValidateGeometryUpdate(
            {ChangedChair},
            {CachedTexture},
            Error));
    TestTrue(TEXT("geometry path commits affected binding and deletion"),
        Store.ApplyGeometryUpdate(
            {ChangedChair},
            {CachedTexture},
            {TEXT("furniture:table")},
            Error));

    FSh3dMaterialBindingDescriptor Current;
    TestTrue(TEXT("changed chair binding remains available"), Store.Find(ChairBindingId, Current));
    TestTrue(TEXT("family change is committed only through Geometry Update"),
        Current.Family == ChangedChair.Family);
    TestEqual(TEXT("new texture reference is retained"),
        Current.State.TextureAssetId,
        CachedTexture);
    TestFalse(TEXT("deleted object binding is removed"), Store.Find(TableBindingId, Current));
    return true;
}
#endif
