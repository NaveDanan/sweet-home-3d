//! Desktop help window state and egui projection built on the bounded
//! sh3d-help backend.
//!
//! The state mirrors r9047 HelpPane: closing hides the reusable window, typing
//! updates highlighting immediately, submitting a trimmed non-empty query adds
//! a search result to history, previous/next follow controller history, locale
//! changes reset history and the search field, and HTTP(S) links are delegated
//! to the desktop rather than loaded inside the help pane.

use std::path::Path;
use std::sync::Arc;

use eframe::egui::{self, Color32, FontId, TextFormat};
use sh3d_core::Home;
use sh3d_help::{
    HelpAssetKind, HelpCatalog, HelpError, HelpLink, HelpLocation, HelpNavigation, HelpPage,
    HelpSession, HelpSessionState, java_trim,
};
use sh3d_i18n::{
    I18nCatalog, I18nError, KeyModifier, KeyStroke, LabelPlatform, localized_label_text,
    parse_key_stroke,
};
use sh3d_plugin::{JavaHomeMutation, JavaPluginHostConfig, JavaPluginSession, JavaPreferences};

use crate::dialog_theme as theme;

pub const HELP_UI_GAPS: &[&str] = &[];

const HELP_PANE_CLASS: &str = "com.eteks.sweethome3d.swing.HelpPane";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HelpUiStrings {
    pub previous: String,
    pub next: String,
    pub search_label: String,
    pub search: String,
    pub close: String,
    pub links: String,
}

