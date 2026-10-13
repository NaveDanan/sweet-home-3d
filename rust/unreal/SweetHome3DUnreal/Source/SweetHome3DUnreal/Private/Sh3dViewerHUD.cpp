#include "Sh3dViewerHUD.h"

#include "CanvasItem.h"
#include "CanvasTypes.h"
#include "Engine/Canvas.h"
#include "Engine/Engine.h"
#include "EngineUtils.h"
#include "GlobalRenderResources.h"
#include "Math/ScaleMatrix.h"
#include "Misc/CommandLine.h"
#include "Sh3dSceneActor.h"

void ASh3dViewerHUD::DrawHUD()
{
    Super::DrawHUD();
    if (!bShowHUD || !Canvas || !GEngine
        || FParse::Param(FCommandLine::Get(), TEXT("Sh3dHideViewportGuides")))
    {
        return;
    }
    if (!CachedSceneActor.IsValid())
    {
        for (TActorIterator<ASh3dSceneActor> It(GetWorld()); It; ++It)
        {
            CachedSceneActor = *It;
            break;
        }
    }

    const FVector2D PhysicalSize = LayoutViewportSize();
    FCanvas* DrawCanvas = Canvas->Canvas;
    if (!DrawCanvas)
    {
        return;
    }
    // Guide layout and host pointer hit tests use physical panel pixels. Paint
    // into internal image pixels so Slate's image fitting cancels this scale.
    DrawCanvas->PushRelativeTransform(FScaleMatrix(FVector(
        Canvas->SizeX / FMath::Max(1.0, PhysicalSize.X),
        Canvas->SizeY / FMath::Max(1.0, PhysicalSize.Y), 1.0)));
    DrawNavigationGuide();
    DrawInfoButton();
    if (bInfoPanelVisible)
    {
        DrawInfoPanel();
    }
    DrawCanvas->PopTransform();
}

void ASh3dViewerHUD::DrawInfoButton()
{
    constexpr float Radius = 16.0f;
    constexpr float Margin = 14.0f;
    const FVector2D Viewport = LayoutViewportSize();
    const FVector2D Center(Viewport.X - Margin - Radius, Margin + Radius);
    Canvas->K2_DrawPolygon(
        nullptr,
        Center,
        FVector2D(Radius, Radius),
        32,
        bInfoPanelVisible
            ? FLinearColor(0.10f, 0.46f, 0.64f, 0.96f)
            : FLinearColor(0.015f, 0.025f, 0.035f, 0.82f));
    DrawCircleOutline(Center, Radius, FLinearColor(0.63f, 0.90f, 1.0f, 1.0f));

    const FString Label(TEXT("i"));
    const float LabelScale = 1.25f;
    const FVector2D LabelSize = Canvas->K2_TextSize(GEngine->GetSmallFont(), Label, FVector2D(LabelScale));
    DrawText(
        Label,
        FLinearColor::White,
        Center.X - LabelSize.X * 0.5f,
        Center.Y - LabelSize.Y * 0.55f,
        GEngine->GetSmallFont(),
        LabelScale,
        false);
}

void ASh3dViewerHUD::DrawInfoPanel()
{
    ASh3dSceneActor* Scene = CachedSceneActor.Get();
    const FVector2D Viewport = LayoutViewportSize();

    const float Padding = 14.0f;
    const float Top = 54.0f;
    const float Width = FMath::Min(Viewport.X - Padding * 2.0f, 740.0f);
    const float Height = 118.0f;
    const float Left = Viewport.X - Padding - Width;
    DrawRect(FLinearColor(0.006f, 0.012f, 0.02f, 0.88f), Left, Top, Width, Height);
    DrawRect(FLinearColor(0.63f, 0.90f, 1.0f, 0.78f), Left, Top, 2.0f, Height);
    DrawText(
        TEXT("UNREAL ENGINE 5.8 ARCHVIZ LIVE VIEW"),
        FLinearColor(0.63f, 0.90f, 1.0f),
        Left + 12.0f,
        Top + 10.0f,
        GEngine->GetSmallFont(),
        1.0f,
        false);
    const FString Status = Scene ? Scene->GetStatusText() : TEXT("Starting scene bridge…");
    DrawText(
        Status,
        FLinearColor::White,
        Left + 12.0f,
        Top + 32.0f,
        GEngine->GetSmallFont(),
        0.95f,
        false);
    const FString Features = Scene
        ? FString::Printf(
            TEXT("Lumen %s  •  Nanite terrain %s  •  MegaLights %s  •  VSM %s  •  %s"),
            Scene->IsLumenActive()
                ? (Scene->IsLumenHitLightingActive() ? TEXT("hit lighting") : TEXT("active"))
                : TEXT("off"),
            Scene->IsNaniteEnvironmentActive() ? TEXT("active") : TEXT("off"),
            Scene->IsMegaLightsActive() ? TEXT("active") : TEXT("off"),
            Scene->IsVirtualShadowMapsActive() ? TEXT("active") : TEXT("off"),
            Scene->IsHardwareRayTracingActive() ? TEXT("hardware RT") : TEXT("software RT fallback"))
        : TEXT("Renderer feature detection pending");
    DrawText(
        Features,
        FLinearColor(0.72f, 0.76f, 0.80f),
        Left + 12.0f,
        Top + 52.0f,
        GEngine->GetSmallFont(),
        0.85f,
        false);
    DrawText(
        Scene
            ? FString::Printf(
                TEXT("%s • %.1f FPS • %.2f ms avg • %.2f ms peak"),
                *Scene->GetQualityMode(),
                Scene->GetFramesPerSecond(),
                Scene->GetAverageFrameMilliseconds(),
                Scene->GetPeakFrameMilliseconds())
            : TEXT("Frame telemetry pending"),
        FLinearColor(0.78f, 0.86f, 0.93f),
        Left + 12.0f,
        Top + 72.0f,
        GEngine->GetSmallFont(),
        0.82f,
        false);
    DrawText(
        TEXT("Drag: look  •  Alt+drag / wheel: zoom  •  Middle-drag: pan  •  W/A/S/D + Q/E: move"),
        FLinearColor(0.78f, 0.86f, 0.93f),
        Left + 12.0f,
        Top + 92.0f,
        GEngine->GetSmallFont(),
        0.82f,
        false);
}

namespace
{
    /// Side of the artwork's square artboard.
    constexpr float GNavigationSvgArtboard = 600.0f;

    /// Maps the artwork's 600-unit artboard onto the pad's 100-unit layout box.
    constexpr float GNavigationSvgScale = 100.0f / GNavigationSvgArtboard;

