use serde_json::Value;
use std::collections::HashSet;
use std::env;
use std::fmt::Write as _;
use std::fs;
use std::path::PathBuf;

const EXPECTED_ACTION_COUNT: usize = 158;
const EXPECTED_MENU_PLACEMENTS: usize = 149;
const EXPECTED_TOOLBAR_PLACEMENTS: usize = 28;
const EXPECTED_UNPLACED_COUNT: usize = 7;

fn main() {
    let manifest_dir = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap());
    let spec_path = manifest_dir.join("../../spec/home-actions.json");
    println!("cargo:rerun-if-changed={}", spec_path.display());

    let text = fs::read_to_string(&spec_path)
        .unwrap_or_else(|error| panic!("failed to read {}: {error}", spec_path.display()));
    let root: Value = serde_json::from_str(&text)
        .unwrap_or_else(|error| panic!("invalid {}: {error}", spec_path.display()));
    let actions = root["actions"]
        .as_array()
        .expect("home-actions.json actions must be an array");
    validate(&root, actions);

    let mut generated = String::new();
    generate_action_id(actions, &mut generated);
    generate_scope(&root, &mut generated);
    generate_metadata(actions, &mut generated);

    let out_path = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("home_actions.rs");
    fs::write(&out_path, generated)
        .unwrap_or_else(|error| panic!("failed to write {}: {error}", out_path.display()));
}

fn validate(root: &Value, actions: &[Value]) {
    assert_eq!(
        root["action_count"].as_u64(),
        Some(EXPECTED_ACTION_COUNT as u64),
        "manifest action_count drifted"
    );
    assert_eq!(
        actions.len(),
        EXPECTED_ACTION_COUNT,
        "manifest action array drifted"
    );

    let mut ids = HashSet::new();
    let mut menu_count = 0;
    let mut toolbar_count = 0;
    for (ordinal, action) in actions.iter().enumerate() {
        let id = required_str(action, "id");
        assert!(ids.insert(id), "duplicate action ID {id}");
        assert_eq!(
            action["enum_ordinal"].as_u64(),
            Some(ordinal as u64),
            "non-contiguous ordinal for {id}"
        );
        assert!(
            nested_resource(action, "name").is_some_and(|name| !name.is_empty()),
            "action {id} has no localized name"
        );

        for placement in placements(action) {
            match required_str(placement, "surface") {
                "main_menu" => menu_count += 1,
                "toolbar" => toolbar_count += 1,
                surface => panic!("unsupported placement surface {surface} for {id}"),
            }
        }
    }
    assert_eq!(menu_count, EXPECTED_MENU_PLACEMENTS);
    assert_eq!(toolbar_count, EXPECTED_TOOLBAR_PLACEMENTS);

    let unplaced = root["actions_without_scoped_placement"]
        .as_array()
        .expect("actions_without_scoped_placement must be an array");
    assert_eq!(unplaced.len(), EXPECTED_UNPLACED_COUNT);
    for id in unplaced {
        let id = id.as_str().expect("unplaced action ID must be a string");
        let action = actions
            .iter()
            .find(|action| required_str(action, "id") == id)
            .unwrap_or_else(|| panic!("unknown unplaced action {id}"));
        assert!(
            placements(action).is_empty(),
            "{id} unexpectedly has a placement"
        );
    }
}

