//! Analytic acceptance fixtures for the shared terrain surface seam.
use sh3d_core::ObjectId;
use sh3d_core::terrain::*;
use sh3d_terrain::{IssueCode, Surface, cut_fill, evaluate, format_grade, grade_between};

const MM: f64 = 0.1;

fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Vec<PlanPoint> {
    vec![
        PlanPoint::new(x0, y0),
        PlanPoint::new(x1, y0),
        PlanPoint::new(x1, y1),
        PlanPoint::new(x0, y1),
    ]
}

fn region(id: &str, ring: Vec<PlanPoint>, surface: GradeSurface) -> ElevationRegion {
    ElevationRegion {
        id: id.into(),
        boundary: ring,
        surface,
        enabled: true,
    }
}

/// 30 m wide (x) by 40 m long (y) plane falling from +106.00 m at y=0 to
/// +100.00 m at y=40 m, with building reference zero at +106.00 m.
fn slope_terrain() -> Terrain {
    let mut t = Terrain::default();
    t.datum.reference_elevation_cm = 10_600.0;
    let plane = PlaneGrade::from_points(
        ElevatedPoint::new(0.0, 0.0, 0.0),
        ElevatedPoint::new(0.0, 4000.0, -600.0),
    )
    .unwrap();
    t.existing.regions.push(region(
        "slope",
        rect(0.0, 0.0, 3000.0, 4000.0),
        GradeSurface::Plane(plane),
    ));
    t
}

fn existing(t: &Terrain) -> std::sync::Arc<Surface> {
    let e = evaluate(t);
    assert!(!e.has_errors(), "{:#?}", e.issues);
    e.existing.unwrap()
}

#[test]
fn exact_slope_samples_contours_sections_and_vertices_agree() {
    let t = slope_terrain();
    let s = existing(&t);
    let mid = s.sample(PlanPoint::new(1500.0, 2000.0)).unwrap();
    assert!((t.datum.absolute_elevation_cm(mid) - 10_300.0).abs() < MM);
    for (x, y) in [
        (10.0, 10.0),
        (2990.0, 3990.0),
        (777.0, 1234.5),
        (3000.0, 4000.0),
    ] {
        let z = s.sample(PlanPoint::new(x, y)).unwrap();
        assert!((z - -0.15 * y).abs() < MM, "{x},{y}: {z}");
    }
    let slope = s.slope(PlanPoint::new(1500.0, 2000.0)).unwrap();
    assert!((slope.grade - 0.15).abs() < 1e-9);
    assert!(
        (slope.downhill - std::f64::consts::FRAC_PI_2).abs() < 1e-9,
        "downhill toward +y"
    );
    assert_eq!(
        format_grade(Some(slope.grade), SlopeUnit::Percent),
        "15.0 %"
    );
    // 1 m contours are straight lines at y = 100/0.15 * k.
    let contours = s.contours(100.0);
    for level in [-100.0, -200.0, -300.0, -400.0, -500.0] {
        assert_eq!(
            contours.iter().filter(|c| c.elevation == level).count(),
            1,
            "{level}"
        );
    }
    for c in &contours {
        let y = -c.elevation / 0.15;
        assert!(c.points.iter().all(|p| (p.y - y).abs() < 1e-6), "{c:?}");
    }
    // A section along the slope reproduces the plane.
    let runs = s.section(
        PlanPoint::new(1500.0, -500.0),
        PlanPoint::new(1500.0, 4500.0),
    );
    assert_eq!(runs.len(), 1);
    let run = &runs[0].points;
    assert!((run[0][0] - 500.0).abs() < 1e-6 && (run[0][1] - 0.0).abs() < MM);
    let last = run.last().unwrap();
    assert!((last[0] - 4500.0).abs() < 1e-6 && (last[1] - -600.0).abs() < MM);
    // 3D vertices lie on the same surface.
    for v in &s.mesh().vertices {
        assert!((v.z - -0.15 * v.y).abs() < MM);
    }
    // Outside coverage there is no data, never zero.
    assert_eq!(s.sample(PlanPoint::new(-10.0, 100.0)), None);
}