    /// Straight-line samples per cubic segment when flattening a loop path.
    constexpr int32 GNavigationPathSamples = 12;

    /// Painting order, which is the artwork's document order. Hit testing walks
    /// it backwards so the topmost control wins wherever a loop hitbox laps
    /// over a solid arrow.
    constexpr ESh3dNavigationGlyph GNavigationGlyphs[] = {
        ESh3dNavigationGlyph::Plus,
        ESh3dNavigationGlyph::Minus,
        ESh3dNavigationGlyph::TriangleUp,
        ESh3dNavigationGlyph::TriangleDown,
        ESh3dNavigationGlyph::TriangleLeft,
        ESh3dNavigationGlyph::TriangleRight,
        ESh3dNavigationGlyph::LoopTop,
        ESh3dNavigationGlyph::LoopBottom,
        ESh3dNavigationGlyph::LoopLeft,
        ESh3dNavigationGlyph::LoopRight,
    };

    ESh3dNavigationAction NavigationGlyphAction(ESh3dNavigationGlyph Glyph)
    {
        switch (Glyph)
        {
            case ESh3dNavigationGlyph::Plus: return ESh3dNavigationAction::GoForward;
            case ESh3dNavigationGlyph::Minus: return ESh3dNavigationAction::GoBackward;
            case ESh3dNavigationGlyph::TriangleUp: return ESh3dNavigationAction::ElevateUp;
            case ESh3dNavigationGlyph::TriangleDown: return ESh3dNavigationAction::ElevateDown;
            case ESh3dNavigationGlyph::TriangleLeft: return ESh3dNavigationAction::StrafeLeft;
            case ESh3dNavigationGlyph::TriangleRight: return ESh3dNavigationAction::StrafeRight;
            case ESh3dNavigationGlyph::LoopTop: return ESh3dNavigationAction::TurnUp;
            case ESh3dNavigationGlyph::LoopBottom: return ESh3dNavigationAction::TurnDown;
            case ESh3dNavigationGlyph::LoopLeft: return ESh3dNavigationAction::TurnLeft;
            case ESh3dNavigationGlyph::LoopRight:
            default: return ESh3dNavigationAction::TurnRight;
        }
    }

    bool NavigationGlyphTriangle(ESh3dNavigationGlyph Glyph, FVector2D OutPoints[3])
    {
        switch (Glyph)
        {
            case ESh3dNavigationGlyph::TriangleUp:
                OutPoints[0] = FVector2D(300.0f, 192.0f);
                OutPoints[1] = FVector2D(268.0f, 238.0f);
                OutPoints[2] = FVector2D(332.0f, 238.0f);
                return true;
            case ESh3dNavigationGlyph::TriangleDown:
                OutPoints[0] = FVector2D(300.0f, 408.0f);
                OutPoints[1] = FVector2D(268.0f, 362.0f);
                OutPoints[2] = FVector2D(332.0f, 362.0f);
                return true;
            case ESh3dNavigationGlyph::TriangleLeft:
                OutPoints[0] = FVector2D(192.0f, 300.0f);
                OutPoints[1] = FVector2D(238.0f, 268.0f);
                OutPoints[2] = FVector2D(238.0f, 332.0f);
                return true;
            case ESh3dNavigationGlyph::TriangleRight:
                OutPoints[0] = FVector2D(408.0f, 300.0f);
                OutPoints[1] = FVector2D(362.0f, 268.0f);
                OutPoints[2] = FVector2D(362.0f, 332.0f);
                return true;
            default:
                return false;
        }
    }

    /// Stroked `+`/`-` bars, as `{from, to}` pairs.
    int32 NavigationGlyphBars(ESh3dNavigationGlyph Glyph, FVector2D OutBars[2][2])
    {
        switch (Glyph)
        {
            case ESh3dNavigationGlyph::Plus:
                OutBars[0][0] = FVector2D(285.0f, 281.0f);
                OutBars[0][1] = FVector2D(315.0f, 281.0f);
                OutBars[1][0] = FVector2D(300.0f, 266.0f);
                OutBars[1][1] = FVector2D(300.0f, 296.0f);
                return 2;
            case ESh3dNavigationGlyph::Minus:
                OutBars[0][0] = FVector2D(287.0f, 318.0f);
                OutBars[0][1] = FVector2D(313.0f, 318.0f);
                return 1;
            default:
                return 0;
        }
    }

    /// Painted curve of the left rotation loop (two chained cubic segments
    /// stored as `{p0, c1, c2, p1, c3, c4, p2}`), the canonical loop the other
    /// three are derived from by `NavigationLoopPoint`. It heads out towards
    /// the pad's edge below the centre line, turns around and comes back above
    /// it, ending on a horizontal tangent that points at the pad's centre.
    const FVector2D GNavigationLoopPath[7] = {
        FVector2D(150.0f, 330.0f),
        FVector2D(50.0f, 340.0f),
        FVector2D(28.0f, 290.0f),
        FVector2D(100.0f, 272.0f),
        FVector2D(118.0f, 267.5f),
        FVector2D(138.0f, 266.0f),
        FVector2D(158.0f, 266.0f),
    };

    /// Length of a loop's arrowhead along the path's end tangent.
    constexpr float GNavigationLoopArrowheadLength = 32.0f;

    /// Half the width of a loop arrowhead's base.
    constexpr float GNavigationLoopArrowheadHalfWidth = 12.0f;

    /// Arrowhead of the canonical loop, as `{tip, base, base}`. Its base is
    /// centred on the path's end and its tip carries on along the end tangent,
    /// so the head sits square and symmetric on the stroke.
    const FVector2D GNavigationLoopArrowhead[3] = {
        GNavigationLoopPath[6] + FVector2D(GNavigationLoopArrowheadLength, 0.0f),
        GNavigationLoopPath[6] - FVector2D(0.0f, GNavigationLoopArrowheadHalfWidth),
        GNavigationLoopPath[6] + FVector2D(0.0f, GNavigationLoopArrowheadHalfWidth),
    };

    /// Hit path of the canonical loop: the painted curve carried on to the
    /// arrowhead's tip, so the stroke and its head react alike.
    const FVector2D GNavigationLoopHitPath[7] = {
        GNavigationLoopPath[0],
        GNavigationLoopPath[1],
        GNavigationLoopPath[2],
        GNavigationLoopPath[3],
        GNavigationLoopPath[4],
        FVector2D(160.0f, 266.0f),
        GNavigationLoopArrowhead[0],
    };

