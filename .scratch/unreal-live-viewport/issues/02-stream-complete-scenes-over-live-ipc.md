# 02: Stream complete scenes over live IPC

**What to build:** Let a user open one complete Home Model in Unreal through an event-driven, versioned local connection, while retaining complete file snapshots for startup and recovery.

**Blocked by:** 01: Establish viewport acceptance seams.

**Status:** resolved

- [x] The host and Unreal negotiate a supported protocol version over a Windows named pipe and report an explicit incompatibility when no version matches.
- [x] A complete scene reaches Unreal through control messages and versioned memory-mapped geometry and texture payloads.
- [x] Large payload references include enough identity, length, and version information for the receiver to reject stale, truncated, or mismatched data before applying it.
- [x] Unreal acknowledges the complete Model Generation only after the scene is usable.
- [x] A complete versioned file snapshot can restore the scene when the live channel is unavailable or the viewer requests recovery.
- [x] Duplicate control messages and reconnects do not create duplicate Scene Objects or partially apply the scene.
- [x] The fake-peer workflow proves live delivery, acknowledgement, unsupported-version failure, and snapshot recovery.

## Answer

The host now negotiates live protocol v1 over a session-scoped Windows named
pipe, sends bounded control envelopes, and publishes geometry and texture bytes
through identity-checked pagefile mappings. Unreal validates every generation,
mapping identifier, format version, declared length, and SHA-256 before building
a detached scene and atomically swapping it after a usable render tick.

Immutable, digest-checked snapshots remain available for startup and recovery.
The bridge treats publication identity as the idempotence key, so duplicate
messages and reconnects re-ack the current scene without rebuilding it. Public
fake-peer workflows cover negotiation, acknowledgement, incompatibility,
reconnects, corruption rejection, and recovery. A freshly packaged UE 5.8
Shipping viewer also completed the real cross-process path and reported
`Live scene 3` with all 23 groups usable.