#[test]
fn natural_contours_and_breaklines_are_honoured_and_display_settings_change_nothing() {
    let mut t = Terrain::default();
    for (i, elevation) in [0.0, -100.0, -200.0].into_iter().enumerate() {
        let y = 1000.0 * (i as f64 + 1.0);
        t.existing.contours.push(Contour {
            id: format!("c{i}").into(),
            elevation,
            path: PlanPath {
                points: vec![
                    PlanPoint::new(0.0, y),
                    PlanPoint::new(1000.0, y + 300.0),
                    PlanPoint::new(2000.0, y),
                    PlanPoint::new(3000.0, y + 200.0),
                ],
                closed: false,
                smooth: true,
            },
            enabled: true,
            source: None,
        });
    }
    // Ridge breakline between the first two contours (which pass x = 1500
    // near y = 1156 and y = 2156).
    t.existing.breaklines.push(Breakline {
        id: "ridge".into(),
        points: vec![
            ElevatedPoint::new(1500.0, 1250.0, -10.0),
            ElevatedPoint::new(1500.0, 2050.0, -90.0),
        ],
        enabled: true,
        source: None,
    });
    let e = evaluate(&t);
    assert!(!e.has_errors(), "{:#?}", e.issues);
    let s = e.existing.unwrap();
    // Control points of each curved contour sample at the contour elevation.
    for c in &t.existing.contours {
        for p in &c.path.points {
            if let Some(z) = s.sample(*p) {
                assert!((z - c.elevation).abs() < MM, "{p:?} {z} vs {}", c.elevation);
            }
        }
    }
    // Every vertex of the ridge carries its exact elevation, and the ridge
    // is linear between them because it constrains triangulation.
    assert!((s.sample(PlanPoint::new(1500.0, 1250.0)).unwrap() - -10.0).abs() < MM);
    assert!((s.sample(PlanPoint::new(1500.0, 1650.0)).unwrap() - -50.0).abs() < MM);
    let mut shaded = t.clone();
    shaded.display.smooth_shading = !shaded.display.smooth_shading;
    shaded.display.contour_interval_cm = 25.0;
    shaded.display.show_existing_contours = false;
    let s2 = evaluate(&shaded).existing.unwrap();
    assert_eq!(
        s.mesh(),
        s2.mesh(),
        "display settings must not change ground"
    );
}

#[test]
fn conflicting_survey_points_and_crossing_contours_are_located() {
    let mut t = Terrain::default();
    for (i, (x, y, z)) in [
        (0.0, 0.0, 0.0),
        (1000.0, 0.0, 0.0),
        (0.0, 1000.0, 0.0),
        (500.0, 500.0, 10.0),
        (500.0, 500.0, 40.0),
    ]
    .into_iter()
    .enumerate()
    {
        t.existing.points.push(SurveyPoint {
            id: format!("p{i}").into(),
            position: ElevatedPoint::new(x, y, z),
            code: String::new(),
            enabled: true,
            source: None,
        });
    }
    let e = evaluate(&t);
    let conflict = e
        .issues
        .iter()
        .find(|i| i.code == IssueCode::ConflictingElevation)
        .expect("conflict reported");
    assert!(conflict.is_error());
    assert_eq!(
        conflict.objects,
        vec![ObjectId::from("p3"), ObjectId::from("p4")]
    );
    assert_eq!(conflict.location, Some(PlanPoint::new(500.0, 500.0)));
    assert!(
        e.existing.is_none(),
        "conflicts are never averaged into a surface"
    );

    let mut crossed = Terrain::default();
    for (id, elevation, a, b) in [
        (
            "c1",
            0.0,
            PlanPoint::new(0.0, 0.0),
            PlanPoint::new(1000.0, 1000.0),
        ),
        (
            "c2",
            -100.0,
            PlanPoint::new(0.0, 1000.0),
            PlanPoint::new(1000.0, 0.0),
        ),
    ] {
        crossed.existing.contours.push(Contour {
            id: id.into(),
            elevation,
            path: PlanPath::polyline(vec![a, b]),
            enabled: true,
            source: None,
        });
    }
    let e = evaluate(&crossed);
    let crossing = e
        .issues
        .iter()
        .find(|i| i.code == IssueCode::CrossingConstraints)
        .unwrap();
    let at = crossing.location.unwrap();
    assert!((at.x - 500.0).abs() < 1e-6 && (at.y - 500.0).abs() < 1e-6);

    // An explicit step keeps two elevations apart instead of conflicting.
    let mut stepped = slope_terrain();
    stepped.existing.regions[0].surface = GradeSurface::Flat { elevation: 0.0 };
    stepped.existing.regions[0].boundary = rect(0.0, 0.0, 3000.0, 1999.0);
    stepped.existing.regions.push(region(
        "low",
        rect(0.0, 2001.0, 3000.0, 4000.0),
        GradeSurface::Flat { elevation: -300.0 },
    ));
    stepped.existing.steps.push(SourceStep {
        id: "step".into(),
        step: TerrainStep {
            path: PlanPath::polyline(vec![
                PlanPoint::new(0.0, 2000.0),
                PlanPoint::new(3000.0, 2000.0),
            ]),
            high_side: Side::Left,
            high: Profile::constant(0.0),
            low: Profile::constant(-300.0),
            width: 2.0,
        },
        enabled: true,
    });
    let s = existing(&stepped);
    assert!((s.sample(PlanPoint::new(1500.0, 1998.0)).unwrap() - 0.0).abs() < MM);
    assert!((s.sample(PlanPoint::new(1500.0, 2002.0)).unwrap() - -300.0).abs() < MM);
    assert_eq!(
        s.sample(PlanPoint::new(1500.0, 2000.0)),
        None,
        "inside the step strip there is no ground"
    );
}

