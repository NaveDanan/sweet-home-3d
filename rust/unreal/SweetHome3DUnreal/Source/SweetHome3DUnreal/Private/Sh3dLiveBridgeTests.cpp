#include "Sh3dLiveBridge.h"
#include "Sh3dViewportQuality.h"

#if WITH_DEV_AUTOMATION_TESTS
#include "Framework/Application/SlateApplication.h"
#include "HAL/PlatformMisc.h"
#include "Misc/CommandLine.h"
#include "Misc/AutomationTest.h"
#include "Misc/FileHelper.h"
#include "Misc/Parse.h"
#include "Slate/SceneViewport.h"
#include "Widgets/SViewport.h"
#include "Widgets/SWindow.h"

namespace
{
void WriteLe16(TArray<uint8>& Bytes, int32 Offset, uint16 Value)
{
    Bytes[Offset] = Value & 0xff;
    Bytes[Offset + 1] = Value >> 8;
}

void WriteLe32(TArray<uint8>& Bytes, int32 Offset, uint32 Value)
{
    for (int32 Index = 0; Index < 4; ++Index)
    {
        Bytes[Offset + Index] = (Value >> (Index * 8)) & 0xff;
    }
}

void WriteLe64(TArray<uint8>& Bytes, int32 Offset, uint64 Value)
{
    for (int32 Index = 0; Index < 8; ++Index)
    {
        Bytes[Offset + Index] = (Value >> (Index * 8)) & 0xff;
    }
}

TArray<uint8> ValidHeader()
{
    TArray<uint8> Bytes;
    Bytes.SetNumZeroed(Sh3dLiveBridgeProtocol::MappedHeaderSize);
    static constexpr uint8 Magic[] = {'S', 'H', '3', 'D', 'M', 'M', '0', '1'};
    FMemory::Memcpy(Bytes.GetData(), Magic, UE_ARRAY_COUNT(Magic));
    WriteLe16(Bytes, 8, Sh3dLiveBridgeProtocol::MappedHeaderVersion);
    WriteLe16(Bytes, 10, static_cast<uint16>(ESh3dMappedPayloadKind::GeometryBin));
    WriteLe32(Bytes, 12, Sh3dLiveBridgeProtocol::PayloadFormatVersion);
    WriteLe64(Bytes, 16, 0x42);
    for (int32 Index = 0; Index < 16; ++Index)
    {
        Bytes[24 + Index] = Index;
    }
    for (int32 Index = 0; Index < 32; ++Index)
    {
        Bytes[40 + Index] = Index + 1;
        Bytes[72 + Index] = 0xff - Index;
    }
    WriteLe64(Bytes, 104, 4096);
    return Bytes;
}
}

IMPLEMENT_SIMPLE_AUTOMATION_TEST(
    FSh3dMappedHeaderCodecTest,
    "SweetHome3D.LiveViewport.MappedHeader.ValidatesExactIdentity",
    EAutomationTestFlags::EditorContext | EAutomationTestFlags::EngineFilter)

IMPLEMENT_SIMPLE_AUTOMATION_TEST(
    FSh3dSha256CompatibilityTest,
    "SweetHome3D.LiveViewport.Codec.Sha256MatchesRustAndSnapshotBytes",
    EAutomationTestFlags::EditorContext | EAutomationTestFlags::EngineFilter)

IMPLEMENT_SIMPLE_AUTOMATION_TEST(
    FSh3dLiveConnectionTelemetryTest,
    "SweetHome3D.LiveViewport.Connection.TelemetryDistinguishesConnectAndNegotiation",
    EAutomationTestFlags::EditorContext | EAutomationTestFlags::EngineFilter)

IMPLEMENT_SIMPLE_AUTOMATION_TEST(
    FSh3dViewportStateInboxTest,
    "SweetHome3D.LiveViewport.Quality.CoalescesOrderedViewportState",
    EAutomationTestFlags::EditorContext | EAutomationTestFlags::ClientContext
        | EAutomationTestFlags::EngineFilter)

IMPLEMENT_SIMPLE_AUTOMATION_TEST(
    FSh3dViewportResolutionFloorTest,
    "SweetHome3D.LiveViewport.Quality.Preserves720PixelInternalHeight",
    EAutomationTestFlags::EditorContext | EAutomationTestFlags::ClientContext
        | EAutomationTestFlags::EngineFilter)

