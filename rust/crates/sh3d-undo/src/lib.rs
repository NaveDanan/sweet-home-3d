//! Model-agnostic undo/redo primitives for the Sweet Home 3D controllers.
//!
//! The history mirrors the parts of Swing's `UndoManager` and
//! `UndoableEditSupport` used by `HomeController`:
//!
//! - an edit is posted after its forward mutation has already happened;
//! - posting a new top-level edit invalidates the redo branch;
//! - nested compound scopes are flattened into their outermost scope;
//! - an all-insignificant compound is ignored;
//! - undo and redo stop at the next significant edit, sweeping adjacent
//!   insignificant edits into that operation.
//!
//! No `Send` or `Sync` bounds are imposed. Controllers may therefore capture
//! `Rc<RefCell<_>>`, matching Sweet Home 3D's single UI-thread architecture.

use std::collections::VecDeque;
use std::error::Error;
use std::fmt;

/// One model mutation that has already been performed when it is posted.
pub trait Edit {
    /// Restores the state that existed before this edit.
    fn undo(&mut self);

    /// Reapplies the state introduced by this edit.
    fn redo(&mut self);

    /// Whether this edit can serve as an undo or redo stopping point.
    fn is_significant(&self) -> bool {
        true
    }

    /// Localization key used to describe this edit in the UI.
    fn presentation_key(&self) -> &str;
}

/// An [`Edit`] backed by two single-threaded closures.
pub struct ClosureEdit<U, R> {
    presentation_key: String,
    significant: bool,
    undo: U,
    redo: R,
}

impl<U, R> ClosureEdit<U, R>
where
    U: FnMut(),
    R: FnMut(),
{
    /// Creates a significant edit.
    pub fn new(presentation_key: impl Into<String>, undo: U, redo: R) -> Self {
        Self {
            presentation_key: presentation_key.into(),
            significant: true,
            undo,
            redo,
        }
    }

    /// Changes whether this edit is an undo/redo stopping point.
    #[must_use]
    pub fn with_significance(mut self, significant: bool) -> Self {
        self.significant = significant;
        self
    }
}

impl<U, R> Edit for ClosureEdit<U, R>
where
    U: FnMut(),
    R: FnMut(),
{
    fn undo(&mut self) {
        (self.undo)();
    }

    fn redo(&mut self) {
        (self.redo)();
    }

    fn is_significant(&self) -> bool {
        self.significant
    }

    fn presentation_key(&self) -> &str {
        &self.presentation_key
    }
}

/// A no-op edit used to give a compound edit its presentation key.
///
/// It is insignificant by default, so a marker alone won't create an undo
/// step. Use [`PresentationMarker::significant`] to match Java's
/// `LocalizedUndoableEdit`, whose inherited significance is `true`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PresentationMarker {
    presentation_key: String,
    significant: bool,
}

impl PresentationMarker {
    /// Creates an insignificant presentation marker.
    pub fn new(presentation_key: impl Into<String>) -> Self {
        Self {
            presentation_key: presentation_key.into(),
            significant: false,
        }
    }

    /// Makes this marker significant, matching Java's
    /// `LocalizedUndoableEdit` default.
    #[must_use]
    pub fn significant(mut self) -> Self {
        self.significant = true;
        self
    }
}

impl Edit for PresentationMarker {
    fn undo(&mut self) {}

    fn redo(&mut self) {}

    fn is_significant(&self) -> bool {
        self.significant
    }

    fn presentation_key(&self) -> &str {
        &self.presentation_key
    }
}

/// Whether a presentation string is being requested for undo or redo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PresentationOperation {
    Undo,
    Redo,
}

/// Resolves a controller localization key into its complete UI label.
///
/// The hook receives the operation as well as the key so callers can localize
/// both the `Undo` / `Redo` prefix and the action name.
pub trait PresentationLookup {
    fn lookup(&self, operation: PresentationOperation, key: &str) -> String;
}

