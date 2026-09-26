//! Testable state for the source-derived Page setup dialog.

use std::{collections::BTreeSet, ops::Range};

use sh3d_core::{Home, HomePrint, ObjectId, PaperOrientation};
use thiserror::Error;

pub const JAVA_DEFAULT_PLAN_SCALE_DENOMINATOR: u32 = 100;
pub const JAVA_MIN_PLAN_SCALE_DENOMINATOR: u32 = 1;
pub const JAVA_MAX_PLAN_SCALE_DENOMINATOR: u32 = 10_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeaderFooterTarget {
    Header,
    Footer,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrintVariable {
    PageNumber,
    PageCount,
    PlanScale,
    Date,
    Time,
    HomePresentationName,
    HomeFileName,
    LevelName,
}

impl PrintVariable {
    #[must_use]
    pub const fn user_code(self) -> &'static str {
        match self {
            Self::PageNumber => "$pageNumber",
            Self::PageCount => "$pageCount",
            Self::PlanScale => "$planScale",
            Self::Date => "$date",
            Self::Time => "$time",
            Self::HomePresentationName => "$name",
            Self::HomeFileName => "$file",
            Self::LevelName => "$level",
        }
    }

    pub const ALL: [Self; 8] = [
        Self::PageNumber,
        Self::PageCount,
        Self::PlanScale,
        Self::Date,
        Self::Time,
        Self::HomePresentationName,
        Self::HomeFileName,
        Self::LevelName,
    ];
}

#[derive(Debug, Clone, PartialEq)]
pub struct PageSetupDialogState {
    pub paper_orientation: PaperOrientation,
    pub paper_width: f32,
    pub paper_height: f32,
    pub paper_top_margin: f32,
    pub paper_left_margin: f32,
    pub paper_bottom_margin: f32,
    pub paper_right_margin: f32,
    pub furniture_printed: bool,
    pub plan_printed: bool,
    pub best_fit_plan_scale: bool,
    pub plan_scale_denominator: u32,
    pub print_selected_level: bool,
    pub printed_level_ids: BTreeSet<ObjectId>,
    pub view_3d_printed: bool,
    pub header_format: String,
    pub footer_format: String,
    pub active_format_target: Option<HeaderFooterTarget>,
    pub page_format_expanded: bool,
    pub error: Option<String>,
    printable_level_ids: Vec<ObjectId>,
}

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum PageSetupError {
    #[error("paper width and height must be finite positive point values")]
    InvalidPaperSize,
    #[error("paper margins must be finite, nonnegative, and leave a printable area")]
    InvalidMargins,
    #[error("plan scale denominator must be between 1 and 10000")]
    InvalidPlanScale,
}

impl PageSetupDialogState {
    #[must_use]
    pub fn from_home(home: &Home) -> Self {
        let printable_level_ids = home
            .levels
            .iter()
            .map(|level| level.id.clone())
            .collect::<Vec<_>>();
        let print = home.print.clone().unwrap_or_else(default_home_print);
        let print_selected_level = print.printed_level_ids.is_none();
        let printed_level_ids = print
            .printed_level_ids
            .as_ref()
            .map(|ids| ids.iter().cloned().collect())
            .unwrap_or_default();
        let plan_scale_denominator = print
            .plan_scale
            .filter(|scale| scale.is_finite() && *scale > 0.0)
            .map_or(JAVA_DEFAULT_PLAN_SCALE_DENOMINATOR, |scale| {
                (1.0 / scale).round().clamp(
                    JAVA_MIN_PLAN_SCALE_DENOMINATOR as f32,
                    JAVA_MAX_PLAN_SCALE_DENOMINATOR as f32,
                ) as u32
            });
        Self {
            paper_orientation: print.paper_orientation,
            paper_width: print.paper_width,
            paper_height: print.paper_height,
            paper_top_margin: print.paper_top_margin,
            paper_left_margin: print.paper_left_margin,
            paper_bottom_margin: print.paper_bottom_margin,
            paper_right_margin: print.paper_right_margin,
            furniture_printed: print.furniture_printed,
            plan_printed: print.plan_printed,
            best_fit_plan_scale: print.plan_scale.is_none(),
            plan_scale_denominator,
            print_selected_level,
            printed_level_ids,
            view_3d_printed: print.view_3d_printed,
            header_format: print.header_format.unwrap_or_default(),
            footer_format: print.footer_format.unwrap_or_default(),
            active_format_target: None,
            page_format_expanded: false,
            error: None,
            printable_level_ids,
        }
    }

