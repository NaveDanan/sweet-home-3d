//! Desktop adapter for the renderer-neutral PDF backend.

use std::{borrow::Cow, collections::BTreeMap, path::Path};

use sh3d_catalog::PreferenceLengthUnit;
use sh3d_core::{Home, ObjectId};
use sh3d_export::{
    CsvLengthFormat, PdfError, PdfOptions, PdfPlanLevel, PdfRasterPage, PdfReport,
    export_home_pdf_plan_levels_pages, write_home_pdf,
};
use sh3d_render::{
    CompassDisplay, LengthUnitSystem, ModelRect, PlanDisplayList, PlanDisplayOptions,
    PlanMeasurementFormat, PlanViewport, ResolvedPlanAssets, ResolvedPlanBackgroundImage,
};

pub(crate) struct PdfClockText<'a> {
    pub(crate) date: &'a str,
    pub(crate) time: &'a str,
}

pub(crate) struct PdfPlanResources<'a> {
    /// Background image of each printed level, keyed like [`printed_plan_levels`].
    pub(crate) backgrounds: BTreeMap<Option<ObjectId>, ResolvedPlanBackgroundImage>,
    /// Furniture plan icons and room floor textures, shared by every level.
    pub(crate) assets: Option<&'a ResolvedPlanAssets>,
    pub(crate) preferences: Option<&'a sh3d_catalog::SweetHomePreferenceState>,
}

/// One printed level and its own plan, like Java's `PlanComponent.print`
/// painting each of `HomePrint.getPrintedLevels()` with that level's content.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PdfPlanLevelDisplay {
    pub(crate) level_id: Option<ObjectId>,
    pub(crate) display: PlanDisplayList,
}

/// Levels whose plan is printed: the page setup choice when it names viewable
/// levels, otherwise the selected level (or the level-less home).
pub(crate) fn printed_plan_levels(home: &Home) -> Vec<Option<ObjectId>> {
    let chosen = home
        .print
        .as_ref()
        .and_then(|print| print.printed_level_ids.as_ref())
        .map(|ids| {
            ids.iter()
                .filter(|id| {
                    home.levels
                        .iter()
                        .any(|level| &level.id == *id && level.viewable)
                })
                .cloned()
                .map(Some)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    if chosen.is_empty() {
        vec![home.selected_level_id.clone()]
    } else {
        chosen
    }
}

/// The home as the plan shows it when `level_id` is the selected level.
pub(crate) fn home_at_printed_level<'a>(
    home: &'a Home,
    level_id: &Option<ObjectId>,
) -> Cow<'a, Home> {
    if &home.selected_level_id == level_id {
        Cow::Borrowed(home)
    } else {
        let mut level_home = home.clone();
        level_home.selected_level_id = level_id.clone();
        Cow::Owned(level_home)
    }
}

/// The home's length unit as printed: plan dimensions/areas and furniture
/// table lengths follow the same preference as the desktop views.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PdfUnits {
    pub(crate) plan: LengthUnitSystem,
    pub(crate) furniture_lengths: CsvLengthFormat,
}

impl PdfUnits {
    pub(crate) const fn measurement_format(self) -> PlanMeasurementFormat {
        match self.furniture_lengths {
            CsvLengthFormat::Millimeters => PlanMeasurementFormat::Millimeters,
            CsvLengthFormat::Centimeters => PlanMeasurementFormat::Centimeters,
            CsvLengthFormat::Meters => PlanMeasurementFormat::Meters,
            CsvLengthFormat::FeetAndInches => PlanMeasurementFormat::FeetAndInches,
            CsvLengthFormat::InchFractions => PlanMeasurementFormat::InchFractions,
            CsvLengthFormat::DecimalInches => PlanMeasurementFormat::DecimalInches,
            CsvLengthFormat::DecimalFeet => PlanMeasurementFormat::DecimalFeet,
        }
    }

