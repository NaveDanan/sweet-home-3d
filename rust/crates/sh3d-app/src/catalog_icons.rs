//! Vector glyphs and the subcategory taxonomy for the furniture catalog
//! sidebar.
//!
//! Java's `FurnitureCatalogTree` renders every category with the generic Swing
//! folder icon and has no notion of subcategories at all. The sidebar design
//! this port follows replaces that folder with a line-art glyph per asset type
//! and drills one level deeper, so the glyphs are generated from the reference
//! design's 24x24 SVGs (see [`crate::catalog_icon_data`]) and the subcategory
//! tree is derived here from the text each catalog item already carries.

use eframe::egui::{Color32, Painter, Pos2, Rect, Shape, Stroke, epaint::PathShape};

use crate::catalog_icon_data as glyphs;

/// A glyph flattened out of the reference SVG: stroked polylines plus solid
/// dots, in the source 24x24 viewBox.
pub struct IconGlyph {
    pub strokes: &'static [&'static [(f32, f32)]],
    pub dots: &'static [(f32, f32, f32)],
}

/// Asset families the catalog groups furniture into. Category names come from
/// localized catalog bundles, so [`category_kind`] matches on normalized
/// keywords across the languages Sweet Home 3D ships rather than exact names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CategoryIcon {
    User,
    Bedroom,
    Bathroom,
    Kitchen,
    LivingRoom,
    Office,
    Lights,
    DoorsAndWindows,
    Staircases,
    Exterior,
    Vehicles,
    Characters,
    Miscellaneous,
}

impl CategoryIcon {
    #[must_use]
    pub fn glyph(self) -> &'static IconGlyph {
        match self {
            Self::User => &glyphs::CAT_MISCELLANEOUS,
            Self::Bedroom => &glyphs::CAT_BEDROOM,
            Self::Bathroom => &glyphs::CAT_BATHROOM,
            Self::Kitchen => &glyphs::CAT_KITCHEN,
            Self::LivingRoom => &glyphs::CAT_LIVING_ROOM,
            Self::Office => &glyphs::CAT_OFFICE,
            Self::Lights => &glyphs::CAT_LIGHTS,
            Self::DoorsAndWindows => &glyphs::CAT_DOORS_AND_WINDOWS,
            Self::Staircases => &glyphs::CAT_STAIRCASES,
            Self::Exterior => &glyphs::CAT_EXTERIOR,
            Self::Vehicles => &glyphs::CAT_VEHICLES,
            Self::Characters => &glyphs::CAT_CHARACTERS,
            Self::Miscellaneous => &glyphs::CAT_MISCELLANEOUS,
        }
    }

    /// The subcategories the reference design lists under this category.
    #[must_use]
    pub fn subcategories(self) -> &'static [Subcategory] {
        match self {
            Self::User => USER,
            Self::Bedroom => BEDROOM,
            Self::Bathroom => BATHROOM,
            Self::Kitchen => KITCHEN,
            Self::LivingRoom => LIVING_ROOM,
            Self::Office => OFFICE,
            Self::Lights => LIGHTS,
            Self::DoorsAndWindows => DOORS_AND_WINDOWS,
            Self::Staircases => STAIRCASES,
            Self::Exterior => EXTERIOR,
            Self::Vehicles => VEHICLES,
            Self::Characters => CHARACTERS,
            Self::Miscellaneous => MISCELLANEOUS,
        }
    }
}

/// One row of a category's subcategory view.
pub struct Subcategory {
    pub name: &'static str,
    pub glyph: &'static IconGlyph,
    /// Normalized substrings matched against an item's name, tags and
    /// description. The first subcategory that matches wins, so more specific
    /// entries are listed before broader ones within a category.
    pub keywords: &'static [&'static str],
}

/// Lowercases and strips Latin-1/Latin Extended-A diacritics so `"Éclairage"`,
/// `"eclairage"` and `"ECLAIRAGE"` all compare equal. Used for category icon
/// matching, subcategory classification and catalog search.
#[must_use]
pub fn normalize(text: &str) -> String {
    text.chars()
        .flat_map(|character| {
            let folded = match character {
                'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'À' | 'Á' | 'Â' | 'Ã' | 'Ä' | 'Å' => {
                    'a'
                }
                'ç' | 'Ç' => 'c',
                'è' | 'é' | 'ê' | 'ë' | 'È' | 'É' | 'Ê' | 'Ë' => 'e',
                'ì' | 'í' | 'î' | 'ï' | 'Ì' | 'Í' | 'Î' | 'Ï' => 'i',
                'ñ' | 'Ñ' => 'n',
                'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'Ò' | 'Ó' | 'Ô' | 'Õ' | 'Ö' | 'Ø' => {
                    'o'
                }
                'ù' | 'ú' | 'û' | 'ü' | 'Ù' | 'Ú' | 'Û' | 'Ü' => 'u',
                'ý' | 'ÿ' | 'Ý' => 'y',
                'ß' => 's',
                other => other,
            };
            folded.to_lowercase()
        })
        .collect()
}

