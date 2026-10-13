//! Manual visual QA harness for the Modify Furniture dialog.

use eframe::egui;
use sh3d_app::home_furniture_dialog::{
    HomeFurnitureDialogAction, HomeFurnitureDialogState, MaterialPreviewTriangle,
    MaterialsPreviewModel,
};
use sh3d_app::plan_dialog_localization::PlanDialogLocalization;
use sh3d_catalog::PreferenceLengthUnit;
use sh3d_core::{ContentProperty, Home, HomeMaterial, HomePieceOfFurniture, HomeTexture, Level};

struct PreviewApp {
    home: Home,
    dialog: Option<HomeFurnitureDialogState>,
    strings: PlanDialogLocalization,
    status: String,
    history: sh3d_undo::ContextUndoHistory<Home>,
}

impl PreviewApp {
    fn new(fixture: &str) -> Self {
        let texture = HomeTexture {
            catalog_id: Some("qa-oak".into()),
            name: "Floor - Old wooden floor".into(),
            creator: None,
            image: ContentProperty("qa/oak.png".into()),
            width: 100.0,
            height: 100.0,
            x_offset: 0.0,
            y_offset: 0.0,
            angle: 0.0,
            scale: 1.0,
            fitting_area: false,
            left_to_right_oriented: true,
        };
        let mut kitchen =
            HomePieceOfFurniture::new("dark-kitchen", "Dark kitchen", 330.0, 250.0, 93.6);
        kitchen.x = 655.1;
        kitchen.y = 502.4;
        kitchen.angle = 90_f32.to_radians();
        kitchen.model_mirrored = true;
        kitchen.currency = Some("USD".into());
        kitchen.value_added_tax_percentage = Some("0.2".into());
        kitchen.materials = ["Base", "Ceramic", "Glass", "Metal", "Stovetop"]
            .into_iter()
            .map(|name| HomeMaterial {
                name: name.into(),
                key: Some(name.to_lowercase()),
                color: None,
                texture: None,
                shininess: Some(0.5),
            })
            .collect();
        kitchen.level_id = Some("ground".into());
        let model_fixture = match Some(fixture) {
            Some("--window") => Some((
                "Double window",
                "doubleWindow126x163.obj",
                132.0,
                31.3,
                174.0,
            )),
            Some("--door") => Some(("Door", "door.obj", 90.0, 14.0, 210.0)),
            _ => None,
        };
        if let Some((name, file, width, depth, height)) = model_fixture {
            kitchen.name = name.into();
            kitchen.width = width;
            kitchen.depth = depth;
            kitchen.height = height;
            kitchen.horizontally_rotatable = false;
            kitchen.door_or_window = true;
            kitchen.kind = sh3d_core::FurnitureKind::DoorOrWindow(Default::default());
            kitchen.model = Some(ContentProperty(std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../../sweethome3d-code-r9047-trunk/SweetHome3D/src/com/eteks/sweethome3d/io/resources")
                .join(file).to_string_lossy().into_owned()));
        }

        let mut texture_source =
            HomePieceOfFurniture::new("texture-source", "Texture source", 100.0, 100.0, 10.0);
        texture_source.texture = Some(texture);
        let mut home = Home::default();
        home.levels.push(Level {
            id: "ground".into(),
            properties: Default::default(),
            name: "Ground floor".into(),
            elevation: 0.0,
            floor_thickness: 20.0,
            height: 250.0,
            elevation_index: 0,
            background_image: None,
            visible: true,
            viewable: true,
        });
        home.furniture = vec![kitchen, texture_source];
        home.set_selected_items(vec!["dark-kitchen".into()]);
        let mut dialog = HomeFurnitureDialogState::from_home(&home);
        if let Some(dialog) = dialog.as_mut() {
            if model_fixture.is_some() {
                let models = sh3d_scene::project_furniture_models(
                    &home,
                    &sh3d_scene::Sh3dArchiveModelResolver::external(),
                    &Default::default(),
                );
                if let Some(asset) = models.assets.first() {
                    dialog.deformation_model =
                        sh3d_app::door_window_deformation::DeformationDialogState::from_model(
                            asset,
                            &[],
                        );
                }
            }
            // Load the real built-in `DefaultTexturesCatalog`, so this harness
            // shows the same 26 textures (and images) the app does.
            let catalog_root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../../sweethome3d-code-r9047-trunk/SweetHome3D/src");
            if let Ok(catalog) = sh3d_catalog::load_builtin_textures_catalog(
                &catalog_root,
                &sh3d_catalog::CatalogLocale::en_us(),
            ) {
                for entry in catalog.textures {
                    let path = entry
                        .image
                        .source_path
                        .map(|path| path.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    dialog.available_textures.push(HomeTexture {
                        catalog_id: entry.id,
                        name: entry.name,
                        creator: entry.creator,
                        image: ContentProperty(path),
                        width: entry.width,
                        height: entry.height,
                        x_offset: 0.0,
                        y_offset: 0.0,
                        angle: 0.0,
                        scale: 1.0,
                        fitting_area: false,
                        left_to_right_oriented: true,
                    });
                }
            }
            dialog.set_model_material_names(&[
                "Base".into(),
                "Ceramic".into(),
                "Glass".into(),
                "Metal".into(),
                "Stovetop".into(),
            ]);
            dialog.materials_preview = kitchen_preview_model();
            match Some(fixture) {
                Some("--color") => dialog.open_color_dialog(),
                Some("--texture") => dialog.open_texture_dialog(),
                Some("--materials") => {
                    dialog.open_materials_dialog();
                }
                _ => {}
            }
        }
        // The reported defect only shows up with a non-centimeter preference
        // unit, so this harness renders the dialog in meters.
        let source_root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../sweethome3d-code-r9047-trunk/SweetHome3D/src");
        let strings = PlanDialogLocalization::load(
            &source_root,
            "en",
            PreferenceLengthUnit::Meter,
            std::env::consts::OS,
            sh3d_i18n::LabelPlatform::Other,
        )
        .expect("english plan dialog resources");
        Self {
            home,
            dialog,
            strings,
            status: "Use this window to verify the complete dialog flow.".into(),
            history: Default::default(),
        }
    }
}

impl eframe::App for PreviewApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        egui::CentralPanel::default().show(ui, |ui| {
            ui.heading("Modify Furniture visual QA");
            ui.label(&self.status);
            ui.horizontal(|ui| {
                for (label, fixture) in [
                    ("Furniture", "--furniture"),
                    ("Door", "--door"),
                    ("Window", "--window"),
                ] {
                    if ui.button(label).clicked() {
                        *self = Self::new(fixture);
                    }
                }
            });
            if self.dialog.is_none() && ui.button("Reopen dialog").clicked() {
                self.dialog = HomeFurnitureDialogState::from_home(&self.home);
            }
        });
        if let Some(mut dialog) = self.dialog.take() {
            match dialog.show(&ctx, &self.home, &self.strings) {
                HomeFurnitureDialogAction::Ok => match dialog.build_modification() {
                    Ok(edit) => {
                        match sh3d_command::HomeFurnitureEditController::modify_selected(
                            &mut self.home,
                            &mut self.history,
                            &edit,
                        ) {
                            Ok(_) => {
                                self.status = format!(
                                    "Saved: {} — {:.3} × {:.3} × {:.3} m",
                                    self.home.furniture[0].name,
                                    self.home.furniture[0].width / 100.0,
                                    self.home.furniture[0].depth / 100.0,
                                    self.home.furniture[0].height / 100.0
                                )
                            }
                            Err(error) => {
                                self.status = error.to_string();
                                self.dialog = Some(dialog);
                            }
                        }
                    }
                    Err(error) => {
                        self.status = error;
                        self.dialog = Some(dialog);
                    }
                },
                HomeFurnitureDialogAction::Cancel => self.status = "Dialog canceled".into(),
                HomeFurnitureDialogAction::Apply => {
                    self.status = "Apply requested".into();
                    self.dialog = Some(dialog);
                }
                HomeFurnitureDialogAction::None => self.dialog = Some(dialog),
            }
        }
    }
}

