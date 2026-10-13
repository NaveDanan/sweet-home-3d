use sh3d_core::drawing::{
    DRAWING_SET_SCHEMA_VERSION, DrawingSet, DrawingSheet, DrawingView, DrawingViewKind, PaperSize,
    SheetViewport,
};
use sh3d_core::terrain::{
    Contour, ElevatedPoint, GradeSurface, GradingControl, GradingKind, PlanPath, PlanPoint,
    Profile, RetainingWall, Side, SurveyFormat, SurveyImportRecord, SurveyPoint,
    TERRAIN_SCHEMA_VERSION, Terrain,
};
use sh3d_core::{Home, Site};
use sh3d_io::{
    CompatibilityIssue, HomeSource, Sh3dWriteOptions, read_home, read_home_xml, write_home_xml,
    write_sh3d,
};
use std::io::{Cursor, Read, Write};
use zip::write::SimpleFileOptions;
use zip::{ZipArchive, ZipWriter};

fn terrain_fixture() -> Terrain {
    let mut terrain = Terrain {
        id: "terrain-main".into(),
        schema_version: TERRAIN_SCHEMA_VERSION,
        ..Terrain::default()
    };
    terrain.existing.points = vec![
        SurveyPoint {
            id: "point-1".into(),
            position: ElevatedPoint::new(0.0, 0.0, 10.0),
            code: "BM<&\"".into(),
            enabled: true,
            source: None,
        },
        SurveyPoint {
            id: "point-2".into(),
            position: ElevatedPoint::new(1000.0, 0.0, 20.0),
            code: String::new(),
            enabled: true,
            source: None,
        },
    ];
    terrain.existing.contours.push(Contour {
        id: "contour-1".into(),
        elevation: 15.0,
        path: PlanPath::polyline(vec![
            PlanPoint::new(0.0, 100.0),
            PlanPoint::new(500.0, 125.0),
            PlanPoint::new(1000.0, 100.0),
        ]),
        enabled: true,
        source: None,
    });
    terrain.grading.push(GradingControl {
        id: "pad-1".into(),
        name: "House pad".into(),
        enabled: true,
        kind: GradingKind::Pad {
            boundary: vec![
                PlanPoint::new(100.0, 100.0),
                PlanPoint::new(400.0, 100.0),
                PlanPoint::new(400.0, 300.0),
            ],
            surface: GradeSurface::Flat { elevation: 25.0 },
            excavate: true,
        },
    });
    terrain.grading.push(GradingControl {
        id: "wall-1".into(),
        name: "Retaining wall".into(),
        enabled: true,
        kind: GradingKind::RetainingWall(RetainingWall {
            path: PlanPath::polyline(vec![
                PlanPoint::new(0.0, 500.0),
                PlanPoint::new(1000.0, 500.0),
            ]),
            thickness: 20.0,
            retained_side: Side::Left,
            top: Profile::constant(100.0),
            base: Profile::constant(-50.0),
            high_ground: Profile::constant(80.0),
            low_ground: Profile::constant(5.0),
            color: Some(0xffa0_8060),
            cap: None,
        }),
    });
    terrain.imports.push(SurveyImportRecord {
        id: "import-1".into(),
        file_name: "survey <& \"quoted\".csv".into(),
        format: SurveyFormat::Csv,
        settings: Default::default(),
        content: "name,x,y,z\n\"A<&\",1,2,3\n\"quoted\",4,5,6\n".into(),
    });
    terrain
}

fn drawing_set_fixture() -> DrawingSet {
    let view = DrawingView::new("Site <& plan", DrawingViewKind::SitePlan);
    let mut drawing_set = DrawingSet {
        id: "drawing-set-main".into(),
        schema_version: DRAWING_SET_SCHEMA_VERSION,
        ..DrawingSet::default()
    };
    drawing_set.title_block.project = "Terrain & grading\nPhase \"A\"".into();
    drawing_set.sheets.push(DrawingSheet {
        id: "sheet-1".into(),
        number: "L-101".into(),
        title: "Site plan".into(),
        paper: PaperSize::A3,
        landscape: true,
        margin_mm: 10.0,
        revision: "A".into(),
        date: "2026-10-03".into(),
        viewports: vec![SheetViewport {
            id: "viewport-1".into(),
            view_id: view.id.clone(),
            scale: 100.0,
            position_mm: [20.0, 30.0],
            size_mm: [240.0, 160.0],
            center: Some([500.0, 250.0]),
            show_title: true,
        }],
        included: true,
    });
    drawing_set.views.push(view);
    drawing_set
}