/// Picks the asset family for a localized category name. Keywords cover the
/// languages bundled with the default and contributed catalogs; anything
/// unrecognized falls back to [`CategoryIcon::Miscellaneous`] so no category
/// ever renders without an icon.
#[must_use]
pub fn category_kind(category: &str) -> CategoryIcon {
    if normalize(category).trim() == "user" {
        return CategoryIcon::User;
    }
    const KEYWORDS: &[(CategoryIcon, &[&str])] = &[
        (
            CategoryIcon::DoorsAndWindows,
            &[
                "door",
                "window",
                "porte",
                "fenetre",
                "fermeture",
                "puerta",
                "ventana",
                "tur",
                "fenster",
                "porta",
                "finestra",
                "deur",
                "raam",
            ],
        ),
        (
            CategoryIcon::Staircases,
            &[
                "stair", "escalier", "escalera", "treppe", "scala", "trap", "schod",
            ],
        ),
        (
            CategoryIcon::Bedroom,
            &[
                "bedroom",
                "bed ",
                "chambre",
                "dormitorio",
                "schlafzimmer",
                "camera da letto",
                "slaapkamer",
                "quarto",
            ],
        ),
        (
            CategoryIcon::Bathroom,
            &[
                "bathroom",
                "salle de bain",
                "bano",
                "badezimmer",
                "bagno",
                "badkamer",
                "banheiro",
                "toilet",
            ],
        ),
        (
            CategoryIcon::Kitchen,
            &[
                "kitchen", "cuisine", "cocina", "kuche", "cucina", "keuken", "cozinha",
            ],
        ),
        (
            CategoryIcon::LivingRoom,
            &[
                "living",
                "salon",
                "sejour",
                "wohnzimmer",
                "soggiorno",
                "woonkamer",
                "sala",
                "lounge",
            ],
        ),
        (
            CategoryIcon::Office,
            &[
                "office",
                "bureau",
                "oficina",
                "buro",
                "ufficio",
                "kantoor",
                "escritorio",
            ],
        ),
        (
            CategoryIcon::Lights,
            &[
                "light",
                "lamp",
                "lumiere",
                "eclairage",
                "luz",
                "luce",
                "licht",
                "verlichting",
            ],
        ),
        (
            CategoryIcon::Exterior,
            &[
                "exterior",
                "exterieur",
                "outdoor",
                "garden",
                "jardin",
                "giardino",
                "garten",
                "tuin",
                "terrace",
                "terrasse",
            ],
        ),
        (
            CategoryIcon::Vehicles,
            &[
                "vehicle", "vehicule", "car", "voiture", "coche", "auto", "fahrzeug", "veicolo",
                "voertuig",
            ],
        ),
        (
            CategoryIcon::Characters,
            &[
                "character",
                "personnage",
                "people",
                "person",
                "human",
                "figur",
                "personaje",
                "animal",
                "pet",
            ],
        ),
    ];

    let name = format!("{} ", normalize(category));
    for (icon, keywords) in KEYWORDS {
        if keywords.iter().any(|keyword| name.contains(keyword)) {
            return *icon;
        }
    }
    CategoryIcon::Miscellaneous
}

/// Index of the subcategory an item belongs to inside its category, or `None`
/// when nothing matches. Unmatched items are collected under an extra "Other"
/// row so a drill-down never hides part of the catalog.
#[must_use]
pub fn subcategory_of(category: CategoryIcon, haystack: &str) -> Option<usize> {
    category.subcategories().iter().position(|subcategory| {
        subcategory
            .keywords
            .iter()
            .any(|keyword| matches_keyword(haystack, keyword))
    })
}

/// Whether `keyword` occurs in `haystack` at the start of a word.
///
/// Plain `contains` is not usable here: the catalog's stock `Adjustable` tag
/// embeds `table`, `Bedside` embeds `bed`, and so on, which would drag half a
/// category into the wrong bucket. Only the leading boundary is enforced so a
/// keyword still matches its plural (`window` / `windows`); a keyword that must
/// match a whole word carries its own trailing space.
fn matches_keyword(haystack: &str, keyword: &str) -> bool {
    if keyword.is_empty() {
        return false;
    }
    let bytes = haystack.as_bytes();
    let mut from = 0;
    while let Some(offset) = haystack.get(from..).and_then(|rest| rest.find(keyword)) {
        let start = from + offset;
        if start == 0 || !bytes[start - 1].is_ascii_alphanumeric() {
            return true;
        }
        from = start + 1;
        while from < haystack.len() && !haystack.is_char_boundary(from) {
            from += 1;
        }
    }
    false
}

