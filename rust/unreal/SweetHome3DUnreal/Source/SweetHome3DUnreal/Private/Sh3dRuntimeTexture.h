#pragma once

#include "CoreMinimal.h"

class UTexture2D;
struct FImage;

namespace Sh3dRuntimeTexture
{
UTexture2D* FromImage(const FImage& Image, bool bSrgb = true, bool bNormalMap = false);
UTexture2D* FromBuffer(const TArray<uint8>& Bytes, bool bSrgb = true, bool bNormalMap = false);
UTexture2D* FromFile(const FString& Path, bool bSrgb = true, bool bNormalMap = false);
}
