//! Source-derived print-preview navigation and page classification.

use std::cmp::Ordering;

use sh3d_core::{Home, HomePieceOfFurniture, HomePrint, ObjectId, PaperOrientation};
use sh3d_export::{CsvColumn, CsvLengthFormat, PdfRasterPage, PdfReport, furniture_field};
use sh3d_render::{ModelRect, PlanDisplayList};

const POINTS_PER_CENTIMETER: f32 = 72.0 / 2.54;
const HEADER_FOOTER_GAP: f32 = 0.2 * POINTS_PER_CENTIMETER;
const HEADER_FOOTER_ASCENT: f32 = 11.0;
const HEADER_FOOTER_DESCENT: f32 = 3.0;
const TABLE_ROW_HEIGHT: f32 = 14.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrintPreviewNavigationKey {
    Left,
    Up,
    PageUp,
    Right,
    Down,
    PageDown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrintPreviewPageKind {
    Furniture { index: usize, count: usize },
    Plan { index: usize, count: usize },
    View3d { index: usize, count: usize },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrintPreviewState {
    current_page: usize,
    furniture_pages: usize,
    plan_pages: usize,
    view_3d_pages: usize,
}

impl PrintPreviewState {
    #[must_use]
    pub fn from_pdf_report(report: &PdfReport) -> Self {
        debug_assert_eq!(
            report.page_count,
            report.furniture_pages + report.plan_pages + report.view_3d_pages
        );
        Self {
            current_page: 0,
            furniture_pages: report.furniture_pages,
            plan_pages: report.plan_pages,
            view_3d_pages: report.view_3d_pages,
        }
    }

    #[must_use]
    pub const fn current_page(&self) -> usize {
        self.current_page
    }

    #[must_use]
    pub const fn page_count(&self) -> usize {
        self.furniture_pages + self.plan_pages + self.view_3d_pages
    }

    #[must_use]
    pub const fn can_show_previous(&self) -> bool {
        self.current_page > 0
    }

    #[must_use]
    pub fn can_show_next(&self) -> bool {
        self.current_page + 1 < self.page_count()
    }

    pub fn show_previous(&mut self) -> bool {
        if !self.can_show_previous() {
            return false;
        }
        self.current_page -= 1;
        true
    }

    pub fn show_next(&mut self) -> bool {
        if !self.can_show_next() {
            return false;
        }
        self.current_page += 1;
        true
    }

    pub fn navigate(&mut self, key: PrintPreviewNavigationKey) -> bool {
        match key {
            PrintPreviewNavigationKey::Left
            | PrintPreviewNavigationKey::Up
            | PrintPreviewNavigationKey::PageUp => self.show_previous(),
            PrintPreviewNavigationKey::Right
            | PrintPreviewNavigationKey::Down
            | PrintPreviewNavigationKey::PageDown => self.show_next(),
        }
    }

    #[must_use]
    pub fn page_label(&self) -> String {
        // Java displays getPage() + 1 even for the unusual zero-page case.
        format!("Page {}/{}", self.current_page + 1, self.page_count())
    }

    #[must_use]
    pub fn page_kind(&self) -> Option<PrintPreviewPageKind> {
        if self.current_page >= self.page_count() {
            return None;
        }
        if self.current_page < self.furniture_pages {
            return Some(PrintPreviewPageKind::Furniture {
                index: self.current_page,
                count: self.furniture_pages,
            });
        }
        let after_furniture = self.current_page - self.furniture_pages;
        if after_furniture < self.plan_pages {
            return Some(PrintPreviewPageKind::Plan {
                index: after_furniture,
                count: self.plan_pages,
            });
        }
        Some(PrintPreviewPageKind::View3d {
            index: after_furniture - self.plan_pages,
            count: self.view_3d_pages,
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct PrintPreviewFurnitureRow {
    pub name: String,
    pub width_cm: f32,
    pub depth_cm: f32,
    pub height_cm: f32,
    /// Width, depth and height formatted in the home's length unit.
    pub width_text: String,
    pub depth_text: String,
    pub height_text: String,
    /// Configured Java furniture columns in visible order.
    pub cells: Vec<(String, String)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrintPreviewOptions {
    pub expanded_furniture_group_ids: Vec<ObjectId>,
    pub furniture_length_format: CsvLengthFormat,
}

impl Default for PrintPreviewOptions {
    fn default() -> Self {
        Self {
            expanded_furniture_group_ids: Vec::new(),
            furniture_length_format: CsvLengthFormat::Centimeters,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct PrintPreviewPlanLevel {
    pub level_id: Option<ObjectId>,
    pub plan: PlanDisplayList,
    pub bounds_cm: ModelRect,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PrintPreviewPaper {
    pub width_points: f32,
    pub height_points: f32,
    pub left_points: f32,
    pub right_points: f32,
    pub top_points: f32,
    pub bottom_points: f32,
}

impl PrintPreviewPaper {
    fn from_print(print: &HomePrint) -> Self {
        let (width_points, height_points, left_points, right_points, top_points, bottom_points) =
            match print.paper_orientation {
                PaperOrientation::Portrait => (
                    print.paper_width,
                    print.paper_height,
                    print.paper_left_margin,
                    print.paper_right_margin,
                    print.paper_top_margin,
                    print.paper_bottom_margin,
                ),
                PaperOrientation::Landscape => (
                    print.paper_height,
                    print.paper_width,
                    print.paper_bottom_margin,
                    print.paper_top_margin,
                    print.paper_right_margin,
                    print.paper_left_margin,
                ),
                PaperOrientation::ReverseLandscape => (
                    print.paper_height,
                    print.paper_width,
                    print.paper_top_margin,
                    print.paper_bottom_margin,
                    print.paper_right_margin,
                    print.paper_left_margin,
                ),
            };
        Self {
            width_points,
            height_points,
            left_points,
            right_points,
            top_points,
            bottom_points,
        }
    }

    #[must_use]
    pub fn aspect_ratio(self) -> f32 {
        self.width_points / self.height_points
    }

    fn content_size(self, print: &HomePrint) -> (f32, f32) {
        let header = print
            .header_format
            .as_ref()
            .filter(|format| !format.trim().is_empty())
            .map_or(0.0, |_| {
                HEADER_FOOTER_ASCENT + HEADER_FOOTER_DESCENT + HEADER_FOOTER_GAP
            });
        let footer = print
            .footer_format
            .as_ref()
            .filter(|format| !format.trim().is_empty())
            .map_or(0.0, |_| {
                HEADER_FOOTER_ASCENT + HEADER_FOOTER_DESCENT + HEADER_FOOTER_GAP
            });
        (
            self.width_points - self.left_points - self.right_points,
            self.height_points - self.top_points - self.bottom_points - header - footer,
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PrintPreviewPlanTile {
    pub column: usize,
    pub row: usize,
    pub columns: usize,
    pub rows: usize,
}

/// Fully owned print preview. The PDF bytes are retained in memory and never
/// written by preview, while the renderer-neutral plan and RGB 3D snapshot let
/// the desktop show the same component sequence without a PDF decoding stack.
#[derive(Debug, Clone, PartialEq)]
pub struct PrintPreviewDocument {
    report: PdfReport,
    state: PrintPreviewState,
    print: HomePrint,
    paper: PrintPreviewPaper,
    furniture: Vec<PrintPreviewFurnitureRow>,
    furniture_rows_per_page: usize,
    plan: PlanDisplayList,
    plan_bounds_cm: ModelRect,
    plan_columns: usize,
    plan_rows: usize,
    plan_levels: Vec<PrintPreviewPlanLevel>,
    view_3d: Option<PdfRasterPage>,
}

impl PrintPreviewDocument {
    #[must_use]
    pub fn new(
        home: &Home,
        report: PdfReport,
        plan: PlanDisplayList,
        plan_bounds_cm: ModelRect,
        view_3d: Option<PdfRasterPage>,
    ) -> Self {
        Self::new_with_options(
            home,
            report,
            plan,
            plan_bounds_cm,
            view_3d,
            &PrintPreviewOptions::default(),
        )
    }

    #[must_use]
    pub fn new_with_options(
        home: &Home,
        report: PdfReport,
        plan: PlanDisplayList,
        plan_bounds_cm: ModelRect,
        view_3d: Option<PdfRasterPage>,
        options: &PrintPreviewOptions,
    ) -> Self {
        let print = home.print.clone().unwrap_or_else(default_print);
        let plan_level_ids = printed_plan_level_ids(home, &print);
        let plan_levels = if plan_level_ids.is_empty() {
            vec![PrintPreviewPlanLevel {
                level_id: home.selected_level_id.clone(),
                plan: plan.clone(),
                bounds_cm: plan_bounds_cm,
            }]
        } else {
            plan_level_ids
                .into_iter()
                .map(|level_id| PrintPreviewPlanLevel {
                    level_id: Some(level_id),
                    plan: plan.clone(),
                    bounds_cm: plan_bounds_cm,
                })
                .collect()
        };
        Self::new_with_plan_levels(home, report, plan_levels, view_3d, options)
    }

    #[must_use]
    pub fn new_with_plan_levels(
        home: &Home,
        report: PdfReport,
        mut plan_levels: Vec<PrintPreviewPlanLevel>,
        view_3d: Option<PdfRasterPage>,
        options: &PrintPreviewOptions,
    ) -> Self {
        let print = home.print.clone().unwrap_or_else(default_print);
        let paper = PrintPreviewPaper::from_print(&print);
        let (content_width, content_height) = paper.content_size(&print);
        let furniture_rows_per_page = ((content_height - TABLE_ROW_HEIGHT * 2.0) / TABLE_ROW_HEIGHT)
            .floor()
            .max(1.0) as usize;
        let columns = furniture_columns(home);
        let furniture = printable_furniture(
            home,
            &print,
            &options.expanded_furniture_group_ids,
            options.furniture_length_format,
        )
        .into_iter()
        .map(|piece| PrintPreviewFurnitureRow {
            name: piece.name.clone(),
            width_cm: piece.width,
            depth_cm: piece.depth,
            height_cm: piece.height,
            width_text: options
                .furniture_length_format
                .format_with_unit(piece.width),
            depth_text: options
                .furniture_length_format
                .format_with_unit(piece.depth),
            height_text: options
                .furniture_length_format
                .format_with_unit(piece.height),
            cells: columns
                .iter()
                .map(|column| {
                    (
                        column.english_header_with_unit(options.furniture_length_format),
                        furniture_field(home, piece, column, options.furniture_length_format),
                    )
                })
                .collect(),
        })
        .collect::<Vec<_>>();
        if plan_levels.is_empty() {
            plan_levels.push(PrintPreviewPlanLevel {
                level_id: home.selected_level_id.clone(),
                plan: PlanDisplayList::default(),
                bounds_cm: ModelRect::new(glam::Vec2::ZERO, glam::Vec2::ZERO),
            });
        }
        let primary = &plan_levels[0];
        let plan = primary.plan.clone();
        let plan_bounds_cm = primary.bounds_cm;
        let (plan_columns, plan_rows) = if print.plan_scale.is_none() {
            (1, 1)
        } else {
            let points_scale = print.plan_scale.unwrap_or(1.0) * POINTS_PER_CENTIMETER;
            let width = (plan_bounds_cm.max.x - plan_bounds_cm.min.x).max(0.01) * points_scale;
            let height = (plan_bounds_cm.max.y - plan_bounds_cm.min.y).max(0.01) * points_scale;
            (
                (width / content_width).ceil().max(1.0) as usize,
                (height / content_height).ceil().max(1.0) as usize,
            )
        };
        debug_assert_eq!(
            report.plan_pages,
            usize::from(print.plan_printed) * plan_columns * plan_rows * plan_levels.len()
        );
        let state = PrintPreviewState::from_pdf_report(&report);
        Self {
            report,
            state,
            print,
            paper,
            furniture,
            furniture_rows_per_page,
            plan,
            plan_bounds_cm,
            plan_columns,
            plan_rows,
            plan_levels,
            view_3d,
        }
    }

    #[must_use]
    pub const fn state(&self) -> &PrintPreviewState {
        &self.state
    }

    pub fn state_mut(&mut self) -> &mut PrintPreviewState {
        &mut self.state
    }

    #[must_use]
    pub const fn report(&self) -> &PdfReport {
        &self.report
    }

    #[must_use]
    pub const fn print(&self) -> &HomePrint {
        &self.print
    }

    #[must_use]
    pub const fn paper(&self) -> PrintPreviewPaper {
        self.paper
    }

    #[must_use]
    pub const fn plan(&self) -> &PlanDisplayList {
        &self.plan
    }

    #[must_use]
    pub const fn plan_bounds_cm(&self) -> ModelRect {
        self.plan_bounds_cm
    }

    #[must_use]
    pub fn furniture_rows(&self, page_index: usize) -> &[PrintPreviewFurnitureRow] {
        let start = page_index
            .saturating_mul(self.furniture_rows_per_page)
            .min(self.furniture.len());
        let end = start
            .saturating_add(self.furniture_rows_per_page)
            .min(self.furniture.len());
        &self.furniture[start..end]
    }

    #[must_use]
    pub fn plan_tile(&self, page_index: usize) -> Option<PrintPreviewPlanTile> {
        let tiles_per_level = self.plan_columns * self.plan_rows;
        if page_index >= tiles_per_level * self.plan_levels.len() {
            return None;
        }
        let page_index = page_index % tiles_per_level;
        Some(PrintPreviewPlanTile {
            column: page_index % self.plan_columns,
            row: page_index / self.plan_columns,
            columns: self.plan_columns,
            rows: self.plan_rows,
        })
    }

    #[must_use]
    pub fn plan_level(&self, page_index: usize) -> Option<&PrintPreviewPlanLevel> {
        let tiles_per_level = self.plan_columns * self.plan_rows;
        self.plan_levels.get(page_index / tiles_per_level)
    }

    #[must_use]
    pub const fn view_3d(&self) -> Option<&PdfRasterPage> {
        self.view_3d.as_ref()
    }
}

fn default_print() -> HomePrint {
    HomePrint {
        paper_orientation: PaperOrientation::Portrait,
        paper_width: 612.0,
        paper_height: 792.0,
        paper_top_margin: 36.0,
        paper_left_margin: 36.0,
        paper_bottom_margin: 36.0,
        paper_right_margin: 36.0,
        furniture_printed: true,
        plan_printed: true,
        printed_level_ids: None,
        view_3d_printed: true,
        plan_scale: None,
        header_format: None,
        footer_format: None,
    }
}

fn furniture_columns(home: &Home) -> Vec<CsvColumn> {
    let columns = home
        .furniture_visible_property_names
        .iter()
        .map(|name| {
            CsvColumn::from_java_name(name).unwrap_or_else(|| CsvColumn::Custom(name.clone()))
        })
        .collect::<Vec<_>>();
    if columns.is_empty() {
        vec![
            CsvColumn::Name,
            CsvColumn::Width,
            CsvColumn::Depth,
            CsvColumn::Height,
            CsvColumn::Visible,
        ]
    } else {
        columns
    }
}

fn printable_furniture<'a>(
    home: &'a Home,
    print: &HomePrint,
    expanded_groups: &[ObjectId],
    length_format: CsvLengthFormat,
) -> Vec<&'a HomePieceOfFurniture> {
    let selected_levels = print.printed_level_ids.as_ref().cloned().or_else(|| {
        (print.plan_printed || print.view_3d_printed).then(|| {
            home.selected_level_id
                .clone()
                .into_iter()
                .collect::<Vec<_>>()
        })
    });
    let mut output = Vec::new();
    for piece in &home.furniture {
        append_printable_furniture(
            piece,
            selected_levels.as_deref(),
            expanded_groups,
            &mut output,
        );
    }
    if let Some(sort_name) = &home.furniture_sorted_property_name {
        let column = CsvColumn::from_java_name(sort_name)
            .unwrap_or_else(|| CsvColumn::Custom(sort_name.clone()));
        output.sort_by(|left, right| {
            let left = furniture_field(home, left, &column, length_format);
            let right = furniture_field(home, right, &column, length_format);
            let ordering = numeric_or_text_compare(&left, &right);
            if home.furniture_descending_sorted {
                ordering.reverse()
            } else {
                ordering
            }
        });
    }
    output
}

fn append_printable_furniture<'a>(
    piece: &'a HomePieceOfFurniture,
    levels: Option<&[ObjectId]>,
    expanded_groups: &[ObjectId],
    output: &mut Vec<&'a HomePieceOfFurniture>,
) {
    let included = levels.is_none_or(|levels| {
        piece
            .level_id
            .as_ref()
            .is_none_or(|level| levels.contains(level))
    });
    if included {
        output.push(piece);
    }
    if expanded_groups.contains(&piece.id) {
        for child in &piece.children {
            append_printable_furniture(child, levels, expanded_groups, output);
        }
    }
}

fn numeric_or_text_compare(left: &str, right: &str) -> Ordering {
    match (left.parse::<f64>(), right.parse::<f64>()) {
        (Ok(left), Ok(right)) => left.total_cmp(&right),
        _ => left
            .to_lowercase()
            .cmp(&right.to_lowercase())
            .then_with(|| left.cmp(right)),
    }
}

fn printed_plan_level_ids(home: &Home, print: &HomePrint) -> Vec<ObjectId> {
    match &print.printed_level_ids {
        Some(ids) => ids
            .iter()
            .filter(|id| {
                home.levels
                    .iter()
                    .find(|level| &level.id == *id)
                    .is_some_and(|level| level.viewable)
            })
            .cloned()
            .collect(),
        None => home.selected_level_id.iter().cloned().collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sh3d_core::{Level, PaperOrientation};

    fn report() -> PdfReport {
        PdfReport {
            bytes: Vec::new(),
            page_count: 4,
            furniture_pages: 2,
            plan_pages: 1,
            view_3d_pages: 1,
            warnings: Vec::new(),
        }
    }

    #[test]
    fn follows_java_component_order_and_stops_at_both_ends() {
        let mut state = PrintPreviewState::from_pdf_report(&report());
        assert_eq!(state.page_label(), "Page 1/4");
        assert!(!state.can_show_previous());
        assert_eq!(
            state.page_kind(),
            Some(PrintPreviewPageKind::Furniture { index: 0, count: 2 })
        );
        assert!(!state.show_previous());
        assert!(state.show_next());
        assert_eq!(
            state.page_kind(),
            Some(PrintPreviewPageKind::Furniture { index: 1, count: 2 })
        );
        assert!(state.show_next());
        assert_eq!(
            state.page_kind(),
            Some(PrintPreviewPageKind::Plan { index: 0, count: 1 })
        );
        assert!(state.show_next());
        assert_eq!(
            state.page_kind(),
            Some(PrintPreviewPageKind::View3d { index: 0, count: 1 })
        );
        assert!(!state.show_next());
        assert_eq!(state.page_label(), "Page 4/4");
    }

    #[test]
    fn every_java_navigation_key_moves_exactly_one_page() {
        for key in [
            PrintPreviewNavigationKey::Right,
            PrintPreviewNavigationKey::Down,
            PrintPreviewNavigationKey::PageDown,
        ] {
            let mut state = PrintPreviewState::from_pdf_report(&report());
            assert!(state.navigate(key));
            assert_eq!(state.current_page(), 1);
        }
        for key in [
            PrintPreviewNavigationKey::Left,
            PrintPreviewNavigationKey::Up,
            PrintPreviewNavigationKey::PageUp,
        ] {
            let mut state = PrintPreviewState::from_pdf_report(&report());
            assert!(state.show_next());
            assert!(state.navigate(key));
            assert_eq!(state.current_page(), 0);
        }
    }

    #[test]
    fn document_retains_pdf_payload_component_data_and_oriented_paper() {
        let mut home = Home::default();
        home.levels.push(Level {
            id: "level".into(),
            properties: Default::default(),
            name: "Level".into(),
            elevation: 0.0,
            floor_thickness: 12.0,
            height: 250.0,
            elevation_index: 0,
            background_image: None,
            visible: true,
            viewable: true,
        });
        home.selected_level_id = Some("level".into());
        let mut visible = HomePieceOfFurniture::new("chair", "Chair", 40.0, 50.0, 80.0);
        visible.level_id = Some("level".into());
        let mut hidden = HomePieceOfFurniture::new("hidden", "Hidden", 10.0, 10.0, 10.0);
        hidden.visible = false;
        hidden.level_id = Some("level".into());
        home.furniture = vec![visible, hidden];
        home.print = Some(HomePrint {
            paper_orientation: PaperOrientation::Landscape,
            paper_width: 612.0,
            paper_height: 792.0,
            paper_top_margin: 36.0,
            paper_left_margin: 37.0,
            paper_bottom_margin: 38.0,
            paper_right_margin: 39.0,
            furniture_printed: true,
            plan_printed: true,
            printed_level_ids: None,
            view_3d_printed: true,
            plan_scale: None,
            header_format: None,
            footer_format: None,
        });
        let report = PdfReport {
            bytes: b"%PDF-preview".to_vec(),
            page_count: 3,
            furniture_pages: 1,
            plan_pages: 1,
            view_3d_pages: 1,
            warnings: Vec::new(),
        };
        let raster = PdfRasterPage::new(1, 1, vec![1, 2, 3]).unwrap();
        let document = PrintPreviewDocument::new(
            &home,
            report,
            PlanDisplayList::default(),
            ModelRect::new(glam::Vec2::ZERO, glam::Vec2::splat(100.0)),
            Some(raster),
        );
        assert_eq!(document.report().bytes, b"%PDF-preview");
        assert_eq!(document.paper().width_points, 792.0);
        assert_eq!(document.paper().height_points, 612.0);
        assert_eq!(document.furniture_rows(0).len(), 2);
        assert_eq!(document.furniture_rows(0)[0].name, "Chair");
        assert_eq!(
            document.furniture_rows(0)[1]
                .cells
                .iter()
                .find(|(header, _)| header == "Visible")
                .map(|(_, value)| value.as_str()),
            Some("false")
        );
        assert_eq!(
            document.plan_tile(0),
            Some(PrintPreviewPlanTile {
                column: 0,
                row: 0,
                columns: 1,
                rows: 1,
            })
        );
        assert_eq!(document.view_3d().unwrap().rgb8, [1, 2, 3]);
    }

    #[test]
    fn reverse_landscape_and_per_level_pages_match_java_layout() {
        let mut home = Home::default();
        for (id, name) in [("ground", "Ground"), ("first", "First")] {
            home.levels.push(Level {
                id: id.into(),
                properties: Default::default(),
                name: name.into(),
                elevation: 0.0,
                floor_thickness: 12.0,
                height: 250.0,
                elevation_index: 0,
                background_image: None,
                visible: true,
                viewable: true,
            });
        }
        home.print = Some(HomePrint {
            paper_orientation: PaperOrientation::ReverseLandscape,
            paper_width: 600.0,
            paper_height: 800.0,
            paper_top_margin: 10.0,
            paper_left_margin: 20.0,
            paper_bottom_margin: 30.0,
            paper_right_margin: 40.0,
            furniture_printed: false,
            plan_printed: true,
            printed_level_ids: Some(vec!["ground".into(), "first".into()]),
            view_3d_printed: false,
            plan_scale: None,
            header_format: Some("$level".into()),
            footer_format: None,
        });
        let report = PdfReport {
            bytes: Vec::new(),
            page_count: 2,
            furniture_pages: 0,
            plan_pages: 2,
            view_3d_pages: 0,
            warnings: Vec::new(),
        };
        let document = PrintPreviewDocument::new(
            &home,
            report,
            PlanDisplayList::default(),
            ModelRect::new(glam::Vec2::ZERO, glam::Vec2::splat(100.0)),
            None,
        );
        assert_eq!(
            (
                document.paper().left_points,
                document.paper().right_points,
                document.paper().top_points,
                document.paper().bottom_points,
            ),
            (10.0, 30.0, 40.0, 20.0)
        );
        assert_eq!(
            document
                .plan_level(1)
                .unwrap()
                .level_id
                .as_ref()
                .map(ObjectId::as_str),
            Some("first")
        );
        assert_eq!(document.plan_tile(1).unwrap().column, 0);
    }

    #[test]
    fn source_pins_navigation_keys_labels_and_component_order() {
        let controller = include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../sweethome3d-code-r9047-trunk/SweetHome3D/src/com/eteks/",
            "sweethome3d/viewcontroller/HomeController.java"
        ));
        assert!(
            controller.contains("homeView.setEnabled(HomeView.ActionType.PRINT_PREVIEW, true);")
        );
        let preview = include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../sweethome3d-code-r9047-trunk/SweetHome3D/src/com/eteks/",
            "sweethome3d/swing/PrintPreviewPanel.java"
        ));
        for fragment in [
            "KeyStroke.getKeyStroke(\"LEFT\")",
            "KeyStroke.getKeyStroke(\"UP\")",
            "KeyStroke.getKeyStroke(\"PAGE_UP\")",
            "KeyStroke.getKeyStroke(\"RIGHT\")",
            "KeyStroke.getKeyStroke(\"DOWN\")",
            "KeyStroke.getKeyStroke(\"PAGE_DOWN\")",
            "this.printableComponent.getPage() + 1, this.printableComponent.getPageCount()",
            "dialog.setResizable(true);",
            "this.home.setSelectedItems(emptyList);",
            "this.home.setSelectedItems(selectedItems);",
        ] {
            assert!(
                preview.contains(fragment),
                "missing source fragment: {fragment}"
            );
        }
        let printable = include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../sweethome3d-code-r9047-trunk/SweetHome3D/src/com/eteks/",
            "sweethome3d/swing/HomePrintableComponent.java"
        ));
        let furniture = printable
            .find("View furnitureView = this.controller.getFurnitureController().getView();")
            .unwrap();
        let plan = printable[furniture..]
            .find("pageExists = ((Printable)planView).print")
            .unwrap()
            + furniture;
        let view_3d = printable[plan..]
            .find("View view3D = this.controller.getHomeController3D().getView();")
            .unwrap()
            + plan;
        assert!(furniture < plan && plan < view_3d);
    }
}