    bool IsNavigationLoop(ESh3dNavigationGlyph Glyph)
    {
        return Glyph == ESh3dNavigationGlyph::LoopTop
            || Glyph == ESh3dNavigationGlyph::LoopBottom
            || Glyph == ESh3dNavigationGlyph::LoopLeft
            || Glyph == ESh3dNavigationGlyph::LoopRight;
    }

    /// Maps a point of the canonical left loop onto `Glyph`'s loop. The top
    /// loop is the left one turned a quarter turn clockwise about the pad's
    /// centre, and the right and bottom loops mirror the left and top ones
    /// across the pad's centre lines, so all four share one shape and every
    /// arrowhead points back at the centre.
    FVector2D NavigationLoopPoint(ESh3dNavigationGlyph Glyph, const FVector2D& Point)
    {
        const float Side = GNavigationSvgArtboard;
        switch (Glyph)
        {
            case ESh3dNavigationGlyph::LoopTop: return FVector2D(Side - Point.Y, Point.X);
            case ESh3dNavigationGlyph::LoopBottom: return FVector2D(Side - Point.Y, Side - Point.X);
            case ESh3dNavigationGlyph::LoopRight: return FVector2D(Side - Point.X, Point.Y);
            default: return Point;
        }
    }

    /// Painted curve and arrowhead of the rotation loops.
    bool NavigationGlyphLoopArt(
        ESh3dNavigationGlyph Glyph,
        FVector2D OutPath[7],
        FVector2D OutArrowhead[3])
    {
        if (!IsNavigationLoop(Glyph))
        {
            return false;
        }
        for (int32 Index = 0; Index < 7; ++Index)
        {
            OutPath[Index] = NavigationLoopPoint(Glyph, GNavigationLoopPath[Index]);
        }
        for (int32 Index = 0; Index < 3; ++Index)
        {
            OutArrowhead[Index] = NavigationLoopPoint(Glyph, GNavigationLoopArrowhead[Index]);
        }
        return true;
    }
    FVector2D NavigationCubicPoint(
        const FVector2D& P0,
        const FVector2D& C1,
        const FVector2D& C2,
        const FVector2D& P1,
        float T)
    {
        const float Inverse = 1.0f - T;
        return P0 * (Inverse * Inverse * Inverse)
            + C1 * (3.0f * Inverse * Inverse * T)
            + C2 * (3.0f * Inverse * T * T)
            + P1 * (T * T * T);
    }

    TArray<FVector2D> NavigationPathPoints(const FVector2D Path[7])
    {
        TArray<FVector2D> Points;
        Points.Reserve(GNavigationPathSamples * 2 + 1);
        for (int32 Segment = 0; Segment < 2; ++Segment)
        {
            const int32 Base = Segment * 3;
            for (int32 Step = (Segment > 0 ? 1 : 0); Step <= GNavigationPathSamples; ++Step)
            {
                const float T = static_cast<float>(Step) / static_cast<float>(GNavigationPathSamples);
                Points.Add(NavigationCubicPoint(
                    Path[Base], Path[Base + 1], Path[Base + 2], Path[Base + 3], T));
            }
        }
        return Points;
    }

    float NavigationSegmentDistanceSquared(
        const FVector2D& Point,
        const FVector2D& From,
        const FVector2D& To)
    {
        const FVector2D Segment = To - From;
        const float LengthSquared = Segment.SizeSquared();
        if (LengthSquared <= UE_SMALL_NUMBER)
        {
            return FVector2D::DistSquared(Point, From);
        }
        const float Ratio = FMath::Clamp(
            FVector2D::DotProduct(Point - From, Segment) / LengthSquared, 0.0f, 1.0f);
        return FVector2D::DistSquared(Point, From + Segment * Ratio);
    }

    /// Hit path of one rotation loop, so the pad reacts over a generous area
    /// around the loop instead of only on the thin painted stroke.
    bool NavigationGlyphHitPath(ESh3dNavigationGlyph Glyph, FVector2D OutPath[7])
    {
        if (!IsNavigationLoop(Glyph))
        {
            return false;
        }
        for (int32 Index = 0; Index < 7; ++Index)
        {
            OutPath[Index] = NavigationLoopPoint(Glyph, GNavigationLoopHitPath[Index]);
        }
        return true;
    }
    const TArray<FVector2D>& NavigationGlyphHitPoints(ESh3dNavigationGlyph Glyph)
    {
        const auto Build = [](ESh3dNavigationGlyph ForGlyph)
        {
            FVector2D Path[7];
            NavigationGlyphHitPath(ForGlyph, Path);
            return NavigationPathPoints(Path);
        };
        static const TArray<FVector2D> Top = Build(ESh3dNavigationGlyph::LoopTop);
        static const TArray<FVector2D> Bottom = Build(ESh3dNavigationGlyph::LoopBottom);
        static const TArray<FVector2D> Left = Build(ESh3dNavigationGlyph::LoopLeft);
        static const TArray<FVector2D> Right = Build(ESh3dNavigationGlyph::LoopRight);
        static const TArray<FVector2D> Empty;
        switch (Glyph)
        {
            case ESh3dNavigationGlyph::LoopTop: return Top;
            case ESh3dNavigationGlyph::LoopBottom: return Bottom;
            case ESh3dNavigationGlyph::LoopLeft: return Left;
            case ESh3dNavigationGlyph::LoopRight: return Right;
            default: return Empty;
        }
    }

    /// Radius of a loop's stroked hit path, in artboard units.
    constexpr float GNavigationLoopHitRadius = 24.0f;

    /// Hit test in artboard units, mirroring `NavigationHitShape::contains`.
    bool NavigationGlyphContains(ESh3dNavigationGlyph Glyph, const FVector2D& Local)
    {
        switch (Glyph)
        {
            case ESh3dNavigationGlyph::Plus:
                return Local.X >= 275.0f && Local.X <= 325.0f
                    && Local.Y >= 260.0f && Local.Y <= 302.0f;
            case ESh3dNavigationGlyph::Minus:
                return Local.X >= 275.0f && Local.X <= 325.0f
                    && Local.Y >= 306.0f && Local.Y <= 334.0f;
            case ESh3dNavigationGlyph::TriangleUp:
                return FVector2D::DistSquared(Local, FVector2D(300.0f, 215.0f)) <= 35.0f * 35.0f;
            case ESh3dNavigationGlyph::TriangleDown:
                return FVector2D::DistSquared(Local, FVector2D(300.0f, 385.0f)) <= 35.0f * 35.0f;
            case ESh3dNavigationGlyph::TriangleLeft:
                return FVector2D::DistSquared(Local, FVector2D(215.0f, 300.0f)) <= 35.0f * 35.0f;
            case ESh3dNavigationGlyph::TriangleRight:
                return FVector2D::DistSquared(Local, FVector2D(385.0f, 300.0f)) <= 35.0f * 35.0f;
            default:
                break;
        }

        const TArray<FVector2D>& Points = NavigationGlyphHitPoints(Glyph);
        if (Points.Num() == 0)
        {
            return false;
        }
        constexpr float RadiusSquared = GNavigationLoopHitRadius * GNavigationLoopHitRadius;
        for (int32 Index = 1; Index < Points.Num(); ++Index)
        {
            if (NavigationSegmentDistanceSquared(Local, Points[Index - 1], Points[Index])
                <= RadiusSquared)
            {
                return true;
            }
        }
        return false;
    }