/// Paints `glyph` centred in `bounds` using `color`. `bounds` is expected to be
/// square; the glyph is scaled to its smaller side.
pub fn paint_glyph(painter: &Painter, bounds: Rect, glyph: &IconGlyph, color: Color32) {
    let side = bounds.width().min(bounds.height());
    let scale = side / 24.0;
    let origin = Pos2::new(
        bounds.center().x - side * 0.5,
        bounds.center().y - side * 0.5,
    );
    let at = |x: f32, y: f32| Pos2::new(origin.x + x * scale, origin.y + y * scale);
    let stroke = Stroke::new((1.4 * scale).max(0.9), color);
    for polyline in glyph.strokes {
        let points = polyline.iter().map(|(x, y)| at(*x, *y)).collect::<Vec<_>>();
        painter.add(Shape::Path(PathShape::line(points, stroke)));
    }
    for (x, y, radius) in glyph.dots {
        painter.circle_filled(at(*x, *y), (radius * scale).max(0.6), color);
    }
}

// ----------------------------------------------------------- Taxonomy tables
//
// Order matches the reference design's subcategory views, except where a
// broader entry had to move after a narrower one so classification stays
// unambiguous (`Sofas` before `Chairs`, `Windows` before `Doors`, ...).

static BEDROOM: &[Subcategory] = &[
    Subcategory {
        name: "Bedside Tables",
        glyph: &glyphs::SUB_BEDROOM_BEDSIDE_TABLES,
        keywords: &["bedside", "nightstand", "night stand", "chevet"],
    },
    Subcategory {
        name: "Beds",
        glyph: &glyphs::SUB_BEDROOM_BEDS,
        keywords: &["bed", "bunk", "crib", "cradle", "lit "],
    },
    Subcategory {
        name: "Toys",
        glyph: &glyphs::SUB_BEDROOM_TOYS,
        keywords: &["toy", "teddy", "doll", "puppet", "jouet"],
    },
    Subcategory {
        name: "Accessories",
        glyph: &glyphs::SUB_BEDROOM_ACCESSORIES,
        keywords: &["alarm", "clock", "pillow", "cushion", "blanket", "linen"],
    },
    Subcategory {
        name: "Hangers",
        glyph: &glyphs::SUB_BEDROOM_HANGERS,
        keywords: &["hanger", "coat rack", "cintre"],
    },
    Subcategory {
        name: "Wardrobes",
        glyph: &glyphs::SUB_BEDROOM_WARDROBES,
        keywords: &["wardrobe", "closet", "armoire", "cabinet"],
    },
    Subcategory {
        name: "Dressers",
        glyph: &glyphs::SUB_BEDROOM_DRESSERS,
        keywords: &["dresser", "chest", "drawer", "commode"],
    },
    Subcategory {
        name: "Kid's tables and chairs",
        glyph: &glyphs::SUB_BEDROOM_KID_S_TABLES_AND_CHAIRS,
        keywords: &["kid", "child", "baby"],
    },
];

static BATHROOM: &[Subcategory] = &[
    Subcategory {
        name: "Toilets",
        glyph: &glyphs::SUB_BATHROOM_TOILETS,
        keywords: &["toilet", "wc ", "bidet", "urinal"],
    },
    Subcategory {
        name: "Washbasins",
        glyph: &glyphs::SUB_BATHROOM_WASHBASINS,
        keywords: &["washbasin", "basin", "sink", "lavabo"],
    },
    Subcategory {
        name: "Showers",
        glyph: &glyphs::SUB_BATHROOM_SHOWERS,
        keywords: &["shower", "douche"],
    },
    Subcategory {
        name: "Baths",
        glyph: &glyphs::SUB_BATHROOM_BATHS,
        keywords: &["bath", "tub", "jacuzzi", "baignoire"],
    },
    Subcategory {
        name: "Bathroom Cabinets",
        glyph: &glyphs::SUB_BATHROOM_BATHROOM_CABINETS,
        keywords: &["cabinet", "cupboard", "vanity", "meuble"],
    },
    Subcategory {
        name: "Bathroom fixtures",
        glyph: &glyphs::SUB_BATHROOM_BATHROOM_FIXTURES,
        keywords: &["tap", "faucet", "mixer", "radiator", "dryer", "washing"],
    },
    Subcategory {
        name: "Bathroom Accessories",
        glyph: &glyphs::SUB_BATHROOM_BATHROOM_ACCESSORIES,
        keywords: &[
            "towel",
            "soap",
            "accessor",
            "toilet paper",
            "brush",
            "mirror",
        ],
    },
];