fn natural_existing() -> Terrain {
    // A gently curved surface sampled on a grid: z = -0.1 y + 20 sin(x/700).
    let mut t = Terrain::default();
    let mut n = 0;
    for j in 0..=20 {
        for i in 0..=15 {
            let (x, y) = (i as f64 * 200.0, j as f64 * 200.0);
            n += 1;
            t.existing.points.push(SurveyPoint {
                id: format!("p{n}").into(),
                position: ElevatedPoint::new(x, y, -0.1 * y + 20.0 * (x / 700.0).sin()),
                code: String::new(),
                enabled: true,
                source: None,
            });
        }
    }
    t
}

fn control(id: &str, kind: GradingKind) -> GradingControl {
    GradingControl {
        id: id.into(),
        name: String::new(),
        enabled: true,
        kind,
    }
}

#[test]
fn grade_limit_confines_a_pad_and_disabling_restores_existing() {
    let mut t = natural_existing();
    t.grading.push(control(
        "limit",
        GradingKind::GradeLimit {
            boundary: rect(700.0, 900.0, 2300.0, 2700.0),
        },
    ));
    t.grading.push(control(
        "pad",
        GradingKind::Pad {
            boundary: rect(1100.0, 1300.0, 1900.0, 2300.0),
            surface: GradeSurface::Flat { elevation: -150.0 },
            excavate: false,
        },
    ));
    let e = evaluate(&t);
    assert!(!e.has_errors(), "{:#?}", e.issues);
    let (ex, pr) = (e.existing.unwrap(), e.proposed.unwrap());
    for j in 0..=40 {
        for i in 0..=30 {
            let p = PlanPoint::new(i as f64 * 100.0, j as f64 * 100.0);
            let inside_limit = (700.0..=2300.0).contains(&p.x) && (900.0..=2700.0).contains(&p.y);
            if !inside_limit {
                assert!(
                    (ex.sample(p).unwrap() - pr.sample(p).unwrap()).abs() < 1e-6,
                    "{p:?}"
                );
            }
        }
    }
    // Along the limit boundary the surfaces agree, inside the pad it is exact.
    for k in 0..=16 {
        let p = PlanPoint::new(700.0 + k as f64 * 100.0, 900.0);
        assert!((ex.sample(p).unwrap() - pr.sample(p).unwrap()).abs() < MM);
    }
    assert!((pr.sample(PlanPoint::new(1500.0, 1800.0)).unwrap() - -150.0).abs() < MM);
    assert!((pr.sample(PlanPoint::new(1100.0, 1300.0)).unwrap() - -150.0).abs() < MM);

    // Overlapping pads at different elevations are rejected whatever their order.
    let mut overlap = t.clone();
    overlap.grading.push(control(
        "pad-b",
        GradingKind::Pad {
            boundary: rect(1500.0, 1500.0, 2100.0, 2500.0),
            surface: GradeSurface::Flat { elevation: -100.0 },
            excavate: false,
        },
    ));
    let a = evaluate(&overlap);
    overlap.grading.reverse();
    let b = evaluate(&overlap);
    assert!(a.proposed.is_none() && b.proposed.is_none());
    assert_eq!(a.issues, b.issues);
    assert!(
        a.issues
            .iter()
            .any(|i| i.objects.contains(&"pad".into()) && i.objects.contains(&"pad-b".into()))
    );

    let mut disabled = t.clone();
    disabled.grading[1].enabled = false;
    let e = evaluate(&disabled);
    assert_eq!(e.proposed.unwrap().mesh(), e.existing.unwrap().mesh());

    // A pad outside every grade limit is explained, not silently applied.
    let mut no_limit = t.clone();
    no_limit.grading.remove(0);
    let e = evaluate(&no_limit);
    assert!(
        e.issues
            .iter()
            .any(|i| i.code == IssueCode::OutsideGradeLimit)
    );
}

