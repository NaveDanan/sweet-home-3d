#include "Sh3dRuntimeTexture.h"

#if WITH_DEV_AUTOMATION_TESTS
#include "Engine/Texture2D.h"
#include "TextureResource.h"
#include "ImageCore.h"
#include "Misc/AutomationTest.h"

IMPLEMENT_SIMPLE_AUTOMATION_TEST(
    FSh3dTextureMinificationTest,
    "SweetHome3D.LiveViewport.Texture.MinificationHasGammaCorrectMipChain",
    EAutomationTestFlags::EditorContext | EAutomationTestFlags::EngineFilter)

bool FSh3dTextureMinificationTest::RunTest(const FString& Parameters)
{
    FImage Image(8, 8, ERawImageFormat::BGRA8, EGammaSpace::sRGB);
    FColor* Pixels = reinterpret_cast<FColor*>(Image.RawData.GetData());
    for (int32 Y = 0; Y < 8; ++Y)
    {
        for (int32 X = 0; X < 8; ++X)
        {
            Pixels[Y * 8 + X] = (X + Y) % 2 ? FColor::White : FColor::Black;
        }
    }
    for (const bool bSrgb : {true, false})
    {
        UTexture2D* Texture = Sh3dRuntimeTexture::FromImage(Image, bSrgb);
        if (!TestNotNull(TEXT("checkerboard texture created"), Texture)) { return false; }
        TestEqual(TEXT("8, 4, 2 and 1 pixel levels uploaded"), Texture->GetPlatformData()->Mips.Num(), 4);
        TestEqual(TEXT("correct GPU color space"), Texture->SRGB, bSrgb);
        FTexture2DMipMap& Last = Texture->GetPlatformData()->Mips.Last();
        const FColor Pixel = *static_cast<const FColor*>(Last.BulkData.LockReadOnly());
        Last.BulkData.Unlock();
        // A black/white texture should converge to uniform luminance, rather
        // than alternately sample black and white as the camera moves.
        const int32 Expected = bSrgb ? 188 : 128;
        TestTrue(TEXT("minified checkerboard preserves mean luminance"), FMath::Abs(int32(Pixel.R) - Expected) <= 2);
    }
    FImage Narrow(3, 9, ERawImageFormat::BGRA8, EGammaSpace::sRGB);
    FMemory::Memset(Narrow.RawData.GetData(), 255, Narrow.RawData.Num());
    UTexture2D* Texture = Sh3dRuntimeTexture::FromImage(Narrow);
    if (!TestNotNull(TEXT("non-power-of-two texture created"), Texture)) { return false; }
    TestEqual(TEXT("narrow mip chain reaches one pixel"), Texture->GetPlatformData()->Mips.Last().SizeY, 1);
    TestEqual(TEXT("narrow mip never becomes zero width"), Texture->GetPlatformData()->Mips.Last().SizeX, 1);
    return true;
}
#endif