static MISCELLANEOUS: &[Subcategory] = &[
    Subcategory {
        name: "Musical Instruments",
        glyph: &glyphs::SUB_MISC_MUSICAL_INSTRUMENTS,
        keywords: &["piano", "guitar", "music", "drum", "violin"],
    },
    Subcategory {
        name: "Audio",
        glyph: &glyphs::SUB_MISC_AUDIO,
        keywords: &["speaker", "audio", "hi-fi", "hifi", "stereo", "sound"],
    },
    Subcategory {
        name: "Climate",
        glyph: &glyphs::SUB_MISC_CLIMATE,
        keywords: &[
            "radiator",
            "heating",
            "heater",
            "air condition",
            "fan",
            "climate",
        ],
    },
    Subcategory {
        name: "Electronics",
        glyph: &glyphs::SUB_MISC_ELECTRONICS,
        keywords: &[
            "tv",
            "television",
            "screen",
            "monitor",
            "electronic",
            "lcd",
            "phone",
        ],
    },
    Subcategory {
        name: "Decor",
        glyph: &glyphs::SUB_MISC_DECOR,
        keywords: &[
            "picture",
            "photo",
            "frame",
            "decoration",
            "vase",
            "candle",
            "poster",
            "curtain",
            "blind",
        ],
    },
    Subcategory {
        name: "Mirror",
        glyph: &glyphs::SUB_MISC_MIRROR,
        keywords: &["mirror", "miroir"],
    },
    Subcategory {
        name: "Rugs",
        glyph: &glyphs::SUB_MISC_RUGS,
        keywords: &["rug", "carpet", "mat ", "tapis"],
    },
    Subcategory {
        name: "Plants",
        glyph: &glyphs::SUB_MISC_PLANTS,
        keywords: &["plant", "flower", "tree", "bush", "grass"],
    },
    Subcategory {
        name: "Shapes",
        glyph: &glyphs::SUB_MISC_SHAPES,
        keywords: &[
            "cube", "sphere", "cylinder", "pyramid", "shape", "triangle", "box",
        ],
    },
    Subcategory {
        name: "Railings",
        glyph: &glyphs::SUB_MISC_RAILINGS,
        keywords: &["railing", "handrail", "banister", "ramp", "balustrade"],
    },
    Subcategory {
        name: "Partition walls",
        glyph: &glyphs::SUB_MISC_PARTITION_WALLS,
        keywords: &["partition", "wall", "column", "pillar", "divider"],
    },
    Subcategory {
        name: "Holidays",
        glyph: &glyphs::SUB_MISC_HOLIDAYS,
        keywords: &["christmas", "holiday", "gift"],
    },
    Subcategory {
        name: "Sport",
        glyph: &glyphs::SUB_MISC_SPORT,
        keywords: &["sport", "ball", "basket", "gym", "treadmill"],
    },
    Subcategory {
        name: "Hangers",
        glyph: &glyphs::SUB_MISC_HANGERS,
        keywords: &["hanger", "coat rack"],
    },
    Subcategory {
        name: "Household Appliances",
        glyph: &glyphs::SUB_MISC_HOUSEHOLD_APPLIANCES,
        keywords: &["appliance", "machine", "vacuum", "iron"],
    },
    Subcategory {
        name: "Equipment",
        glyph: &glyphs::SUB_MISC_EQUIPMENT,
        keywords: &["tool", "ladder", "equipment", "crate", "tube", "rod"],
    },
];