impl<F> PresentationLookup for F
where
    F: Fn(PresentationOperation, &str) -> String,
{
    fn lookup(&self, operation: PresentationOperation, key: &str) -> String {
        self(operation, key)
    }
}

/// Errors caused by calling history operations in an invalid state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HistoryError {
    NoCompoundEdit,
    CompoundEditOpen,
    NothingToUndo,
    NothingToRedo,
}

impl fmt::Display for HistoryError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::NoCompoundEdit => "no compound edit is open",
            Self::CompoundEditOpen => "history cannot be traversed while a compound edit is open",
            Self::NothingToUndo => "there is no significant edit to undo",
            Self::NothingToRedo => "there is no significant edit to redo",
        })
    }
}

impl Error for HistoryError {}

/// Result of ending a compound scope.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompoundEnd {
    /// A nested scope ended; the outer compound remains open.
    Nested,
    /// The outer compound was discarded because it had no significant edit.
    Discarded,
    /// The outer compound was recorded as one history entry.
    Recorded,
}

struct CompoundEdit {
    edits: Vec<Box<dyn Edit>>,
}

impl Edit for CompoundEdit {
    fn undo(&mut self) {
        for edit in self.edits.iter_mut().rev() {
            edit.undo();
        }
    }

    fn redo(&mut self) {
        for edit in &mut self.edits {
            edit.redo();
        }
    }

    fn is_significant(&self) -> bool {
        self.edits.iter().any(|edit| edit.is_significant())
    }

    fn presentation_key(&self) -> &str {
        self.edits.last().map_or("", |edit| edit.presentation_key())
    }
}

/// Single-threaded undo/redo history with Swing-compatible significant-edit
/// traversal and compound scopes.
#[derive(Default)]
pub struct UndoHistory {
    past: Vec<Box<dyn Edit>>,
    future: VecDeque<Box<dyn Edit>>,
    compound_depth: usize,
    compound_edits: Vec<Box<dyn Edit>>,
}

impl UndoHistory {
    pub fn new() -> Self {
        Self::default()
    }

    /// Number of stored edits on the applied side of the history.
    ///
    /// A compound edit counts as one entry. Insignificant top-level edits are
    /// stored even though they cannot be traversed by themselves.
    pub fn past_len(&self) -> usize {
        self.past.len()
    }

    /// Number of stored edits on the redo side of the history.
    pub fn future_len(&self) -> usize {
        self.future.len()
    }

    pub fn compound_depth(&self) -> usize {
        self.compound_depth
    }

    pub fn is_compound_edit_open(&self) -> bool {
        self.compound_depth != 0
    }

    pub fn can_undo(&self) -> bool {
        self.compound_depth == 0 && self.past.iter().any(|edit| edit.is_significant())
    }

    pub fn can_redo(&self) -> bool {
        self.compound_depth == 0 && self.future.iter().any(|edit| edit.is_significant())
    }

    /// Records an edit whose forward change has already been applied.
    pub fn post_edit(&mut self, edit: impl Edit + 'static) {
        self.post_boxed_edit(Box::new(edit));
    }

    /// Records a type-erased edit whose forward change has already been
    /// applied.
    pub fn post_boxed_edit(&mut self, edit: Box<dyn Edit>) {
        if self.compound_depth == 0 {
            self.future.clear();
            self.past.push(edit);
        } else {
            self.compound_edits.push(edit);
        }
    }

    /// Starts (or nests) a compound edit scope.
    pub fn begin_compound_edit(&mut self) {
        self.compound_depth += 1;
    }

    /// Ends a compound scope, recording the outermost significant compound as
    /// one history entry.
    pub fn end_compound_edit(&mut self) -> Result<CompoundEnd, HistoryError> {
        if self.compound_depth == 0 {
            return Err(HistoryError::NoCompoundEdit);
        }

        self.compound_depth -= 1;
        if self.compound_depth != 0 {
            return Ok(CompoundEnd::Nested);
        }

        let edits = std::mem::take(&mut self.compound_edits);
        let compound = CompoundEdit { edits };
        if !compound.is_significant() {
            return Ok(CompoundEnd::Discarded);
        }

        self.future.clear();
        self.past.push(Box::new(compound));
        Ok(CompoundEnd::Recorded)
    }

