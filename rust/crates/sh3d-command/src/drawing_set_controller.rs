use std::collections::HashSet;

use sh3d_core::drawing::{
    DrawingAnnotation, DrawingSet, DrawingSheet, DrawingView, DrawingViewKind, GroundSampling,
    PaperSize, SheetViewport,
};
use sh3d_core::{Home, ObjectId};
use sh3d_undo::{ContextEdit, ContextUndoHistory};

pub struct DrawingSetController;

impl DrawingSetController {
    pub fn apply(
        home: &mut Home,
        history: &mut ContextUndoHistory<Home>,
        drawing_set: Option<DrawingSet>,
        presentation_key: &str,
    ) -> Result<(), String> {
        if let Some(drawing_set) = &drawing_set {
            validate_drawing_set(drawing_set)?;
        }
        post_drawing_set(home, history, drawing_set, presentation_key);
        Ok(())
    }

    pub fn add_view(
        home: &mut Home,
        history: &mut ContextUndoHistory<Home>,
        view: DrawingView,
    ) -> Result<(), String> {
        let mut drawing_set = home.drawing_set.clone().unwrap_or_default();
        drawing_set.views.push(view);
        Self::apply(home, history, Some(drawing_set), "Add Drawing View")
    }

    pub fn update_view(
        home: &mut Home,
        history: &mut ContextUndoHistory<Home>,
        view: DrawingView,
    ) -> Result<(), String> {
        let mut drawing_set = required_drawing_set(home)?;
        let existing = drawing_set
            .views
            .iter_mut()
            .find(|candidate| candidate.id == view.id)
            .ok_or_else(|| "The drawing view no longer exists.".to_owned())?;
        *existing = view;
        Self::apply(home, history, Some(drawing_set), "Edit Drawing View")
    }

    /// Removes the view and all viewports and annotations that reference it.
    ///
    /// Keeping this cleanup in the same edit prevents newly broken references;
    /// undo restores the view and all of its dependent drawing objects.
    pub fn remove_view(
        home: &mut Home,
        history: &mut ContextUndoHistory<Home>,
        id: &ObjectId,
    ) -> Result<(), String> {
        let mut drawing_set = required_drawing_set(home)?;
        let position = drawing_set
            .views
            .iter()
            .position(|view| &view.id == id)
            .ok_or_else(|| "The drawing view no longer exists.".to_owned())?;
        drawing_set.views.remove(position);
        for sheet in &mut drawing_set.sheets {
            sheet.viewports.retain(|viewport| &viewport.view_id != id);
        }
        drawing_set
            .annotations
            .retain(|annotation| &annotation.view_id != id);
        Self::apply(home, history, Some(drawing_set), "Delete Drawing View")
    }

    pub fn add_sheet(
        home: &mut Home,
        history: &mut ContextUndoHistory<Home>,
        sheet: DrawingSheet,
    ) -> Result<(), String> {
        let mut drawing_set = home.drawing_set.clone().unwrap_or_default();
        drawing_set.sheets.push(sheet);
        Self::apply(home, history, Some(drawing_set), "Add Drawing Sheet")
    }

    pub fn update_sheet(
        home: &mut Home,
        history: &mut ContextUndoHistory<Home>,
        sheet: DrawingSheet,
    ) -> Result<(), String> {
        let mut drawing_set = required_drawing_set(home)?;
        let existing = drawing_set
            .sheets
            .iter_mut()
            .find(|candidate| candidate.id == sheet.id)
            .ok_or_else(|| "The drawing sheet no longer exists.".to_owned())?;
        *existing = sheet;
        Self::apply(home, history, Some(drawing_set), "Edit Drawing Sheet")
    }

    pub fn remove_sheet(
        home: &mut Home,
        history: &mut ContextUndoHistory<Home>,
        id: &ObjectId,
    ) -> Result<(), String> {
        let mut drawing_set = required_drawing_set(home)?;
        let position = drawing_set
            .sheets
            .iter()
            .position(|sheet| &sheet.id == id)
            .ok_or_else(|| "The drawing sheet no longer exists.".to_owned())?;
        drawing_set.sheets.remove(position);
        Self::apply(home, history, Some(drawing_set), "Delete Drawing Sheet")
    }

    pub fn move_sheet(
        home: &mut Home,
        history: &mut ContextUndoHistory<Home>,
        index_from: usize,
        index_to: usize,
    ) -> Result<(), String> {
        let mut drawing_set = required_drawing_set(home)?;
        let len = drawing_set.sheets.len();
        if index_from >= len || index_to >= len {
            return Err("Choose a drawing sheet position within the set.".to_owned());
        }
        if index_from == index_to {
            return Ok(());
        }
        let sheet = drawing_set.sheets.remove(index_from);
        drawing_set.sheets.insert(index_to, sheet);
        Self::apply(home, history, Some(drawing_set), "Reorder Drawing Sheets")
    }