fn populated_home() -> Home {
    let mut home = Home::default();
    home.site = Some(Site::default());
    home.terrain = Some(terrain_fixture());
    home.drawing_set = Some(drawing_set_fixture());
    home
}

fn unreadable_text(value: &str) -> String {
    serde_json::from_str::<serde_json::Value>(value)
        .ok()
        .filter(|value| {
            value.get("format").and_then(|format| format.as_str())
                == Some("sh3d-unreadable-element-v1")
        })
        .and_then(|value| {
            value
                .get("text")
                .and_then(|text| text.as_str())
                .map(str::to_owned)
        })
        .unwrap_or_else(|| value.to_owned())
}

fn element_xml<'a>(xml: &'a str, element: &str) -> &'a str {
    let start = xml.find(&format!("<{element} ")).unwrap();
    let end_tag = format!("</{element}>");
    let end = xml[start..].find(&end_tag).unwrap() + start + end_tag.len();
    &xml[start..end]
}

#[test]
fn xml_round_trip_preserves_typed_terrain_drawing_set_and_absence() {
    for home in [Home::default(), populated_home()] {
        let xml = write_home_xml(&home).unwrap();
        let xml_text = String::from_utf8(xml.clone()).unwrap();
        if home.terrain.is_some() {
            assert!(
                xml_text.contains("<terrain id='terrain-main' schemaVersion='1' encoding='json'>")
            );
            assert!(
                xml_text.contains(
                    "<drawingSet id='drawing-set-main' schemaVersion='1' encoding='json'>"
                )
            );
            assert!(xml_text.contains("&lt;"));
            assert!(xml_text.contains("&amp;"));
            assert!(xml_text.contains("\\n"));
        }
        let loaded = read_home_xml(Cursor::new(xml)).unwrap();
        assert_eq!(loaded.home.terrain, home.terrain);
        assert_eq!(loaded.home.drawing_set, home.drawing_set);
        assert!(loaded.compatibility.issues.is_empty());
    }
}

#[test]
fn malformed_payloads_are_reported_and_preserved_on_resave() {
    let raw_terrain = "{\"unterminated\":\"<tag>&\n";
    let escaped = raw_terrain
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('\n', "&#10;");
    let raw_drawing_set = "42";
    let xml = format!(
        "<?xml version='1.0'?><home version='{}'><terrain id='broken' schemaVersion='1' encoding='json'>{escaped}</terrain><drawingSet id='broken' schemaVersion='1' encoding='json'>{raw_drawing_set}</drawingSet></home>",
        sh3d_core::CURRENT_HOME_VERSION
    );
    let loaded = read_home_xml(Cursor::new(xml)).unwrap();
    assert!(loaded.home.terrain.is_none());
    assert!(loaded.home.drawing_set.is_none());
    assert_eq!(
        unreadable_text(&loaded.home.properties["sh3d.terrain.unreadable"]),
        raw_terrain
    );
    assert_eq!(
        unreadable_text(&loaded.home.properties["sh3d.drawingSet.unreadable"]),
        raw_drawing_set
    );
    assert!(loaded.compatibility.issues.iter().any(|issue| matches!(
        issue,
        CompatibilityIssue::UnreadableEmbeddedData { element, .. } if element == "terrain"
    )));
    assert!(loaded.compatibility.issues.iter().any(|issue| matches!(
        issue,
        CompatibilityIssue::UnreadableEmbeddedData { element, .. } if element == "drawingSet"
    )));

    let resaved = write_home_xml(&loaded.home).unwrap();
    let reloaded = read_home_xml(Cursor::new(resaved)).unwrap();
    assert!(reloaded.home.terrain.is_none());
    assert!(reloaded.home.drawing_set.is_none());
    assert_eq!(
        unreadable_text(&reloaded.home.properties["sh3d.terrain.unreadable"]),
        raw_terrain
    );
    assert_eq!(
        unreadable_text(&reloaded.home.properties["sh3d.drawingSet.unreadable"]),
        raw_drawing_set
    );
}