    /// Centre of a control's hit area, which is the artwork's
    /// `transform-origin: center` for the pressed `scale(0.88)`.
    FVector2D NavigationGlyphPivot(ESh3dNavigationGlyph Glyph)
    {
        switch (Glyph)
        {
            case ESh3dNavigationGlyph::Plus: return FVector2D(300.0f, 281.0f);
            case ESh3dNavigationGlyph::Minus: return FVector2D(300.0f, 320.0f);
            case ESh3dNavigationGlyph::TriangleUp: return FVector2D(300.0f, 215.0f);
            case ESh3dNavigationGlyph::TriangleDown: return FVector2D(300.0f, 385.0f);
            case ESh3dNavigationGlyph::TriangleLeft: return FVector2D(215.0f, 300.0f);
            case ESh3dNavigationGlyph::TriangleRight: return FVector2D(385.0f, 300.0f);
            default: break;
        }

        const TArray<FVector2D>& Points = NavigationGlyphHitPoints(Glyph);
        if (Points.Num() == 0)
        {
            return FVector2D(300.0f, 300.0f);
        }
        FVector2D Min(FLT_MAX, FLT_MAX);
        FVector2D Max(-FLT_MAX, -FLT_MAX);
        for (const FVector2D& Point : Points)
        {
            Min = FVector2D(FMath::Min(Min.X, Point.X), FMath::Min(Min.Y, Point.Y));
            Max = FVector2D(FMath::Max(Max.X, Point.X), FMath::Max(Max.Y, Point.Y));
        }
        // The stroked hit path is inflated by its radius on every side, which
        // leaves the bounding box centre unchanged.
        return (Min + Max) * 0.5f;
    }

    const TCHAR* NavigationGlyphBridgeName(ESh3dNavigationGlyph Glyph)
    {
        switch (Glyph)
        {
            case ESh3dNavigationGlyph::Plus: return TEXT("plus");
            case ESh3dNavigationGlyph::Minus: return TEXT("minus");
            case ESh3dNavigationGlyph::TriangleUp: return TEXT("triangle-up");
            case ESh3dNavigationGlyph::TriangleDown: return TEXT("triangle-down");
            case ESh3dNavigationGlyph::TriangleLeft: return TEXT("triangle-left");
            case ESh3dNavigationGlyph::TriangleRight: return TEXT("triangle-right");
            case ESh3dNavigationGlyph::LoopTop: return TEXT("loop-top");
            case ESh3dNavigationGlyph::LoopBottom: return TEXT("loop-bottom");
            case ESh3dNavigationGlyph::LoopLeft: return TEXT("loop-left");
            case ESh3dNavigationGlyph::LoopRight:
            default: return TEXT("loop-right");
        }
    }

    // ==================== Antialiased vector rasterization ====================
    //
    // `Draw2DLine` is a one-pixel Bresenham line with integer endpoints, so the
    // artwork used to be drawn as a square cluster of rounded-off passes: dense
    // curves came out jagged and stair-stepped. The pad is now emitted as
    // triangles with a one-pixel alpha ramp along every silhouette, which is
    // resolution independent and matches what the host paints with egui.

    /// Width, in pixels, of the alpha ramp that antialiases a silhouette.
    constexpr float GNavigationFeather = 1.0f;

    void AppendTriangle(
        TArray<FCanvasUVTri>& Out,
        const FVector2D& A,
        const FVector2D& B,
        const FVector2D& C,
        const FLinearColor& ColorA,
        const FLinearColor& ColorB,
        const FLinearColor& ColorC)
    {
        FCanvasUVTri Triangle;
        Triangle.V0_Pos = A;
        Triangle.V1_Pos = B;
        Triangle.V2_Pos = C;
        Triangle.V0_UV = FVector2D::ZeroVector;
        Triangle.V1_UV = FVector2D::ZeroVector;
        Triangle.V2_UV = FVector2D::ZeroVector;
        Triangle.V0_Color = ColorA;
        Triangle.V1_Color = ColorB;
        Triangle.V2_Color = ColorC;
        Out.Add(Triangle);
    }

    void AppendQuad(
        TArray<FCanvasUVTri>& Out,
        const FVector2D& A,
        const FVector2D& B,
        const FVector2D& C,
        const FVector2D& D,
        const FLinearColor& ColorA,
        const FLinearColor& ColorB,
        const FLinearColor& ColorC,
        const FLinearColor& ColorD)
    {
        AppendTriangle(Out, A, B, C, ColorA, ColorB, ColorC);
        AppendTriangle(Out, A, C, D, ColorA, ColorC, ColorD);
    }

    FVector2D SegmentLeftNormal(const FVector2D& From, const FVector2D& To)
    {
        const FVector2D Direction = (To - From).GetSafeNormal();
        return FVector2D(-Direction.Y, Direction.X);
    }