fn generate_action_id(actions: &[Value], output: &mut String) {
    writeln!(
        output,
        "#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]\n#[repr(usize)]\npub enum ActionId {{"
    )
    .unwrap();
    for action in actions {
        let id = required_str(action, "id");
        writeln!(output, "    #[serde(rename = {id:?})]").unwrap();
        writeln!(output, "    {},", rust_variant(id)).unwrap();
    }
    writeln!(output, "}}\n").unwrap();

    writeln!(output, "impl ActionId {{").unwrap();
    for action in actions {
        let id = required_str(action, "id");
        writeln!(
            output,
            "    pub const {id}: Self = Self::{};",
            rust_variant(id)
        )
        .unwrap();
    }
    writeln!(output, "    pub const COUNT: usize = {};", actions.len()).unwrap();
    writeln!(output, "    pub const ALL: [Self; Self::COUNT] = [").unwrap();
    for action in actions {
        writeln!(
            output,
            "        Self::{},",
            rust_variant(required_str(action, "id"))
        )
        .unwrap();
    }
    writeln!(output, "    ];").unwrap();
    writeln!(
        output,
        "    pub const fn ordinal(self) -> usize {{ self as usize }}"
    )
    .unwrap();
    writeln!(output, "    pub const fn as_str(self) -> &'static str {{").unwrap();
    writeln!(output, "        match self {{").unwrap();
    for action in actions {
        let id = required_str(action, "id");
        writeln!(output, "            Self::{} => {id:?},", rust_variant(id)).unwrap();
    }
    writeln!(output, "        }}").unwrap();
    writeln!(output, "    }}").unwrap();
    writeln!(output, "}}\n").unwrap();

    writeln!(output, "impl std::fmt::Display for ActionId {{").unwrap();
    writeln!(
        output,
        "    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {{ formatter.write_str(self.as_str()) }}"
    )
    .unwrap();
    writeln!(output, "}}\n").unwrap();

    writeln!(output, "impl std::str::FromStr for ActionId {{").unwrap();
    writeln!(output, "    type Err = ParseActionIdError;").unwrap();
    writeln!(
        output,
        "    fn from_str(value: &str) -> Result<Self, Self::Err> {{"
    )
    .unwrap();
    writeln!(output, "        match value {{").unwrap();
    for action in actions {
        let id = required_str(action, "id");
        writeln!(
            output,
            "            {id:?} => Ok(Self::{}),",
            rust_variant(id)
        )
        .unwrap();
    }
    writeln!(
        output,
        "            _ => Err(ParseActionIdError::new(value)),"
    )
    .unwrap();
    writeln!(output, "        }}").unwrap();
    writeln!(output, "    }}").unwrap();
    writeln!(output, "}}\n").unwrap();
}

fn generate_scope(root: &Value, output: &mut String) {
    let snapshot = required_str(root, "source_snapshot");
    let scope = required_str(root, "placement_scope");
    writeln!(output, "pub const SOURCE_SNAPSHOT: &str = {snapshot:?};").unwrap();
    writeln!(output, "pub const PLACEMENT_SCOPE: &str = {scope:?};").unwrap();

    writeln!(output, "pub const KNOWN_GAPS: &[&str] = &[").unwrap();
    for gap in root["known_gaps"].as_array().expect("known_gaps array") {
        writeln!(output, "    {:?},", gap.as_str().expect("known gap string")).unwrap();
    }
    writeln!(output, "];\n").unwrap();

    writeln!(
        output,
        "pub const ACTIONS_WITHOUT_SCOPED_PLACEMENT: &[ActionId] = &["
    )
    .unwrap();
    for id in root["actions_without_scoped_placement"]
        .as_array()
        .expect("unplaced actions array")
    {
        writeln!(
            output,
            "    ActionId::{},",
            rust_variant(id.as_str().expect("unplaced action string"))
        )
        .unwrap();
    }
    writeln!(output, "];\n").unwrap();
}