    /// Adds or replaces a viewport by identity on the selected sheet.
    pub fn set_viewport(
        home: &mut Home,
        history: &mut ContextUndoHistory<Home>,
        sheet_id: &ObjectId,
        viewport: SheetViewport,
    ) -> Result<(), String> {
        let mut drawing_set = required_drawing_set(home)?;
        let sheet_position = drawing_set
            .sheets
            .iter()
            .position(|sheet| &sheet.id == sheet_id)
            .ok_or_else(|| "The drawing sheet no longer exists.".to_owned())?;
        let location = drawing_set
            .sheets
            .iter()
            .enumerate()
            .find_map(|(sheet, candidate)| {
                candidate
                    .viewports
                    .iter()
                    .position(|existing| existing.id == viewport.id)
                    .map(|viewport| (sheet, viewport))
            });
        match location {
            Some((owner, position)) if owner == sheet_position => {
                drawing_set.sheets[owner].viewports[position] = viewport;
            }
            Some(_) => {
                return Err("The viewport already belongs to another drawing sheet.".to_owned());
            }
            None => drawing_set.sheets[sheet_position].viewports.push(viewport),
        }
        Self::apply(home, history, Some(drawing_set), "Set Drawing Viewport")
    }

    pub fn set_annotation_offset(
        home: &mut Home,
        history: &mut ContextUndoHistory<Home>,
        annotation_id: &ObjectId,
        offset_mm: [f64; 2],
    ) -> Result<(), String> {
        if offset_mm.iter().any(|value| !value.is_finite()) {
            return Err("Enter a finite annotation offset.".to_owned());
        }
        let mut drawing_set = required_drawing_set(home)?;
        let annotation = drawing_set
            .annotations
            .iter_mut()
            .find(|annotation| &annotation.id == annotation_id)
            .ok_or_else(|| "The drawing annotation no longer exists.".to_owned())?;
        annotation.offset_mm = offset_mm;
        Self::apply(home, history, Some(drawing_set), "Move Drawing Annotation")
    }
}

pub fn validate_drawing_set(drawing_set: &DrawingSet) -> Result<(), String> {
    let mut ids = HashSet::new();
    for view in &drawing_set.views {
        unique_id(&mut ids, &view.id)?;
        validate_view(view)?;
    }
    for sheet in &drawing_set.sheets {
        unique_id(&mut ids, &sheet.id)?;
        validate_sheet(sheet, &mut ids)?;
    }
    for annotation in &drawing_set.annotations {
        unique_id(&mut ids, &annotation.id)?;
        validate_annotation(annotation)?;
    }
    Ok(())
}

fn validate_view(view: &DrawingView) -> Result<(), String> {
    match &view.kind {
        DrawingViewKind::FloorPlan { .. }
        | DrawingViewKind::SitePlan
        | DrawingViewKind::Profile { .. }
        | DrawingViewKind::FurnitureSchedule
        | DrawingViewKind::View3d => Ok(()),
        DrawingViewKind::Elevation {
            facing,
            ground,
            depth_cm,
        } => {
            if !facing.is_finite() || !depth_cm.is_finite() {
                return Err("Enter finite elevation view values.".to_owned());
            }
            validate_ground_sampling(ground)
        }
        DrawingViewKind::Section {
            start,
            end,
            depth_cm,
            ..
        } => {
            if !start.is_finite() || !end.is_finite() || !depth_cm.is_finite() {
                return Err("Enter finite section view values.".to_owned());
            }
            if start == end {
                return Err("Choose two different points for the section line.".to_owned());
            }
            Ok(())
        }
    }
}

fn validate_ground_sampling(ground: &GroundSampling) -> Result<(), String> {
    match ground {
        GroundSampling::FacadeOffset { offset_cm } if offset_cm.is_finite() => Ok(()),
        GroundSampling::Trace { start, end } if start.is_finite() && end.is_finite() => Ok(()),
        _ => Err("Enter finite elevation ground sampling values.".to_owned()),
    }
}