    #[must_use]
    pub fn printable_level_ids(&self) -> &[ObjectId] {
        &self.printable_level_ids
    }

    pub fn select_custom_levels(&mut self) {
        self.print_selected_level = false;
        if self.printed_level_ids.is_empty()
            && let Some(first) = self.printable_level_ids.first()
        {
            self.printed_level_ids.insert(first.clone());
        }
    }

    pub fn set_level_printed(&mut self, id: &ObjectId, printed: bool) {
        if !self.printable_level_ids.contains(id) {
            return;
        }
        if printed {
            self.printed_level_ids.insert(id.clone());
        } else {
            self.printed_level_ids.remove(id);
        }
    }

    pub fn insert_variable(
        &mut self,
        target: HeaderFooterTarget,
        selection: Range<usize>,
        variable: PrintVariable,
    ) -> Range<usize> {
        let text = match target {
            HeaderFooterTarget::Header => &mut self.header_format,
            HeaderFooterTarget::Footer => &mut self.footer_format,
        };
        let start = nearest_char_boundary(text, selection.start.min(text.len()));
        let end = nearest_char_boundary(text, selection.end.clamp(start, text.len()));
        let code = variable.user_code();
        text.replace_range(start..end, code);
        start..start + code.len()
    }

    pub fn build_print(&self) -> Result<HomePrint, PageSetupError> {
        if !self.paper_width.is_finite()
            || !self.paper_height.is_finite()
            || self.paper_width <= 0.0
            || self.paper_height <= 0.0
        {
            return Err(PageSetupError::InvalidPaperSize);
        }
        let margins = [
            self.paper_top_margin,
            self.paper_left_margin,
            self.paper_bottom_margin,
            self.paper_right_margin,
        ];
        if margins
            .iter()
            .any(|margin| !margin.is_finite() || *margin < 0.0)
            || self.paper_left_margin + self.paper_right_margin >= self.paper_width
            || self.paper_top_margin + self.paper_bottom_margin >= self.paper_height
        {
            return Err(PageSetupError::InvalidMargins);
        }
        if !(JAVA_MIN_PLAN_SCALE_DENOMINATOR..=JAVA_MAX_PLAN_SCALE_DENOMINATOR)
            .contains(&self.plan_scale_denominator)
        {
            return Err(PageSetupError::InvalidPlanScale);
        }
        let printed_level_ids = if self.print_selected_level {
            None
        } else {
            let ordered = self
                .printable_level_ids
                .iter()
                .filter(|id| self.printed_level_ids.contains(*id))
                .cloned()
                .collect::<Vec<_>>();
            (!ordered.is_empty()).then_some(ordered)
        };
        Ok(HomePrint {
            paper_orientation: self.paper_orientation,
            paper_width: self.paper_width,
            paper_height: self.paper_height,
            paper_top_margin: self.paper_top_margin,
            paper_left_margin: self.paper_left_margin,
            paper_bottom_margin: self.paper_bottom_margin,
            paper_right_margin: self.paper_right_margin,
            furniture_printed: self.furniture_printed,
            plan_printed: self.plan_printed,
            printed_level_ids,
            view_3d_printed: self.view_3d_printed,
            plan_scale: (!self.best_fit_plan_scale)
                .then_some(1.0 / self.plan_scale_denominator as f32),
            header_format: Some(self.header_format.trim().to_owned()),
            footer_format: Some(self.footer_format.trim().to_owned()),
        })
    }
}

fn nearest_char_boundary(text: &str, mut index: usize) -> usize {
    while index > 0 && !text.is_char_boundary(index) {
        index -= 1;
    }
    index
}