fn generate_metadata(actions: &[Value], output: &mut String) {
    writeln!(
        output,
        "pub static ACTION_METADATA: [ActionMetadata; ActionId::COUNT] = ["
    )
    .unwrap();
    for action in actions {
        let id = required_str(action, "id");
        let resources = &action["resources"];
        writeln!(output, "    ActionMetadata {{").unwrap();
        writeln!(output, "        id: ActionId::{},", rust_variant(id)).unwrap();
        writeln!(
            output,
            "        enabled_at_construction: {},",
            action["enabled_at_construction"]
                .as_bool()
                .expect("enabled_at_construction boolean")
        )
        .unwrap();
        resource_field(output, "name", nested_resource(action, "name"));
        resource_field(output, "popup_name", nested_resource(action, "popup_name"));
        resource_field(
            output,
            "short_description",
            nested_resource(action, "short_description"),
        );
        resource_field(
            output,
            "long_description",
            nested_resource(action, "long_description"),
        );
        resource_field(
            output,
            "mnemonic_key",
            nested_resource(action, "mnemonic_key"),
        );
        resource_field(output, "small_icon", nested_resource(action, "small_icon"));
        resource_field(
            output,
            "toolbar_icon",
            nested_resource(action, "toolbar_icon"),
        );

        writeln!(output, "        accelerators: &[").unwrap();
        for accelerator in resources["accelerators"]
            .as_array()
            .expect("accelerators array")
        {
            writeln!(
                output,
                "            Accelerator {{ platform: {:?}, value: {:?} }},",
                required_str(accelerator, "platform"),
                required_str(accelerator, "value")
            )
            .unwrap();
        }
        writeln!(output, "        ],").unwrap();

        writeln!(output, "        placements: &[").unwrap();
        for placement in placements(action) {
            let surface = match required_str(placement, "surface") {
                "main_menu" => "PlacementSurface::MainMenu",
                "toolbar" => "PlacementSurface::Toolbar",
                _ => unreachable!(),
            };
            let menu_path = placement["menu_path"].as_array();
            let menu_path = match menu_path {
                Some(segments) => format!(
                    "&[{}]",
                    segments
                        .iter()
                        .map(|segment| format!("{:?}", segment.as_str().expect("menu path string")))
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
                None => "&[]".to_owned(),
            };
            writeln!(output, "            Placement {{").unwrap();
            writeln!(output, "                surface: {surface},").unwrap();
            writeln!(output, "                menu_path: {menu_path},").unwrap();
            option_u64_field(output, "source_call_order", &placement["source_call_order"]);
            option_u64_field(output, "separator_group", &placement["separator_group"]);
            writeln!(
                output,
                "                presentation: {:?},",
                required_str(placement, "presentation")
            )
            .unwrap();
            option_str_field(output, "condition", &placement["condition"]);
            option_str_field(
                output,
                "container_condition",
                &placement["container_condition"],
            );
            if placement["dynamic_slot"].is_object() {
                writeln!(output, "                dynamic_slot: Some(DynamicSlot {{").unwrap();
                writeln!(
                    output,
                    "                    after: {:?},",
                    required_str(&placement["dynamic_slot"], "after")
                )
                .unwrap();
                writeln!(
                    output,
                    "                    before: {:?},",
                    required_str(&placement["dynamic_slot"], "before")
                )
                .unwrap();
                writeln!(output, "                }}),").unwrap();
            } else {
                writeln!(output, "                dynamic_slot: None,").unwrap();
            }
            writeln!(output, "            }},").unwrap();
        }
        writeln!(output, "        ],").unwrap();
        writeln!(output, "    }},").unwrap();
    }
    writeln!(output, "];\n").unwrap();
}

fn resource_field(output: &mut String, name: &str, value: Option<&str>) {
    match value {
        Some(value) => writeln!(output, "        {name}: Some({value:?}),"),
        None => writeln!(output, "        {name}: None,"),
    }
    .unwrap();
}

fn option_str_field(output: &mut String, name: &str, value: &Value) {
    match value.as_str() {
        Some(value) => writeln!(output, "                {name}: Some({value:?}),"),
        None => writeln!(output, "                {name}: None,"),
    }
    .unwrap();
}

fn option_u64_field(output: &mut String, name: &str, value: &Value) {
    match value.as_u64() {
        Some(value) => writeln!(output, "                {name}: Some({value}),"),
        None => writeln!(output, "                {name}: None,"),
    }
    .unwrap();
}

fn placements(action: &Value) -> &[Value] {
    action["placements"]
        .as_array()
        .expect("action placements must be an array")
}

fn nested_resource<'a>(action: &'a Value, key: &str) -> Option<&'a str> {
    action["resources"][key]["value"].as_str()
}

fn required_str<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key]
        .as_str()
        .unwrap_or_else(|| panic!("{key} must be a string"))
}

fn rust_variant(id: &str) -> String {
    id.split('_')
        .map(|word| {
            let mut chars = word.chars();
            match chars.next() {
                Some(first) => first
                    .to_uppercase()
                    .chain(chars.flat_map(char::to_lowercase))
                    .collect(),
                None => String::new(),
            }
        })
        .collect()
}
