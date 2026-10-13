//! Builds the synthetic sloped-site example home, saves it as a portable
//! `.sh3d`, and exports its default Drawing Set as vector PDF plus one SVG per
//! technical view. Synthetic data, not a surveyed real property.
//!
//! cargo run -p sh3d-export --example terrain_site -- [output directory]
use std::path::PathBuf;
use std::time::Instant;

use glam::{Vec3, Vec4};
use sh3d_core::drawing::DrawingViewKind;
use sh3d_export::{
    DrawingSetPdfOptions, ObjOptions, PdfRasterPage, SheetSvgOptions, default_drawing_set,
    export_drawing_set_pdf, export_scene_obj, export_sheet_svg, export_view_svg, write_obj_bundle,
};
use sh3d_render::{
    LengthUnitSystem, RasterCamera, RasterImage, RasterOptions, RasterScene, rasterize,
};
use sh3d_scene::{
    Environment3dOptions, FurnitureModelOptions, SceneGraph, Sh3dArchiveModelResolver,
    SurfaceTextureOptions, project_environment_3d, project_furniture_models,
    project_surface_textures,
};
use sh3d_viewport_fixture::terrain_example;

const CAPTURE_WIDTH: u32 = 1600;
const CAPTURE_HEIGHT: u32 = 1000;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let output = std::env::args_os()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../../../.scratch/terrain-topography-drawings/verification")
        });
    std::fs::create_dir_all(&output)?;
    let source = output.join("source");
    std::fs::create_dir_all(&source)?;
    std::fs::write(
        source.join("synthetic-survey.csv"),
        terrain_example::survey_csv(),
    )?;
    std::fs::write(
        source.join("synthetic-contours.dxf"),
        terrain_example::contours_dxf(),
    )?;

    let started = Instant::now();
    let mut home = terrain_example::sloped_site_home();
    let built = started.elapsed();
    let terrain = home.terrain.as_ref().expect("example has terrain");
    let evaluation = sh3d_terrain::evaluate(terrain);
    let evaluated = started.elapsed();
    for issue in &evaluation.issues {
        eprintln!("terrain {:?}: {}", issue.severity, issue.message);
    }
    if evaluation.has_errors() {
        return Err("the example terrain has errors".into());
    }
    let existing = evaluation.existing.as_ref().unwrap();
    let proposed = evaluation.proposed.as_ref().unwrap();
    let mut set = default_drawing_set(&home);
    set.title_block.author = "Sweet Home 3D terrain example".into();
    set.title_block.notes = "Synthetic example data, not a surveyed real property.".into();
    home.drawing_set = Some(set.clone());

    let sh3d = output.join("synthetic-sloped-site.sh3d");
    sh3d_io::save_sh3d(&sh3d, &home, &sh3d_io::Sh3dWriteOptions::default())?;
    let reopened = sh3d_io::read_home(std::fs::File::open(&sh3d)?)?.home;
    if reopened.terrain != home.terrain || reopened.drawing_set != home.drawing_set {
        return Err("the saved example did not round-trip its terrain and drawing set".into());
    }

    let projection_started = Instant::now();
    let graph = SceneGraph::from_home(&home);
    let resolver = Sh3dArchiveModelResolver::external();
    let furniture = project_furniture_models(&home, &resolver, &FurnitureModelOptions::default());
    let surfaces =
        project_surface_textures(&home, &graph, &resolver, &SurfaceTextureOptions::default());
    let environment =
        project_environment_3d(&home, &graph, &resolver, &Environment3dOptions::default());
    let raster_scene = RasterScene::from_scene_with_surface_textures_and_environment(
        &graph,
        &furniture,
        &surfaces,
        &environment,
    );
    let projected = projection_started.elapsed();

    let aerial_started = Instant::now();
    let aerial = render_capture(
        &raster_scene,
        &graph,
        Vec3::new(-1800.0, 4400.0, 6500.0),
        Vec3::new(1500.0, -180.0, 1950.0),
        60.0,
    )?;
    write_png(&output.join("terrain-3d-aerial.png"), &aerial)?;
    let aerial_rendered = aerial_started.elapsed();

    let walkout_started = Instant::now();
    let walkout_eye = sh3d_core::terrain::PlanPoint::new(2500.0, 3050.0);
    let lawn_elevation = proposed.sample(walkout_eye).unwrap_or(-490.0) as f32;
    let walkout = render_capture(
        &raster_scene,
        &graph,
        Vec3::new(
            walkout_eye.x as f32,
            lawn_elevation + 165.0,
            walkout_eye.y as f32,
        ),
        Vec3::new(1500.0, -190.0, 1987.5),
        72.0,
    )?;
    write_png(&output.join("terrain-3d-walkout.png"), &walkout)?;
    let walkout_rendered = walkout_started.elapsed();

    let pdf_page = PdfRasterPage::new(
        aerial.width,
        aerial.height,
        aerial
            .rgba
            .chunks_exact(4)
            .flat_map(|pixel| [pixel[0], pixel[1], pixel[2]])
            .collect(),
    )?;
    let pdf = export_drawing_set_pdf(
        &home,
        &set,
        None,
        &DrawingSetPdfOptions {
            view_3d: Some(pdf_page),
            ..DrawingSetPdfOptions::default()
        },
    )?;
    std::fs::write(output.join("synthetic-sloped-site-drawing-set.pdf"), &pdf)?;

    let obj = export_scene_obj(
        &graph,
        &furniture,
        &environment,
        &ObjOptions {
            header: "Synthetic Sweet Home 3D sloped-site verification".into(),
            material_library_name: "terrain-site.mtl".into(),
            selected_ids: None,
        },
    )?;
    write_obj_bundle(&output.join("terrain-site.obj"), &obj)?;

    let svg_dir = output.join("svg");
    std::fs::create_dir_all(&svg_dir)?;
    for view in &set.views {
        if matches!(
            view.kind,
            DrawingViewKind::FurnitureSchedule | DrawingViewKind::View3d
        ) {
            continue;
        }
        let scale = set
            .sheets
            .iter()
            .flat_map(|s| &s.viewports)
            .find(|v| v.view_id == view.id)
            .map_or(100.0, |v| v.scale);
        let name: String = view
            .name
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() {
                    c.to_ascii_lowercase()
                } else {
                    '-'
                }
            })
            .collect();
        std::fs::write(
            svg_dir.join(format!("{name}.svg")),
            export_view_svg(&home, view, scale),
        )?;
    }
    let sheet_svg_dir = svg_dir.join("sheets");
    std::fs::create_dir_all(&sheet_svg_dir)?;
    for sheet in &set.sheets {
        let name: String = sheet
            .number
            .chars()
            .map(|character| {
                if character.is_ascii_alphanumeric() || character == '-' {
                    character
                } else {
                    '-'
                }
            })
            .collect();
        std::fs::write(
            sheet_svg_dir.join(format!("{name}.svg")),
            export_sheet_svg(
                &home,
                &set,
                &sheet.id,
                &SheetSvgOptions {
                    title: format!("{} — {}", sheet.number, sheet.title),
                    creator: "Sweet Home 3D terrain verification".into(),
                    unit: LengthUnitSystem::Metric,
                },
            )?,
        )?;
    }
    let exported = started.elapsed();
    let volumes =
        sh3d_terrain::cut_fill(existing, proposed, &sh3d_terrain::analysis_region(terrain));
    println!(
        "example: {} survey points, {} contours, {} grading controls; existing {} / proposed {} triangles",
        terrain.existing.points.len(),
        terrain.existing.contours.len(),
        terrain.grading.len(),
        existing.triangle_count(),
        proposed.triangle_count()
    );
    println!(
        "cut {:.2} m3, fill {:.2} m3, net {:+.2} m3 (positive = net excavation), compared {:.1} m2",
        volumes.cut_m3,
        volumes.fill_m3,
        volumes.net_m3(),
        volumes.compared_area_m2
    );
    println!(
        "timings: build {:?}, evaluate {:?}, project {:?}, aerial {:?}, walkout {:?}, save+export {:?}",
        built,
        evaluated - built,
        projected,
        aerial_rendered,
        walkout_rendered,
        exported - evaluated - projected - aerial_rendered - walkout_rendered,
    );
    println!(
        "outputs: {} sheets, {} views, PDF {} bytes, OBJ {} objects / {} triangles; aerial {} shaded fragments, walkout {}",
        set.sheets.len(),
        set.views.len(),
        pdf.len(),
        obj.object_count,
        obj.triangle_count,
        aerial.diagnostics.shaded_fragments,
        walkout.diagnostics.shaded_fragments,
    );
    println!("written to {}", output.display());
    Ok(())
}

fn render_capture(
    scene: &RasterScene,
    graph: &SceneGraph,
    eye: Vec3,
    target: Vec3,
    field_of_view_degrees: f32,
) -> Result<RasterImage, sh3d_render::RasterError> {
    let view = glam::camera::rh::view::look_at_mat4(eye, target, Vec3::Y);
    let camera = RasterCamera::new(view, field_of_view_degrees.to_radians());
    let options = RasterOptions {
        width: CAPTURE_WIDTH,
        height: CAPTURE_HEIGHT,
        clear_color: packed_rgb(graph.environment.sky_color),
        ..RasterOptions::default()
    }
    .with_java_scene_lighting(graph);
    rasterize(scene, &camera, &options)
}

fn write_png(path: &std::path::Path, image: &RasterImage) -> image::ImageResult<()> {
    image::save_buffer(
        path,
        &image.rgba,
        image.width,
        image.height,
        image::ColorType::Rgba8,
    )
}

fn packed_rgb(color: u32) -> Vec4 {
    Vec4::new(
        ((color >> 16) & 0xff) as f32 / 255.0,
        ((color >> 8) & 0xff) as f32 / 255.0,
        (color & 0xff) as f32 / 255.0,
        1.0,
    )
}
