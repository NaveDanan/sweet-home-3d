//! Coordinated technical drawing sets and fixed-scale vector export.

use std::collections::BTreeMap;

use glam::Vec2;
use pdf_writer::{Content, Finish, Name, Pdf, Rect, Ref, Str, TextStr};
use sh3d_core::{
    Home, ObjectId,
    drawing::{
        DrawingSet, DrawingSheet, DrawingView, DrawingViewKind, GroundSampling, PaperSize,
        SheetViewport, TitleBlock,
    },
    terrain::{GradingKind, PlanPoint, Side},
};
use sh3d_render::{
    Color, DrawPrimitive, LengthUnitSystem, ModelRect, PlanDisplayList, PrimitiveGeometry,
    StyleRole,
    drawing_view::{
        PrimitiveClass, ViewBounds, ViewDrawing, ViewFill, ViewPrimitive,
        drawing_view_geometry_with_unit,
    },
    elevation_format::{elevation_unit_suffix, format_elevation},
};
use sh3d_terrain::evaluate_cached;
use thiserror::Error;

use crate::pdf::{PdfFont, draw_drawing_set_furniture, draw_primitive, flate_pdf_stream};
use crate::{PdfError, PdfOptions, PdfRasterPage};

const POINTS_PER_MM: f32 = 72.0 / 25.4;
const POINTS_PER_CM: f32 = 72.0 / 2.54;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DrawingSetPdfOptions {
    pub pdf: PdfOptions,
    pub drawing_unit: LengthUnitSystem,
    /// Frozen raster captured from the same Home snapshot as the set export.
    /// If absent, View3d viewports receive a labelled placeholder.
    pub view_3d: Option<PdfRasterPage>,
}

