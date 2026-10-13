#include "Sh3dImportedMeshWinding.h"

namespace
{
struct FWeldedEdge
{
    int32 First;
    int32 Second;

    bool operator==(const FWeldedEdge& Other) const
    {
        return First == Other.First && Second == Other.Second;
    }

    friend uint32 GetTypeHash(const FWeldedEdge& Edge)
    {
        return HashCombineFast(GetTypeHash(Edge.First), GetTypeHash(Edge.Second));
    }
};

int32 FindRoot(TArray<int32>& Parents, int32 Index)
{
    int32 Root = Index;
    while (Parents[Root] != Root) Root = Parents[Root];
    while (Parents[Index] != Index)
    {
        const int32 Next = Parents[Index];
        Parents[Index] = Root;
        Index = Next;
    }
    return Root;
}
}

namespace Sh3dImportedMeshWinding
{
uint64 AlignWithProvidedNormals(const TArray<FVector3f>& Positions,
    const TArray<FVector3f>& Normals, TArray<FIntVector>& Triangles)
{
    if (Positions.Num() != Normals.Num() || Triangles.IsEmpty()) return 0;

    TArray<int32> WeldedVertices;
    WeldedVertices.Reserve(Positions.Num());
    TMap<FVector3f, int32> PositionOwners;
    PositionOwners.Reserve(Positions.Num());
    for (int32 Index = 0; Index < Positions.Num(); ++Index)
    {
        FVector3f Position = Positions[Index];
        // Coalesce signed zero without a tolerance that could join nearby,
        // physically separate layers of cloth or upholstery.
        for (int32 Axis = 0; Axis < 3; ++Axis)
        {
            if (Position[Axis] == 0.0f) Position[Axis] = 0.0f;
        }
        const int32* Existing = Position.ContainsNaN() ? nullptr : PositionOwners.Find(Position);
        WeldedVertices.Add(Existing ? *Existing : Index);
        if (!Existing && !Position.ContainsNaN()) PositionOwners.Add(Position, Index);
    }

    TArray<int32> Parents;
    Parents.SetNumUninitialized(Triangles.Num());
    TArray<double> TriangleVotes;
    TriangleVotes.SetNumZeroed(Triangles.Num());
    TMap<FWeldedEdge, int32> EdgeOwners;
    for (int32 Index = 0; Index < Triangles.Num(); ++Index) Parents[Index] = Index;
    for (int32 Index = 0; Index < Triangles.Num(); ++Index)
    {
        const FIntVector& Triangle = Triangles[Index];
        if (!Positions.IsValidIndex(Triangle.X) || !Positions.IsValidIndex(Triangle.Y)
            || !Positions.IsValidIndex(Triangle.Z)) continue;
        // FStaticMeshOperations uses edge2 x edge1. Double precision avoids
        // discarding small triangles in normalized furniture coordinates.
        const FVector3d FaceNormal = FVector3d::CrossProduct(
            FVector3d(Positions[Triangle.Z]) - FVector3d(Positions[Triangle.X]),
            FVector3d(Positions[Triangle.Y]) - FVector3d(Positions[Triangle.X]));
        const FVector3d SuppliedNormal = FVector3d(Normals[Triangle.X])
            + FVector3d(Normals[Triangle.Y]) + FVector3d(Normals[Triangle.Z]);
        if (FaceNormal.ContainsNaN() || SuppliedNormal.ContainsNaN()
            || FaceNormal.SizeSquared() == 0.0) continue;
        const double Vote = FaceNormal.Dot(SuppliedNormal.GetSafeNormal());
        if (FMath::IsFinite(Vote)) TriangleVotes[Index] = Vote;
        for (int32 Corner = 0; Corner < 3; ++Corner)
        {
            const int32 A = WeldedVertices[Triangle[Corner]];
            const int32 B = WeldedVertices[Triangle[(Corner + 1) % 3]];
            if (A == B) continue;
            const FWeldedEdge Edge{FMath::Min(A, B), FMath::Max(A, B)};
            if (const int32* Existing = EdgeOwners.Find(Edge))
            {
                const int32 RootA = FindRoot(Parents, Index);
                const int32 RootB = FindRoot(Parents, *Existing);
                Parents[FMath::Max(RootA, RootB)] = FMath::Min(RootA, RootB);
            }
            else EdgeOwners.Add(Edge, Index);
        }
    }

    TArray<double> ComponentVotes;
    ComponentVotes.SetNumZeroed(Triangles.Num());
    for (int32 Index = 0; Index < Triangles.Num(); ++Index)
    {
        ComponentVotes[FindRoot(Parents, Index)] += TriangleVotes[Index];
    }
    uint64 Corrections = 0;
    for (int32 Index = 0; Index < Triangles.Num(); ++Index)
    {
        if (ComponentVotes[FindRoot(Parents, Index)] < 0.0)
        {
            Swap(Triangles[Index].Y, Triangles[Index].Z);
            ++Corrections;
        }
    }
    return Corrections;
}
}