fn validate_sheet(sheet: &DrawingSheet, ids: &mut HashSet<ObjectId>) -> Result<(), String> {
    if !sheet.margin_mm.is_finite() {
        return Err("Enter a finite drawing sheet margin.".to_owned());
    }
    if let PaperSize::Custom {
        width_mm,
        height_mm,
    } = sheet.paper
    {
        if !width_mm.is_finite() || width_mm <= 0.0 || !height_mm.is_finite() || height_mm <= 0.0 {
            return Err("Enter positive finite custom paper dimensions.".to_owned());
        }
    }
    for viewport in &sheet.viewports {
        unique_id(ids, &viewport.id)?;
        validate_viewport(viewport)?;
    }
    Ok(())
}

fn validate_viewport(viewport: &SheetViewport) -> Result<(), String> {
    if !viewport.scale.is_finite() || viewport.scale <= 0.0 {
        return Err("Enter a positive finite drawing viewport scale.".to_owned());
    }
    if viewport.position_mm.iter().any(|value| !value.is_finite())
        || viewport
            .size_mm
            .iter()
            .any(|value| !value.is_finite() || *value <= 0.0)
        || viewport
            .center
            .is_some_and(|center| center.iter().any(|value| !value.is_finite()))
    {
        return Err("Enter finite viewport positions and positive finite sizes.".to_owned());
    }
    Ok(())
}

fn validate_annotation(annotation: &DrawingAnnotation) -> Result<(), String> {
    if annotation
        .anchor
        .iter()
        .chain(&annotation.offset_mm)
        .any(|value| !value.is_finite())
    {
        return Err("Enter finite drawing annotation coordinates.".to_owned());
    }
    Ok(())
}

fn unique_id(ids: &mut HashSet<ObjectId>, id: &ObjectId) -> Result<(), String> {
    if !ids.insert(id.clone()) {
        return Err("Give every drawing object a unique identifier.".to_owned());
    }
    Ok(())
}

fn required_drawing_set(home: &Home) -> Result<DrawingSet, String> {
    home.drawing_set
        .clone()
        .ok_or_else(|| "Create a drawing set before editing it.".to_owned())
}

fn post_drawing_set(
    home: &mut Home,
    history: &mut ContextUndoHistory<Home>,
    after: Option<DrawingSet>,
    presentation_key: &str,
) {
    if home.drawing_set == after {
        return;
    }
    let before = home.drawing_set.clone();
    home.drawing_set = after.clone();
    home.modified = true;
    history.post_edit(DrawingSetEdit {
        before,
        after,
        presentation_key: presentation_key.to_owned(),
    });
}

struct DrawingSetEdit {
    before: Option<DrawingSet>,
    after: Option<DrawingSet>,
    presentation_key: String,
}

impl ContextEdit<Home> for DrawingSetEdit {
    fn undo(&mut self, home: &mut Home) {
        home.drawing_set = self.before.clone();
        home.modified = true;
    }

    fn redo(&mut self, home: &mut Home) {
        home.drawing_set = self.after.clone();
        home.modified = true;
    }