    pub(crate) const fn for_preference(unit: PreferenceLengthUnit) -> Self {
        let (plan, furniture_lengths) = match unit {
            PreferenceLengthUnit::Millimeter => {
                (LengthUnitSystem::Metric, CsvLengthFormat::Millimeters)
            }
            PreferenceLengthUnit::Centimeter => {
                (LengthUnitSystem::Metric, CsvLengthFormat::Centimeters)
            }
            PreferenceLengthUnit::Meter => (LengthUnitSystem::Metric, CsvLengthFormat::Meters),
            PreferenceLengthUnit::Inch => {
                (LengthUnitSystem::Imperial, CsvLengthFormat::FeetAndInches)
            }
            PreferenceLengthUnit::InchFraction => {
                (LengthUnitSystem::Imperial, CsvLengthFormat::InchFractions)
            }
            PreferenceLengthUnit::InchDecimals => {
                (LengthUnitSystem::Imperial, CsvLengthFormat::DecimalInches)
            }
            PreferenceLengthUnit::FootDecimals => {
                (LengthUnitSystem::Imperial, CsvLengthFormat::DecimalFeet)
            }
        };
        Self {
            plan,
            furniture_lengths,
        }
    }
}

pub(crate) fn suggested_pdf_name(home: &Home, source_path: Option<&Path>) -> String {
    let source_name = source_path
        .and_then(Path::file_name)
        .or_else(|| home.name.as_deref().map(std::ffi::OsStr::new));
    let stem = source_name
        .and_then(|name| Path::new(name).file_stem())
        .and_then(|name| name.to_str())
        .filter(|name| !name.is_empty())
        .unwrap_or("Untitled");
    format!("{stem}.pdf")
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn export_pdf_to_path(
    path: &Path,
    home: &Home,
    source_path: Option<&Path>,
    bounds: ModelRect,
    resources: PdfPlanResources<'_>,
    view_3d: Option<&PdfRasterPage>,
    clock: PdfClockText<'_>,
    units: PdfUnits,
) -> Result<PdfReport, PdfError> {
    validate_pdf_destination(path, source_path)?;
    let levels = build_pdf_plan_levels(home, bounds, &resources, units);
    let report = build_pdf_report(
        home,
        source_path,
        &levels,
        bounds,
        view_3d,
        clock,
        path.file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| suggested_pdf_name(home, source_path)),
        units,
    )?;
    write_home_pdf(path, &report)?;
    Ok(report)
}

/// Builds the plan of every printed level with its own walls, rooms,
/// furniture and background, sharing the resolved icons and floor textures.
pub(crate) fn build_pdf_plan_levels(
    home: &Home,
    bounds: ModelRect,
    resources: &PdfPlanResources<'_>,
    units: PdfUnits,
) -> Vec<PdfPlanLevelDisplay> {
    printed_plan_levels(home)
        .into_iter()
        .map(|level_id| {
            let display = build_pdf_plan_display(
                &home_at_printed_level(home, &level_id),
                bounds,
                resources.backgrounds.get(&level_id).cloned(),
                resources.assets,
                units,
                resources.preferences,
            );
            PdfPlanLevelDisplay { level_id, display }
        })
        .collect()
}

