use sh3d_core::ObjectId;
use sh3d_core::terrain::{
    ImportSettings, LayerRole, LengthUnit, PlanPoint, SurveyDatum, SurveyFormat, SurveyPoint,
    Terrain,
};
use sh3d_terrain::import::{detect_format, detect_settings, preview, reimport, simplify_contour};
use sh3d_terrain::{IssueCode, Severity};

const CSV: &str = include_str!("fixtures/points.csv");
const XYZ: &str = include_str!("fixtures/points.xyz");
const DXF: &str = include_str!("fixtures/survey.dxf");

fn assert_near(actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() < 1e-6,
        "expected {expected}, got {actual}"
    );
}

#[test]
fn detects_delimited_formats_headers_and_columns() {
    assert_eq!(detect_format("survey.csv", CSV), SurveyFormat::Csv);
    assert_eq!(detect_format("survey.xyz", XYZ), SurveyFormat::Xyz);
    assert_eq!(detect_format("unknown", DXF), SurveyFormat::Dxf);

    let settings = detect_settings(SurveyFormat::Csv, CSV);
    assert_eq!(settings.delimiter, Some(','));
    assert!(settings.has_header);
    assert_eq!(settings.x_column, 0);
    assert_eq!(settings.y_column, 1);
    assert_eq!(settings.z_column, 2);
    assert_eq!(settings.code_column, Some(3));

    let xyz_settings = detect_settings(SurveyFormat::Xyz, XYZ);
    assert_eq!(xyz_settings.delimiter, None);
    assert!(!xyz_settings.has_header);
}

#[test]
fn imports_csv_codes_exclusions_bounds_and_datum_height() {
    let mut settings = detect_settings(SurveyFormat::Csv, CSV);
    settings.units = LengthUnit::Metre;
    settings.excluded_codes.push("roof".to_owned());
    let datum = SurveyDatum {
        reference_elevation_cm: 10_600.0,
        survey_origin: [512_345.678, 4_123_456.789],
        ..SurveyDatum::default()
    };
    let imported = preview(
        "points.csv",
        CSV,
        SurveyFormat::Csv,
        &settings,
        &datum,
        None,
    )
    .unwrap();

    assert_eq!(imported.source.points.len(), 3);
    assert_eq!(imported.stats.point_count, 3);
    assert_eq!(imported.stats.excluded_count, 1);
    assert_eq!(imported.source.points[0].code, "GROUND");
    assert_near(imported.source.points[0].position.z, -300.0);
    assert_eq!(imported.record.content, CSV);
    assert!(
        imported
            .source
            .points
            .iter()
            .all(|point| point.source.as_ref() == Some(&imported.record.id))
    );
    assert_near(imported.stats.survey_min[0], 512_345.678);
    assert_near(imported.stats.survey_max[1], 4_123_466.789);
}

#[test]
fn imports_whitespace_xyz_and_northing_first_data() {
    let settings = detect_settings(SurveyFormat::Xyz, XYZ);
    let imported = preview(
        "points.xyz",
        XYZ,
        SurveyFormat::Xyz,
        &settings,
        &SurveyDatum::default(),
        None,
    )
    .unwrap();
    assert_eq!(imported.source.points.len(), 3);

    let settings = ImportSettings {
        units: LengthUnit::Centimetre,
        swap_xy: true,
        ..ImportSettings::default()
    };
    let imported = preview(
        "northing.xyz",
        "200 100 3\n201 100 3\n200 101 3",
        SurveyFormat::Xyz,
        &settings,
        &SurveyDatum::default(),
        None,
    )
    .unwrap();
    assert_near(imported.source.points[0].position.x, 100.0);
    assert_near(imported.source.points[0].position.y, -200.0);
}

#[test]
fn semicolon_files_support_decimal_commas() {
    let content = "x;y;z\n1,25;2,5;3,75\n11,25;2,5;3,75\n1,25;12,5;3,75";
    let mut settings = detect_settings(SurveyFormat::Csv, content);
    settings.units = LengthUnit::Centimetre;
    assert_eq!(settings.delimiter, Some(';'));
    let imported = preview(
        "decimal-comma.csv",
        content,
        SurveyFormat::Csv,
        &settings,
        &SurveyDatum::default(),
        None,
    )
    .unwrap();
    assert_near(imported.source.points[0].position.x, 1.25);
    assert_near(imported.source.points[0].position.y, -2.5);
    assert_near(imported.source.points[0].position.z, 3.75);
}

