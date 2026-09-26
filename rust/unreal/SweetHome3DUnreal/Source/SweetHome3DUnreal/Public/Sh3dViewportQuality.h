#pragma once

#include "CoreMinimal.h"

namespace Sh3dViewportQuality
{
inline bool RequiresFixedInternalViewport(
    const FIntPoint& PhysicalSize,
    const FIntPoint& InternalSize)
{
    return PhysicalSize != InternalSize;
}

inline float InternalResolutionFloorPercentage(const FIntPoint& InternalSize)
{
    return 100.0f
        * 720.0f
        / static_cast<float>(FMath::Max(1, InternalSize.Y));
}

inline float RequiredScreenPercentage(
    const FIntPoint& InternalSize,
    bool bSettled)
{
    const float ResolutionFloor = InternalResolutionFloorPercentage(InternalSize);
    return FMath::Max(bSettled ? 100.0f : 85.0f, ResolutionFloor);
}
}
