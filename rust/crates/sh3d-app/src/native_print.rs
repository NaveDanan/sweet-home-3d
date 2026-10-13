//! Native printer selection and direct Windows GDI spooling.

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use glam::Vec2;
use sh3d_core::{Home, HomePrint};
use sh3d_render::{Color, PlanRasterFill, RasterRepeat};
use thiserror::Error;

use crate::print_preview::PrintPreviewDocument;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PrintPageRange {
    pub from: usize,
    pub to: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NativePrintSelection {
    pub printer_name: String,
    pub page_ranges: Vec<PrintPageRange>,
    pub copies: u16,
    pub collate: bool,
    device_mode: Vec<u8>,
    output_path: Option<PathBuf>,
}

impl NativePrintSelection {
    #[must_use]
    pub fn for_printer(printer_name: impl Into<String>) -> Self {
        Self {
            printer_name: printer_name.into(),
            page_ranges: Vec::new(),
            copies: 1,
            collate: false,
            device_mode: Vec::new(),
            output_path: None,
        }
    }

    #[must_use]
    pub fn selected_page_indices(&self, page_count: usize) -> Vec<usize> {
        if page_count == 0 {
            return Vec::new();
        }
        let mut pages = if self.page_ranges.is_empty() {
            (0..page_count).collect::<Vec<_>>()
        } else {
            let mut pages = Vec::new();
            for range in &self.page_ranges {
                let from = range.from.clamp(1, page_count);
                let to = range.to.clamp(from, page_count);
                pages.extend(from - 1..to);
            }
            pages.sort_unstable();
            pages.dedup();
            pages
        };
        let copies = usize::from(self.copies.max(1));
        if self.collate {
            let original = pages;
            pages = (0..copies).flat_map(|_| original.iter().copied()).collect();
        } else {
            pages = pages
                .into_iter()
                .flat_map(|page| std::iter::repeat_n(page, copies))
                .collect();
        }
        pages
    }

    #[cfg(test)]
    fn with_output_path(mut self, path: PathBuf) -> Self {
        self.output_path = Some(path);
        self
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NativePrintReceipt {
    pub printer_name: String,
    pub job_id: u32,
    pub page_count: usize,
}

pub struct NativePrintDocument {
    preview: PrintPreviewDocument,
    job_name: String,
    home_presentation_name: String,
    home_file_name: String,
    level_name: String,
    date_text: String,
    time_text: String,
}

impl NativePrintDocument {
    #[must_use]
    pub fn new(
        home: &Home,
        source_path: Option<&Path>,
        preview: PrintPreviewDocument,
        job_name: String,
        date_text: String,
        time_text: String,
    ) -> Self {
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
        let level_name = home
            .selected_level_id
            .as_ref()
            .and_then(|id| home.levels.iter().find(|level| &level.id == id))
            .map_or_else(String::new, |level| level.name.clone());
        Self {
            preview,
            job_name,
            home_presentation_name,
            home_file_name,
            level_name,
            date_text,
            time_text,
        }
    }

    #[must_use]
    pub const fn preview(&self) -> &PrintPreviewDocument {
        &self.preview
    }
}

#[derive(Debug, Error)]
pub enum NativePrintError {
    #[error("native printing is available only on Windows")]
    UnsupportedPlatform,
    #[error("no printer is installed")]
    NoPrinters,
    #[error("the native print dialog failed: {0}")]
    Dialog(String),
    #[error("the print job was canceled")]
    Cancelled,
    #[error("the selected printer couldn't accept the print job: {0}")]
    Spool(String),
}

pub trait PrinterBackend {
    fn installed_printers(&self) -> Result<Vec<String>, NativePrintError>;
    fn default_printer(&self) -> Result<Option<String>, NativePrintError>;
    fn submit(
        &self,
        document: &NativePrintDocument,
        selection: &NativePrintSelection,
        cancellation: &AtomicBool,
    ) -> Result<NativePrintReceipt, NativePrintError>;
}

#[derive(Debug, Default, Clone, Copy)]
pub struct DirectPrinterBackend;

impl PrinterBackend for DirectPrinterBackend {
    fn installed_printers(&self) -> Result<Vec<String>, NativePrintError> {
        #[cfg(windows)]
        {
            windows::installed_printers()
        }
        #[cfg(not(windows))]
        {
            Err(NativePrintError::UnsupportedPlatform)
        }
    }

    fn default_printer(&self) -> Result<Option<String>, NativePrintError> {
        #[cfg(windows)]
        {
            windows::default_printer()
        }
        #[cfg(not(windows))]
        {
            Err(NativePrintError::UnsupportedPlatform)
        }
    }

    fn submit(
        &self,
        document: &NativePrintDocument,
        selection: &NativePrintSelection,
        cancellation: &AtomicBool,
    ) -> Result<NativePrintReceipt, NativePrintError> {
        #[cfg(windows)]
        {
            windows::submit(document, selection, cancellation)
        }
        #[cfg(not(windows))]
        {
            let _ = (document, selection, cancellation);
            Err(NativePrintError::UnsupportedPlatform)
        }
    }
}

pub fn installed_printers() -> Result<Vec<String>, NativePrintError> {
    DirectPrinterBackend.installed_printers()
}

pub fn default_printer() -> Result<Option<String>, NativePrintError> {
    DirectPrinterBackend.default_printer()
}

/// Displays the Windows `PrintDlgExW` dialog. `None` means the user canceled.
pub fn show_native_print_dialog(
    page_count: usize,
    job_name: &str,
    page_setup: &HomePrint,
) -> Result<Option<NativePrintSelection>, NativePrintError> {
    #[cfg(windows)]
    {
        windows::show_print_dialog(page_count, job_name, page_setup)
    }
    #[cfg(not(windows))]
    {
        let _ = (page_count, job_name, page_setup);
        Err(NativePrintError::UnsupportedPlatform)
    }
}

pub fn submit_native_print(
    document: &NativePrintDocument,
    selection: &NativePrintSelection,
    cancellation: &AtomicBool,
) -> Result<NativePrintReceipt, NativePrintError> {
    submit_with_backend(&DirectPrinterBackend, document, selection, cancellation)
}

pub fn submit_with_backend(
    backend: &dyn PrinterBackend,
    document: &NativePrintDocument,
    selection: &NativePrintSelection,
    cancellation: &AtomicBool,
) -> Result<NativePrintReceipt, NativePrintError> {
    if cancellation.load(std::sync::atomic::Ordering::Acquire) {
        return Err(NativePrintError::Cancelled);
    }
    backend.submit(document, selection, cancellation)
}

fn points_to_device(points: f32, dpi: f32, physical_offset: i32) -> i32 {
    (points * dpi / 72.0).round() as i32 - physical_offset
}

/// Resolution of floor textures, wall patterns and furniture icons on paper.
#[cfg_attr(not(windows), allow(dead_code))]
const RASTER_FILL_DPI: f32 = 200.0;
const MAX_RASTER_FILL_PIXELS: f32 = 8_000_000.0;

/// A plan raster fill flattened over an opaque background, covering the page
/// rectangle between `min_points` and `max_points`.
#[cfg_attr(not(windows), allow(dead_code))]
#[derive(Debug, Clone, PartialEq)]
struct RasterizedFill {
    min_points: Vec2,
    max_points: Vec2,
    width: u32,
    height: u32,
    rgb8: Vec<u8>,
}

/// Samples `fill` over the page bounding box of `page_points` (clipped to
/// `clip`), where page points map from model centimetres by `scale` and
/// `offset`. Transparent texels show `background`, or the white paper.
#[cfg_attr(not(windows), allow(dead_code))]
fn rasterize_fill(
    page_points: &[Vec2],
    clip: (Vec2, Vec2),
    background: Option<Color>,
    fill: &PlanRasterFill,
    (scale, offset): (f32, Vec2),
    dpi: f32,
) -> Option<RasterizedFill> {
    let determinant = fill.x_axis_cm.x * fill.y_axis_cm.y - fill.x_axis_cm.y * fill.y_axis_cm.x;
    let (image_width, image_height) = (fill.image.width_px, fill.image.height_px);
    if page_points.len() < 3
        || determinant.abs() <= f32::EPSILON
        || scale.abs() <= f32::EPSILON
        || image_width == 0
        || image_height == 0
        || fill.image.rgba8.len() != image_width as usize * image_height as usize * 4
        || !(dpi.is_finite() && dpi > 0.0)
    {
        return None;
    }
    let min = page_points
        .iter()
        .fold(Vec2::splat(f32::INFINITY), |min, point| min.min(*point))
        .max(clip.0);
    let max = page_points
        .iter()
        .fold(Vec2::splat(f32::NEG_INFINITY), |max, point| max.max(*point))
        .min(clip.1);
    let size = max - min;
    if !size.is_finite() || size.x <= 0.0 || size.y <= 0.0 {
        return None;
    }
    let mut pixels_per_point = dpi / 72.0;
    let area = size.x * size.y * pixels_per_point * pixels_per_point;
    if area > MAX_RASTER_FILL_PIXELS {
        pixels_per_point *= (MAX_RASTER_FILL_PIXELS / area).sqrt();
    }
    let width = (size.x * pixels_per_point).ceil().max(1.0) as u32;
    let height = (size.y * pixels_per_point).ceil().max(1.0) as u32;
    let flatten = |color: Color| {
        let alpha = ((color.0 >> 24) & 0xFF) as f32 / 255.0;
        [16, 8, 0].map(|shift| {
            (((color.0 >> shift) & 0xFF) as f32 * alpha + 255.0 * (1.0 - alpha)).round()
        })
    };
    let background = background.map_or([255.0; 3], flatten);
    let texels = fill.tinted_rgba8();
    let opacity = fill.opacity.clamp(0.0, 1.0);
    let mut rgb8 = Vec::with_capacity(width as usize * height as usize * 3);
    for row in 0..height {
        for column in 0..width {
            let page = min
                + Vec2::new(
                    (column as f32 + 0.5) / pixels_per_point,
                    (row as f32 + 0.5) / pixels_per_point,
                );
            let relative = (page - offset) / scale - fill.origin_cm;
            let u = (relative.x * fill.y_axis_cm.y - relative.y * fill.y_axis_cm.x) / determinant;
            let v = (fill.x_axis_cm.x * relative.y - fill.x_axis_cm.y * relative.x) / determinant;
            let (u, v) = match fill.repeat {
                RasterRepeat::Repeat => (u - u.floor(), v - v.floor()),
                RasterRepeat::Clamp if (0.0..=1.0).contains(&u) && (0.0..=1.0).contains(&v) => {
                    (u, v)
                }
                RasterRepeat::Clamp => {
                    rgb8.extend(background.map(|channel| channel as u8));
                    continue;
                }
            };
            let x = ((u * image_width as f32) as u32).min(image_width - 1);
            let y = ((v * image_height as f32) as u32).min(image_height - 1);
            let texel = &texels[(y as usize * image_width as usize + x as usize) * 4..][..4];
            let alpha = f32::from(texel[3]) / 255.0 * opacity;
            for channel in 0..3 {
                rgb8.push(
                    (f32::from(texel[channel]) * alpha + background[channel] * (1.0 - alpha))
                        .round() as u8,
                );
            }
        }
    }
    Some(RasterizedFill {
        min_points: min,
        max_points: min + Vec2::new(width as f32, height as f32) / pixels_per_point,
        width,
        height,
        rgb8,
    })
}

#[cfg(windows)]
mod windows {
    use std::cell::Cell;
    use std::ffi::c_void;
    use std::mem::size_of;
    use std::ptr::{copy_nonoverlapping, null, null_mut};
    use std::slice;
    use std::sync::atomic::{AtomicBool, Ordering};

    use glam::Vec2;
    use sh3d_core::PaperOrientation;
    use sh3d_render::{
        Color, DrawPrimitive, PlanRasterFill, PrimitiveGeometry, StyleRole, TextStyle,
    };
    use windows_sys::Win32::Foundation::{GlobalFree, HGLOBAL, POINT, RECT};
    use windows_sys::Win32::Graphics::Gdi::{
        ANTIALIASED_QUALITY, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BeginPath, CLIP_DEFAULT_PRECIS,
        CreateFontW, CreatePen, CreateSolidBrush, DEFAULT_CHARSET, DEFAULT_PITCH, DEVMODEW,
        DIB_RGB_COLORS, DM_COLLATE, DM_COPIES, DM_ORIENTATION, DM_PAPERLENGTH, DM_PAPERSIZE,
        DM_PAPERWIDTH, DMCOLLATE_FALSE, DMORIENT_LANDSCAPE, DMORIENT_PORTRAIT, DT_CENTER,
        DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER, DeleteDC, DeleteObject,
        DrawTextW, Ellipse, EndPath, FF_DONTCARE, FW_BOLD, FW_NORMAL, GDI_ERROR, GM_ADVANCED,
        GetDeviceCaps, GetStockObject, HDC, HORZRES, IntersectClipRect, LOGPIXELSX, LOGPIXELSY,
        LineTo, MoveToEx, NULL_BRUSH, NULL_PEN, OUT_TT_PRECIS, PHYSICALOFFSETX, PHYSICALOFFSETY,
        PS_DASH, PS_SOLID, Polygon, Polyline, RGN_AND, Rectangle, SRCCOPY, SaveDC, SelectClipPath,
        SelectObject, SetBkMode, SetGraphicsMode, SetTextAlign, SetTextColor, SetWorldTransform,
        StretchDIBits, TA_BASELINE, TA_LEFT, TRANSPARENT, VERTRES, XFORM,
    };
    use windows_sys::Win32::Graphics::Printing::{
        EnumPrintersW, GetDefaultPrinterW, PRINTER_ENUM_CONNECTIONS, PRINTER_ENUM_LOCAL,
        PRINTER_INFO_4W,
    };
    use windows_sys::Win32::Storage::Xps::{
        AbortDoc, DOCINFOW, EndDoc, EndPage, SetAbortProc, StartDocW, StartPage,
    };
    use windows_sys::Win32::System::Com::{
        COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize,
    };
    use windows_sys::Win32::System::Memory::{GlobalLock, GlobalUnlock};
    use windows_sys::Win32::UI::Controls::Dialogs::{
        CommDlgExtendedError, DEVNAMES, PD_COLLATE, PD_DISABLEPRINTTOFILE, PD_HIDEPRINTTOFILE,
        PD_NOCURRENTPAGE, PD_NOSELECTION, PD_PAGENUMS, PD_RESULT_CANCEL, PD_RESULT_PRINT,
        PD_RETURNDC, PD_RETURNDEFAULT, PRINTDLGEXW, PRINTDLGW, PRINTPAGERANGE, PrintDlgExW,
        PrintDlgW, START_PAGE_GENERAL,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow;

    use crate::print_preview::PrintPreviewDocument;

    use super::{
        NativePrintDocument, NativePrintError, NativePrintReceipt, NativePrintSelection,
        PrintPageRange, RASTER_FILL_DPI, points_to_device, rasterize_fill,
    };

    const POINTS_PER_CENTIMETER: f32 = 72.0 / 2.54;
    const HEADER_FOOTER_FONT_SIZE: f32 = 11.0;
    const HEADER_FOOTER_GAP: f32 = 0.2 * POINTS_PER_CENTIMETER;
    const TABLE_ROW_HEIGHT: f32 = 14.0;
    const MAX_PAGE_RANGES: usize = 32;

    thread_local! {
        static ACTIVE_CANCELLATION: Cell<*const AtomicBool> = const { Cell::new(null()) };
    }

    pub(super) fn installed_printers() -> Result<Vec<String>, NativePrintError> {
        let flags = PRINTER_ENUM_LOCAL | PRINTER_ENUM_CONNECTIONS;
        let mut needed = 0;
        let mut returned = 0;
        unsafe {
            EnumPrintersW(flags, null(), 4, null_mut(), 0, &mut needed, &mut returned);
        }
        if needed == 0 {
            return Ok(Vec::new());
        }
        let words = usize::try_from(needed)
            .unwrap_or(usize::MAX)
            .div_ceil(size_of::<usize>());
        let mut storage = vec![0usize; words];
        let ok = unsafe {
            EnumPrintersW(
                flags,
                null(),
                4,
                storage.as_mut_ptr().cast(),
                needed,
                &mut needed,
                &mut returned,
            )
        };
        if ok == 0 {
            return Err(last_spool_error("EnumPrintersW"));
        }
        let entries = unsafe {
            slice::from_raw_parts(
                storage.as_ptr().cast::<PRINTER_INFO_4W>(),
                returned as usize,
            )
        };
        let mut printers = entries
            .iter()
            .filter_map(|entry| unsafe { wide_ptr_to_string(entry.pPrinterName) })
            .filter(|name| !name.is_empty())
            .collect::<Vec<_>>();
        printers.sort_unstable_by_key(|name| name.to_lowercase());
        printers.dedup_by(|left, right| left.eq_ignore_ascii_case(right));
        Ok(printers)
    }

    pub(super) fn default_printer() -> Result<Option<String>, NativePrintError> {
        let mut length = 0;
        unsafe {
            GetDefaultPrinterW(null_mut(), &mut length);
        }
        if length == 0 {
            return Ok(None);
        }
        let mut buffer = vec![0u16; length as usize];
        let ok = unsafe { GetDefaultPrinterW(buffer.as_mut_ptr(), &mut length) };
        if ok == 0 {
            return Err(last_spool_error("GetDefaultPrinterW"));
        }
        Ok(Some(wide_slice_to_string(&buffer)))
    }

    pub(super) fn show_print_dialog(
        page_count: usize,
        _job_name: &str,
        page_setup: &sh3d_core::HomePrint,
    ) -> Result<Option<NativePrintSelection>, NativePrintError> {
        let _com = ComApartment::initialize()?;
        if installed_printers()?.is_empty() {
            return Err(NativePrintError::NoPrinters);
        }

        let mut defaults = PRINTDLGW {
            lStructSize: size_of::<PRINTDLGW>() as u32,
            Flags: PD_RETURNDEFAULT,
            ..PRINTDLGW::default()
        };
        if unsafe { PrintDlgW(&mut defaults) } == 0 {
            return Err(dialog_error("PrintDlgW(PD_RETURNDEFAULT)"));
        }
        let mut resources = DialogResources {
            dev_mode: defaults.hDevMode,
            dev_names: defaults.hDevNames,
            hdc: defaults.hDC,
        };
        apply_page_setup(resources.dev_mode, page_setup)?;

        let maximum = page_count.max(1).min(u32::MAX as usize) as u32;
        let mut ranges = [PRINTPAGERANGE {
            nFromPage: 1,
            nToPage: maximum,
        }; MAX_PAGE_RANGES];
        let mut dialog = PRINTDLGEXW {
            lStructSize: size_of::<PRINTDLGEXW>() as u32,
            hwndOwner: unsafe { GetForegroundWindow() },
            hDevMode: resources.dev_mode,
            hDevNames: resources.dev_names,
            Flags: PD_RETURNDC
                | PD_NOSELECTION
                | PD_NOCURRENTPAGE
                | PD_DISABLEPRINTTOFILE
                | PD_HIDEPRINTTOFILE,
            nPageRanges: 0,
            nMaxPageRanges: MAX_PAGE_RANGES as u32,
            lpPageRanges: ranges.as_mut_ptr(),
            nMinPage: 1,
            nMaxPage: maximum,
            nCopies: 1,
            nStartPage: START_PAGE_GENERAL,
            ..PRINTDLGEXW::default()
        };
        let result = unsafe { PrintDlgExW(&mut dialog) };
        resources.dev_mode = dialog.hDevMode;
        resources.dev_names = dialog.hDevNames;
        resources.hdc = dialog.hDC;
        if result < 0 {
            return Err(NativePrintError::Dialog(format!(
                "PrintDlgExW returned HRESULT 0x{:08X}",
                result as u32
            )));
        }
        if dialog.dwResultAction == PD_RESULT_CANCEL {
            return Ok(None);
        }
        if dialog.dwResultAction != PD_RESULT_PRINT {
            return Ok(None);
        }
        let printer_name = read_device_name(resources.dev_names)?;
        let mut device_mode = copy_device_mode(resources.dev_mode)?;
        normalize_driver_copies(&mut device_mode);
        let page_ranges = if dialog.Flags & PD_PAGENUMS != 0 {
            ranges[..dialog.nPageRanges.min(MAX_PAGE_RANGES as u32) as usize]
                .iter()
                .map(|range| PrintPageRange {
                    from: range.nFromPage as usize,
                    to: range.nToPage as usize,
                })
                .collect()
        } else {
            Vec::new()
        };
        Ok(Some(NativePrintSelection {
            printer_name,
            page_ranges,
            copies: dialog.nCopies.clamp(1, u16::MAX as u32) as u16,
            collate: dialog.Flags & PD_COLLATE != 0,
            device_mode,
            output_path: None,
        }))
    }

    pub(super) fn submit(
        document: &NativePrintDocument,
        selection: &NativePrintSelection,
        cancellation: &AtomicBool,
    ) -> Result<NativePrintReceipt, NativePrintError> {
        if cancellation.load(Ordering::Acquire) {
            return Err(NativePrintError::Cancelled);
        }
        let printer = wide_null(&selection.printer_name);
        let driver = wide_null("WINSPOOL");
        let aligned_mode = aligned_bytes(&selection.device_mode);
        let mode = if selection.device_mode.is_empty() {
            null()
        } else {
            aligned_mode.as_ptr().cast::<DEVMODEW>()
        };
        let hdc = unsafe {
            windows_sys::Win32::Graphics::Gdi::CreateDCW(
                driver.as_ptr(),
                printer.as_ptr(),
                null(),
                mode,
            )
        };
        if hdc.is_null() {
            return Err(last_spool_error("CreateDCW"));
        }
        let device = PrinterDc(hdc);
        let metrics = DeviceMetrics::from_hdc(device.0)?;
        let pages = selection.selected_page_indices(document.preview.report().page_count);
        let job_name = wide_null(&document.job_name);
        let output = selection
            .output_path
            .as_ref()
            .map(|path| wide_null(&path.to_string_lossy()));
        let info = DOCINFOW {
            cbSize: size_of::<DOCINFOW>() as i32,
            lpszDocName: job_name.as_ptr(),
            lpszOutput: output.as_ref().map_or(null(), |path| path.as_ptr()),
            ..DOCINFOW::default()
        };

        ACTIVE_CANCELLATION.with(|slot| slot.set(cancellation));
        if unsafe { SetAbortProc(device.0, Some(abort_proc)) } <= 0 {
            ACTIVE_CANCELLATION.with(|slot| slot.set(null()));
            return Err(last_spool_error("SetAbortProc"));
        }
        let job_id = unsafe { StartDocW(device.0, &info) };
        if job_id <= 0 {
            ACTIVE_CANCELLATION.with(|slot| slot.set(null()));
            return Err(last_spool_error("StartDocW"));
        }
        let mut started = true;
        let outcome = (|| {
            for &page_index in &pages {
                if cancellation.load(Ordering::Acquire) {
                    return Err(NativePrintError::Cancelled);
                }
                if unsafe { StartPage(device.0) } <= 0 {
                    return Err(last_spool_error("StartPage"));
                }
                render_page(device.0, metrics, document, page_index)?;
                if unsafe { EndPage(device.0) } <= 0 {
                    return Err(last_spool_error("EndPage"));
                }
            }
            if cancellation.load(Ordering::Acquire) {
                return Err(NativePrintError::Cancelled);
            }
            if unsafe { EndDoc(device.0) } <= 0 {
                return Err(last_spool_error("EndDoc"));
            }
            started = false;
            Ok(NativePrintReceipt {
                printer_name: selection.printer_name.clone(),
                job_id: job_id as u32,
                page_count: pages.len(),
            })
        })();
        if started {
            unsafe {
                AbortDoc(device.0);
            }
        }
        ACTIVE_CANCELLATION.with(|slot| slot.set(null()));
        outcome
    }

    unsafe extern "system" fn abort_proc(_hdc: HDC, _error: i32) -> i32 {
        ACTIVE_CANCELLATION.with(|slot| {
            let cancellation = slot.get();
            i32::from(cancellation.is_null() || !unsafe { &*cancellation }.load(Ordering::Acquire))
        })
    }

    #[derive(Clone, Copy)]
    struct DeviceMetrics {
        dpi_x: f32,
        dpi_y: f32,
        offset_x: i32,
        offset_y: i32,
        printable_width: i32,
        printable_height: i32,
    }

    impl DeviceMetrics {
        fn from_hdc(hdc: HDC) -> Result<Self, NativePrintError> {
            let metrics = Self {
                dpi_x: unsafe { GetDeviceCaps(hdc, LOGPIXELSX as i32) } as f32,
                dpi_y: unsafe { GetDeviceCaps(hdc, LOGPIXELSY as i32) } as f32,
                offset_x: unsafe { GetDeviceCaps(hdc, PHYSICALOFFSETX as i32) },
                offset_y: unsafe { GetDeviceCaps(hdc, PHYSICALOFFSETY as i32) },
                printable_width: unsafe { GetDeviceCaps(hdc, HORZRES as i32) },
                printable_height: unsafe { GetDeviceCaps(hdc, VERTRES as i32) },
            };
            if metrics.dpi_x <= 0.0
                || metrics.dpi_y <= 0.0
                || metrics.printable_width <= 0
                || metrics.printable_height <= 0
            {
                return Err(NativePrintError::Spool(
                    "the printer reported invalid device metrics".to_owned(),
                ));
            }
            Ok(metrics)
        }

        fn point(self, point: Vec2) -> POINT {
            POINT {
                x: points_to_device(point.x, self.dpi_x, self.offset_x),
                y: points_to_device(point.y, self.dpi_y, self.offset_y),
            }
        }

        fn rect(self, rect: PageRect) -> RECT {
            let first = self.point(Vec2::new(rect.left, rect.top));
            let second = self.point(Vec2::new(rect.right, rect.bottom));
            RECT {
                left: first.x.min(second.x),
                top: first.y.min(second.y),
                right: first.x.max(second.x),
                bottom: first.y.max(second.y),
            }
        }

        fn x_length(self, points: f32) -> i32 {
            (points * self.dpi_x / 72.0).round() as i32
        }

        fn y_length(self, points: f32) -> i32 {
            (points * self.dpi_y / 72.0).round() as i32
        }
    }

    #[derive(Clone, Copy)]
    struct PageRect {
        left: f32,
        top: f32,
        right: f32,
        bottom: f32,
    }

    impl PageRect {
        fn width(self) -> f32 {
            self.right - self.left
        }

        fn height(self) -> f32 {
            self.bottom - self.top
        }
    }

    fn render_page(
        hdc: HDC,
        metrics: DeviceMetrics,
        document: &NativePrintDocument,
        page_index: usize,
    ) -> Result<(), NativePrintError> {
        let preview = &document.preview;
        let report = preview.report();
        let paper = preview.paper();
        let saved = unsafe { SaveDC(hdc) };
        if preview.print().paper_orientation == PaperOrientation::ReverseLandscape {
            let transform = XFORM {
                eM11: -1.0,
                eM12: 0.0,
                eM21: 0.0,
                eM22: -1.0,
                eDx: metrics.x_length(paper.width_points) as f32 - (metrics.offset_x * 2) as f32,
                eDy: metrics.y_length(paper.height_points) as f32 - (metrics.offset_y * 2) as f32,
            };
            if unsafe { SetGraphicsMode(hdc, GM_ADVANCED) } == 0
                || unsafe { SetWorldTransform(hdc, &transform) } == 0
            {
                if saved != 0 {
                    unsafe {
                        windows_sys::Win32::Graphics::Gdi::RestoreDC(hdc, saved);
                    }
                }
                return Err(last_spool_error("SetWorldTransform"));
            }
        }
        let mut content = PageRect {
            left: paper.left_points,
            top: paper.top_points,
            right: paper.width_points - paper.right_points,
            bottom: paper.height_points - paper.bottom_points,
        };
        if preview.print().header_format.is_some() {
            content.top += HEADER_FOOTER_FONT_SIZE + HEADER_FOOTER_GAP;
        }
        if preview.print().footer_format.is_some() {
            content.bottom -= HEADER_FOOTER_FONT_SIZE + HEADER_FOOTER_GAP;
        }
        let result = (|| {
            if page_index < report.furniture_pages {
                draw_furniture(hdc, metrics, content, preview, page_index)?;
            } else if page_index < report.furniture_pages + report.plan_pages {
                draw_plan(
                    hdc,
                    metrics,
                    content,
                    preview,
                    page_index - report.furniture_pages,
                )?;
            } else if let Some(image) = preview.view_3d() {
                draw_fitted_rgb_image(
                    hdc,
                    metrics,
                    content,
                    image.width,
                    image.height,
                    &image.rgb8,
                )?;
            }
            draw_header_footer(hdc, metrics, document, page_index)
        })();
        if saved != 0 {
            unsafe {
                windows_sys::Win32::Graphics::Gdi::RestoreDC(hdc, saved);
            }
        }
        result
    }

    fn draw_furniture(
        hdc: HDC,
        metrics: DeviceMetrics,
        rect: PageRect,
        preview: &PrintPreviewDocument,
        page_index: usize,
    ) -> Result<(), NativePrintError> {
        let rows = preview.furniture_rows(page_index);
        let columns = [
            rect.left,
            rect.left + rect.width() * 0.48,
            rect.left + rect.width() * 0.67,
            rect.left + rect.width() * 0.84,
            rect.right,
        ];
        let bottom = (rect.top + TABLE_ROW_HEIGHT * (rows.len() + 1) as f32).min(rect.bottom);
        let black_pen = unsafe { CreatePen(PS_SOLID, metrics.x_length(0.5).max(1), rgb(0, 0, 0)) };
        if black_pen.is_null() {
            return Err(last_spool_error("CreatePen"));
        }
        let old_pen = unsafe { SelectObject(hdc, black_pen) };
        let old_brush = unsafe { SelectObject(hdc, GetStockObject(NULL_BRUSH)) };
        let table = metrics.rect(PageRect { bottom, ..rect });
        unsafe {
            Rectangle(hdc, table.left, table.top, table.right, table.bottom);
        }
        for x in &columns[1..4] {
            let top = metrics.point(Vec2::new(*x, rect.top));
            let bottom_point = metrics.point(Vec2::new(*x, bottom));
            unsafe {
                MoveToEx(hdc, top.x, top.y, null_mut());
                LineTo(hdc, bottom_point.x, bottom_point.y);
            }
        }
        for row in 1..=rows.len() {
            let y = rect.top + row as f32 * TABLE_ROW_HEIGHT;
            let left = metrics.point(Vec2::new(rect.left, y));
            let right = metrics.point(Vec2::new(rect.right, y));
            unsafe {
                MoveToEx(hdc, left.x, left.y, null_mut());
                LineTo(hdc, right.x, right.y);
            }
        }
        unsafe {
            SelectObject(hdc, old_brush);
            SelectObject(hdc, old_pen);
            DeleteObject(black_pen);
        }
        let font = create_font(metrics, 8.0, false, false, 0.0, None)?;
        let old_font = unsafe { SelectObject(hdc, font) };
        unsafe {
            SetBkMode(hdc, TRANSPARENT as i32);
            SetTextColor(hdc, rgb(0, 0, 0));
        }
        for (column, value) in ["Name", "Width", "Depth", "Height"].iter().enumerate() {
            draw_cell_text(
                hdc,
                metrics,
                PageRect {
                    left: columns[column] + 3.0,
                    top: rect.top,
                    right: columns[column + 1] - 3.0,
                    bottom: rect.top + TABLE_ROW_HEIGHT,
                },
                value,
            );
        }
        for (row_index, row) in rows.iter().enumerate() {
            let values = [
                row.name.clone(),
                row.width_text.clone(),
                row.depth_text.clone(),
                row.height_text.clone(),
            ];
            let top = rect.top + TABLE_ROW_HEIGHT * (row_index + 1) as f32;
            for (column, value) in values.iter().enumerate() {
                draw_cell_text(
                    hdc,
                    metrics,
                    PageRect {
                        left: columns[column] + 3.0,
                        top,
                        right: columns[column + 1] - 3.0,
                        bottom: top + TABLE_ROW_HEIGHT,
                    },
                    value,
                );
            }
        }
        unsafe {
            SelectObject(hdc, old_font);
            DeleteObject(font);
        }
        Ok(())
    }

    fn draw_cell_text(hdc: HDC, metrics: DeviceMetrics, rect: PageRect, value: &str) {
        let mut device_rect = metrics.rect(rect);
        let text = wide(value);
        unsafe {
            DrawTextW(
                hdc,
                text.as_ptr(),
                text.len() as i32,
                &mut device_rect,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
            );
        }
    }

    fn draw_plan(
        hdc: HDC,
        metrics: DeviceMetrics,
        rect: PageRect,
        preview: &PrintPreviewDocument,
        page_index: usize,
    ) -> Result<(), NativePrintError> {
        let Some(level) = preview.plan_level(page_index) else {
            return Ok(());
        };
        let bounds = level.bounds_cm;
        let model_width = (bounds.max.x - bounds.min.x).max(0.01);
        let model_height = (bounds.max.y - bounds.min.y).max(0.01);
        let (scale, offset) = if let Some(plan_scale) = preview.print().plan_scale {
            let scale = plan_scale * POINTS_PER_CENTIMETER;
            let Some(tile) = preview.plan_tile(page_index) else {
                return Ok(());
            };
            let center = Vec2::new(
                (rect.width() * tile.columns as f32 - model_width * scale).max(0.0) / 2.0,
                (rect.height() * tile.rows as f32 - model_height * scale).max(0.0) / 2.0,
            );
            (
                scale,
                Vec2::new(
                    rect.left - tile.column as f32 * rect.width() + center.x,
                    rect.top - tile.row as f32 * rect.height() + center.y,
                ) - bounds.min * scale,
            )
        } else {
            let scale = (rect.width() / model_width)
                .min(rect.height() / model_height)
                .max(0.0001);
            (
                scale,
                Vec2::new(
                    rect.left + (rect.width() - model_width * scale) / 2.0,
                    rect.top + (rect.height() - model_height * scale) / 2.0,
                ) - bounds.min * scale,
            )
        };
        let clip = metrics.rect(rect);
        let saved = unsafe { SaveDC(hdc) };
        unsafe {
            IntersectClipRect(hdc, clip.left, clip.top, clip.right, clip.bottom);
        }
        if let Some(background) = level.plan.background_image() {
            let top_left = offset + background.image.top_left_cm * scale;
            let width = background.image.width_px as f32 * background.image.pixel_scale_cm * scale;
            let height =
                background.image.height_px as f32 * background.image.pixel_scale_cm * scale;
            let rgb8 = flatten_rgba(&background.image.rgba8, background.image.opacity);
            draw_rgb_image(
                hdc,
                metrics,
                PageRect {
                    left: top_left.x,
                    top: top_left.y,
                    right: top_left.x + width,
                    bottom: top_left.y + height,
                },
                background.image.width_px,
                background.image.height_px,
                &rgb8,
            )?;
        }
        for primitive in level.plan.primitives() {
            if !printable_style_role(primitive.style.role) {
                continue;
            }
            if let (Some(fill), PrimitiveGeometry::Polygon { points_cm }) =
                (&primitive.style.raster_fill, &primitive.geometry)
            {
                draw_raster_fill(
                    hdc,
                    metrics,
                    rect,
                    points_cm,
                    primitive.style.fill,
                    fill,
                    scale,
                    offset,
                )?;
                let mut outline = primitive.clone();
                outline.style.fill = None;
                outline.style.raster_fill = None;
                draw_primitive(hdc, metrics, &outline, scale, offset)?;
            } else {
                draw_primitive(hdc, metrics, primitive, scale, offset)?;
            }
        }
        if saved != 0 {
            unsafe {
                windows_sys::Win32::Graphics::Gdi::RestoreDC(hdc, saved);
            }
        }
        Ok(())
    }

    /// Floor textures, wall patterns and furniture icons. Printer drivers
    /// can't be trusted with alpha blending, so each fill is composited on the
    /// CPU over its own background colour (or the paper, like Java's opaque
    /// print) and drawn clipped to its outline.
    #[allow(clippy::too_many_arguments)]
    fn draw_raster_fill(
        hdc: HDC,
        metrics: DeviceMetrics,
        clip: PageRect,
        points_cm: &[Vec2],
        background: Option<Color>,
        fill: &PlanRasterFill,
        scale: f32,
        offset: Vec2,
    ) -> Result<(), NativePrintError> {
        let page_points = points_cm
            .iter()
            .map(|point| offset + *point * scale)
            .collect::<Vec<_>>();
        let Some(raster) = rasterize_fill(
            &page_points,
            (
                Vec2::new(clip.left, clip.top),
                Vec2::new(clip.right, clip.bottom),
            ),
            background,
            fill,
            (scale, offset),
            metrics.dpi_x.min(metrics.dpi_y).min(RASTER_FILL_DPI),
        ) else {
            return Ok(());
        };
        let device_points = page_points
            .iter()
            .map(|point| metrics.point(*point))
            .collect::<Vec<_>>();
        let saved = unsafe { SaveDC(hdc) };
        let clipped = unsafe {
            BeginPath(hdc) != 0
                && Polygon(hdc, device_points.as_ptr(), device_points.len() as i32) != 0
                && EndPath(hdc) != 0
                && SelectClipPath(hdc, RGN_AND) != 0
        };
        let result = if clipped {
            draw_rgb_image(
                hdc,
                metrics,
                PageRect {
                    left: raster.min_points.x,
                    top: raster.min_points.y,
                    right: raster.max_points.x,
                    bottom: raster.max_points.y,
                },
                raster.width,
                raster.height,
                &raster.rgb8,
            )
        } else {
            Err(last_spool_error("SelectClipPath"))
        };
        if saved != 0 {
            unsafe {
                windows_sys::Win32::Graphics::Gdi::RestoreDC(hdc, saved);
            }
        }
        result
    }

    fn draw_primitive(
        hdc: HDC,
        metrics: DeviceMetrics,
        primitive: &DrawPrimitive,
        scale: f32,
        offset: Vec2,
    ) -> Result<(), NativePrintError> {
        let map = |point: Vec2| metrics.point(offset + point * scale);
        if let PrimitiveGeometry::Text {
            position_cm,
            angle_radians,
            ..
        } = &primitive.geometry
        {
            if let Some(style) = &primitive.style.text {
                draw_plan_text(
                    hdc,
                    metrics,
                    map(*position_cm),
                    *angle_radians,
                    style,
                    scale,
                )?;
            }
            return Ok(());
        }

        let pen = if let Some(stroke) = &primitive.style.stroke {
            let style = if stroke.dash_pattern_cm.is_empty() {
                PS_SOLID
            } else {
                PS_DASH
            };
            unsafe {
                CreatePen(
                    style,
                    metrics.x_length(stroke.width_cm * scale).max(1),
                    color_ref(stroke.color),
                )
            }
        } else {
            null_mut()
        };
        let brush = primitive
            .style
            .fill
            .map(|color| unsafe { CreateSolidBrush(color_ref(color)) })
            .unwrap_or(null_mut());
        if primitive.style.stroke.is_some() && pen.is_null() {
            return Err(last_spool_error("CreatePen"));
        }
        if primitive.style.fill.is_some() && brush.is_null() {
            if !pen.is_null() {
                unsafe {
                    DeleteObject(pen);
                }
            }
            return Err(last_spool_error("CreateSolidBrush"));
        }
        let old_pen = unsafe {
            SelectObject(
                hdc,
                if pen.is_null() {
                    GetStockObject(NULL_PEN)
                } else {
                    pen
                },
            )
        };
        let old_brush = unsafe {
            SelectObject(
                hdc,
                if brush.is_null() {
                    GetStockObject(NULL_BRUSH)
                } else {
                    brush
                },
            )
        };
        match &primitive.geometry {
            PrimitiveGeometry::Line { from_cm, to_cm } => {
                let points = [map(*from_cm), map(*to_cm)];
                unsafe {
                    Polyline(hdc, points.as_ptr(), points.len() as i32);
                }
            }
            PrimitiveGeometry::Polyline { points_cm, closed } => {
                let mut points = points_cm
                    .iter()
                    .map(|point| map(*point))
                    .collect::<Vec<_>>();
                if *closed && !points.is_empty() {
                    points.push(points[0]);
                }
                if points.len() >= 2 {
                    unsafe {
                        Polyline(hdc, points.as_ptr(), points.len() as i32);
                    }
                }
            }
            PrimitiveGeometry::Polygon { points_cm } => {
                let points = points_cm
                    .iter()
                    .map(|point| map(*point))
                    .collect::<Vec<_>>();
                if points.len() >= 3 {
                    unsafe {
                        Polygon(hdc, points.as_ptr(), points.len() as i32);
                    }
                }
            }
            PrimitiveGeometry::Circle {
                center_cm,
                radius_cm,
            } => {
                let center = map(*center_cm);
                let radius_x = metrics.x_length(radius_cm * scale).abs();
                let radius_y = metrics.y_length(radius_cm * scale).abs();
                unsafe {
                    Ellipse(
                        hdc,
                        center.x - radius_x,
                        center.y - radius_y,
                        center.x + radius_x,
                        center.y + radius_y,
                    );
                }
            }
            PrimitiveGeometry::Text { .. } => {}
        }
        unsafe {
            SelectObject(hdc, old_brush);
            SelectObject(hdc, old_pen);
            if !brush.is_null() {
                DeleteObject(brush);
            }
            if !pen.is_null() {
                DeleteObject(pen);
            }
        }
        Ok(())
    }

    fn draw_plan_text(
        hdc: HDC,
        metrics: DeviceMetrics,
        anchor: POINT,
        angle_radians: f32,
        style: &TextStyle,
        scale: f32,
    ) -> Result<(), NativePrintError> {
        let font = create_font(
            metrics,
            style.size_cm * scale,
            style.bold,
            style.italic,
            angle_radians,
            style.font_name.as_deref(),
        )?;
        let old_font = unsafe { SelectObject(hdc, font) };
        let old_alignment = unsafe { SetTextAlign(hdc, TA_LEFT | TA_BASELINE) };
        unsafe {
            SetBkMode(hdc, TRANSPARENT as i32);
            SetTextColor(hdc, color_ref(style.color));
        }
        let cosine = angle_radians.cos();
        let sine = angle_radians.sin();
        for line in style.layout.lines.iter().rev() {
            let local = line.baseline * scale;
            let x_points = cosine * local.x - sine * local.y;
            let y_points = sine * local.x + cosine * local.y;
            let text = wide(&line.value);
            unsafe {
                windows_sys::Win32::Graphics::Gdi::TextOutW(
                    hdc,
                    anchor.x + metrics.x_length(x_points),
                    anchor.y + metrics.y_length(y_points),
                    text.as_ptr(),
                    text.len() as i32,
                );
            }
        }
        unsafe {
            SetTextAlign(hdc, old_alignment);
            SelectObject(hdc, old_font);
            DeleteObject(font);
        }
        Ok(())
    }

    fn draw_rgb_image(
        hdc: HDC,
        metrics: DeviceMetrics,
        rect: PageRect,
        width: u32,
        height: u32,
        rgb8: &[u8],
    ) -> Result<(), NativePrintError> {
        if width == 0 || height == 0 || rgb8.len() != width as usize * height as usize * 3 {
            return Ok(());
        }
        let target = metrics.rect(rect);
        let (bgr, stride) = rgb_to_top_down_bgr(width, height, rgb8);
        let bitmap = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width as i32,
                biHeight: -(height as i32),
                biPlanes: 1,
                biBitCount: 24,
                biCompression: BI_RGB,
                biSizeImage: stride.saturating_mul(height as usize) as u32,
                ..BITMAPINFOHEADER::default()
            },
            ..BITMAPINFO::default()
        };
        let copied = unsafe {
            StretchDIBits(
                hdc,
                target.left,
                target.top,
                target.right - target.left,
                target.bottom - target.top,
                0,
                0,
                width as i32,
                height as i32,
                bgr.as_ptr().cast::<c_void>(),
                &bitmap,
                DIB_RGB_COLORS,
                SRCCOPY,
            )
        };
        if copied == GDI_ERROR {
            Err(last_spool_error("StretchDIBits"))
        } else {
            Ok(())
        }
    }

    fn draw_fitted_rgb_image(
        hdc: HDC,
        metrics: DeviceMetrics,
        rect: PageRect,
        width: u32,
        height: u32,
        rgb8: &[u8],
    ) -> Result<(), NativePrintError> {
        if width == 0 || height == 0 {
            return Ok(());
        }
        let scale = (rect.width() / width as f32).min(rect.height() / height as f32);
        let image_width = width as f32 * scale;
        let image_height = height as f32 * scale;
        let left = rect.left + (rect.width() - image_width) / 2.0;
        let top = rect.top + (rect.height() - image_height) / 2.0;
        draw_rgb_image(
            hdc,
            metrics,
            PageRect {
                left,
                top,
                right: left + image_width,
                bottom: top + image_height,
            },
            width,
            height,
            rgb8,
        )
    }

    fn draw_header_footer(
        hdc: HDC,
        metrics: DeviceMetrics,
        document: &NativePrintDocument,
        page_index: usize,
    ) -> Result<(), NativePrintError> {
        let preview = &document.preview;
        let paper = preview.paper();
        let scale = effective_plan_scale(preview);
        let plan_scale = format!("1/{:.0}", 1.0 / scale.max(f32::EPSILON));
        let font = create_font(metrics, HEADER_FOOTER_FONT_SIZE, false, false, 0.0, None)?;
        let old_font = unsafe { SelectObject(hdc, font) };
        unsafe {
            SetBkMode(hdc, TRANSPARENT as i32);
            SetTextColor(hdc, rgb(0, 0, 0));
        }
        if let Some(template) = &preview.print().header_format {
            let text = expand_header_footer(
                template,
                document,
                &plan_scale,
                page_index + 1,
                preview.report().page_count,
            );
            draw_centered_text(
                hdc,
                metrics,
                PageRect {
                    left: paper.left_points,
                    top: paper.top_points,
                    right: paper.width_points - paper.right_points,
                    bottom: paper.top_points + HEADER_FOOTER_FONT_SIZE + HEADER_FOOTER_GAP,
                },
                &text,
            );
        }
        if let Some(template) = &preview.print().footer_format {
            let text = expand_header_footer(
                template,
                document,
                &plan_scale,
                page_index + 1,
                preview.report().page_count,
            );
            draw_centered_text(
                hdc,
                metrics,
                PageRect {
                    left: paper.left_points,
                    top: paper.height_points
                        - paper.bottom_points
                        - HEADER_FOOTER_FONT_SIZE
                        - HEADER_FOOTER_GAP,
                    right: paper.width_points - paper.right_points,
                    bottom: paper.height_points - paper.bottom_points,
                },
                &text,
            );
        }
        unsafe {
            SelectObject(hdc, old_font);
            DeleteObject(font);
        }
        Ok(())
    }

    fn draw_centered_text(hdc: HDC, metrics: DeviceMetrics, rect: PageRect, value: &str) {
        let mut device_rect = metrics.rect(rect);
        let text = wide(value);
        unsafe {
            DrawTextW(
                hdc,
                text.as_ptr(),
                text.len() as i32,
                &mut device_rect,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
            );
        }
    }

    fn effective_plan_scale(preview: &PrintPreviewDocument) -> f32 {
        if let Some(scale) = preview.print().plan_scale {
            return scale;
        }
        let paper = preview.paper();
        let mut width = paper.width_points - paper.left_points - paper.right_points;
        let mut height = paper.height_points - paper.top_points - paper.bottom_points;
        if preview.print().header_format.is_some() {
            height -= HEADER_FOOTER_FONT_SIZE + HEADER_FOOTER_GAP;
        }
        if preview.print().footer_format.is_some() {
            height -= HEADER_FOOTER_FONT_SIZE + HEADER_FOOTER_GAP;
        }
        width = width.max(0.01);
        height = height.max(0.01);
        let bounds = preview.plan_bounds_cm();
        (width / ((bounds.max.x - bounds.min.x).max(0.01) * POINTS_PER_CENTIMETER))
            .min(height / ((bounds.max.y - bounds.min.y).max(0.01) * POINTS_PER_CENTIMETER))
    }

    fn expand_header_footer(
        template: &str,
        document: &NativePrintDocument,
        plan_scale: &str,
        page_number: usize,
        page_count: usize,
    ) -> String {
        let mut output = String::with_capacity(template.len());
        let mut chars = template.chars().peekable();
        while let Some(character) = chars.next() {
            if character != '$' {
                output.push(character);
                continue;
            }
            if chars.peek() == Some(&'$') {
                chars.next();
                output.push('$');
                continue;
            }
            let mut variable = String::new();
            while chars
                .peek()
                .is_some_and(|character| character.is_ascii_alphanumeric())
            {
                variable.push(chars.next().expect("peeked character"));
            }
            let replacement = match variable.as_str() {
                "pageNumber" => page_number.to_string(),
                "pageCount" => page_count.to_string(),
                "planScale" => plan_scale.to_owned(),
                "date" => document.date_text.clone(),
                "time" => document.time_text.clone(),
                "name" => document.home_presentation_name.clone(),
                "file" => document.home_file_name.clone(),
                "level" => document.level_name.clone(),
                _ => {
                    output.push('$');
                    output.push_str(&variable);
                    continue;
                }
            };
            output.push_str(&replacement);
        }
        output
    }

    fn printable_style_role(role: StyleRole) -> bool {
        !matches!(
            role,
            StyleRole::GridMinor
                | StyleRole::GridMajor
                | StyleRole::SelectionOutline
                | StyleRole::SelectionPoint
                | StyleRole::HandleRotation
                | StyleRole::HandleElevation
                | StyleRole::HandleResize
                | StyleRole::HandleHeight
                | StyleRole::HandleArcExtent
                | StyleRole::HandleMoveText
                | StyleRole::HandleRotateText
                | StyleRole::AlignmentFeedback
                | StyleRole::SnapPointFeedback
                | StyleRole::AngleFeedback
                | StyleRole::SelectionRectangle
        )
    }

    fn create_font(
        metrics: DeviceMetrics,
        size_points: f32,
        bold: bool,
        italic: bool,
        angle_radians: f32,
        family: Option<&str>,
    ) -> Result<*mut c_void, NativePrintError> {
        let family = wide_null(family.unwrap_or("Tahoma"));
        let escapement = (-angle_radians.to_degrees() * 10.0).round() as i32;
        let font = unsafe {
            CreateFontW(
                -metrics.y_length(size_points).max(1),
                0,
                escapement,
                escapement,
                if bold { FW_BOLD } else { FW_NORMAL } as i32,
                u32::from(italic),
                0,
                0,
                DEFAULT_CHARSET as u32,
                OUT_TT_PRECIS as u32,
                CLIP_DEFAULT_PRECIS as u32,
                ANTIALIASED_QUALITY as u32,
                (DEFAULT_PITCH | FF_DONTCARE) as u32,
                family.as_ptr(),
            )
        };
        if font.is_null() {
            Err(last_spool_error("CreateFontW"))
        } else {
            Ok(font)
        }
    }

    fn apply_page_setup(
        handle: HGLOBAL,
        print: &sh3d_core::HomePrint,
    ) -> Result<(), NativePrintError> {
        if handle.is_null() {
            return Err(NativePrintError::Dialog(
                "the default printer didn't return a DEVMODE".to_owned(),
            ));
        }
        let pointer = unsafe { GlobalLock(handle) }.cast::<DEVMODEW>();
        if pointer.is_null() {
            return Err(last_spool_error("GlobalLock(DEVMODE)"));
        }
        unsafe {
            let mode = &mut *pointer;
            mode.dmFields |= DM_ORIENTATION | DM_PAPERSIZE | DM_PAPERLENGTH | DM_PAPERWIDTH;
            let fields = &mut mode.Anonymous1.Anonymous1;
            fields.dmOrientation = match print.paper_orientation {
                PaperOrientation::Portrait => DMORIENT_PORTRAIT as i16,
                PaperOrientation::Landscape | PaperOrientation::ReverseLandscape => {
                    DMORIENT_LANDSCAPE as i16
                }
            };
            fields.dmPaperSize = 0;
            fields.dmPaperWidth = points_to_tenths_mm(print.paper_width);
            fields.dmPaperLength = points_to_tenths_mm(print.paper_height);
            GlobalUnlock(handle);
        }
        Ok(())
    }

    fn normalize_driver_copies(bytes: &mut [u8]) {
        if bytes.len() < size_of::<DEVMODEW>() {
            return;
        }
        let mut aligned = aligned_bytes(bytes);
        let mode = unsafe { &mut *aligned.as_mut_ptr().cast::<DEVMODEW>() };
        mode.dmFields &= !(DM_COPIES | DM_COLLATE);
        mode.Anonymous1.Anonymous1.dmCopies = 1;
        mode.dmCollate = DMCOLLATE_FALSE;
        unsafe {
            copy_nonoverlapping(
                aligned.as_ptr().cast::<u8>(),
                bytes.as_mut_ptr(),
                bytes.len(),
            );
        }
    }

    fn copy_device_mode(handle: HGLOBAL) -> Result<Vec<u8>, NativePrintError> {
        if handle.is_null() {
            return Err(NativePrintError::Dialog(
                "the print dialog didn't return a DEVMODE".to_owned(),
            ));
        }
        let pointer = unsafe { GlobalLock(handle) }.cast::<DEVMODEW>();
        if pointer.is_null() {
            return Err(last_spool_error("GlobalLock(DEVMODE)"));
        }
        let length =
            unsafe { usize::from((*pointer).dmSize) + usize::from((*pointer).dmDriverExtra) };
        let bytes = unsafe { slice::from_raw_parts(pointer.cast::<u8>(), length) }.to_vec();
        unsafe {
            GlobalUnlock(handle);
        }
        Ok(bytes)
    }

    fn read_device_name(handle: HGLOBAL) -> Result<String, NativePrintError> {
        if handle.is_null() {
            return Err(NativePrintError::Dialog(
                "the print dialog didn't return DEVNAMES".to_owned(),
            ));
        }
        let pointer = unsafe { GlobalLock(handle) }.cast::<DEVNAMES>();
        if pointer.is_null() {
            return Err(last_spool_error("GlobalLock(DEVNAMES)"));
        }
        let offset = unsafe { (*pointer).wDeviceOffset as usize };
        let name = unsafe { wide_ptr_to_string(pointer.cast::<u16>().add(offset)) }
            .ok_or_else(|| NativePrintError::Dialog("the selected printer has no name".to_owned()));
        unsafe {
            GlobalUnlock(handle);
        }
        name
    }

    struct DialogResources {
        dev_mode: HGLOBAL,
        dev_names: HGLOBAL,
        hdc: HDC,
    }

    struct ComApartment;

    impl ComApartment {
        fn initialize() -> Result<Self, NativePrintError> {
            let result = unsafe { CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) };
            if result < 0 {
                Err(NativePrintError::Dialog(format!(
                    "CoInitializeEx returned HRESULT 0x{:08X}",
                    result as u32
                )))
            } else {
                Ok(Self)
            }
        }
    }

    impl Drop for ComApartment {
        fn drop(&mut self) {
            unsafe {
                CoUninitialize();
            }
        }
    }

    impl Drop for DialogResources {
        fn drop(&mut self) {
            unsafe {
                if !self.hdc.is_null() {
                    DeleteDC(self.hdc);
                }
                if !self.dev_mode.is_null() {
                    GlobalFree(self.dev_mode);
                }
                if !self.dev_names.is_null() {
                    GlobalFree(self.dev_names);
                }
            }
        }
    }

    struct PrinterDc(HDC);

    impl Drop for PrinterDc {
        fn drop(&mut self) {
            unsafe {
                DeleteDC(self.0);
            }
        }
    }

    fn aligned_bytes(bytes: &[u8]) -> Vec<usize> {
        let mut aligned = vec![0usize; bytes.len().div_ceil(size_of::<usize>())];
        if !bytes.is_empty() {
            unsafe {
                copy_nonoverlapping(
                    bytes.as_ptr(),
                    aligned.as_mut_ptr().cast::<u8>(),
                    bytes.len(),
                );
            }
        }
        aligned
    }

    fn points_to_tenths_mm(points: f32) -> i16 {
        (points * 254.0 / 72.0).round().clamp(1.0, i16::MAX as f32) as i16
    }

    fn rgb(red: u8, green: u8, blue: u8) -> u32 {
        u32::from(red) | (u32::from(green) << 8) | (u32::from(blue) << 16)
    }

    fn color_ref(color: Color) -> u32 {
        rgb(
            ((color.0 >> 16) & 0xFF) as u8,
            ((color.0 >> 8) & 0xFF) as u8,
            (color.0 & 0xFF) as u8,
        )
    }

    fn flatten_rgba(rgba: &[u8], opacity: f32) -> Vec<u8> {
        rgba.chunks_exact(4)
            .flat_map(|pixel| {
                let alpha = (f32::from(pixel[3]) / 255.0 * opacity.clamp(0.0, 1.0)).clamp(0.0, 1.0);
                [
                    (f32::from(pixel[0]) * alpha + 255.0 * (1.0 - alpha)).round() as u8,
                    (f32::from(pixel[1]) * alpha + 255.0 * (1.0 - alpha)).round() as u8,
                    (f32::from(pixel[2]) * alpha + 255.0 * (1.0 - alpha)).round() as u8,
                ]
            })
            .collect()
    }

    fn rgb_to_top_down_bgr(width: u32, height: u32, rgb8: &[u8]) -> (Vec<u8>, usize) {
        let row = width as usize * 3;
        let stride = (row + 3) & !3;
        let mut bgr = vec![0; stride * height as usize];
        for y in 0..height as usize {
            for x in 0..width as usize {
                let source = (y * width as usize + x) * 3;
                let target = y * stride + x * 3;
                bgr[target] = rgb8[source + 2];
                bgr[target + 1] = rgb8[source + 1];
                bgr[target + 2] = rgb8[source];
            }
        }
        (bgr, stride)
    }

    fn wide(value: &str) -> Vec<u16> {
        value.encode_utf16().collect()
    }

    fn wide_null(value: &str) -> Vec<u16> {
        value.encode_utf16().chain(std::iter::once(0)).collect()
    }

    unsafe fn wide_ptr_to_string(pointer: *const u16) -> Option<String> {
        if pointer.is_null() {
            return None;
        }
        let mut length = 0;
        while unsafe { *pointer.add(length) } != 0 {
            length += 1;
        }
        Some(String::from_utf16_lossy(unsafe {
            slice::from_raw_parts(pointer, length)
        }))
    }

    fn wide_slice_to_string(buffer: &[u16]) -> String {
        let length = buffer
            .iter()
            .position(|character| *character == 0)
            .unwrap_or(buffer.len());
        String::from_utf16_lossy(&buffer[..length])
    }

    fn dialog_error(operation: &str) -> NativePrintError {
        let code = unsafe { CommDlgExtendedError() };
        NativePrintError::Dialog(format!(
            "{operation} failed with common-dialog error 0x{code:08X}"
        ))
    }

    fn last_spool_error(operation: &str) -> NativePrintError {
        NativePrintError::Spool(format!("{operation}: {}", std::io::Error::last_os_error()))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use glam::Vec2;
    #[cfg(windows)]
    use sh3d_core::HomePieceOfFurniture;
    use sh3d_core::{HomePrint, PaperOrientation};
    #[cfg(windows)]
    use sh3d_export::PdfRasterPage;
    use sh3d_export::PdfReport;
    use sh3d_render::{ModelRect, PlanDisplayList};

    use super::*;

    fn selection() -> NativePrintSelection {
        NativePrintSelection::for_printer("Printer")
    }

    #[test]
    fn raster_fills_composite_over_their_background_within_the_page() {
        use std::sync::Arc;

        let fill = |repeat, tint| PlanRasterFill {
            image: Arc::new(sh3d_render::PlanRasterImage::from_rgba8(
                "tile".to_owned(),
                2,
                1,
                vec![255, 0, 0, 255, 0, 0, 255, 0],
            )),
            origin_cm: Vec2::ZERO,
            x_axis_cm: Vec2::new(10.0, 0.0),
            y_axis_cm: Vec2::new(0.0, 10.0),
            repeat,
            opacity: 1.0,
            interpolation: sh3d_render::ImageInterpolation::Bilinear,
            tint,
        };
        let square = [
            Vec2::ZERO,
            Vec2::new(20.0, 0.0),
            Vec2::new(20.0, 10.0),
            Vec2::new(0.0, 10.0),
        ];
        let page = (Vec2::splat(-100.0), Vec2::splat(100.0));
        // 1 cm = 1 pt and 72 dpi: one pixel per model centimetre.
        let raster = rasterize_fill(
            &square,
            page,
            Some(Color::FURNITURE),
            &fill(RasterRepeat::Repeat, None),
            (1.0, Vec2::ZERO),
            72.0,
        )
        .unwrap();
        assert_eq!((raster.width, raster.height), (20, 10));
        let pixel = |x: usize| &raster.rgb8[x * 3..x * 3 + 3];
        assert_eq!(pixel(0), [255, 0, 0]);
        assert_eq!(
            pixel(5),
            [0xF5, 0xF5, 0xF5],
            "transparent texels show the fill"
        );
        assert_eq!(pixel(10), [255, 0, 0], "repeat restarts the tile");

        let clamped = rasterize_fill(
            &square,
            page,
            None,
            &fill(RasterRepeat::Clamp, Some(Color(0xFF80_0000))),
            (1.0, Vec2::ZERO),
            72.0,
        )
        .unwrap();
        assert_eq!(&clamped.rgb8[..3], [128, 0, 0], "tint multiplies the texel");
        assert_eq!(
            &clamped.rgb8[15 * 3..16 * 3],
            [255, 255, 255],
            "paper outside a clamped image"
        );

        let clipped = rasterize_fill(
            &square,
            (Vec2::ZERO, Vec2::new(5.0, 5.0)),
            None,
            &fill(RasterRepeat::Repeat, None),
            (1.0, Vec2::ZERO),
            72.0,
        )
        .unwrap();
        assert_eq!((clipped.width, clipped.height), (5, 5));
        assert!(
            rasterize_fill(
                &square,
                (Vec2::splat(50.0), Vec2::splat(60.0)),
                None,
                &fill(RasterRepeat::Repeat, None),
                (1.0, Vec2::ZERO),
                72.0,
            )
            .is_none()
        );
    }

    fn document() -> NativePrintDocument {
        let mut home = Home::default();
        home.print = Some(HomePrint {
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
            view_3d_printed: false,
            plan_scale: None,
            header_format: None,
            footer_format: None,
        });
        let report = PdfReport {
            bytes: Vec::new(),
            page_count: 1,
            furniture_pages: 0,
            plan_pages: 1,
            view_3d_pages: 0,
            warnings: Vec::new(),
        };
        let preview = PrintPreviewDocument::new(
            &home,
            report,
            PlanDisplayList::default(),
            ModelRect::new(Vec2::ZERO, Vec2::splat(100.0)),
            None,
        );
        NativePrintDocument::new(
            &home,
            None,
            preview,
            "Test".to_owned(),
            "2026-01-01".to_owned(),
            "12:00".to_owned(),
        )
    }

    #[cfg(windows)]
    fn smoke_document() -> NativePrintDocument {
        let mut home = Home::default();
        home.furniture.push(HomePieceOfFurniture::new(
            "chair", "Chair", 45.0, 50.0, 85.0,
        ));
        home.print = Some(HomePrint {
            paper_orientation: PaperOrientation::Portrait,
            paper_width: 612.0,
            paper_height: 792.0,
            paper_top_margin: 36.0,
            paper_left_margin: 36.0,
            paper_bottom_margin: 36.0,
            paper_right_margin: 36.0,
            furniture_printed: true,
            plan_printed: false,
            printed_level_ids: None,
            view_3d_printed: true,
            plan_scale: None,
            header_format: Some("$name — $pageNumber/$pageCount".to_owned()),
            footer_format: Some("$date $time".to_owned()),
        });
        let report = PdfReport {
            bytes: Vec::new(),
            page_count: 2,
            furniture_pages: 1,
            plan_pages: 0,
            view_3d_pages: 1,
            warnings: Vec::new(),
        };
        let raster =
            PdfRasterPage::new(2, 2, vec![255, 0, 0, 0, 255, 0, 0, 0, 255, 255, 255, 255]).unwrap();
        let preview = PrintPreviewDocument::new(
            &home,
            report,
            PlanDisplayList::default(),
            ModelRect::new(Vec2::ZERO, Vec2::splat(100.0)),
            Some(raster),
        );
        NativePrintDocument::new(
            &home,
            None,
            preview,
            "Sweet Home 3D native print smoke".to_owned(),
            "2026-01-01".to_owned(),
            "12:00".to_owned(),
        )
    }

    #[test]
    fn page_ranges_copies_and_collation_are_applied_before_spooling() {
        let collated = NativePrintSelection {
            page_ranges: vec![
                PrintPageRange { from: 2, to: 3 },
                PrintPageRange { from: 5, to: 5 },
            ],
            copies: 2,
            collate: true,
            ..selection()
        };
        assert_eq!(collated.selected_page_indices(5), [1, 2, 4, 1, 2, 4]);
        let uncollated = NativePrintSelection {
            collate: false,
            ..collated
        };
        assert_eq!(uncollated.selected_page_indices(5), [1, 1, 2, 2, 4, 4]);
    }

    #[test]
    fn invalid_and_overlapping_ranges_are_clamped_to_printable_page_bounds() {
        let selection = NativePrintSelection {
            page_ranges: vec![
                PrintPageRange { from: 0, to: 2 },
                PrintPageRange { from: 2, to: 99 },
            ],
            copies: 0,
            collate: true,
            ..selection()
        };
        assert_eq!(selection.selected_page_indices(3), [0, 1, 2]);
        assert!(selection.selected_page_indices(0).is_empty());
    }

    struct MockBackend {
        submissions: Mutex<Vec<(String, Vec<usize>)>>,
    }

    impl PrinterBackend for MockBackend {
        fn installed_printers(&self) -> Result<Vec<String>, NativePrintError> {
            Ok(vec!["Mock".to_owned()])
        }

        fn default_printer(&self) -> Result<Option<String>, NativePrintError> {
            Ok(Some("Mock".to_owned()))
        }

        fn submit(
            &self,
            document: &NativePrintDocument,
            selection: &NativePrintSelection,
            _cancellation: &AtomicBool,
        ) -> Result<NativePrintReceipt, NativePrintError> {
            let pages = selection.selected_page_indices(document.preview().report().page_count);
            self.submissions
                .lock()
                .unwrap()
                .push((selection.printer_name.clone(), pages.clone()));
            Ok(NativePrintReceipt {
                printer_name: selection.printer_name.clone(),
                job_id: 42,
                page_count: pages.len(),
            })
        }
    }

    #[test]
    fn backend_is_mockable_without_touching_the_operating_system() {
        let backend = MockBackend {
            submissions: Mutex::new(Vec::new()),
        };
        let receipt =
            submit_with_backend(&backend, &document(), &selection(), &AtomicBool::new(false))
                .unwrap();
        assert_eq!(receipt.job_id, 42);
        assert_eq!(
            *backend.submissions.lock().unwrap(),
            vec![("Printer".to_owned(), vec![0])]
        );
    }

    #[test]
    fn cancellation_prevents_a_mock_backend_submission() {
        let backend = MockBackend {
            submissions: Mutex::new(Vec::new()),
        };
        let cancellation = AtomicBool::new(true);
        assert!(matches!(
            submit_with_backend(&backend, &document(), &selection(), &cancellation),
            Err(NativePrintError::Cancelled)
        ));
        assert!(backend.submissions.lock().unwrap().is_empty());
    }

    #[test]
    fn device_coordinates_use_printer_dpi_and_physical_printable_offsets() {
        assert_eq!(points_to_device(72.0, 600.0, 150), 450);
        assert_eq!(points_to_device(36.0, 300.0, 75), 75);
        assert_eq!(points_to_device(0.0, 600.0, 150), -150);
    }

    #[cfg(windows)]
    #[test]
    fn windows_enumeration_includes_the_default_printer() {
        let printers = installed_printers().unwrap();
        if let Some(default) = default_printer().unwrap() {
            assert!(
                printers
                    .iter()
                    .any(|printer| printer.eq_ignore_ascii_case(&default)),
                "default printer {default:?} missing from {printers:?}"
            );
        }
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "submits vector and raster pages to Microsoft Print to PDF"]
    fn microsoft_print_to_pdf_smoke_is_direct_and_noninteractive() {
        let Some(printer) = installed_printers()
            .unwrap()
            .into_iter()
            .find(|printer| printer.eq_ignore_ascii_case("Microsoft Print to PDF"))
        else {
            return;
        };
        let output = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join(format!("native-print-smoke-{}.pdf", std::process::id()));
        std::fs::create_dir_all(output.parent().unwrap()).unwrap();
        let _ = std::fs::remove_file(&output);
        let selection = NativePrintSelection::for_printer(printer).with_output_path(output.clone());
        let receipt =
            submit_native_print(&smoke_document(), &selection, &AtomicBool::new(false)).unwrap();
        assert_eq!(receipt.page_count, 2);
        let bytes = std::fs::read(&output).unwrap();
        assert!(bytes.starts_with(b"%PDF"));
        std::fs::remove_file(output).unwrap();
    }

    #[test]
    fn oracle_uses_printer_job_dialog_print_and_selection_restoration() {
        let source = include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../sweethome3d-code-r9047-trunk/SweetHome3D/src/com/eteks/",
            "sweethome3d/swing/HomePane.java"
        ));
        for fragment in [
            "final PrinterJob printerJob = PrinterJob.getPrinterJob();",
            "printerJob.setPrintable(new HomePrintableComponent",
            "if (printerJob.printDialog())",
            "printerJob.print();",
            "home.setSelectedItems(selectedItems);",
        ] {
            assert!(source.contains(fragment), "missing {fragment}");
        }
        let implementation = include_str!("native_print.rs");
        for direct_api in [
            "PrintDlgExW",
            "EnumPrintersW",
            "GetDefaultPrinterW",
            "StartDocW",
            "StartPage",
            "EndPage",
            "EndDoc",
            "AbortDoc",
            "StretchDIBits",
        ] {
            assert!(
                implementation.contains(direct_api),
                "missing direct Windows API {direct_api}"
            );
        }
        let production = implementation
            .split("#[cfg(test)]")
            .next()
            .expect("production module");
        assert!(!production.contains("Verb PrintTo"));
        assert!(!production.contains("printto"));
    }
}