#[test]
fn retaining_wall_preserves_a_three_metre_step_without_bridging_triangles() {
    let mut t = Terrain::default();
    t.existing.regions.push(region(
        "flat",
        rect(0.0, 0.0, 3000.0, 4000.0),
        GradeSurface::Flat { elevation: -150.0 },
    ));
    t.grading.push(control(
        "limit",
        GradingKind::GradeLimit {
            boundary: rect(200.0, 200.0, 2800.0, 3800.0),
        },
    ));
    t.grading.push(control(
        "upper",
        GradingKind::Pad {
            boundary: rect(500.0, 500.0, 2500.0, 1960.0),
            surface: GradeSurface::Flat { elevation: 0.0 },
            excavate: false,
        },
    ));
    t.grading.push(control(
        "lower",
        GradingKind::Pad {
            boundary: rect(500.0, 2040.0, 2500.0, 3500.0),
            surface: GradeSurface::Flat { elevation: -300.0 },
            excavate: false,
        },
    ));
    // Curved wall with variable top along y = 2000.
    t.grading.push(control(
        "wall",
        GradingKind::RetainingWall(RetainingWall {
            path: PlanPath {
                points: vec![
                    PlanPoint::new(600.0, 2000.0),
                    PlanPoint::new(1500.0, 2010.0),
                    PlanPoint::new(2400.0, 2000.0),
                ],
                closed: false,
                smooth: true,
            },
            thickness: 30.0,
            retained_side: Side::Left,
            top: Profile::linear(20.0, 50.0, 1800.0),
            base: Profile::constant(-340.0),
            high_ground: Profile::constant(0.0),
            low_ground: Profile::constant(-300.0),
            color: None,
            cap: Some(WallCap {
                width: 40.0,
                height: 5.0,
            }),
        }),
    ));
    let e = evaluate(&t);
    assert!(!e.has_errors(), "{:#?}", e.issues);
    let pr = e.proposed.unwrap();
    let high = pr.sample(PlanPoint::new(1500.0, 1970.0)).unwrap();
    let low = pr.sample(PlanPoint::new(1500.0, 2050.0)).unwrap();
    assert!(
        (high - 0.0).abs() < MM && (low - -300.0).abs() < MM,
        "{high} {low}"
    );
    assert_eq!(
        pr.sample(PlanPoint::new(1500.0, 2008.0)),
        None,
        "the wall body has no ground"
    );
    // No triangle spans the wall: none has vertices on both sides of it.
    let wall = &e.retaining_walls[0];
    for i in 0..pr.mesh().triangles.len() {
        let tri = pr.mesh().triangle(i);
        let crosses = tri
            .iter()
            .any(|v| v.z > -1.0 && v.y > 1990.0 && v.y < 2030.0)
            && tri
                .iter()
                .any(|v| v.z < -299.0 && v.y > 1990.0 && v.y < 2030.0);
        assert!(
            !crosses,
            "triangle bridges the retaining condition: {tri:?}"
        );
    }
    let section = pr.section(
        PlanPoint::new(1500.0, 1800.0),
        PlanPoint::new(1500.0, 2200.0),
    );
    assert_eq!(
        section.len(),
        2,
        "ground is interrupted by the wall: {section:?}"
    );
    assert!((section[0].points.last().unwrap()[1] - 0.0).abs() < MM);
    assert!((section[1].points[0][1] - -300.0).abs() < MM);
    let heights = wall.retained_heights();
    assert!(heights.iter().all(|h| (h - 300.0).abs() < MM));
    assert!((wall.top[0] - 20.0).abs() < MM && (wall.top.last().unwrap() - 50.0).abs() < 1.0);
    assert!(!wall.body.is_empty());

    // Disabling the wall removes its ground constraint and body together.
    let mut disabled = t.clone();
    disabled.grading.last_mut().unwrap().enabled = false;
    let e = evaluate(&disabled);
    assert!(e.retaining_walls.is_empty());
    let pr = e.proposed.unwrap();
    assert!(pr.sample(PlanPoint::new(1500.0, 2008.0)).is_some());
}

