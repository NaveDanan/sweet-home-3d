#pragma once

#include "CanvasItem.h"
#include "CoreMinimal.h"
#include "GameFramework/HUD.h"
#include "Sh3dViewerHUD.generated.h"

enum class ESh3dNavigationAction : uint8
{
    None,
    TurnLeft,
    GoForward,
    TurnRight,
    GoBackward,
    TurnUp,
    TurnDown,
    StrafeLeft,
    StrafeRight,
    ElevateUp,
    ElevateDown,
};

/// One drawn control of the navigation pad, ported from the same reference
/// artwork the host renders: four solid triangles translate the camera, the
/// centre `+`/`-` pair zooms in and out, and four curved loop arrows
/// rotate it. Coordinates live in the artwork's 600-unit artboard, which is
/// mapped onto the pad's 100-unit layout box, exactly like `NavigationGlyph`
/// in the host.
enum class ESh3dNavigationGlyph : uint8
{
    Plus,
    Minus,
    TriangleUp,
    TriangleDown,
    TriangleLeft,
    TriangleRight,
    LoopTop,
    LoopBottom,
    LoopLeft,
    LoopRight,
};

/// Visual state of one pad control, mirroring the reference artwork's `:hover`
/// and `.is-pressed` rules.
enum class ESh3dNavigationGlyphState : uint8
{
    Idle,
    Hovered,
    Pressed,
};

UCLASS()
class SWEETHOME3DUNREAL_API ASh3dViewerHUD : public AHUD
{
    GENERATED_BODY()

public:
    virtual void DrawHUD() override;

    bool IsInfoPanelVisible() const { return bInfoPanelVisible; }
    void ToggleInfoPanel() { bInfoPanelVisible = !bInfoPanelVisible; }
    void SetInfoPanelVisible(bool bVisible) { bInfoPanelVisible = bVisible; }
    bool IsInfoButtonAt(const FVector2D& Point) const;
    ESh3dNavigationAction NavigationActionAt(const FVector2D& Point) const;
    /// Resolves the drawn control under `Point`, which the pad needs so it can
    /// highlight exactly the artwork the pointer is over.
    bool NavigationGlyphAt(const FVector2D& Point, ESh3dNavigationGlyph& OutGlyph) const;
    void SetActiveNavigationAction(ESh3dNavigationAction Action);
    /// Pointer state published by the host. The embedded child window is
    /// click-through, so Unreal never sees the pointer and the host resolves
    /// which control is hovered and which one is held for us.
    void SetNavigationPointerState(ESh3dNavigationGlyph* Hovered, ESh3dNavigationGlyph* Pressed);
    /// Parses a control name from the host bridge. Returns false for the empty
    /// name, which means "no control".
    static bool NavigationGlyphFromBridgeName(const FString& Name, ESh3dNavigationGlyph& OutGlyph);

private:
    bool bInfoPanelVisible = false;
    bool bHasHoveredGlyph = false;
    bool bHasPressedGlyph = false;
    ESh3dNavigationGlyph HoveredGlyph = ESh3dNavigationGlyph::Plus;
    ESh3dNavigationGlyph PressedGlyph = ESh3dNavigationGlyph::Plus;
    FIntPoint CachedNavigationViewport = FIntPoint::ZeroValue;
    bool bNavigationGeometryDirty = true;
    float NavigationHover[10] = {};
    float NavigationPress[10] = {};
    /// Progress of the ripple each control emits when pressed; 1 is spent.
    float NavigationRipple[10] = {1.0f, 1.0f, 1.0f, 1.0f, 1.0f, 1.0f, 1.0f, 1.0f, 1.0f, 1.0f};
    bool bNavigationHeld[10] = {};
    /// Overall opacity of the pad: it fades in when first shown, then rests a
    /// little dimmed until the pointer engages a control.
    float NavigationPresence = 0.0f;
    TUniquePtr<FCanvasTriangleItem> CachedNavigationItem;
    TWeakObjectPtr<class ASh3dSceneActor> CachedSceneActor;

    void DrawInfoButton();
    void DrawInfoPanel();
    void DrawNavigationGuide();
    void DrawCircleOutline(const FVector2D& Center, float Radius, const FLinearColor& Color, int32 Segments = 32);
    void DrawPolyline(const TArray<FVector2D>& Points, const FLinearColor& Color, bool bClosed = false);
    void AppendNavigationGlyph(
        TArray<struct FCanvasUVTri>& Triangles,
        ESh3dNavigationGlyph Glyph,
        const FVector2D& Origin,
        float ArtScale,
        float Fade) const;
    ESh3dNavigationGlyphState NavigationGlyphState(ESh3dNavigationGlyph Glyph) const;
    FVector2D LayoutViewportSize() const;
    float NavigationScale() const;
    FVector2D NavigationPadCenter() const;
    FVector2D NavigationPadOrigin() const;
};