#[test]
fn metre_and_centimetre_files_are_equivalent() {
    let metre_settings = ImportSettings {
        units: LengthUnit::Metre,
        ..ImportSettings::default()
    };
    let centimetre_settings = ImportSettings {
        units: LengthUnit::Centimetre,
        ..ImportSettings::default()
    };
    let datum = SurveyDatum {
        reference_elevation_cm: 10_600.0,
        ..SurveyDatum::default()
    };
    let metres = preview(
        "m.xyz",
        "12.5 7.25 103\n22.5 7.25 103\n12.5 17.25 103",
        SurveyFormat::Xyz,
        &metre_settings,
        &datum,
        None,
    )
    .unwrap();
    let centimetres = preview(
        "cm.xyz",
        "1250 725 10300\n2250 725 10300\n1250 1725 10300",
        SurveyFormat::Xyz,
        &centimetre_settings,
        &datum,
        None,
    )
    .unwrap();
    for (metre, centimetre) in metres.source.points.iter().zip(&centimetres.source.points) {
        assert_near(metre.position.x, centimetre.position.x);
        assert_near(metre.position.y, centimetre.position.y);
        assert_near(metre.position.z, centimetre.position.z);
    }
}

#[test]
fn large_coordinates_survive_the_datum_round_trip() {
    let settings = ImportSettings {
        units: LengthUnit::Metre,
        ..ImportSettings::default()
    };
    let datum = SurveyDatum {
        reference_elevation_cm: 10_600.0,
        survey_origin: [512_345.0, 4_123_456.0],
        rotation: 0.3,
        model_origin: PlanPoint::new(250.0, -125.0),
        ..SurveyDatum::default()
    };
    let imported = preview(
        "large.xyz",
        "512345.678 4123456.789 103\n512355.678 4123456.789 103\n512345.678 4123466.789 103",
        SurveyFormat::Xyz,
        &settings,
        &datum,
        None,
    )
    .unwrap();
    let back = datum.model_to_survey(imported.source.points[0].position);
    assert_near(back[0], 512_345.678);
    assert_near(back[1], 4_123_456.789);
    assert_near(back[2], 103.0);
}

#[test]
fn duplicate_points_are_deduplicated_but_conflicting_heights_are_kept() {
    let settings = ImportSettings {
        units: LengthUnit::Centimetre,
        ..ImportSettings::default()
    };
    let imported = preview(
        "conflicts.xyz",
        "0 0 10\n0 0 10\n0 0 20\n10 0 10\n0 10 10",
        SurveyFormat::Xyz,
        &settings,
        &SurveyDatum::default(),
        None,
    )
    .unwrap();

    assert_eq!(imported.source.points.len(), 4);
    assert!(
        imported
            .issues
            .iter()
            .any(|issue| issue.code == IssueCode::DuplicatePoint)
    );
    let conflict = imported
        .issues
        .iter()
        .find(|issue| issue.code == IssueCode::ConflictingElevation)
        .unwrap();
    assert_eq!(conflict.severity, Severity::Error);
    assert_eq!(conflict.location, Some(PlanPoint::new(0.0, 0.0)));
    assert_eq!(conflict.objects.len(), 2);
}

#[test]
fn imports_documented_ascii_dxf_subset_and_reports_unsupported_entities() {
    let settings = detect_settings(SurveyFormat::Dxf, DXF);
    assert_eq!(settings.units, LengthUnit::Metre);
    let imported = preview(
        "survey.dxf",
        DXF,
        SurveyFormat::Dxf,
        &settings,
        &SurveyDatum::default(),
        None,
    )
    .unwrap();

    assert_eq!(imported.source.points.len(), 3);
    assert_eq!(imported.source.contours.len(), 1);
    assert_eq!(imported.source.breaklines.len(), 1);
    assert_eq!(imported.source.reference_lines.len(), 1);
    assert_eq!(
        imported.source.reference_lines[0].kind,
        sh3d_core::terrain::ReferenceKind::SurveyBoundary
    );
    assert!(imported.issues.iter().any(|issue| {
        issue.code == IssueCode::UnsupportedEntity && issue.message.contains("varying elevations")
    }));
    for entity in ["TEXT", "ARC"] {
        assert!(imported.issues.iter().any(|issue| {
            issue.code == IssueCode::UnsupportedEntity
                && issue.message.contains(entity)
                && issue.message.contains("1 occurrence")
        }));
    }
    let contours = imported
        .layers
        .iter()
        .find(|layer| layer.name == "CONTOURS")
        .unwrap();
    assert_eq!(contours.suggested_role, LayerRole::Contours);
    let boundary = imported
        .layers
        .iter()
        .find(|layer| layer.name == "PROPERTY_BOUNDARY")
        .unwrap();
    assert_eq!(boundary.role, LayerRole::SurveyBoundary);
}