    /// Offsets a polyline by `Distance` along its left-hand miter normals. The
    /// result never self-overlaps for the gently curved artwork, so translucent
    /// passes such as the hover glow blend exactly once per pixel.
    TArray<FVector2D> OffsetPolyline(const TArray<FVector2D>& Points, float Distance, bool bClosed)
    {
        const int32 Count = Points.Num();
        TArray<FVector2D> Out;
        Out.SetNumUninitialized(Count);
        for (int32 Index = 0; Index < Count; ++Index)
        {
            const bool bHasPrevious = bClosed || Index > 0;
            const bool bHasNext = bClosed || Index < Count - 1;
            const FVector2D Previous = bHasPrevious
                ? SegmentLeftNormal(Points[(Index + Count - 1) % Count], Points[Index])
                : FVector2D::ZeroVector;
            const FVector2D Next = bHasNext
                ? SegmentLeftNormal(Points[Index], Points[(Index + 1) % Count])
                : FVector2D::ZeroVector;

            FVector2D Normal;
            if (!bHasPrevious)
            {
                Normal = Next;
            }
            else if (!bHasNext)
            {
                Normal = Previous;
            }
            else
            {
                FVector2D Miter = (Previous + Next).GetSafeNormal();
                if (Miter.IsNearlyZero())
                {
                    Miter = Next;
                }
                const float Projection = FVector2D::DotProduct(Miter, Next);
                // A miter limit keeps hairpin turns from shooting a spike out of
                // the stroke, exactly like the SVG renderer's default limit.
                const float Extent = Projection > 0.25f ? FMath::Min(1.0f / Projection, 4.0f) : 1.0f;
                Normal = Miter * Extent;
            }
            Out[Index] = Points[Index] + Normal * Distance;
        }
        return Out;
    }

    /// Extends an open polyline by half its width at both ends, which is the
    /// artwork's `stroke-linecap` without needing a separate cap primitive.
    TArray<FVector2D> WithExtendedCaps(const TArray<FVector2D>& Points, float HalfWidth)
    {
        TArray<FVector2D> Out = Points;
        if (Out.Num() < 2 || HalfWidth <= 0.0f)
        {
            return Out;
        }
        const FVector2D Start = (Out[0] - Out[1]).GetSafeNormal();
        const FVector2D End = (Out.Last() - Out[Out.Num() - 2]).GetSafeNormal();
        Out[0] += Start * HalfWidth;
        Out[Out.Num() - 1] += End * HalfWidth;
        return Out;
    }

    /// Emits a stroked path of `Width` pixels with an antialiased silhouette.
    void AppendStroke(
        TArray<FCanvasUVTri>& Out,
        const TArray<FVector2D>& Points,
        float Width,
        const FLinearColor& Color,
        bool bClosed,
        bool bExtendCaps = true)
    {
        if (Points.Num() < 2 || Width <= 0.0f || Color.A <= 0.0f)
        {
            return;
        }
        const float HalfWidth = Width * 0.5f;
        const TArray<FVector2D> Path = (!bClosed && bExtendCaps)
            ? WithExtendedCaps(Points, HalfWidth)
            : Points;
        const float CoreHalf = FMath::Max(HalfWidth - GNavigationFeather * 0.5f, 0.05f);
        const float OuterHalf = CoreHalf + GNavigationFeather;
        const TArray<FVector2D> Left = OffsetPolyline(Path, CoreHalf, bClosed);
        const TArray<FVector2D> Right = OffsetPolyline(Path, -CoreHalf, bClosed);
        const TArray<FVector2D> LeftEdge = OffsetPolyline(Path, OuterHalf, bClosed);
        const TArray<FVector2D> RightEdge = OffsetPolyline(Path, -OuterHalf, bClosed);

        FLinearColor Clear = Color;
        Clear.A = 0.0f;
        const int32 Segments = bClosed ? Path.Num() : Path.Num() - 1;
        for (int32 Index = 0; Index < Segments; ++Index)
        {
            const int32 Next = (Index + 1) % Path.Num();
            AppendQuad(Out, Left[Index], Right[Index], Right[Next], Left[Next], Color, Color, Color, Color);
            AppendQuad(Out, LeftEdge[Index], Left[Index], Left[Next], LeftEdge[Next], Clear, Color, Color, Clear);
            AppendQuad(Out, Right[Index], RightEdge[Index], RightEdge[Next], Right[Next], Color, Clear, Clear, Color);
        }
    }

    /// Emits a filled convex polygon with an antialiased silhouette.
    void AppendConvexPolygon(
        TArray<FCanvasUVTri>& Out,
        const TArray<FVector2D>& Points,
        const FLinearColor& Color)
    {
        const int32 Count = Points.Num();
        if (Count < 3 || Color.A <= 0.0f)
        {
            return;
        }
        double SignedArea = 0.0;
        for (int32 Index = 0; Index < Count; ++Index)
        {
            const FVector2D& Current = Points[Index];
            const FVector2D& Next = Points[(Index + 1) % Count];
            SignedArea += Current.X * Next.Y - Next.X * Current.Y;
        }
        // `OffsetPolyline` walks left-hand normals, which point inwards when the
        // ring winds positively, so the sign decides which way is outwards.
        const float Outwards = SignedArea > 0.0 ? -1.0f : 1.0f;
        const float Inset = Outwards * GNavigationFeather * 0.5f;
        const TArray<FVector2D> Core = OffsetPolyline(Points, -Inset, true);
        const TArray<FVector2D> Edge = OffsetPolyline(Points, Inset, true);

        FLinearColor Clear = Color;
        Clear.A = 0.0f;
        for (int32 Index = 1; Index + 1 < Count; ++Index)
        {
            AppendTriangle(Out, Core[0], Core[Index], Core[Index + 1], Color, Color, Color);
        }
        for (int32 Index = 0; Index < Count; ++Index)
        {
            const int32 Next = (Index + 1) % Count;
            AppendQuad(
                Out,
                Core[Index], Edge[Index], Edge[Next], Core[Next],
                Color, Clear, Clear, Color);
        }
    }

    FLinearColor NavigationSrgb(uint8 Red, uint8 Green, uint8 Blue, float Alpha = 1.0f)
    {
        FLinearColor Color = FLinearColor::FromSRGBColor(FColor(Red, Green, Blue, 255));
        Color.A = Alpha;
        return Color;
    }

    // ==================== HUD pad look and motion ====================
    //
    // Mirrors `navigation_pad.rs` in the host, which paints the same pad when
    // Unreal is not presenting. Keep the constants and timings in step. The pad
    // has no backdrop: only the controls are drawn, as light ink with a thin
    // dark halo and a soft drop shadow that keep them legible over any scene.

    constexpr float GNavigationInkWidth = 8.0f;
    /// Extra width of the dark halo that outlines the ink.
    constexpr float GNavigationHaloWidth = 12.0f;
    constexpr float GNavigationBloomWidth = 30.0f;
    constexpr float GNavigationInkShadowOffset = 5.0f;

    constexpr float GNavigationHoverInSeconds = 0.09f;
    constexpr float GNavigationHoverOutSeconds = 0.22f;
    constexpr float GNavigationPressInSeconds = 0.045f;
    constexpr float GNavigationPressOutSeconds = 0.18f;
    /// A press jumps at least this far immediately, so feedback shows on the
    /// very frame the button goes down.
    constexpr float GNavigationPressAttack = 0.6f;
    constexpr float GNavigationRippleSeconds = 0.42f;
    constexpr float GNavigationIdlePresence = 0.8f;
    constexpr float GNavigationPresenceInSeconds = 0.12f;
    constexpr float GNavigationPresenceOutSeconds = 0.6f;

