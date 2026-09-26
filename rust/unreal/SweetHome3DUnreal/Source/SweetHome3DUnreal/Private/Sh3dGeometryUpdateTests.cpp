#include "Sh3dLiveBridge.h"

#if WITH_DEV_AUTOMATION_TESTS
#include "Misc/AutomationTest.h"

namespace
{
FSh3dSceneObjectDescriptor ArchitectureObject(
    const TCHAR* SceneObjectId,
    const TCHAR* VisualAssetId)
{
    FSh3dSceneObjectDescriptor Object;
    Object.SceneObjectId = SceneObjectId;
    Object.VisualAssetId = VisualAssetId;
    Object.Transform = FSh3dSceneObjectTransform();
    Object.bVisible = true;
    return Object;
}

FSh3dSceneObjectGeometryReplacement Replacement(
    const FSh3dSceneObjectDescriptor& Object,
    const TCHAR* Revision)
{
    FSh3dSceneObjectGeometryReplacement Result;
    Result.SceneObject = Object;
    Result.GeometryRevision = Revision;
    Result.StaticMeshResourceBuilds = 1;
    Result.MaterialResourceBuilds = 2;
    Result.RayTracingGeometryBuilds = 1;
    return Result;
}
}

IMPLEMENT_SIMPLE_AUTOMATION_TEST(
    FSh3dGeometryUpdateSwapsOnlyAffectedArchitectureTest,
    "SweetHome3D.LiveViewport.GeometryUpdate.SwapsOnlyAffectedArchitectureAtomically",
    EAutomationTestFlags::EditorContext | EAutomationTestFlags::EngineFilter)

IMPLEMENT_SIMPLE_AUTOMATION_TEST(
    FSh3dGeometryUpdateSequenceRestartsAfterFullSceneTest,
    "SweetHome3D.LiveViewport.GeometryUpdate.SequenceRestartsAfterFullScene",
    EAutomationTestFlags::EditorContext | EAutomationTestFlags::EngineFilter)