impl Default for DrawingSetPdfOptions {
    fn default() -> Self {
        Self {
            pdf: PdfOptions::default(),
            drawing_unit: LengthUnitSystem::Metric,
            view_3d: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SheetSvgOptions {
    pub title: String,
    pub creator: String,
    pub unit: LengthUnitSystem,
}

impl Default for SheetSvgOptions {
    fn default() -> Self {
        Self {
            title: String::new(),
            creator: "Sweet Home 3D Rust".into(),
            unit: LengthUnitSystem::Metric,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ViewSvgOptions {
    pub unit: LengthUnitSystem,
}

impl Default for ViewSvgOptions {
    fn default() -> Self {
        Self {
            unit: LengthUnitSystem::Metric,
        }
    }
}

#[derive(Debug, Error)]
pub enum DrawingSetError {
    #[error("the drawing set contains no included sheets matching the selection")]
    NoSheets,
    #[error("sheet {sheet} refers to missing view {view}")]
    MissingView { sheet: String, view: ObjectId },
    #[error("drawing sheet {0} no longer exists")]
    MissingSheet(ObjectId),
    #[error("viewport {viewport} has an invalid scale or frame")]
    InvalidViewport { viewport: ObjectId },
    #[error("could not derive view {view}: {message}")]
    View { view: String, message: String },
    #[error(transparent)]
    Pdf(#[from] PdfError),
}

#[derive(Debug, Clone, PartialEq)]
pub struct DrawingSheetLayout {
    pub size_mm: [f64; 2],
    pub margin_mm: f64,
    pub viewports: Vec<DrawingSheetViewportLayout>,
    /// Bottom-right title block in top-left sheet coordinates.
    pub title_block_mm: [f64; 4],
}

#[derive(Debug, Clone, PartialEq)]
pub struct DrawingSheetViewportLayout {
    pub viewport_id: ObjectId,
    /// X, Y, width and height in millimetres from the sheet's top-left.
    pub frame_mm: [f64; 4],
    pub title_baseline_mm: f64,
}

/// Shared sheet composition used by PDF and desktop preview.
pub fn drawing_sheet_layout(sheet: &DrawingSheet) -> Result<DrawingSheetLayout, DrawingSetError> {
    let (width_mm, height_mm) = sheet.size_mm();
    let mut viewports = Vec::with_capacity(sheet.viewports.len());
    for viewport in &sheet.viewports {
        validate_viewport(viewport)?;
        viewports.push(DrawingSheetViewportLayout {
            viewport_id: viewport.id.clone(),
            frame_mm: [
                viewport.position_mm[0],
                viewport.position_mm[1],
                viewport.size_mm[0],
                viewport.size_mm[1],
            ],
            title_baseline_mm: viewport.position_mm[1] + viewport.size_mm[1] + 4.0,
        });
    }
    let title_width = (width_mm - sheet.margin_mm * 2.0).clamp(1.0, 185.0);
    let title_height = (height_mm - sheet.margin_mm * 2.0).clamp(1.0, 32.0);
    Ok(DrawingSheetLayout {
        size_mm: [width_mm, height_mm],
        margin_mm: sheet.margin_mm,
        viewports,
        title_block_mm: [
            width_mm - sheet.margin_mm - title_width,
            height_mm - sheet.margin_mm - title_height,
            title_width,
            title_height,
        ],
    })
}

/// Converts a model-space centimetre length to paper millimetres at a scale
/// denominator (100 means 1:100).
pub fn model_cm_to_paper_mm(model_cm: f64, scale: f64) -> f64 {
    model_cm * 10.0 / scale
}

/// Builds a useful A3 landscape starter set from the current Home Model.
pub fn default_drawing_set(home: &Home) -> DrawingSet {
    let mut set = DrawingSet {
        title_block: TitleBlock {
            project: home.name.clone().unwrap_or_else(|| "Untitled".into()),
            ..TitleBlock::default()
        },
        ..DrawingSet::default()
    };
    let (min, max) = home_plan_bounds(home);
    let center = PlanPoint::new((min.x + max.x) * 0.5, (min.y + max.y) * 0.5);
    let diagonal = min.distance(max).max(2000.0);

    push_view_sheet(
        &mut set,
        DrawingView::new("Site / grading plan", DrawingViewKind::SitePlan),
        200.0,
    );
    for level in &home.levels {
        push_view_sheet(
            &mut set,
            DrawingView::new(
                format!("{} floor plan", level.name),
                DrawingViewKind::FloorPlan {
                    level_id: Some(level.id.clone()),
                },
            ),
            100.0,
        );
    }

    let north = f64::from(home.compass.north_direction);
    for (name, facing) in [
        ("North elevation", north + std::f64::consts::FRAC_PI_2),
        ("East elevation", north + std::f64::consts::PI),
        ("South elevation", north - std::f64::consts::FRAC_PI_2),
        ("West elevation", north),
    ] {
        push_view_sheet(
            &mut set,
            DrawingView::new(
                name,
                DrawingViewKind::Elevation {
                    facing,
                    ground: GroundSampling::default(),
                    depth_cm: diagonal,
                },
            ),
            100.0,
        );
    }

    let main_axis = main_downhill_direction(home, center).unwrap_or_else(|| {
        if max.x - min.x >= max.y - min.y {
            0.0
        } else {
            std::f64::consts::FRAC_PI_2
        }
    });
    for (identifier, angle, name) in [
        ("A", main_axis, "Longitudinal site / building section"),
        (
            "B",
            main_axis + std::f64::consts::FRAC_PI_2,
            "Transverse site / building section",
        ),
    ] {
        let direction = PlanPoint::new(angle.cos(), angle.sin());
        let half = diagonal * 0.65;
        push_view_sheet(
            &mut set,
            DrawingView::new(
                format!("Section {identifier} — {name}"),
                DrawingViewKind::Section {
                    identifier: identifier.into(),
                    start: PlanPoint::new(
                        center.x - direction.x * half,
                        center.y - direction.y * half,
                    ),
                    end: PlanPoint::new(
                        center.x + direction.x * half,
                        center.y + direction.y * half,
                    ),
                    look: Side::Left,
                    depth_cm: diagonal,
                },
            ),
            100.0,
        );
    }

    if let Some(terrain) = home.active_terrain() {
        for control in &terrain.grading {
            if matches!(&control.kind, GradingKind::Path(path) if path.width > 0.0) {
                push_view_sheet(
                    &mut set,
                    DrawingView::new(
                        format!("{} profile", control.display_name()),
                        DrawingViewKind::Profile {
                            control_id: control.id.clone(),
                        },
                    ),
                    200.0,
                );
            }
        }
    }
    push_view_sheet(
        &mut set,
        DrawingView::new("Furniture schedule", DrawingViewKind::FurnitureSchedule),
        1.0,
    );
    push_view_sheet(
        &mut set,
        DrawingView::new("3D presentation", DrawingViewKind::View3d),
        1.0,
    );
    set
}

fn push_view_sheet(set: &mut DrawingSet, view: DrawingView, scale: f64) {
    let sequence = set.sheets.len() + 1;
    let sheet_id = ObjectId::generated("sheet");
    let viewport = SheetViewport {
        id: ObjectId::generated("viewport"),
        view_id: view.id.clone(),
        scale,
        position_mm: [15.0, 15.0],
        size_mm: [390.0, 235.0],
        center: None,
        show_title: true,
    };
    set.sheets.push(DrawingSheet {
        id: sheet_id,
        number: format!("A-{sequence:03}"),
        title: view.name.clone(),
        paper: PaperSize::A3,
        landscape: true,
        margin_mm: 10.0,
        revision: String::new(),
        date: String::new(),
        viewports: vec![viewport],
        included: true,
    });
    set.views.push(view);
}

fn home_plan_bounds(home: &Home) -> (PlanPoint, PlanPoint) {
    let mut min = PlanPoint::new(f64::INFINITY, f64::INFINITY);
    let mut max = PlanPoint::new(f64::NEG_INFINITY, f64::NEG_INFINITY);
    let mut include = |point: PlanPoint| {
        min.x = min.x.min(point.x);
        min.y = min.y.min(point.y);
        max.x = max.x.max(point.x);
        max.y = max.y.max(point.y);
    };
    if let Some(site) = &home.site {
        for point in site.corners() {
            include(PlanPoint::new(f64::from(point.x), f64::from(point.y)));
        }
    }
    for wall in &home.walls {
        for point in home.wall_plan_points(wall) {
            include(PlanPoint::new(f64::from(point.x), f64::from(point.y)));
        }
    }
    if let Some(terrain) = home.active_terrain() {
        let evaluation = evaluate_cached(terrain);
        for surface in [&evaluation.existing, &evaluation.proposed]
            .into_iter()
            .flatten()
        {
            if let Some((lo, hi)) = surface.bounds() {
                include(lo);
                include(hi);
            }
        }
    }
    if !min.x.is_finite() {
        (
            PlanPoint::new(-1000.0, -1000.0),
            PlanPoint::new(1000.0, 1000.0),
        )
    } else {
        (min, max)
    }
}

fn main_downhill_direction(home: &Home, center: PlanPoint) -> Option<f64> {
    let terrain = home.active_terrain()?;
    let evaluation = evaluate_cached(terrain);
    let surface = evaluation
        .proposed
        .as_ref()
        .or(evaluation.existing.as_ref())?;
    surface
        .slope(center)
        .filter(|slope| !slope.flat)
        .or_else(|| {
            surface
                .mesh()
                .vertices
                .iter()
                .find_map(|vertex| surface.slope(vertex.plan()).filter(|slope| !slope.flat))
        })
        .map(|slope| slope.downhill)
}

/// Exports each included DrawingSheet as one page. Callers should pass a
/// cloned `Home` snapshot (and a raster captured from that snapshot) to keep
/// the set coordinated.
pub fn export_drawing_set_pdf(
    home: &Home,
    set: &DrawingSet,
    sheet_filter: Option<&[ObjectId]>,
    options: &DrawingSetPdfOptions,
) -> Result<Vec<u8>, DrawingSetError> {
    let sheets = set
        .sheets
        .iter()
        .filter(|sheet| {
            sheet.included && sheet_filter.is_none_or(|ids| ids.iter().any(|id| id == &sheet.id))
        })
        .collect::<Vec<_>>();
    if sheets.is_empty() {
        return Err(DrawingSetError::NoSheets);
    }

    let mut snapshot = home.clone();
    snapshot.drawing_set = Some(set.clone());
    let mut drawings = BTreeMap::new();
    for sheet in &sheets {
        for viewport in &sheet.viewports {
            validate_viewport(viewport)?;
            let view = set
                .view(&viewport.view_id)
                .ok_or_else(|| DrawingSetError::MissingView {
                    sheet: sheet.number.clone(),
                    view: viewport.view_id.clone(),
                })?;
            if !matches!(
                view.kind,
                DrawingViewKind::FurnitureSchedule | DrawingViewKind::View3d
            ) && !drawings.contains_key(&view.id)
            {
                let drawing =
                    drawing_view_geometry_with_unit(&snapshot, view, options.drawing_unit)
                        .map_err(|message| DrawingSetError::View {
                            view: view.name.clone(),
                            message,
                        })?;
                drawings.insert(view.id.clone(), drawing);
            }
        }
    }

    let font = PdfFont::load(&options.pdf.font_mode)?;
    let catalog_id = Ref::new(1);
    let pages_id = Ref::new(2);
    let font_id = Ref::new(3);
    let info_id = Ref::new(3 + font.object_count());
    let mut next_ref = info_id.get() + 1;
    let mut refs = Vec::with_capacity(sheets.len());
    for sheet in &sheets {
        let page = Ref::new(next_ref);
        next_ref += 1;
        let content = Ref::new(next_ref);
        next_ref += 1;
        let has_3d = sheet.viewports.iter().any(|viewport| {
            set.view(&viewport.view_id)
                .is_some_and(|view| matches!(view.kind, DrawingViewKind::View3d))
        });
        let image = (has_3d && options.view_3d.is_some()).then(|| {
            let image = Ref::new(next_ref);
            next_ref += 1;
            image
        });
        refs.push(SheetRefs {
            page,
            content,
            image,
        });
    }

    let mut pdf = Pdf::new();
    pdf.catalog(catalog_id).pages(pages_id);
    pdf.pages(pages_id)
        .kids(refs.iter().map(|refs| refs.page))
        .count(i32::try_from(refs.len()).unwrap_or(i32::MAX));
    font.write(&mut pdf, font_id);
    pdf.document_info(info_id)
        .title(TextStr(&options.pdf.title))
        .author(TextStr(&options.pdf.author))
        .creator(TextStr(&options.pdf.creator))
        .producer(TextStr("pdf-writer / Sweet Home 3D Rust drawing set"));

    for (sheet, refs) in sheets.iter().zip(&refs) {
        let layout = drawing_sheet_layout(sheet)?;
        let page_width = layout.size_mm[0] as f32 * POINTS_PER_MM;
        let page_height = layout.size_mm[1] as f32 * POINTS_PER_MM;
        let mut content = Content::new();
        draw_sheet_border(&mut content, sheet, page_width, page_height);
        for (index, (viewport, viewport_layout)) in
            sheet.viewports.iter().zip(&layout.viewports).enumerate()
        {
            let view = set
                .view(&viewport.view_id)
                .expect("view references validated before PDF allocation");
            let frame = viewport_rect(viewport_layout, page_height);
            content
                .save_state()
                .rect(frame.x1, frame.y1, frame.x2 - frame.x1, frame.y2 - frame.y1)
                .clip_nonzero()
                .end_path();
            match &view.kind {
                DrawingViewKind::FurnitureSchedule => {
                    draw_drawing_set_furniture(&mut content, &snapshot, frame, &options.pdf, &font);
                }
                DrawingViewKind::View3d => {
                    if options.view_3d.is_some() {
                        draw_raster_view(&mut content, frame, Name(b"Im1"));
                    } else {
                        draw_placeholder(
                            &mut content,
                            frame,
                            "3D RENDER NOT SUPPLIED — capture a frozen 3D image for this export",
                            &font,
                        );
                    }
                }
                _ => {
                    let drawing = &drawings[&view.id];
                    draw_viewport_drawing(&mut content, drawing, viewport, frame, &font);
                }
            }
            content.restore_state();
            content
                .save_state()
                .set_stroke_gray(0.0)
                .set_line_width(0.18 * POINTS_PER_MM)
                .rect(frame.x1, frame.y1, frame.x2 - frame.x1, frame.y2 - frame.y1)
                .stroke()
                .restore_state();
            if viewport.show_title {
                let reference = set
                    .sheet_reference(&view.id)
                    .map_or_else(String::new, |(number, position)| {
                        format!("  [{position}/{number}]")
                    });
                let scale = if matches!(
                    view.kind,
                    DrawingViewKind::FurnitureSchedule | DrawingViewKind::View3d
                ) {
                    "NTS".into()
                } else {
                    format!("1:{:.0}", viewport.scale)
                };
                draw_text(
                    &mut content,
                    frame.x1,
                    page_height - viewport_layout.title_baseline_mm as f32 * POINTS_PER_MM,
                    9.0,
                    &format!("{}. {}{}  —  {scale}", index + 1, view.name, reference),
                    &font,
                );
            }
            if matches!(
                view.kind,
                DrawingViewKind::FloorPlan { .. } | DrawingViewKind::SitePlan
            ) {
                draw_north_arrow(
                    &mut content,
                    frame.x2 - 18.0,
                    frame.y2 - 28.0,
                    f64::from(home.compass.north_direction),
                    &font,
                );
            }
            if !matches!(
                view.kind,
                DrawingViewKind::FurnitureSchedule | DrawingViewKind::View3d
            ) {
                draw_scale_bar(
                    &mut content,
                    frame.x1 + 8.0,
                    frame.y1 + 8.0,
                    viewport.scale,
                    &font,
                );
            }
        }
        draw_legend(
            &mut content,
            sheet.margin_mm as f32 * POINTS_PER_MM,
            72.0,
            &font,
        );
        draw_title_block(
            &mut content,
            &snapshot,
            set,
            sheet,
            &layout,
            page_width,
            page_height,
            &options.pdf,
            options.drawing_unit,
            &font,
        );
        pdf.stream(refs.content, &content.finish());

        let mut page = pdf.page(refs.page);
        page.media_box(Rect::new(0.0, 0.0, page_width, page_height))
            .parent(pages_id)
            .contents(refs.content);
        let mut resources = page.resources();
        resources.fonts().pair(Name(b"F1"), font_id);
        if let Some(image) = refs.image {
            resources.x_objects().pair(Name(b"Im1"), image);
        }
        resources.finish();
        page.finish();
        if let (Some(image_id), Some(image)) = (refs.image, options.view_3d.as_ref()) {
            let compressed = flate_pdf_stream(&image.rgb8);
            let mut xobject = pdf.image_xobject(image_id, &compressed);
            xobject
                .width(i32::try_from(image.width).unwrap_or(i32::MAX))
                .height(i32::try_from(image.height).unwrap_or(i32::MAX))
                .bits_per_component(8);
            xobject.pair(Name(b"Filter"), Name(b"FlateDecode"));
            xobject.color_space().device_rgb();
        }
    }
    Ok(pdf.finish())
}

struct SheetRefs {
    page: Ref,
    content: Ref,
    image: Option<Ref>,
}

fn validate_viewport(viewport: &SheetViewport) -> Result<(), DrawingSetError> {
    if !viewport.scale.is_finite()
        || viewport.scale <= 0.0
        || viewport
            .position_mm
            .iter()
            .chain(&viewport.size_mm)
            .any(|value| !value.is_finite())
        || viewport.size_mm[0] <= 0.0
        || viewport.size_mm[1] <= 0.0
    {
        Err(DrawingSetError::InvalidViewport {
            viewport: viewport.id.clone(),
        })
    } else {
        Ok(())
    }
}

fn viewport_rect(viewport: &DrawingSheetViewportLayout, page_height: f32) -> Rect {
    let x = viewport.frame_mm[0] as f32 * POINTS_PER_MM;
    let width = viewport.frame_mm[2] as f32 * POINTS_PER_MM;
    let height = viewport.frame_mm[3] as f32 * POINTS_PER_MM;
    let y = page_height - (viewport.frame_mm[1] + viewport.frame_mm[3]) as f32 * POINTS_PER_MM;
    Rect::new(x, y, x + width, y + height)
}

fn prepared_sheet_plan_primitives(
    plan: &PlanDisplayList,
    center: [f64; 2],
    scale: f64,
    frame_size_mm: [f64; 2],
) -> Vec<DrawPrimitive> {
    let model_cm_per_mm = scale / 10.0;
    let minimum_stroke_cm = (0.13 * model_cm_per_mm) as f32;
    let minimum_text_cm = (2.2 * model_cm_per_mm) as f32;
    let factor = 10.0 / scale;
    let mut occupied_terrain_labels: Vec<[f64; 4]> = Vec::new();
    plan.primitives()
        .iter()
        .filter_map(|primitive| {
            let mut primitive = primitive.clone();
            if primitive.style.role == StyleRole::SectionMarker
                && let PrimitiveGeometry::Circle { radius_cm, .. } = &mut primitive.geometry
            {
                *radius_cm = radius_cm.max((7.0 * model_cm_per_mm) as f32);
            }
            if let Some(stroke) = &mut primitive.style.stroke {
                stroke.width_cm = stroke.width_cm.max(minimum_stroke_cm);
                stroke.color = Color::BLACK;
            }
            let Some(text) = &mut primitive.style.text else {
                return Some(primitive);
            };
            text.color = Color::BLACK;
            text.size_cm = text.size_cm.max(minimum_text_cm);
            if let Some(outline_size) = &mut text.layout.outline_font_size {
                *outline_size = outline_size.max(minimum_text_cm);
            }
            let PrimitiveGeometry::Text {
                position_cm, value, ..
            } = &primitive.geometry
            else {
                return Some(primitive);
            };
            let terrain_label = matches!(
                primitive.style.role,
                StyleRole::TerrainExistingContour
                    | StyleRole::TerrainProposedContour
                    | StyleRole::TerrainSpotElevation
                    | StyleRole::TerrainIssue
            );
            if !terrain_label {
                return Some(primitive);
            }
            let x = frame_size_mm[0] * 0.5 + (f64::from(position_cm.x) - center[0]) * factor;
            let y = frame_size_mm[1] * 0.5 + (f64::from(position_cm.y) - center[1]) * factor;
            let line_count = value.lines().count().max(1) as f64;
            let max_chars = value
                .lines()
                .map(str::chars)
                .map(Iterator::count)
                .max()
                .unwrap_or(1) as f64;
            let size_mm = f64::from(text.size_cm) * factor;
            let bounds = [
                x - max_chars * size_mm * 0.3,
                y - line_count * size_mm * 0.6,
                x + max_chars * size_mm * 0.3,
                y + line_count * size_mm * 0.6,
            ];
            if occupied_terrain_labels.iter().any(|other| {
                bounds[0] < other[2]
                    && bounds[2] > other[0]
                    && bounds[1] < other[3]
                    && bounds[3] > other[1]
            }) {
                None
            } else {
                occupied_terrain_labels.push(bounds);
                Some(primitive)
            }
        })
        .collect()
}

fn draw_viewport_drawing(
    content: &mut Content,
    drawing: &ViewDrawing,
    viewport: &SheetViewport,
    frame: Rect,
    font: &PdfFont,
) {
    let center = viewport.center.unwrap_or([
        (drawing.bounds.min[0] + drawing.bounds.max[0]) * 0.5,
        (drawing.bounds.min[1] + drawing.bounds.max[1]) * 0.5,
    ]);
    let scale = POINTS_PER_CM / viewport.scale as f32;
    let plan_coordinates = drawing.plan.is_some();
    if let Some(plan) = &drawing.plan {
        let half_width = f64::from(frame.x2 - frame.x1) / f64::from(scale) * 0.5;
        let half_height = f64::from(frame.y2 - frame.y1) / f64::from(scale) * 0.5;
        let bounds = ModelRect::new(
            Vec2::new(
                (center[0] - half_width) as f32,
                (center[1] - half_height) as f32,
            ),
            Vec2::new(
                (center[0] + half_width) as f32,
                (center[1] + half_height) as f32,
            ),
        );
        let frame_size_mm = [
            f64::from(frame.x2 - frame.x1) / f64::from(POINTS_PER_MM),
            f64::from(frame.y2 - frame.y1) / f64::from(POINTS_PER_MM),
        ];
        for primitive in prepared_sheet_plan_primitives(plan, center, viewport.scale, frame_size_mm)
        {
            draw_primitive(
                content,
                &primitive,
                bounds,
                scale,
                Vec2::new(frame.x1, frame.y1),
                None,
                font,
            );
        }
    }
    let map = |point: [f64; 2]| {
        [
            (f64::from(frame.x1 + frame.x2) * 0.5 + (point[0] - center[0]) * f64::from(scale))
                as f32,
            (f64::from(frame.y1 + frame.y2) * 0.5
                + (point[1] - center[1])
                    * f64::from(scale)
                    * if plan_coordinates { -1.0 } else { 1.0 }) as f32,
        ]
    };
    for primitive in &drawing.primitives {
        draw_technical_primitive(content, primitive, viewport.scale, map, frame, font);
    }
}

fn draw_technical_primitive(
    content: &mut Content,
    primitive: &ViewPrimitive,
    scale_denominator: f64,
    map: impl Fn([f64; 2]) -> [f32; 2],
    frame: Rect,
    font: &PdfFont,
) {
    match primitive {
        ViewPrimitive::Text {
            position_cm,
            text,
            size_mm,
            offset_mm,
            ..
        } => {
            let mut position = map(*position_cm);
            position[0] += offset_mm[0] as f32 * POINTS_PER_MM;
            position[1] += offset_mm[1] as f32 * POINTS_PER_MM;
            draw_text(
                content,
                position[0],
                position[1],
                (*size_mm as f32) * POINTS_PER_MM,
                text,
                font,
            );
        }
        ViewPrimitive::Polyline {
            points_cm,
            closed,
            class,
            fill,
        } => {
            if points_cm.len() < 2 {
                return;
            }
            let mapped = points_cm
                .iter()
                .map(|point| map(*point))
                .collect::<Vec<_>>();
            if *fill == Some(ViewFill::EarthHatch) {
                content.save_state().set_fill_gray(0.96);
                append_polyline(content, &mapped, true);
                content.fill_nonzero().restore_state();
                content.save_state();
                append_polyline(content, &mapped, true);
                content.clip_nonzero().end_path();
                content
                    .set_stroke_gray(0.55)
                    .set_line_width(0.13 * POINTS_PER_MM);
                let step = 3.0 * POINTS_PER_MM;
                let span = (frame.x2 - frame.x1) + (frame.y2 - frame.y1);
                let mut x = frame.x1 - (frame.y2 - frame.y1);
                while x < frame.x2 {
                    content
                        .move_to(x, frame.y1)
                        .line_to(x + span, frame.y2)
                        .stroke();
                    x += step;
                }
                content.restore_state();
                return;
            }
            content.save_state();
            if let Some(fill) = fill {
                match fill {
                    ViewFill::CutPoche => {
                        content.set_fill_gray(0.22);
                    }
                    ViewFill::EarthHatch => unreachable!("earth hatch returns above"),
                    ViewFill::WhiteMask => {
                        content.set_fill_gray(1.0);
                    }
                };
            }
            let (width_mm, dashed) = class_style(*class);
            content
                .set_stroke_gray(0.0)
                .set_line_width(width_mm * POINTS_PER_MM);
            if dashed {
                content.set_dash_pattern([3.0 * POINTS_PER_MM, 1.5 * POINTS_PER_MM], 0.0);
            }
            append_polyline(content, &mapped, *closed);
            match (fill.is_some(), true) {
                (true, true) => {
                    content.fill_nonzero_and_stroke();
                }
                (false, true) => {
                    content.stroke();
                }
                _ => {}
            }
            content.restore_state();

            let _ = scale_denominator;
        }
    }
}

fn append_polyline(content: &mut Content, points: &[[f32; 2]], closed: bool) {
    if let Some(first) = points.first() {
        content.move_to(first[0], first[1]);
        for point in &points[1..] {
            content.line_to(point[0], point[1]);
        }
        if closed {
            content.close_path();
        }
    }
}

fn class_style(class: PrimitiveClass) -> (f32, bool) {
    match class {
        PrimitiveClass::Cut => (0.70, false),
        PrimitiveClass::Visible => (0.35, false),
        PrimitiveClass::Hidden => (0.25, true),
        PrimitiveClass::Background => (0.18, false),
        PrimitiveClass::GroundExisting => (0.25, true),
        PrimitiveClass::GroundProposed => (0.50, false),
        PrimitiveClass::Dimension | PrimitiveClass::Annotation => (0.18, false),
    }
}

fn draw_sheet_border(
    content: &mut Content,
    sheet: &DrawingSheet,
    page_width: f32,
    page_height: f32,
) {
    let margin = sheet.margin_mm as f32 * POINTS_PER_MM;
    content
        .save_state()
        .set_stroke_gray(0.0)
        .set_line_width(0.35 * POINTS_PER_MM)
        .rect(
            margin,
            margin,
            page_width - 2.0 * margin,
            page_height - 2.0 * margin,
        )
        .stroke()
        .restore_state();
}

fn draw_title_block(
    content: &mut Content,
    home: &Home,
    set: &DrawingSet,
    sheet: &DrawingSheet,
    layout: &DrawingSheetLayout,
    page_width: f32,
    page_height: f32,
    options: &PdfOptions,
    unit: LengthUnitSystem,
    font: &PdfFont,
) {
    let [left, top, width_mm, height_mm] = layout.title_block_mm;
    let x = left as f32 * POINTS_PER_MM;
    let width = width_mm as f32 * POINTS_PER_MM;
    let height = height_mm as f32 * POINTS_PER_MM;
    let y = page_height - (top + height_mm) as f32 * POINTS_PER_MM;
    debug_assert!((x + width - (page_width - sheet.margin_mm as f32 * POINTS_PER_MM)).abs() < 0.1);
    content
        .save_state()
        .set_stroke_gray(0.0)
        .set_line_width(0.18 * POINTS_PER_MM)
        .rect(x, y, width, height)
        .move_to(x + width * 0.65, y)
        .line_to(x + width * 0.65, y + height)
        .move_to(x, y + height * 0.52)
        .line_to(x + width, y + height * 0.52)
        .stroke()
        .restore_state();
    let datum = home.active_terrain().map_or_else(
        || "Datum: model reference zero".to_owned(),
        |terrain| {
            format!(
                "Datum: {}  reference {} {}",
                terrain.datum.vertical_datum,
                format_elevation(terrain.datum.reference_elevation_cm, unit, false),
                elevation_unit_suffix(unit)
            )
        },
    );
    let scales = sheet
        .viewports
        .iter()
        .filter(|viewport| viewport.scale > 1.0)
        .map(|viewport| format!("1:{:.0}", viewport.scale))
        .collect::<Vec<_>>()
        .join(", ");
    draw_text(
        content,
        x + 6.0,
        y + height - 13.0,
        10.0,
        &set.title_block.project,
        font,
    );
    draw_text(content, x + 6.0, y + height - 27.0, 8.0, &sheet.title, font);
    draw_text(
        content,
        x + 6.0,
        y + height * 0.52 - 12.0,
        7.0,
        &format!("CLIENT {}", set.title_block.client),
        font,
    );
    draw_text(
        content,
        x + 6.0,
        y + 24.0,
        7.0,
        &set.title_block.notes,
        font,
    );
    draw_text(content, x + 6.0, y + 12.0, 7.0, &datum, font);
    draw_text(
        content,
        x + width * 0.65 + 6.0,
        y + height - 13.0,
        11.0,
        &sheet.number,
        font,
    );
    draw_text(
        content,
        x + width * 0.65 + 6.0,
        y + height - 27.0,
        7.0,
        &format!(
            "DATE {}  REV {}",
            if sheet.date.is_empty() {
                &options.date_text
            } else {
                &sheet.date
            },
            sheet.revision
        ),
        font,
    );
    draw_text(
        content,
        x + width * 0.65 + 6.0,
        y + 22.0,
        7.0,
        &format!("AUTHOR {}", set.title_block.author),
        font,
    );
    draw_text(
        content,
        x + width * 0.65 + 6.0,
        y + 10.0,
        7.0,
        &format!("UNITS {}  SCALE {scales}", elevation_unit_suffix(unit)),
        font,
    );
}

fn draw_legend(content: &mut Content, x: f32, y: f32, font: &PdfFont) {
    content
        .save_state()
        .set_stroke_gray(0.0)
        .set_line_width(0.25 * POINTS_PER_MM)
        .set_dash_pattern([3.0 * POINTS_PER_MM, 1.5 * POINTS_PER_MM], 0.0)
        .move_to(x, y + 20.0)
        .line_to(x + 45.0, y + 20.0)
        .stroke()
        .set_dash_pattern([], 0.0)
        .set_line_width(0.5 * POINTS_PER_MM)
        .move_to(x, y + 7.0)
        .line_to(x + 45.0, y + 7.0)
        .stroke()
        .restore_state();
    draw_text(content, x + 52.0, y + 17.0, 7.0, "Existing ground", font);
    draw_text(
        content,
        x + 52.0,
        y + 4.0,
        7.0,
        "Proposed ground / earth hatch",
        font,
    );
}

fn draw_north_arrow(content: &mut Content, x: f32, y: f32, north: f64, font: &PdfFont) {
    let length = 16.0 * POINTS_PER_MM;
    let dx = (north.sin() as f32) * length;
    let dy = (north.cos() as f32) * length;
    content
        .save_state()
        .set_stroke_gray(0.0)
        .set_fill_gray(0.0)
        .set_line_width(0.35 * POINTS_PER_MM)
        .move_to(x, y)
        .line_to(x + dx, y + dy)
        .stroke()
        .move_to(x + dx, y + dy)
        .line_to(x + dx - 4.0, y + dy - 9.0)
        .line_to(x + dx + 4.0, y + dy - 9.0)
        .close_path()
        .fill_nonzero()
        .restore_state();
    draw_text(content, x + dx - 3.0, y + dy + 5.0, 9.0, "N", font);
}

fn draw_scale_bar(content: &mut Content, x: f32, y: f32, scale: f64, font: &PdfFont) {
    let model_length_cm = if scale <= 100.0 { 500.0 } else { 1000.0 };
    let paper_length = model_cm_to_paper_mm(model_length_cm, scale) as f32 * POINTS_PER_MM;
    content
        .save_state()
        .set_stroke_gray(0.0)
        .set_line_width(0.25 * POINTS_PER_MM)
        .move_to(x, y)
        .line_to(x + paper_length, y)
        .move_to(x, y - 3.0)
        .line_to(x, y + 3.0)
        .move_to(x + paper_length * 0.5, y - 3.0)
        .line_to(x + paper_length * 0.5, y + 3.0)
        .move_to(x + paper_length, y - 3.0)
        .line_to(x + paper_length, y + 3.0)
        .stroke()
        .restore_state();
    draw_text(
        content,
        x,
        y + 6.0,
        6.5,
        &format!("{:.0} m", model_length_cm / 100.0),
        font,
    );
}

fn draw_raster_view(content: &mut Content, frame: Rect, resource: Name<'_>) {
    content
        .save_state()
        .transform([
            frame.x2 - frame.x1,
            0.0,
            0.0,
            frame.y2 - frame.y1,
            frame.x1,
            frame.y1,
        ])
        .x_object(resource)
        .restore_state();
}

fn draw_placeholder(content: &mut Content, frame: Rect, message: &str, font: &PdfFont) {
    content
        .save_state()
        .set_stroke_gray(0.35)
        .set_line_width(0.25 * POINTS_PER_MM)
        .move_to(frame.x1, frame.y1)
        .line_to(frame.x2, frame.y2)
        .move_to(frame.x1, frame.y2)
        .line_to(frame.x2, frame.y1)
        .stroke()
        .restore_state();
    draw_text(
        content,
        frame.x1 + 12.0,
        (frame.y1 + frame.y2) * 0.5,
        10.0,
        message,
        font,
    );
}

fn draw_text(content: &mut Content, x: f32, y: f32, size: f32, text: &str, font: &PdfFont) {
    let encoded = font.encode(text);
    content
        .begin_text()
        .set_fill_gray(0.0)
        .set_font(Name(b"F1"), size)
        .set_text_matrix([1.0, 0.0, 0.0, 1.0, x, y])
        .show(Str(&encoded))
        .end_text();
}

/// Exports one technical view at a physical fixed scale. The SVG uses model
/// centimetres for its viewBox and millimetres for its physical width/height.
pub fn export_view_svg(home: &Home, view: &DrawingView, scale: f64) -> String {
    export_view_svg_with_options(home, view, scale, &ViewSvgOptions::default())
}

pub fn export_view_svg_with_options(
    home: &Home,
    view: &DrawingView,
    scale: f64,
    options: &ViewSvgOptions,
) -> String {
    let drawing = match drawing_view_geometry_with_unit(home, view, options.unit) {
        Ok(drawing) if scale.is_finite() && scale > 0.0 => drawing,
        Ok(_) => return error_svg("Scale denominator must be finite and greater than zero"),
        Err(error) => return error_svg(&error),
    };
    let bounds = if drawing.plan.is_some() {
        let padding_cm = scale;
        ViewBounds {
            min: [
                drawing.bounds.min[0] - padding_cm,
                drawing.bounds.min[1] - padding_cm,
            ],
            max: [
                drawing.bounds.max[0] + padding_cm,
                drawing.bounds.max[1] + padding_cm,
            ],
        }
    } else {
        drawing.bounds
    };
    let width = bounds.width().max(0.01);
    let height = bounds.height().max(0.01);
    let width_mm = model_cm_to_paper_mm(width, scale);
    let height_mm = model_cm_to_paper_mm(height, scale);
    let mut output = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<svg xmlns=\"http://www.w3.org/2000/svg\" version=\"1.1\" width=\"{width_mm:.4}mm\" height=\"{height_mm:.4}mm\" viewBox=\"{} {} {width} {height}\">\n",
        bounds.min[0], bounds.min[1]
    );
    output.push_str("  <title>");
    escape_xml(&mut output, &drawing.title);
    output.push_str("</title>\n  <defs>\n");
    let hatch = 3.0 * scale / 10.0;
    output.push_str(&format!(
        "    <pattern id=\"earth-hatch\" patternUnits=\"userSpaceOnUse\" width=\"{hatch}\" height=\"{hatch}\" patternTransform=\"rotate(45)\"><rect width=\"100%\" height=\"100%\" fill=\"#fff\"/><line x1=\"0\" y1=\"0\" x2=\"0\" y2=\"{hatch}\" stroke=\"#777\" stroke-width=\"{}\"/></pattern>\n",
        0.13 * scale / 10.0
    ));
    output.push_str("  </defs>\n");
    if let Some(plan) = &drawing.plan {
        let center = [
            (bounds.min[0] + bounds.max[0]) * 0.5,
            (bounds.min[1] + bounds.max[1]) * 0.5,
        ];
        for primitive in prepared_sheet_plan_primitives(plan, center, scale, [width_mm, height_mm])
        {
            crate::svg::write_primitive(&mut output, &primitive);
        }
    }
    let technical = drawing.plan.is_none();
    for primitive in &drawing.primitives {
        write_svg_primitive(&mut output, primitive, bounds, scale, technical);
    }
    output.push_str("</svg>\n");
    output
}

/// Exports one complete sheet with the same millimetre layout, viewport
/// centres and fixed scales used by the PDF backend.
pub fn export_sheet_svg(
    home: &Home,
    set: &DrawingSet,
    sheet_id: &ObjectId,
    options: &SheetSvgOptions,
) -> Result<String, DrawingSetError> {
    let sheet = set
        .sheets
        .iter()
        .find(|sheet| &sheet.id == sheet_id)
        .ok_or_else(|| DrawingSetError::MissingSheet(sheet_id.clone()))?;
    let layout = drawing_sheet_layout(sheet)?;
    let mut snapshot = home.clone();
    snapshot.drawing_set = Some(set.clone());
    let mut drawings = BTreeMap::new();
    for viewport in &sheet.viewports {
        let view = set
            .view(&viewport.view_id)
            .ok_or_else(|| DrawingSetError::MissingView {
                sheet: sheet.number.clone(),
                view: viewport.view_id.clone(),
            })?;
        if !matches!(
            view.kind,
            DrawingViewKind::FurnitureSchedule | DrawingViewKind::View3d
        ) {
            drawings.insert(
                view.id.clone(),
                drawing_view_geometry_with_unit(&snapshot, view, options.unit).map_err(
                    |message| DrawingSetError::View {
                        view: view.name.clone(),
                        message,
                    },
                )?,
            );
        }
    }

    let title = if options.title.is_empty() {
        format!("{} — {}", sheet.number, sheet.title)
    } else {
        options.title.clone()
    };
    let [width, height] = layout.size_mm;
    let mut output = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<svg xmlns=\"http://www.w3.org/2000/svg\" version=\"1.1\" width=\"{width}mm\" height=\"{height}mm\" viewBox=\"0 0 {width} {height}\">\n"
    );
    output.push_str("  <title>");
    escape_xml(&mut output, &title);
    output.push_str("</title>\n  <metadata>Created by ");
    escape_xml(&mut output, &options.creator);
    output.push_str("</metadata>\n  <defs>\n");
    output.push_str(
        "    <pattern id=\"sheet-earth-hatch\" patternUnits=\"userSpaceOnUse\" width=\"3\" height=\"3\" patternTransform=\"rotate(45)\"><rect width=\"100%\" height=\"100%\" fill=\"#fff\"/><line x1=\"0\" y1=\"0\" x2=\"0\" y2=\"3\" stroke=\"#777\" stroke-width=\"0.13\"/></pattern>\n",
    );
    for (index, viewport) in layout.viewports.iter().enumerate() {
        let [x, y, width, height] = viewport.frame_mm;
        output.push_str(&format!(
            "    <clipPath id=\"sheet-clip-{index}\"><rect x=\"{x}\" y=\"{y}\" width=\"{width}\" height=\"{height}\"/></clipPath>\n"
        ));
    }
    output.push_str("  </defs>\n  <rect width=\"100%\" height=\"100%\" fill=\"#fff\"/>\n");
    output.push_str(&format!(
        "  <rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" fill=\"none\" stroke=\"#000\" stroke-width=\"0.35\"/>\n",
        layout.margin_mm,
        layout.margin_mm,
        width - layout.margin_mm * 2.0,
        height - layout.margin_mm * 2.0
    ));

    for (index, (viewport, viewport_layout)) in
        sheet.viewports.iter().zip(&layout.viewports).enumerate()
    {
        let view = set
            .view(&viewport.view_id)
            .expect("sheet view references were validated");
        let [x, y, frame_width, frame_height] = viewport_layout.frame_mm;
        output.push_str(&format!(
            "  <g clip-path=\"url(#sheet-clip-{index})\">\n    <rect x=\"{x}\" y=\"{y}\" width=\"{frame_width}\" height=\"{frame_height}\" fill=\"#fff\"/>\n"
        ));
        match &view.kind {
            DrawingViewKind::FurnitureSchedule => {
                write_sheet_placeholder(
                    &mut output,
                    [x, y, frame_width, frame_height],
                    "Furniture schedule is rendered as a vector table in PDF",
                );
            }
            DrawingViewKind::View3d => {
                write_sheet_placeholder(
                    &mut output,
                    [x, y, frame_width, frame_height],
                    "3D raster is supplied at PDF export time",
                );
            }
            _ => {
                let drawing = &drawings[&view.id];
                let center = viewport.center.unwrap_or([
                    (drawing.bounds.min[0] + drawing.bounds.max[0]) * 0.5,
                    (drawing.bounds.min[1] + drawing.bounds.max[1]) * 0.5,
                ]);
                let factor = 10.0 / viewport.scale;
                if let Some(plan) = &drawing.plan {
                    output.push_str(&format!(
                        "    <g transform=\"translate({} {}) scale({factor} {factor}) translate({} {})\">\n",
                        x + frame_width * 0.5,
                        y + frame_height * 0.5,
                        -center[0],
                        -center[1]
                    ));
                    for primitive in prepared_sheet_plan_primitives(
                        plan,
                        center,
                        viewport.scale,
                        [frame_width, frame_height],
                    ) {
                        crate::svg::write_primitive(&mut output, &primitive);
                    }
                    output.push_str("    </g>\n");
                }
                let plan_coordinates = drawing.plan.is_some();
                for primitive in &drawing.primitives {
                    write_sheet_view_primitive(
                        &mut output,
                        primitive,
                        [x, y, frame_width, frame_height],
                        center,
                        viewport.scale,
                        plan_coordinates,
                    );
                }
            }
        }
        output.push_str("  </g>\n");
        output.push_str(&format!(
            "  <rect x=\"{x}\" y=\"{y}\" width=\"{frame_width}\" height=\"{frame_height}\" fill=\"none\" stroke=\"#000\" stroke-width=\"0.18\"/>\n"
        ));
        if viewport.show_title {
            output.push_str(&format!(
                "  <text x=\"{x}\" y=\"{}\" font-family=\"Helvetica,Arial,sans-serif\" font-size=\"3.2\" fill=\"#000\">",
                viewport_layout.title_baseline_mm
            ));
            escape_xml(
                &mut output,
                &format!(
                    "{}. {}  [{} / {}]  —  {}",
                    index + 1,
                    view.name,
                    index + 1,
                    sheet.number,
                    if matches!(
                        view.kind,
                        DrawingViewKind::FurnitureSchedule | DrawingViewKind::View3d
                    ) {
                        "NTS".to_owned()
                    } else {
                        format!("1:{:.0}", viewport.scale)
                    }
                ),
            );
            output.push_str("</text>\n");
        }
        if matches!(
            view.kind,
            DrawingViewKind::FloorPlan { .. } | DrawingViewKind::SitePlan
        ) {
            write_sheet_north_arrow(
                &mut output,
                x + frame_width - 12.0,
                y + 18.0,
                f64::from(home.compass.north_direction),
            );
        }
        if !matches!(
            view.kind,
            DrawingViewKind::FurnitureSchedule | DrawingViewKind::View3d
        ) {
            write_sheet_scale_bar(&mut output, x + 5.0, y + frame_height - 5.0, viewport.scale);
        }
    }
    write_sheet_legend(
        &mut output,
        layout.margin_mm,
        height - layout.margin_mm - 8.0,
    );
    write_sheet_title_block(&mut output, home, set, sheet, &layout, options.unit);
    output.push_str("</svg>\n");
    Ok(output)
}

fn write_sheet_view_primitive(
    output: &mut String,
    primitive: &ViewPrimitive,
    frame: [f64; 4],
    center: [f64; 2],
    scale: f64,
    plan_coordinates: bool,
) {
    let factor = 10.0 / scale;
    let map = |point: [f64; 2]| {
        [
            frame[0] + frame[2] * 0.5 + (point[0] - center[0]) * factor,
            frame[1]
                + frame[3] * 0.5
                + (point[1] - center[1]) * factor * if plan_coordinates { 1.0 } else { -1.0 },
        ]
    };
    match primitive {
        ViewPrimitive::Text {
            position_cm,
            text,
            size_mm,
            offset_mm,
            ..
        } => {
            let mut position = map(*position_cm);
            position[0] += offset_mm[0];
            position[1] -= offset_mm[1];
            output.push_str(&format!(
                "    <text x=\"{}\" y=\"{}\" font-family=\"Helvetica,Arial,sans-serif\" font-size=\"{size_mm}\" fill=\"#000\">",
                position[0], position[1]
            ));
            escape_xml(output, text);
            output.push_str("</text>\n");
        }
        ViewPrimitive::Polyline {
            points_cm,
            closed,
            class,
            fill,
        } => {
            let points = points_cm
                .iter()
                .map(|point| {
                    let point = map(*point);
                    format!("{},{}", point[0], point[1])
                })
                .collect::<Vec<_>>()
                .join(" ");
            let (width, dashed) = class_style(*class);
            let earth_hatch = *fill == Some(ViewFill::EarthHatch);
            let fill = match fill {
                Some(ViewFill::CutPoche) => "#383838",
                Some(ViewFill::EarthHatch) => "url(#sheet-earth-hatch)",
                Some(ViewFill::WhiteMask) => "#fff",
                None => "none",
            };
            let stroke = if earth_hatch { "none" } else { "#000" };
            output.push_str(&format!(
                "    <{} points=\"{points}\" data-class=\"{class:?}\" fill=\"{fill}\" stroke=\"{stroke}\" stroke-width=\"{width}\"",
                if *closed { "polygon" } else { "polyline" }
            ));
            if dashed {
                output.push_str(" stroke-dasharray=\"3,1.5\"");
            }
            output.push_str("/>\n");
        }
    }
}

fn write_sheet_placeholder(output: &mut String, frame: [f64; 4], message: &str) {
    output.push_str(&format!(
        "    <line x1=\"{}\" y1=\"{}\" x2=\"{}\" y2=\"{}\" stroke=\"#999\" stroke-width=\"0.25\"/><line x1=\"{}\" y1=\"{}\" x2=\"{}\" y2=\"{}\" stroke=\"#999\" stroke-width=\"0.25\"/><text x=\"{}\" y=\"{}\" text-anchor=\"middle\" font-family=\"Helvetica,Arial,sans-serif\" font-size=\"3\" fill=\"#555\">",
        frame[0],
        frame[1],
        frame[0] + frame[2],
        frame[1] + frame[3],
        frame[0],
        frame[1] + frame[3],
        frame[0] + frame[2],
        frame[1],
        frame[0] + frame[2] * 0.5,
        frame[1] + frame[3] * 0.5
    ));
    escape_xml(output, message);
    output.push_str("</text>\n");
}

fn write_sheet_north_arrow(output: &mut String, x: f64, y: f64, north: f64) {
    let length = 16.0;
    let tip = [x + north.sin() * length, y - north.cos() * length];
    output.push_str(&format!(
        "  <g aria-label=\"North arrow\"><line x1=\"{x}\" y1=\"{y}\" x2=\"{}\" y2=\"{}\" stroke=\"#000\" stroke-width=\"0.35\"/><path d=\"M {} {} l -1.5 3 h 3 z\" fill=\"#000\"/><text x=\"{}\" y=\"{}\" text-anchor=\"middle\" font-family=\"Helvetica,Arial,sans-serif\" font-size=\"3\">N</text></g>\n",
        tip[0],
        tip[1],
        tip[0],
        tip[1],
        tip[0],
        tip[1] - 1.5
    ));
}

fn write_sheet_scale_bar(output: &mut String, x: f64, y: f64, scale: f64) {
    let model_length = if scale <= 100.0 { 500.0 } else { 1000.0 };
    let width = model_cm_to_paper_mm(model_length, scale);
    output.push_str(&format!(
        "  <g aria-label=\"Scale bar\"><path d=\"M {x} {y} h {width} M {x} {} v 2 M {} {} v 2 M {} {} v 2\" fill=\"none\" stroke=\"#000\" stroke-width=\"0.25\"/><text x=\"{x}\" y=\"{}\" font-family=\"Helvetica,Arial,sans-serif\" font-size=\"2.4\">{:.0} m</text></g>\n",
        y - 1.0,
        x + width * 0.5,
        y - 1.0,
        x + width,
        y - 1.0,
        y - 2.0,
        model_length / 100.0
    ));
}

fn write_sheet_legend(output: &mut String, x: f64, y: f64) {
    output.push_str(&format!(
        "  <g aria-label=\"Ground legend\" font-family=\"Helvetica,Arial,sans-serif\" font-size=\"2.4\"><line x1=\"{x}\" y1=\"{}\" x2=\"{}\" y2=\"{}\" stroke=\"#000\" stroke-width=\"0.25\" stroke-dasharray=\"3,1.5\"/><text x=\"{}\" y=\"{}\">Existing ground</text><line x1=\"{x}\" y1=\"{y}\" x2=\"{}\" y2=\"{y}\" stroke=\"#000\" stroke-width=\"0.5\"/><text x=\"{}\" y=\"{}\">Proposed ground / earth hatch</text></g>\n",
        y - 4.0,
        x + 16.0,
        y - 4.0,
        x + 18.0,
        y - 3.2,
        x + 16.0,
        x + 18.0,
        y + 0.8
    ));
}

fn write_sheet_title_block(
    output: &mut String,
    home: &Home,
    set: &DrawingSet,
    sheet: &DrawingSheet,
    layout: &DrawingSheetLayout,
    unit: LengthUnitSystem,
) {
    let [x, y, width, height] = layout.title_block_mm;
    let split = x + width * 0.65;
    let datum = home.active_terrain().map_or_else(
        || "model reference zero".to_owned(),
        |terrain| {
            format!(
                "{} {} {}",
                terrain.datum.vertical_datum,
                format_elevation(terrain.datum.reference_elevation_cm, unit, false),
                elevation_unit_suffix(unit)
            )
        },
    );
    let scales = sheet
        .viewports
        .iter()
        .filter(|viewport| viewport.scale > 1.0)
        .map(|viewport| format!("1:{:.0}", viewport.scale))
        .collect::<Vec<_>>()
        .join(", ");
    output.push_str(&format!(
        "  <g aria-label=\"Title block\" font-family=\"Helvetica,Arial,sans-serif\" fill=\"#000\"><rect x=\"{x}\" y=\"{y}\" width=\"{width}\" height=\"{height}\" fill=\"#fff\" stroke=\"#000\" stroke-width=\"0.18\"/><path d=\"M {split} {y} v {height} M {x} {} h {width}\" stroke=\"#000\" stroke-width=\"0.18\"/><text x=\"{}\" y=\"{}\" font-size=\"3.5\">",
        y + height * 0.48,
        x + 2.0,
        y + 4.0
    ));
    escape_xml(output, &set.title_block.project);
    output.push_str(&format!(
        "</text><text x=\"{}\" y=\"{}\" font-size=\"2.8\">",
        x + 2.0,
        y + 9.0
    ));
    escape_xml(output, &sheet.title);
    output.push_str(&format!(
        "</text><text x=\"{}\" y=\"{}\" font-size=\"2.3\">",
        x + 2.0,
        y + height * 0.48 + 5.0
    ));
    escape_xml(output, &format!("CLIENT {}", set.title_block.client));
    output.push_str(&format!(
        "</text><text x=\"{}\" y=\"{}\" font-size=\"2.3\">",
        x + 2.0,
        y + height - 3.0
    ));
    escape_xml(output, &format!("DATUM {datum}"));
    output.push_str(&format!(
        "</text><text x=\"{}\" y=\"{}\" font-size=\"4\">",
        split + 2.0,
        y + 4.5
    ));
    escape_xml(output, &sheet.number);
    output.push_str(&format!(
        "</text><text x=\"{}\" y=\"{}\" font-size=\"2.3\">",
        split + 2.0,
        y + 9.0
    ));
    escape_xml(
        output,
        &format!("DATE {}  REV {}", sheet.date, sheet.revision),
    );
    output.push_str(&format!(
        "</text><text x=\"{}\" y=\"{}\" font-size=\"2.3\">",
        split + 2.0,
        y + height - 7.0
    ));
    escape_xml(output, &format!("AUTHOR {}", set.title_block.author));
    output.push_str(&format!(
        "</text><text x=\"{}\" y=\"{}\" font-size=\"2.3\">",
        split + 2.0,
        y + height - 3.0
    ));
    escape_xml(
        output,
        &format!("UNITS {}  SCALE {scales}", elevation_unit_suffix(unit)),
    );
    output.push_str("</text></g>\n");
}

fn write_svg_primitive(
    output: &mut String,
    primitive: &ViewPrimitive,
    bounds: ViewBounds,
    scale: f64,
    invert_y: bool,
) {
    let y = |value: f64| {
        if invert_y {
            bounds.max[1] - (value - bounds.min[1])
        } else {
            value
        }
    };
    match primitive {
        ViewPrimitive::Text {
            position_cm,
            text,
            size_mm,
            offset_mm,
            ..
        } => {
            let x = position_cm[0] + offset_mm[0] * scale / 10.0;
            let y = y(position_cm[1] + offset_mm[1] * scale / 10.0);
            output.push_str(&format!(
                "  <text x=\"{x}\" y=\"{y}\" font-family=\"Helvetica,Arial,sans-serif\" font-size=\"{}\" fill=\"#000\">",
                size_mm * scale / 10.0
            ));
            escape_xml(output, text);
            output.push_str("</text>\n");
        }
        ViewPrimitive::Polyline {
            points_cm,
            closed,
            class,
            fill,
        } => {
            let points = points_cm
                .iter()
                .map(|point| format!("{},{}", point[0], y(point[1])))
                .collect::<Vec<_>>()
                .join(" ");
            let (width_mm, dashed) = class_style(*class);
            let earth_hatch = *fill == Some(ViewFill::EarthHatch);
            let fill = match fill {
                Some(ViewFill::CutPoche) => "#383838",
                Some(ViewFill::EarthHatch) => "url(#earth-hatch)",
                Some(ViewFill::WhiteMask) => "#fff",
                None => "none",
            };
            let stroke = if earth_hatch { "none" } else { "#000" };
            output.push_str(&format!(
                "  <{} points=\"{}\" data-class=\"{:?}\" fill=\"{}\" stroke=\"{}\" stroke-width=\"{}\" vector-effect=\"none\"",
                if *closed { "polygon" } else { "polyline" },
                points,
                class,
                fill,
                stroke,
                f64::from(width_mm) * scale / 10.0
            ));
            if dashed {
                output.push_str(&format!(
                    " stroke-dasharray=\"{},{}\"",
                    3.0 * scale / 10.0,
                    1.5 * scale / 10.0
                ));
            }
            output.push_str("/>\n");
        }
    }
}

fn error_svg(message: &str) -> String {
    let mut svg = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"210mm\" height=\"40mm\" viewBox=\"0 0 210 40\"><text x=\"5\" y=\"20\">".to_owned();
    escape_xml(&mut svg, message);
    svg.push_str("</text></svg>\n");
    svg
}

fn escape_xml(output: &mut String, text: &str) {
    for character in text.chars() {
        match character {
            '&' => output.push_str("&amp;"),
            '<' => output.push_str("&lt;"),
            '>' => output.push_str("&gt;"),
            '"' => output.push_str("&quot;"),
            '\'' => output.push_str("&apos;"),
            _ => output.push(character),
        }
    }
}