#[test]
fn settings_override_dxf_units_with_a_warning() {
    let settings = ImportSettings {
        units: LengthUnit::Centimetre,
        ..ImportSettings::default()
    };
    let imported = preview(
        "survey.dxf",
        DXF,
        SurveyFormat::Dxf,
        &settings,
        &SurveyDatum::default(),
        None,
    )
    .unwrap();
    assert!(
        imported
            .issues
            .iter()
            .any(|issue| issue.message.contains("$INSUNITS")
                && issue.message.contains("Centimetres"))
    );
}

#[test]
fn explicit_dxf_layer_roles_override_suggestions_and_count_ignored_entities() {
    let mut settings = detect_settings(SurveyFormat::Dxf, DXF);
    settings
        .layer_roles
        .insert("spot_survey".to_owned(), LayerRole::Ignore);
    let imported = preview(
        "survey.dxf",
        DXF,
        SurveyFormat::Dxf,
        &settings,
        &SurveyDatum::default(),
        None,
    )
    .unwrap();
    assert!(imported.source.points.is_empty());
    assert_eq!(imported.stats.excluded_count, 3);
    assert_eq!(
        imported
            .layers
            .iter()
            .find(|layer| layer.name == "SPOT_SURVEY")
            .unwrap()
            .role,
        LayerRole::Ignore
    );
}

#[test]
fn ids_do_not_collide_with_the_target_and_reimport_is_reproducible() {
    let mut target = Terrain::default();
    target.existing.points.push(SurveyPoint {
        id: ObjectId::explicit("p1"),
        position: Default::default(),
        code: String::new(),
        enabled: true,
        source: None,
    });
    target.imports.push(sh3d_core::terrain::SurveyImportRecord {
        id: ObjectId::explicit("imp1"),
        file_name: "old.xyz".to_owned(),
        format: SurveyFormat::Xyz,
        settings: ImportSettings::default(),
        content: String::new(),
    });
    let settings = detect_settings(SurveyFormat::Xyz, XYZ);
    let imported = preview(
        "points.xyz",
        XYZ,
        SurveyFormat::Xyz,
        &settings,
        &SurveyDatum::default(),
        Some(&target),
    )
    .unwrap();
    assert_eq!(imported.record.id.as_str(), "imp2");
    assert_eq!(imported.source.points[0].id.as_str(), "p2");

    let initial = preview(
        "points.xyz",
        XYZ,
        SurveyFormat::Xyz,
        &settings,
        &SurveyDatum::default(),
        None,
    )
    .unwrap();
    let rebuilt = reimport(&initial.record, &SurveyDatum::default(), None).unwrap();
    assert_eq!(rebuilt.record, initial.record);
    assert_eq!(rebuilt.source, initial.source);
    assert_eq!(rebuilt.stats, initial.stats);
}

#[test]
fn malformed_inputs_never_panic() {
    for (format, content) in [
        (SurveyFormat::Csv, "\0,NaN,\n1"),
        (SurveyFormat::Xyz, "garbage\n1 2"),
        (
            SurveyFormat::Dxf,
            "0\nSECTION\n2\nENTITIES\n0\nLWPOLYLINE\n10",
        ),
    ] {
        let result = std::panic::catch_unwind(|| {
            preview(
                "garbage",
                content,
                format,
                &ImportSettings::default(),
                &SurveyDatum::default(),
                None,
            )
        });
        assert!(result.is_ok());
    }
    let binary = preview(
        "binary.dxf",
        "AutoCAD Binary DXF\r\n",
        SurveyFormat::Dxf,
        &ImportSettings::default(),
        &SurveyDatum::default(),
        None,
    );
    assert!(binary.is_err());
}

#[test]
fn simplify_contour_respects_tolerance_and_retains_endpoints() {
    let points = [
        PlanPoint::new(0.0, 0.0),
        PlanPoint::new(2.0, 0.05),
        PlanPoint::new(4.0, -0.04),
        PlanPoint::new(6.0, 1.0),
    ];
    let simplified = simplify_contour(&points, false, 0.1);
    assert_eq!(simplified.first(), points.first());
    assert_eq!(simplified.last(), points.last());
    assert_eq!(simplified.len(), 3);

    let unchanged = simplify_contour(&points, false, 0.01);
    assert_eq!(unchanged, points);
}