static KITCHEN: &[Subcategory] = &[
    Subcategory {
        name: "Household Appliances",
        glyph: &glyphs::SUB_KITCHEN_HOUSEHOLD_APPLIANCES,
        keywords: &[
            "refrigerator",
            "fridge",
            "oven",
            "cooker",
            "stove",
            "microwave",
            "dishwasher",
            "washing",
            "laundry",
            "hood",
            "appliance",
            "freezer",
        ],
    },
    Subcategory {
        name: "Chairs",
        glyph: &glyphs::SUB_KITCHEN_CHAIRS,
        keywords: &["chair", "stool", "chaise", "tabouret"],
    },
    Subcategory {
        name: "Kitchen islands",
        glyph: &glyphs::SUB_KITCHEN_KITCHEN_ISLANDS,
        keywords: &["island", "worktop", "counter"],
    },
    Subcategory {
        name: "Kitchenware",
        glyph: &glyphs::SUB_KITCHEN_KITCHENWARE,
        keywords: &[
            "sink",
            "basin",
            "pot",
            "pan",
            "kettle",
            "kitchenware",
            "tap",
            "faucet",
        ],
    },
    Subcategory {
        name: "Hanging Kitchen Cabinets",
        glyph: &glyphs::SUB_KITCHEN_HANGING_KITCHEN_CABINETS,
        keywords: &["hanging", "upper cabinet", "wall cabinet"],
    },
    Subcategory {
        name: "Kitchen Cabinets",
        glyph: &glyphs::SUB_KITCHEN_KITCHEN_CABINETS,
        keywords: &["cabinet", "cupboard", "unit", "drawer", "shelf"],
    },
    Subcategory {
        name: "Serving",
        glyph: &glyphs::SUB_KITCHEN_SERVING,
        keywords: &[
            "plate", "glass", "cup", "bottle", "tray", "cutlery", "serving",
        ],
    },
    Subcategory {
        name: "Dining Tables",
        glyph: &glyphs::SUB_KITCHEN_DINING_TABLES,
        keywords: &["dining", "dinner", "table"],
    },
    Subcategory {
        name: "Kitchen set's",
        glyph: &glyphs::SUB_KITCHEN_KITCHEN_SET_S,
        keywords: &["kitchen set", "set "],
    },
];

static CHARACTERS: &[Subcategory] = &[
    Subcategory {
        name: "People",
        glyph: &glyphs::SUB_CHARACTERS_PEOPLE,
        keywords: &[
            "man", "woman", "people", "person", "human", "figure", "child", "boy", "girl",
        ],
    },
    Subcategory {
        name: "Pets",
        glyph: &glyphs::SUB_CHARACTERS_PETS,
        keywords: &["dog", "cat", "pet", "bird", "fish", "animal", "horse"],
    },
];

static LIGHTS: &[Subcategory] = &[
    Subcategory {
        name: "Ceiling Lights",
        glyph: &glyphs::SUB_LIGHTS_CEILING_LIGHTS,
        keywords: &[
            "ceiling",
            "hanging",
            "pendant",
            "chandelier",
            "spot",
            "light source",
        ],
    },
    Subcategory {
        name: "Floor Lamps",
        glyph: &glyphs::SUB_LIGHTS_FLOOR_LAMPS,
        keywords: &["floor", "standing lamp", "torchere"],
    },
    Subcategory {
        name: "Night Lights",
        glyph: &glyphs::SUB_LIGHTS_NIGHT_LIGHTS,
        keywords: &["night", "bedside lamp"],
    },
    Subcategory {
        name: "Table Lights",
        glyph: &glyphs::SUB_LIGHTS_TABLE_LIGHTS,
        keywords: &[
            "table lamp",
            "desk lamp",
            "work lamp",
            "table light",
            "lamp",
        ],
    },
    Subcategory {
        name: "Wall Lights",
        glyph: &glyphs::SUB_LIGHTS_WALL_LIGHTS,
        keywords: &["wall", "sconce", "applique"],
    },
    Subcategory {
        name: "Outdoor Lights",
        glyph: &glyphs::SUB_LIGHTS_OUTDOOR_LIGHTS,
        keywords: &["outdoor", "street", "garden", "exterior"],
    },
];

static VEHICLES: &[Subcategory] = &[
    Subcategory {
        name: "Bikes",
        glyph: &glyphs::SUB_VEHICLES_BIKES,
        keywords: &["bike", "bicycle", "velo"],
    },
    Subcategory {
        name: "Motorcycles",
        glyph: &glyphs::SUB_VEHICLES_MOTORCYCLES,
        keywords: &["motorcycle", "motorbike", "scooter", "moto"],
    },
    Subcategory {
        name: "Cars",
        glyph: &glyphs::SUB_VEHICLES_CARS,
        keywords: &["car", "voiture", "auto"],
    },
    Subcategory {
        name: "Other Vehicles",
        glyph: &glyphs::SUB_VEHICLES_OTHER_VEHICLES,
        keywords: &[
            "truck", "bus", "van", "boat", "trailer", "caravan", "vehicle",
        ],
    },
];

