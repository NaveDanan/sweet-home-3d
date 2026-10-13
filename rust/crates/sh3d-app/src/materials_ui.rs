//! Searchable material shelf and reversible surface-edit transaction.
use crate::{
    dialog_theme,
    materials::{CATEGORIES, CREDIT, MaterialLibrary},
};
use eframe::egui::{self, TextureHandle};
use sh3d_core::{
    Home, HomeObject, HomePieceOfFurniture, Room, Wall,
    finishes::{self, Finish, FinishMaps, Surface, SurfaceTarget, TileJointGrout, TileJoints},
};
use sh3d_undo::{ContextEdit, ContextUndoHistory};
use std::collections::{BTreeMap, BTreeSet};
#[derive(Clone, Debug, PartialEq)]
pub enum SavedSurface {
    Wall(Wall, Surface),
    Room(Room, Surface),
    Furniture(HomePieceOfFurniture),
}

fn floor_joint_controls(ui: &mut egui::Ui, finish: &mut Finish, has_floor: bool) -> bool {
    let mut enabled = finish.tile_joints.is_some();
    let mut changed = ui
        .add_enabled(
            has_floor,
            egui::Checkbox::new(&mut enabled, "Floor tile joints"),
        )
        .changed();
    if changed {
        finish.tile_joints = enabled.then_some(TileJoints {
            width_cm: 0.25,
            depth_cm: 0.02,
            bevel_cm: 0.05,
            pitch_cm: None,
            grout: None,
        });
        if enabled {
            finish.mesh_depth_cm = 0.0;
        }
    }
    if let Some(joints) = &mut finish.tile_joints {
        ui.add_enabled_ui(has_floor, |ui| {
            ui.horizontal_wrapped(|ui| {
                for (label, value) in [
                    ("Width", &mut joints.width_cm),
                    ("Recess", &mut joints.depth_cm),
                    ("Edge bevel", &mut joints.bevel_cm),
                ] {
                    ui.label(label);
                    let mut millimetres = *value * 10.0;
                    if ui
                        .add(
                            egui::DragValue::new(&mut millimetres)
                                .speed(0.05)
                                .range(0.0..=100.0)
                                .suffix(" mm"),
                        )
                        .changed()
                    {
                        *value = millimetres / 10.0;
                        changed = true;
                    }
                }
            });
            let mut independent_pitch = joints.pitch_cm.is_some();
            if ui.checkbox(&mut independent_pitch, "Separate slab size").changed() {
                joints.pitch_cm = independent_pitch.then_some(finish.size_cm);
                changed = true;
            }
            if let Some(pitch) = &mut joints.pitch_cm {
                ui.horizontal_wrapped(|ui| {
                    for (label, value) in ["Slab width", "Slab length"].into_iter().zip(pitch.iter_mut()) {
                        ui.label(label);
                        changed |= ui.add(egui::DragValue::new(value).speed(0.5).range(0.1..=100000.0).suffix(" cm")).changed();
                    }
                });
            }
            ui.small("Uses the pattern rotation and offset. Applies only to floors.");
            let mut own_grout = joints.grout.is_some();
            if ui
                .checkbox(&mut own_grout, "Separate grout material")
                .changed()
            {
                joints.grout = own_grout.then_some(TileJointGrout {
                    color_linear: [0.25, 0.23, 0.20],
                    roughness: 0.65,
                });
                changed = true;
            }
            if let Some(grout) = &mut joints.grout {
                ui.horizontal(|ui| {
                    ui.label("Grout color");
                    changed |= ui.color_edit_button_rgb(&mut grout.color_linear).changed();
                    changed |= ui
                        .add(
                            egui::Slider::new(&mut grout.roughness, 0.0..=1.0)
                                .text("Grout roughness"),
                        )
                        .changed();
                });
                ui.small(
                    "Colors only the recessed bottom; the tile and edge bevel retain their finish.",
                );
            }
        });
    }
    changed
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn floor_joint_controls_enable_physical_defaults_and_use_the_existing_undo_path() {
        let context = egui::Context::default();
        let mut finish = Finish {
            mesh_depth_cm: 1.5,
            ..Default::default()
        };
        let frame = |finish: &mut Finish, events| {
            context.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        floor_joint_controls(ui, finish, true);
                    });
                },
            )
        };
        let output = frame(&mut finish, vec![]);
        let point = output
            .shapes
            .iter()
            .find_map(|shape| {
                if let egui::epaint::Shape::Text(text) = &shape.shape {
                    (text.galley.job.text == "Floor tile joints")
                        .then(|| text.pos + text.galley.size() * 0.5)
                } else {
                    None
                }
            })
            .expect("floor joint checkbox is visible");
        for pressed in [true, false] {
            frame(
                &mut finish,
                vec![
                    egui::Event::PointerMoved(point),
                    egui::Event::PointerButton {
                        pos: point,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: Default::default(),
                    },
                ],
            );
        }
        assert_eq!(
            finish.tile_joints,
            Some(TileJoints {
                width_cm: 0.25,
                depth_cm: 0.02,
                bevel_cm: 0.05,
                pitch_cm: None,
                grout: None,
            })
        );
        assert_eq!(finish.mesh_depth_cm, 0.0);
        let output = frame(&mut finish, vec![]);
        let point = output
            .shapes
            .iter()
            .find_map(|shape| {
                if let egui::epaint::Shape::Text(text) = &shape.shape {
                    (text.galley.job.text == "Separate grout material")
                        .then(|| text.pos + text.galley.size() * 0.5)
                } else {
                    None
                }
            })
            .expect("grout is editable through the floor Finish controls");
        for pressed in [true, false] {
            frame(
                &mut finish,
                vec![
                    egui::Event::PointerMoved(point),
                    egui::Event::PointerButton {
                        pos: point,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: Default::default(),
                    },
                ],
            );
        }
        assert_eq!(
            finish.tile_joints.unwrap().grout,
            Some(TileJointGrout {
                color_linear: [0.25, 0.23, 0.20],
                roughness: 0.65,
            })
        );
        let directory = tempfile::tempdir().unwrap();
        let base = directory.path().join("base.png");
        image::RgbaImage::from_pixel(2, 2, image::Rgba([210, 205, 195, 255]))
            .save(&base)
            .unwrap();
        let maps = BTreeMap::from([(
            "base".into(),
            sh3d_core::ContentProperty(base.to_string_lossy().into_owned()),
        )]);
        let mut home = sh3d_viewport_fixture::representative_home();
        let target = SurfaceTarget {
            id: home.rooms[0].id.clone(),
            surface: Surface::Floor,
        };
        let original_room = home.rooms[0].clone();
        let original_walls = home.walls.clone();
        let mut panel = MaterialsPanel::default();
        let mut history = ContextUndoHistory::new();
        panel
            .preview_on(&mut home, vec![target.clone()], &finish, &maps)
            .unwrap();
        assert_eq!(
            finishes::read(&home.rooms[0], Surface::Floor)
                .unwrap()
                .0
                .tile_joints,
            finish.tile_joints
        );
        assert!(panel.commit(&home, &mut history));
        history.undo(&mut home).unwrap();
        assert_eq!(home.rooms[0], original_room);
        history.redo(&mut home).unwrap();
        let applied = home.rooms[0].clone();
        // A conventional paint operation removes the joint metadata and still
        // restores the entire Finish on undo, including its portable maps.
        let before = SavedSurface::capture(&home, &[target.clone()]);
        finishes::clear(&mut home.rooms[0], Surface::Floor);
        home.rooms[0].floor_texture = None;
        home.rooms[0].floor_color = Some(0xffccbbaa);
        let after = SavedSurface::capture(&home, &[target]);
        history.post_edit(FinishEdit { before, after });
        assert!(finishes::read(&home.rooms[0], Surface::Floor).is_none());
        history.undo(&mut home).unwrap();
        assert_eq!(home.rooms[0], applied);
        history.redo(&mut home).unwrap();
        assert!(home.rooms[0].floor_texture.is_none());
        assert_eq!(home.rooms[0].floor_color, Some(0xffccbbaa));
        assert_eq!(home.walls, original_walls);
    }

    #[test]
    fn non_floor_picker_keeps_joint_controls_disabled() {
        let context = egui::Context::default();
        let mut finish = Finish::default();
        let output = context.run_ui(Default::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                floor_joint_controls(ui, &mut finish, false);
            });
        });
        let point = output
            .shapes
            .iter()
            .find_map(|shape| {
                if let egui::epaint::Shape::Text(text) = &shape.shape {
                    (text.galley.job.text == "Floor tile joints")
                        .then(|| text.pos + text.galley.size() * 0.5)
                } else {
                    None
                }
            })
            .unwrap();
        for pressed in [true, false] {
            let _ = context.run_ui(
                egui::RawInput {
                    events: vec![
                        egui::Event::PointerMoved(point),
                        egui::Event::PointerButton {
                            pos: point,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: Default::default(),
                        },
                    ],
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        floor_joint_controls(ui, &mut finish, false);
                    });
                },
            );
        }
        assert_eq!(finish, Finish::default());
    }
    #[test]
    fn thumbnail_card_to_live_preview_apply_and_undo_through_egui() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().join("base.png");
        image::RgbaImage::from_pixel(8, 8, image::Rgba([160, 80, 50, 255]))
            .save(&base)
            .unwrap();
        std::fs::copy(&base, dir.path().join("thumb-brick_wall_001.img")).unwrap();
        let record = crate::materials::parse_catalog(&serde_json::json!({
        "brick_wall_001":{
        "name":"Brick test","dimensions":[2000,1000]}
        }
        ))
        .remove(0);
        let maps = BTreeMap::from([("base".into(), base.to_string_lossy().into_owned())]);
        let mut library = MaterialLibrary::new(dir.path().into());
        library.records = vec![record.clone()];
        library.ready.insert(
            "brick_wall_001:1k".into(),
            crate::materials::CachedMaterial {
                record,
                quality: "1k".into(),
                maps,
                hashes: BTreeMap::new(),
            },
        );
        let mut panel = MaterialsPanel {
            open: true,
            library: Some(library),
            ..Default::default()
        };
        let mut home = sh3d_viewport_fixture::representative_home();
        home.selected_ids = ["wall-north".into(), "room-west".into()]
            .into_iter()
            .collect();
        let mut history = ContextUndoHistory::new();
        let ctx = egui::Context::default();
        fn frame(
            ctx: &egui::Context,
            panel: &mut MaterialsPanel,
            home: &mut Home,
            history: &mut ContextUndoHistory<Home>,
            events: Vec<egui::Event>,
        ) -> egui::FullOutput {
            ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1280.0, 1100.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    panel.show(ctx, home, history, None);
                },
            )
        }
        fn button(output: &egui::FullOutput, text: &str) -> Option<egui::Pos2> {
            output.shapes.iter().find_map(|shape| {
                if let egui::epaint::Shape::Text(s) = &shape.shape {
                    let point = s.pos + s.galley.size() * 0.5;
                    (s.galley.job.text == text && shape.clip_rect.contains(point)).then_some(point)
                } else {
                    None
                }
            })
        }
        fn click(
            ctx: &egui::Context,
            panel: &mut MaterialsPanel,
            home: &mut Home,
            history: &mut ContextUndoHistory<Home>,
            point: egui::Pos2,
        ) {
            for pressed in [true, false] {
                frame(
                    ctx,
                    panel,
                    home,
                    history,
                    vec![
                        egui::Event::PointerMoved(point),
                        egui::Event::PointerButton {
                            pos: point,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: Default::default(),
                        },
                    ],
                );
            }
        }
        let _ = frame(&ctx, &mut panel, &mut home, &mut history, vec![]);
        // Let egui settle its initial window positioning.
        let mut output = frame(&ctx, &mut panel, &mut home, &mut history, vec![]);
        let card = button(&output, "Brick test").expect("visible thumbnail card");
        click(&ctx, &mut panel, &mut home, &mut history, card);
        assert_eq!(panel.selected.as_deref(), Some("brick_wall_001"));
        for _ in 0..8 {
            output = frame(&ctx, &mut panel, &mut home, &mut history, vec![]);
            if button(&output, "Preview on selection").is_some() {
                break;
            }
            frame(
                &ctx,
                &mut panel,
                &mut home,
                &mut history,
                vec![
                    egui::Event::PointerMoved(egui::pos2(750.0, 550.0)),
                    egui::Event::MouseWheel {
                        unit: egui::MouseWheelUnit::Point,
                        phase: egui::TouchPhase::Move,
                        delta: egui::vec2(0.0, -220.0),
                        modifiers: Default::default(),
                    },
                ],
            );
        }
        click(
            &ctx,
            &mut panel,
            &mut home,
            &mut history,
            button(&output, "Preview on selection").expect("reachable preview controls"),
        );
        assert!(panel.live);
        assert!(home.walls[0].left_side_texture.is_some());
        assert!(home.walls[0].right_side_texture.is_none());
        assert!(home.rooms[0].floor_texture.is_some());
        assert_eq!(home.rooms[0].floor_texture.as_ref().unwrap().width, 200.0);
        output = frame(&ctx, &mut panel, &mut home, &mut history, vec![]);
        click(
            &ctx,
            &mut panel,
            &mut home,
            &mut history,
            button(&output, "Apply").unwrap(),
        );
        assert_eq!(history.past_len(), 1);
        history.undo(&mut home).unwrap();
        assert!(home.walls[0].left_side_texture.is_none());
        history.redo(&mut home).unwrap();
        assert!(home.walls[0].left_side_texture.is_some());
        let applied = home.walls[0].left_side_texture.clone();
        let mut adjusted = panel.finish.clone();
        adjusted.size_cm = [75.0, 50.0];
        panel
            .preview_on(
                &mut home,
                panel.targets.iter().cloned().collect(),
                &adjusted,
                &panel.maps.clone(),
            )
            .unwrap();
        home.selected_ids = ["room-west".into()].into_iter().collect();
        frame(&ctx, &mut panel, &mut home, &mut history, vec![]);
        assert!(!panel.live);
        assert_eq!(home.walls[0].left_side_texture, applied);
        assert_eq!(history.past_len(), 1);
    }
}
impl SavedSurface {
    pub fn capture(home: &Home, targets: &[SurfaceTarget]) -> Vec<Self> {
        targets
            .iter()
            .filter_map(|t| match t.surface {
                Surface::WallLeft | Surface::WallRight => home
                    .walls
                    .iter()
                    .find(|w| w.id == t.id)
                    .map(|w| Self::Wall(w.clone(), t.surface)),
                Surface::Floor | Surface::Ceiling => home
                    .rooms
                    .iter()
                    .find(|r| r.id == t.id)
                    .map(|r| Self::Room(r.clone(), t.surface)),
                Surface::Furniture => {
                    fn find<'a>(
                        p: &'a [HomePieceOfFurniture],
                        t: &SurfaceTarget,
                    ) -> Option<&'a HomePieceOfFurniture> {
                        for p in p {
                            if p.id == t.id {
                                return Some(p);
                            }
                            if let Some(found) = find(&p.children, t) {
                                return Some(found);
                            }
                        }
                        None
                    }
                    find(&home.furniture, t).cloned().map(Self::Furniture)
                }
            })
            .collect()
    }
    pub fn restore(&self, home: &mut Home) {
        fn properties(current: &mut impl HomeObject, saved: &impl HomeObject, surface: Surface) {
            let prefix = format!("{}.{}", finishes::PREFIX, surface.key());
            current
                .properties_mut()
                .retain(|k, _| !(k == &prefix || k.starts_with(&format!("{prefix}."))));
            for (k, v) in saved
                .properties()
                .iter()
                .filter(|(k, _)| *k == &prefix || k.starts_with(&format!("{prefix}.")))
            {
                current.properties_mut().insert(k.clone(), v.clone());
            }
        }
        match self {
            Self::Wall(old, surface) => {
                if let Some(w) = home.walls.iter_mut().find(|w| w.id == old.id) {
                    properties(w, old, *surface);
                    if *surface == Surface::WallLeft {
                        w.left_side_texture = old.left_side_texture.clone();
                        w.left_side_color = old.left_side_color;
                        w.left_side_shininess = old.left_side_shininess;
                    } else {
                        w.right_side_texture = old.right_side_texture.clone();
                        w.right_side_color = old.right_side_color;
                        w.right_side_shininess = old.right_side_shininess;
                    }
                }
            }
            Self::Room(old, surface) => {
                if let Some(r) = home.rooms.iter_mut().find(|r| r.id == old.id) {
                    properties(r, old, *surface);
                    if *surface == Surface::Floor {
                        r.floor_texture = old.floor_texture.clone();
                        r.floor_color = old.floor_color;
                        r.floor_shininess = old.floor_shininess;
                    } else {
                        r.ceiling_texture = old.ceiling_texture.clone();
                        r.ceiling_color = old.ceiling_color;
                        r.ceiling_shininess = old.ceiling_shininess;
                    }
                }
            }
            Self::Furniture(old) => {
                if let Some(p) = finishes::furniture_mut(&mut home.furniture, &old.id) {
                    properties(p, old, Surface::Furniture);
                    p.texture = old.texture.clone();
                    p.color = old.color;
                    p.shininess = old.shininess;
                    p.materials = old.materials.clone();
                }
            }
        }
    }
}
pub struct FinishEdit {
    pub before: Vec<SavedSurface>,
    pub after: Vec<SavedSurface>,
}
impl ContextEdit<Home> for FinishEdit {
    fn undo(&mut self, h: &mut Home) {
        for s in &self.before {
            s.restore(h);
        }
    }
    fn redo(&mut self, h: &mut Home) {
        for s in &self.after {
            s.restore(h);
        }
    }
    fn presentation_key(&self) -> &str {
        "Materials & Finishes"
    }
}
#[derive(Default)]
pub struct PanelOutcome {
    pub changed: bool,
    pub committed: bool,
}
/// Property dialog that asked the Materials & Finishes window for a finish.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PickerOwner {
    Wall,
    Room,
    Furniture,
}
/// Finished picker interaction: `choice` is `None` when the user cancelled.
#[derive(Clone, Debug)]
pub struct FinishPick {
    pub owner: PickerOwner,
    pub choice: Option<(Finish, FinishMaps)>,
}
struct PickerSession {
    owner: PickerOwner,
    label: String,
}
pub struct MaterialsPanel {
    pub open: bool,
    library: Option<MaterialLibrary>,
    search: String,
    category: String,
    favorites_only: bool,
    selected: Option<String>,
    quality: String,
    finish: Finish,
    maps: FinishMaps,
    targets: BTreeSet<SurfaceTarget>,
    selection: Vec<SurfaceTarget>,
    before: Vec<SavedSurface>,
    active_targets: Vec<SurfaceTarget>,
    textures: BTreeMap<String, TextureHandle>,
    preview: super::materials_preview::Preview,
    error: Option<String>,
    live: bool,
    loading_library: Option<std::sync::mpsc::Receiver<MaterialLibrary>>,
    /// Picker mode: a property dialog waits for a finish instead of the
    /// panel previewing on the house selection.
    picker: Option<PickerSession>,
    pick_result: Option<FinishPick>,
}
impl Default for MaterialsPanel {
    fn default() -> Self {
        Self {
            open: false,
            library: None,
            search: String::new(),
            category: "All".into(),
            favorites_only: false,
            selected: None,
            quality: "1k".into(),
            finish: Finish::default(),
            maps: BTreeMap::new(),
            targets: BTreeSet::new(),
            selection: Vec::new(),
            before: vec![],
            active_targets: vec![],
            textures: BTreeMap::new(),
            preview: Default::default(),
            error: None,
            live: false,
            loading_library: None,
            picker: None,
            pick_result: None,
        }
    }
}
impl MaterialsPanel {
    /// Temporary opt-in desktop diagnostic; match the state of a user selecting
    /// a cached material and both wall sides before invoking the real preview.
    #[cfg(debug_assertions)]
    pub fn prepare_wall_material_repro(
        &mut self,
        home: &Home,
        targets: &[SurfaceTarget],
        finish: &Finish,
        maps: &FinishMaps,
    ) -> bool {
        if std::env::var_os("SH3D_REPRO_BULK_WALL_FINISH").is_none() || self.library.is_none() {
            return false;
        }
        self.selection = finishes::targets_for_home(home, true);
        self.targets = targets.iter().cloned().collect();
        self.selected = Some(finish.id.clone());
        self.quality = finish.quality.clone();
        self.finish = finish.clone();
        self.maps = maps.clone();
        self.preview.invalidate();
        true
    }

