use sh3d_core::{Home, ObjectId, Site};
use sh3d_undo::{ContextEdit, ContextUndoHistory};

pub struct SiteController;
impl SiteController {
    pub fn newly_off_site(home: &Home, proposed: &Site) -> Vec<ObjectId> {
        let old = home.off_site_ids();
        proposed
            .off_site_ids(home)
            .difference(&old)
            .cloned()
            .collect()
    }
    /// The caller presents newly Off-Site objects before committing a proposal.
    pub fn apply(
        home: &mut Home,
        history: &mut ContextUndoHistory<Home>,
        site: Option<Site>,
    ) -> Result<(), &'static str> {
        if site.as_ref().is_some_and(|s| !s.is_valid()) {
            return Err("Enter finite positions and positive dimensions.");
        }
        if home.site == site {
            return Ok(());
        }
        let before = home.site.clone();
        home.site = site.clone();
        home.modified = true;
        history.post_edit(SiteEdit {
            before,
            after: site,
        });
        Ok(())
    }
}
struct SiteEdit {
    before: Option<Site>,
    after: Option<Site>,
}
impl ContextEdit<Home> for SiteEdit {
    fn undo(&mut self, home: &mut Home) {
        home.site = self.before.clone();
        home.modified = true;
    }
    fn redo(&mut self, home: &mut Home) {
        home.site = self.after.clone();
        home.modified = true;
    }
    fn presentation_key(&self) -> &str {
        "Define Site"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn site_creation_modification_deletion_undo_and_redo() {
        let mut home = Home::default();
        let mut history = ContextUndoHistory::new();
        let first = Site::fitted(&home);
        SiteController::apply(&mut home, &mut history, Some(first.clone())).unwrap();
        let second = Site {
            x: 123.0,
            y: -345.0,
            width: 1524.0,
            depth: 2030.0,
            angle: 0.43,
            ..first.clone()
        };
        SiteController::apply(&mut home, &mut history, Some(second.clone())).unwrap();
        SiteController::apply(&mut home, &mut history, None).unwrap();
        history.undo(&mut home).unwrap();
        assert_eq!(home.site, Some(second));
        history.undo(&mut home).unwrap();
        assert_eq!(home.site, Some(first.clone()));
        history.undo(&mut home).unwrap();
        assert_eq!(home.site, None);
        history.redo(&mut home).unwrap();
        assert_eq!(home.site, Some(first));
        assert!(
            SiteController::apply(
                &mut home,
                &mut history,
                Some(Site {
                    width: -1.0,
                    ..Site::default()
                })
            )
            .is_err()
        );
    }
}