pub(crate) fn build_pdf_plan_display(
    home: &Home,
    bounds: ModelRect,
    background: Option<ResolvedPlanBackgroundImage>,
    assets: Option<&ResolvedPlanAssets>,
    units: PdfUnits,
    preferences: Option<&sh3d_catalog::SweetHomePreferenceState>,
) -> PlanDisplayList {
    PlanDisplayList::from_home_with_background_and_assets(
        home,
        PlanViewport::new(bounds, 1.0),
        &PlanDisplayOptions {
            grid_visible: false,
            length_unit: units.plan,
            measurement_format: Some(units.measurement_format()),
            default_font_name: preferences.and_then(|state| state.default_font_name.clone()),
            room_floor_colored_or_textured: preferences
                .is_none_or(|state| state.room_floor_colored_or_textured),
            compass: CompassDisplay::from(&home.compass),
            ..PlanDisplayOptions::default()
        },
        background,
        assets,
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn build_pdf_report(
    home: &Home,
    source_path: Option<&Path>,
    levels: &[PdfPlanLevelDisplay],
    bounds: ModelRect,
    view_3d: Option<&PdfRasterPage>,
    clock: PdfClockText<'_>,
    title: String,
    units: PdfUnits,
) -> Result<PdfReport, PdfError> {
    build_pdf_report_pages(
        home,
        source_path,
        levels,
        bounds,
        view_3d,
        clock,
        title,
        None,
        units,
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn build_pdf_report_pages(
    home: &Home,
    source_path: Option<&Path>,
    levels: &[PdfPlanLevelDisplay],
    bounds: ModelRect,
    view_3d: Option<&PdfRasterPage>,
    clock: PdfClockText<'_>,
    title: String,
    selected_pages: Option<&[usize]>,
    units: PdfUnits,
) -> Result<PdfReport, PdfError> {
    let home_file_name = source_path
        .and_then(Path::file_name)
        .map(|name| name.to_string_lossy().into_owned())
        .or_else(|| home.name.clone())
        .unwrap_or_default();
    let home_presentation_name = Path::new(&home_file_name)
        .file_stem()
        .map(|name| name.to_string_lossy().into_owned())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "Untitled".to_owned());
    let options = PdfOptions {
        title,
        author: std::env::var("USERNAME")
            .or_else(|_| std::env::var("USER"))
            .unwrap_or_default(),
        creator: "Sweet Home 3D Rust".to_owned(),
        home_presentation_name,
        home_file_name,
        date_text: clock.date.to_owned(),
        time_text: clock.time.to_owned(),
        furniture_length_format: units.furniture_lengths,
        ..PdfOptions::default()
    };
    let plan_levels = levels
        .iter()
        .map(|level| PdfPlanLevel {
            level_id: level.level_id.as_ref(),
            display: &level.display,
            bounds_cm: bounds,
        })
        .collect::<Vec<_>>();
    export_home_pdf_plan_levels_pages(home, &plan_levels, view_3d, &options, selected_pages)
}

fn validate_pdf_destination(path: &Path, source_path: Option<&Path>) -> Result<(), PdfError> {
    let pdf_extension = path
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("pdf"));
    if !pdf_extension {
        return Err(PdfError::Io(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "PDF destination must use the .pdf extension",
        )));
    }
    if let Some(source) = source_path {
        let same_path = match (std::fs::canonicalize(path), std::fs::canonicalize(source)) {
            (Ok(path), Ok(source)) => path == source,
            _ => path == source,
        };
        if same_path {
            return Err(PdfError::Io(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "PDF destination must differ from the source home",
            )));
        }
    }
    Ok(())
}

