use std::{env, fs::File, process::ExitCode};

use glam::Vec2;
use sh3d_core::{HomePrint, PaperOrientation};
use sh3d_export::{PdfOptions, PdfRasterPage, export_home_pdf, write_home_pdf};
use sh3d_io::read_home;
use sh3d_render::{ModelRect, PlanDisplayList, PlanDisplayOptions, PlanViewport};

fn main() -> ExitCode {
    let args = env::args_os().collect::<Vec<_>>();
    if args.len() != 3 {
        eprintln!("usage: export_pdf <home.sh3d> <output.pdf>");
        return ExitCode::from(2);
    }
    let document = match File::open(&args[1])
        .map_err(|error| error.to_string())
        .and_then(|file| read_home(file).map_err(|error| error.to_string()))
    {
        Ok(document) => document,
        Err(error) => {
            eprintln!("{error}");
            return ExitCode::FAILURE;
        }
    };
    let mut home = document.home;
    let mut print = home.print.clone().unwrap_or_else(default_print);
    print.furniture_printed = true;
    print.plan_printed = true;
    print.view_3d_printed = true;
    print.header_format = Some("$name - $level".into());
    print.footer_format = Some("Page $pageNumber of $pageCount   $date".into());
    home.print = Some(print);

    let bounds = home_bounds(&home);
    let viewport = PlanViewport::new(bounds, 1.0);
    let display = PlanDisplayList::from_home(&home, viewport, &PlanDisplayOptions::default());
    let raster = demonstration_raster().expect("valid bounded raster");
    let report = match export_home_pdf(
        &home,
        &display,
        bounds,
        Some(&raster),
        &PdfOptions {
            title: "Sweet Home 3D print preview".into(),
            author: "Sweet Home 3D".into(),
            home_presentation_name: home.name.clone().unwrap_or_else(|| "Untitled".into()),
            home_file_name: args[1].to_string_lossy().into_owned(),
            date_text: "2026-08-15".into(),
            ..PdfOptions::default()
        },
    ) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            return ExitCode::FAILURE;
        }
    };
    if let Err(error) = write_home_pdf(args[2].as_ref(), &report) {
        eprintln!("{error}");
        return ExitCode::FAILURE;
    }
    println!("{} pages", report.page_count);
    for warning in &report.warnings {
        eprintln!("warning: {warning}");
    }
    ExitCode::SUCCESS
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

fn home_bounds(home: &sh3d_core::Home) -> ModelRect {
    let mut minimum = Vec2::splat(f32::INFINITY);
    let mut maximum = Vec2::splat(f32::NEG_INFINITY);
    let mut include = |point: Vec2| {
        minimum = minimum.min(point);
        maximum = maximum.max(point);
    };
    for wall in &home.walls {
        include(Vec2::new(wall.x_start, wall.y_start));
        include(Vec2::new(wall.x_end, wall.y_end));
    }
    for room in &home.rooms {
        for point in &room.points {
            include(*point);
        }
    }
    for piece in &home.furniture {
        include(Vec2::new(
            piece.x - piece.width / 2.0,
            piece.y - piece.depth / 2.0,
        ));
        include(Vec2::new(
            piece.x + piece.width / 2.0,
            piece.y + piece.depth / 2.0,
        ));
    }
    if home.compass.visible {
        let radius = home.compass.diameter / 2.0;
        include(Vec2::new(home.compass.x - radius, home.compass.y - radius));
        include(Vec2::new(home.compass.x + radius, home.compass.y + radius));
    }
    if !minimum.is_finite() || !maximum.is_finite() {
        minimum = Vec2::new(-100.0, -100.0);
        maximum = Vec2::new(100.0, 100.0);
    }
    let padding = Vec2::splat(50.0);
    ModelRect::new(minimum - padding, maximum + padding)
}

fn demonstration_raster() -> Result<PdfRasterPage, sh3d_export::PdfError> {
    let width = 640;
    let height = 360;
    let mut rgb8 = Vec::with_capacity(width * height * 3);
    for y in 0..height {
        for x in 0..width {
            let red = (35 + x * 100 / width) as u8;
            let green = (80 + y * 100 / height) as u8;
            let blue = (150 + (width - x) * 80 / width) as u8;
            rgb8.extend([red, green, blue]);
        }
    }
    PdfRasterPage::new(width as u32, height as u32, rgb8)
}