bool FSh3dGeometryUpdateSwapsOnlyAffectedArchitectureTest::RunTest(const FString& Parameters)
{
    const FString AssetA = FString::ChrN(64, TEXT('a'));
    const FString AssetB = FString::ChrN(64, TEXT('b'));
    const FString AssetC = FString::ChrN(64, TEXT('c'));
    const FString AssetD = FString::ChrN(64, TEXT('d'));
    const FString RevisionA = FString::ChrN(64, TEXT('1'));
    const FString RevisionB = FString::ChrN(64, TEXT('2'));
    const FString RevisionC = FString::ChrN(64, TEXT('3'));
    const FString RevisionD = FString::ChrN(64, TEXT('4'));
    FSh3dSceneObjectStateStore Store;
    FString Error;
    TestTrue(TEXT("wall registers"), Store.Register(
        ArchitectureObject(TEXT("architecture:wall:west"), *AssetA), RevisionA, 1, 2, 1, Error));
    TestTrue(TEXT("room registers"), Store.Register(
        ArchitectureObject(TEXT("architecture:room:kitchen"), *AssetB), RevisionB, 1, 2, 1, Error));
    TestTrue(TEXT("furniture registers"), Store.Register(
        ArchitectureObject(TEXT("furniture:chair"), *AssetC), RevisionC, 1, 2, 1, Error));

    const FSh3dSceneObjectDescriptor RebuiltWall = ArchitectureObject(
        TEXT("architecture:wall:west"),
        *AssetD);
    TestTrue(
        TEXT("wall replacement and room deletion commit together"),
        Store.ApplyGeometryUpdate(
            1,
            {Replacement(RebuiltWall, *RevisionD)},
            {TEXT("architecture:room:kitchen")},
            Error));

    FSh3dSceneObjectRuntimeState State;
    TestTrue(TEXT("wall identity remains registered"), Store.Find(TEXT("architecture:wall:west"), State));
    TestEqual(TEXT("wall now references replacement asset"), State.SceneObject.VisualAssetId, AssetD);
    TestEqual(TEXT("wall geometry revision advanced"), State.GeometryRevision, RevisionD);
    TestFalse(TEXT("deleted room identity is absent"), Store.Find(TEXT("architecture:room:kitchen"), State));
    TestTrue(TEXT("unrelated furniture remains registered"), Store.Find(TEXT("furniture:chair"), State));
    TestEqual(TEXT("furniture asset identity retained"), State.SceneObject.VisualAssetId, AssetC);
    TestEqual(TEXT("furniture static mesh build count retained"), State.StaticMeshResourceBuilds, uint64(1));
    TestEqual(TEXT("furniture material build count retained"), State.MaterialResourceBuilds, uint64(2));
    TestEqual(TEXT("furniture RT build count retained"), State.RayTracingGeometryBuilds, uint64(1));

    const FSh3dSceneObjectDescriptor ReplacementChair = ArchitectureObject(
        TEXT("furniture:chair"),
        *AssetA);
    TestFalse(
        TEXT("one unknown deletion rejects every prepared replacement"),
        Store.ApplyGeometryUpdate(
            2,
            {Replacement(ReplacementChair, *RevisionA)},
            {TEXT("architecture:room:missing")},
            Error));
    TestTrue(TEXT("furniture remains after rejected transaction"), Store.Find(TEXT("furniture:chair"), State));
    TestEqual(TEXT("rejected replacement did not change asset"), State.SceneObject.VisualAssetId, AssetC);
    FSh3dSceneObjectGroupDescriptor Group;
    Group.SceneObjectId = TEXT("group");
    Group.ChildSceneObjectIds = {TEXT("furniture:chair")};
    TestTrue(TEXT("group is configured"), Store.ConfigureHierarchy({Group}, Error));
    TArray<FSh3dSceneObjectGroupDescriptor> NoGroups;
    FSh3dSceneInteractionState NoInteraction;
    TestTrue(TEXT("deleting a group and updating its wall is atomic"), Store.ApplyGeometryUpdate(
        2, {Replacement(RebuiltWall, *RevisionD)}, {TEXT("furniture:chair")}, Error, &NoGroups, &NoInteraction));
    TestFalse(TEXT("deleted group leaf is absent"), Store.Find(TEXT("furniture:chair"), State));
    FSh3dSceneObjectGroupDescriptor FoundGroup;
    TestFalse(TEXT("deleted hierarchy is absent"), Store.FindGroup(TEXT("group"), FoundGroup));
    TArray<FSh3dSceneObjectGroupDescriptor> RestoredGroups = {Group};
    TestTrue(TEXT("paste restores leaf and hierarchy together"), Store.ApplyGeometryUpdate(
        3, {Replacement(ReplacementChair, *RevisionA)}, {}, Error, &RestoredGroups, &NoInteraction));
    TestTrue(TEXT("restored group exists"), Store.FindGroup(TEXT("group"), FoundGroup));
    TestTrue(TEXT("restored leaf exists"), Store.Find(TEXT("furniture:chair"), State));
    return true;
}

bool FSh3dGeometryUpdateSequenceRestartsAfterFullSceneTest::RunTest(const FString& Parameters)
{
    const FString OldAsset = FString::ChrN(64, TEXT('a'));
    const FString NewAsset = FString::ChrN(64, TEXT('b'));
    const FString OldRevision = FString::ChrN(64, TEXT('1'));
    const FString NewRevision = FString::ChrN(64, TEXT('2'));
    FSh3dSceneObjectStateStore Store;
    FString Error;
    const FSh3dSceneObjectDescriptor Wall = ArchitectureObject(
        TEXT("architecture:wall:west"),
        *OldAsset);
    TestTrue(TEXT("first complete scene registers wall"), Store.Register(
        Wall, OldRevision, 1, 1, 1, Error));
    TestTrue(TEXT("first publication accepts Geometry Update sequence one"), Store.ApplyGeometryUpdate(
        1,
        {Replacement(ArchitectureObject(TEXT("architecture:wall:west"), *NewAsset), *NewRevision)},
        {},
        Error));

    // ApplyLiveScene calls Reset only at the atomic complete-scene commit.
    Store.Reset();
    TestTrue(TEXT("replacement complete scene registers wall"), Store.Register(
        Wall, OldRevision, 1, 1, 1, Error));
    TestTrue(TEXT("replacement complete scene accepts restarted sequence one"), Store.ApplyGeometryUpdate(
        1,
        {Replacement(ArchitectureObject(TEXT("architecture:wall:west"), *NewAsset), *NewRevision)},
        {},
        Error));
    return true;
}
#endif