    const FLinearColor GNavigationInk = NavigationSrgb(232, 238, 246);
    const FLinearColor GNavigationAccent = NavigationSrgb(86, 182, 255);
    const FLinearColor GNavigationPressedInk = NavigationSrgb(255, 255, 255);

    FLinearColor WithAlpha(FLinearColor Color, float Alpha)
    {
        Color.A = FMath::Clamp(Alpha, 0.0f, 1.0f);
        return Color;
    }

    /// Moves `Value` towards `Target` at a constant rate covering the whole
    /// `0..1` range in `RiseSeconds` going up and `FallSeconds` going down.
    float NavigationApproach(float Value, float Target, float DeltaSeconds, float RiseSeconds, float FallSeconds)
    {
        return Target > Value
            ? FMath::Min(Value + DeltaSeconds / RiseSeconds, Target)
            : FMath::Max(Value - DeltaSeconds / FallSeconds, Target);
    }

    float NavigationEaseOut(float T)
    {
        const float Inverse = 1.0f - FMath::Clamp(T, 0.0f, 1.0f);
        return 1.0f - Inverse * Inverse * Inverse;
    }

    constexpr int32 GNavigationRingSegments = 64;

    FVector2D NavigationCirclePoint(const FVector2D& Center, float Radius, float Angle)
    {
        return Center + FVector2D(FMath::Cos(Angle), FMath::Sin(Angle)) * Radius;
    }

    TArray<FVector2D> NavigationCircle(const FVector2D& Center, float Radius)
    {
        TArray<FVector2D> Points;
        Points.Reserve(GNavigationRingSegments);
        for (int32 Step = 0; Step < GNavigationRingSegments; ++Step)
        {
            Points.Add(NavigationCirclePoint(Center, Radius, UE_TWO_PI * Step / GNavigationRingSegments));
        }
        return Points;
    }
}

void ASh3dViewerHUD::DrawNavigationGuide()
{
    // The pad has no backdrop: only its controls are painted over the scene,
    // which shows through everywhere around them.
    const float ArtScale = GNavigationSvgScale * NavigationScale();
    if (!Canvas || ArtScale <= 0.0f)
    {
        return;
    }

    const FVector2D LayoutViewport = LayoutViewportSize();
    const FIntPoint Viewport(
        FMath::RoundToInt(LayoutViewport.X),
        FMath::RoundToInt(LayoutViewport.Y));
    const float DeltaSeconds = FMath::Clamp(GetWorld()->GetDeltaSeconds(), 0.0f, 0.1f);
    bool bAnyActive = false;
    for (const ESh3dNavigationGlyph Glyph : GNavigationGlyphs)
    {
        const int32 Index = static_cast<int32>(Glyph);
        const ESh3dNavigationGlyphState State = NavigationGlyphState(Glyph);
        const bool bPressed = State == ESh3dNavigationGlyphState::Pressed;
        const float HoverTarget = State != ESh3dNavigationGlyphState::Idle ? 1.0f : 0.0f;
        const float PressTarget = bPressed ? 1.0f : 0.0f;
        bAnyActive |= State != ESh3dNavigationGlyphState::Idle;
        float Hover = NavigationHover[Index];
        float Press = NavigationPress[Index];
        float Ripple = NavigationRipple[Index];
        if (bPressed && !bNavigationHeld[Index])
        {
            Hover = FMath::Max(Hover, GNavigationPressAttack);
            Press = FMath::Max(Press, GNavigationPressAttack);
        }
        // A fresh press restarts the ripple on this very frame.
        Ripple = bPressed && !bNavigationHeld[Index]
            ? 0.0f
            : FMath::Min(Ripple + DeltaSeconds / GNavigationRippleSeconds, 1.0f);
        bNavigationHeld[Index] = bPressed;
        Hover = NavigationApproach(Hover, HoverTarget, DeltaSeconds, GNavigationHoverInSeconds, GNavigationHoverOutSeconds);
        Press = NavigationApproach(Press, PressTarget, DeltaSeconds, GNavigationPressInSeconds, GNavigationPressOutSeconds);
        bNavigationGeometryDirty |= Hover != NavigationHover[Index]
            || Press != NavigationPress[Index]
            || Ripple != NavigationRipple[Index];
        NavigationHover[Index] = Hover;
        NavigationPress[Index] = Press;
        NavigationRipple[Index] = Ripple;
    }
    const float Presence = NavigationApproach(
        NavigationPresence,
        bAnyActive ? 1.0f : GNavigationIdlePresence,
        DeltaSeconds,
        GNavigationPresenceInSeconds,
        GNavigationPresenceOutSeconds);
    bNavigationGeometryDirty |= Presence != NavigationPresence;
    NavigationPresence = Presence;
    if (!bNavigationGeometryDirty
        && CachedNavigationViewport == Viewport
        && CachedNavigationItem.IsValid())
    {
        Canvas->DrawItem(*CachedNavigationItem);
        return;
    }

    const FVector2D Origin = NavigationPadOrigin();
    const float Fade = FMath::Clamp(Presence, 0.0f, 1.0f);
    // One batch keeps the painting order intact, which is what makes a
    // hovered control's bloom sit under its own ink instead of over it.
    TArray<FCanvasUVTri> Triangles;
    for (const ESh3dNavigationGlyph Glyph : GNavigationGlyphs)
    {
        AppendNavigationGlyph(Triangles, Glyph, Origin, ArtScale, Fade);
    }
    if (Triangles.Num() == 0)
    {
        CachedNavigationItem.Reset();
        return;
    }
    CachedNavigationItem = MakeUnique<FCanvasTriangleItem>(
        FVector2D::ZeroVector, FVector2D::ZeroVector, FVector2D::ZeroVector, GWhiteTexture);
    CachedNavigationItem->TriangleList = MoveTemp(Triangles);
    // `FCanvasItem` defaults to opaque, which would drop the halo's and
    // shadow's translucency and every antialiasing ramp.
    CachedNavigationItem->BlendMode = SE_BLEND_AlphaBlend;
    CachedNavigationViewport = Viewport;
    bNavigationGeometryDirty = false;
    Canvas->DrawItem(*CachedNavigationItem);
}

