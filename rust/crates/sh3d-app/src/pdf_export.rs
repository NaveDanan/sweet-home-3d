//! Desktop adapter for the renderer-neutral PDF backend.

use std::path::Path;

use sh3d_core::Home;
use sh3d_export::{
    PdfError, PdfOptions, PdfRasterPage, PdfReport, export_home_pdf, export_home_pdf_pages,
    write_home_pdf,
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
    pub(crate) background: Option<ResolvedPlanBackgroundImage>,
    pub(crate) assets: Option<&'a ResolvedPlanAssets>,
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

pub(crate) fn export_pdf_to_path(
    path: &Path,
    home: &Home,
    source_path: Option<&Path>,
    bounds: ModelRect,
    resources: PdfPlanResources<'_>,
    view_3d: Option<&PdfRasterPage>,
    clock: PdfClockText<'_>,
) -> Result<PdfReport, PdfError> {
    validate_pdf_destination(path, source_path)?;
    let display = build_pdf_plan_display(home, bounds, resources);
    let report = build_pdf_report(
        home,
        source_path,
        &display,
        bounds,
        view_3d,
        clock,
        path.file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| suggested_pdf_name(home, source_path)),
    )?;
    write_home_pdf(path, &report)?;
    Ok(report)
}

pub(crate) fn build_pdf_plan_display(
    home: &Home,
    bounds: ModelRect,
    resources: PdfPlanResources<'_>,
) -> PlanDisplayList {
    PlanDisplayList::from_home_with_background_and_assets(
        home,
        PlanViewport::new(bounds, 1.0),
        &PlanDisplayOptions {
            grid_visible: false,
            length_unit: LengthUnitSystem::Imperial,
            measurement_format: Some(PlanMeasurementFormat::FeetAndInches),
            compass: CompassDisplay::from(&home.compass),
            ..PlanDisplayOptions::default()
        },
        resources.background,
        resources.assets,
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn build_pdf_report(
    home: &Home,
    source_path: Option<&Path>,
    display: &PlanDisplayList,
    bounds: ModelRect,
    view_3d: Option<&PdfRasterPage>,
    clock: PdfClockText<'_>,
    title: String,
) -> Result<PdfReport, PdfError> {
    build_pdf_report_pages(
        home,
        source_path,
        display,
        bounds,
        view_3d,
        clock,
        title,
        None,
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn build_pdf_report_pages(
    home: &Home,
    source_path: Option<&Path>,
    display: &PlanDisplayList,
    bounds: ModelRect,
    view_3d: Option<&PdfRasterPage>,
    clock: PdfClockText<'_>,
    title: String,
    selected_pages: Option<&[usize]>,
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
        ..PdfOptions::default()
    };
    if selected_pages.is_some() {
        export_home_pdf_pages(home, display, bounds, view_3d, &options, selected_pages)
    } else {
        export_home_pdf(home, display, bounds, view_3d, &options)
    }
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
            PdfPlanResources {
                background: None,
                assets: None,
            },
        );
        assert!(display.primitives().iter().all(|primitive| {
            primitive.style.role != sh3d_render::StyleRole::GridMinor
                && primitive.style.role != sh3d_render::StyleRole::GridMajor
        }));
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
                background: None,
                assets: None,
            },
            Some(&raster),
            PdfClockText {
                date: "2026-08-15",
                time: "12:34",
            },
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
                background: None,
                assets: None,
            },
            None,
            PdfClockText {
                date: "2026-08-15",
                time: "12:34",
            },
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
