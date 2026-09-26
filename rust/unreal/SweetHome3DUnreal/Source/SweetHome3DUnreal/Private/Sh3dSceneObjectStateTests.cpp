#include "Sh3dLiveBridge.h"

#if WITH_DEV_AUTOMATION_TESTS
#include "Misc/AutomationTest.h"

namespace
{
FSh3dSceneObjectDescriptor FurnitureAt(const FVector& Translation, const FQuat& Rotation)
{
    FSh3dSceneObjectDescriptor Object;
    Object.SceneObjectId = TEXT("furniture:chair-7");
    Object.VisualAssetId = TEXT("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
    Object.Transform.TranslationCm = Translation;
    Object.Transform.Rotation = Rotation;
    Object.Transform.Scale = FVector::OneVector;
    Object.bVisible = true;
    return Object;
}

FSh3dSceneObjectDescriptor Furniture(
    const TCHAR* SceneObjectId,
    const TCHAR* VisualAssetId,
    bool bVisible = true)
{
    FSh3dSceneObjectDescriptor Object = FurnitureAt(FVector::ZeroVector, FQuat::Identity);
    Object.SceneObjectId = SceneObjectId;
    Object.VisualAssetId = VisualAssetId;
    Object.bVisible = bVisible;
    return Object;
}
}

IMPLEMENT_SIMPLE_AUTOMATION_TEST(
    FSh3dSceneObjectTransformKeepsGeometryTest,
    "SweetHome3D.LiveViewport.SceneObject.TransformKeepsGeometryResources",
    EAutomationTestFlags::EditorContext | EAutomationTestFlags::EngineFilter)

bool FSh3dSceneObjectTransformKeepsGeometryTest::RunTest(const FString& Parameters)
{
    FSh3dSceneObjectStateStore Store;
    FString Error;
    const FString Revision = TEXT("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb");
    TestTrue(
        TEXT("local furniture registers once"),
        Store.Register(FurnitureAt(FVector::ZeroVector, FQuat::Identity), Revision, 1, 1, 1, Error));

    const FQuat QuarterTurn(FVector::UpVector, UE_PI * 0.5);
    TestTrue(
        TEXT("newer absolute transform applies"),
        Store.ApplyStateUpdate(2, FurnitureAt(FVector(125.0, -40.0, 12.0), QuarterTurn), Error));

    FSh3dSceneObjectRuntimeState State;
    TestTrue(TEXT("furniture remains registered"), Store.Find(TEXT("furniture:chair-7"), State));
    TestEqual(TEXT("Visual Asset identity retained"), State.SceneObject.VisualAssetId,
        TEXT("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"));
    TestEqual(TEXT("geometry revision retained"), State.GeometryRevision, Revision);
    TestEqual(TEXT("static mesh resource built once"), State.StaticMeshResourceBuilds, uint64(1));
    TestEqual(TEXT("material resource built once"), State.MaterialResourceBuilds, uint64(1));
    TestEqual(TEXT("ray tracing geometry built once"), State.RayTracingGeometryBuilds, uint64(1));
    TestTrue(TEXT("translation changed"), State.SceneObject.Transform.TranslationCm.Equals(FVector(125.0, -40.0, 12.0)));
    TestTrue(TEXT("rotation changed"), State.SceneObject.Transform.Rotation.Equals(QuarterTurn));

    FSh3dSceneObjectDescriptor WrongAsset = FurnitureAt(FVector(200.0, 0.0, 0.0), FQuat::Identity);
    WrongAsset.VisualAssetId = TEXT("cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc");
    TestFalse(TEXT("State Update cannot replace geometry"), Store.ApplyStateUpdate(3, WrongAsset, Error));
    TestFalse(TEXT("stale State Update is rejected"), Store.ApplyStateUpdate(1, FurnitureAt(FVector::ZeroVector, FQuat::Identity), Error));
    return true;
}

IMPLEMENT_SIMPLE_AUTOMATION_TEST(
    FSh3dSceneObjectBatchCommitsHierarchyAndInteractionTest,
    "SweetHome3D.LiveViewport.SceneObject.BatchCommitsHierarchyAndInteractionAtomically",
    EAutomationTestFlags::EditorContext | EAutomationTestFlags::EngineFilter)

bool FSh3dSceneObjectBatchCommitsHierarchyAndInteractionTest::RunTest(const FString& Parameters)
{
    const FString AssetA = TEXT("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
    const FString AssetB = TEXT("cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc");
    const FString Revision = TEXT("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb");
    FSh3dSceneObjectStateStore Store;
    FString Error;
    TestTrue(TEXT("chair registers"), Store.Register(Furniture(TEXT("chair"), *AssetA), Revision, 1, 3, 1, Error));
    TestTrue(TEXT("door registers"), Store.Register(Furniture(TEXT("door"), *AssetB), Revision, 1, 3, 1, Error));
    TestTrue(TEXT("lamp registers"), Store.Register(Furniture(TEXT("lamp"), *AssetA), Revision, 1, 3, 1, Error));

    FSh3dSceneObjectGroupDescriptor RoomSet;
    RoomSet.SceneObjectId = TEXT("group:room-set");
    RoomSet.ChildSceneObjectIds = {TEXT("group:chairs"), TEXT("door")};
    RoomSet.bVisible = true;
    FSh3dSceneObjectGroupDescriptor Chairs;
    Chairs.SceneObjectId = TEXT("group:chairs");
    Chairs.ParentSceneObjectId = TEXT("group:room-set");
    Chairs.ChildSceneObjectIds = {TEXT("chair")};
    Chairs.bVisible = true;
    TestTrue(TEXT("nested furniture hierarchy registers"), Store.ConfigureHierarchy({RoomSet, Chairs}, Error));

    FSh3dSceneInteractionState SelectedGroup;
    SelectedGroup.HoveredSceneObjectId = TEXT("chair");
    SelectedGroup.SelectedSceneObjectIds = {TEXT("group:room-set")};
    SelectedGroup.HighlightedSceneObjectIds = {TEXT("chair"), TEXT("door")};
    FSh3dSceneObjectDescriptor HiddenLamp = Furniture(TEXT("lamp"), *AssetA, false);
    HiddenLamp.Transform.TranslationCm = FVector(50.0, 25.0, 0.0);
    TestTrue(
        TEXT("visibility and nested selection commit as one batch"),
        Store.ApplyStateBatch(2, {HiddenLamp}, {}, SelectedGroup, Error));

    FSh3dSceneObjectRuntimeState ChairState;
    FSh3dSceneObjectRuntimeState DoorState;
    FSh3dSceneObjectRuntimeState LampState;
    TestTrue(TEXT("chair remains registered"), Store.Find(TEXT("chair"), ChairState));
    TestTrue(TEXT("door remains registered"), Store.Find(TEXT("door"), DoorState));
    TestTrue(TEXT("lamp remains registered"), Store.Find(TEXT("lamp"), LampState));
    TestFalse(TEXT("visibility changes without removing the Scene Object"), LampState.SceneObject.bVisible);
    TestTrue(TEXT("selected descendant suppresses hover"), ChairState.bSelected && !ChairState.bHovered);
    TestTrue(TEXT("second nested descendant is selected"), DoorState.bSelected && !DoorState.bHovered);
    TestEqual(TEXT("static mesh count unchanged"), ChairState.StaticMeshResourceBuilds, uint64(1));
    TestEqual(TEXT("material count unchanged"), ChairState.MaterialResourceBuilds, uint64(3));
    TestEqual(TEXT("ray tracing count unchanged"), ChairState.RayTracingGeometryBuilds, uint64(1));

    FSh3dSceneInteractionState HoverOnly;
    HoverOnly.HoveredSceneObjectId = TEXT("door");
    TestTrue(
        TEXT("interaction-only batch needs no changed Scene Objects"),
        Store.ApplyStateBatch(3, {}, {}, HoverOnly, Error));
    TestTrue(TEXT("door remains registered after hover"), Store.Find(TEXT("door"), DoorState));
    TestTrue(TEXT("hover replaces selection state"), DoorState.bHovered && !DoorState.bSelected);

    FSh3dSceneInteractionState NoInteraction;
    FSh3dSceneObjectDescriptor HiddenChair = Furniture(TEXT("chair"), *AssetA, false);
    FSh3dSceneObjectGroupDescriptor HiddenChairs = Chairs;
    HiddenChairs.bVisible = false;
    TestTrue(
        TEXT("group diagnostics and effective leaf visibility commit together"),
        Store.ApplyStateBatch(4, {HiddenChair}, {HiddenChairs}, NoInteraction, Error));
    FSh3dSceneObjectGroupDescriptor ChairsState;
    TestTrue(TEXT("nested group remains registered"), Store.FindGroup(TEXT("group:chairs"), ChairsState));
    TestFalse(TEXT("group visibility state changed"), ChairsState.bVisible);
    TestTrue(TEXT("chair remains registered after hide"), Store.Find(TEXT("chair"), ChairState));
    TestFalse(TEXT("leaf visibility is the render gate"), ChairState.SceneObject.bVisible);

    FSh3dSceneObjectDescriptor MovedDoor = Furniture(TEXT("door"), *AssetB);
    MovedDoor.Transform.TranslationCm = FVector(100.0, 0.0, 0.0);
    const FSh3dSceneObjectDescriptor Unknown = Furniture(TEXT("missing"), *AssetA);
    TestFalse(
        TEXT("one unknown object rejects the whole batch"),
        Store.ApplyStateBatch(5, {MovedDoor, Unknown}, {}, NoInteraction, Error));
    TestTrue(TEXT("valid member was not partially committed"), Store.Find(TEXT("door"), DoorState));
    TestTrue(TEXT("door transform remains unchanged"), DoorState.SceneObject.Transform.TranslationCm.IsZero());
    TestFalse(TEXT("interaction remains unchanged after rejected batch"), DoorState.bHovered);
    TArray<FSh3dSceneObjectGroupDescriptor> EmptyGroups;
    TestTrue(TEXT("ungrouping replaces hierarchy without recreating leaves"),
        Store.ApplyStateBatch(5, {}, {}, NoInteraction, Error, &EmptyGroups));
    TestFalse(TEXT("removed group is absent"), Store.FindGroup(TEXT("group:chairs"), ChairsState));
    TArray<FSh3dSceneObjectGroupDescriptor> RestoredGroups = {RoomSet, Chairs};
    TestTrue(TEXT("undo restores nested groups"),
        Store.ApplyStateBatch(6, {}, {}, NoInteraction, Error, &RestoredGroups));
    TestTrue(TEXT("nested group was restored"), Store.FindGroup(TEXT("group:chairs"), ChairsState));
    TestTrue(TEXT("leaf survives grouping changes"), Store.Find(TEXT("chair"), ChairState));
    TestEqual(TEXT("grouping retains static mesh resources"), ChairState.StaticMeshResourceBuilds, uint64(1));
    TestEqual(TEXT("grouping retains ray tracing resources"), ChairState.RayTracingGeometryBuilds, uint64(1));
    RestoredGroups[0].ChildSceneObjectIds.Add(TEXT("missing"));
    TestFalse(TEXT("invalid replacement is rejected atomically"),
        Store.ApplyStateBatch(7, {MovedDoor}, {}, NoInteraction, Error, &RestoredGroups));
    TestTrue(TEXT("old hierarchy survives rejection"), Store.FindGroup(TEXT("group:chairs"), ChairsState));
    TestTrue(TEXT("old transform survives hierarchy rejection"), Store.Find(TEXT("door"), DoorState));
    TestTrue(TEXT("rejected replacement did not move door"), DoorState.SceneObject.Transform.TranslationCm.IsZero());
    return true;
}
#endif
