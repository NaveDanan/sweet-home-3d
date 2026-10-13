#include "Sh3dLiveBridge.h"

#if WITH_DEV_AUTOMATION_TESTS
#include "Misc/AutomationTest.h"
#include <limits>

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

FString CameraEnvelope(const FString& SessionId, const FString& ProjectionField)
{
    return FString::Printf(TEXT(R"JSON({
        "envelope_version":%u,"protocol_version":%u,"session_id":"%s",
        "model_generation":"0000000000000005","message_sequence":"0000000000000001",
        "message":{"kind":"camera_state_update","payload":{
          "camera_sequence":"0000000000000001","camera_kind":"observer",
          "position_cm":[400,1145,160],"forward":[0,1,0],"up":[0,0,1],
          "horizontal_field_of_view_degrees":72,"time_epoch_millis":1782055800000,
          "sun":null%s
        }}})JSON"),
        Sh3dLiveBridgeProtocol::EnvelopeVersion, Sh3dLiveBridgeProtocol::LiveProtocolVersion,
        *SessionId, *ProjectionField);
}
}

IMPLEMENT_SIMPLE_AUTOMATION_TEST(
    FSh3dCameraProjectionProtocolTest,
    "SweetHome3D.LiveViewport.Camera.ProjectionOffsetDecodesOptionalAndRejectsInvalidClipUnits",
    EAutomationTestFlags::EditorContext | EAutomationTestFlags::EngineFilter)

bool FSh3dCameraProjectionProtocolTest::RunTest(const FString& Parameters)
{
    const FString SessionId = FString::ChrN(32, TEXT('1'));
    auto Decode = [&](const FString& ProjectionField, FSh3dCameraStateUpdate& OutUpdate)
    {
        FSh3dLiveBridge Bridge(TEXT(""), SessionId, TEXT(""));
        Bridge.bNegotiated = true;
        Bridge.ProcessEnvelope(CameraEnvelope(SessionId, ProjectionField));
        return Bridge.DequeueCameraState(OutUpdate);
    };
    FSh3dCameraStateUpdate Update;
    TestTrue(TEXT("legacy camera without projection offset decodes"), Decode(TEXT(""), Update));
    TestEqual(TEXT("omitted camera shift defaults to zero"), Update.ProjectionOffset, FVector2D::ZeroVector);
    TestTrue(TEXT("explicit zero projection offset decodes"),
        Decode(TEXT(",\"projection_offset\":[0,0]"), Update));
    TestEqual(TEXT("explicit zero camera shift stays zero"), Update.ProjectionOffset, FVector2D::ZeroVector);
    TestTrue(TEXT("signed clip-unit projection offset decodes"),
        Decode(TEXT(",\"projection_offset\":[0.25,-0.5]"), Update));
    TestEqual(TEXT("authored camera shift survives the actual control envelope"),
        Update.ProjectionOffset, FVector2D(0.25, -0.5));
    for (const TCHAR* Invalid : {TEXT("null"), TEXT("[]"), TEXT("[1]"), TEXT("[1,2,3]"),
            TEXT("\"0.2\""), TEXT("[1,\"0.2\"]"), TEXT("[1e40,0]")})
    {
        TestFalse(*FString::Printf(TEXT("invalid camera shift %s is rejected before rendering"), Invalid),
            Decode(FString::Printf(TEXT(",\"projection_offset\":%s"), Invalid), Update));
    }
    return true;
}

IMPLEMENT_SIMPLE_AUTOMATION_TEST(
    FSh3dCameraProjectionInboxTest,
    "SweetHome3D.LiveViewport.Camera.ProjectionOffsetParticipatesInIdentityAndFiniteValidation",
    EAutomationTestFlags::EditorContext | EAutomationTestFlags::EngineFilter)

bool FSh3dCameraProjectionInboxTest::RunTest(const FString& Parameters)
{
    FSh3dCameraStateInbox Inbox;
    FString Error;
    FSh3dCameraStateUpdate Shifted = CameraSample(10, 10.0);
    Shifted.ProjectionOffset = FVector2D(0.25, -0.5);
    TestTrue(TEXT("finite shifted camera accepted"), Inbox.Submit(Shifted, Error));
    FSh3dCameraStateUpdate Newest;
    TestTrue(TEXT("shifted camera consumed"), Inbox.ConsumeNewest(Newest));
    TestEqual(TEXT("consumed shift matches authoritative sample"), Newest.ProjectionOffset, Shifted.ProjectionOffset);
    TestTrue(TEXT("identical shifted camera replay is idempotent"), Inbox.Submit(Shifted, Error));
    FSh3dCameraStateUpdate Conflicting = Shifted;
    Conflicting.ProjectionOffset.X = 0.26;
    TestFalse(TEXT("changing only projection offset within the same sequence is rejected"),
        Inbox.Submit(Conflicting, Error));
    TestFalse(TEXT("idempotent replay and conflict do not schedule another view"), Inbox.ConsumeNewest(Newest));

    FSh3dCameraStateUpdate Centered = CameraSample(11, 11.0);
    TestEqual(TEXT("new camera defaults to centered projection"), Centered.ProjectionOffset, FVector2D::ZeroVector);
    TestTrue(TEXT("newer centered camera removes the old shift"), Inbox.Submit(Centered, Error));
    for (double Invalid : {std::numeric_limits<double>::infinity(),
            std::numeric_limits<double>::quiet_NaN(), 1.0e40})
    {
        FSh3dCameraStateUpdate InvalidUpdate = CameraSample(12, 12.0);
        InvalidUpdate.ProjectionOffset = FVector2D(Invalid, 0.0);
        TestFalse(TEXT("nonfinite or float-overflow shift is rejected atomically"),
            Inbox.Submit(InvalidUpdate, Error));
    }
    TestEqual(TEXT("rejected camera shifts do not advance sequence"), Inbox.GetLatestAcceptedSequence(), uint64(11));
    TestTrue(TEXT("valid pending centered camera survives rejected shifts"), Inbox.ConsumeNewest(Newest));
    TestEqual(TEXT("valid pending camera remains sequence 11"), Newest.CameraSequence, uint64(11));
    TestEqual(TEXT("valid pending camera retains zero shift"), Newest.ProjectionOffset, FVector2D::ZeroVector);
    return true;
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
