#pragma once

#include "CoreMinimal.h"

namespace Sh3dImportedMeshWinding
{
// Align each connected surface with its area-weighted supplied normals using
// Unreal's front-face convention. Exact position seams remain connected even
// when the import duplicates vertices for UVs or shading normals. Positions,
// normals and UVs remain unchanged; returns the number of reversed triangles.
uint64 AlignWithProvidedNormals(const TArray<FVector3f>& Positions,
    const TArray<FVector3f>& Normals, TArray<FIntVector>& Triangles);
}