static OFFICE: &[Subcategory] = &[
    Subcategory {
        name: "Computers",
        glyph: &glyphs::SUB_OFFICE_COMPUTERS,
        keywords: &[
            "computer", "pc", "notebook", "laptop", "monitor", "screen", "printer",
        ],
    },
    Subcategory {
        name: "Office Chairs",
        glyph: &glyphs::SUB_OFFICE_OFFICE_CHAIRS,
        keywords: &["chair", "seat", "stool"],
    },
    Subcategory {
        name: "Bookcases",
        glyph: &glyphs::SUB_OFFICE_BOOKCASES,
        keywords: &["bookcase", "bookshelf", "library", "bibliotheque"],
    },
    Subcategory {
        name: "Shelves",
        glyph: &glyphs::SUB_OFFICE_SHELVES,
        keywords: &["shelf", "shelves", "rack", "etagere"],
    },
    Subcategory {
        name: "Desks",
        glyph: &glyphs::SUB_OFFICE_DESKS,
        keywords: &["desk", "bureau", "workstation", "table"],
    },
    Subcategory {
        name: "Office Sets",
        glyph: &glyphs::SUB_OFFICE_OFFICE_SETS,
        keywords: &["office set", "set "],
    },
    Subcategory {
        name: "Office Supplies",
        glyph: &glyphs::SUB_OFFICE_OFFICE_SUPPLIES,
        keywords: &["book", "paper", "folder", "lamp", "supplies", "bin", "pen"],
    },
];

// User imports retain their own top-level category while sharing useful groups.
// Order puts stonework and doors ahead of generic stair and screen terms.
static USER: &[Subcategory] = &[
    Subcategory { name: "Stonework", glyph: &glyphs::CAT_EXTERIOR,
        keywords: &["limestone", "stone pile", "rockery", "stonework"] },
    Subcategory { name: "Doors and windows", glyph: &glyphs::CAT_DOORS_AND_WINDOWS,
        keywords: &["screen door", "transom", "window", "entrance door"] },
    Subcategory { name: "Fences and railings", glyph: &glyphs::CAT_EXTERIOR,
        keywords: &["handrail", "railing", "fence", "timber screen"] },
    Subcategory { name: "Steps and platforms", glyph: &glyphs::CAT_STAIRCASES,
        keywords: &["step", "platform", "backyard descent", "staircase"] },
    Subcategory { name: "Building parts", glyph: &glyphs::CAT_MISCELLANEOUS,
        keywords: &["foundation", "plinth", "soffit", "overhang"] },
    Subcategory { name: "Outdoor equipment", glyph: &glyphs::CAT_EXTERIOR,
        keywords: &["condenser", "air conditioner", "ac unit"] },
];

static LIVING_ROOM: &[Subcategory] = &[
    Subcategory {
        name: "Armchairs",
        glyph: &glyphs::SUB_LIVINGROOM_ARMCHAIRS,
        keywords: &["armchair", "fauteuil", "recliner"],
    },
    Subcategory {
        name: "Sofa sets",
        glyph: &glyphs::SUB_LIVINGROOM_SOFA_SETS,
        keywords: &["sofa set", "living room set", "lounge set"],
    },
    Subcategory {
        name: "Sofas",
        glyph: &glyphs::SUB_LIVINGROOM_SOFAS,
        keywords: &["sofa", "couch", "settee", "canape"],
    },
    Subcategory {
        name: "Coffee Tables",
        glyph: &glyphs::SUB_LIVINGROOM_COFFEE_TABLES,
        keywords: &["coffee table", "side table", "low table"],
    },
    Subcategory {
        name: "TV Stands",
        glyph: &glyphs::SUB_LIVINGROOM_TV_STANDS,
        keywords: &["tv stand", "tv unit", "media"],
    },
    Subcategory {
        name: "Tv walls",
        glyph: &glyphs::SUB_LIVINGROOM_TV_WALLS,
        keywords: &["tv", "television", "screen", "lcd", "monitor"],
    },
    Subcategory {
        name: "Shelves and Bookcases",
        glyph: &glyphs::SUB_LIVINGROOM_SHELVES_AND_BOOKCASES,
        keywords: &[
            "shelf",
            "shelves",
            "bookcase",
            "bookshelf",
            "rack",
            "etagere",
        ],
    },
    Subcategory {
        name: "Cupboard",
        glyph: &glyphs::SUB_LIVINGROOM_CUPBOARD,
        keywords: &[
            "cupboard",
            "cabinet",
            "sideboard",
            "buffet",
            "dresser",
            "drawer",
            "chest",
        ],
    },
    Subcategory {
        name: "Curtains & Blinds",
        glyph: &glyphs::SUB_LIVINGROOM_CURTAINS_BLINDS,
        keywords: &["curtain", "blind", "shutter", "rideau"],
    },
    Subcategory {
        name: "Fireplaces",
        glyph: &glyphs::SUB_LIVINGROOM_FIREPLACES,
        keywords: &["fireplace", "fire", "stove", "chimney", "heating"],
    },
    Subcategory {
        name: "Chairs",
        glyph: &glyphs::SUB_LIVINGROOM_CHAIRS,
        keywords: &["chair", "stool", "seat", "bench"],
    },
    Subcategory {
        name: "Tables",
        glyph: &glyphs::SUB_LIVINGROOM_TABLES,
        keywords: &["table", "desk", "dining", "dinner"],
    },
    Subcategory {
        name: "Decors",
        glyph: &glyphs::SUB_LIVINGROOM_DECORS,
        keywords: &[
            "decoration",
            "picture",
            "vase",
            "plant",
            "flower",
            "aquarium",
            "fish",
            "rug",
            "carpet",
            "piano",
            "music",
        ],
    },
];

