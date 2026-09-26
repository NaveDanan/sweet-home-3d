#include "Sh3dLiveBridge.h"

#if WITH_DEV_AUTOMATION_TESTS
#include "Misc/AutomationTest.h"

namespace
{
FSh3dCameraStateUpdate CameraSample(uint64 Sequence, double X)
{
    FSh3dCameraStateUpdate Update;
    Update.ModelGeneration = 5;
    Update.CameraSequence = Sequence;
    Update.MessageSequence = Sequence + 100;
    Update.CameraKind = TEXT("top");
    Update.PositionCm = FVector(X, 20.0, 30.0);
    Update.Forward = FVector(0.0, 1.0, 0.0);
    Update.Up = FVector::UpVector;
    Update.HorizontalFieldOfViewDegrees = 63.0f;
    Update.TimeEpochMillis = 1770000000000 + static_cast<int64>(Sequence);
    FSh3dCameraSunState Sun;
    Sun.Direction = FVector(0.2, 0.1, 0.97).GetSafeNormal();
    Sun.ColorLinear = FLinearColor(1.0f, 0.8f, 0.6f);
    Sun.bDaylight = true;
    Update.Sun = Sun;
    return Update;
}
}

IMPLEMENT_SIMPLE_AUTOMATION_TEST(
    FSh3dCameraInboxOrderingTest,
    "SweetHome3D.LiveViewport.Camera.NewestAuthoritativeSampleWins",
    EAutomationTestFlags::EditorContext | EAutomationTestFlags::EngineFilter)

bool FSh3dCameraInboxOrderingTest::RunTest(const FString& Parameters)
{
    FSh3dCameraStateInbox Inbox;
    FString Error;
    TestTrue(TEXT("sequence 10 accepted"), Inbox.Submit(CameraSample(10, 10.0), Error));
    TestTrue(TEXT("sequence 12 supersedes pending 10"), Inbox.Submit(CameraSample(12, 12.0), Error));
    TestFalse(TEXT("stale sequence 11 rejected"), Inbox.Submit(CameraSample(11, 11.0), Error));

    FSh3dCameraStateUpdate Newest;
    TestTrue(TEXT("newest pending sample consumed"), Inbox.ConsumeNewest(Newest));
    TestEqual(TEXT("sequence 12 displayed"), Newest.CameraSequence, uint64(12));
    TestEqual(TEXT("sequence 12 pose displayed"), Newest.PositionCm.X, 12.0);
    TestEqual(TEXT("sequence 12 time displayed"), Newest.TimeEpochMillis, int64(1770000000012));
    TestTrue(TEXT("sequence 12 sun displayed"), Newest.Sun.IsSet() && Newest.Sun->bDaylight);
    TestFalse(TEXT("coalesced inbox is empty after consume"), Inbox.ConsumeNewest(Newest));

    TestTrue(TEXT("identical sequence 12 is idempotent"), Inbox.Submit(CameraSample(12, 12.0), Error));
    TestFalse(TEXT("same identity with different data rejected"), Inbox.Submit(CameraSample(12, 99.0), Error));
    FSh3dCameraStateUpdate OlderModel = CameraSample(13, 13.0);
    OlderModel.ModelGeneration = 4;
    TestFalse(TEXT("new camera sample from an older model is rejected"), Inbox.Submit(OlderModel, Error));
    TestFalse(TEXT("idempotent replay does not schedule another display"), Inbox.ConsumeNewest(Newest));
    return true;
}

IMPLEMENT_SIMPLE_AUTOMATION_TEST(
    FSh3dCameraAuthorityPolicyTest,
    "SweetHome3D.LiveViewport.Camera.EmbeddedModeNeverPublishesFeedback",
    EAutomationTestFlags::EditorContext | EAutomationTestFlags::EngineFilter)

bool FSh3dCameraAuthorityPolicyTest::RunTest(const FString& Parameters)
{
    TestFalse(
        TEXT("embedded host authority suppresses feedback"),
        Sh3dCameraAuthority::MayPublishFeedback(ESh3dCameraFeedbackMode::EmbeddedHostAuthoritative));
    TestTrue(
        TEXT("standalone diagnostic mode permits feedback"),
        Sh3dCameraAuthority::MayPublishFeedback(ESh3dCameraFeedbackMode::StandaloneDiagnostic));
    return true;
}
#endif