#[test]
fn unreadable_attributes_and_newer_schema_warning_survive_repeated_resaves() {
    let terrain_element = "<terrain id='future-terrain' schemaVersion='99' encoding='future-json' vendor='acme'>opaque&lt;&amp;terrain</terrain>";
    let drawing_element = "<drawingSet id='future-drawings' schemaVersion='77' encoding='future-binary' vendor='acme'>opaque&lt;&amp;drawings</drawingSet>";
    let xml = format!(
        "<?xml version='1.0'?><home version='{}'>{terrain_element}{drawing_element}</home>",
        sh3d_core::CURRENT_HOME_VERSION
    );

    let first = read_home_xml(Cursor::new(xml)).unwrap();
    for (element, version) in [("terrain", 99), ("drawingSet", 77)] {
        assert!(first.compatibility.issues.iter().any(|issue| matches!(
            issue,
            CompatibilityIssue::NewerEmbeddedSchema {
                element: issue_element,
                version: issue_version,
                ..
            } if issue_element == element && *issue_version == version
        )));
    }
    let first_save = String::from_utf8(write_home_xml(&first.home).unwrap()).unwrap();
    assert_eq!(element_xml(&first_save, "terrain"), terrain_element);
    assert_eq!(element_xml(&first_save, "drawingSet"), drawing_element);

    let second = read_home_xml(Cursor::new(first_save)).unwrap();
    for (element, version) in [("terrain", 99), ("drawingSet", 77)] {
        assert!(second.compatibility.issues.iter().any(|issue| matches!(
            issue,
            CompatibilityIssue::NewerEmbeddedSchema {
                element: issue_element,
                version: issue_version,
                ..
            } if issue_element == element && *issue_version == version
        )));
    }
    let second_save = String::from_utf8(write_home_xml(&second.home).unwrap()).unwrap();
    assert_eq!(element_xml(&second_save, "terrain"), terrain_element);
    assert_eq!(element_xml(&second_save, "drawingSet"), drawing_element);
}

#[test]
fn plain_unreadable_properties_remain_backward_compatible() {
    let mut home = Home::default();
    home.properties
        .insert("sh3d.terrain.unreadable".into(), "legacy <& terrain".into());
    let first_save = String::from_utf8(write_home_xml(&home).unwrap()).unwrap();
    let first_element = "<terrain id='unreadable-terrain' schemaVersion='1' encoding='json'>legacy &lt;&amp; terrain</terrain>";
    assert_eq!(element_xml(&first_save, "terrain"), first_element);

    let loaded = read_home_xml(Cursor::new(first_save)).unwrap();
    assert_eq!(
        unreadable_text(&loaded.home.properties["sh3d.terrain.unreadable"]),
        "legacy <& terrain"
    );
    let second_save = String::from_utf8(write_home_xml(&loaded.home).unwrap()).unwrap();
    assert_eq!(element_xml(&second_save, "terrain"), first_element);
}

#[test]
fn duplicate_ordinary_home_properties_use_the_last_value() {
    let xml = format!(
        "<?xml version='1.0'?><home version='{}'><property name='duplicate' value='first'/><property name='duplicate' value='last'/></home>",
        sh3d_core::CURRENT_HOME_VERSION
    );
    let loaded = read_home_xml(Cursor::new(xml)).unwrap();
    assert_eq!(loaded.home.properties["duplicate"], "last");
}

#[test]
fn old_home_without_typed_elements_loads_with_none() {
    let xml = format!(
        "<?xml version='1.0'?><home version='{}' wallHeight='250'/>",
        sh3d_core::CURRENT_HOME_VERSION
    );
    let loaded = read_home_xml(Cursor::new(xml)).unwrap();
    assert!(loaded.home.terrain.is_none());
    assert!(loaded.home.drawing_set.is_none());
}

