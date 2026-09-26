//! Bounded, UI-neutral Sweet Home 3D help content and navigation backend.
//!
//! The model follows r9047 `HelpController`: HTTP(S) links are delegated to the
//! system browser, local pages have linear back/forward history, language
//! changes reset that history, and search crawls local HTML links from the
//! localized index with title matches weighted twice.

mod html;
mod jvm;
mod source;

pub use jvm::*;
pub use source::*;

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::Arc;

use java_properties::PropertiesIter;
use url::Url;

use crate::html::{ParsedAssetKind, ParsedHtml, decode_and_parse};

pub const HELP_BACKEND_GAPS: &[&str] = &[];

const HELP_PREFIX: &str = "resources/help";
const DEFAULT_INDEX: &str = "resources/help/en/index.html";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HelpLimits {
    pub max_resource_bytes: usize,
    pub max_resource_entries: usize,
    pub max_search_pages: usize,
    pub max_search_total_bytes: usize,
    pub max_links_per_page: usize,
    pub max_assets_per_page: usize,
    pub max_asset_total_bytes: usize,
    pub max_history_entries: usize,
    pub max_query_chars: usize,
}

impl Default for HelpLimits {
    fn default() -> Self {
        Self {
            max_resource_bytes: 8 * 1024 * 1024,
            max_resource_entries: 4_096,
            max_search_pages: 512,
            max_search_total_bytes: 32 * 1024 * 1024,
            max_links_per_page: 2_048,
            max_assets_per_page: 512,
            max_asset_total_bytes: 16 * 1024 * 1024,
            max_history_entries: usize::MAX,
            max_query_chars: 1_024,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HelpStrings {
    pub help_title: String,
    pub search_result: String,
    pub search_not_found: String,
    pub search_found: String,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum HelpLocation {
    Resource {
        path: String,
        fragment: Option<String>,
    },
    Search {
        query: String,
        id: String,
    },
    Url {
        url: String,
    },
}

impl HelpLocation {
    #[must_use]
    pub fn resource(path: impl Into<String>) -> Self {
        Self::Resource {
            path: path.into(),
            fragment: None,
        }
    }

    #[must_use]
    pub fn as_url(&self) -> String {
        match self {
            Self::Resource { path, fragment } => {
                let mut url = format!("help:///{path}");
                if let Some(fragment) = fragment {
                    url.push('#');
                    url.push_str(fragment);
                }
                url
            }
            Self::Search { id, .. } => format!("search://127.0.0.1/{id}"),
            Self::Url { url } => url.clone(),
        }
    }

    fn resource_path(&self) -> Option<&str> {
        match self {
            Self::Resource { path, .. } => Some(path),
            Self::Search { .. } | Self::Url { .. } => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HelpLink {
    Internal(HelpLocation),
    External(String),
    Unsupported(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HelpPageLink {
    pub href: String,
    pub target: HelpLink,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HelpSearchHit {
    pub location: HelpLocation,
    pub title: String,
    pub relevance: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HelpSearchResults {
    pub query: String,
    pub hits: Vec<HelpSearchHit>,
    pub crawled_pages: usize,
    pub crawled_bytes: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HelpPage {
    pub location: HelpLocation,
    pub title: String,
    pub charset: String,
    pub html: String,
    pub links: Vec<HelpPageLink>,
    pub assets: Vec<HelpPageAsset>,
    pub search_results: Option<HelpSearchResults>,
    pub semantic_hash64: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HelpAssetKind {
    Stylesheet,
    Image,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HelpPageAsset {
    pub kind: HelpAssetKind,
    pub href: String,
    pub resolved_url: String,
    pub media_type: String,
    pub bytes: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HelpResource {
    pub path: String,
    pub media_type: String,
    pub bytes: Vec<u8>,
}

pub struct HelpCatalog {
    source: Arc<dyn HelpSource>,
    limits: HelpLimits,
    requested_locale: String,
    selected_locale: String,
    effective_locale: String,
    content_locale: String,
    index: HelpLocation,
    strings: HelpStrings,
    resource_locales: BTreeSet<String>,
    bundle_locales: BTreeSet<String>,
    jdk_oracle: Option<Arc<JdkHelpOracle>>,
}

impl std::fmt::Debug for HelpCatalog {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("HelpCatalog")
            .field("requested_locale", &self.requested_locale)
            .field("selected_locale", &self.selected_locale)
            .field("effective_locale", &self.effective_locale)
            .field("content_locale", &self.content_locale)
            .field("index", &self.index)
            .field("strings", &self.strings)
            .field("resource_locales", &self.resource_locales)
            .field("bundle_locales", &self.bundle_locales)
            .field("jdk_oracle", &self.jdk_oracle.is_some())
            .finish_non_exhaustive()
    }
}

impl HelpCatalog {
    pub fn new(
        source: Arc<dyn HelpSource>,
        requested_locale: &str,
        limits: HelpLimits,
    ) -> Result<Self, HelpError> {
        if limits.max_history_entries == 0 {
            return Err(HelpError::Limit("history entries"));
        }
        let resource_locales = discover_resource_locales(source.as_ref(), limits)?;
        let bundle_locales = discover_bundle_locales(source.as_ref(), limits)?;
        let mut catalog = Self {
            source,
            limits,
            requested_locale: String::new(),
            selected_locale: String::new(),
            effective_locale: String::new(),
            content_locale: String::new(),
            index: HelpLocation::resource(DEFAULT_INDEX),
            strings: default_strings(),
            resource_locales,
            bundle_locales,
            jdk_oracle: None,
        };
        catalog.set_locale(requested_locale)?;
        Ok(catalog)
    }

    pub fn from_directory(
        root: impl AsRef<std::path::Path>,
        requested_locale: &str,
        limits: HelpLimits,
    ) -> Result<Self, HelpError> {
        Self::new(
            Arc::new(DirectoryHelpSource::new(root)?),
            requested_locale,
            limits,
        )
    }

    #[must_use]
    pub fn with_jdk_oracle(mut self, oracle: Arc<JdkHelpOracle>) -> Self {
        self.jdk_oracle = Some(oracle);
        self
    }

    #[must_use]
    pub fn uses_jdk_oracle(&self) -> bool {
        self.jdk_oracle.is_some()
    }

    #[must_use]
    pub fn requested_locale(&self) -> &str {
        &self.requested_locale
    }

    #[must_use]
    pub fn content_locale(&self) -> &str {
        &self.content_locale
    }

    #[must_use]
    pub fn selected_locale(&self) -> &str {
        &self.selected_locale
    }

    #[must_use]
    pub fn effective_locale(&self) -> &str {
        &self.effective_locale
    }

    #[must_use]
    pub fn strings(&self) -> &HelpStrings {
        &self.strings
    }

    #[must_use]
    pub fn index(&self) -> &HelpLocation {
        &self.index
    }

    #[must_use]
    pub fn resource_locales(&self) -> &BTreeSet<String> {
        &self.resource_locales
    }

    #[must_use]
    pub fn bundle_locales(&self) -> &BTreeSet<String> {
        &self.bundle_locales
    }

    pub fn set_locale(&mut self, requested_locale: &str) -> Result<(), HelpError> {
        let requested_locale = normalize_locale(requested_locale)?;
        let selected_locale = select_bundle_locale(&requested_locale, &self.bundle_locales);
        let properties = load_localized_bundle(
            self.source.as_ref(),
            &selected_locale,
            self.limits.max_resource_bytes,
        )?;
        let index_property = properties
            .get("HelpController.helpIndex")
            .map(String::as_str)
            .unwrap_or(DEFAULT_INDEX);
        let absolute_index = Url::parse(index_property).ok();
        let index = if let Some(ref url) = absolute_index
            && matches!(url.scheme(), "http" | "https")
        {
            HelpLocation::Url {
                url: java_url_external_form(url),
            }
        } else if let Some(ref url) = absolute_index
            && self
                .source
                .read_external_url(url.as_str(), self.limits.max_resource_bytes)?
                .is_some()
        {
            HelpLocation::Url {
                url: java_url_external_form(url),
            }
        } else if let Ok(path) = java_help_resource_path(index_property)
            && self
                .source
                .read(&path, self.limits.max_resource_bytes)?
                .is_some()
        {
            HelpLocation::resource(path)
        } else if self
            .source
            .read(DEFAULT_INDEX, self.limits.max_resource_bytes)?
            .is_some()
        {
            HelpLocation::resource(DEFAULT_INDEX)
        } else {
            return Err(HelpError::NoHelpIndex);
        };
        self.requested_locale = requested_locale;
        self.selected_locale = selected_locale;
        self.effective_locale =
            effective_help_locale(&self.requested_locale, &self.selected_locale);
        self.content_locale = match &index {
            HelpLocation::Resource { path, .. } => locale_from_help_path(path),
            HelpLocation::Url { url } => Url::parse(url)
                .ok()
                .and_then(|url| locale_from_help_path(url.path())),
            HelpLocation::Search { .. } => None,
        }
        .unwrap_or_else(|| "en".to_owned());
        self.index = index;
        self.strings = HelpStrings {
            help_title: localized(
                &properties,
                "HelpController.helpTitle",
                "Sweet Home 3D Help",
            ),
            search_result: localized(&properties, "HelpController.searchResult", "Result search"),
            search_not_found: localized(
                &properties,
                "HelpController.searchNotFound",
                "Your search <b>%s</b> did not match any documents.",
            ),
            search_found: localized(
                &properties,
                "HelpController.searchFound",
                "Your search <b>%s</b> was found in the following documents.",
            ),
        };
        Ok(())
    }

    pub fn load_page(&self, location: &HelpLocation) -> Result<HelpPage, HelpError> {
        match location {
            HelpLocation::Resource { .. } | HelpLocation::Url { .. } => {
                self.load_document(location).map(|document| document.page)
            }
            HelpLocation::Search { query, id } => self.search_page(query, id),
        }
    }

    pub fn load_resource(&self, path: &str) -> Result<HelpResource, HelpError> {
        let path = java_help_resource_path(path)?;
        let bytes = self
            .source
            .read(&path, self.limits.max_resource_bytes)?
            .ok_or_else(|| HelpError::MissingResource(path.clone()))?;
        Ok(HelpResource {
            media_type: media_type(&path).to_owned(),
            path,
            bytes,
        })
    }

    pub fn classify_link(&self, base: &HelpLocation, href: &str) -> HelpLink {
        let external_base = self.external_url_for_location(base).ok().flatten();
        if let (Some(oracle), Some(external_base)) = (&self.jdk_oracle, external_base.as_deref())
            && let Ok(normalized) = oracle.normalize_url(external_base, href.trim())
        {
            return if normalized.browser_page {
                HelpLink::External(normalized.resolved)
            } else {
                HelpLink::Internal(HelpLocation::Url {
                    url: normalized.resolved,
                })
            };
        }
        classify_link(base, external_base.as_deref(), href, &self.index)
    }

    pub fn search(&self, query: &str) -> Result<HelpSearchResults, HelpError> {
        if query.is_empty() {
            return Err(HelpError::EmptySearch);
        }
        if query.chars().count() > self.limits.max_query_chars {
            return Err(HelpError::Limit("search query characters"));
        }
        if let Some(oracle) = &self.jdk_oracle {
            return self.search_with_jdk(query, oracle);
        }
        let words = java_split_whitespace(query)
            .into_iter()
            .map(java_lowercase)
            .collect::<Vec<_>>();
        let search_index = self
            .external_url_for_location(&self.index)?
            .map_or_else(|| self.index.clone(), |url| HelpLocation::Url { url });
        let mut pending = VecDeque::from([search_index.clone()]);
        let mut queued = BTreeSet::from([search_index]);
        let mut hits = Vec::new();
        let mut crawled_pages = 0_usize;
        let mut crawled_bytes = 0_usize;
        while let Some(location) = pending.pop_front() {
            if crawled_pages >= self.limits.max_search_pages {
                return Err(HelpError::Limit("search pages"));
            }
            let document = match self.load_document(&location) {
                Ok(document) => document,
                Err(
                    HelpError::MissingResource(_)
                    | HelpError::UnsupportedEncoding(_)
                    | HelpError::UnsupportedPageUrl(_)
                    | HelpError::Network { .. },
                ) => continue,
                Err(error) => return Err(error),
            };
            crawled_pages += 1;
            crawled_bytes = crawled_bytes
                .checked_add(document.byte_len)
                .ok_or(HelpError::Limit("search bytes"))?;
            if crawled_bytes > self.limits.max_search_total_bytes {
                return Err(HelpError::Limit("search bytes"));
            }
            let relevance = search_relevance(&document.parsed, &words);
            if relevance > 0 {
                hits.push(HelpSearchHit {
                    location: location.clone(),
                    title: document.page.title.clone(),
                    relevance,
                });
            }
            for link in &document.page.links {
                let HelpLink::Internal(candidate) = &link.target else {
                    continue;
                };
                if location_has_html_file(candidate) {
                    let candidate = without_fragment(candidate.clone());
                    if queued.insert(candidate.clone()) {
                        pending.push_back(candidate);
                    }
                }
            }
        }
        hits.sort_by_key(|hit| std::cmp::Reverse(hit.relevance));
        Ok(HelpSearchResults {
            query: query.to_owned(),
            hits,
            crawled_pages,
            crawled_bytes,
        })
    }

    fn search_with_jdk(
        &self,
        query: &str,
        oracle: &JdkHelpOracle,
    ) -> Result<HelpSearchResults, HelpError> {
        let index_url = self
            .external_url_for_location(&self.index)?
            .ok_or_else(|| HelpError::Jvm("exact Help source has no canonical URL".to_owned()))?;
        let index = HelpLocation::Url { url: index_url };
        let mut pending = VecDeque::from([index.clone()]);
        let mut queued = BTreeSet::from([index.as_url()]);
        let mut hits = Vec::new();
        let mut crawled_pages = 0_usize;
        let mut crawled_bytes = 0_usize;
        while let Some(location) = pending.pop_front() {
            if crawled_pages >= self.limits.max_search_pages {
                return Err(HelpError::Limit("search pages"));
            }
            let bytes = match self.read_document_bytes(&location) {
                Ok(bytes) => bytes,
                Err(
                    HelpError::MissingResource(_)
                    | HelpError::UnsupportedEncoding(_)
                    | HelpError::UnsupportedPageUrl(_)
                    | HelpError::Network { .. },
                ) => continue,
                Err(error) => return Err(error),
            };
            crawled_pages += 1;
            crawled_bytes = crawled_bytes
                .checked_add(bytes.len())
                .ok_or(HelpError::Limit("search bytes"))?;
            if crawled_bytes > self.limits.max_search_total_bytes {
                return Err(HelpError::Limit("search bytes"));
            }
            let parsed =
                oracle.parse_document(&self.effective_locale, &location.as_url(), query, &bytes)?;
            if parsed.relevance > 0 {
                hits.push(HelpSearchHit {
                    location: location.clone(),
                    title: parsed.title,
                    relevance: parsed.relevance,
                });
            }
            for url in parsed.referenced_documents {
                if queued.insert(url.clone()) {
                    pending.push_back(HelpLocation::Url { url });
                }
            }
        }
        hits.sort_by_key(|hit| std::cmp::Reverse(hit.relevance));
        Ok(HelpSearchResults {
            query: query.to_owned(),
            hits,
            crawled_pages,
            crawled_bytes,
        })
    }

    fn search_page(&self, query: &str, id: &str) -> Result<HelpPage, HelpError> {
        let results = self.search(query)?;
        let message = if results.hits.is_empty() {
            self.strings.search_not_found.replace("%s", query)
        } else {
            self.strings.search_found.replace("%s", query)
        };
        let index_url = self
            .external_url_for_location(&self.index)?
            .unwrap_or_else(|| self.index.as_url());
        let css_url = self
            .source
            .external_url("resources/help/help.css")?
            .unwrap_or_else(|| "resources/help/help.css".to_owned());
        let application_icon = self
            .source
            .external_url("resources/help/images/applicationIcon32.png")?;
        let relevance_image = self
            .source
            .external_url("resources/searchRelevance.gif")?
            .unwrap_or_else(|| "resources/searchRelevance.gif".to_owned());
        let mut html = format!(
            "<html><head><meta http-equiv='content-type' content='text/html;charset=UTF-8'><link href='{css_url}' rel='stylesheet'></head><body bgcolor='#ffffff'>\n\
             <div id='banner'><div id='helpheader'>  <a class='bread' href='{index_url}'> {}</a></div></div>\
             <div id='mainbox' align='left'>  <table width='100%' border='0' cellspacing='0' cellpadding='0'>\
             <tr valign='bottom' height='32'><td width='3' height='32'>&nbsp;</td>",
            self.strings.help_title,
        );
        if let Some(application_icon) = &application_icon {
            html.push_str(&format!(
                "<td width='32' height='32'><img src='{application_icon}' height='32' width='32'></td>"
            ));
        }
        html.push_str(&format!(
            "<td width='8' height='32'>&nbsp;&nbsp;</td><td valign='bottom' height='32'><font id='topic'>{}</font></td></tr>\
             <tr height='10'><td colspan='4' height='10'>&nbsp;</td></tr></table>\
             <table width='100%' border='0' cellspacing='0' cellpadding='3'>",
            self.strings.search_result
        ));
        let mut links = Vec::new();
        if results.hits.is_empty() {
            html.push_str(&format!("<tr><td><p>{message}</td></tr>"));
        } else {
            html.push_str(&format!("<tr><td colspan='2'><p>{message}</td></tr>"));
            for hit in &results.hits {
                let href = hit.location.as_url();
                html.push_str(&format!(
                    "<tr><td valign='middle' nowrap><a href='{href}'>{}</a></td><td valign='middle'>",
                    hit.title
                ));
                for _ in 0..hit.relevance.min(50) {
                    html.push_str(&format!(
                        "<img src='{relevance_image}' width='4' height='12'>"
                    ));
                }
                html.push_str("</td></tr>");
                links.push(HelpPageLink {
                    href,
                    target: HelpLink::Internal(hit.location.clone()),
                });
            }
        }
        html.push_str("</table></div></body></html>");
        let location = HelpLocation::Search {
            query: query.to_owned(),
            id: id.to_owned(),
        };
        let semantic_hash64 = page_hash(&location, &html, &links);
        let mut assets = Vec::new();
        for (kind, href) in [
            (HelpAssetKind::Stylesheet, css_url),
            (HelpAssetKind::Image, application_icon.unwrap_or_default()),
            (HelpAssetKind::Image, relevance_image),
        ] {
            if href.is_empty()
                || assets
                    .iter()
                    .any(|asset: &HelpPageAsset| asset.resolved_url == href)
            {
                continue;
            }
            if let Some(bytes) = self
                .source
                .read_external_url(&href, self.limits.max_resource_bytes)?
            {
                assets.push(HelpPageAsset {
                    kind,
                    media_type: media_type(&href).to_owned(),
                    href: href.clone(),
                    resolved_url: href,
                    bytes,
                });
            }
        }
        Ok(HelpPage {
            location,
            title: self.strings.search_result.clone(),
            charset: "utf-8".to_owned(),
            html,
            links,
            assets,
            search_results: Some(results),
            semantic_hash64,
        })
    }

    fn load_document(&self, location: &HelpLocation) -> Result<LoadedDocument, HelpError> {
        let bytes = self.read_document_bytes(location)?;
        let byte_len = bytes.len();
        let (html, charset, parsed) = decode_and_parse(&bytes)?;
        if parsed.hrefs.len() > self.limits.max_links_per_page {
            return Err(HelpError::Limit("page links"));
        }
        if parsed.assets.len() > self.limits.max_assets_per_page {
            return Err(HelpError::Limit("page assets"));
        }
        let links = parsed
            .hrefs
            .iter()
            .map(|href| HelpPageLink {
                href: href.clone(),
                target: self.classify_link(location, href),
            })
            .collect::<Vec<_>>();
        let mut assets = Vec::new();
        let mut asset_bytes = 0_usize;
        for asset in &parsed.assets {
            let Some(resolved_url) = self.resolve_url(location, &asset.href)? else {
                continue;
            };
            let Some(bytes) = self
                .source
                .read_external_url(&resolved_url, self.limits.max_resource_bytes)?
            else {
                continue;
            };
            asset_bytes = asset_bytes
                .checked_add(bytes.len())
                .ok_or(HelpError::Limit("page asset bytes"))?;
            if asset_bytes > self.limits.max_asset_total_bytes {
                return Err(HelpError::Limit("page asset bytes"));
            }
            assets.push(HelpPageAsset {
                kind: match asset.kind {
                    ParsedAssetKind::Stylesheet => HelpAssetKind::Stylesheet,
                    ParsedAssetKind::Image => HelpAssetKind::Image,
                },
                href: asset.href.clone(),
                media_type: media_type(&resolved_url).to_owned(),
                resolved_url,
                bytes,
            });
        }
        let title = parsed.title.clone();
        let semantic_hash64 = page_hash(location, &html, &links);
        Ok(LoadedDocument {
            page: HelpPage {
                location: location.clone(),
                title,
                charset,
                html,
                links,
                assets,
                search_results: None,
                semantic_hash64,
            },
            parsed,
            byte_len,
        })
    }

    fn read_document_bytes(&self, location: &HelpLocation) -> Result<Vec<u8>, HelpError> {
        match location {
            HelpLocation::Resource { path, .. } => self
                .source
                .read(path, self.limits.max_resource_bytes)?
                .ok_or_else(|| HelpError::MissingResource(path.clone())),
            HelpLocation::Url { url } => self
                .source
                .read_external_url(url, self.limits.max_resource_bytes)?
                .ok_or_else(|| HelpError::UnsupportedPageUrl(url.clone())),
            HelpLocation::Search { .. } => Err(HelpError::InvalidPath(location.as_url())),
        }
    }

    fn external_url_for_location(
        &self,
        location: &HelpLocation,
    ) -> Result<Option<String>, HelpError> {
        match location {
            HelpLocation::Resource { path, fragment } => {
                let Some(mut url) = self.source.external_url(path)? else {
                    return Ok(None);
                };
                if let Some(fragment) = fragment {
                    let mut parsed =
                        Url::parse(&url).map_err(|_| HelpError::InvalidLink(url.clone()))?;
                    parsed.set_fragment(Some(fragment));
                    url = parsed.to_string();
                }
                Ok(Some(url))
            }
            HelpLocation::Url { url } => Ok(Some(url.clone())),
            HelpLocation::Search { .. } => Ok(Some(location.as_url())),
        }
    }

    fn resolve_url(&self, base: &HelpLocation, href: &str) -> Result<Option<String>, HelpError> {
        if let Ok(url) = Url::parse(href) {
            return Ok(Some(url.to_string()));
        }
        let Some(base) = self.external_url_for_location(base)? else {
            return Ok(None);
        };
        join_external_url(&base, href)
            .map(|url| Some(url.to_string()))
            .map_err(|_| HelpError::InvalidLink(href.to_owned()))
    }
}

struct LoadedDocument {
    page: HelpPage,
    parsed: ParsedHtml,
    byte_len: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HelpSessionState {
    pub current: HelpLocation,
    pub history_index: Option<usize>,
    pub can_go_back: bool,
    pub can_go_forward: bool,
    pub history_len: usize,
    pub highlighted_text: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HelpNavigation {
    Changed(HelpLocation),
    External(String),
    Unsupported(String),
    Unchanged,
}

#[derive(Debug)]
pub struct HelpSession {
    catalog: HelpCatalog,
    history: Vec<HelpLocation>,
    history_index: Option<usize>,
    highlighted_text: Option<String>,
    external_request: Option<String>,
}

impl HelpSession {
    #[must_use]
    pub fn new(catalog: HelpCatalog) -> Self {
        let index = catalog.index.clone();
        let external_request = Self::browser_location(&index);
        let (history, history_index) = if external_request.is_some() {
            (Vec::new(), None)
        } else {
            (vec![index], Some(0))
        };
        Self {
            catalog,
            history,
            history_index,
            highlighted_text: None,
            external_request,
        }
    }

    #[must_use]
    pub fn catalog(&self) -> &HelpCatalog {
        &self.catalog
    }

    #[must_use]
    pub fn current(&self) -> &HelpLocation {
        self.history_index
            .map_or(&self.catalog.index, |index| &self.history[index])
    }

    pub fn current_page(&self) -> Result<HelpPage, HelpError> {
        if self.history_index.is_none() {
            return Err(HelpError::UnsupportedPageUrl(self.current().as_url()));
        }
        self.catalog.load_page(self.current())
    }

    #[must_use]
    pub fn state(&self) -> HelpSessionState {
        HelpSessionState {
            current: self.current().clone(),
            history_index: self.history_index,
            can_go_back: self.history_index.is_some_and(|index| index > 0),
            can_go_forward: self
                .history_index
                .is_some_and(|index| index + 1 < self.history.len()),
            history_len: self.history.len(),
            highlighted_text: self.highlighted_text(),
        }
    }

    pub fn set_locale(&mut self, requested_locale: &str) -> Result<(), HelpError> {
        self.catalog.set_locale(requested_locale)?;
        self.history.clear();
        self.external_request = Self::browser_location(&self.catalog.index);
        if self.external_request.is_some() {
            self.history_index = None;
        } else {
            self.history.push(self.catalog.index.clone());
            self.history_index = Some(0);
        }
        Ok(())
    }

    pub fn show(&mut self, location: HelpLocation) -> HelpNavigation {
        if self
            .history_index
            .is_some_and(|index| self.history[index] == location)
        {
            return HelpNavigation::Unchanged;
        }
        if let Some(index) = self.history_index {
            self.history.truncate(index + 1);
        } else {
            self.history.clear();
        }
        if self.history.len() >= self.catalog.limits.max_history_entries
            && self.catalog.limits.max_history_entries != usize::MAX
        {
            self.history.remove(0);
        }
        self.history.push(location.clone());
        self.history_index = Some(self.history.len() - 1);
        HelpNavigation::Changed(location)
    }

    pub fn follow(&mut self, link: HelpLink) -> HelpNavigation {
        match link {
            HelpLink::Internal(location) => self.show(location),
            HelpLink::External(url) => {
                self.external_request = Some(url.clone());
                HelpNavigation::External(url)
            }
            HelpLink::Unsupported(url) => HelpNavigation::Unsupported(url),
        }
    }

    pub fn follow_href(&mut self, href: &str) -> HelpNavigation {
        let target = self.catalog.classify_link(self.current(), href);
        self.follow(target)
    }

    pub fn search(&mut self, query: &str) -> Result<HelpNavigation, HelpError> {
        if query.is_empty() {
            return Err(HelpError::EmptySearch);
        }
        if query.chars().count() > self.catalog.limits.max_query_chars {
            return Err(HelpError::Limit("search query characters"));
        }
        Ok(self.show(HelpLocation::Search {
            query: query.to_owned(),
            id: uuid::Uuid::new_v4().to_string(),
        }))
    }

    pub fn go_back(&mut self) -> HelpNavigation {
        match self.history_index {
            Some(index) if index > 0 => {
                self.history_index = Some(index - 1);
                HelpNavigation::Changed(self.current().clone())
            }
            _ => HelpNavigation::Unchanged,
        }
    }

    pub fn go_forward(&mut self) -> HelpNavigation {
        match self.history_index {
            Some(index) if index + 1 < self.history.len() => {
                self.history_index = Some(index + 1);
                HelpNavigation::Changed(self.current().clone())
            }
            _ => HelpNavigation::Unchanged,
        }
    }

    pub fn set_highlighted_text(&mut self, text: Option<String>) {
        self.highlighted_text = text;
    }

    #[must_use]
    pub fn highlighted_text(&self) -> Option<String> {
        if self.history_index.is_none() || matches!(self.current(), HelpLocation::Search { .. }) {
            None
        } else {
            self.highlighted_text.clone()
        }
    }

    fn browser_location(location: &HelpLocation) -> Option<String> {
        let HelpLocation::Url { url } = location else {
            return None;
        };
        Url::parse(url)
            .ok()
            .filter(|url| matches!(url.scheme(), "http" | "https"))
            .map(|url| java_url_external_form(&url))
    }

    pub fn take_external_request(&mut self) -> Option<String> {
        self.external_request.take()
    }
}

#[must_use]
pub fn java_trim(value: &str) -> &str {
    let start = value
        .char_indices()
        .find_map(|(index, character)| (character > '\u{20}').then_some(index))
        .unwrap_or(value.len());
    let end = value
        .char_indices()
        .rev()
        .find_map(|(index, character)| {
            (character > '\u{20}').then_some(index + character.len_utf8())
        })
        .unwrap_or(start);
    &value[start..end]
}

fn discover_resource_locales(
    source: &dyn HelpSource,
    limits: HelpLimits,
) -> Result<BTreeSet<String>, HelpError> {
    let entries = source.list(HELP_PREFIX, limits.max_resource_entries)?;
    Ok(entries
        .iter()
        .filter_map(|path| {
            path.strip_prefix("resources/help/")
                .and_then(|path| path.strip_suffix("/index.html"))
                .filter(|locale| !locale.contains('/'))
                .map(str::to_owned)
        })
        .collect())
}

fn discover_bundle_locales(
    source: &dyn HelpSource,
    limits: HelpLimits,
) -> Result<BTreeSet<String>, HelpError> {
    let entries = source.list("", limits.max_resource_entries)?;
    let mut locales = entries
        .iter()
        .filter_map(|path| {
            path.strip_prefix("package_")
                .and_then(|locale| locale.strip_suffix(".properties"))
                .filter(|locale| !locale.contains('/'))
                .map(str::to_owned)
        })
        .collect::<BTreeSet<_>>();
    locales.insert("en".to_owned());
    Ok(locales)
}

fn select_bundle_locale(requested: &str, available: &BTreeSet<String>) -> String {
    if available.contains(requested) {
        return requested.to_owned();
    }
    let language = requested.split('_').next().unwrap_or("en");
    if available.contains(language) {
        return language.to_owned();
    }
    available
        .iter()
        .find(|candidate| {
            candidate
                .strip_prefix(language)
                .is_some_and(|suffix| suffix.starts_with('_'))
        })
        .cloned()
        .filter(|candidate| candidate != "en")
        .unwrap_or_else(|| "en".to_owned())
}

fn effective_help_locale(requested: &str, selected: &str) -> String {
    if selected.contains('_') {
        return selected.to_owned();
    }
    requested.split_once('_').map_or_else(
        || selected.to_owned(),
        |(_, country)| format!("{selected}_{country}"),
    )
}

fn load_localized_bundle(
    source: &dyn HelpSource,
    locale: &str,
    max_bytes: usize,
) -> Result<BTreeMap<String, String>, HelpError> {
    let mut properties = BTreeMap::new();
    let mut loaded = false;
    let mut layers = vec!["package.properties".to_owned()];
    let mut components = locale.split('_');
    if let Some(language) = components.next() {
        layers.push(format!("package_{language}.properties"));
        if let Some(country) = components.next() {
            layers.push(format!("package_{language}_{country}.properties"));
        }
    }
    for path in &layers {
        let Some(bytes) = source.read(path, max_bytes)? else {
            continue;
        };
        let mut layer = BTreeMap::new();
        let mut parser = PropertiesIter::new(bytes.as_slice());
        if parser
            .read_into(|key, value| {
                layer.insert(key, value);
            })
            .is_err()
        {
            continue;
        }
        loaded = true;
        properties.extend(layer);
    }
    if !loaded {
        return Err(HelpError::Bundle {
            path: layers.join(", "),
            message: "no valid localized property layer".to_owned(),
        });
    }
    Ok(properties)
}

fn normalize_locale(locale: &str) -> Result<String, HelpError> {
    let locale = locale
        .split(['.', '@'])
        .next()
        .unwrap_or(locale)
        .replace('-', "_");
    let mut components = locale.split('_').filter(|component| !component.is_empty());
    let language = components.next().unwrap_or("en");
    if !language
        .chars()
        .all(|character| character.is_ascii_alphabetic())
    {
        return Err(HelpError::InvalidLocale(locale));
    }
    let mut normalized = language.to_ascii_lowercase();
    if let Some(country) = components.next() {
        if !country
            .chars()
            .all(|character| character.is_ascii_alphanumeric())
        {
            return Err(HelpError::InvalidLocale(locale));
        }
        normalized.push('_');
        normalized.push_str(&country.to_ascii_uppercase());
    }
    Ok(normalized)
}

fn java_help_resource_path(path: &str) -> Result<String, HelpError> {
    if Url::parse(path).is_ok() {
        return Err(HelpError::InvalidLink(path.to_owned()));
    }
    let path = path.replace('\\', "/");
    let path = path
        .find("resources/help/")
        .map_or(path.as_str(), |index| &path[index..]);
    normalize_resource_path(path)
}

fn locale_from_help_path(path: &str) -> Option<String> {
    path.strip_prefix("resources/help/")
        .and_then(|path| path.split('/').next())
        .map(str::to_owned)
}

fn localized(properties: &BTreeMap<String, String>, key: &str, fallback: &str) -> String {
    properties
        .get(key)
        .cloned()
        .unwrap_or_else(|| fallback.to_owned())
}

fn default_strings() -> HelpStrings {
    HelpStrings {
        help_title: "Sweet Home 3D Help".to_owned(),
        search_result: "Result search".to_owned(),
        search_not_found: "Your search <b>%s</b> did not match any documents.".to_owned(),
        search_found: "Your search <b>%s</b> was found in the following documents.".to_owned(),
    }
}

fn classify_link(
    base: &HelpLocation,
    external_base: Option<&str>,
    href: &str,
    index: &HelpLocation,
) -> HelpLink {
    let href = href.trim();
    if href.is_empty() {
        return HelpLink::Unsupported(href.to_owned());
    }
    if let Ok(url) = Url::parse(href) {
        return classify_url(url, href);
    }
    if let Some(external_base) = external_base {
        return match join_external_url(external_base, href) {
            Ok(url) => classify_url(url, href),
            Err(_) => HelpLink::Unsupported(href.to_owned()),
        };
    }
    let base = base.resource_path().or_else(|| index.resource_path());
    let Some(base) = base else {
        return HelpLink::Unsupported(href.to_owned());
    };
    let Ok(base) = Url::parse(&format!("help:///{base}")) else {
        return HelpLink::Unsupported(href.to_owned());
    };
    match base.join(href) {
        Ok(url) => classify_url(url, href),
        Err(_) => HelpLink::Unsupported(href.to_owned()),
    }
}

fn join_external_url(base: &str, href: &str) -> Result<Url, url::ParseError> {
    if let Some((archive, inner)) = base.split_once("!/")
        && base.starts_with("jar:")
    {
        let inner_base = Url::parse(&format!("file:///{inner}"))?;
        let resolved = inner_base.join(href)?;
        let mut value = format!("{archive}!{}", resolved.path());
        if let Some(query) = resolved.query() {
            value.push('?');
            value.push_str(query);
        }
        if let Some(fragment) = resolved.fragment() {
            value.push('#');
            value.push_str(fragment);
        }
        Url::parse(&value)
    } else {
        Url::parse(base)?.join(href)
    }
}

fn classify_url(url: Url, original: &str) -> HelpLink {
    match url.scheme() {
        "http" | "https" => HelpLink::External(java_url_external_form(&url)),
        "help" if url.host_str().is_none() => {
            let path = match java_help_resource_path(url.path()) {
                Ok(path) => path,
                Err(_) => return HelpLink::Unsupported(original.to_owned()),
            };
            HelpLink::Internal(HelpLocation::Resource {
                path,
                fragment: url.fragment().map(str::to_owned),
            })
        }
        _ => HelpLink::Internal(HelpLocation::Url {
            url: java_url_external_form(&url),
        }),
    }
}

fn java_url_external_form(url: &Url) -> String {
    let value = url.to_string();
    if url.scheme() == "file"
        && cfg!(windows)
        && let Some(path) = value.strip_prefix("file:///")
    {
        format!("file:/{path}")
    } else {
        value
    }
}

fn location_has_html_file(location: &HelpLocation) -> bool {
    match location {
        HelpLocation::Resource { path, .. } => path.to_ascii_lowercase().ends_with(".html"),
        HelpLocation::Url { url } => Url::parse(url).is_ok_and(|url| {
            url.query().is_none() && url.path().to_ascii_lowercase().ends_with(".html")
        }),
        HelpLocation::Search { .. } => false,
    }
}

fn without_fragment(location: HelpLocation) -> HelpLocation {
    match location {
        HelpLocation::Resource { path, .. } => HelpLocation::Resource {
            path,
            fragment: None,
        },
        HelpLocation::Url { url } => {
            let url = Url::parse(&url).map_or(url, |mut parsed| {
                parsed.set_fragment(None);
                java_url_external_form(&parsed)
            });
            HelpLocation::Url { url }
        }
        search @ HelpLocation::Search { .. } => search,
    }
}

fn search_relevance(document: &ParsedHtml, words: &[String]) -> usize {
    let text = java_lowercase(&document.text);
    let title = java_lowercase(&document.title);
    let keywords = java_lowercase(&document.keywords);
    words.iter().fold(0, |score, word| {
        score + occurrences(&text, word) + occurrences(&keywords, word) + occurrences(&title, word)
    })
}

fn occurrences(text: &str, word: &str) -> usize {
    let text = text.encode_utf16().collect::<Vec<_>>();
    let word = word.encode_utf16().collect::<Vec<_>>();
    if word.is_empty() {
        return text.len();
    }
    let mut count = 0_usize;
    let mut start = 0_usize;
    while start < text.len() {
        let Some(relative) = text[start..]
            .windows(word.len())
            .position(|candidate| candidate == word)
        else {
            break;
        };
        count += 1;
        start = start
            .saturating_add(relative)
            .saturating_add(word.len())
            .saturating_add(1);
    }
    count
}

fn java_split_whitespace(value: &str) -> Vec<&str> {
    if value.is_empty() {
        return vec![""];
    }
    let mut parts = Vec::new();
    let mut start = 0_usize;
    for (index, character) in value.char_indices() {
        if matches!(
            character,
            ' ' | '\t' | '\n' | '\u{000b}' | '\u{000c}' | '\r'
        ) {
            parts.push(&value[start..index]);
            start = index + character.len_utf8();
        }
    }
    parts.push(&value[start..]);
    while parts.last() == Some(&"") {
        parts.pop();
    }
    parts
}

fn java_lowercase(value: &str) -> String {
    value.to_lowercase()
}

fn media_type(path: &str) -> &'static str {
    match path
        .rsplit('.')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase()
        .as_str()
    {
        "html" | "htm" => "text/html",
        "css" => "text/css",
        "png" => "image/png",
        "gif" => "image/gif",
        "jpg" | "jpeg" => "image/jpeg",
        "svg" => "image/svg+xml",
        _ => "application/octet-stream",
    }
}

fn page_hash(location: &HelpLocation, html: &str, links: &[HelpPageLink]) -> u64 {
    let mut bytes = location.as_url().into_bytes();
    bytes.extend_from_slice(html.as_bytes());
    for link in links {
        bytes.extend_from_slice(link.href.as_bytes());
        match &link.target {
            HelpLink::Internal(location) => {
                bytes.extend_from_slice(location.as_url().as_bytes());
            }
            HelpLink::External(url) | HelpLink::Unsupported(url) => {
                bytes.extend_from_slice(url.as_bytes());
            }
        }
    }
    hash64(&bytes)
}

fn hash64(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}