fn default_home_print() -> HomePrint {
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

#[cfg(test)]
mod tests {
    use super::*;
    use sh3d_command::PageSetupController;
    use sh3d_core::Level;
    use sh3d_undo::ContextUndoHistory;

    fn home_with_levels() -> Home {
        let mut home = Home::default();
        home.levels = vec![
            Level {
                id: "ground".into(),
                properties: Default::default(),
                name: "Ground".into(),
                elevation: 0.0,
                floor_thickness: 12.0,
                height: 250.0,
                elevation_index: 0,
                background_image: None,
                visible: true,
                viewable: true,
            },
            Level {
                id: "first".into(),
                properties: Default::default(),
                name: "First".into(),
                elevation: 250.0,
                floor_thickness: 12.0,
                height: 250.0,
                elevation_index: 0,
                background_image: None,
                visible: true,
                viewable: true,
            },
        ];
        home.selected_level_id = Some("ground".into());
        home
    }

    #[test]
    fn defaults_match_the_source_dialog_and_pdf_page_profile() {
        let state = PageSetupDialogState::from_home(&home_with_levels());
        assert_eq!(state.paper_orientation, PaperOrientation::Portrait);
        assert_eq!((state.paper_width, state.paper_height), (612.0, 792.0));
        assert_eq!(state.plan_scale_denominator, 100);
        assert!(state.best_fit_plan_scale);
        assert!(state.furniture_printed && state.plan_printed && state.view_3d_printed);
        assert!(state.print_selected_level);
    }

    #[test]
    fn builds_java_ordered_levels_scale_and_trimmed_formats() {
        let mut state = PageSetupDialogState::from_home(&home_with_levels());
        state.best_fit_plan_scale = false;
        state.plan_scale_denominator = 50;
        state.select_custom_levels();
        state.set_level_printed(&ObjectId::from("ground"), false);
        state.set_level_printed(&ObjectId::from("first"), true);
        state.header_format = "  $name  ".into();
        state.footer_format = "  $pageNumber / $pageCount ".into();
        let print = state.build_print().unwrap();
        assert_eq!(print.plan_scale, Some(0.02));
        assert_eq!(print.printed_level_ids, Some(vec!["first".into()]));
        assert_eq!(print.header_format.as_deref(), Some("$name"));
        assert_eq!(
            print.footer_format.as_deref(),
            Some("$pageNumber / $pageCount")
        );
    }

    #[test]
    fn empty_custom_level_selection_canonicalizes_to_selected_level_mode() {
        let mut state = PageSetupDialogState::from_home(&home_with_levels());
        state.print_selected_level = false;
        state.printed_level_ids.clear();
        assert_eq!(state.build_print().unwrap().printed_level_ids, None);
    }

    #[test]
    fn inserts_all_source_variables_at_a_utf8_safe_selection() {
        let mut state = PageSetupDialogState::from_home(&home_with_levels());
        state.header_format = "Café title".into();
        let selection = state.insert_variable(
            HeaderFooterTarget::Header,
            4..state.header_format.len(),
            PrintVariable::PlanScale,
        );
        assert_eq!(state.header_format, "Caf$planScale");
        assert_eq!(&state.header_format[selection], "$planScale");
        assert_eq!(
            PrintVariable::ALL.map(PrintVariable::user_code),
            [
                "$pageNumber",
                "$pageCount",
                "$planScale",
                "$date",
                "$time",
                "$name",
                "$file",
                "$level",
            ]
        );
    }

    #[test]
    fn validates_page_and_posts_one_page_setup_undo_edit() {
        let mut home = home_with_levels();
        let mut state = PageSetupDialogState::from_home(&home);
        state.paper_left_margin = 700.0;
        assert_eq!(state.build_print(), Err(PageSetupError::InvalidMargins));
        state.paper_left_margin = 36.0;
        state.furniture_printed = false;
        let print = state.build_print().unwrap();
        let mut history = ContextUndoHistory::default();
        PageSetupController::modify(&mut home, &mut history, Some(print.clone()));
        assert_eq!(home.print, Some(print));
        assert!(home.modified);
        assert_eq!(
            history.undo_presentation_key(),
            Some("PageSetupController.undoPageSetupName")
        );
        history.undo(&mut home).unwrap();
        assert!(home.print.is_none());
    }

    #[test]
    fn implementation_is_pinned_to_the_java_dialog_contract() {
        let source = include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../sweethome3d-code-r9047-trunk/SweetHome3D/src/com/eteks/",
            "sweethome3d/swing/PageSetupPanel.java"
        ));
        for fragment in [
            "private static final int DEFAULT_SCALE = 100",
            "new NullableSpinner.NullableSpinnerNumberModel(10, 1, 10000, 10)",
            "this.furniturePrintedCheckBox.isSelected()",
            "this.planPrintedCheckBox.isSelected()",
            "this.printedLevelsRadioButton.isSelected() && !printedLevels.isEmpty()",
            "? 1f / ((Number)this.userPlanScaleSpinner.getValue()).intValue()",
            "this.headerFormatTextField.getText().trim()",
            "this.footerFormatTextField.getText().trim()",
        ] {
            assert!(
                source.contains(fragment),
                "missing Java source fragment: {fragment}"
            );
        }
    }
}