    /// Key of the significant edit that the next undo will target.
    pub fn undo_presentation_key(&self) -> Option<&str> {
        if self.compound_depth != 0 {
            return None;
        }
        self.past
            .iter()
            .rfind(|edit| edit.is_significant())
            .map(|edit| edit.presentation_key())
    }

    /// Key of the significant edit that the next redo will target.
    pub fn redo_presentation_key(&self) -> Option<&str> {
        if self.compound_depth != 0 {
            return None;
        }
        self.future
            .iter()
            .find(|edit| edit.is_significant())
            .map(|edit| edit.presentation_key())
    }

    pub fn undo_presentation_name(&self, lookup: &impl PresentationLookup) -> Option<String> {
        self.undo_presentation_key()
            .map(|key| lookup.lookup(PresentationOperation::Undo, key))
    }

    pub fn redo_presentation_name(&self, lookup: &impl PresentationLookup) -> Option<String> {
        self.redo_presentation_key()
            .map(|key| lookup.lookup(PresentationOperation::Redo, key))
    }

    /// Undoes through the most recent significant edit, including any
    /// insignificant edits posted after it.
    pub fn undo(&mut self) -> Result<(), HistoryError> {
        if self.compound_depth != 0 {
            return Err(HistoryError::CompoundEditOpen);
        }
        let target = self
            .past
            .iter()
            .rposition(|edit| edit.is_significant())
            .ok_or(HistoryError::NothingToUndo)?;
        let mut undone = self.past.split_off(target);
        for edit in undone.iter_mut().rev() {
            edit.undo();
        }
        for edit in undone.into_iter().rev() {
            self.future.push_front(edit);
        }
        Ok(())
    }

    /// Redoes through the next significant edit, including any insignificant
    /// edits that precede it.
    pub fn redo(&mut self) -> Result<(), HistoryError> {
        if self.compound_depth != 0 {
            return Err(HistoryError::CompoundEditOpen);
        }
        let target = self
            .future
            .iter()
            .position(|edit| edit.is_significant())
            .ok_or(HistoryError::NothingToRedo)?;
        for _ in 0..=target {
            let mut edit = self
                .future
                .pop_front()
                .expect("redo target was computed from the same queue");
            edit.redo();
            self.past.push(edit);
        }
        Ok(())
    }

    /// Drops both branches and any currently accumulated compound edit.
    pub fn clear(&mut self) {
        self.past.clear();
        self.future.clear();
        self.compound_edits.clear();
        self.compound_depth = 0;
    }
}

/// A controller edit that receives its model context when traversed.
///
/// This complements [`Edit`] for applications that own their model directly
/// instead of behind `Rc<RefCell<_>>`. It keeps controller operations testable
/// without coupling this crate to `sh3d-core`.
pub trait ContextEdit<C> {
    fn undo(&mut self, context: &mut C);
    fn redo(&mut self, context: &mut C);

    fn is_significant(&self) -> bool {
        true
    }

    fn presentation_key(&self) -> &str;
}

struct ContextCompoundEdit<C> {
    edits: Vec<Box<dyn ContextEdit<C>>>,
}

impl<C> ContextEdit<C> for ContextCompoundEdit<C> {
    fn undo(&mut self, context: &mut C) {
        for edit in self.edits.iter_mut().rev() {
            edit.undo(context);
        }
    }

    fn redo(&mut self, context: &mut C) {
        for edit in &mut self.edits {
            edit.redo(context);
        }
    }

    fn is_significant(&self) -> bool {
        self.edits.iter().any(|edit| edit.is_significant())
    }

    fn presentation_key(&self) -> &str {
        self.edits.last().map_or("", |edit| edit.presentation_key())
    }
}

