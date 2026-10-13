use eframe::egui::{
    self, Align2, Color32, FontId, Pos2, Rect, Response, Sense, Stroke, StrokeKind, TextureHandle,
    Vec2,
};
use sh3d_app::theme;
use sh3d_catalog::CatalogItem;
use sh3d_core::{ContentProperty, HomePieceOfFurniture};
use sh3d_render::{FurniturePlanView, PlanAssetCache, PlanContentSource, PlanRasterImage};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, mpsc},
    thread,
};

use crate::{
    catalog_icons::{IconGlyph, normalize, paint_glyph},
    plan_drop::CatalogDragPayload,
    selection_background, selection_foreground, text_foreground,
};

pub(crate) const CATEGORY_ROW_HEIGHT: f32 = 28.0;
pub(crate) const FILTER_HEADER_HEIGHT: f32 = 26.0;
pub(crate) const NAV_HEADER_HEIGHT: f32 = 28.0;
pub(crate) const FOOTER_HEIGHT: f32 = 22.0;
/// Duration of the drill-in / drill-out slide, matching the reference design's
/// `0.28s` view transition.
pub(crate) const SLIDE_DURATION: f32 = 0.28;
const ITEM_ROW_HEIGHT: f32 = 34.0;
const ITEM_ICON_SIZE: f32 = 32.0;
const CATEGORY_ICON_SIZE: f32 = 20.0;
const TOOLTIP_ICON_SIZE: f32 = 128.0;
const MAX_TEXTURE_UPLOADS_PER_FRAME: usize = 4;
/// Upper bound on decoded icons kept alive at once. Reached only by a very
/// large home plus a fully expanded catalog; the cache is then dropped whole
/// rather than evicted piecewise, because refilling it is a background job.
const MAX_CACHED_ICONS: usize = 4_096;

/// Chrome colours of the catalog/furniture card, read from the active theme so
/// the sidebar follows the window instead of pinning the light palette.
pub(crate) fn sidebar_border() -> Color32 {
    theme::palette().border
}
/// Hairline under a category row: a softened card border, so a long list reads
/// as one surface rather than a stack of boxes.
pub(crate) fn sidebar_row_border() -> Color32 {
    let palette = theme::palette();
    theme::mix(palette.border, palette.sidebar, 0.45)
}
pub(crate) fn sidebar_hover() -> Color32 {
    theme::palette().hover
}
pub(crate) fn sidebar_icon() -> Color32 {
    theme::palette().icon
}
pub(crate) fn sidebar_title() -> Color32 {
    theme::palette().text_title
}
pub(crate) fn sidebar_arrow() -> Color32 {
    theme::palette().text_muted
}
pub(crate) fn sidebar_muted() -> Color32 {
    theme::palette().text_muted
}
pub(crate) fn sidebar_footer_background() -> Color32 {
    theme::palette().footer
}
pub(crate) fn nav_header_background() -> Color32 {
    theme::palette().table_header
}
pub(crate) fn nav_header_border() -> Color32 {
    theme::palette().border
}
pub(crate) fn nav_header_title() -> Color32 {
    theme::palette().text_title
}

struct IconResult {
    images: BTreeMap<String, Arc<PlanRasterImage>>,
    attempted: Vec<String>,
}

/// Background-decoded catalog and furniture icons, keyed by content locator so
/// the asset shared by a catalog entry and every home piece created from it is
/// decoded once.
///
/// Resolution is incremental: newly requested locators are fetched without
/// discarding what is already decoded, which matters because the furniture
/// table only asks for the rows it is about to paint.
#[derive(Default)]
pub(crate) struct CatalogImageCache {
    source: Option<PlanContentSource>,
    receiver: Option<mpsc::Receiver<IconResult>>,
    images: BTreeMap<String, Arc<PlanRasterImage>>,
    failed: BTreeSet<String>,
    textures: BTreeMap<String, TextureHandle>,
    uploads_remaining: usize,
}