    fn presentation_key(&self) -> &str {
        &self.presentation_key
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sh3d_core::drawing::{
        AnnotationKind, DrawingLayers, DrawingViewKind, HiddenLineStyle, TitleBlock,
    };
    use sh3d_core::terrain::PlanPoint;

    fn view(id: &str, name: &str) -> DrawingView {
        DrawingView {
            id: id.into(),
            name: name.into(),
            kind: DrawingViewKind::SitePlan,
            layers: DrawingLayers {
                hidden_lines: HiddenLineStyle::Suppress,
                ..DrawingLayers::default()
            },
        }
    }

    fn sheet(id: &str, number: &str) -> DrawingSheet {
        DrawingSheet {
            id: id.into(),
            number: number.into(),
            title: String::new(),
            paper: PaperSize::A3,
            landscape: true,
            margin_mm: 10.0,
            revision: String::new(),
            date: String::new(),
            viewports: Vec::new(),
            included: true,
        }
    }

    fn viewport(id: &str, view_id: &str) -> SheetViewport {
        SheetViewport {
            id: id.into(),
            view_id: view_id.into(),
            scale: 100.0,
            position_mm: [10.0, 10.0],
            size_mm: [100.0, 80.0],
            center: None,
            show_title: true,
        }
    }

    #[test]
    fn view_operations_and_reference_cleanup_undo_and_redo() {
        let mut home = Home::default();
        let mut history = ContextUndoHistory::new();
        DrawingSetController::add_view(&mut home, &mut history, view("view", "Site")).unwrap();
        DrawingSetController::add_sheet(&mut home, &mut history, sheet("sheet", "A-100")).unwrap();
        DrawingSetController::set_viewport(
            &mut home,
            &mut history,
            &"sheet".into(),
            viewport("viewport", "view"),
        )
        .unwrap();
        home.drawing_set
            .as_mut()
            .unwrap()
            .annotations
            .push(DrawingAnnotation {
                id: "annotation".into(),
                view_id: "view".into(),
                anchor: [0.0, 0.0],
                offset_mm: [0.0, 0.0],
                kind: AnnotationKind::Note {
                    text: "Grade".into(),
                },
            });

        let mut updated = view("view", "Grading");
        updated.kind = DrawingViewKind::Section {
            identifier: "A".into(),
            start: PlanPoint::new(0.0, 0.0),
            end: PlanPoint::new(100.0, 0.0),
            look: sh3d_core::terrain::Side::Left,
            depth_cm: 1000.0,
        };
        DrawingSetController::update_view(&mut home, &mut history, updated).unwrap();
        DrawingSetController::remove_view(&mut home, &mut history, &"view".into()).unwrap();
        let set = home.drawing_set.as_ref().unwrap();
        assert!(set.sheets[0].viewports.is_empty());
        assert!(set.annotations.is_empty());
        assert!(set.broken_viewports().is_empty());
        history.undo(&mut home).unwrap();
        let set = home.drawing_set.as_ref().unwrap();
        assert_eq!(set.sheets[0].viewports.len(), 1);
        assert_eq!(set.annotations.len(), 1);
        history.redo(&mut home).unwrap();
        assert!(home.drawing_set.as_ref().unwrap().views.is_empty());
    }

    #[test]
    fn sheet_order_viewport_and_annotation_operations_are_undoable() {
        let mut set = DrawingSet {
            title_block: TitleBlock::default(),
            ..DrawingSet::default()
        };
        set.views.push(view("view", "Site"));
        set.sheets.push(sheet("sheet1", "1"));
        set.sheets.push(sheet("sheet2", "2"));
        set.annotations.push(DrawingAnnotation {
            id: "annotation".into(),
            view_id: "view".into(),
            anchor: [1.0, 2.0],
            offset_mm: [0.0, 0.0],
            kind: AnnotationKind::Note {
                text: "Note".into(),
            },
        });
        let mut home = Home::default();
        home.drawing_set = Some(set);
        let mut history = ContextUndoHistory::new();

        DrawingSetController::move_sheet(&mut home, &mut history, 0, 1).unwrap();
        assert_eq!(home.drawing_set.as_ref().unwrap().sheets[0].id, "sheet2");
        DrawingSetController::set_viewport(
            &mut home,
            &mut history,
            &"sheet1".into(),
            viewport("viewport", "view"),
        )
        .unwrap();
        DrawingSetController::set_annotation_offset(
            &mut home,
            &mut history,
            &"annotation".into(),
            [5.0, -2.0],
        )
        .unwrap();
        assert_eq!(history.past_len(), 3);
        history.undo(&mut home).unwrap();
        assert_eq!(
            home.drawing_set.as_ref().unwrap().annotations[0].offset_mm,
            [0.0, 0.0]
        );

        let mut updated_sheet = home.drawing_set.as_ref().unwrap().sheets[0].clone();
        updated_sheet.title = "Updated".into();
        DrawingSetController::update_sheet(&mut home, &mut history, updated_sheet).unwrap();
        DrawingSetController::remove_sheet(&mut home, &mut history, &"sheet2".into()).unwrap();
        history.undo(&mut home).unwrap();
        assert_eq!(home.drawing_set.as_ref().unwrap().sheets.len(), 2);
    }

    #[test]
    fn apply_rejects_invalid_sets_without_history_entries() {
        let mut set = DrawingSet::default();
        set.views.push(DrawingView {
            id: "section".into(),
            name: "Invalid section".into(),
            kind: DrawingViewKind::Section {
                identifier: "A".into(),
                start: PlanPoint::new(1.0, 2.0),
                end: PlanPoint::new(1.0, 2.0),
                look: sh3d_core::terrain::Side::Left,
                depth_cm: 100.0,
            },
            layers: DrawingLayers::default(),
        });
        let mut home = Home::default();
        let mut history = ContextUndoHistory::new();
        assert!(
            DrawingSetController::apply(&mut home, &mut history, Some(set), "Edit Drawings")
                .is_err()
        );
        assert!(home.drawing_set.is_none());
        assert_eq!(history.past_len(), 0);

        let mut invalid_sheet = sheet("sheet", "1");
        invalid_sheet.paper = PaperSize::Custom {
            width_mm: 0.0,
            height_mm: 100.0,
        };
        assert!(DrawingSetController::add_sheet(&mut home, &mut history, invalid_sheet).is_err());
        assert_eq!(history.past_len(), 0);
    }
}