#[test]
fn newer_schema_loads_with_defaults_and_reports_compatibility_issue() {
    let mut terrain = Terrain::default();
    terrain.schema_version = TERRAIN_SCHEMA_VERSION + 1;
    let payload = serde_json::to_string(&terrain).unwrap();
    let xml = format!(
        "<?xml version='1.0'?><home version='{}'><terrain id='{}' schemaVersion='{}' encoding='json'>{payload}</terrain></home>",
        sh3d_core::CURRENT_HOME_VERSION,
        terrain.id,
        terrain.schema_version
    );
    let loaded = read_home_xml(Cursor::new(xml)).unwrap();
    assert_eq!(loaded.home.terrain, Some(terrain));
    assert!(loaded.compatibility.issues.iter().any(|issue| matches!(
        issue,
        CompatibilityIssue::NewerEmbeddedSchema {
            element,
            version,
            supported,
            ..
        } if element == "terrain"
            && *version == TERRAIN_SCHEMA_VERSION + 1
            && *supported == TERRAIN_SCHEMA_VERSION
    )));
}

#[test]
fn large_survey_round_trips() {
    let mut home = Home::default();
    let mut terrain = Terrain::default();
    terrain.existing.points = (0..10_000)
        .map(|index| SurveyPoint {
            id: format!("point-{index}").into(),
            position: ElevatedPoint::new(
                f64::from(index),
                f64::from(index % 137),
                f64::from(index % 29) - 14.0,
            ),
            code: if index % 10 == 0 {
                "TOPO".into()
            } else {
                String::new()
            },
            enabled: true,
            source: None,
        })
        .collect();
    home.terrain = Some(terrain.clone());
    let loaded = read_home_xml(Cursor::new(write_home_xml(&home).unwrap())).unwrap();
    assert_eq!(loaded.home.terrain, Some(terrain));
}

#[test]
fn archive_round_trip_preserves_typed_models() {
    let home = populated_home();
    let archive = write_sh3d(Cursor::new(Vec::new()), &home, &Sh3dWriteOptions::default())
        .unwrap()
        .into_inner();
    let loaded = read_home(Cursor::new(archive)).unwrap();
    assert_eq!(loaded.source, HomeSource::Sh3dArchiveXml);
    assert_eq!(loaded.home.terrain, home.terrain);
    assert_eq!(loaded.home.drawing_set, home.drawing_set);
}

#[test]
fn java_stream_carrier_survives_a_binary_only_resave_path_and_long_strings() {
    let mut home = populated_home();
    home.properties
        .insert("sh3d.terrain.json".into(), "stale".into());
    home.properties
        .insert("sh3d.drawingSet.json".into(), "stale".into());
    home.terrain.as_mut().unwrap().imports[0]
        .content
        .push_str(&"survey-data<&\"\n".repeat(6_000));
    let archive = write_sh3d(Cursor::new(Vec::new()), &home, &Sh3dWriteOptions::default())
        .unwrap()
        .into_inner();

    let mut archive = ZipArchive::new(Cursor::new(archive)).unwrap();
    let mut java_home = Vec::new();
    archive
        .by_name("Home")
        .unwrap()
        .read_to_end(&mut java_home)
        .unwrap();
    let mut home_xml = String::new();
    archive
        .by_name("Home.xml")
        .unwrap()
        .read_to_string(&mut home_xml)
        .unwrap();
    assert!(!home_xml.contains("sh3d.terrain.json"));
    assert!(!home_xml.contains("sh3d.drawingSet.json"));
    let mut binary_only = ZipWriter::new(Cursor::new(Vec::new()));
    binary_only
        .start_file("Home", SimpleFileOptions::default())
        .unwrap();
    binary_only.write_all(&java_home).unwrap();
    let binary_only = binary_only.finish().unwrap().into_inner();

    let from_java_stream = read_home(Cursor::new(binary_only)).unwrap();
    assert_eq!(from_java_stream.source, HomeSource::Sh3dArchiveBinary);
    assert_eq!(from_java_stream.home.terrain, home.terrain);
    assert_eq!(from_java_stream.home.drawing_set, home.drawing_set);
    assert!(
        !from_java_stream
            .home
            .properties
            .contains_key("sh3d.terrain.json")
    );
    assert!(
        !from_java_stream
            .home
            .properties
            .contains_key("sh3d.drawingSet.json")
    );

    let java_resaved = write_sh3d(
        Cursor::new(Vec::new()),
        &from_java_stream.home,
        &Sh3dWriteOptions::default(),
    )
    .unwrap()
    .into_inner();
    let reopened = read_home(Cursor::new(java_resaved)).unwrap();
    assert_eq!(reopened.home.terrain, home.terrain);
    assert_eq!(reopened.home.drawing_set, home.drawing_set);
}
