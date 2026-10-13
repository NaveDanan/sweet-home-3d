#include "Sh3dRuntimeTexture.h"

#include "Engine/Texture2D.h"
#include "TextureResource.h"
#include "ImageCore.h"
#include "ImageUtils.h"
#include "Misc/FileHelper.h"

UTexture2D* Sh3dRuntimeTexture::FromImage(const FImage& Image, bool bSrgb, bool bNormalMap)
{
    if (Image.SizeX < 1 || Image.SizeY < 1 || Image.NumSlices != 1)
    {
        return nullptr;
    }
    UTexture2D* Texture = UTexture2D::CreateTransient(Image.SizeX, Image.SizeY, PF_B8G8R8A8);
    if (!Texture)
    {
        return nullptr;
    }
    Texture->SRGB = bSrgb;
    Texture->NeverStream = true;
    Texture->Filter = TF_Default;
    if (bNormalMap)
    {
        Texture->CompressionSettings = TC_Normalmap;
    }
    const EGammaSpace Gamma = bSrgb ? EGammaSpace::sRGB : EGammaSpace::Linear;
    FImageView Source(Image);
    // PNG metadata does not define the transfer function of normal/roughness
    // data. Interpret those channels linearly before building their mip chain.
    if (!bSrgb)
    {
        Source.GammaSpace = EGammaSpace::Linear;
    }
    FImage Level(Image.SizeX, Image.SizeY, ERawImageFormat::BGRA8, Gamma);
    FImageCore::CopyImage(Source, Level);
    if (bNormalMap)
    {
        // Host maps use OpenGL +Y; Unreal's tangent basis uses DirectX -Y.
        for (int64 Offset = 1; Offset < Level.RawData.Num(); Offset += 4)
        {
            Level.RawData[Offset] = 255 - Level.RawData[Offset];
        }
    }
    FTexturePlatformData* Platform = Texture->GetPlatformData();
    Platform->Mips.Empty();
    for (;;)
    {
        FTexture2DMipMap* Mip = new FTexture2DMipMap(Level.SizeX, Level.SizeY, 1);
        Platform->Mips.Add(Mip);
        Mip->BulkData.Lock(LOCK_READ_WRITE);
        void* Dest = Mip->BulkData.Realloc(Level.RawData.Num());
        FMemory::Memcpy(Dest, Level.RawData.GetData(), Level.RawData.Num());
        Mip->BulkData.Unlock();
        if (Level.SizeX == 1 && Level.SizeY == 1)
        {
            break;
        }
        FImage Next;
        FImageCore::ResizeImageAllocDest(
            Level, Next, FMath::Max(1, Level.SizeX / 2), FMath::Max(1, Level.SizeY / 2),
            ERawImageFormat::BGRA8, Gamma, FImageCore::EResizeImageFilter::Box);
        Level = MoveTemp(Next);
    }
    // Upload once, after all mips and color-space flags are ready. ImportBufferAsTexture2D
    // creates only mip zero, which aliases on floors and fabric during movement.
    Texture->UpdateResource();
    return Texture;
}

UTexture2D* Sh3dRuntimeTexture::FromBuffer(const TArray<uint8>& Bytes, bool bSrgb, bool bNormalMap)
{
    FImage Image;
    return FImageUtils::DecompressImage(Bytes.GetData(), Bytes.Num(), Image)
        ? FromImage(Image, bSrgb, bNormalMap) : nullptr;
}

UTexture2D* Sh3dRuntimeTexture::FromFile(const FString& Path, bool bSrgb, bool bNormalMap)
{
    TArray<uint8> Bytes;
    return FFileHelper::LoadFileToArray(Bytes, *Path) ? FromBuffer(Bytes, bSrgb, bNormalMap) : nullptr;
}