#[test]
fn driveway_reports_grades_and_rejects_zero_length() {
    let path = GradePath {
        centerline: PlanPath::polyline(vec![PlanPoint::new(0.0, 0.0), PlanPoint::new(2000.0, 0.0)]),
        profile: Profile::linear(0.0, -300.0, 2000.0),
        width: 400.0,
        crossfall: 0.02,
        color: None,
    };
    let g = sh3d_terrain::PathGeometry::new("drive".into(), &path, 2.0).unwrap();
    assert!((g.average_grade().unwrap() - -0.15).abs() < 1e-12);
    assert!((g.left_z[0] - 4.0).abs() < 1e-9 && (g.right_z[0] - -4.0).abs() < 1e-9);
    // Curving the plan path with the same station/elevation controls keeps
    // the profile defined on horizontal station distance.
    let curved = GradePath {
        centerline: PlanPath {
            points: vec![
                PlanPoint::new(0.0, 0.0),
                PlanPoint::new(800.0, 500.0),
                PlanPoint::new(1500.0, 300.0),
            ],
            closed: false,
            smooth: true,
        },
        ..path.clone()
    };
    let gc = sh3d_terrain::PathGeometry::new("drive".into(), &curved, 1.0).unwrap();
    for (s, z) in gc.strip.stations.iter().zip(&gc.center_z) {
        let expected = -0.15 * s.min(2000.0);
        assert!((z - expected).abs() < MM);
    }
    let zero = GradePath {
        centerline: PlanPath::polyline(vec![PlanPoint::new(5.0, 5.0), PlanPoint::new(5.0, 5.0)]),
        ..path
    };
    assert!(sh3d_terrain::PathGeometry::new("z".into(), &zero, 2.0).is_none());
    assert_eq!(
        grade_between(
            ElevatedPoint::new(0.0, 0.0, 0.0),
            ElevatedPoint::new(0.0, 0.0, 1.0)
        )
        .grade,
        None
    );
}

fn plane_surface(anchor_z: f64, grade_along_x: f64) -> std::sync::Arc<Surface> {
    let mut t = Terrain::default();
    let surface = if grade_along_x == 0.0 {
        GradeSurface::Flat {
            elevation: anchor_z,
        }
    } else {
        GradeSurface::Plane(
            PlaneGrade::from_points(
                ElevatedPoint::new(0.0, 0.0, anchor_z),
                ElevatedPoint::new(1000.0, 0.0, anchor_z + grade_along_x * 1000.0),
            )
            .unwrap(),
        )
    };
    t.existing
        .regions
        .push(region("r", rect(-500.0, -500.0, 1500.0, 1500.0), surface));
    existing(&t)
}

#[test]
fn known_cut_and_fill_volumes() {
    let domain = vec![rect(0.0, 0.0, 1000.0, 1000.0)];
    let zero = plane_surface(0.0, 0.0);
    let raised = plane_surface(100.0, 0.0);
    let v = cut_fill(&zero, &raised, &domain);
    assert!(
        (v.fill_m3 - 100.0).abs() < 0.1 && v.cut_m3.abs() < 1e-9,
        "{v:?}"
    );
    let v = cut_fill(&raised, &zero, &domain);
    assert!((v.cut_m3 - 100.0).abs() < 0.1 && v.fill_m3.abs() < 1e-9);
    // Proposed 0.2x - 1 (metres) over x = 0..10 m.
    let tilted = plane_surface(-100.0, 0.2);
    let v = cut_fill(&zero, &tilted, &domain);
    assert!(
        (v.cut_m3 - 25.0).abs() < 0.025 && (v.fill_m3 - 25.0).abs() < 0.025,
        "{v:?}"
    );
    assert!(v.net_m3().abs() < 0.05 && (v.total_movement_m3() - 50.0).abs() < 0.05);
    assert!((v.compared_area_m2 - 100.0).abs() < 1e-6 && v.excluded_area_m2 < 1e-6);
}