impl CatalogImageCache {
    pub(crate) fn ensure(
        &mut self,
        context: &egui::Context,
        source: &PlanContentSource,
        requests: Vec<ContentProperty>,
    ) {
        self.uploads_remaining = MAX_TEXTURE_UPLOADS_PER_FRAME;
        if self.source.as_ref() != Some(source) {
            self.source = Some(source.clone());
            self.images.clear();
            self.failed.clear();
            self.textures.clear();
            self.receiver = None;
        }
        if self.receiver.is_some() {
            match self
                .receiver
                .as_ref()
                .expect("receiver presence checked above")
                .try_recv()
            {
                Ok(result) => {
                    self.receiver = None;
                    for key in result.attempted {
                        if !result.images.contains_key(&key) {
                            self.failed.insert(key);
                        }
                    }
                    self.images.extend(result.images);
                }
                Err(mpsc::TryRecvError::Empty) => return,
                Err(mpsc::TryRecvError::Disconnected) => self.receiver = None,
            }
        }
        if self.images.len() + self.failed.len() > MAX_CACHED_ICONS {
            self.images.clear();
            self.failed.clear();
            self.textures.clear();
        }

        let mut missing = Vec::new();
        let mut seen = BTreeSet::new();
        for content in requests {
            if content.0.is_empty()
                || self.images.contains_key(&content.0)
                || self.failed.contains(&content.0)
                || !seen.insert(content.0.clone())
            {
                continue;
            }
            missing.push(content);
        }
        if missing.is_empty() {
            return;
        }

        let (sender, receiver) = mpsc::sync_channel(1);
        let repaint = context.clone();
        let source = source.clone();
        let spawn = thread::Builder::new()
            .name("sh3d-catalog-images".to_owned())
            .spawn(move || {
                let mut resolver =
                    PlanAssetCache::new(source).with_furniture_view(FurniturePlanView::CatalogIcon);
                let mut images = BTreeMap::new();
                let mut attempted = Vec::with_capacity(missing.len());
                for icon in missing {
                    let key = icon.0.clone();
                    attempted.push(key.clone());
                    let mut piece =
                        HomePieceOfFurniture::new(format!("icon-{key}"), "", 1.0, 1.0, 1.0);
                    piece.icon = Some(icon);
                    if let Ok(Some(resolved)) = resolver.resolve_furniture(&piece) {
                        images.insert(key, resolved.image);
                    }
                }
                let _ = sender.send(IconResult { images, attempted });
                repaint.request_repaint();
            });
        if spawn.is_ok() {
            self.receiver = Some(receiver);
        }
    }

    pub(crate) fn texture(&mut self, context: &egui::Context, key: &str) -> Option<&TextureHandle> {
        if !self.textures.contains_key(key)
            && let Some(image) = self.images.get(key)
        {
            if self.uploads_remaining == 0 {
                context.request_repaint_after(std::time::Duration::from_millis(16));
                return None;
            }
            self.uploads_remaining -= 1;
            let image_data = egui::ColorImage::from_rgba_unmultiplied(
                [image.width_px as usize, image.height_px as usize],
                &image.rgba8,
            );
            self.textures.insert(
                key.to_owned(),
                context.load_texture(
                    format!("catalog-icon-{:016x}", image.semantic_hash64),
                    image_data,
                    egui::TextureOptions::LINEAR,
                ),
            );
        }
        self.textures.get(key)
    }
}

/// Every catalog field a search query is matched against.
///
/// Java's `FurnitureCatalogListPanel` filter only looks at a piece's name,
/// category, creator and tags (`FurnitureCatalog#matchFilter`). The sidebar
/// advertises a full search, so the description, extra information text,
/// catalog reference and license are folded in as well — that is what lets a
/// query such as `fermetures` reach a localized doors-and-windows category
/// whose pieces are themselves named in another language.
#[must_use]
pub(crate) fn item_search_haystack(item: &CatalogItem) -> String {
    let mut haystack = String::with_capacity(160);
    for field in [
        Some(item.name.as_str()),
        Some(item.category.as_str()),
        item.description.as_deref(),
        item.information.as_deref(),
        item.creator.as_deref(),
        item.license.as_deref(),
        item.id.as_deref(),
    ]
    .into_iter()
    .flatten()
    .chain(item.tags.iter().map(String::as_str))
    {
        haystack.push_str(field);
        haystack.push('\n');
    }
    normalize(&haystack)
}