    /// Opens the window as a finish picker for a property dialog. Any live
    /// preview on the house is cancelled first because the dialog owns the
    /// surface being edited.
    pub fn open_picker(
        &mut self,
        home: &mut Home,
        owner: PickerOwner,
        label: String,
        current: Option<(Finish, FinishMaps)>,
    ) -> bool {
        let changed = self.cancel(home);
        self.picker = Some(PickerSession { owner, label });
        self.pick_result = None;
        self.error = None;
        if let Some((finish, maps)) = current {
            self.selected = None;
            self.finish = finish;
            self.maps = maps;
            self.preview.invalidate();
        }
        self.open = true;
        changed
    }
    /// The finish chosen (or the cancellation) of the last picker session.
    pub fn take_pick(&mut self) -> Option<FinishPick> {
        self.pick_result.take()
    }
    pub fn picking_for(&self) -> Option<PickerOwner> {
        self.picker.as_ref().map(|picker| picker.owner)
    }
    fn finish_picker(&mut self, choice: Option<(Finish, FinishMaps)>) {
        if let Some(picker) = self.picker.take() {
            self.pick_result = Some(FinishPick {
                owner: picker.owner,
                choice,
            });
        }
        self.open = false;
    }
    pub fn home_changed(&mut self) {
        self.before.clear();
        self.active_targets.clear();
        self.targets.clear();
        self.selection.clear();
        self.maps.clear();
        self.selected = None;
        self.finish = Finish::default();
        self.live = false;
        self.preview.invalidate();
        if self.picker.is_some() {
            self.finish_picker(None);
        }
    }
    pub fn committed_home(&self, home: &Home) -> Home {
        let mut committed = home.clone();
        for old in &self.before {
            old.restore(&mut committed);
        }
        committed
    }
    pub fn cancel(&mut self, home: &mut Home) -> bool {
        let changed = !self.before.is_empty();
        for old in self.before.drain(..) {
            old.restore(home);
        }
        self.active_targets.clear();
        self.live = false;
        changed
    }
    pub fn preview_on(
        &mut self,
        home: &mut Home,
        targets: Vec<SurfaceTarget>,
        finish: &Finish,
        maps: &FinishMaps,
    ) -> Result<(), String> {
        if self.active_targets != targets {
            self.cancel(home);
            self.before = SavedSurface::capture(home, &targets);
            self.active_targets = targets.clone();
        }
        if self.before.is_empty() {
            self.before = SavedSurface::capture(home, &targets);
        }
        finishes::apply(home, &targets, finish, maps)?;
        self.live = true;
        Ok(())
    }
    pub fn commit(&mut self, home: &Home, history: &mut ContextUndoHistory<Home>) -> bool {
        if self.before.is_empty() {
            return false;
        }
        let after = SavedSurface::capture(home, &self.active_targets);
        let before = std::mem::take(&mut self.before);
        self.active_targets.clear();
        self.live = false;
        if before == after {
            return false;
        }
        history.post_edit(FinishEdit { before, after });
        true
    }
    pub fn show(
        &mut self,
        ctx: &egui::Context,
        home: &mut Home,
        history: &mut ContextUndoHistory<Home>,
        archive: Option<&std::path::Path>,
    ) -> PanelOutcome {
        let mut outcome = PanelOutcome::default();
        if !self.open {
            return outcome;
        }
        if self.library.is_none() {
            if let Some(rx) = &self.loading_library {
                if let Ok(mut library) = rx.try_recv() {
                    library.refresh();
                    self.library = Some(library);
                    self.loading_library = None;
                }
            }
            if self.library.is_none() {
                if self.loading_library.is_none() {
                    let (tx, rx) = std::sync::mpsc::channel();
                    self.loading_library = Some(rx);
                    std::thread::spawn(move || {
                        let _ = tx.send(MaterialLibrary::default());
                    });
                }
                dialog_theme::window("Materials & Finishes")
                    .open(&mut self.open)
                    .default_size([1040.0, 740.0])
                    .show(ctx, |ui| {
                        dialog_theme::apply(ui);
                        ui.spinner();
                        ui.label("Opening cached material library…");
                    });
                ctx.request_repaint_after(std::time::Duration::from_millis(100));
                return outcome;
            }
        }
        ctx.request_repaint_after(std::time::Duration::from_millis(100));
        let picking = self.picker.is_some();
        let available = if picking {
            Vec::new()
        } else {
            finishes::targets_for_home(home, true)
        };
        if !picking && self.selection != available {
            // A provisional finish belongs to its original selection. Changing
            // selection restores those surfaces before editing another one.
            outcome.changed |= self.cancel(home);
            self.selection = available.clone();
            self.targets.clear();
            self.targets.extend(
                available
                    .iter()
                    .filter(|t| {
                        matches!(
                            t.surface,
                            Surface::WallLeft | Surface::Floor | Surface::Furniture
                        )
                    })
                    .cloned(),
            );
        }
        let library = self.library.as_mut().unwrap();
        library.poll();
        let mut open = self.open;
        let mut chosen = None;
        let mut request_preview = false;
        let mut cancel = false;
        let mut apply = false;
        let mut edit_existing = false;
        let mut import = false;
        let mut changed_controls = false;
        let mut pick_ok = false;
        let mut pick_cancel = false;
        let picker_label = self.picker.as_ref().map(|picker| picker.label.clone());
        dialog_theme::window("Materials & Finishes")
            .open(&mut open)
            .default_size([1040.0, 740.0])
            .min_size([860.0, 560.0])
            .resizable(true)
            .show(ctx, |ui| {
                dialog_theme::apply(ui);
                ui.spacing_mut().slider_width = 150.0;
                let full = ui.available_rect_before_wrap();
                let mut body = ui.new_child(
                    egui::UiBuilder::new()
                        .id_salt("materials_body")
                        .max_rect(full)
                        .layout(egui::Layout::top_down(egui::Align::Min)),
                );
                {
                    let ui = &mut body;
                    let ctx = ui.ctx().clone();
                    ui.horizontal_wrapped(|ui| {
                        ui.label("SURFACE LIBRARY");
                        ui.separator();
                        ui.hyperlink_to(CREDIT, "https://polyhaven.com");
                        ui.label("CC0 materials");
                        if ui.button("Refresh catalogue").clicked() {
                            library.refresh();
                        }
                        if ui.button("Import ambientCG ZIP…").clicked() {
                            import = true;
                        }
                    });
                    if let Some(error) = &library.catalog_error {
                        ui.colored_label(ui.visuals().warn_fg_color, error);
                    }
                    if let Some(error) = library.failures.get("import") {
                        ui.colored_label(ui.visuals().error_fg_color, error);
                    }
                    if let Some((_, done, total, map)) = &library.progress {
                        let fraction = if *total > 0 {
                            *done as f32 / *total as f32
                        } else {
                            0.0
                        };
                        ui.add(egui::ProgressBar::new(fraction).text(format!(
                            "Downloading {map}: {:.1} / {:.1} MB",
                            *done as f32 / 1048576.0,
                            *total as f32 / 1048576.0
                        )));
                    }
                    ui.separator();
                    // Reserve a fixed footer; neither scrolling column may cover
                    // the preview/apply/cancel actions.
                    let body_height = (ui.available_height() - 82.0).max(180.0);
                    ui.allocate_ui_with_layout(
                        egui::vec2(ui.available_width(), body_height),
                        egui::Layout::top_down(egui::Align::Min),
                        |ui| {
                            ui.columns(2, |columns| {
                                let ui = &mut columns[0];
                                ui.add(
                                    egui::TextEdit::singleline(&mut self.search)
                                        .hint_text("Search wood, brick, stone…")
                                        .desired_width(f32::INFINITY),
                                );
                                ui.horizontal(|ui| {
                                    egui::ComboBox::from_id_salt("material_category")
                                        .selected_text(&self.category)
                                        .show_ui(ui, |ui| {
                                            for category in
                                                std::iter::once(&"All").chain(CATEGORIES.iter())
                                            {
                                                ui.selectable_value(
                                                    &mut self.category,
                                                    category.to_string(),
                                                    *category,
                                                );
                                            }
                                        });
                                    ui.checkbox(&mut self.favorites_only, "Favorites");
                                });
                                let query = self.search.to_lowercase();
                                let records = library
                                    .records
                                    .iter()
                                    .filter(|record| {
                                        (self.category == "All" || record.category == self.category)
                                            && (!self.favorites_only
                                                || library.favorites.contains(&record.id))
                                            && (query.is_empty()
                                                || format!(
                                                    "{} {} {}",
                                                    record.name,
                                                    record.category,
                                                    record.tags.join(" ")
                                                )
                                                .to_lowercase()
                                                .contains(&query))
                                    })
                                    .cloned()
                                    .collect::<Vec<_>>();
                                ui.label(format!(
                                    "{} materials • starter collection first",
                                    records.len()
                                ));
                                let card_width =
                                    ((ui.available_width() - 30.0) / 3.0 - 14.0).max(100.0);
                                egui::ScrollArea::vertical()
                                    .id_salt("material_cards")
                                    .max_height((body_height - 84.0).max(96.0))
                                    .auto_shrink([false, false])
                                    .show_rows(ui, 184.0, records.len().div_ceil(3), |ui, rows| {
                                        for row in rows {
                                            ui.horizontal(|ui| {
                                                for record in records.iter().skip(row * 3).take(3) {
                                                    library.request_thumbnail(record);
                                                    if !self.textures.contains_key(&record.id) {
                                                        if let Some(bytes) =
                                                            library.thumbnails.get(&record.id)
                                                        {
                                                            if let Ok(image) =
                                                                image::load_from_memory(bytes)
                                                            {
                                                                let image = image
                                                                    .thumbnail(128, 128)
                                                                    .into_rgba8();
                                                                let color =
                                                        egui::ColorImage::from_rgba_unmultiplied(
                                                            [
                                                                image.width() as usize,
                                                                image.height() as usize,
                                                            ],
                                                            image.as_raw(),
                                                        );
                                                                self.textures.insert(
                                                        record.id.clone(),
                                                        ctx.load_texture(
                                                            &record.id,
                                                            color,
                                                            egui::TextureOptions::LINEAR,
                                                        ),
                                                    );
                                                            }
                                                        }
                                                    }
                                                    let fill = if self.selected.as_deref()
                                                        == Some(&record.id)
                                                    {
                                                        ui.visuals().selection.bg_fill
                                                    } else {
                                                        ui.visuals().panel_fill
                                                    };
                                                    egui::Frame::group(ui.style()).fill(fill).show(
                                                        ui,
                                                        |ui| {
                                                            // A frame inherits the row's horizontal
                                                            // layout unless the card starts its own column.
                                                            ui.vertical(|ui| {
                                                                ui.set_width(card_width);
                                                                ui.set_min_height(168.0);
                                                                if let Some(texture) =
                                                                    self.textures.get(&record.id)
                                                                {
                                                                    if ui
                                                                        .add(
                                                                            egui::Image::new(
                                                                                texture,
                                                                            )
                                                                            .fit_to_exact_size(
                                                                                egui::vec2(
                                                                                    card_width,
                                                                                    94.0,
                                                                                ),
                                                                            )
                                                                            .sense(
                                                                                egui::Sense::click(
                                                                                ),
                                                                            ),
                                                                        )
                                                                        .clicked()
                                                                    {
                                                                        chosen =
                                                                            Some(record.clone());
                                                                    }
                                                                } else {
                                                                    let failed = library
                                                                        .failures
                                                                        .contains_key(&format!(
                                                                            "thumb:{}",
                                                                            record.id
                                                                        ));
                                                                    let label = if failed {
                                                                        "Retry thumbnail"
                                                                    } else {
                                                                        "Loading…"
                                                                    };
                                                                    if ui
                                                                        .add_sized(
                                                                            [card_width, 94.0],
                                                                            egui::Button::new(
                                                                                label,
                                                                            ),
                                                                        )
                                                                        .clicked()
                                                                    {
                                                                        library.retry_thumbnail(
                                                                            &record.id,
                                                                        );
                                                                        chosen =
                                                                            Some(record.clone());
                                                                    }
                                                                }
                                                                if ui
                                                                    .add_sized(
                                                                        [card_width, 38.0],
                                                                        egui::Button::new(
                                                                            &record.name,
                                                                        )
                                                                        .small()
                                                                        .wrap(),
                                                                    )
                                                                    .on_hover_text(&record.name)
                                                                    .clicked()
                                                                {
                                                                    chosen = Some(record.clone());
                                                                }
                                                                ui.horizontal(|ui| {
                                                                    ui.small(&record.category);
                                                                    let favorite = library
                                                                        .favorites
                                                                        .contains(&record.id);
                                                                    if ui
                                                                        .small_button(if favorite {
                                                                            "★"
                                                                        } else {
                                                                            "☆"
                                                                        })
                                                                        .on_hover_text(
                                                                            "Toggle favorite",
                                                                        )
                                                                        .clicked()
                                                                    {
                                                                        library
                                                                            .favorite(&record.id);
                                                                    }
                                                                });
                                                            });
                                                        },
                                                    );
                                                }
                                            });
                                        }
                                    });
                                let ui = &mut columns[1];
                                egui::ScrollArea::vertical()
                        .id_salt("material_details")
                        .max_height(body_height)
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.heading(if self.finish.name.is_empty() {
                        "Choose a material"
                    } else {
                        &self.finish.name
                    });
                    if !self.finish.source.is_empty() {
                        ui.horizontal(|ui| {
                            ui.hyperlink_to(&self.finish.source, &self.finish.source_url);
                            ui.small(&self.finish.license);
                        });
                    }
                    self.preview
                        .show(ui, &ctx, &self.finish, &self.maps, archive);
                    ui.horizontal(|ui| {
                        ui.label("Texture quality");
                        if self.finish.source == "ambientCG" {
                            ui.label("Imported pack");
                        } else {
                            egui::ComboBox::from_id_salt("material_quality")
                                .selected_text(&self.quality)
                                .show_ui(ui, |ui| {
                                    for quality in ["1k", "2k", "4k"] {
                                        if ui
                                            .selectable_value(
                                                &mut self.quality,
                                                quality.into(),
                                                quality.to_uppercase(),
                                            )
                                            .changed()
                                        {
                                            if let Some(record) = library
                                                .records
                                                .iter()
                                                .find(|r| Some(&r.id) == self.selected.as_ref())
                                                .cloned()
                                            {
                                                library.request(&record, quality);
                                                self.finish.quality = quality.into();
                                                self.maps.clear();
                                            }
                                        }
                                    }
                                });
                            ui.small("4K on demand");
                        }
                    });
                    if let Some(id) = &self.selected {
                        let quality = if id.starts_with("ambient-") {
                            "import"
                        } else {
                            &self.quality
                        };
                        let key = format!("{id}:{quality}");
                        if let Some(cached) = library.ready.get(&key) {
                            if self.maps.is_empty() {
                                self.maps = cached.content_maps();
                                changed_controls = true;
                            }
                            let missing = ["normal", "roughness"]
                                .iter()
                                .filter(|map| !cached.maps.contains_key(**map))
                                .copied()
                                .collect::<Vec<_>>();
                            if !missing.is_empty() {
                                ui.small(format!(
                                    "Missing {}: using flat normal / scalar roughness",
                                    missing.join(", ")
                                ));
                            }
                        } else if let Some(error) = library.failures.get(&key) {
                            ui.colored_label(ui.visuals().error_fg_color, error);
                            if ui.button("Retry download").clicked() {
                                if let Some(record) =
                                    library.records.iter().find(|r| r.id == *id).cloned()
                                {
                                    library.request(&record, quality);
                                }
                            }
                        } else {
                            ui.spinner();
                            ui.label("Loading PBR maps…");
                        }
                    }
                    ui.horizontal(|ui| {
                        ui.label("Pattern width / height");
                        for size in &mut self.finish.size_cm {
                            changed_controls |= ui
                                .add(
                                    egui::DragValue::new(size)
                                        .speed(1.0)
                                        .range(0.1..=100000.0)
                                        .suffix(" cm"),
                                )
                                .changed();
                        }
                    });
                    ui.horizontal(|ui| {
                        ui.label("Rotation");
                        changed_controls |= ui
                            .add(
                                egui::DragValue::new(&mut self.finish.rotation_degrees)
                                    .speed(1.0)
                                    .suffix("°"),
                            )
                            .changed();
                        ui.label("Offset");
                        for offset in &mut self.finish.offset_cm {
                            changed_controls |= ui
                                .add(egui::DragValue::new(offset).speed(1.0).suffix(" cm"))
                                .changed();
                        }
                    });
                    ui.horizontal(|ui| {
                        ui.label("Color tint");
                        changed_controls |=
                            ui.color_edit_button_rgb(&mut self.finish.tint).changed();
                    });
                    changed_controls |= ui
                        .add(
                            egui::Slider::new(&mut self.finish.glossiness, 0.0..=1.0)
                                .text("Glossiness"),
                        )
                        .changed();
                    changed_controls |= ui
                        .add(
                            egui::Slider::new(&mut self.finish.relief, 0.0..=3.0)
                                .text("Fine surface detail"),
                        )
                        .changed();
                    let has_height = self.maps.contains_key("height");
                    let joints_enabled = self.finish.tile_joints.is_some_and(TileJoints::enabled);
                    changed_controls |= ui.add_enabled(has_height && !joints_enabled,
                        egui::Slider::new(&mut self.finish.mesh_depth_cm, 0.0..=10.0)
                            .text("Mesh depth").suffix(" cm")
                    ).changed();
                    if has_height {
                        ui.small("Mesh depth raises real geometry on walls, floors and ceilings. Fine detail adjusts normal shading.");
                        ui.small("Furniture uses normal detail and parallax; its mesh is unchanged.");
                    } else {
                        ui.small("This material has no height map. Mesh depth requires a height map; normal detail still works.");
                    }
                    let has_floor = self.picker.as_ref().is_some_and(|p| p.owner == PickerOwner::Room)
                        || self.targets.iter().any(|t| t.surface == Surface::Floor);
                    changed_controls |= floor_joint_controls(ui, &mut self.finish, has_floor);
                    if self.finish.dimensions_cm.is_none() {
                        ui.small(
                            "Source size unknown. Set the real-world pattern width and height.",
                        );
                    }
                    if ui.button("Reset adjustments").clicked() {
                        self.finish.size_cm = self.finish.dimensions_cm.unwrap_or([100.0; 2]);
                        self.finish.rotation_degrees = 0.0;
                        self.finish.offset_cm = [0.0; 2];
                        self.finish.tint = [1.0; 3];
                        self.finish.glossiness = 0.5;
                        self.finish.relief = 1.0;
                        self.finish.tile_joints = None;
                        self.finish.mesh_depth_cm = match self.finish.category.as_str() {
                            "Brick" => 1.5, "Stone" => 2.0, "Wood" | "Tile" => 0.2, _ => 0.1,
                        };
                        changed_controls = true;
                    }
                    ui.separator();
                    if let Some(label) = &picker_label {
                        ui.label(format!("Applies to: {label}"));
                        ui.small("OK returns this material to the property dialog.");
                    } else {
                    ui.label("Selected surfaces in the plan or 3D view");
                    if available.is_empty() {
                        ui.label("Select walls, rooms or furniture in the house.");
                    }
                    egui::ScrollArea::vertical()
                        .id_salt("material_targets")
                        .max_height(105.0)
                        .show(ui, |ui| {
                            for target in &available {
                                let mut selected = self.targets.contains(target);
                                if ui
                                    .checkbox(
                                        &mut selected,
                                        format!("{} • {}", target.surface.label(), target.id),
                                    )
                                    .changed()
                                {
                                    if selected {
                                        self.targets.insert(target.clone());
                                    } else {
                                        self.targets.remove(target);
                                    }
                                    changed_controls = true;
                                }
                            }
                        });
                    }
                    ui.small("Unreal uses Lumen bounced light, reflections and shadows.");
                    ui.small("The fallback has simpler lighting and no parallax.");
                        });
                            });
                        },
                    );
                    ui.separator();
                    if picker_label.is_some() {
                        ui.horizontal_wrapped(|ui| {
                            pick_ok = ui
                                .add_enabled(
                                    !self.maps.is_empty() && self.maps.contains_key("base"),
                                    egui::Button::new("OK"),
                                )
                                .clicked();
                            pick_cancel = ui.button("Cancel").clicked();
                        });
                        ui.small("Choose a material, adjust it, then press OK.");
                    } else {
                    ui.horizontal_wrapped(|ui| {
                        if ui.button("Edit applied finish").clicked() {
                            edit_existing = true;
                        }
                        request_preview |= ui
                            .add_enabled(
                                !self.maps.is_empty() && !self.targets.is_empty(),
                                egui::Button::new("Preview on selection"),
                            )
                            .clicked();
                        apply = ui
                            .add_enabled(self.live, egui::Button::new("Apply"))
                            .clicked();
                        cancel = ui
                            .add_enabled(self.live, egui::Button::new("Cancel"))
                            .clicked();
                    });
                    ui.small(if self.live {
                        "Previewing on the house. Apply keeps this finish; Cancel restores it."
                    } else {
                        "Select surfaces in the house, then preview. Apply creates one undo step."
                    });
                    }
                    if let Some(error) = &self.error {
                        ui.colored_label(ui.visuals().error_fg_color, error);
                    }
                }
                // Claim the available native-window area so the shared host
                // preserves user resizing instead of fitting to scroll contents.
                ui.advance_cursor_after_rect(full);
            });
        if import {
            if let Some(path) = dialog_theme::owned_file_dialog()
                .set_title("Import ambientCG 1K / 2K / 4K material pack")
                .add_filter("Material ZIP", &["zip"])
                .pick_file()
            {
                self.library.as_mut().unwrap().import(path);
            }
        }
        if let Some(r) = chosen {
            outcome.changed |= self.cancel(home);
            self.finish = r.finish(if r.source == "ambientCG" {
                "import"
            } else {
                &self.quality
            });
            self.maps.clear();
            self.selected = Some(r.id.clone());
            let library = self.library.as_mut().unwrap();
            if r.source != "ambientCG" {
                library.request(&r, &self.quality);
            }
            if let Some(c) = library.ready.values().find(|c| {
                c.record.id == r.id && (c.quality == self.quality || r.source == "ambientCG")
            }) {
                self.maps = c.content_maps();
            }
            self.preview.invalidate();
        }
        if edit_existing {
            outcome.changed |= self.cancel(home);
            if let Some(t) = self.targets.iter().next() {
                let value = match t.surface {
                    Surface::WallLeft | Surface::WallRight => home
                        .walls
                        .iter()
                        .find(|w| w.id == t.id)
                        .and_then(|w| finishes::read(w, t.surface)),
                    Surface::Floor | Surface::Ceiling => home
                        .rooms
                        .iter()
                        .find(|r| r.id == t.id)
                        .and_then(|r| finishes::read(r, t.surface)),
                    Surface::Furniture => finishes::furniture_mut(&mut home.furniture, &t.id)
                        .and_then(|p| finishes::read(p, t.surface)),
                };
                if let Some((finish, maps)) = value {
                    self.selected = None;
                    self.finish = finish;
                    self.maps = maps;
                    self.preview.invalidate();
                }
            }
        }
        if changed_controls && self.live && self.targets.is_empty() {
            outcome.changed |= self.cancel(home);
        }
        if (request_preview || (changed_controls && self.live))
            && !self.maps.is_empty()
            && !self.targets.is_empty()
        {
            let targets = self.targets.iter().cloned().collect();
            match self.preview_on(home, targets, &self.finish.clone(), &self.maps.clone()) {
                Ok(()) => {
                    outcome.changed = true;
                    self.error = None;
                }
                Err(e) => self.error = Some(e),
            }
        }
        if changed_controls {
            self.preview.invalidate();
        }
        if apply {
            outcome.committed = self.commit(home, history);
        }
        if cancel || !open {
            outcome.changed |= self.cancel(home);
        }
        self.open = open;
        if self.picker.is_some() {
            if pick_ok && !self.maps.is_empty() {
                match self.finish.validate() {
                    Ok(()) => {
                        let choice = Some((self.finish.clone(), self.maps.clone()));
                        self.finish_picker(choice);
                    }
                    Err(e) => {
                        self.error = Some(e);
                        self.open = true;
                    }
                }
            } else if pick_cancel || !open {
                self.finish_picker(None);
            }
        }
        outcome
    }
}