/// Flattens a straight-alpha viewport over white, matching Java's opaque
/// printable page before handing it to the RGB-only PDF image object.
pub(crate) fn rgba8_to_pdf_raster(
    width: u32,
    height: u32,
    rgba: &[u8],
) -> Result<PdfRasterPage, PdfError> {
    let expected = usize::try_from(width)
        .ok()
        .and_then(|width| {
            usize::try_from(height)
                .ok()
                .and_then(|height| width.checked_mul(height))
        })
        .and_then(|pixels| pixels.checked_mul(4));
    if expected != Some(rgba.len()) {
        return Err(PdfError::InvalidRaster);
    }
    let mut rgb = Vec::with_capacity(rgba.len() / 4 * 3);
    for pixel in rgba.chunks_exact(4) {
        let alpha = u32::from(pixel[3]);
        for channel in &pixel[..3] {
            let flattened = (u32::from(*channel) * alpha + 255 * (255 - alpha) + 127) / 255;
            rgb.push(flattened as u8);
        }
    }
    PdfRasterPage::new(width, height, rgb)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sh3d_core::{HomePrint, PaperOrientation};
    use sh3d_io::read_home;
    use std::{fs::File, path::PathBuf};

    fn source_root() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..")
    }

    fn test_print() -> HomePrint {
        HomePrint {
            paper_orientation: PaperOrientation::Portrait,
            paper_width: 612.0,
            paper_height: 792.0,
            paper_top_margin: 36.0,
            paper_left_margin: 36.0,
            paper_bottom_margin: 36.0,
            paper_right_margin: 36.0,
            furniture_printed: false,
            plan_printed: true,
            printed_level_ids: None,
            view_3d_printed: true,
            plan_scale: None,
            header_format: Some("$name — $file".into()),
            footer_format: Some("$date $time — $pageNumber/$pageCount".into()),
        }
    }

    #[test]
    fn suggested_name_and_rgba_flattening_are_bounded_and_source_shaped() {
        let home = Home::default();
        assert_eq!(
            suggested_pdf_name(&home, Some(Path::new("C:/homes/House.sh3d"))),
            "House.pdf"
        );
        assert_eq!(suggested_pdf_name(&home, None), "Untitled.pdf");
        let raster = rgba8_to_pdf_raster(2, 1, &[255, 0, 0, 255, 0, 0, 0, 0]).unwrap();
        assert_eq!(raster.rgb8, [255, 0, 0, 255, 255, 255]);
        assert!(matches!(
            rgba8_to_pdf_raster(2, 2, &[0; 3]),
            Err(PdfError::InvalidRaster)
        ));
        let temporary = tempfile::tempdir().unwrap();
        let source = temporary.path().join("House.sh3d");
        std::fs::write(&source, b"fixture").unwrap();
        assert!(validate_pdf_destination(&source, Some(&source)).is_err());
        assert!(validate_pdf_destination(&temporary.path().join("House.sh3d"), None).is_err());
    }

    #[test]
    fn pdf_and_print_plan_display_remain_grid_free() {
        let bounds = ModelRect::new(glam::Vec2::splat(-250.0), glam::Vec2::splat(750.0));
        let display = build_pdf_plan_display(
            &Home::default(),
            bounds,
            None,
            None,
            PdfUnits::for_preference(PreferenceLengthUnit::Centimeter),
            None,
        );
        assert!(display.primitives().iter().all(|primitive| {
            primitive.style.role != sh3d_render::StyleRole::GridMinor
                && primitive.style.role != sh3d_render::StyleRole::GridMajor
        }));
    }

    #[test]
    fn pdf_units_follow_the_home_length_preference() {
        assert_eq!(
            PdfUnits::for_preference(PreferenceLengthUnit::Meter),
            PdfUnits {
                plan: LengthUnitSystem::Metric,
                furniture_lengths: CsvLengthFormat::Meters,
            }
        );
        assert_eq!(
            PdfUnits::for_preference(PreferenceLengthUnit::Inch),
            PdfUnits {
                plan: LengthUnitSystem::Imperial,
                furniture_lengths: CsvLengthFormat::FeetAndInches,
            }
        );
        let mut home = Home::default();
        home.rooms
            .push(rectangular_room("room", None, 400.0, 300.0));
        let texts = |unit| {
            plan_texts(&build_pdf_plan_display(
                &home,
                ModelRect::new(glam::Vec2::splat(-100.0), glam::Vec2::splat(500.0)),
                None,
                None,
                PdfUnits::for_preference(unit),
                None,
            ))
        };
        assert!(texts(PreferenceLengthUnit::Centimeter).contains(&"12 m²".to_owned()));
        assert!(texts(PreferenceLengthUnit::Inch).contains(&"129 sq ft".to_owned()));
    }

    fn rectangular_room(
        id: &str,
        level_id: Option<&str>,
        width: f32,
        depth: f32,
    ) -> sh3d_core::Room {
        sh3d_core::Room {
            id: id.into(),
            properties: Default::default(),
            points: vec![
                glam::Vec2::new(0.0, 0.0),
                glam::Vec2::new(width, 0.0),
                glam::Vec2::new(width, depth),
                glam::Vec2::new(0.0, depth),
            ],
            name: None,
            name_x_offset: 0.0,
            name_y_offset: 0.0,
            name_style: None,
            name_angle: 0.0,
            area_visible: true,
            area_x_offset: 0.0,
            area_y_offset: 0.0,
            area_style: None,
            area_angle: 0.0,
            floor_visible: true,
            floor_color: None,
            floor_texture: None,
            floor_shininess: 0.0,
            ceiling_visible: true,
            ceiling_color: None,
            ceiling_texture: None,
            ceiling_shininess: 0.0,
            ceiling_flat: true,
            level_id: level_id.map(Into::into),
        }
    }

    fn plan_texts(display: &PlanDisplayList) -> Vec<String> {
        display
            .primitives()
            .iter()
            .filter_map(|primitive| match &primitive.geometry {
                sh3d_render::PrimitiveGeometry::Text { value, .. } => Some(value.clone()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn every_printed_level_prints_its_own_floor_plan() {
        let mut home = Home::default();
        for (index, id) in ["ground", "first"].into_iter().enumerate() {
            home.levels.push(sh3d_core::Level {
                id: id.into(),
                properties: Default::default(),
                name: id.to_owned(),
                elevation: index as f32 * 260.0,
                floor_thickness: 12.0,
                height: 250.0,
                elevation_index: 0,
                background_image: None,
                visible: true,
                viewable: true,
            });
        }
        home.selected_level_id = Some("ground".into());
        home.rooms
            .push(rectangular_room("kitchen", Some("ground"), 400.0, 300.0));
        home.rooms
            .push(rectangular_room("bedroom", Some("first"), 500.0, 400.0));
        let mut print = test_print();
        print.view_3d_printed = false;
        print.printed_level_ids = Some(vec!["ground".into(), "first".into()]);
        home.print = Some(print);
        let bounds = ModelRect::new(glam::Vec2::splat(-100.0), glam::Vec2::splat(600.0));
        let resources = PdfPlanResources {
            preferences: None,
            backgrounds: BTreeMap::new(),
            assets: None,
        };
        let units = PdfUnits::for_preference(PreferenceLengthUnit::Centimeter);
        let levels = build_pdf_plan_levels(&home, bounds, &resources, units);
        assert_eq!(
            levels
                .iter()
                .map(|level| level.level_id.as_ref().map(ObjectId::as_str))
                .collect::<Vec<_>>(),
            [Some("ground"), Some("first")]
        );
        assert!(plan_texts(&levels[0].display).contains(&"12 m²".to_owned()));
        assert!(!plan_texts(&levels[0].display).contains(&"20 m²".to_owned()));
        assert!(plan_texts(&levels[1].display).contains(&"20 m²".to_owned()));
        assert!(!plan_texts(&levels[1].display).contains(&"12 m²".to_owned()));
        let report = build_pdf_report(
            &home,
            None,
            &levels,
            bounds,
            None,
            PdfClockText {
                date: "2026-08-15",
                time: "12:34",
            },
            "Levels".to_owned(),
            units,
        )
        .unwrap();
        assert_eq!(report.plan_pages, 2);
        assert!(
            report
                .warnings
                .iter()
                .all(|warning| !warning.contains("same supplied display"))
        );

        home.print.as_mut().unwrap().printed_level_ids = None;
        home.selected_level_id = Some("first".into());
        let levels = build_pdf_plan_levels(&home, bounds, &resources, units);
        assert_eq!(levels.len(), 1);
        assert!(plan_texts(&levels[0].display).contains(&"20 m²".to_owned()));
    }

    #[test]
    fn desktop_adapter_writes_configured_plan_and_available_3d_pages() {
        let temporary = tempfile::tempdir().unwrap();
        let destination = temporary.path().join("House.pdf");
        let mut home = Home::default();
        home.name = Some("House.sh3d".into());
        home.print = Some(test_print());
        let raster = PdfRasterPage::new(1, 1, vec![12, 34, 56]).unwrap();
        let report = export_pdf_to_path(
            &destination,
            &home,
            Some(Path::new("C:/homes/House.sh3d")),
            ModelRect::new(glam::Vec2::splat(-100.0), glam::Vec2::splat(100.0)),
            PdfPlanResources {
                preferences: None,
                backgrounds: BTreeMap::new(),
                assets: None,
            },
            Some(&raster),
            PdfClockText {
                date: "2026-08-15",
                time: "12:34",
            },
            PdfUnits::for_preference(PreferenceLengthUnit::Centimeter),
        )
        .unwrap();
        assert_eq!(report.page_count, 2);
        assert_eq!(report.plan_pages, 1);
        assert_eq!(report.view_3d_pages, 1);
        assert_eq!(std::fs::read(destination).unwrap(), report.bytes);
        assert!(report.bytes.starts_with(b"%PDF-"));
    }

    #[test]
    fn java_pdf_action_and_component_order_are_source_pinned() {
        let controller = std::fs::read_to_string(source_root().join(
            "sweethome3d-code-r9047-trunk/SweetHome3D/src/com/eteks/sweethome3d/viewcontroller/HomeController.java",
        ))
        .unwrap();
        assert!(
            controller.contains("homeView.setEnabled(HomeView.ActionType.PRINT_TO_PDF, true);")
        );
        assert!(controller.contains("public void printToPDF()"));
        let printable = std::fs::read_to_string(source_root().join(
            "sweethome3d-code-r9047-trunk/SweetHome3D/src/com/eteks/sweethome3d/swing/HomePrintableComponent.java",
        ))
        .unwrap();
        let furniture = printable
            .find("Try to print next furniture view page")
            .unwrap();
        let plan = printable.find("Try to print next plan view page").unwrap();
        let view_3d = printable.find("View view3D").unwrap();
        assert!(furniture < plan && plan < view_3d);
        let pane = std::fs::read_to_string(source_root().join(
            "sweethome3d-code-r9047-trunk/SweetHome3D/src/com/eteks/sweethome3d/swing/HomePane.java",
        ))
        .unwrap();
        assert!(pane.contains("List<Selectable> selectedItems = home.getSelectedItems();"));
        assert!(pane.contains("home.setSelectedItems(emptySelection);"));
        let printer = std::fs::read_to_string(source_root().join(
            "sweethome3d-code-r9047-trunk/SweetHome3D/src/com/eteks/sweethome3d/swing/HomePDFPrinter.java",
        ))
        .unwrap();
        assert!(printer.contains("HomePrintableComponent.getPageFormat(this.home.getPrint())"));
        assert!(printer.contains("new HomePrintableComponent(this.home, this.controller"));
        let page_setup = std::fs::read_to_string(source_root().join(
            "sweethome3d-code-r9047-trunk/SweetHome3D/src/com/eteks/sweethome3d/viewcontroller/PageSetupController.java",
        ))
        .unwrap();
        assert!(page_setup.contains("public enum Property {PRINT}"));
        assert!(page_setup.contains("this.home.setPrint(homePrint);"));
    }

    #[test]
    fn immutable_real_fixture_can_build_pdf_without_touching_the_sh3d() {
        let source = Path::new(r"C:\Users\naved\OneDrive\Documents\our-new-home-v2.sh3d");
        if !source.is_file() {
            return;
        }
        let bytes_before = std::fs::read(source).unwrap();
        let original = read_home(File::open(source).unwrap()).unwrap().home;
        let mut home = original.clone();
        let mut print = test_print();
        print.view_3d_printed = false;
        home.print = Some(print);
        let temporary = tempfile::tempdir().unwrap();
        let report = export_pdf_to_path(
            &temporary.path().join("fixture.pdf"),
            &home,
            Some(source),
            ModelRect::new(glam::Vec2::splat(-20_000.0), glam::Vec2::splat(20_000.0)),
            PdfPlanResources {
                preferences: None,
                backgrounds: BTreeMap::new(),
                assets: None,
            },
            None,
            PdfClockText {
                date: "2026-08-15",
                time: "12:34",
            },
            PdfUnits::for_preference(PreferenceLengthUnit::Centimeter),
        )
        .unwrap();
        assert_eq!(report.plan_pages, 1);
        assert_eq!(std::fs::read(source).unwrap(), bytes_before);
        assert_eq!(
            original,
            read_home(File::open(source).unwrap()).unwrap().home
        );
    }
}