ESh3dNavigationGlyphState ASh3dViewerHUD::NavigationGlyphState(ESh3dNavigationGlyph Glyph) const
{
    if (bHasPressedGlyph && PressedGlyph == Glyph)
    {
        return ESh3dNavigationGlyphState::Pressed;
    }
    if (bHasHoveredGlyph && HoveredGlyph == Glyph)
    {
        return ESh3dNavigationGlyphState::Hovered;
    }
    return ESh3dNavigationGlyphState::Idle;
}

void ASh3dViewerHUD::SetActiveNavigationAction(ESh3dNavigationAction Action)
{
    bool bNewHasPressedGlyph = false;
    ESh3dNavigationGlyph NewPressedGlyph = PressedGlyph;
    if (Action != ESh3dNavigationAction::None)
    {
        for (const ESh3dNavigationGlyph Glyph : GNavigationGlyphs)
        {
            if (NavigationGlyphAction(Glyph) == Action)
            {
                NewPressedGlyph = Glyph;
                bNewHasPressedGlyph = true;
                break;
            }
        }
    }
    if (bHasPressedGlyph != bNewHasPressedGlyph
        || (bNewHasPressedGlyph && PressedGlyph != NewPressedGlyph))
    {
        bHasPressedGlyph = bNewHasPressedGlyph;
        PressedGlyph = NewPressedGlyph;
        bNavigationGeometryDirty = true;
    }
}

void ASh3dViewerHUD::SetNavigationPointerState(
    ESh3dNavigationGlyph* Hovered,
    ESh3dNavigationGlyph* Pressed)
{
    const bool bNewHasHoveredGlyph = Hovered != nullptr;
    const bool bNewHasPressedGlyph = Pressed != nullptr;
    if (bHasHoveredGlyph != bNewHasHoveredGlyph
        || bHasPressedGlyph != bNewHasPressedGlyph
        || (Hovered && (!bHasHoveredGlyph || HoveredGlyph != *Hovered))
        || (Pressed && (!bHasPressedGlyph || PressedGlyph != *Pressed)))
    {
        bHasHoveredGlyph = bNewHasHoveredGlyph;
        bHasPressedGlyph = bNewHasPressedGlyph;
        if (Hovered)
        {
            HoveredGlyph = *Hovered;
        }
        if (Pressed)
        {
            PressedGlyph = *Pressed;
        }
        bNavigationGeometryDirty = true;
    }
}

bool ASh3dViewerHUD::NavigationGlyphFromBridgeName(
    const FString& Name,
    ESh3dNavigationGlyph& OutGlyph)
{
    if (Name.IsEmpty())
    {
        return false;
    }
    for (const ESh3dNavigationGlyph Glyph : GNavigationGlyphs)
    {
        if (Name.Equals(NavigationGlyphBridgeName(Glyph), ESearchCase::IgnoreCase))
        {
            OutGlyph = Glyph;
            return true;
        }
    }
    return false;
}

/// Paints one control: the hover bloom, a dark halo, a drop shadow and the
/// ink, scaled around the control's own centre as it is hovered or pressed,
/// then the ripple a press emits.
void ASh3dViewerHUD::AppendNavigationGlyph(
    TArray<FCanvasUVTri>& Triangles,
    ESh3dNavigationGlyph Glyph,
    const FVector2D& Origin,
    float ArtScale,
    float Fade) const
{
    if (ArtScale <= 0.0f || Fade <= 0.0f)
    {
        return;
    }
    const FVector2D Pivot = NavigationGlyphPivot(Glyph);
    const int32 GlyphIndex = static_cast<int32>(Glyph);
    const float Hover = NavigationEaseOut(NavigationHover[GlyphIndex]);
    const float Down = NavigationEaseOut(NavigationPress[GlyphIndex]);
    const float Size = 1.0f + 0.05f * Hover - 0.12f * Down;
    const auto At = [&Origin, ArtScale, &Pivot, Size](const FVector2D& Point, float Offset)
    {
        return Origin + (Pivot + (Point - Pivot) * Size + FVector2D(0.0f, Offset)) * ArtScale;
    };
    const auto Device = [ArtScale](float Svg)
    {
        return FMath::Max(Svg * ArtScale, 0.7f);
    };
    const FVector2D PivotPoint = Origin + Pivot * ArtScale;
    const bool bZoom = Glyph == ESh3dNavigationGlyph::Plus || Glyph == ESh3dNavigationGlyph::Minus;
    const float InkWidth = Device(GNavigationInkWidth);

    FVector2D Bars[2][2];
    const int32 BarCount = NavigationGlyphBars(Glyph, Bars);
    FVector2D Triangle[3];
    const bool bHasTriangle = NavigationGlyphTriangle(Glyph, Triangle);
    FVector2D Path[7];
    FVector2D Arrowhead[3];
    const bool bHasLoop = NavigationGlyphLoopArt(Glyph, Path, Arrowhead);
    const TArray<FVector2D> LoopSource = bHasLoop ? NavigationPathPoints(Path) : TArray<FVector2D>();

    // Each layer reaches `Grow` pixels wider than the ink. Bloom layers only
    // stroke the outline; the others also fill the solid parts.
    const auto Layer = [&](float Offset, float Grow, const FLinearColor& Color, bool bBloom)
    {
        if (Color.A <= 0.0f)
        {
            return;
        }
        const float Width = InkWidth + Grow;
        for (int32 Index = 0; Index < BarCount; ++Index)
        {
            AppendStroke(Triangles, {At(Bars[Index][0], Offset), At(Bars[Index][1], Offset)}, Width, Color, false);
        }
        if (bHasTriangle)
        {
            const TArray<FVector2D> Outline = {
                At(Triangle[0], Offset), At(Triangle[1], Offset), At(Triangle[2], Offset)};
            if (!bBloom)
            {
                AppendConvexPolygon(Triangles, Outline, Color);
            }
            // A thin outline rounds the tips off like the SVG's round joins.
            AppendStroke(Triangles, Outline, bBloom ? Width : InkWidth * 0.5f + Grow, Color, true);
        }
        if (bHasLoop)
        {
            TArray<FVector2D> Curve;
            Curve.Reserve(LoopSource.Num());
            for (const FVector2D& Point : LoopSource)
            {
                Curve.Add(At(Point, Offset));
            }
            AppendStroke(Triangles, Curve, Width, Color, false);
            const TArray<FVector2D> Head = {
                At(Arrowhead[0], Offset), At(Arrowhead[1], Offset), At(Arrowhead[2], Offset)};
            if (!bBloom)
            {
                AppendConvexPolygon(Triangles, Head, Color);
            }
            AppendStroke(Triangles, Head, bBloom ? Width : InkWidth * 0.55f + Grow, Color, true);
        }
    };

    // Bloom, then the halo and drop shadow, then the ink itself.
    if (Hover > 0.0f)
    {
        Layer(0.0f, Device(GNavigationBloomWidth), WithAlpha(GNavigationAccent, 0.10f * Hover * Fade), true);
        Layer(0.0f, Device(14.0f), WithAlpha(GNavigationAccent, 0.22f * Hover * Fade), true);
    }
    Layer(0.0f, Device(GNavigationHaloWidth), FLinearColor(0.0f, 0.0f, 0.0f, 0.34f * Fade), false);
    Layer(
        GNavigationInkShadowOffset * (1.0f - 0.6f * Down),
        0.0f,
        FLinearColor(0.0f, 0.0f, 0.0f, (0.38f - 0.22f * Down) * Fade),
        false);
    const FLinearColor Ink = FMath::Lerp(FMath::Lerp(GNavigationInk, GNavigationAccent, Hover), GNavigationPressedInk, Down);
    Layer(0.0f, 0.0f, WithAlpha(Ink, (0.90f + 0.10f * Hover) * Fade), false);

    // Ripple emitted by a press.
    const float Ripple = NavigationRipple[GlyphIndex];
    if (Ripple < 1.0f)
    {
        const float Spread = NavigationEaseOut(Ripple);
        const float Radius = bZoom ? 16.0f + 26.0f * Spread : 30.0f + 44.0f * Spread;
        AppendStroke(
            Triangles, NavigationCircle(PivotPoint, Radius * ArtScale),
            Device(5.0f * (1.0f - Spread) + 0.5f),
            WithAlpha(GNavigationAccent, 0.7f * (1.0f - Ripple) * Fade), true);
    }
}