#[test]
fn ten_thousand_point_survey_with_twenty_controls_evaluates_quickly() {
    let mut t = Terrain::default();
    let mut n = 0;
    for j in 0..100 {
        for i in 0..100 {
            n += 1;
            // Deterministic jitter keeps the TIN non-degenerate.
            let jitter = ((n * 7919) % 97) as f64 / 97.0 * 10.0;
            let (x, y) = (i as f64 * 50.0 + jitter, j as f64 * 50.0 + jitter * 0.5);
            t.existing.points.push(SurveyPoint {
                id: format!("p{n}").into(),
                position: ElevatedPoint::new(x, y, -0.08 * y + 30.0 * (x / 900.0).sin()),
                code: String::new(),
                enabled: true,
                source: None,
            });
        }
    }
    t.grading.push(control(
        "limit",
        GradingKind::GradeLimit {
            boundary: rect(300.0, 300.0, 4600.0, 4600.0),
        },
    ));
    for k in 0..19 {
        let (x, y) = (
            400.0 + (k % 5) as f64 * 850.0,
            400.0 + (k / 5) as f64 * 1000.0,
        );
        t.grading.push(control(
            &format!("pad{k:02}"),
            GradingKind::Pad {
                boundary: rect(x, y, x + 500.0, y + 600.0),
                surface: GradeSurface::Flat {
                    elevation: -0.08 * y,
                },
                excavate: false,
            },
        ));
    }
    let start = std::time::Instant::now();
    let e = evaluate(&t);
    let elapsed = start.elapsed();
    assert!(!e.has_errors(), "{:#?}", e.issues);
    let (ex, pr) = (e.existing.unwrap(), e.proposed.unwrap());
    let contours = pr.contours(100.0);
    let total = start.elapsed();
    eprintln!(
        "terrain perf: 10000 points, 20 controls, existing {} tris, proposed {} tris, evaluate {:?}, +contours {:?} ({} lines)",
        ex.triangle_count(),
        pr.triangle_count(),
        elapsed,
        total,
        contours.len()
    );
    assert!(total.as_secs_f64() < 20.0, "evaluation took {total:?}");
    // Superseded requests are abandoned.
    assert!(sh3d_terrain::evaluate_cancellable(&t, &|| true).is_none());
    // The memoized hash is stable for an unchanged terrain and follows edits;
    // display-only changes don't change it.
    let hash = sh3d_terrain::source_hash(&t);
    let start = std::time::Instant::now();
    for _ in 0..100 {
        assert_eq!(sh3d_terrain::source_hash(&t), hash);
    }
    eprintln!(
        "terrain perf: 100 memoized source_hash calls {:?}",
        start.elapsed()
    );
    let mut display_only = t.clone();
    display_only.display.show_grade_arrows = !display_only.display.show_grade_arrows;
    assert_eq!(sh3d_terrain::source_hash(&display_only), hash);
    let mut moved = t.clone();
    moved.existing.points[0].position.z += 1.0;
    assert_ne!(sh3d_terrain::source_hash(&moved), hash);
    // A cancelled cached evaluation caches nothing.
    assert!(sh3d_terrain::evaluate_cached_cancellable(&moved, &|| true).is_none());
    assert!(sh3d_terrain::cached_evaluation(&moved).is_none());
}

#[test]
fn two_sketched_points_extrude_a_straight_slope_across_the_site_extent() {
    let mut t = Terrain::default();
    t.existing.extent = Some(rect(-1000.0, -1000.0, 3000.0, 2000.0));
    let a = t.existing.sketch.add_point(PlanPoint::new(0.0, 0.0), 0.0);
    let _b = t
        .existing
        .sketch
        .add_point(PlanPoint::new(1000.0, 0.0), 100.0);
    assert_eq!(t.existing.sketch.reference, Some(a));
    let s = existing(&t);
    // 10 percent grade along x, level across y, level beyond both points.
    for (x, y) in [
        (0.0, 0.0),
        (500.0, 700.0),
        (1000.0, -900.0),
        (-900.0, 300.0),
        (2900.0, 1900.0),
    ] {
        let z = s
            .sample(PlanPoint::new(x, y))
            .unwrap_or_else(|| panic!("no ground at {x},{y}"));
        assert!((z - (0.1 * x).clamp(0.0, 100.0)).abs() < MM, "{x},{y}: {z}");
    }
    // Clipped to the extent.
    assert_eq!(s.sample(PlanPoint::new(-1100.0, 0.0)), None);
    assert_eq!(s.sample(PlanPoint::new(3100.0, 0.0)), None);
    let slope = s.slope(PlanPoint::new(500.0, 500.0)).unwrap();
    assert!((slope.grade - 0.1).abs() < 1e-6);
}