/// Item text used for subcategory classification.
///
/// Unlike [`item_search_haystack`] this deliberately omits the category name:
/// every piece of a "Doors and windows" category would otherwise match a
/// `window` keyword and land in the same bucket. Fields are separated (and the
/// whole string padded) by spaces so word-boundary keywords such as `"bed "`
/// still match at the end of a field.
#[must_use]
pub(crate) fn item_taxonomy_text(item: &CatalogItem) -> String {
    let mut text = String::with_capacity(96);
    text.push(' ');
    for field in [Some(item.name.as_str()), item.description.as_deref()]
        .into_iter()
        .flatten()
        .chain(item.tags.iter().map(String::as_str))
    {
        text.push_str(field);
        text.push(' ');
    }
    normalize(&text)
}

/// Splits a raw query into normalized tokens. An empty result means "no
/// filter", which every caller treats as matching everything.
#[must_use]
pub(crate) fn search_tokens(query: &str) -> Vec<String> {
    normalize(query)
        .split_whitespace()
        .map(str::to_owned)
        .collect()
}

/// Whether an item satisfies every token of the query. Java's filter is also
/// conjunctive across whitespace-separated words.
#[must_use]
pub(crate) fn item_matches(item: &CatalogItem, tokens: &[String]) -> bool {
    if tokens.is_empty() {
        return true;
    }
    let haystack = item_search_haystack(item);
    tokens.iter().all(|token| haystack.contains(token))
}

/// Whether the category name alone satisfies the query, so searching for a
/// category (`fermetures`) keeps all of its pieces even when their own text
/// never mentions it.
#[must_use]
pub(crate) fn category_matches(category: &str, tokens: &[String]) -> bool {
    if tokens.is_empty() {
        return true;
    }
    let haystack = normalize(category);
    tokens.iter().all(|token| haystack.contains(token))
}