FVector2D ASh3dViewerHUD::LayoutViewportSize() const
{
    if (const ASh3dSceneActor* Scene = CachedSceneActor.Get())
    {
        const FIntPoint PhysicalSize = Scene->GetViewportPhysicalSize();
        if (PhysicalSize.X > 1 && PhysicalSize.Y > 1)
        {
            return FVector2D(PhysicalSize.X, PhysicalSize.Y);
        }
    }
    return Canvas
        ? FVector2D(Canvas->SizeX, Canvas->SizeY)
        : FVector2D(1.0f, 1.0f);
}

float ASh3dViewerHUD::NavigationScale() const
{
    return FMath::Clamp(LayoutViewportSize().Y / 540.0f, 1.0f, 1.5f);
}

FVector2D ASh3dViewerHUD::NavigationPadCenter() const
{
    const float Scale = NavigationScale();
    const float ViewHeight = LayoutViewportSize().Y;
    return FVector2D(56.0f * Scale, FMath::Max(150.0f * Scale, ViewHeight - 58.0f * Scale));
}

FVector2D ASh3dViewerHUD::NavigationPadOrigin() const
{
    const float Scale = NavigationScale();
    return NavigationPadCenter() - FVector2D(50.0f * Scale, 50.0f * Scale);
}

bool ASh3dViewerHUD::IsInfoButtonAt(const FVector2D& Point) const
{
    if (!Canvas)
    {
        return false;
    }
    constexpr float Radius = 16.0f;
    constexpr float Margin = 14.0f;
    const FVector2D Center(LayoutViewportSize().X - Margin - Radius, Margin + Radius);
    return FVector2D::Distance(Point, Center) <= Radius + 6.0f;
}

ESh3dNavigationAction ASh3dViewerHUD::NavigationActionAt(const FVector2D& Point) const
{
    ESh3dNavigationGlyph Glyph = ESh3dNavigationGlyph::Plus;
    return NavigationGlyphAt(Point, Glyph)
        ? NavigationGlyphAction(Glyph)
        : ESh3dNavigationAction::None;
}

bool ASh3dViewerHUD::NavigationGlyphAt(const FVector2D& Point, ESh3dNavigationGlyph& OutGlyph) const
{
    if (!Canvas)
    {
        return false;
    }
    const float ArtScale = GNavigationSvgScale * NavigationScale();
    if (ArtScale <= 0.0f)
    {
        return false;
    }
    const FVector2D Local = (Point - NavigationPadOrigin()) / ArtScale;
    // Walk the painting order backwards so the topmost control wins.
    for (int32 Index = UE_ARRAY_COUNT(GNavigationGlyphs) - 1; Index >= 0; --Index)
    {
        if (NavigationGlyphContains(GNavigationGlyphs[Index], Local))
        {
            OutGlyph = GNavigationGlyphs[Index];
            return true;
        }
    }
    return false;
}

void ASh3dViewerHUD::DrawCircleOutline(
    const FVector2D& Center,
    float Radius,
    const FLinearColor& Color,
    int32 Segments)
{
    Segments = FMath::Max(Segments, 8);
    const FColor LineColor = Color.ToFColor(true);
    FVector2D Previous = Center + FVector2D(Radius, 0.0f);
    for (int32 Index = 1; Index <= Segments; ++Index)
    {
        const float Angle = UE_TWO_PI * static_cast<float>(Index) / static_cast<float>(Segments);
        const FVector2D Current = Center + FVector2D(FMath::Cos(Angle), FMath::Sin(Angle)) * Radius;
        Draw2DLine(
            FMath::RoundToInt(Previous.X),
            FMath::RoundToInt(Previous.Y),
            FMath::RoundToInt(Current.X),
            FMath::RoundToInt(Current.Y),
            LineColor);
        Previous = Current;
    }
}

void ASh3dViewerHUD::DrawPolyline(
    const TArray<FVector2D>& Points,
    const FLinearColor& Color,
    bool bClosed)
{
    if (Points.Num() < 2)
    {
        return;
    }
    const FColor LineColor = Color.ToFColor(true);
    for (int32 Index = 1; Index < Points.Num(); ++Index)
    {
        Draw2DLine(
            FMath::RoundToInt(Points[Index - 1].X),
            FMath::RoundToInt(Points[Index - 1].Y),
            FMath::RoundToInt(Points[Index].X),
            FMath::RoundToInt(Points[Index].Y),
            LineColor);
    }
    if (bClosed)
    {
        Draw2DLine(
            FMath::RoundToInt(Points.Last().X),
            FMath::RoundToInt(Points.Last().Y),
            FMath::RoundToInt(Points[0].X),
            FMath::RoundToInt(Points[0].Y),
            LineColor);
    }
}