bool FSh3dViewportResolutionFloorTest::RunTest(const FString& Parameters)
{
    TestTrue(
        TEXT("a short panel uses a fixed internal render target"),
        Sh3dViewportQuality::RequiresFixedInternalViewport(
            FIntPoint(100, 100),
            FIntPoint(720, 720)));
    TestEqual(
        TEXT("a fixed 720-pixel viewport renders at full internal resolution"),
        Sh3dViewportQuality::RequiredScreenPercentage(
            FIntPoint(720, 720),
            false),
        100.0f);

    TSharedRef<SViewport> ViewportWidget = SNew(SViewport);
    TSharedRef<SWindow> Window = SNew(SWindow)
        .ClientSize(FVector2D(100.0, 100.0))
        .SupportsMaximize(false)
        .SupportsMinimize(false)
        [ViewportWidget];
    FSlateApplication::Get().AddWindow(Window, false);
    FSceneViewport SceneViewport(ViewportWidget);
    SceneViewport.SetFixedViewportSize(720, 720);
    TestTrue(TEXT("the engine viewport enters fixed-size rendering"), SceneViewport.HasFixedSize());
    TestEqual(
        TEXT("the engine render target is actually 720 pixels high"),
        SceneViewport.GetSizeXY().Y,
        720);
    FSlateApplication::Get().RequestDestroyWindow(Window);
    return true;
}

bool FSh3dViewportStateInboxTest::RunTest(const FString& Parameters)
{
    FSh3dViewportStateInbox Inbox;
    FSh3dViewportStateUpdate Interactive;
    Interactive.ModelGeneration = 4;
    Interactive.ViewportSequence = 1;
    Interactive.MessageSequence = 10;
    Interactive.ConvergenceGate = 4;
    Interactive.Quality = ESh3dViewportQuality::Interactive;
    Interactive.PhysicalSize = FIntPoint(640, 360);
    Interactive.InternalSize = FIntPoint(1280, 720);
    FString Error;
    TestTrue(TEXT("first viewport state is accepted"), Inbox.Submit(Interactive, Error));

    FSh3dViewportStateUpdate Settled = Interactive;
    Settled.ViewportSequence = 2;
    Settled.MessageSequence = 11;
    Settled.Quality = ESh3dViewportQuality::Settled;
    TestTrue(TEXT("newer viewport state coalesces"), Inbox.Submit(Settled, Error));
    FSh3dViewportStateUpdate Consumed;
    TestTrue(TEXT("newest viewport state is available"), Inbox.ConsumeNewest(Consumed));
    TestEqual(TEXT("superseded state is discarded"), Consumed.ViewportSequence, uint64(2));
    TestEqual(TEXT("settled quality survives coalescing"), Consumed.Quality, ESh3dViewportQuality::Settled);

    TestFalse(TEXT("stale viewport state is rejected"), Inbox.Submit(Interactive, Error));
    FSh3dViewportStateUpdate Conflict = Settled;
    Conflict.Quality = ESh3dViewportQuality::Interactive;
    TestFalse(TEXT("one sequence cannot change state"), Inbox.Submit(Conflict, Error));
    TestTrue(TEXT("an identical retry is idempotent"), Inbox.Submit(Settled, Error));
    TestTrue(TEXT("an identical retry remains consumable"), Inbox.ConsumeNewest(Consumed));
    TestEqual(TEXT("the retried state stays settled"), Consumed.Quality, ESh3dViewportQuality::Settled);
    return true;
}

bool FSh3dLiveConnectionTelemetryTest::RunTest(const FString& Parameters)
{
    FSh3dLiveConnectionTelemetry Telemetry;
    TestEqual(TEXT("new telemetry is stopped"),
        Telemetry.Snapshot().State,
        ESh3dLiveConnectionState::Stopped);
    Telemetry.RecordConnecting();
    Telemetry.RecordConnectFailure(2);
    FSh3dLiveConnectionSnapshot Snapshot = Telemetry.Snapshot();
    TestEqual(TEXT("failed open remains in connecting state"),
        Snapshot.State,
        ESh3dLiveConnectionState::Connecting);
    TestEqual(TEXT("failed open keeps the exact Win32 code"), Snapshot.LastWin32Error, uint32(2));
    TestEqual(TEXT("connect attempts are counted"), Snapshot.ConnectAttempts, uint64(1));
    Telemetry.RecordConnecting();
    Telemetry.RecordConnected();
    Snapshot = Telemetry.Snapshot();
    TestEqual(TEXT("an open pipe is distinct from negotiation"),
        Snapshot.State,
        ESh3dLiveConnectionState::Connected);
    TestEqual(TEXT("successful pipe opens are counted"), Snapshot.ConnectedCount, uint64(1));
    Telemetry.RecordEnvelope();
    Telemetry.RecordNegotiated();
    Snapshot = Telemetry.Snapshot();
    TestEqual(TEXT("host Hello advances telemetry to negotiated"),
        Snapshot.State,
        ESh3dLiveConnectionState::Negotiated);
    TestEqual(TEXT("received control envelopes are counted"), Snapshot.EnvelopeCount, uint64(1));
    TestEqual(TEXT("last failure remains available after reconnect"), Snapshot.LastWin32Error, uint32(2));
    return true;
}