/// The search field plus level selector shown above the drill-down list.
/// `placeholder` follows the level being browsed ("Select a category" at the
/// root, "Select a subcategory" once drilled in) and `options` are that level's
/// entries. Returns `true` when either control changed.
pub(crate) fn filter_header(
    ui: &mut egui::Ui,
    search: &mut String,
    selected_category: &mut Option<String>,
    categories: &[String],
    placeholder: &str,
) -> bool {
    let mut changed = false;
    let full = ui.available_width().max(80.0);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(full, FILTER_HEADER_HEIGHT), Sense::hover());
    let painter = ui.painter().with_clip_rect(rect);
    painter.rect_filled(rect, 0.0, theme::palette().sidebar);
    painter.line_segment(
        [rect.left_bottom(), rect.right_bottom()],
        Stroke::new(1.0, sidebar_border()),
    );
    let split = rect.left() + (full * 0.52).round();
    painter.line_segment(
        [
            Pos2::new(split, rect.top() + 4.0),
            Pos2::new(split, rect.bottom() - 4.0),
        ],
        Stroke::new(1.0, sidebar_border()),
    );

    let magnifier = Pos2::new(rect.left() + 12.0, rect.center().y);
    let glass_stroke = Stroke::new(1.4, sidebar_icon());
    painter.circle_stroke(magnifier - Vec2::splat(1.0), 4.0, glass_stroke);
    painter.line_segment(
        [magnifier + Vec2::splat(2.0), magnifier + Vec2::splat(5.0)],
        glass_stroke,
    );

    let search_rect = Rect::from_min_max(
        Pos2::new(rect.left() + 21.0, rect.top() + 3.0),
        Pos2::new((split - 18.0).max(rect.left() + 22.0), rect.bottom() - 3.0),
    );
    let mut search_ui = ui.new_child(egui::UiBuilder::new().max_rect(search_rect));
    let search_response = search_ui.add(
        egui::TextEdit::singleline(search)
            .frame(egui::Frame::NONE)
            .background_color(Color32::TRANSPARENT)
            .margin(egui::Margin::ZERO)
            .desired_width(search_rect.width())
            .hint_text("Search an element…")
            .font(FontId::proportional(11.5)),
    );
    changed |= search_response.changed();
    if !search.is_empty() {
        let clear =
            Rect::from_center_size(Pos2::new(split - 9.0, rect.center().y), Vec2::splat(13.0));
        let clear_response =
            ui.interact(clear, ui.id().with("catalog_search_clear"), Sense::click());
        let cross = Stroke::new(
            1.4,
            if clear_response.hovered() {
                sidebar_icon()
            } else {
                sidebar_arrow()
            },
        );
        painter.line_segment(
            [clear.min + Vec2::splat(3.5), clear.max - Vec2::splat(3.5)],
            cross,
        );
        painter.line_segment(
            [
                Pos2::new(clear.right() - 3.5, clear.top() + 3.5),
                Pos2::new(clear.left() + 3.5, clear.bottom() - 3.5),
            ],
            cross,
        );
        if clear_response.clicked() {
            search.clear();
            changed = true;
        }
    }

    let category_rect = Rect::from_min_max(
        Pos2::new(split + 1.0, rect.top()),
        Pos2::new(rect.right(), rect.bottom() - 1.0),
    );
    let category_response = ui.interact(
        category_rect,
        ui.id().with("catalog_category_filter"),
        Sense::click(),
    );
    if category_response.hovered() {
        painter.rect_filled(category_rect, 0.0, sidebar_hover());
    }
    painter
        .with_clip_rect(Rect::from_min_max(
            category_rect.min,
            Pos2::new(category_rect.right() - 18.0, category_rect.bottom()),
        ))
        .text(
            category_rect.left_center() + Vec2::new(8.0, 0.0),
            Align2::LEFT_CENTER,
            selected_category.as_deref().unwrap_or(placeholder),
            FontId::proportional(11.5),
            sidebar_muted(),
        );
    let arrow = Pos2::new(category_rect.right() - 11.0, category_rect.center().y);
    painter.add(egui::Shape::convex_polygon(
        vec![
            Pos2::new(arrow.x - 4.0, arrow.y - 2.0),
            Pos2::new(arrow.x + 4.0, arrow.y - 2.0),
            Pos2::new(arrow.x, arrow.y - 6.0),
        ],
        sidebar_muted(),
        Stroke::NONE,
    ));
    painter.add(egui::Shape::convex_polygon(
        vec![
            Pos2::new(arrow.x - 4.0, arrow.y + 2.0),
            Pos2::new(arrow.x + 4.0, arrow.y + 2.0),
            Pos2::new(arrow.x, arrow.y + 6.0),
        ],
        sidebar_muted(),
        Stroke::NONE,
    ));

    let mut close = false;
    egui::Popup::menu(&category_response)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
            ui.set_min_width(category_rect.width().max(150.0));
            egui::ScrollArea::vertical()
                .max_height(320.0)
                .show(ui, |ui| {
                    if ui
                        .selectable_label(selected_category.is_none(), "All")
                        .clicked()
                    {
                        *selected_category = None;
                        changed = true;
                        close = true;
                    }
                    for category in categories {
                        if ui
                            .selectable_label(
                                selected_category.as_deref() == Some(category.as_str()),
                                category,
                            )
                            .clicked()
                        {
                            *selected_category = Some(category.clone());
                            changed = true;
                            close = true;
                        }
                    }
                });
        });
    if close {
        egui::Popup::close_id(
            ui.ctx(),
            egui::Popup::default_response_id(&category_response),
        );
    }
    changed
}