/// Swing-compatible undo history for edits that mutate an explicit context.
pub struct ContextUndoHistory<C> {
    past: Vec<Box<dyn ContextEdit<C>>>,
    future: VecDeque<Box<dyn ContextEdit<C>>>,
    compound_depth: usize,
    compound_edits: Vec<Box<dyn ContextEdit<C>>>,
}

impl<C> Default for ContextUndoHistory<C> {
    fn default() -> Self {
        Self {
            past: Vec::new(),
            future: VecDeque::new(),
            compound_depth: 0,
            compound_edits: Vec::new(),
        }
    }
}

impl<C: 'static> ContextUndoHistory<C> {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn past_len(&self) -> usize {
        self.past.len()
    }

    pub fn future_len(&self) -> usize {
        self.future.len()
    }

    pub fn can_undo(&self) -> bool {
        self.compound_depth == 0 && self.past.iter().any(|edit| edit.is_significant())
    }

    pub fn can_redo(&self) -> bool {
        self.compound_depth == 0 && self.future.iter().any(|edit| edit.is_significant())
    }

    pub fn begin_compound_edit(&mut self) {
        self.compound_depth += 1;
    }

    pub fn end_compound_edit(&mut self) -> Result<CompoundEnd, HistoryError> {
        if self.compound_depth == 0 {
            return Err(HistoryError::NoCompoundEdit);
        }
        self.compound_depth -= 1;
        if self.compound_depth != 0 {
            return Ok(CompoundEnd::Nested);
        }

        let edits = std::mem::take(&mut self.compound_edits);
        if !edits.iter().any(|edit| edit.is_significant()) {
            return Ok(CompoundEnd::Discarded);
        }
        self.future.clear();
        self.past.push(Box::new(ContextCompoundEdit { edits }));
        Ok(CompoundEnd::Recorded)
    }

    pub fn post_edit(&mut self, edit: impl ContextEdit<C> + 'static) {
        self.post_boxed_edit(Box::new(edit));
    }

    pub fn post_boxed_edit(&mut self, edit: Box<dyn ContextEdit<C>>) {
        if self.compound_depth != 0 {
            self.compound_edits.push(edit);
        } else {
            self.future.clear();
            self.past.push(edit);
        }
    }

    pub fn undo_presentation_key(&self) -> Option<&str> {
        if self.compound_depth != 0 {
            return None;
        }
        self.past
            .iter()
            .rfind(|edit| edit.is_significant())
            .map(|edit| edit.presentation_key())
    }

    pub fn redo_presentation_key(&self) -> Option<&str> {
        if self.compound_depth != 0 {
            return None;
        }
        self.future
            .iter()
            .find(|edit| edit.is_significant())
            .map(|edit| edit.presentation_key())
    }

    pub fn undo_presentation_name(&self, lookup: &impl PresentationLookup) -> Option<String> {
        self.undo_presentation_key()
            .map(|key| lookup.lookup(PresentationOperation::Undo, key))
    }

    pub fn redo_presentation_name(&self, lookup: &impl PresentationLookup) -> Option<String> {
        self.redo_presentation_key()
            .map(|key| lookup.lookup(PresentationOperation::Redo, key))
    }

    pub fn undo(&mut self, context: &mut C) -> Result<(), HistoryError> {
        if self.compound_depth != 0 {
            return Err(HistoryError::CompoundEditOpen);
        }
        let target = self
            .past
            .iter()
            .rposition(|edit| edit.is_significant())
            .ok_or(HistoryError::NothingToUndo)?;
        let mut undone = self.past.split_off(target);
        for edit in undone.iter_mut().rev() {
            edit.undo(context);
        }
        for edit in undone.into_iter().rev() {
            self.future.push_front(edit);
        }
        Ok(())
    }

    pub fn redo(&mut self, context: &mut C) -> Result<(), HistoryError> {
        if self.compound_depth != 0 {
            return Err(HistoryError::CompoundEditOpen);
        }
        let target = self
            .future
            .iter()
            .position(|edit| edit.is_significant())
            .ok_or(HistoryError::NothingToRedo)?;
        for _ in 0..=target {
            let mut edit = self
                .future
                .pop_front()
                .expect("redo target was computed from the same queue");
            edit.redo(context);
            self.past.push(edit);
        }
        Ok(())
    }

    pub fn clear(&mut self) {
        self.past.clear();
        self.future.clear();
        self.compound_depth = 0;
        self.compound_edits.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::rc::Rc;

    struct ContextDelta {
        amount: i32,
        key: &'static str,
        significant: bool,
    }

    impl ContextEdit<i32> for ContextDelta {
        fn undo(&mut self, context: &mut i32) {
            *context -= self.amount;
        }

        fn redo(&mut self, context: &mut i32) {
            *context += self.amount;
        }

        fn is_significant(&self) -> bool {
            self.significant
        }

        fn presentation_key(&self) -> &str {
            self.key
        }
    }

    fn apply_delta(history: &mut UndoHistory, value: &Rc<RefCell<i32>>, delta: i32, key: &str) {
        *value.borrow_mut() += delta;
        let undo_value = Rc::clone(value);
        let redo_value = Rc::clone(value);
        history.post_edit(ClosureEdit::new(
            key,
            move || *undo_value.borrow_mut() -= delta,
            move || *redo_value.borrow_mut() += delta,
        ));
    }

    fn logged_edit(
        log: &Rc<RefCell<Vec<String>>>,
        name: &'static str,
        significant: bool,
    ) -> impl Edit + use<> {
        let undo_log = Rc::clone(log);
        let redo_log = Rc::clone(log);
        ClosureEdit::new(
            name,
            move || undo_log.borrow_mut().push(format!("undo-{name}")),
            move || redo_log.borrow_mut().push(format!("redo-{name}")),
        )
        .with_significance(significant)
    }

    #[test]
    fn forward_undo_and_redo_sequence_restores_state() {
        let value = Rc::new(RefCell::new(0));
        let mut history = UndoHistory::new();

        apply_delta(&mut history, &value, 3, "addThree");
        apply_delta(&mut history, &value, 7, "addSeven");
        assert_eq!(*value.borrow(), 10);
        assert!(history.can_undo());
        assert!(!history.can_redo());

        history.undo().unwrap();
        assert_eq!(*value.borrow(), 3);
        assert_eq!(history.undo_presentation_key(), Some("addThree"));
        assert_eq!(history.redo_presentation_key(), Some("addSeven"));

        history.undo().unwrap();
        assert_eq!(*value.borrow(), 0);
        assert!(!history.can_undo());

        history.redo().unwrap();
        history.redo().unwrap();
        assert_eq!(*value.borrow(), 10);
        assert!(!history.can_redo());
    }

    #[test]
    fn posting_after_undo_invalidates_redo_branch() {
        let value = Rc::new(RefCell::new(0));
        let mut history = UndoHistory::new();
        apply_delta(&mut history, &value, 1, "one");
        apply_delta(&mut history, &value, 2, "two");
        history.undo().unwrap();
        assert!(history.can_redo());

        apply_delta(&mut history, &value, 4, "four");
        assert_eq!(*value.borrow(), 5);
        assert!(!history.can_redo());
        assert_eq!(history.future_len(), 0);
        assert_eq!(history.redo(), Err(HistoryError::NothingToRedo));
    }

    #[test]
    fn nested_compounds_flatten_and_preserve_execution_order() {
        let log = Rc::new(RefCell::new(Vec::new()));
        let mut history = UndoHistory::new();
        history.begin_compound_edit();
        history.post_edit(logged_edit(&log, "a", true));
        history.begin_compound_edit();
        history.post_edit(logged_edit(&log, "b", true));
        assert_eq!(history.end_compound_edit(), Ok(CompoundEnd::Nested));
        history.post_edit(logged_edit(&log, "c", true));
        assert_eq!(history.past_len(), 0);
        assert_eq!(history.end_compound_edit(), Ok(CompoundEnd::Recorded));
        assert_eq!(history.past_len(), 1);
        assert_eq!(history.undo_presentation_key(), Some("c"));

        history.undo().unwrap();
        assert_eq!(&*log.borrow(), &["undo-c", "undo-b", "undo-a"]);
        log.borrow_mut().clear();
        history.redo().unwrap();
        assert_eq!(&*log.borrow(), &["redo-a", "redo-b", "redo-c"]);
    }

    #[test]
    fn all_insignificant_compound_is_discarded_without_invalidating_redo() {
        let value = Rc::new(RefCell::new(0));
        let mut history = UndoHistory::new();
        apply_delta(&mut history, &value, 1, "one");
        history.undo().unwrap();
        assert!(history.can_redo());

        history.begin_compound_edit();
        history.post_edit(PresentationMarker::new("selectionOnly"));
        assert_eq!(history.end_compound_edit(), Ok(CompoundEnd::Discarded));
        assert_eq!(history.past_len(), 0);
        assert_eq!(history.future_len(), 1);
        assert!(history.can_redo());
    }

    #[test]
    fn insignificant_marker_renames_a_significant_compound() {
        let log = Rc::new(RefCell::new(Vec::new()));
        let mut history = UndoHistory::new();
        history.begin_compound_edit();
        history.post_edit(logged_edit(&log, "deleteItems", true));
        history.post_edit(PresentationMarker::new("undoCutName"));
        assert_eq!(history.end_compound_edit(), Ok(CompoundEnd::Recorded));
        assert_eq!(history.undo_presentation_key(), Some("undoCutName"));

        history.undo().unwrap();
        assert_eq!(&*log.borrow(), &["undo-deleteItems"]);
        log.borrow_mut().clear();
        history.redo().unwrap();
        assert_eq!(&*log.borrow(), &["redo-deleteItems"]);
    }

    #[test]
    fn significant_marker_can_create_a_named_compound_like_java() {
        let mut history = UndoHistory::new();
        history.begin_compound_edit();
        history.post_edit(PresentationMarker::new("undoCutName").significant());
        assert_eq!(history.end_compound_edit(), Ok(CompoundEnd::Recorded));
        assert!(history.can_undo());
        assert_eq!(history.undo_presentation_key(), Some("undoCutName"));
    }

    #[test]
    fn insignificant_edits_are_swept_around_significant_stopping_points() {
        let log = Rc::new(RefCell::new(Vec::new()));
        let mut history = UndoHistory::new();
        history.post_edit(logged_edit(&log, "a", true));
        history.post_edit(logged_edit(&log, "i", false));
        history.post_edit(logged_edit(&log, "b", true));

        history.undo().unwrap();
        assert_eq!(&*log.borrow(), &["undo-b"]);
        history.undo().unwrap();
        assert_eq!(&*log.borrow(), &["undo-b", "undo-i", "undo-a"]);

        log.borrow_mut().clear();
        history.redo().unwrap();
        assert_eq!(&*log.borrow(), &["redo-a"]);
        history.redo().unwrap();
        assert_eq!(&*log.borrow(), &["redo-a", "redo-i", "redo-b"]);
    }

    #[test]
    fn direct_insignificant_edit_invalidates_redo_but_is_not_a_target() {
        let value = Rc::new(RefCell::new(0));
        let mut history = UndoHistory::new();
        apply_delta(&mut history, &value, 1, "one");
        history.undo().unwrap();
        assert!(history.can_redo());

        history.post_edit(PresentationMarker::new("selectionOnly"));
        assert!(!history.can_undo());
        assert!(!history.can_redo());
        assert_eq!(history.past_len(), 1);
        assert_eq!(history.future_len(), 0);
    }

    #[test]
    fn presentation_lookup_receives_direction_and_controller_key() {
        let mut history = UndoHistory::new();
        history.post_edit(PresentationMarker::new("undoMoveName").significant());
        fn french(operation: PresentationOperation, key: &str) -> String {
            match (operation, key) {
                (PresentationOperation::Undo, "undoMoveName") => "Annuler Déplacer".to_owned(),
                (PresentationOperation::Redo, "undoMoveName") => "Rétablir Déplacer".to_owned(),
                _ => unreachable!(),
            }
        }
        assert_eq!(
            history.undo_presentation_name(&french).as_deref(),
            Some("Annuler Déplacer")
        );
        history.undo().unwrap();
        assert_eq!(
            history.redo_presentation_name(&french).as_deref(),
            Some("Rétablir Déplacer")
        );
    }

    #[test]
    fn compound_scope_rejects_traversal_and_unbalanced_end() {
        let mut history = UndoHistory::new();
        assert_eq!(
            history.end_compound_edit(),
            Err(HistoryError::NoCompoundEdit)
        );
        history.begin_compound_edit();
        history.post_edit(PresentationMarker::new("x").significant());
        assert!(!history.can_undo());
        assert_eq!(history.undo(), Err(HistoryError::CompoundEditOpen));
        assert_eq!(history.redo(), Err(HistoryError::CompoundEditOpen));
    }

    #[test]
    fn clear_resets_both_branches_and_an_open_compound() {
        let mut history = UndoHistory::new();
        history.post_edit(PresentationMarker::new("a").significant());
        history.undo().unwrap();
        history.begin_compound_edit();
        history.post_edit(PresentationMarker::new("b").significant());
        history.clear();

        assert_eq!(history.past_len(), 0);
        assert_eq!(history.future_len(), 0);
        assert_eq!(history.compound_depth(), 0);
        assert!(!history.can_undo());
        assert!(!history.can_redo());
    }

    #[test]
    fn contextual_history_mutates_explicit_model_and_sweeps_insignificant_edits() {
        let mut value = 5;
        let mut history = ContextUndoHistory::new();
        history.post_edit(ContextDelta {
            amount: 3,
            key: "three",
            significant: true,
        });
        history.post_edit(ContextDelta {
            amount: 2,
            key: "selection",
            significant: false,
        });

        assert_eq!(history.undo_presentation_key(), Some("three"));
        history.undo(&mut value).unwrap();
        assert_eq!(value, 0);
        assert!(history.can_redo());
        history.redo(&mut value).unwrap();
        assert_eq!(value, 3);
        assert_eq!(history.redo(&mut value), Err(HistoryError::NothingToRedo));
    }

    #[test]
    fn contextual_compounds_preserve_forward_and_reverse_order() {
        let mut value = 11;
        let mut history = ContextUndoHistory::new();
        history.begin_compound_edit();
        history.post_edit(ContextDelta {
            amount: 4,
            key: "four",
            significant: true,
        });
        history.post_edit(ContextDelta {
            amount: 7,
            key: "seven",
            significant: true,
        });
        assert_eq!(history.end_compound_edit(), Ok(CompoundEnd::Recorded));

        history.undo(&mut value).unwrap();
        assert_eq!(value, 0);
        history.redo(&mut value).unwrap();
        assert_eq!(value, 11);
        assert_eq!(history.undo_presentation_key(), Some("seven"));
    }

    #[test]
    fn contextual_redo_presentation_tracks_the_next_edit_in_queue_order() {
        let mut value = 3;
        let mut history = ContextUndoHistory::new();
        history.post_edit(ContextDelta {
            amount: 1,
            key: "one",
            significant: true,
        });
        history.post_edit(ContextDelta {
            amount: 2,
            key: "two",
            significant: true,
        });

        history.undo(&mut value).unwrap();
        history.undo(&mut value).unwrap();
        assert_eq!(value, 0);
        assert_eq!(history.redo_presentation_key(), Some("one"));

        history.begin_compound_edit();
        assert_eq!(history.undo_presentation_key(), None);
        assert_eq!(history.redo_presentation_key(), None);
        assert_eq!(history.end_compound_edit(), Ok(CompoundEnd::Discarded));

        history.redo(&mut value).unwrap();
        assert_eq!(value, 1);
        assert_eq!(history.redo_presentation_key(), Some("two"));
    }
}
