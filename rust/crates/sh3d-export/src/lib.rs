//! Deterministic, Java-source-derived export backends.
//!
//! Sweet Home 3D exports its furniture table as unquoted tab-separated text
//! and paints the plan through FreeHEP's SVG `Graphics2D`.  This crate keeps
//! both operations independent from the desktop toolkit so they can be
//! differential-tested and reused by printing later.

mod csv;
mod drawing_set;
mod obj;
mod pdf;
mod svg;

pub use csv::{
    CsvColumn, CsvLengthFormat, CsvOptions, CsvReport, export_furniture_csv, furniture_field,
};
pub use drawing_set::{
    DrawingSetError, DrawingSetPdfOptions, DrawingSheetLayout, DrawingSheetViewportLayout,
    SheetSvgOptions, ViewSvgOptions, default_drawing_set, drawing_sheet_layout,
    export_drawing_set_pdf, export_sheet_svg, export_view_svg, export_view_svg_with_options,
    model_cm_to_paper_mm,
};
pub use obj::{
    OBJ_COMPATIBILITY_GAPS, ObjError, ObjOptions, ObjReport, ObjTextureFile, export_scene_obj,
    write_obj_bundle,
};
pub use pdf::{
    PDF_COMPATIBILITY_GAPS, PdfError, PdfFontMode, PdfOptions, PdfPlanLevel, PdfRasterPage,
    PdfReport, export_home_pdf, export_home_pdf_pages, export_home_pdf_plan_levels,
    export_home_pdf_plan_levels_pages, write_home_pdf,
};
pub use svg::{SvgError, SvgOptions, export_plan_svg};