/// A drill-down row: an asset-type glyph, the title, its item count and a
/// right-pointing chevron. Used for both category and subcategory levels,
/// which the reference design renders identically.
pub(crate) fn nav_row(
    ui: &mut egui::Ui,
    glyph: &IconGlyph,
    title: &str,
    item_count: usize,
) -> Response {
    let size = Vec2::new(ui.available_width().max(1.0), CATEGORY_ROW_HEIGHT);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let painter = ui.painter().with_clip_rect(rect);
    if response.hovered() {
        painter.rect_filled(rect, 0.0, sidebar_hover());
    }
    painter.line_segment(
        [rect.left_bottom(), rect.right_bottom()],
        Stroke::new(1.0, sidebar_row_border()),
    );

    paint_glyph(
        &painter,
        Rect::from_center_size(
            Pos2::new(
                rect.left() + 10.0 + CATEGORY_ICON_SIZE * 0.5,
                rect.center().y,
            ),
            Vec2::splat(CATEGORY_ICON_SIZE),
        ),
        glyph,
        sidebar_icon(),
    );

    let count_text = item_count.to_string();
    let count_width = painter
        .layout_no_wrap(
            count_text.clone(),
            FontId::proportional(10.0),
            sidebar_arrow(),
        )
        .size()
        .x;
    let text_left = rect.left() + 10.0 + CATEGORY_ICON_SIZE + 12.0;
    let title_right = (rect.right() - 22.0 - count_width - 6.0).max(text_left + 1.0);
    painter
        .with_clip_rect(Rect::from_min_max(
            Pos2::new(text_left, rect.top()),
            Pos2::new(title_right, rect.bottom()),
        ))
        .text(
            Pos2::new(text_left, rect.center().y),
            Align2::LEFT_CENTER,
            title,
            FontId::proportional(12.0),
            sidebar_title(),
        );
    painter.text(
        Pos2::new(rect.right() - 22.0, rect.center().y),
        Align2::RIGHT_CENTER,
        count_text,
        FontId::proportional(10.0),
        sidebar_arrow(),
    );

    let chevron = Pos2::new(rect.right() - 11.0, rect.center().y);
    painter.add(egui::Shape::Path(egui::epaint::PathShape::line(
        vec![
            Pos2::new(chevron.x - 2.0, chevron.y - 3.5),
            Pos2::new(chevron.x + 2.0, chevron.y),
            Pos2::new(chevron.x - 2.0, chevron.y + 3.5),
        ],
        Stroke::new(1.6, sidebar_arrow()),
    )));
    response
}

/// The navigation bar shown above a drilled-in list: a back arrow on the left
/// and the centred title of the level being viewed. Returns `true` when the
/// back button (or a click anywhere on the bar's left affordance) was pressed.
pub(crate) fn nav_header(ui: &mut egui::Ui, title: &str) -> bool {
    let size = Vec2::new(ui.available_width().max(1.0), NAV_HEADER_HEIGHT);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let painter = ui.painter().with_clip_rect(rect);
    painter.rect_filled(rect, 0.0, nav_header_background());
    painter.line_segment(
        [rect.left_bottom(), rect.right_bottom()],
        Stroke::new(1.0, nav_header_border()),
    );

    let back = Rect::from_center_size(
        Pos2::new(rect.left() + 18.0, rect.center().y),
        Vec2::splat(22.0),
    );
    let response = ui.interact(back, ui.id().with("catalog_nav_back"), Sense::click());
    if response.hovered() {
        painter.rect_filled(back, 4.0, sidebar_hover());
    }
    let arrow = back.center();
    let stroke = Stroke::new(2.0, nav_header_title());
    painter.line_segment(
        [
            Pos2::new(arrow.x - 5.5, arrow.y),
            Pos2::new(arrow.x + 5.5, arrow.y),
        ],
        stroke,
    );
    painter.add(egui::Shape::Path(egui::epaint::PathShape::line(
        vec![
            Pos2::new(arrow.x - 1.5, arrow.y - 4.0),
            Pos2::new(arrow.x - 5.5, arrow.y),
            Pos2::new(arrow.x - 1.5, arrow.y + 4.0),
        ],
        stroke,
    )));

    painter
        .with_clip_rect(Rect::from_min_max(
            Pos2::new(rect.left() + 34.0, rect.top()),
            Pos2::new(rect.right() - 6.0, rect.bottom()),
        ))
        .text(
            rect.center(),
            Align2::CENTER_CENTER,
            title,
            FontId::proportional(12.5),
            nav_header_title(),
        );
    response.clicked()
}