bool FSh3dSha256CompatibilityTest::RunTest(const FString& Parameters)
{
    static constexpr ANSICHAR Abc[] = "abc";
    FString Digest;
    TestTrue(TEXT("the platform SHA-256 implementation hashes bytes"),
        Sh3dLiveBridgeProtocol::ComputeSha256(
            MakeArrayView(reinterpret_cast<const uint8*>(Abc), 3),
            Digest));
    TestEqual(TEXT("the shared Rust/C++ abc vector matches"),
        Digest,
        FString(TEXT("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad")));
    TestTrue(TEXT("empty payload bytes hash safely"),
        Sh3dLiveBridgeProtocol::ComputeSha256(TConstArrayView<uint8>(), Digest));
    TestEqual(TEXT("the standard empty SHA-256 vector matches"),
        Digest,
        FString(TEXT("e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855")));

    FString FixturePath;
    FString ExpectedFixtureDigest;
    if (FParse::Value(FCommandLine::Get(), TEXT("Sh3dHashFixture="), FixturePath)
        && FParse::Value(
            FCommandLine::Get(),
            TEXT("Sh3dHashExpected="),
            ExpectedFixtureDigest))
    {
        TArray<uint8> FixtureBytes;
        TestTrue(TEXT("the exact Rust snapshot fixture is readable"),
            FFileHelper::LoadFileToArray(FixtureBytes, *FixturePath));
        if (FixtureBytes.Num() > 0)
        {
            TestTrue(TEXT("the exact Rust snapshot bytes hash successfully"),
                Sh3dLiveBridgeProtocol::ComputeSha256(FixtureBytes, Digest));
            TestEqual(TEXT("the exact Rust snapshot digest matches its reference"),
                Digest,
                ExpectedFixtureDigest);
        }
    }
    return true;
}

bool FSh3dMappedHeaderCodecTest::RunTest(const FString& Parameters)
{
    const TArray<uint8> Bytes = ValidHeader();
    FSh3dMappedPayloadHeader Header;
    FString Error;
    TestTrue(TEXT("valid header parses"), Sh3dLiveBridgeProtocol::ParseMappedHeader(Bytes, Header, Error));
    TestEqual(TEXT("header version"), Header.HeaderVersion, uint16(1));
    TestEqual(TEXT("kind"), Header.Kind, ESh3dMappedPayloadKind::GeometryBin);
    TestEqual(TEXT("format"), Header.PayloadFormatVersion, uint32(1));
    TestEqual(TEXT("generation"), Header.ModelGeneration, uint64(0x42));
    TestEqual(TEXT("mapping id"), Header.MappingId, TEXT("000102030405060708090a0b0c0d0e0f"));
    TestTrue(
        TEXT("exact reference validates"),
        Sh3dLiveBridgeProtocol::ValidateMappedHeader(
            Header,
            ESh3dMappedPayloadKind::GeometryBin,
            Sh3dLiveBridgeProtocol::PayloadFormatVersion,
            0x42,
            Header.MappingId,
            Header.PublicationSha256,
            Header.PayloadSha256,
            4096,
            Error));
    TestFalse(
        TEXT("wrong generation is rejected"),
        Sh3dLiveBridgeProtocol::ValidateMappedHeader(
            Header,
            ESh3dMappedPayloadKind::GeometryBin,
            Sh3dLiveBridgeProtocol::PayloadFormatVersion,
            0x43,
            Header.MappingId,
            Header.PublicationSha256,
            Header.PayloadSha256,
            4096,
            Error));
    return true;
}

IMPLEMENT_SIMPLE_AUTOMATION_TEST(
    FSh3dMappedHeaderRejectsMalformedTest,
    "SweetHome3D.LiveViewport.MappedHeader.RejectsMalformedBytes",
    EAutomationTestFlags::EditorContext | EAutomationTestFlags::EngineFilter)

bool FSh3dMappedHeaderRejectsMalformedTest::RunTest(const FString& Parameters)
{
    FString Error;
    FSh3dMappedPayloadHeader Header;
    TArray<uint8> Truncated;
    Truncated.SetNumZeroed(127);
    TestFalse(TEXT("truncation"), Sh3dLiveBridgeProtocol::ParseMappedHeader(Truncated, Header, Error));

    TArray<uint8> BadMagic = ValidHeader();
    BadMagic[0] ^= 0xff;
    TestFalse(TEXT("magic"), Sh3dLiveBridgeProtocol::ParseMappedHeader(BadMagic, Header, Error));

    TArray<uint8> Reserved = ValidHeader();
    Reserved[127] = 1;
    TestFalse(TEXT("reserved bytes"), Sh3dLiveBridgeProtocol::ParseMappedHeader(Reserved, Header, Error));

    uint64 Value = 0;
    TestTrue(TEXT("fixed lowercase hex"), Sh3dLiveBridgeProtocol::ParseFixedHex64(TEXT("0123456789abcdef"), Value));
    TestFalse(TEXT("uppercase is rejected"), Sh3dLiveBridgeProtocol::ParseFixedHex64(TEXT("0123456789ABCDEF"), Value));
    TestFalse(TEXT("wrong width is rejected"), Sh3dLiveBridgeProtocol::ParseFixedHex64(TEXT("1"), Value));
    return true;
}
#endif
