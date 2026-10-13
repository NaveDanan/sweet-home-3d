// Prototype inputs are actual Instance->World vector transforms, including
// scale and mirrors. The graph nodes request UE's per-instance PS matrices.
// MapNormal is already sampled in Unreal's tangent convention; no green flip.
float3x3 M = float3x3(RowX, RowY, RowZ);
if (dot(RowX, RowX) < 1e-20 || dot(RowY, RowY) < 1e-20 || dot(RowZ, RowZ) < 1e-20)
    return MapNormal;
float3 X = normalize(RowX);
float3 Y = normalize(RowY);
float3 Z = normalize(RowZ);
// Bounded TRS prototype. Other vertex factories or sheared hierarchies need a
// separate validated basis path rather than assuming their interpolation rules.
if (max(max(abs(dot(X, Y)), abs(dot(Y, Z))), abs(dot(Z, X))) > 1e-4)
    return MapNormal;
float DetQ = dot(X, cross(Y, Z));
float DetM = dot(RowX, cross(RowY, RowZ));
float3 T0 = Parameters.TangentToWorld[0];
float3 B0 = Parameters.TangentToWorld[1];
float3 N0 = Parameters.TangentToWorld[2];
float DetOld = dot(T0, cross(B0, N0));
if (abs(DetQ) < 1e-6 || abs(DetM) < 1e-20 || abs(DetOld) < 1e-6)
    return MapNormal;

// UE's local vertex factory applied Q (row-normalized M), not the physical
// inverse transpose. Recover the supplied local shading normal and UV tangent.
float3x3 InvQ = transpose(float3x3(cross(Y, Z), cross(Z, X), cross(X, Y))) / DetQ;
float3 LocalN = mul(N0, InvQ);
float3 LocalT = mul(T0, InvQ);
float3x3 NormalMatrix = float3x3(cross(RowY, RowZ), cross(RowZ, RowX), cross(RowX, RowY)) / DetM;
float3 N = normalize(mul(LocalN, NormalMatrix));
float3 T = mul(LocalT, M);
T = normalize(T - N * dot(T, N));
// The existing world basis already includes UV handedness and mirror sign.
float Handedness = dot(cross(N0, T0), B0) < 0.0 ? -1.0 : 1.0;
float3 B = normalize(cross(N, T)) * Handedness;
float3 CorrectedWorld = normalize(MapNormal.x * T + MapNormal.y * B + MapNormal.z * N);

// Keep MATERIAL_TANGENTSPACENORMAL enabled. Encode the corrected world result
// into the legacy basis so UE applies its raster/RT TwoSidedSign exactly once.
// Do not apply another facing, determinant or authored-back-side flip here.
float3x3 InvOld = transpose(float3x3(cross(B0, N0), cross(N0, T0), cross(T0, B0))) / DetOld;
return mul(CorrectedWorld, InvOld);