pub(crate) fn catalog_item_row(
    ui: &mut egui::Ui,
    item: &CatalogItem,
    selected: bool,
    texture: Option<&TextureHandle>,
) -> Response {
    let drag = ui.dnd_drag_source(
        ui.id().with(("catalog-piece", item.index)),
        CatalogDragPayload::new(item.clone()),
        |ui| {
            let size = Vec2::new(ui.available_width().max(1.0), ITEM_ROW_HEIGHT);
            let (rect, response) = ui.allocate_exact_size(size, Sense::click());
            let painter = ui.painter().with_clip_rect(rect);
            let selection_rect = Rect::from_min_max(
                Pos2::new(rect.left() + 20.0, rect.top() + 1.0),
                Pos2::new(rect.right() - 4.0, rect.bottom() - 1.0),
            );
            if selected {
                painter.rect_filled(selection_rect, 3.0, selection_background());
            } else if response.hovered() {
                painter.rect_filled(selection_rect, 3.0, sidebar_hover());
            }

            let icon_center = Pos2::new(rect.left() + 24.0 + ITEM_ICON_SIZE * 0.5, rect.center().y);
            if let Some(texture) = texture {
                paint_texture(
                    &painter,
                    texture,
                    Rect::from_center_size(icon_center, Vec2::splat(ITEM_ICON_SIZE)),
                );
            } else {
                painter.rect_filled(
                    Rect::from_center_size(icon_center, Vec2::new(24.0, 18.0)),
                    1.0,
                    theme::palette().input,
                );
            }
            let text_left = rect.left() + 24.0 + ITEM_ICON_SIZE + 8.0;
            painter
                .with_clip_rect(Rect::from_min_max(
                    Pos2::new(text_left, rect.top()),
                    Pos2::new(rect.right() - 6.0, rect.bottom()),
                ))
                .text(
                    Pos2::new(text_left, rect.center().y),
                    Align2::LEFT_CENTER,
                    &item.name,
                    FontId::proportional(12.0),
                    if selected {
                        selection_foreground()
                    } else {
                        text_foreground()
                    },
                );
            response
        },
    );
    // The wrapper reports drag gestures; the inner row reports clicks.
    // Preserve both so single/double click still selects/adds catalog furniture.
    drag.response
        .interact(egui::Sense::click())
        .union(drag.inner)
}

/// Draws a decoded icon letterboxed into `bounds`, never upscaling past its
/// native size the way Java's catalog renderers do.
pub(crate) fn paint_texture(painter: &egui::Painter, texture: &TextureHandle, bounds: Rect) {
    let size = texture.size_vec2();
    if size.x <= 0.0 || size.y <= 0.0 {
        return;
    }
    let scale = (bounds.width() / size.x)
        .min(bounds.height() / size.y)
        .min(1.0);
    let image_size = size * scale;
    painter.image(
        texture.id(),
        Rect::from_center_size(bounds.center(), image_size),
        Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
        Color32::WHITE,
    );
}

/// The summary row shown under the furniture table.
pub(crate) fn footer_bar(ui: &mut egui::Ui, label: &str, value: &str) {
    let size = Vec2::new(ui.available_width().max(1.0), FOOTER_HEIGHT);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let painter = ui.painter().with_clip_rect(rect);
    painter.rect_filled(rect, 0.0, sidebar_footer_background());
    painter.line_segment(
        [rect.left_top(), rect.right_top()],
        Stroke::new(1.0, sidebar_border()),
    );
    painter.text(
        rect.left_center() + Vec2::new(8.0, 0.0),
        Align2::LEFT_CENTER,
        label,
        FontId::proportional(11.5),
        text_foreground(),
    );
    painter.text(
        rect.right_center() - Vec2::new(8.0, 0.0),
        Align2::RIGHT_CENTER,
        value,
        FontId::proportional(11.5),
        sidebar_title(),
    );
}

/// Message drawn in place of the category list when a filter matches nothing.
pub(crate) fn empty_results(ui: &mut egui::Ui, message: &str) {
    let size = Vec2::new(ui.available_width().max(1.0), 44.0);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        message,
        FontId::proportional(11.5),
        sidebar_muted(),
    );
}