static STAIRCASES: &[Subcategory] = &[
    Subcategory {
        name: "Escalators",
        glyph: &glyphs::SUB_STAIRCASES_ESCALATORS,
        keywords: &["escalator", "elevator", "lift"],
    },
    Subcategory {
        name: "Outdoor stairs",
        glyph: &glyphs::SUB_STAIRCASES_OUTDOOR_STAIRS,
        keywords: &["outdoor", "exterior", "garden"],
    },
    Subcategory {
        name: "Spiral & Curved",
        glyph: &glyphs::SUB_STAIRCASES_SPIRAL_CURVED,
        keywords: &["spiral", "curved", "round", "helical", "colimacon"],
    },
    Subcategory {
        name: "Straight & Angled",
        glyph: &glyphs::SUB_STAIRCASES_STRAIGHT_ANGLED,
        keywords: &["straight", "landing", "angled", "quarter", "half", "stair"],
    },
];

static EXTERIOR: &[Subcategory] = &[
    Subcategory {
        name: "Pools",
        glyph: &glyphs::SUB_EXTERIOR_POOLS,
        keywords: &["pool", "piscine", "spa", "pond"],
    },
    Subcategory {
        name: "Gates & Fences",
        glyph: &glyphs::SUB_EXTERIOR_GATES_FENCES,
        keywords: &["gate", "fence", "hedge", "portail", "barrier"],
    },
    Subcategory {
        name: "Trees & Plants",
        glyph: &glyphs::SUB_EXTERIOR_TREES_PLANTS,
        keywords: &["tree", "plant", "flower", "bush", "shrub", "grass", "palm"],
    },
    Subcategory {
        name: "Umbrellas & Gazebos",
        glyph: &glyphs::SUB_EXTERIOR_UMBRELLAS_GAZEBOS,
        keywords: &["umbrella", "parasol", "gazebo", "pergola", "awning", "tent"],
    },
    Subcategory {
        name: "Street Furniture",
        glyph: &glyphs::SUB_EXTERIOR_STREET_FURNITURE,
        keywords: &["street", "lamp post", "bollard", "bin", "sign", "mailbox"],
    },
    Subcategory {
        name: "Chairs & Benches",
        glyph: &glyphs::SUB_EXTERIOR_CHAIRS_BENCHES,
        keywords: &["chair", "bench", "seat", "lounger", "deckchair", "stool"],
    },
    Subcategory {
        name: "Tables",
        glyph: &glyphs::SUB_EXTERIOR_TABLES,
        keywords: &["table"],
    },
    Subcategory {
        name: "Garden Decors",
        glyph: &glyphs::SUB_EXTERIOR_GARDEN_DECORS,
        keywords: &[
            "barbecue", "grill", "fountain", "statue", "pot", "decor", "well",
        ],
    },
];