#[test]
fn a_bend_curves_the_sketched_profile_without_moving_its_ends() {
    let mut t = Terrain::default();
    t.existing.extent = Some(rect(-500.0, -500.0, 1500.0, 500.0));
    t.existing.sketch.add_point(PlanPoint::new(0.0, 0.0), 0.0);
    t.existing
        .sketch
        .add_point(PlanPoint::new(1000.0, 0.0), 100.0);
    let straight = existing(&t);
    let link = t.existing.sketch.links[0].id.clone();
    t.existing.sketch.link_mut(&link).unwrap().bend = Some(SketchBend {
        station: 0.3,
        elevation: 80.0,
    });
    let bent = existing(&t);
    for s in [&straight, &bent] {
        assert!((s.sample(PlanPoint::new(0.0, 0.0)).unwrap() - 0.0).abs() < MM);
        assert!((s.sample(PlanPoint::new(1000.0, 0.0)).unwrap() - 100.0).abs() < MM);
    }
    assert!((straight.sample(PlanPoint::new(300.0, 0.0)).unwrap() - 30.0).abs() < MM);
    assert!((bent.sample(PlanPoint::new(300.0, 0.0)).unwrap() - 80.0).abs() < MM);
    // Level across the slope at the bend too.
    assert!((bent.sample(PlanPoint::new(300.0, 400.0)).unwrap() - 80.0).abs() < MM);
    // The evaluation hash follows the bend.
    assert_ne!(sh3d_terrain::source_hash(&t), {
        t.existing.sketch.link_mut(&link).unwrap().bend = None;
        sh3d_terrain::source_hash(&t)
    });
}

#[test]
fn three_sketched_points_fit_a_plane_and_a_lone_point_is_level_ground() {
    let mut t = Terrain::default();
    t.existing.extent = Some(rect(0.0, 0.0, 3000.0, 4000.0));
    t.existing
        .sketch
        .add_point(PlanPoint::new(500.0, 500.0), 0.0);
    t.existing
        .sketch
        .add_point(PlanPoint::new(2500.0, 500.0), 200.0);
    t.existing
        .sketch
        .add_point(PlanPoint::new(500.0, 3500.0), -300.0);
    let s = existing(&t);
    // z = 0.1 * (x - 500) - 0.1 * (y - 500)
    for (x, y) in [
        (10.0, 10.0),
        (1500.0, 2000.0),
        (2990.0, 3990.0),
        (2990.0, 10.0),
    ] {
        let z = s
            .sample(PlanPoint::new(x, y))
            .unwrap_or_else(|| panic!("no ground at {x},{y}"));
        let expected = (0.1 * (x - 500.0) - 0.1 * (y - 500.0)).clamp(-300.0, 200.0);
        assert!((z - expected).abs() < MM, "{x},{y}: {z} vs {expected}");
    }
    let mut lone = Terrain::default();
    lone.existing
        .sketch
        .add_point(PlanPoint::new(100.0, 100.0), 0.0);
    let s = existing(&lone);
    assert!((s.sample(PlanPoint::new(100.0, 100.0)).unwrap()).abs() < MM);
    assert!((s.sample(PlanPoint::new(400.0, -200.0)).unwrap()).abs() < MM);
}

#[test]
fn sketched_points_join_imported_survey_data_without_extension() {
    let mut t = slope_terrain();
    // A sketched point inside the surveyed plane must agree with it. The first
    // sketch point is the zero reference, so sketch two and sit on the plane.
    t.existing
        .sketch
        .add_point(PlanPoint::new(1500.0, 0.0), 0.0);
    t.existing
        .sketch
        .add_point(PlanPoint::new(1500.0, 2000.0), -300.0);
    let s = existing(&t);
    assert!((s.sample(PlanPoint::new(1500.0, 2000.0)).unwrap() - -300.0).abs() < MM);
    assert!(!t.existing.is_sketch_only());
    // A sketched point conflicting with the exact grade is reported, not averaged.
    t.existing.sketch.points[1].elevation = 0.0;
    let e = evaluate(&t);
    assert!(e.has_errors());
    assert!(
        e.issues
            .iter()
            .any(|i| i.code == IssueCode::IncompatibleConstraints),
        "{:#?}",
        e.issues
    );
}