/// A stand-in kitchen mesh, so the materials editor preview can be checked
/// without loading a real `.sh3d` model.
fn kitchen_preview_model() -> MaterialsPreviewModel {
    let mut triangles = Vec::new();
    let mut push_box = |slot: usize, minimum: [f32; 3], maximum: [f32; 3]| {
        let corner = |index: usize| {
            [
                if index & 1 == 0 {
                    minimum[0]
                } else {
                    maximum[0]
                },
                if index & 2 == 0 {
                    minimum[1]
                } else {
                    maximum[1]
                },
                if index & 4 == 0 {
                    minimum[2]
                } else {
                    maximum[2]
                },
            ]
        };
        for face in [
            [0, 2, 3, 1],
            [4, 5, 7, 6],
            [0, 1, 5, 4],
            [2, 6, 7, 3],
            [0, 4, 6, 2],
            [1, 3, 7, 5],
        ] {
            for indices in [[face[0], face[1], face[2]], [face[0], face[2], face[3]]] {
                triangles.push(MaterialPreviewTriangle {
                    positions: [corner(indices[0]), corner(indices[1]), corner(indices[2])],
                    normals: None,
                    texture_coordinates: Some([[0.0, 0.0], [1.0, 0.0], [1.0, 1.0]]),
                    material_slot: slot,
                });
            }
        }
    };
    push_box(0, [-1.0, 0.0, -0.3], [1.0, 0.9, 0.3]);
    push_box(1, [-1.05, 0.9, -0.35], [1.05, 0.96, 0.35]);
    push_box(2, [-0.9, 1.4, -0.1], [0.2, 2.2, 0.3]);
    push_box(3, [0.3, 1.4, -0.1], [0.9, 2.2, 0.3]);
    push_box(4, [-0.5, 0.96, -0.2], [0.1, 1.0, 0.2]);
    MaterialsPreviewModel {
        triangles,
        default_colors: vec![0x4a_2f_2f, 0x2b_2b_2b, 0x6f_7b_88, 0xa0_a0_a0, 0x0d_0d_0d],
        default_ambient: vec![[0.2; 3]; 5],
        default_specular: vec![[0.0; 3]; 5],
        default_shininess: vec![0.0; 5],
        default_textures: vec![None; 5],
    }
}

fn main() -> eframe::Result<()> {
    eframe::run_native(
        "Modify Furniture visual QA",
        eframe::NativeOptions::default(),
        Box::new(|creation| {
            egui_extras::install_image_loaders(&creation.egui_ctx);
            if let Ok(bytes) = std::fs::read(r"C:\Windows\Fonts\tahoma.ttf") {
                let mut fonts = egui::FontDefinitions::default();
                fonts.font_data.insert(
                    "windows-tahoma".into(),
                    std::sync::Arc::new(egui::FontData::from_owned(bytes)),
                );
                fonts
                    .families
                    .entry(egui::FontFamily::Proportional)
                    .or_default()
                    .insert(0, "windows-tahoma".into());
                creation.egui_ctx.set_fonts(fonts);
            }
            Ok(Box::new(PreviewApp::new("--window")))
        }),
    )
}