static DOORS_AND_WINDOWS: &[Subcategory] = &[
    Subcategory {
        name: "Garage",
        glyph: &glyphs::SUB_DOORSWINDOWS_GARAGE,
        keywords: &["garage"],
    },
    Subcategory {
        name: "Windows",
        glyph: &glyphs::SUB_DOORSWINDOWS_WINDOWS,
        keywords: &["window", "fenetre", "skylight", "hatch", "bay"],
    },
    Subcategory {
        name: "Doors",
        glyph: &glyphs::SUB_DOORSWINDOWS_DOORS,
        keywords: &["door", "porte", "gate", "opening", "frame", "arch"],
    },
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalization_folds_case_and_accents() {
        assert_eq!(normalize("Éclairage"), "eclairage");
        assert_eq!(normalize("Portes et Fenêtres"), "portes et fenetres");
        assert_eq!(normalize("SALLE DE BAINS"), "salle de bains");
    }

    #[test]
    fn localized_categories_map_to_asset_icons_not_folders() {
        for (category, expected) in [
            ("Doors and windows", CategoryIcon::DoorsAndWindows),
            ("Portes et fenêtres", CategoryIcon::DoorsAndWindows),
            ("Fermetures", CategoryIcon::DoorsAndWindows),
            ("Bedroom", CategoryIcon::Bedroom),
            ("Chambre", CategoryIcon::Bedroom),
            ("Salle de bains", CategoryIcon::Bathroom),
            ("Kitchen", CategoryIcon::Kitchen),
            ("Cuisine", CategoryIcon::Kitchen),
            ("Living room", CategoryIcon::LivingRoom),
            ("Office", CategoryIcon::Office),
            ("Lights", CategoryIcon::Lights),
            ("Éclairage", CategoryIcon::Lights),
            ("Staircases", CategoryIcon::Staircases),
            ("Escaliers", CategoryIcon::Staircases),
            ("Exteriors", CategoryIcon::Exterior),
            ("Miscellaneous", CategoryIcon::Miscellaneous),
            ("Divers", CategoryIcon::Miscellaneous),
        ] {
            assert_eq!(category_kind(category), expected, "category {category}");
        }
    }

    #[test]
    fn user_entrance_assets_have_separate_categories() {
        let category = category_kind("User");
        for (name, expected) in [
            ("approach step 1", "Steps and platforms"),
            ("door platform", "Steps and platforms"),
            ("limestone pile beside backyard descent", "Stonework"),
            ("metal handrail beside backyard descent", "Fences and railings"),
            ("timber screen along entrance garden", "Fences and railings"),
            ("exposed gray concrete foundations", "Building parts"),
            ("entrance soffit and shallow overhang", "Building parts"),
            ("gray entrance screen door and transom", "Doors and windows"),
            ("exterior condenser 1", "Outdoor equipment"),
        ] {
            let found = subcategory_of(category, name)
                .map(|i| category.subcategories()[i].name);
            assert_eq!(found, Some(expected), "{name}");
        }
    }

    #[test]
    fn every_category_has_the_reference_subcategories_and_glyphs() {
        for (category, expected) in [
            (CategoryIcon::Bedroom, 8),
            (CategoryIcon::Bathroom, 7),
            (CategoryIcon::Miscellaneous, 16),
            (CategoryIcon::Kitchen, 9),
            (CategoryIcon::Characters, 2),
            (CategoryIcon::Lights, 6),
            (CategoryIcon::Vehicles, 4),
            (CategoryIcon::Office, 7),
            (CategoryIcon::LivingRoom, 13),
            (CategoryIcon::Staircases, 4),
            (CategoryIcon::Exterior, 8),
            (CategoryIcon::DoorsAndWindows, 3),
        ] {
            let subcategories = category.subcategories();
            assert_eq!(subcategories.len(), expected, "{category:?}");
            assert!(!category.glyph().strokes.is_empty(), "{category:?}");
            for subcategory in subcategories {
                assert!(
                    !subcategory.glyph.strokes.is_empty(),
                    "{} has no glyph",
                    subcategory.name
                );
                assert!(
                    !subcategory.keywords.is_empty(),
                    "{} has no keywords",
                    subcategory.name
                );
            }
        }
    }

    #[test]
    fn items_classify_into_the_expected_subcategory() {
        for (category, text, expected) in [
            (CategoryIcon::DoorsAndWindows, "door", Some("Doors")),
            (
                CategoryIcon::DoorsAndWindows,
                "double window",
                Some("Windows"),
            ),
            (CategoryIcon::DoorsAndWindows, "garage door", Some("Garage")),
            (CategoryIcon::Bathroom, "bath tub", Some("Baths")),
            (CategoryIcon::Bathroom, "classic toilet", Some("Toilets")),
            (CategoryIcon::Bathroom, "shower cabin", Some("Showers")),
            (
                CategoryIcon::Kitchen,
                "refrigerator",
                Some("Household Appliances"),
            ),
            (CategoryIcon::LivingRoom, "corner sofa", Some("Sofas")),
            (CategoryIcon::LivingRoom, "armchair", Some("Armchairs")),
            (
                CategoryIcon::Bedroom,
                "bedside table",
                Some("Bedside Tables"),
            ),
            (CategoryIcon::Bedroom, "wardrobe", Some("Wardrobes")),
            (
                CategoryIcon::Staircases,
                "straight staircase",
                Some("Straight & Angled"),
            ),
            (CategoryIcon::Lights, "ceiling lamp", Some("Ceiling Lights")),
            (CategoryIcon::Characters, "woman", Some("People")),
            (CategoryIcon::Characters, "dog", Some("Pets")),
            (CategoryIcon::Bedroom, "zzz unmatched", None),
        ] {
            let found =
                subcategory_of(category, text).map(|index| category.subcategories()[index].name);
            assert_eq!(found, expected, "{category:?} / {text}");
        }
    }
}