#[test]
fn nearly_aligned_sketch_points_do_not_explode_sideways_across_the_site() {
    // Reproduced in Elevation Points: an 8 cm lateral mouse-placement offset
    // after drawing a 3 m fall must not turn an 11 m site into a vertical wall.
    let mut t = Terrain::default();
    t.existing.extent = Some(rect(0.0, 0.0, 1100.0, 2850.0));
    for (x, y, z) in [
        (452.0, 948.0, 0.0),
        (452.0, 1511.0, -300.0),
        (460.0, 1613.0, -300.0),
    ] {
        t.existing.sketch.add_point(PlanPoint::new(x, y), z);
    }
    let surface = existing(&t);
    let (min, max) =
        surface
            .mesh()
            .vertices
            .iter()
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), p| {
                assert!(p.z.is_finite());
                (lo.min(p.z), hi.max(p.z))
            });
    assert!(
        min >= -300.0 - MM && max <= MM,
        "authored heights -300..0 cm became {min}..{max} cm"
    );
    let left = surface.sample(PlanPoint::new(10.0, 1200.0)).unwrap();
    let right = surface.sample(PlanPoint::new(1090.0, 1200.0)).unwrap();
    assert!(
        (left - right).abs() < 20.0,
        "slope turned sideways: left {left}, right {right}"
    );
    for p in &t.existing.sketch.points {
        let actual = surface.sample(p.position).unwrap();
        assert!(
            (actual - p.elevation).abs() < MM,
            "authored point moved: {actual} vs {}",
            p.elevation
        );
    }
}

#[test]
fn two_sketch_points_stop_at_their_end_heights_instead_of_extrapolating_forever() {
    let mut t = Terrain::default();
    t.existing.extent = Some(rect(-10000.0, -10000.0, 10000.0, 10000.0));
    t.existing.sketch.add_point(PlanPoint::new(0.0, 0.0), 0.0);
    t.existing
        .sketch
        .add_point(PlanPoint::new(100.0, 0.0), -300.0);
    let surface = existing(&t);
    for p in &surface.mesh().vertices {
        assert!(
            p.z.is_finite() && p.z >= -300.0 - MM && p.z <= MM,
            "unbounded terrain {p:?}"
        );
    }
    assert!((surface.sample(PlanPoint::new(-9000.0, 3000.0)).unwrap()).abs() < MM);
    assert!((surface.sample(PlanPoint::new(9000.0, 3000.0)).unwrap() + 300.0).abs() < MM);
}

#[test]
fn a_point_added_beside_an_existing_sketch_link_still_updates_the_ground() {
    let mut t = Terrain::default();
    t.existing.extent = Some(rect(0.0, 0.0, 1100.0, 2850.0));
    for (x, y, z) in [
        (452.0, 948.0, 0.0),
        (452.0, 1511.0, -150.0),
        (460.0, 1613.0, -300.0),
        (500.0, 1576.0, -200.0),
    ] {
        t.existing.sketch.add_point(PlanPoint::new(x, y), z);
    }
    let s = existing(&t);
    for p in &t.existing.sketch.points {
        assert!((s.sample(p.position).unwrap() - p.elevation).abs() < MM);
    }
}

#[test]
fn sketch_extension_stays_finite_through_rotation_and_multiple_nonplanar_points() {
    for angle in [0.0_f64, 0.4, 1.2, 2.0, 3.7, 5.8] {
        for width in [0.5, 8.0, 40.0, 300.0] {
            let mut t = Terrain::default();
            t.existing.extent = Some(rect(-3000.0, -3000.0, 3000.0, 3000.0));
            for (run, across, z) in [
                (0.0, 0.0, 0.0),
                (563.0, 0.0, -150.0),
                (665.0, width, -300.0),
                (630.0, width + 40.0, -200.0),
            ] {
                t.existing.sketch.add_point(
                    PlanPoint::new(
                        angle.cos() * run - angle.sin() * across,
                        angle.sin() * run + angle.cos() * across,
                    ),
                    z,
                );
            }
            t.existing.sketch.links[0].bend = Some(SketchBend {
                station: 0.37,
                elevation: 50.0,
            });
            let s = existing(&t);
            for p in &s.mesh().vertices {
                assert!(p.z.is_finite() && p.z >= -300.0 - MM && p.z <= 50.0 + MM);
            }
            for p in &t.existing.sketch.points {
                assert!((s.sample(p.position).unwrap() - p.elevation).abs() < MM);
            }
        }
    }
}