/// Paints the sidebar's blue checkbox used by the furniture table's boolean
/// columns.
pub(crate) fn paint_checkbox(painter: &egui::Painter, rect: Rect, checked: bool, enabled: bool) {
    let palette = theme::palette();
    if checked {
        let fill = if enabled {
            palette.checkbox
        } else {
            theme::mix(palette.checkbox, palette.sidebar, 0.55)
        };
        painter.rect_filled(rect, 3.0, fill);
        painter.rect_stroke(
            rect,
            3.0,
            Stroke::new(1.0, palette.checkbox_border),
            StrokeKind::Inside,
        );
        painter.add(egui::Shape::Path(egui::epaint::PathShape::line(
            vec![
                Pos2::new(rect.left() + rect.width() * 0.24, rect.center().y),
                Pos2::new(
                    rect.center().x - rect.width() * 0.04,
                    rect.bottom() - rect.height() * 0.26,
                ),
                Pos2::new(
                    rect.right() - rect.width() * 0.2,
                    rect.top() + rect.height() * 0.28,
                ),
            ],
            Stroke::new(1.6, Color32::WHITE),
        )));
    } else {
        painter.rect_filled(rect, 3.0, palette.input);
        painter.rect_stroke(
            rect,
            3.0,
            Stroke::new(1.0, palette.border),
            StrokeKind::Inside,
        );
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CatalogTooltipContent {
    pub category: String,
    pub name: String,
    pub description: Option<String>,
    pub dimensions: String,
    pub model_size: Option<String>,
    pub creator: Option<String>,
}

impl CatalogTooltipContent {
    /// `dimensions` is formatted by the caller so it follows the home's
    /// preferred length unit instead of a hard-coded centimeter string.
    pub(crate) fn from_item(item: &CatalogItem, dimensions: String) -> Self {
        Self {
            category: item.category.clone(),
            name: item.name.clone(),
            description: item.description.clone(),
            dimensions,
            model_size: item
                .model_size
                .filter(|size| *size > 0)
                .map(|size| format!("Model size: {} kB", (size / 1_000).max(1))),
            creator: item
                .creator
                .as_ref()
                .filter(|creator| !creator.is_empty())
                .map(|creator| format!("Created by {creator}")),
        }
    }

    #[cfg(test)]
    pub(crate) fn searchable_text(&self) -> String {
        [
            Some(self.category.as_str()),
            Some(self.name.as_str()),
            self.description.as_deref(),
            Some(self.dimensions.as_str()),
            self.model_size.as_deref(),
            self.creator.as_deref(),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join("\n")
    }
}

pub(crate) fn attach_catalog_tooltip(
    response: Response,
    item: &CatalogItem,
    dimensions: String,
    texture: Option<TextureHandle>,
) -> Response {
    response.on_hover_ui(|ui| {
        let content = CatalogTooltipContent::from_item(item, dimensions.clone());
        ui.set_min_width(TOOLTIP_ICON_SIZE + 8.0);
        ui.vertical_centered(|ui| {
            ui.strong(format!("- {} -", content.category));
            ui.strong(&content.name);
            if let Some(description) = content.description.as_deref() {
                ui.label(description);
            }
            ui.label(&content.dimensions);
            if let Some(model_size) = content.model_size.as_deref() {
                ui.label(model_size);
            }
            if let Some(creator) = content.creator.as_deref() {
                ui.label(creator);
            }
            if let Some(texture) = texture.as_ref() {
                let size = texture.size_vec2();
                let scale = (TOOLTIP_ICON_SIZE / size.x.max(1.0))
                    .min(TOOLTIP_ICON_SIZE / size.y.max(1.0))
                    .min(1.0);
                ui.add(egui::Image::new(texture).fit_to_exact_size(size * scale));
            } else {
                ui.allocate_space(Vec2::splat(TOOLTIP_ICON_SIZE));
            }
        });
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use sh3d_catalog::{CatalogContent, CatalogContentLocator, ModelFlags};
    use std::path::PathBuf;

    fn content() -> CatalogContent {
        CatalogContent {
            resource: "icon.png".to_owned(),
            source_path: None,
            locator: CatalogContentLocator::SourceFile(PathBuf::from("icon.png")),
            digest_base64: None,
            digest: None,
            multi_part: false,
        }
    }

    fn test_item(name: &str, category: &str) -> CatalogItem {
        CatalogItem {
            index: 0,
            id: None,
            name: name.to_owned(),
            category: category.to_owned(),
            description: None,
            information: None,
            tags: Vec::new(),
            creation_date: None,
            grade: None,
            width: 100.0,
            depth: 50.0,
            height: 200.0,
            elevation: 0.0,
            drop_on_top_elevation_ratio: 1.0,
            movable: true,
            door_or_window: false,
            door_or_window_properties: None,
            light_properties: None,
            shelf_properties: None,
            staircase_cut_out_shape: None,
            icon: content(),
            plan_icon: None,
            model: content(),
            model_size: None,
            multi_part_model: false,
            model_rotation: None,
            model_transformation_presets: Vec::new(),
            model_flags: ModelFlags(0),
            creator: None,
            license: None,
            color: None,
            icon_yaw: 0.0,
            icon_pitch: 0.0,
            icon_scale: 1.0,
            proportional: false,
            resizable: true,
            deformable: true,
            texturable: true,
            horizontally_rotatable: true,
            price: None,
            value_added_tax_percentage: None,
            currency: None,
        }
    }

    #[test]
    fn draggable_catalog_row_still_reports_clicks() {
        let context = egui::Context::default();
        let item = test_item("Lamp", "Lights");
        let mut rect = Rect::NOTHING;
        let input = |events| egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(320.0, 300.0))),
            events,
            ..Default::default()
        };
        let _ = context.run_ui(input(Vec::new()), |ui| {
            rect = catalog_item_row(ui, &item, false, None).rect;
        });
        let point = rect.center();
        let mut clicked = false;
        let _ = context.run_ui(
            input(vec![
                egui::Event::PointerMoved(point),
                egui::Event::PointerButton {
                    pos: point,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
                egui::Event::PointerButton {
                    pos: point,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                },
            ]),
            |ui| {
                clicked = catalog_item_row(ui, &item, false, None).clicked();
            },
        );
        assert!(
            clicked,
            "the drag source must preserve the row's click response"
        );
    }

    #[test]
    fn tooltip_content_contains_category_name_and_details() {
        let content = CatalogTooltipContent {
            category: "Living room".to_owned(),
            name: "Armchair".to_owned(),
            description: Some("A comfortable chair".to_owned()),
            dimensions: "80 × 85 × 90 cm".to_owned(),
            model_size: Some("Model size: 42 kB".to_owned()),
            creator: Some("Created by eTeks".to_owned()),
        };
        let text = content.searchable_text();
        for expected in ["Living room", "Armchair", "80 × 85 × 90 cm", "eTeks"] {
            assert!(text.contains(expected));
        }
    }

    #[test]
    fn tooltip_dimensions_follow_the_caller_supplied_unit() {
        let item = test_item("Wardrobe", "Bedroom");
        let content = CatalogTooltipContent::from_item(&item, "1 × 0.5 × 2 m".to_owned());
        assert_eq!(content.dimensions, "1 × 0.5 × 2 m");
    }

    #[test]
    fn search_matches_category_names_across_accents_and_case() {
        let door = test_item("Porte simple", "Fermetures");
        assert!(item_matches(&door, &search_tokens("fermetures")));
        assert!(item_matches(&door, &search_tokens("FERMETURES")));
        assert!(category_matches("Fermetures", &search_tokens("fermeture")));
        assert!(category_matches(
            "Portes et fenêtres",
            &search_tokens("fenetres")
        ));
        assert!(!item_matches(&door, &search_tokens("cuisine")));
    }

    #[test]
    fn search_covers_description_tags_and_creator() {
        let mut item = test_item("Shutter", "Fermetures");
        item.description = Some("Rolling shutter for a window".to_owned());
        item.creator = Some("eTeks".to_owned());
        item.tags = vec!["volet".to_owned(), "exterior".to_owned()];
        for query in ["rolling", "eteks", "volet", "shutter window"] {
            assert!(item_matches(&item, &search_tokens(query)), "query {query}");
        }
        assert!(!item_matches(&item, &search_tokens("bathtub")));
    }

    #[test]
    fn empty_query_matches_everything() {
        let item = test_item("Bed", "Bedroom");
        assert!(item_matches(&item, &search_tokens("   ")));
        assert!(category_matches("Bedroom", &search_tokens("")));
    }

    #[test]
    fn catalog_texture_uploads_are_bounded_per_frame() {
        let context = egui::Context::default();
        let mut cache = CatalogImageCache {
            uploads_remaining: MAX_TEXTURE_UPLOADS_PER_FRAME,
            ..Default::default()
        };
        for index in 0..MAX_TEXTURE_UPLOADS_PER_FRAME + 2 {
            let key = format!("icon-{index}");
            cache.images.insert(
                key.clone(),
                Arc::new(PlanRasterImage {
                    content_key: key.clone(),
                    width_px: 1,
                    height_px: 1,
                    rgba8: Arc::from([255, 255, 255, 255]),
                    semantic_hash64: index as u64 + 1,
                }),
            );
            let _ = cache.texture(&context, &key);
        }
        assert_eq!(cache.textures.len(), MAX_TEXTURE_UPLOADS_PER_FRAME);
    }
}