impl Default for HelpUiStrings {
    fn default() -> Self {
        Self {
            previous: "Previous".to_owned(),
            next: "Next".to_owned(),
            search_label: "Search:".to_owned(),
            search: "Search".to_owned(),
            close: "Close".to_owned(),
            links: "Links".to_owned(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HelpUiLocalization {
    pub strings: HelpUiStrings,
    pub accelerators: HelpUiAccelerators,
    pub search_mnemonic: Option<egui::Key>,
    pub right_to_left: bool,
}

impl HelpUiLocalization {
    pub fn from_catalog(
        catalog: &I18nCatalog,
        os_name: &str,
        platform: LabelPlatform,
    ) -> Result<Self, I18nError> {
        let previous =
            catalog.action_strings(HELP_PANE_CLASS, "SHOW_PREVIOUS", os_name, platform)?;
        let next = catalog.action_strings(HELP_PANE_CLASS, "SHOW_NEXT", os_name, platform)?;
        let search = catalog.action_strings(HELP_PANE_CLASS, "SEARCH", os_name, platform)?;
        let close = catalog.action_strings(HELP_PANE_CLASS, "CLOSE", os_name, platform)?;
        let search_label_raw = catalog.lookup_class(HELP_PANE_CLASS, "searchLabel.text")?;
        let mnemonic_raw = catalog.lookup_class(HELP_PANE_CLASS, "searchLabel.mnemonic")?;
        let language = catalog.effective_locale().language.as_str();
        let strings = HelpUiStrings {
            previous: previous.short_description.unwrap_or_default(),
            next: next.short_description.unwrap_or_default(),
            search_label: localized_label_text(&search_label_raw, language, platform),
            search: search.short_description.unwrap_or_default(),
            ..HelpUiStrings::default()
        };
        let search_mnemonic = if platform == LabelPlatform::MacOs {
            None
        } else {
            parse_key_stroke(&mnemonic_raw)
                .ok()
                .and_then(|stroke| egui_key(&stroke.key))
        };
        Ok(Self {
            strings,
            accelerators: HelpUiAccelerators {
                show_previous: shortcut_from_stroke(previous.accelerator.as_ref()),
                show_next: shortcut_from_stroke(next.accelerator.as_ref()),
                search: shortcut_from_stroke(search.accelerator.as_ref()),
                close: shortcut_from_stroke(close.accelerator.as_ref()),
            },
            search_mnemonic,
            right_to_left: catalog
                .lookup_class(HELP_PANE_CLASS, "helpEditorPane.textOrientation")?
                == "RTL",
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HelpUiAccelerators {
    pub show_previous: Option<egui::KeyboardShortcut>,
    pub show_next: Option<egui::KeyboardShortcut>,
    pub search: Option<egui::KeyboardShortcut>,
    pub close: Option<egui::KeyboardShortcut>,
}

impl Default for HelpUiAccelerators {
    fn default() -> Self {
        let os_name = if cfg!(target_os = "macos") {
            "Mac OS X"
        } else {
            ""
        };
        let parse = |generic: &str, mac: &str| {
            let value = if os_name == "Mac OS X" { mac } else { generic };
            parse_key_stroke(value)
                .ok()
                .as_ref()
                .and_then(|stroke| shortcut_from_stroke(Some(stroke)))
        };
        Self {
            show_previous: parse("control P", "meta P"),
            show_next: parse("control N", "meta N"),
            search: parse("control F", "meta F"),
            close: parse("alt F4", "meta W"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HelpUiShortcut {
    ShowPrevious,
    ShowNext,
    Search,
    Close,
}

impl HelpUiShortcut {
    pub const ALL: [Self; 4] = [
        Self::Close,
        Self::Search,
        Self::ShowPrevious,
        Self::ShowNext,
    ];
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HelpUiEvent {
    PageChanged(HelpLocation),
    OpenExternal(String),
    UnsupportedLink(String),
    FocusSearch,
    Closed,
    Unchanged,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HelpTextRun {
    pub text: String,
    pub highlighted: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HelpUiLink {
    pub label: String,
    pub href: String,
    pub target: HelpLink,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HelpAnchor {
    pub name: String,
    pub text_offset: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HelpDocumentView {
    pub title: String,
    pub text: String,
    pub runs: Vec<HelpTextRun>,
    pub links: Vec<HelpUiLink>,
    pub anchors: Vec<HelpAnchor>,
    pub images: Vec<HelpUiImage>,
    pub semantic_hash64: u64,
    pub projection_hash64: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HelpUiImage {
    pub url: String,
    pub media_type: String,
    pub bytes: Arc<[u8]>,
}

impl HelpDocumentView {
    fn from_page(page: &HelpPage, highlighted_text: Option<&str>) -> Self {
        let projection = project_html(&page.html);
        let ranges = highlighted_text
            .filter(|text| !text.is_empty())
            .map_or_else(Vec::new, |text| highlight_ranges(&projection.text, text));
        let links = page
            .links
            .iter()
            .map(|link| {
                let label = projection
                    .anchors
                    .iter()
                    .find(|anchor| anchor.href == link.href)
                    .map(|anchor| anchor.label.trim())
                    .filter(|label| !label.is_empty())
                    .unwrap_or(link.href.as_str())
                    .to_owned();
                HelpUiLink {
                    label,
                    href: link.href.clone(),
                    target: link.target.clone(),
                }
            })
            .collect::<Vec<_>>();
        let runs = text_runs(&projection.text, &ranges);
        let projection_hash64 = projection_hash(&projection.text, &runs, &links);
        let images = page
            .assets
            .iter()
            .filter(|asset| asset.kind == HelpAssetKind::Image)
            .map(|asset| HelpUiImage {
                url: asset.resolved_url.clone(),
                media_type: asset.media_type.clone(),
                bytes: Arc::from(asset.bytes.clone()),
            })
            .collect();
        Self {
            title: page.title.clone(),
            runs,
            text: projection.text,
            links,
            anchors: projection.targets,
            images,
            semantic_hash64: page.semantic_hash64,
            projection_hash64,
        }
    }
}

struct NativeJavaHelp {
    config: JavaPluginHostConfig,
    locale: String,
    preferences: JavaPreferences,
    home: Home,
    session: Option<JavaPluginSession>,
    visible: bool,
}

impl std::fmt::Debug for NativeJavaHelp {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("NativeJavaHelp")
            .field("locale", &self.locale)
            .field("running", &self.session.is_some())
            .field("visible", &self.visible)
            .finish()
    }
}

impl NativeJavaHelp {
    fn new(workspace_root: impl AsRef<Path>, locale: &str) -> Self {
        let mut preferences = JavaPreferences::default();
        preferences
            .values
            .insert("language".to_owned(), locale.to_owned());
        Self {
            config: JavaPluginHostConfig::bundled(workspace_root),
            locale: locale.to_owned(),
            preferences,
            home: Home::default(),
            session: None,
            visible: false,
        }
    }

    fn show(&mut self) -> Result<(), String> {
        if self.session.is_none() {
            let (session, call) = JavaPluginSession::launch_builtin_help(
                &self.config,
                &self.locale,
                &self.preferences,
                &mut self.home,
            )
            .map_err(|error| error.to_string())?;
            if let Some(error) = call.remote_error {
                return Err(format!("{error:?}"));
            }
            self.session = Some(session);
        }
        let call = self
            .session
            .as_mut()
            .expect("native Help session initialized")
            .show_help(&mut self.home)
            .map_err(|error| error.to_string())?;
        if let Some(error) = call.remote_error {
            return Err(format!("{error:?}"));
        }
        self.visible = true;
        Ok(())
    }

    fn hide(&mut self) -> Result<(), String> {
        if let Some(session) = &mut self.session {
            let call = session
                .hide_help(&mut self.home)
                .map_err(|error| error.to_string())?;
            if let Some(error) = call.remote_error {
                return Err(format!("{error:?}"));
            }
        }
        self.visible = false;
        Ok(())
    }

    fn set_locale(&mut self, locale: &str) -> Result<(), String> {
        self.locale = locale.to_owned();
        self.preferences
            .values
            .insert("language".to_owned(), locale.to_owned());
        if let Some(session) = &mut self.session {
            let call = session
                .mutate(
                    &JavaHomeMutation::Preference {
                        name: "language".to_owned(),
                        value: Some(locale.to_owned()),
                    },
                    &mut self.home,
                )
                .map_err(|error| error.to_string())?;
            if let Some(error) = call.remote_error {
                return Err(format!("{error:?}"));
            }
        }
        Ok(())
    }

    fn poll(&mut self) -> Result<bool, String> {
        let Some(session) = &mut self.session else {
            return Ok(false);
        };
        let call = session
            .poll(&mut self.home)
            .map_err(|error| error.to_string())?;
        if let Some(error) = call.remote_error {
            return Err(format!("{error:?}"));
        }
        self.visible = call.desktop.visible_windows > 0;
        Ok(self.visible)
    }
}

impl Drop for NativeJavaHelp {
    fn drop(&mut self) {
        if let Some(session) = self.session.take() {
            let _ = session.close(&mut self.home);
        }
    }
}

/// Reusable desktop help-window model. Rust resources stay bounded and
/// allowlisted; exact Swing rendering and browser dispatch use the trusted JVM
/// bridge when enabled.
#[derive(Debug)]
pub struct DesktopHelp {
    session: HelpSession,
    page: HelpPage,
    document: HelpDocumentView,
    search_text: String,
    open: bool,
    focus_search: bool,
    scroll_to_top: bool,
    scroll_to_anchor: Option<String>,
    strings: HelpUiStrings,
    accelerators: HelpUiAccelerators,
    search_mnemonic: Option<egui::Key>,
    right_to_left: bool,
    last_error: Option<String>,
    native: Option<NativeJavaHelp>,
}

impl DesktopHelp {
    pub fn from_catalog(catalog: HelpCatalog) -> Result<Self, HelpError> {
        Self::new(HelpSession::new(catalog))
    }

    pub fn new(session: HelpSession) -> Result<Self, HelpError> {
        let page = session.current_page()?;
        let document = HelpDocumentView::from_page(&page, session.highlighted_text().as_deref());
        Ok(Self {
            session,
            page,
            document,
            search_text: String::new(),
            open: false,
            focus_search: false,
            scroll_to_top: true,
            scroll_to_anchor: None,
            strings: HelpUiStrings::default(),
            accelerators: HelpUiAccelerators::default(),
            search_mnemonic: (!cfg!(target_os = "macos")).then_some(egui::Key::S),
            right_to_left: false,
            last_error: None,
            native: None,
        })
    }

    #[must_use]
    pub fn page(&self) -> &HelpPage {
        &self.page
    }

    #[must_use]
    pub fn document(&self) -> &HelpDocumentView {
        &self.document
    }

    #[must_use]
    pub fn catalog(&self) -> &HelpCatalog {
        self.session.catalog()
    }

    #[must_use]
    pub fn session_state(&self) -> HelpSessionState {
        self.session.state()
    }

    #[must_use]
    pub fn is_open(&self) -> bool {
        self.open || self.native.as_ref().is_some_and(|native| native.visible)
    }

    pub fn show(&mut self) {
        if let Some(native) = &mut self.native {
            match native.show() {
                Ok(()) => {
                    self.open = false;
                    self.last_error = None;
                    return;
                }
                Err(error) => self.last_error = Some(error),
            }
        }
        self.open = true;
    }

    pub fn hide(&mut self) -> HelpUiEvent {
        if let Some(native) = &mut self.native
            && native.visible
        {
            if let Err(error) = native.hide() {
                self.last_error = Some(error);
            }
            return HelpUiEvent::Closed;
        }
        if self.open {
            self.open = false;
            HelpUiEvent::Closed
        } else {
            HelpUiEvent::Unchanged
        }
    }

    pub fn enable_native_java_help(&mut self, workspace_root: impl AsRef<Path>, locale: &str) {
        self.native = Some(NativeJavaHelp::new(workspace_root, locale));
    }

    #[must_use]
    pub fn native_java_help_enabled(&self) -> bool {
        self.native.is_some()
    }

    #[must_use]
    pub fn search_text(&self) -> &str {
        &self.search_text
    }

    #[must_use]
    pub fn search_enabled(&self) -> bool {
        !java_trim(&self.search_text).is_empty()
    }

    pub fn set_strings(&mut self, strings: HelpUiStrings) {
        self.strings = strings;
    }

    pub fn set_localization(&mut self, localization: HelpUiLocalization) {
        self.strings = localization.strings;
        self.accelerators = localization.accelerators;
        self.search_mnemonic = localization.search_mnemonic;
        self.right_to_left = localization.right_to_left;
    }

    #[must_use]
    pub fn strings(&self) -> &HelpUiStrings {
        &self.strings
    }

    #[must_use]
    pub fn accelerators(&self) -> &HelpUiAccelerators {
        &self.accelerators
    }

    #[must_use]
    pub fn search_mnemonic(&self) -> Option<egui::Key> {
        self.search_mnemonic
    }

    #[must_use]
    pub fn right_to_left(&self) -> bool {
        self.right_to_left
    }

    #[must_use]
    pub fn scroll_target_anchor(&self) -> Option<&str> {
        self.scroll_to_anchor.as_deref()
    }

    pub fn set_search_text(&mut self, text: impl Into<String>) {
        self.search_text = text.into();
        self.session
            .set_highlighted_text(Some(self.search_text.clone()));
        self.rebuild_document();
    }

    pub fn set_locale(&mut self, requested_locale: &str) -> Result<HelpUiEvent, HelpError> {
        self.session.set_locale(requested_locale)?;
        self.search_text.clear();
        self.session.set_highlighted_text(Some(String::new()));
        self.reload_page()?;
        if let Some(native) = &mut self.native
            && let Err(error) = native.set_locale(requested_locale)
        {
            self.last_error = Some(error);
        }
        Ok(HelpUiEvent::PageChanged(self.page.location.clone()))
    }

    pub fn submit_search(&mut self) -> Result<HelpUiEvent, HelpError> {
        if !self.search_enabled() {
            return Ok(HelpUiEvent::Unchanged);
        }
        let navigation = self.session.search(java_trim(&self.search_text))?;
        self.apply_navigation(navigation)
    }

    pub fn show_previous(&mut self) -> Result<HelpUiEvent, HelpError> {
        let navigation = self.session.go_back();
        self.apply_navigation(navigation)
    }

    pub fn show_next(&mut self) -> Result<HelpUiEvent, HelpError> {
        let navigation = self.session.go_forward();
        self.apply_navigation(navigation)
    }

    pub fn activate_href(&mut self, href: &str) -> Result<HelpUiEvent, HelpError> {
        let navigation = self.session.follow_href(href);
        self.apply_navigation(navigation)
    }

    pub fn activate_link(&mut self, index: usize) -> Result<HelpUiEvent, HelpError> {
        let href = self
            .document
            .links
            .get(index)
            .map(|link| link.href.clone())
            .ok_or_else(|| HelpError::InvalidLink(format!("link index {index}")))?;
        self.activate_href(&href)
    }

    pub fn handle_shortcut(&mut self, shortcut: HelpUiShortcut) -> Result<HelpUiEvent, HelpError> {
        match shortcut {
            HelpUiShortcut::ShowPrevious => self.show_previous(),
            HelpUiShortcut::ShowNext => self.show_next(),
            HelpUiShortcut::Search => self.submit_search(),
            HelpUiShortcut::Close => Ok(self.hide()),
        }
    }

    /// Consumes the HelpPane-local accelerators before the host processes its
    /// main-window shortcuts.
    pub fn handle_keyboard_shortcuts(&mut self, context: &egui::Context) -> Vec<HelpUiEvent> {
        if !self.open || self.native.as_ref().is_some_and(|native| native.visible) {
            return Vec::new();
        }
        let shortcut_for = |shortcut| match shortcut {
            HelpUiShortcut::ShowPrevious => self.accelerators.show_previous,
            HelpUiShortcut::ShowNext => self.accelerators.show_next,
            HelpUiShortcut::Search => self.accelerators.search,
            HelpUiShortcut::Close => self.accelerators.close,
        };
        let shortcut = HelpUiShortcut::ALL.into_iter().find(|shortcut| {
            shortcut_for(*shortcut)
                .is_some_and(|binding| context.input_mut(|input| input.consume_shortcut(&binding)))
        });
        if let Some(shortcut) = shortcut {
            let mut events = Vec::new();
            let result = self.handle_shortcut(shortcut);
            self.push_result(result, &mut events);
            return events;
        }
        let mnemonic = self
            .search_mnemonic
            .map(|key| egui::KeyboardShortcut::new(egui::Modifiers::ALT, key));
        if !mnemonic
            .is_some_and(|binding| context.input_mut(|input| input.consume_shortcut(&binding)))
        {
            return Vec::new();
        }
        self.focus_search = true;
        vec![HelpUiEvent::FocusSearch]
    }

    /// Draws the reusable window and returns host-side effects. The caller
    /// should open each OpenExternal URL with its normal browser integration.
    pub fn ui(&mut self, context: &egui::Context) -> Vec<HelpUiEvent> {
        if let Some(native) = &mut self.native {
            let was_visible = native.visible;
            match native.poll() {
                Ok(true) => return Vec::new(),
                Ok(false) if was_visible => return vec![HelpUiEvent::Closed],
                Ok(false) => {}
                Err(error) => self.last_error = Some(error),
            }
        }
        if !self.open {
            return Vec::new();
        }
        let mut events = Vec::new();
        let mut window_open = true;
        let window_title = self.catalog().strings().help_title.clone();
        theme::window(&window_title)
            .id(egui::Id::new("sweet_home_3d_help"))
            .open(&mut window_open)
            .default_size([800.0, 640.0])
            .show(context, |ui| {
                theme::apply(ui);
                self.toolbar_ui(ui, &mut events);
                ui.separator();
                if let Some(error) = &self.last_error {
                    ui.colored_label(Color32::RED, error);
                    ui.separator();
                }
                egui::ScrollArea::vertical()
                    .id_salt("sweet_home_3d_help_page")
                    .show(ui, |ui| {
                        if self.scroll_to_top {
                            ui.scroll_to_cursor(Some(egui::Align::TOP));
                            self.scroll_to_top = false;
                        }
                        ui.heading(&self.document.title);
                        let font_id = ui
                            .style()
                            .text_styles
                            .get(&egui::TextStyle::Body)
                            .cloned()
                            .unwrap_or_else(|| FontId::proportional(12.0));
                        let text_color = ui.visuals().text_color();
                        let anchor_offset = self.scroll_to_anchor.as_deref().and_then(|target| {
                            let target = decode_fragment(target);
                            self.document
                                .anchors
                                .iter()
                                .find(|anchor| anchor.name == target)
                                .map(|anchor| anchor.text_offset)
                        });
                        if let Some(offset) = anchor_offset {
                            if offset > 0 {
                                ui.label(layout_job(
                                    &self.document.runs,
                                    0,
                                    offset,
                                    &font_id,
                                    text_color,
                                ));
                            }
                            ui.scroll_to_cursor(Some(egui::Align::TOP));
                            self.scroll_to_anchor = None;
                            if offset < self.document.text.len() {
                                ui.label(layout_job(
                                    &self.document.runs,
                                    offset,
                                    self.document.text.len(),
                                    &font_id,
                                    text_color,
                                ));
                            }
                        } else {
                            if self.scroll_to_anchor.take().is_some() {
                                ui.scroll_to_cursor(Some(egui::Align::TOP));
                            }
                            ui.label(layout_job(
                                &self.document.runs,
                                0,
                                self.document.text.len(),
                                &font_id,
                                text_color,
                            ));
                        }
                        for image in &self.document.images {
                            ui.add(
                                egui::Image::from_bytes(image.url.clone(), image.bytes.clone())
                                    .max_width(ui.available_width()),
                            );
                        }
                        if !self.document.links.is_empty() {
                            ui.add_space(12.0);
                            ui.strong(&self.strings.links);
                            let links = self.document.links.clone();
                            for (index, link) in links.iter().enumerate() {
                                let response = ui.link(&link.label).on_hover_text(&link.href);
                                if response.clicked() {
                                    match self.activate_link(index) {
                                        Ok(event) => events.push(event),
                                        Err(error) => self.last_error = Some(error.to_string()),
                                    }
                                }
                            }
                        }
                    });
            });
        if !window_open {
            events.push(self.hide());
        }
        events
    }

    fn toolbar_ui(&mut self, ui: &mut egui::Ui, events: &mut Vec<HelpUiEvent>) {
        ui.horizontal(|ui| {
            let state = self.session.state();
            if ui
                .add_enabled(state.can_go_back, egui::Button::new("←"))
                .on_hover_text(&self.strings.previous)
                .clicked()
            {
                let result = self.show_previous();
                self.push_result(result, events);
            }
            if ui
                .add_enabled(state.can_go_forward, egui::Button::new("→"))
                .on_hover_text(&self.strings.next)
                .clicked()
            {
                let result = self.show_next();
                self.push_result(result, events);
            }
            ui.add_space(8.0);
            ui.label(&self.strings.search_label);
            let response = ui.add(
                egui::TextEdit::singleline(&mut self.search_text)
                    .id_source("sweet_home_3d_help_search")
                    .desired_width(180.0),
            );
            if self.focus_search {
                response.request_focus();
                self.focus_search = false;
            }
            if response.changed() {
                self.session
                    .set_highlighted_text(Some(self.search_text.clone()));
                self.rebuild_document();
            }
            let submit =
                response.has_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
            if ui
                .add_enabled(
                    self.search_enabled(),
                    egui::Button::new(&self.strings.search),
                )
                .clicked()
                || submit
            {
                let result = self.submit_search();
                self.push_result(result, events);
            }
        });
    }

    fn push_result(
        &mut self,
        result: Result<HelpUiEvent, HelpError>,
        events: &mut Vec<HelpUiEvent>,
    ) {
        match result {
            Ok(event) => {
                self.last_error = None;
                events.push(event);
            }
            Err(error) => self.last_error = Some(error.to_string()),
        }
    }

    fn apply_navigation(&mut self, navigation: HelpNavigation) -> Result<HelpUiEvent, HelpError> {
        match navigation {
            HelpNavigation::Changed(location) => {
                self.reload_page()?;
                Ok(HelpUiEvent::PageChanged(location))
            }
            HelpNavigation::External(url) => {
                // Clear the backend's one-shot request because the returned
                // event is now the sole host-side effect.
                let _ = self.session.take_external_request();
                Ok(HelpUiEvent::OpenExternal(url))
            }
            HelpNavigation::Unsupported(url) => Ok(HelpUiEvent::UnsupportedLink(url)),
            HelpNavigation::Unchanged => Ok(HelpUiEvent::Unchanged),
        }
    }

    fn reload_page(&mut self) -> Result<(), HelpError> {
        self.page = self.session.current_page()?;
        self.rebuild_document();
        self.scroll_to_anchor = match &self.page.location {
            HelpLocation::Resource { fragment, .. } => fragment.clone(),
            HelpLocation::Url { url } => url
                .rsplit_once('#')
                .map(|(_, fragment)| fragment.to_owned()),
            HelpLocation::Search { .. } => None,
        };
        self.scroll_to_top = self.scroll_to_anchor.is_none();
        self.last_error = None;
        Ok(())
    }

    fn rebuild_document(&mut self) {
        self.document =
            HelpDocumentView::from_page(&self.page, self.session.highlighted_text().as_deref());
    }
}

#[derive(Debug)]
struct HtmlProjection {
    text: String,
    anchors: Vec<ProjectedAnchor>,
    targets: Vec<HelpAnchor>,
}

#[derive(Debug)]
struct ProjectedAnchor {
    href: String,
    label: String,
}

fn project_html(html: &str) -> HtmlProjection {
    let mut text = String::new();
    let mut anchors = Vec::new();
    let mut targets = Vec::new();
    let mut cursor = 0_usize;
    let mut suppressed_depth = 0_usize;
    let mut active_anchor: Option<(String, usize)> = None;
    while cursor < html.len() {
        let Some(relative_open) = html[cursor..].find('<') else {
            if suppressed_depth == 0 {
                push_visible_text(&mut text, &html[cursor..]);
            }
            break;
        };
        let open = cursor + relative_open;
        if suppressed_depth == 0 {
            push_visible_text(&mut text, &html[cursor..open]);
        }
        let Some(relative_close) = html[open..].find('>') else {
            if suppressed_depth == 0 {
                push_visible_text(&mut text, &html[open..]);
            }
            break;
        };
        let close = open + relative_close;
        let raw_tag = html[open + 1..close].trim();
        let closing = raw_tag.starts_with('/');
        let tag_body = raw_tag.trim_start_matches('/').trim_start();
        let name = tag_body
            .split(|character: char| character.is_ascii_whitespace() || character == '/')
            .next()
            .unwrap_or_default()
            .to_ascii_lowercase();
        if !closing && suppressed_depth == 0 {
            if let Some(id) = html_attribute(tag_body, "id") {
                push_anchor_target(&mut targets, id, text.len());
            }
            if name == "a"
                && let Some(anchor_name) = html_attribute(tag_body, "name")
            {
                push_anchor_target(&mut targets, anchor_name, text.len());
            }
        }
        match (closing, name.as_str()) {
            (false, "head" | "script" | "style") => suppressed_depth += 1,
            (true, "head" | "script" | "style") => {
                suppressed_depth = suppressed_depth.saturating_sub(1);
            }
            _ if suppressed_depth > 0 => {}
            (false, "a") => {
                if let Some(href) = html_attribute(tag_body, "href") {
                    active_anchor = Some((href, text.len()));
                }
            }
            (true, "a") => {
                if let Some((href, start)) = active_anchor.take() {
                    let mut label = text.get(start..).unwrap_or_default().trim().to_owned();
                    normalize_visible_whitespace(&mut label);
                    anchors.push(ProjectedAnchor { href, label });
                }
            }
            (false, "img") => {
                if let Some(alt) = html_attribute(tag_body, "alt") {
                    push_visible_text(&mut text, &alt);
                }
            }
            (
                _,
                "br" | "p" | "div" | "li" | "tr" | "td" | "th" | "table" | "ul" | "ol" | "center"
                | "h1" | "h2" | "h3" | "h4",
            ) => {
                push_line_break(&mut text);
            }
            _ => {}
        }
        cursor = close + 1;
    }
    let raw_text = text.clone();
    // Whitespace normalization may reduce offsets. Re-project each raw prefix
    // so named anchors retain their visible-text position.
    for target in &mut targets {
        let mut prefix = raw_text
            .get(..target.text_offset.min(raw_text.len()))
            .unwrap_or_default()
            .to_owned();
        normalize_visible_whitespace(&mut prefix);
        target.text_offset = prefix.len();
    }
    normalize_visible_whitespace(&mut text);
    HtmlProjection {
        text,
        anchors,
        targets,
    }
}

fn push_anchor_target(targets: &mut Vec<HelpAnchor>, name: String, text_offset: usize) {
    if !name.is_empty() && !targets.iter().any(|target| target.name == name) {
        targets.push(HelpAnchor { name, text_offset });
    }
}

fn html_attribute(tag: &str, wanted: &str) -> Option<String> {
    let bytes = tag.as_bytes();
    let mut cursor = tag.find(char::is_whitespace).unwrap_or(tag.len());
    while cursor < bytes.len() {
        while bytes
            .get(cursor)
            .is_some_and(|byte| byte.is_ascii_whitespace())
        {
            cursor += 1;
        }
        let name_start = cursor;
        while bytes
            .get(cursor)
            .is_some_and(|byte| byte.is_ascii_alphanumeric() || matches!(*byte, b'-' | b'_' | b':'))
        {
            cursor += 1;
        }
        if cursor == name_start {
            cursor += 1;
            continue;
        }
        let name = &tag[name_start..cursor];
        while bytes
            .get(cursor)
            .is_some_and(|byte| byte.is_ascii_whitespace())
        {
            cursor += 1;
        }
        if bytes.get(cursor) != Some(&b'=') {
            continue;
        }
        cursor += 1;
        while bytes
            .get(cursor)
            .is_some_and(|byte| byte.is_ascii_whitespace())
        {
            cursor += 1;
        }
        let (value_start, value_end) = match bytes.get(cursor).copied() {
            Some(quote @ (b'\'' | b'"')) => {
                cursor += 1;
                let start = cursor;
                while bytes.get(cursor) != Some(&quote) {
                    cursor += 1;
                    if cursor >= bytes.len() {
                        break;
                    }
                }
                (start, cursor)
            }
            Some(_) => {
                let start = cursor;
                while bytes
                    .get(cursor)
                    .is_some_and(|byte| !byte.is_ascii_whitespace())
                {
                    cursor += 1;
                }
                (start, cursor)
            }
            None => return None,
        };
        if name.eq_ignore_ascii_case(wanted) {
            return Some(decode_html_entities(&tag[value_start..value_end]));
        }
        cursor = cursor.saturating_add(1);
    }
    None
}

fn push_visible_text(output: &mut String, value: &str) {
    output.push_str(&decode_html_entities(value));
}

fn push_line_break(output: &mut String) {
    if !output.ends_with('\n') {
        output.push('\n');
    }
}

fn normalize_visible_whitespace(text: &mut String) {
    let mut output = String::with_capacity(text.len());
    let mut pending_space = false;
    let mut line_breaks = 0_usize;
    for character in text.chars() {
        match character {
            '\r' => {}
            '\n' => {
                while output.ends_with(' ') {
                    output.pop();
                }
                line_breaks = (line_breaks + 1).min(2);
                pending_space = false;
            }
            character if character.is_whitespace() => pending_space = !output.is_empty(),
            character => {
                for _ in 0..line_breaks {
                    if !output.is_empty() {
                        output.push('\n');
                    }
                }
                line_breaks = 0;
                if pending_space && !output.ends_with([' ', '\n']) {
                    output.push(' ');
                }
                pending_space = false;
                output.push(character);
            }
        }
    }
    *text = output.trim().to_owned();
}

fn decode_html_entities(value: &str) -> String {
    let mut output = String::with_capacity(value.len());
    let mut cursor = 0_usize;
    while let Some(relative_ampersand) = value[cursor..].find('&') {
        let ampersand = cursor + relative_ampersand;
        output.push_str(&value[cursor..ampersand]);
        let Some(relative_semicolon) = value[ampersand..].find(';') else {
            output.push_str(&value[ampersand..]);
            return output;
        };
        let semicolon = ampersand + relative_semicolon;
        let entity = &value[ampersand + 1..semicolon];
        let decoded = match entity {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" | "#39" => Some('\''),
            "nbsp" => Some(' '),
            "copy" => Some('©'),
            "reg" => Some('®'),
            "ndash" => Some('–'),
            "mdash" => Some('—'),
            "hellip" => Some('…'),
            numeric if numeric.starts_with("#x") || numeric.starts_with("#X") => {
                u32::from_str_radix(&numeric[2..], 16)
                    .ok()
                    .and_then(char::from_u32)
            }
            numeric if numeric.starts_with('#') => {
                numeric[1..].parse::<u32>().ok().and_then(char::from_u32)
            }
            _ => None,
        };
        if let Some(character) = decoded {
            output.push(character);
        } else {
            output.push_str(&value[ampersand..=semicolon]);
        }
        cursor = semicolon + 1;
    }
    output.push_str(&value[cursor..]);
    output
}

fn highlight_ranges(text: &str, highlighted_text: &str) -> Vec<(usize, usize)> {
    let (folded, mapping) = folded_with_mapping(text);
    let mut ranges = Vec::new();
    for word in highlighted_text
        .split(|character| {
            matches!(
                character,
                ' ' | '\t' | '\n' | '\u{000b}' | '\u{000c}' | '\r'
            )
        })
        .map(|word| word.chars().collect::<Vec<_>>())
        .filter(|word| !word.is_empty())
    {
        let mut start = 0_usize;
        while start < folded.len().saturating_sub(1) {
            if folded[start..].starts_with(&word) {
                let range = (mapping[start].0, mapping[start + word.len() - 1].1);
                ranges.push(range);
                start = start.saturating_add(word.len() + 1);
            } else {
                start += 1;
            }
        }
    }
    ranges.sort_unstable();
    let mut merged: Vec<(usize, usize)> = Vec::new();
    for range in ranges {
        if let Some(last) = merged.last_mut()
            && range.0 <= last.1
        {
            last.1 = last.1.max(range.1);
            continue;
        }
        merged.push(range);
    }
    merged
}

fn folded_with_mapping(value: &str) -> (Vec<char>, Vec<(usize, usize)>) {
    let mut folded = Vec::new();
    let mut mapping = Vec::new();
    let mut characters = value.char_indices().peekable();
    while let Some((start, character)) = characters.next() {
        let end = characters.peek().map_or(value.len(), |(index, _)| *index);
        for folded_character in character.to_lowercase() {
            folded.push(folded_character);
            mapping.push((start, end));
        }
    }
    (folded, mapping)
}

fn text_runs(text: &str, ranges: &[(usize, usize)]) -> Vec<HelpTextRun> {
    if text.is_empty() {
        return Vec::new();
    }
    let mut runs = Vec::new();
    let mut cursor = 0_usize;
    for &(start, end) in ranges {
        if start > cursor {
            runs.push(HelpTextRun {
                text: text[cursor..start].to_owned(),
                highlighted: false,
            });
        }
        if end > start {
            runs.push(HelpTextRun {
                text: text[start..end].to_owned(),
                highlighted: true,
            });
        }
        cursor = cursor.max(end);
    }
    if cursor < text.len() {
        runs.push(HelpTextRun {
            text: text[cursor..].to_owned(),
            highlighted: false,
        });
    }
    runs
}

fn layout_job(
    runs: &[HelpTextRun],
    range_start: usize,
    range_end: usize,
    font_id: &FontId,
    text_color: Color32,
) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    let mut cursor = 0_usize;
    for run in runs {
        let start = cursor;
        let end = start + run.text.len();
        cursor = end;
        let visible_start = start.max(range_start);
        let visible_end = end.min(range_end);
        if visible_start >= visible_end {
            continue;
        }
        let text = &run.text[visible_start - start..visible_end - start];
        job.append(
            text,
            0.0,
            TextFormat {
                font_id: font_id.clone(),
                color: text_color,
                background: if run.highlighted {
                    Color32::from_rgb(255, 204, 51)
                } else {
                    Color32::TRANSPARENT
                },
                ..TextFormat::default()
            },
        );
    }
    job
}

fn shortcut_from_stroke(stroke: Option<&KeyStroke>) -> Option<egui::KeyboardShortcut> {
    let stroke = stroke?;
    let key = egui_key(&stroke.key)?;
    let mut modifiers = egui::Modifiers::NONE;
    for modifier in &stroke.modifiers {
        modifiers |= match modifier {
            KeyModifier::Control => egui::Modifiers::CTRL,
            KeyModifier::Meta => egui::Modifiers::MAC_CMD,
            KeyModifier::Alt | KeyModifier::AltGraph => egui::Modifiers::ALT,
            KeyModifier::Shift => egui::Modifiers::SHIFT,
        };
    }
    Some(egui::KeyboardShortcut::new(modifiers, key))
}

fn egui_key(value: &str) -> Option<egui::Key> {
    Some(match value.to_ascii_uppercase().as_str() {
        "A" => egui::Key::A,
        "B" => egui::Key::B,
        "C" => egui::Key::C,
        "D" => egui::Key::D,
        "E" => egui::Key::E,
        "F" => egui::Key::F,
        "G" => egui::Key::G,
        "H" => egui::Key::H,
        "I" => egui::Key::I,
        "J" => egui::Key::J,
        "K" => egui::Key::K,
        "L" => egui::Key::L,
        "M" => egui::Key::M,
        "N" => egui::Key::N,
        "O" => egui::Key::O,
        "P" => egui::Key::P,
        "Q" => egui::Key::Q,
        "R" => egui::Key::R,
        "S" => egui::Key::S,
        "T" => egui::Key::T,
        "U" => egui::Key::U,
        "V" => egui::Key::V,
        "W" => egui::Key::W,
        "X" => egui::Key::X,
        "Y" => egui::Key::Y,
        "Z" => egui::Key::Z,
        "F1" => egui::Key::F1,
        "F2" => egui::Key::F2,
        "F3" => egui::Key::F3,
        "F4" => egui::Key::F4,
        "F5" => egui::Key::F5,
        "F6" => egui::Key::F6,
        "F7" => egui::Key::F7,
        "F8" => egui::Key::F8,
        "F9" => egui::Key::F9,
        "F10" => egui::Key::F10,
        "F11" => egui::Key::F11,
        "F12" => egui::Key::F12,
        "ENTER" => egui::Key::Enter,
        "ESCAPE" => egui::Key::Escape,
        "SPACE" => egui::Key::Space,
        "TAB" => egui::Key::Tab,
        _ => return None,
    })
}

fn decode_fragment(fragment: &str) -> String {
    let bytes = fragment.as_bytes();
    let mut output = Vec::with_capacity(bytes.len());
    let mut cursor = 0_usize;
    while cursor < bytes.len() {
        if bytes[cursor] == b'%'
            && cursor + 2 < bytes.len()
            && let (Some(high), Some(low)) = (hex(bytes[cursor + 1]), hex(bytes[cursor + 2]))
        {
            output.push(high * 16 + low);
            cursor += 3;
        } else {
            output.push(bytes[cursor]);
            cursor += 1;
        }
    }
    String::from_utf8(output).unwrap_or_else(|_| fragment.to_owned())
}

fn hex(value: u8) -> Option<u8> {
    match value {
        b'0'..=b'9' => Some(value - b'0'),
        b'a'..=b'f' => Some(value - b'a' + 10),
        b'A'..=b'F' => Some(value - b'A' + 10),
        _ => None,
    }
}

fn projection_hash(text: &str, runs: &[HelpTextRun], links: &[HelpUiLink]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    let mut add = |value: &[u8]| {
        for byte in value {
            hash = (hash ^ u64::from(*byte)).wrapping_mul(0x0000_0100_0000_01b3);
        }
    };
    add(text.as_bytes());
    for run in runs {
        add(&[u8::from(run.highlighted)]);
        add(run.text.as_bytes());
    }
    for link in links {
        add(link.label.as_bytes());
        add(link.href.as_bytes());
    }
    hash
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};

    use sh3d_help::{HelpLimits, HelpLink};
    use sh3d_i18n::{I18nLimits, LabelPlatform, R9047_SUPPORTED_LANGUAGES};

    use super::*;

    fn repository_root() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .ancestors()
            .nth(3)
            .unwrap()
            .to_owned()
    }

    fn java_viewcontroller_root() -> PathBuf {
        repository_root().join(
            "sweethome3d-code-r9047-trunk/SweetHome3D/src/com/eteks/sweethome3d/viewcontroller",
        )
    }

    fn desktop_help(locale: &str) -> DesktopHelp {
        let catalog =
            HelpCatalog::from_directory(java_viewcontroller_root(), locale, HelpLimits::default())
                .unwrap();
        DesktopHelp::from_catalog(catalog).unwrap()
    }

    fn i18n(locale: &str) -> I18nCatalog {
        I18nCatalog::from_directory(
            repository_root().join("sweethome3d-code-r9047-trunk/SweetHome3D/src"),
            locale,
            Some("US"),
            I18nLimits::default(),
        )
        .unwrap()
    }

    #[test]
    fn bundled_index_projects_readable_text_labels_and_canonical_hash() {
        let help = desktop_help("en");
        assert_eq!(help.page().title, "Sweet Home 3D Help");
        assert_eq!(help.page().semantic_hash64, 15_947_637_293_847_011_376);
        assert!(help.document().text.contains("Discover Sweet Home 3D"));
        assert!(!help.document().images.is_empty());
        assert!(
            help.document()
                .links
                .iter()
                .any(|link| link.label == "Sweet Home 3D User Interface")
        );
        assert!(help.document().links.iter().any(|link| link.label == "FAQ"));
        assert_eq!(
            help.document().projection_hash64,
            15_243_818_621_421_221_434
        );
    }

    #[test]
    fn history_branching_external_delegation_and_hide_match_help_pane() {
        let mut help = desktop_help("en");
        help.show();
        assert!(help.is_open());
        let initial = help.session_state();
        let external = help
            .document()
            .links
            .iter()
            .find(|link| matches!(link.target, HelpLink::External(_)))
            .unwrap()
            .href
            .clone();
        assert!(matches!(
            help.activate_href(&external).unwrap(),
            HelpUiEvent::OpenExternal(_)
        ));
        assert_eq!(help.session_state().history_len, initial.history_len);

        let internal = help
            .document()
            .links
            .iter()
            .find(|link| matches!(link.target, HelpLink::Internal(_)))
            .unwrap()
            .href
            .clone();
        assert!(matches!(
            help.activate_href(&internal).unwrap(),
            HelpUiEvent::PageChanged(_)
        ));
        assert!(help.session_state().can_go_back);
        assert!(matches!(
            help.show_previous().unwrap(),
            HelpUiEvent::PageChanged(_)
        ));
        assert!(help.session_state().can_go_forward);

        help.set_search_text("furniture");
        assert!(matches!(
            help.submit_search().unwrap(),
            HelpUiEvent::PageChanged(HelpLocation::Search { .. })
        ));
        assert!(!help.session_state().can_go_forward);
        assert!(help.page().search_results.as_ref().unwrap().hits.len() >= 10);
        assert_eq!(help.hide(), HelpUiEvent::Closed);
        assert!(!help.is_open());
        help.show();
        assert!(matches!(help.page().location, HelpLocation::Search { .. }));
    }

    #[test]
    fn typing_highlights_regular_pages_but_not_search_results() {
        let mut help = desktop_help("en");
        assert!(!help.search_enabled());
        help.set_search_text("sweet home");
        assert!(help.search_enabled());
        assert!(
            help.document()
                .runs
                .iter()
                .filter(|run| run.highlighted)
                .count()
                >= 2
        );

        // HelpPane lowercases document text but not the user-entered words.
        help.set_search_text("SWEET");
        assert!(!help.document().runs.iter().any(|run| run.highlighted));
        help.set_search_text("sweet");
        help.submit_search().unwrap();
        assert!(!help.document().runs.iter().any(|run| run.highlighted));
        assert_eq!(help.session_state().highlighted_text, None);
    }

    #[test]
    fn locale_change_clears_search_and_resets_history() {
        let mut help = desktop_help("en");
        let internal = help
            .document()
            .links
            .iter()
            .find(|link| matches!(link.target, HelpLink::Internal(_)))
            .unwrap()
            .href
            .clone();
        help.activate_href(&internal).unwrap();
        help.set_search_text("wall");
        assert!(help.session_state().can_go_back);

        help.set_locale("fr_FR").unwrap();
        assert_eq!(help.search_text(), "");
        assert!(!help.search_enabled());
        assert_eq!(help.session_state().history_len, 1);
        assert!(!help.session_state().can_go_back);
        assert_eq!(help.catalog().content_locale(), "fr");
        assert_eq!(help.page().title, "Aide Sweet Home 3D");
    }

    #[test]
    fn html_projection_is_bounded_by_backend_page_and_decodes_visible_content() {
        let projection = project_html(
            "<style>hidden</style><h1>Title &amp; more</h1><p>Hello&nbsp;world<br>next</p>\
             <a href='topic.html?x=1&amp;y=2'>Read <b>topic</b></a>\
             <a name='target'></a><p id='second'>After anchor</p><script>hidden</script>",
        );
        assert!(!projection.text.contains("hidden"));
        assert!(projection.text.contains("Title & more"));
        assert!(projection.text.contains("Hello world\nnext"));
        assert_eq!(projection.anchors[0].href, "topic.html?x=1&y=2");
        assert_eq!(projection.anchors[0].label, "Read topic");
        assert!(
            projection
                .targets
                .iter()
                .any(|target| target.name == "target")
        );
        assert!(
            projection
                .targets
                .iter()
                .any(|target| target.name == "second")
        );

        let ranges = highlight_ranges("Straße and wallwall", "straße wall");
        let runs = text_runs("Straße and wallwall", &ranges);
        assert_eq!(
            runs.iter().filter(|run| run.highlighted).count(),
            2,
            "Java's +1 highlight scan deliberately skips the adjacent wall"
        );
    }

    #[test]
    fn r9047_help_pane_interactions_are_source_pinned() {
        let swing = java_viewcontroller_root().join("../swing/HelpPane.java");
        let source = fs::read_to_string(swing).unwrap();
        for assertion in [
            "searchTextField.getText().trim()",
            "controller.setHighlightedText(searchTextField.getText())",
            "controller.showPage(ev.getURL())",
            "SwingTools.showDocumentInBrowser(controller.getBrowserPage())",
            "showPreviousAction.setEnabled(controller.isPreviousPageEnabled())",
            "showNextAction.setEnabled(controller.isNextPageEnabled())",
            "helpPane.searchTextField.setText(\"\")",
            "this.frame.setDefaultCloseOperation(JFrame.HIDE_ON_CLOSE)",
        ] {
            assert!(
                source.contains(assertion),
                "missing source assertion: {assertion}"
            );
        }
    }

    #[test]
    fn help_pane_accelerators_follow_the_platform_profile() {
        let command = if cfg!(target_os = "macos") {
            egui::Modifiers::MAC_CMD
        } else {
            egui::Modifiers::CTRL
        };
        let accelerators = HelpUiAccelerators::default();
        assert_eq!(
            accelerators.show_previous,
            Some(egui::KeyboardShortcut::new(command, egui::Key::P))
        );
        assert_eq!(
            accelerators.show_next,
            Some(egui::KeyboardShortcut::new(command, egui::Key::N))
        );
        assert_eq!(
            accelerators.search,
            Some(egui::KeyboardShortcut::new(command, egui::Key::F))
        );
        assert_eq!(
            accelerators.close,
            Some(if cfg!(target_os = "macos") {
                egui::KeyboardShortcut::new(egui::Modifiers::MAC_CMD, egui::Key::W)
            } else {
                egui::KeyboardShortcut::new(egui::Modifiers::ALT, egui::Key::F4)
            })
        );
    }

    #[test]
    fn open_help_consumes_local_accelerators_before_the_main_window() {
        fn key_input(key: egui::Key, modifiers: egui::Modifiers) -> egui::RawInput {
            let mut input = egui::RawInput::default();
            input.events.push(egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers,
            });
            input
        }

        let mut help = desktop_help("en");
        help.show();
        let context = egui::Context::default();
        let command = if cfg!(target_os = "macos") {
            egui::Modifiers::MAC_CMD
        } else {
            egui::Modifiers::CTRL
        };
        let mut events = Vec::new();
        let mut output = context.run_ui(key_input(egui::Key::F, command), |ui| {
            events = help.handle_keyboard_shortcuts(ui.ctx());
        });
        output.textures_delta.clear();
        assert_eq!(events, [HelpUiEvent::Unchanged]);
        assert!(help.is_open());

        if !cfg!(target_os = "macos") {
            let mut output = context.run_ui(key_input(egui::Key::S, egui::Modifiers::ALT), |ui| {
                events = help.handle_keyboard_shortcuts(ui.ctx());
            });
            output.textures_delta.clear();
            assert_eq!(events, [HelpUiEvent::FocusSearch]);
        }

        let (close_key, close_modifiers) = if cfg!(target_os = "macos") {
            (egui::Key::W, egui::Modifiers::MAC_CMD)
        } else {
            (egui::Key::F4, egui::Modifiers::ALT)
        };
        let mut output = context.run_ui(key_input(close_key, close_modifiers), |ui| {
            events = help.handle_keyboard_shortcuts(ui.ctx());
        });
        output.textures_delta.clear();
        assert_eq!(events, [HelpUiEvent::Closed]);
        assert!(!help.is_open());
    }

    #[test]
    fn all_java_locales_load_help_labels_mnemonics_and_accelerators() {
        let fixture = include_str!("../../sh3d-i18n/tests/fixtures/java_help_i18n.tsv");
        let lines = fixture
            .lines()
            .filter(|line| line.starts_with("locale\t"))
            .collect::<Vec<_>>();
        assert_eq!(lines.len(), R9047_SUPPORTED_LANGUAGES.len());
        for line in lines {
            let fields = line.split('\t').collect::<Vec<_>>();
            let language = fields[1];
            let localization = HelpUiLocalization::from_catalog(
                &i18n(language),
                "Windows 11",
                LabelPlatform::Other,
            )
            .unwrap();
            assert_eq!(localization.strings.previous, fields[5], "{language}");
            assert_eq!(localization.strings.next, fields[6], "{language}");
            assert_eq!(localization.strings.search, fields[7], "{language}");
            assert_eq!(localization.strings.search_label, fields[8], "{language}");
            assert_eq!(
                localization.search_mnemonic,
                egui_key(fields[9]),
                "{language}"
            );
            assert_eq!(
                localization.accelerators.show_previous,
                Some(egui::KeyboardShortcut::new(
                    egui::Modifiers::CTRL,
                    egui::Key::P
                ))
            );
            assert_eq!(
                localization.accelerators.show_next,
                Some(egui::KeyboardShortcut::new(
                    egui::Modifiers::CTRL,
                    egui::Key::N
                ))
            );
            assert_eq!(
                localization.accelerators.search,
                Some(egui::KeyboardShortcut::new(
                    egui::Modifiers::CTRL,
                    egui::Key::F
                ))
            );
            assert_eq!(
                localization.accelerators.close,
                Some(egui::KeyboardShortcut::new(
                    egui::Modifiers::ALT,
                    egui::Key::F4
                ))
            );
            assert!(!localization.right_to_left);
        }

        let japanese =
            HelpUiLocalization::from_catalog(&i18n("ja"), "Mac OS X", LabelPlatform::MacOs)
                .unwrap();
        assert_eq!(japanese.strings.search_label, "検索:");
        assert_eq!(japanese.search_mnemonic, None);
        assert_eq!(
            japanese.accelerators.search,
            Some(egui::KeyboardShortcut::new(
                egui::Modifiers::MAC_CMD,
                egui::Key::F
            ))
        );
    }

    #[test]
    fn fragment_navigation_targets_named_anchor_and_keeps_history() {
        let mut help = desktop_help("en");
        assert!(matches!(
            help.activate_href("tips.html#anchor").unwrap(),
            HelpUiEvent::PageChanged(HelpLocation::Url { .. })
        ));
        assert_eq!(help.scroll_target_anchor(), Some("anchor"));
        assert!(
            help.document()
                .anchors
                .iter()
                .any(|anchor| anchor.name == "anchor")
        );
        assert!(help.session_state().can_go_back);
    }

    #[test]
    fn trusted_jvm_help_frame_is_reused_localized_and_hidden() {
        let root = repository_root();
        let config = JavaPluginHostConfig::bundled(&root);
        if !config.java.is_file() || !config.javac.is_file() || !config.sweet_home_jar.is_file() {
            return;
        }
        let mut help = desktop_help("en");
        help.enable_native_java_help(&root, "en_US");
        assert!(help.native_java_help_enabled());
        help.show();
        assert!(help.is_open());
        assert!(matches!(
            help.set_locale("fr_FR").unwrap(),
            HelpUiEvent::PageChanged(_)
        ));
        assert_eq!(help.catalog().content_locale(), "fr");
        assert_eq!(help.hide(), HelpUiEvent::Closed);
        assert!(!help.is_open());
    }
}
