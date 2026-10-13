use std::collections::HashSet;

use sh3d_core::terrain::{
    ElevatedPoint, GradeSurface, GradingControl, GradingKind, MAX_SURVEY_SOURCE_BYTES, PlanPath,
    PlanPoint, Profile, SurveyDatum, SurveyImportRecord, SurveyPoint, Terrain, TerrainDisplay,
    TerrainSource,
};
use sh3d_core::terrain_placement::{PROPERTY_KEY, TerrainPlacement, TerrainPlacementMode};
use sh3d_core::{Home, HomePieceOfFurniture, ObjectId, PropertyValue};
use sh3d_undo::{ContextEdit, ContextUndoHistory};

pub struct TerrainController;

impl TerrainController {
    /// Place the selected architecture and furniture. Furniture keeps its
    /// ordinary elevation in sync, including negative heights below zero.
    pub fn place_selected_objects(
        home: &mut Home,
        history: &mut ContextUndoHistory<Home>,
        placement: TerrainPlacement,
    ) -> Result<usize, String> {
        if !placement.offset_cm.is_finite() {
            return Err("Enter a finite height offset.".to_owned());
        }
        let selected = home.selected_item_ids().to_vec();
        let furniture = selected_furniture_roots(&home.furniture, &selected);
        let surface =
            if placement.mode == TerrainPlacementMode::FollowTerrain && !furniture.is_empty() {
                Some(
                    placement_surface(home)
                        .ok_or("Create a valid terrain surface before placing furniture on it.")?,
                )
            } else {
                None
            };
        let furniture_targets = furniture
            .iter()
            .map(|piece| {
                let elevation = if let Some(surface) = &surface {
                    surface
                        .sample(PlanPoint::new(f64::from(piece.x), f64::from(piece.y)))
                        .ok_or_else(|| {
                            format!(
                                "No terrain beneath {}. Move it onto the terrain first.",
                                piece.name
                            )
                        })? as f32
                        - home
                            .levels
                            .iter()
                            .find(|l| Some(&l.id) == piece.level_id.as_ref())
                            .map_or(0.0, |l| l.elevation)
                        + placement.offset_cm
                } else {
                    placement.offset_cm
                };
                Ok((piece.id.clone(), elevation))
            })
            .collect::<Result<Vec<_>, String>>()?;
        let mut changes = Vec::new();
        for properties in home
            .walls
            .iter_mut()
            .filter(|wall| selected.contains(&wall.id))
            .map(|wall| (&wall.id, &mut wall.properties))
            .chain(
                home.rooms
                    .iter_mut()
                    .filter(|room| selected.contains(&room.id))
                    .map(|room| (&room.id, &mut room.properties)),
            )
        {
            let (id, properties) = properties;
            let before = properties.get(PROPERTY_KEY).cloned();
            placement.write(properties);
            let after = properties.get(PROPERTY_KEY).cloned();
            if before != after {
                changes.push((id.clone(), before, after));
            }
        }
        let mut count = changes.len();
        let mut furniture_elevations = Vec::new();
        for (id, elevation) in furniture_targets {
            let piece = sh3d_core::finishes::furniture_mut(&mut home.furniture, &id)
                .expect("selected furniture exists");
            let before = piece.properties.get(PROPERTY_KEY).cloned();
            placement.write(&mut piece.properties);
            let after = piece.properties.get(PROPERTY_KEY).cloned();
            let first = furniture_elevations.len();
            shift_furniture(
                piece,
                elevation - piece.elevation,
                &mut furniture_elevations,
            );
            if before != after || furniture_elevations.len() > first {
                count += 1;
                changes.push((id, before, after));
            }
        }
        if count > 0 {
            home.modified = true;
            history.post_edit(TerrainPlacementEdit {
                changes,
                furniture_elevations,
            });
        }
        Ok(count)
    }

    /// Recompute attached furniture's actual model elevation after terrain or
    /// plan changes. Groups remain rigid and retain child height differences.
    pub fn synchronize_terrain_furniture(home: &mut Home) -> bool {
        fn attached(pieces: &[HomePieceOfFurniture]) -> bool {
            pieces.iter().any(|piece| {
                TerrainPlacement::read(&piece.properties).mode
                    == TerrainPlacementMode::FollowTerrain
                    || attached(&piece.children)
            })
        }
        if !attached(&home.furniture) {
            return false;
        }
        let Some(surface) = placement_surface(home) else {
            return false;
        };
        fn sync(
            pieces: &mut [HomePieceOfFurniture],
            levels: &[sh3d_core::Level],
            surface: &sh3d_terrain::Surface,
        ) -> bool {
            let mut changed = false;
            for piece in pieces {
                let placement = TerrainPlacement::read(&piece.properties);
                if placement.mode == TerrainPlacementMode::FollowTerrain
                    && let Some(height) =
                        surface.sample(PlanPoint::new(f64::from(piece.x), f64::from(piece.y)))
                {
                    let level = levels
                        .iter()
                        .find(|l| Some(&l.id) == piece.level_id.as_ref())
                        .map_or(0.0, |l| l.elevation);
                    let target = height as f32 - level + placement.offset_cm;
                    if (target - piece.elevation).abs() > 0.0001 {
                        shift_furniture(piece, target - piece.elevation, &mut Vec::new());
                        changed = true;
                    }
                }
                changed |= sync(&mut piece.children, levels, surface);
            }
            changed
        }
        sync(&mut home.furniture, &home.levels, &surface)
    }

    pub fn apply(
        home: &mut Home,
        history: &mut ContextUndoHistory<Home>,
        terrain: Option<Terrain>,
        presentation_key: &str,
    ) -> Result<(), String> {
        if let Some(terrain) = &terrain {
            validate_terrain(terrain)?;
        }
        post_terrain(home, history, terrain, presentation_key);
        Ok(())
    }

    /// Completes a preview gesture that has already changed `home.terrain`.
    ///
    /// Invalid previews are rolled back. A valid gesture records the supplied
    /// drag-start value and current value as one edit.
    pub fn commit_gesture(
        home: &mut Home,
        history: &mut ContextUndoHistory<Home>,
        before: Option<Terrain>,
        presentation_key: &str,
    ) -> Result<(), String> {
        if let Some(terrain) = &home.terrain {
            if let Err(error) = validate_terrain(terrain) {
                home.terrain = before;
                return Err(error);
            }
        }
        let after = home.terrain.clone();
        if before == after {
            return Ok(());
        }
        home.modified = true;
        history.post_edit(TerrainEdit::new(before, after, presentation_key));
        Ok(())
    }

    pub fn cancel_gesture(home: &mut Home, before: Option<Terrain>) {
        home.terrain = before;
    }

    pub fn add_control(
        home: &mut Home,
        history: &mut ContextUndoHistory<Home>,
        control: GradingControl,
    ) -> Result<(), String> {
        let key = format!("Add {}", control_presentation_name(&control.kind));
        let mut terrain = home.terrain.clone().unwrap_or_default();
        terrain.grading.push(control);
        Self::apply(home, history, Some(terrain), &key)
    }

    pub fn update_control(
        home: &mut Home,
        history: &mut ContextUndoHistory<Home>,
        control: GradingControl,
    ) -> Result<(), String> {
        let mut terrain = required_terrain(home)?;
        let existing = terrain
            .grading
            .iter_mut()
            .find(|candidate| candidate.id == control.id)
            .ok_or_else(|| "The grading control no longer exists.".to_owned())?;
        let key = format!("Edit {}", control_presentation_name(&control.kind));
        *existing = control;
        Self::apply(home, history, Some(terrain), &key)
    }

    pub fn remove_control(
        home: &mut Home,
        history: &mut ContextUndoHistory<Home>,
        id: &ObjectId,
    ) -> Result<(), String> {
        let mut terrain = required_terrain(home)?;
        let position = terrain
            .grading
            .iter()
            .position(|control| &control.id == id)
            .ok_or_else(|| "The grading control no longer exists.".to_owned())?;
        let key = format!(
            "Delete {}",
            control_presentation_name(&terrain.grading[position].kind)
        );
        terrain.grading.remove(position);
        Self::apply(home, history, Some(terrain), &key)
    }

    pub fn set_control_enabled(
        home: &mut Home,
        history: &mut ContextUndoHistory<Home>,
        id: &ObjectId,
        enabled: bool,
    ) -> Result<(), String> {
        let mut terrain = required_terrain(home)?;
        let control = terrain
            .grading
            .iter_mut()
            .find(|control| &control.id == id)
            .ok_or_else(|| "The grading control no longer exists.".to_owned())?;
        let key = format!(
            "{} {}",
            if enabled { "Enable" } else { "Disable" },
            control_presentation_name(&control.kind)
        );
        control.enabled = enabled;
        Self::apply(home, history, Some(terrain), &key)
    }

    pub fn translate_controls(
        home: &mut Home,
        history: &mut ContextUndoHistory<Home>,
        ids: &[ObjectId],
        dx: f64,
        dy: f64,
    ) -> Result<(), String> {
        if !dx.is_finite() || !dy.is_finite() {
            return Err("Enter a finite terrain movement.".to_owned());
        }
        if ids.is_empty() || (dx == 0.0 && dy == 0.0) {
            return Ok(());
        }
        let mut terrain = required_terrain(home)?;
        let wanted = ids.iter().cloned().collect::<HashSet<_>>();
        if wanted
            .iter()
            .any(|id| terrain.grading.iter().all(|control| &control.id != id))
        {
            return Err("A grading control no longer exists.".to_owned());
        }
        let labels = terrain
            .grading
            .iter()
            .filter(|control| wanted.contains(&control.id))
            .map(|control| control_presentation_name(&control.kind))
            .collect::<Vec<_>>();
        for control in terrain
            .grading
            .iter_mut()
            .filter(|control| wanted.contains(&control.id))
        {
            translate_control(control, dx, dy);
        }
        let key = if labels.len() == 1 {
            format!("Move {}", labels[0])
        } else {
            "Move Terrain Controls".to_owned()
        };
        Self::apply(home, history, Some(terrain), &key)
    }

    /// Changes only the absolute label associated with model elevation zero.
    pub fn relabel_datum(
        home: &mut Home,
        history: &mut ContextUndoHistory<Home>,
        new_reference_elevation_cm: f64,
    ) -> Result<(), String> {
        if !new_reference_elevation_cm.is_finite() {
            return Err("Enter a finite reference elevation.".to_owned());
        }
        let mut terrain = required_terrain(home)?;
        terrain.datum.reference_elevation_cm = new_reference_elevation_cm;
        Self::apply(home, history, Some(terrain), "Relabel Datum")
    }

    /// Moves authored terrain elevations without moving Levels or furniture.
    pub fn move_terrain_vertically(
        home: &mut Home,
        history: &mut ContextUndoHistory<Home>,
        delta_cm: f64,
    ) -> Result<(), String> {
        if !delta_cm.is_finite() {
            return Err("Enter a finite vertical movement.".to_owned());
        }
        let mut terrain = required_terrain(home)?;
        shift_terrain_elevations(&mut terrain, delta_cm);
        Self::apply(home, history, Some(terrain), "Move Terrain Vertically")
    }

    /// Moves the building reference while preserving every terrain absolute
    /// elevation. Levels and furniture retain their model elevations.
    pub fn set_building_reference_keep_survey(
        home: &mut Home,
        history: &mut ContextUndoHistory<Home>,
        new_reference_elevation_cm: f64,
    ) -> Result<(), String> {
        if !new_reference_elevation_cm.is_finite() {
            return Err("Enter a finite reference elevation.".to_owned());
        }
        let mut terrain = required_terrain(home)?;
        let delta = terrain.datum.reference_elevation_cm - new_reference_elevation_cm;
        terrain.datum.reference_elevation_cm = new_reference_elevation_cm;
        shift_terrain_elevations(&mut terrain, delta);
        Self::apply(home, history, Some(terrain), "Set Building Reference")
    }

    /// Replaces datum names, CRS, benchmark, and horizontal transform metadata.
    ///
    /// Existing points are intentionally not re-transformed. Reference
    /// elevation changes must use one of the explicit reference operations.
    pub fn set_datum_metadata(
        home: &mut Home,
        history: &mut ContextUndoHistory<Home>,
        datum: SurveyDatum,
    ) -> Result<(), String> {
        let mut terrain = required_terrain(home)?;
        if datum.reference_elevation_cm != terrain.datum.reference_elevation_cm {
            return Err(
                "Change the reference elevation with a datum elevation command.".to_owned(),
            );
        }
        terrain.datum = datum;
        Self::apply(home, history, Some(terrain), "Edit Survey Datum")
    }

    pub fn correct_survey_point(
        home: &mut Home,
        history: &mut ContextUndoHistory<Home>,
        id: &ObjectId,
        position: ElevatedPoint,
    ) -> Result<(), String> {
        if !position.is_finite() {
            return Err("Enter finite survey point coordinates and elevation.".to_owned());
        }
        let mut terrain = required_terrain(home)?;
        let point = terrain
            .existing
            .points
            .iter_mut()
            .find(|point| &point.id == id)
            .ok_or_else(|| "The survey point no longer exists.".to_owned())?;
        point.position = position;
        Self::apply(home, history, Some(terrain), "Correct Survey")
    }

    pub fn set_survey_point_enabled(
        home: &mut Home,
        history: &mut ContextUndoHistory<Home>,
        id: &ObjectId,
        enabled: bool,
    ) -> Result<(), String> {
        let mut terrain = required_terrain(home)?;
        let point = terrain
            .existing
            .points
            .iter_mut()
            .find(|point| &point.id == id)
            .ok_or_else(|| "The survey point no longer exists.".to_owned())?;
        point.enabled = enabled;
        Self::apply(home, history, Some(terrain), "Correct Survey")
    }

    pub fn remove_survey_objects(
        home: &mut Home,
        history: &mut ContextUndoHistory<Home>,
        ids: &[ObjectId],
    ) -> Result<(), String> {
        if ids.is_empty() {
            return Ok(());
        }
        let mut terrain = required_terrain(home)?;
        let ids = ids.iter().cloned().collect::<HashSet<_>>();
        let before_count = source_object_count(&terrain.existing);
        terrain
            .existing
            .points
            .retain(|object| !ids.contains(&object.id));
        terrain
            .existing
            .contours
            .retain(|object| !ids.contains(&object.id));
        terrain
            .existing
            .breaklines
            .retain(|object| !ids.contains(&object.id));
        terrain
            .existing
            .regions
            .retain(|object| !ids.contains(&object.id));
        terrain
            .existing
            .steps
            .retain(|object| !ids.contains(&object.id));
        terrain
            .existing
            .reference_lines
            .retain(|object| !ids.contains(&object.id));
        if source_object_count(&terrain.existing) == before_count {
            return Ok(());
        }
        Self::apply(home, history, Some(terrain), "Correct Survey")
    }

    pub fn add_survey_points(
        home: &mut Home,
        history: &mut ContextUndoHistory<Home>,
        points: Vec<SurveyPoint>,
    ) -> Result<(), String> {
        if points.is_empty() {
            return Ok(());
        }
        let mut terrain = home.terrain.clone().unwrap_or_default();
        terrain.existing.points.extend(points);
        Self::apply(home, history, Some(terrain), "Correct Survey")
    }

    pub fn import_survey(
        home: &mut Home,
        history: &mut ContextUndoHistory<Home>,
        mut record: SurveyImportRecord,
        mut source: TerrainSource,
        datum: Option<SurveyDatum>,
    ) -> Result<(), String> {
        if record.content.len() > MAX_SURVEY_SOURCE_BYTES {
            return Err("The survey source is too large to embed in this home.".to_owned());
        }
        let mut terrain = home.terrain.clone().unwrap_or_default();
        let original_record_id = record.id.clone();
        if source_id_is_used(&terrain, &record.id) {
            record.id = terrain.next_object_id("import");
        }
        if record.id != original_record_id {
            remap_source_record(&mut source, &original_record_id, &record.id);
        }
        terrain.imports.push(record);
        append_source(&mut terrain, source);
        if let Some(datum) = datum {
            terrain.datum = datum;
        }
        Self::apply(home, history, Some(terrain), "Import Survey")
    }

    pub fn set_display(
        home: &mut Home,
        history: &mut ContextUndoHistory<Home>,
        display: TerrainDisplay,
    ) -> Result<(), String> {
        let mut terrain = required_terrain(home)?;
        terrain.display = display;
        Self::apply(home, history, Some(terrain), "Edit Terrain Display")
    }

    pub fn set_enabled(
        home: &mut Home,
        history: &mut ContextUndoHistory<Home>,
        enabled: bool,
    ) -> Result<(), String> {
        let mut terrain = required_terrain(home)?;
        terrain.enabled = enabled;
        let key = if enabled {
            "Enable Terrain"
        } else {
            "Disable Terrain"
        };
        Self::apply(home, history, Some(terrain), key)
    }

    pub fn remove_terrain(
        home: &mut Home,
        history: &mut ContextUndoHistory<Home>,
    ) -> Result<(), String> {
        Self::apply(home, history, None, "Remove Terrain")
    }
}

pub fn validate_terrain(terrain: &Terrain) -> Result<(), String> {
    if !terrain.datum.is_valid() {
        return Err("Enter valid finite survey datum values.".to_owned());
    }
    if !(terrain.display.contour_interval_cm.is_finite()
        && terrain.display.contour_interval_cm > 0.0)
    {
        return Err("Enter a positive finite contour interval.".to_owned());
    }
    if !(terrain.display.geometry_tolerance_cm.is_finite()
        && terrain.display.geometry_tolerance_cm > 0.0)
    {
        return Err("Enter a positive finite geometry tolerance.".to_owned());
    }
    if terrain
        .display
        .skirt_base_cm
        .is_some_and(|elevation| !elevation.is_finite())
        || terrain
            .display
            .slope_bands_percent
            .iter()
            .any(|value| !value.is_finite())
    {
        return Err("Enter finite terrain display values.".to_owned());
    }

    validate_source(&terrain.existing)?;
    let mut control_ids = HashSet::new();
    for control in &terrain.grading {
        if !control_ids.insert(control.id.clone()) {
            return Err("Give every grading control a unique identifier.".to_owned());
        }
        validate_control(control)?;
    }
    let mut import_ids = HashSet::new();
    for import in &terrain.imports {
        if !import_ids.insert(import.id.clone()) {
            return Err("Give every survey import a unique identifier.".to_owned());
        }
        if import.content.len() > MAX_SURVEY_SOURCE_BYTES {
            return Err("The survey source is too large to embed in this home.".to_owned());
        }
    }
    if let Some(region) = &terrain.analysis.region {
        validate_polygon(region, "analysis region")?;
    }
    Ok(())
}

fn validate_source(source: &TerrainSource) -> Result<(), String> {
    let mut ids = HashSet::new();
    for point in &source.points {
        unique_source_id(&mut ids, &point.id)?;
        if !point.position.is_finite() {
            return Err("Enter finite survey point coordinates and elevations.".to_owned());
        }
    }
    for contour in &source.contours {
        unique_source_id(&mut ids, &contour.id)?;
        if !contour.elevation.is_finite() || !contour.path.is_finite() {
            return Err("Enter finite survey contour coordinates and elevations.".to_owned());
        }
    }
    for breakline in &source.breaklines {
        unique_source_id(&mut ids, &breakline.id)?;
        if breakline.points.iter().any(|point| !point.is_finite()) {
            return Err("Enter finite survey breakline coordinates and elevations.".to_owned());
        }
    }
    for region in &source.regions {
        unique_source_id(&mut ids, &region.id)?;
        validate_polygon(&region.boundary, "elevation region")?;
        if !region.surface.is_valid() {
            return Err("Enter a valid finite elevation region surface.".to_owned());
        }
    }
    for step in &source.steps {
        unique_source_id(&mut ids, &step.id)?;
        validate_step(&step.step)?;
    }
    for line in &source.reference_lines {
        unique_source_id(&mut ids, &line.id)?;
        if line.points.iter().any(|point| !point.is_finite()) {
            return Err(
                "Enter finite survey reference line coordinates and elevations.".to_owned(),
            );
        }
    }
    for point in &source.sketch.points {
        unique_source_id(&mut ids, &point.id)?;
        if !(point.position.x.is_finite()
            && point.position.y.is_finite()
            && point.elevation.is_finite())
        {
            return Err("Enter finite elevation point coordinates and heights.".to_owned());
        }
    }
    for link in &source.sketch.links {
        unique_source_id(&mut ids, &link.id)?;
        if link.start == link.end
            || source.sketch.point(&link.start).is_none()
            || source.sketch.point(&link.end).is_none()
        {
            return Err(
                "Every elevation link must join two different elevation points.".to_owned(),
            );
        }
        if link.bend.is_some_and(|bend| !bend.is_finite()) {
            return Err("Enter a finite elevation link bend.".to_owned());
        }
    }
    if source
        .sketch
        .reference
        .as_ref()
        .is_some_and(|reference| source.sketch.point(reference).is_none())
    {
        return Err("The elevation reference must be one of the elevation points.".to_owned());
    }
    if let Some(extent) = &source.extent {
        validate_polygon(extent, "terrain extent")?;
    }
    Ok(())
}

fn validate_control(control: &GradingControl) -> Result<(), String> {
    match &control.kind {
        GradingKind::GradeLimit { boundary } => validate_polygon(boundary, "grade limit"),
        GradingKind::Pad {
            boundary, surface, ..
        } => {
            validate_polygon(boundary, "pad")?;
            if !surface.is_valid() {
                return Err("Enter a valid finite pad surface.".to_owned());
            }
            Ok(())
        }
        GradingKind::Contour { elevation, path } => {
            if !elevation.is_finite() || !path.is_finite() {
                return Err("Enter finite proposed contour coordinates and elevation.".to_owned());
            }
            Ok(())
        }
        GradingKind::Path(path) => {
            validate_path(&path.centerline)?;
            validate_profile(&path.profile)?;
            if !path.width.is_finite() || path.width < 0.0 || !path.crossfall.is_finite() {
                return Err(
                    "Enter a non-negative finite path width and finite crossfall.".to_owned(),
                );
            }
            Ok(())
        }
        GradingKind::Step(step) => validate_step(step),
        GradingKind::RetainingWall(wall) => {
            validate_path(&wall.path)?;
            if !wall.thickness.is_finite() || wall.thickness <= 0.0 {
                return Err("Enter a positive finite retaining wall thickness.".to_owned());
            }
            validate_profile(&wall.top)?;
            validate_profile(&wall.base)?;
            validate_profile(&wall.high_ground)?;
            validate_profile(&wall.low_ground)?;
            let mut stations = wall
                .top
                .stations
                .iter()
                .chain(&wall.base.stations)
                .map(|station| station.station)
                .collect::<Vec<_>>();
            stations.sort_by(f64::total_cmp);
            stations.dedup();
            if stations.iter().any(|station| {
                wall.top.elevation_at(*station).expect("validated profile")
                    < wall.base.elevation_at(*station).expect("validated profile")
            }) {
                return Err(
                    "Keep the retaining wall top at or above its base at every station.".to_owned(),
                );
            }
            if wall.cap.is_some_and(|cap| {
                !cap.width.is_finite()
                    || cap.width < 0.0
                    || !cap.height.is_finite()
                    || cap.height < 0.0
            }) {
                return Err("Enter non-negative finite retaining wall cap dimensions.".to_owned());
            }
            Ok(())
        }
    }
}

fn validate_step(step: &sh3d_core::terrain::TerrainStep) -> Result<(), String> {
    validate_path(&step.path)?;
    validate_profile(&step.high)?;
    validate_profile(&step.low)?;
    if !step.width.is_finite() || step.width < 0.0 {
        return Err("Enter a non-negative finite terrain step width.".to_owned());
    }
    Ok(())
}

fn validate_path(path: &PlanPath) -> Result<(), String> {
    if !path.is_finite() {
        return Err("Enter finite terrain path coordinates.".to_owned());
    }
    Ok(())
}

fn validate_profile(profile: &Profile) -> Result<(), String> {
    if !profile.is_valid() {
        return Err("Enter a valid elevation profile with increasing stations.".to_owned());
    }
    Ok(())
}

fn validate_polygon(points: &[PlanPoint], name: &str) -> Result<(), String> {
    if points.len() < 3 {
        return Err(format!("The {name} must contain at least three points."));
    }
    if points.iter().any(|point| !point.is_finite()) {
        return Err(format!("Enter finite coordinates for the {name}."));
    }
    Ok(())
}

fn unique_source_id(ids: &mut HashSet<ObjectId>, id: &ObjectId) -> Result<(), String> {
    if !ids.insert(id.clone()) {
        return Err("Give every survey object a unique identifier.".to_owned());
    }
    Ok(())
}

fn required_terrain(home: &Home) -> Result<Terrain, String> {
    home.terrain
        .clone()
        .ok_or_else(|| "Create terrain before editing it.".to_owned())
}

fn post_terrain(
    home: &mut Home,
    history: &mut ContextUndoHistory<Home>,
    after: Option<Terrain>,
    presentation_key: &str,
) {
    if home.terrain == after {
        return;
    }
    let before = home.terrain.clone();
    home.terrain = after.clone();
    home.modified = true;
    history.post_edit(TerrainEdit::new(before, after, presentation_key));
}

struct TerrainEdit {
    before: Option<Terrain>,
    after: Option<Terrain>,
    presentation_key: String,
}

fn placement_surface(home: &Home) -> Option<std::sync::Arc<sh3d_terrain::Surface>> {
    let terrain = home.active_terrain()?;
    let evaluation = sh3d_terrain::evaluate_cached(terrain);
    match terrain.display.active_target {
        sh3d_core::terrain::TerrainTarget::Existing => evaluation.existing.clone(),
        sh3d_core::terrain::TerrainTarget::Proposed => evaluation
            .proposed
            .clone()
            .or_else(|| evaluation.existing.clone()),
    }
}

fn selected_furniture_roots<'a>(
    pieces: &'a [HomePieceOfFurniture],
    selected: &[ObjectId],
) -> Vec<&'a HomePieceOfFurniture> {
    let mut result = Vec::new();
    for piece in pieces {
        if selected.contains(&piece.id) {
            result.push(piece);
        } else {
            result.extend(selected_furniture_roots(&piece.children, selected));
        }
    }
    result
}

fn shift_furniture(
    piece: &mut HomePieceOfFurniture,
    delta: f32,
    changes: &mut Vec<(ObjectId, f32, f32)>,
) {
    if delta.abs() <= 0.0001 {
        return;
    }
    let before = piece.elevation;
    piece.elevation += delta;
    changes.push((piece.id.clone(), before, piece.elevation));
    for child in &mut piece.children {
        shift_furniture(child, delta, changes);
    }
}

struct TerrainPlacementEdit {
    changes: Vec<(ObjectId, Option<PropertyValue>, Option<PropertyValue>)>,
    furniture_elevations: Vec<(ObjectId, f32, f32)>,
}

impl TerrainPlacementEdit {
    fn apply(&self, home: &mut Home, redo: bool) {
        for (id, before, after) in &self.changes {
            let properties = home
                .walls
                .iter_mut()
                .find(|wall| &wall.id == id)
                .map(|wall| &mut wall.properties)
                .or_else(|| {
                    home.rooms
                        .iter_mut()
                        .find(|room| &room.id == id)
                        .map(|room| &mut room.properties)
                })
                .or_else(|| {
                    sh3d_core::finishes::furniture_mut(&mut home.furniture, id)
                        .map(|piece| &mut piece.properties)
                });
            if let Some(properties) = properties {
                match if redo { after } else { before } {
                    Some(value) => {
                        properties.insert(PROPERTY_KEY.to_owned(), value.clone());
                    }
                    None => {
                        properties.remove(PROPERTY_KEY);
                    }
                }
            }
        }
        for (id, before, after) in &self.furniture_elevations {
            if let Some(piece) = sh3d_core::finishes::furniture_mut(&mut home.furniture, id) {
                piece.elevation = if redo { *after } else { *before };
            }
        }
        home.modified = true;
    }
}

impl ContextEdit<Home> for TerrainPlacementEdit {
    fn undo(&mut self, home: &mut Home) {
        self.apply(home, false);
    }
    fn redo(&mut self, home: &mut Home) {
        self.apply(home, true);
    }
    fn presentation_key(&self) -> &str {
        "Place Objects on Terrain"
    }
}

impl TerrainEdit {
    fn new(before: Option<Terrain>, after: Option<Terrain>, presentation_key: &str) -> Self {
        Self {
            before,
            after,
            presentation_key: presentation_key.to_owned(),
        }
    }
}

impl ContextEdit<Home> for TerrainEdit {
    fn undo(&mut self, home: &mut Home) {
        home.terrain = self.before.clone();
        home.modified = true;
    }

    fn redo(&mut self, home: &mut Home) {
        home.terrain = self.after.clone();
        home.modified = true;
    }

    fn presentation_key(&self) -> &str {
        &self.presentation_key
    }
}

fn translate_control(control: &mut GradingControl, dx: f64, dy: f64) {
    match &mut control.kind {
        GradingKind::GradeLimit { boundary } => translate_points(boundary, dx, dy),
        GradingKind::Pad {
            boundary, surface, ..
        } => {
            translate_points(boundary, dx, dy);
            if let GradeSurface::Plane(plane) = surface {
                translate_point(&mut plane.anchor, dx, dy);
            }
        }
        GradingKind::Contour { path, .. } => translate_path(path, dx, dy),
        GradingKind::Path(path) => translate_path(&mut path.centerline, dx, dy),
        GradingKind::Step(step) => translate_path(&mut step.path, dx, dy),
        GradingKind::RetainingWall(wall) => translate_path(&mut wall.path, dx, dy),
    }
}

fn control_presentation_name(kind: &GradingKind) -> &'static str {
    match kind {
        GradingKind::GradeLimit { .. } => "Grade Limit",
        GradingKind::Pad { .. } => "Pad",
        GradingKind::Contour { .. } => "Proposed Contour",
        GradingKind::Path(path) if path.width > 0.0 => "Driveway/Path",
        GradingKind::Path(_) => "Grade Line",
        GradingKind::Step(_) => "Terrain Step",
        GradingKind::RetainingWall(_) => "Retaining Wall",
    }
}

fn translate_path(path: &mut PlanPath, dx: f64, dy: f64) {
    translate_points(&mut path.points, dx, dy);
}

fn translate_points(points: &mut [PlanPoint], dx: f64, dy: f64) {
    for point in points {
        translate_point(point, dx, dy);
    }
}

fn translate_point(point: &mut PlanPoint, dx: f64, dy: f64) {
    point.x += dx;
    point.y += dy;
}

fn shift_terrain_elevations(terrain: &mut Terrain, delta: f64) {
    for point in &mut terrain.existing.points {
        point.position.z += delta;
    }
    for contour in &mut terrain.existing.contours {
        contour.elevation += delta;
    }
    for breakline in &mut terrain.existing.breaklines {
        for point in &mut breakline.points {
            point.z += delta;
        }
    }
    for region in &mut terrain.existing.regions {
        shift_surface(&mut region.surface, delta);
    }
    for step in &mut terrain.existing.steps {
        shift_profile(&mut step.step.high, delta);
        shift_profile(&mut step.step.low, delta);
    }
    for line in &mut terrain.existing.reference_lines {
        for point in &mut line.points {
            point.z += delta;
        }
    }
    for control in &mut terrain.grading {
        match &mut control.kind {
            GradingKind::GradeLimit { .. } => {}
            GradingKind::Pad { surface, .. } => shift_surface(surface, delta),
            GradingKind::Contour { elevation, .. } => *elevation += delta,
            GradingKind::Path(path) => shift_profile(&mut path.profile, delta),
            GradingKind::Step(step) => {
                shift_profile(&mut step.high, delta);
                shift_profile(&mut step.low, delta);
            }
            GradingKind::RetainingWall(wall) => {
                shift_profile(&mut wall.top, delta);
                shift_profile(&mut wall.base, delta);
                shift_profile(&mut wall.high_ground, delta);
                shift_profile(&mut wall.low_ground, delta);
            }
        }
    }
    if let Some(skirt_base) = &mut terrain.display.skirt_base_cm {
        *skirt_base += delta;
    }
}

fn shift_surface(surface: &mut GradeSurface, delta: f64) {
    match surface {
        GradeSurface::Flat { elevation } => *elevation += delta,
        GradeSurface::Plane(plane) => plane.anchor_elevation += delta,
    }
}

fn shift_profile(profile: &mut Profile, delta: f64) {
    for station in &mut profile.stations {
        station.elevation += delta;
    }
}

fn source_object_count(source: &TerrainSource) -> usize {
    source.points.len()
        + source.contours.len()
        + source.breaklines.len()
        + source.regions.len()
        + source.steps.len()
        + source.reference_lines.len()
}

fn source_id_is_used(terrain: &Terrain, id: &ObjectId) -> bool {
    terrain
        .existing
        .points
        .iter()
        .any(|object| &object.id == id)
        || terrain
            .existing
            .contours
            .iter()
            .any(|object| &object.id == id)
        || terrain
            .existing
            .breaklines
            .iter()
            .any(|object| &object.id == id)
        || terrain
            .existing
            .regions
            .iter()
            .any(|object| &object.id == id)
        || terrain.existing.steps.iter().any(|object| &object.id == id)
        || terrain
            .existing
            .reference_lines
            .iter()
            .any(|object| &object.id == id)
        || terrain.imports.iter().any(|import| &import.id == id)
}

fn append_source(terrain: &mut Terrain, source: TerrainSource) {
    for mut point in source.points {
        if source_id_is_used(terrain, &point.id) {
            point.id = terrain.next_object_id("point");
        }
        terrain.existing.points.push(point);
    }
    for mut contour in source.contours {
        if source_id_is_used(terrain, &contour.id) {
            contour.id = terrain.next_object_id("contour");
        }
        terrain.existing.contours.push(contour);
    }
    for mut breakline in source.breaklines {
        if source_id_is_used(terrain, &breakline.id) {
            breakline.id = terrain.next_object_id("breakline");
        }
        terrain.existing.breaklines.push(breakline);
    }
    for mut region in source.regions {
        if source_id_is_used(terrain, &region.id) {
            region.id = terrain.next_object_id("region");
        }
        terrain.existing.regions.push(region);
    }
    for mut step in source.steps {
        if source_id_is_used(terrain, &step.id) {
            step.id = terrain.next_object_id("step");
        }
        terrain.existing.steps.push(step);
    }
    for mut line in source.reference_lines {
        if source_id_is_used(terrain, &line.id) {
            line.id = terrain.next_object_id("reference");
        }
        terrain.existing.reference_lines.push(line);
    }
    if source.extent.is_some() {
        terrain.existing.extent = source.extent;
    }
}

fn remap_source_record(source: &mut TerrainSource, old: &ObjectId, new: &ObjectId) {
    for source_id in source
        .points
        .iter_mut()
        .filter_map(|object| object.source.as_mut())
        .chain(
            source
                .contours
                .iter_mut()
                .filter_map(|object| object.source.as_mut()),
        )
        .chain(
            source
                .breaklines
                .iter_mut()
                .filter_map(|object| object.source.as_mut()),
        )
        .chain(
            source
                .reference_lines
                .iter_mut()
                .filter_map(|object| object.source.as_mut()),
        )
    {
        if source_id == old {
            *source_id = new.clone();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sh3d_core::terrain::{GradingKind, ImportSettings, PlanPoint, SurveyFormat, SurveyPoint};
    use sh3d_core::{Level, Site};

    fn point(id: &str, z: f64) -> SurveyPoint {
        SurveyPoint {
            id: id.into(),
            position: ElevatedPoint::new(10.0, 20.0, z),
            code: String::new(),
            enabled: true,
            source: None,
        }
    }

    fn grade_limit(id: &str) -> GradingControl {
        GradingControl {
            id: id.into(),
            name: String::new(),
            enabled: true,
            kind: GradingKind::GradeLimit {
                boundary: vec![
                    PlanPoint::new(0.0, 0.0),
                    PlanPoint::new(100.0, 0.0),
                    PlanPoint::new(0.0, 100.0),
                ],
            },
        }
    }

    #[test]
    fn terrain_furniture_placement_writes_negative_elevation_and_undoes_groups() {
        use sh3d_core::terrain_placement::TerrainPlacementMode;
        use sh3d_core::{FurnitureKind, HomePieceOfFurniture};
        let mut home = Home::default();
        home.site = Some(Site::default());
        let mut terrain = Terrain::default();
        terrain.existing.extent = Some(vec![
            PlanPoint::new(-100.0, -100.0),
            PlanPoint::new(1100.0, -100.0),
            PlanPoint::new(1100.0, 100.0),
            PlanPoint::new(-100.0, 100.0),
        ]);
        terrain
            .existing
            .sketch
            .add_point(PlanPoint::new(0.0, 0.0), 0.0);
        terrain
            .existing
            .sketch
            .add_point(PlanPoint::new(1000.0, 0.0), -200.0);
        home.terrain = Some(terrain);
        let mut car = HomePieceOfFurniture::new("car", "Car", 200.0, 400.0, 150.0);
        car.x = 500.0;
        let mut group = HomePieceOfFurniture::new("group", "Gates", 100.0, 10.0, 150.0);
        group.kind = FurnitureKind::Group;
        group.x = 750.0;
        group.children.push(HomePieceOfFurniture::new(
            "gate", "Gate", 100.0, 10.0, 150.0,
        ));
        group.children[0].elevation = 10.0;
        group.children[0].x = 750.0;
        let mut base_child = HomePieceOfFurniture::new("gate-base", "Gate base", 100.0, 10.0, 10.0);
        base_child.x = 750.0;
        group.children.push(base_child);
        home.furniture = vec![
            car,
            group,
            HomePieceOfFurniture::new("other", "Other", 10.0, 10.0, 10.0),
        ];
        let before = home.furniture.clone();
        home.set_selected_items(vec!["car".into(), "group".into(), "gate".into()]);
        let mut history = ContextUndoHistory::new();
        let placement = TerrainPlacement {
            mode: TerrainPlacementMode::FollowTerrain,
            offset_cm: 5.0,
        };
        assert_eq!(
            TerrainController::place_selected_objects(&mut home, &mut history, placement).unwrap(),
            2
        );
        assert!((home.furniture[0].elevation + 95.0).abs() < 0.01);
        assert!((home.furniture[1].elevation + 145.0).abs() < 0.01);
        assert!((home.furniture[1].children[0].elevation + 135.0).abs() < 0.01);
        assert_eq!(home.furniture[2], before[2]);
        let xml = sh3d_io::write_home_xml(&home).unwrap();
        let reopened = sh3d_io::read_home_xml(std::io::Cursor::new(xml))
            .unwrap()
            .home;
        assert_eq!(reopened.furniture[0].elevation, home.furniture[0].elevation);
        history.undo(&mut home).unwrap();
        assert_eq!(home.furniture, before);
        history.redo(&mut home).unwrap();
        assert!((home.furniture[0].elevation + 95.0).abs() < 0.01);
        home.set_selected_items(vec!["car".into()]);
        crate::HomeFurnitureEditController::modify_selected(
            &mut home,
            &mut history,
            &crate::FurnitureModification {
                elevation: crate::EditValue::Set(-90.0),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(
            !TerrainController::synchronize_terrain_furniture(&mut home),
            "a manual elevation changes the ground offset"
        );
        assert_eq!(home.furniture[0].elevation, -90.0);
        home.terrain.as_mut().unwrap().existing.sketch.points[1].elevation = -300.0;
        assert!(TerrainController::synchronize_terrain_furniture(&mut home));
        assert!((home.furniture[0].elevation + 140.0).abs() < 0.01);
        assert!((home.furniture[1].elevation + 220.0).abs() < 0.01);
        assert!((home.furniture[1].children[0].elevation + 210.0).abs() < 0.01);
    }

    #[test]
    fn terrain_object_placement_preserves_coordinates_round_trips_and_undoes_selected_objects() {
        use sh3d_core::terrain_placement::TerrainPlacementMode;
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(
            "../../../sweethome3d-code-r9047-trunk/SweetHome3D/test/com/eteks/sweethome3d/junit/resources/homeTest.xml",
        );
        let mut home =
            sh3d_io::read_home_xml(std::io::BufReader::new(std::fs::File::open(path).unwrap()))
                .unwrap()
                .home;
        let original_walls = home.walls.clone();
        let original_rooms = home.rooms.clone();
        let wall_id = home.walls[0].id.clone();
        let room_id = home.rooms[0].id.clone();
        home.set_selected_items(vec![wall_id.clone(), room_id.clone()]);
        let placement = TerrainPlacement {
            mode: TerrainPlacementMode::FollowTerrain,
            offset_cm: 12.0,
        };
        let mut history = ContextUndoHistory::new();
        assert_eq!(
            TerrainController::place_selected_objects(&mut home, &mut history, placement).unwrap(),
            2
        );
        assert_eq!(home.walls[0].x_start, original_walls[0].x_start);
        assert_eq!(home.rooms[0].points, original_rooms[0].points);
        assert_eq!(&home.walls[1..], &original_walls[1..]);
        assert_eq!(&home.rooms[1..], &original_rooms[1..]);
        let xml = sh3d_io::write_home_xml(&home).unwrap();
        let reopened = sh3d_io::read_home_xml(std::io::Cursor::new(xml))
            .unwrap()
            .home;
        assert_eq!(
            TerrainPlacement::read(
                &reopened
                    .walls
                    .iter()
                    .find(|wall| wall.id == wall_id)
                    .unwrap()
                    .properties
            ),
            placement
        );
        assert_eq!(
            TerrainPlacement::read(
                &reopened
                    .rooms
                    .iter()
                    .find(|room| room.id == room_id)
                    .unwrap()
                    .properties
            ),
            placement
        );
        history.undo(&mut home).unwrap();
        assert_eq!(home.walls, original_walls);
        assert_eq!(home.rooms, original_rooms);
        history.redo(&mut home).unwrap();
        assert_eq!(TerrainPlacement::read(&home.walls[0].properties), placement);
        assert_eq!(TerrainPlacement::read(&home.rooms[0].properties), placement);
        let before = home.clone();
        assert!(
            TerrainController::place_selected_objects(
                &mut home,
                &mut history,
                TerrainPlacement {
                    mode: TerrainPlacementMode::FollowTerrain,
                    offset_cm: f32::INFINITY
                }
            )
            .is_err()
        );
        assert_eq!(home, before);
    }

    #[test]
    fn terrain_apply_controls_and_gestures_are_single_undo_edits() {
        let mut home = Home::default();
        let mut history = ContextUndoHistory::new();
        TerrainController::apply(
            &mut home,
            &mut history,
            Some(Terrain::default()),
            "Edit Terrain",
        )
        .unwrap();
        assert_eq!(history.past_len(), 1);

        TerrainController::add_control(&mut home, &mut history, grade_limit("grade")).unwrap();
        let mut updated = home.terrain.as_ref().unwrap().grading[0].clone();
        updated.name = "Limit of work".into();
        TerrainController::update_control(&mut home, &mut history, updated).unwrap();
        history.undo(&mut home).unwrap();
        assert_eq!(home.terrain.as_ref().unwrap().grading[0].name, "");
        history.redo(&mut home).unwrap();
        assert_eq!(
            home.terrain.as_ref().unwrap().grading[0].name,
            "Limit of work"
        );
        TerrainController::set_control_enabled(&mut home, &mut history, &"grade".into(), false)
            .unwrap();
        TerrainController::translate_controls(
            &mut home,
            &mut history,
            &["grade".into()],
            25.0,
            -10.0,
        )
        .unwrap();
        assert_eq!(history.undo_presentation_key(), Some("Move Grade Limit"));
        assert_eq!(history.past_len(), 5);

        let before = home.terrain.clone();
        home.terrain.as_mut().unwrap().grading[0].name = "Preview".into();
        TerrainController::commit_gesture(&mut home, &mut history, before, "Edit Terrain").unwrap();
        assert_eq!(history.past_len(), 6);
        history.undo(&mut home).unwrap();
        assert_eq!(
            home.terrain.as_ref().unwrap().grading[0].name,
            "Limit of work"
        );
        history.redo(&mut home).unwrap();
        assert_eq!(home.terrain.as_ref().unwrap().grading[0].name, "Preview");

        let before = home.terrain.clone();
        home.terrain.as_mut().unwrap().grading[0].name = "Cancelled".into();
        TerrainController::cancel_gesture(&mut home, before.clone());
        assert_eq!(home.terrain, before);
        assert_eq!(history.past_len(), 6);

        TerrainController::remove_control(&mut home, &mut history, &"grade".into()).unwrap();
        assert!(home.terrain.as_ref().unwrap().grading.is_empty());
        history.undo(&mut home).unwrap();
        assert_eq!(home.terrain.as_ref().unwrap().grading.len(), 1);
    }

    #[test]
    fn datum_modes_preserve_their_distinct_semantics_and_levels() {
        let mut home = Home::default();
        home.levels.push(Level {
            id: "level".into(),
            properties: Default::default(),
            name: "Main".into(),
            elevation: 17.0,
            floor_thickness: 10.0,
            height: 250.0,
            elevation_index: 0,
            background_image: None,
            visible: true,
            viewable: true,
        });
        let mut terrain = Terrain::default();
        terrain.datum.reference_elevation_cm = 10_600.0;
        terrain.existing.points.push(point("p1", -300.0));
        home.terrain = Some(terrain);
        let levels = home.levels.clone();
        let mut history = ContextUndoHistory::new();

        TerrainController::relabel_datum(&mut home, &mut history, 10_500.0).unwrap();
        let terrain = home.terrain.as_ref().unwrap();
        assert_eq!(terrain.existing.points[0].position.z, -300.0);
        assert_eq!(
            terrain
                .datum
                .absolute_elevation_cm(terrain.existing.points[0].position.z),
            10_200.0
        );

        history.undo(&mut home).unwrap();
        TerrainController::set_building_reference_keep_survey(&mut home, &mut history, 10_500.0)
            .unwrap();
        let terrain = home.terrain.as_ref().unwrap();
        assert_eq!(terrain.existing.points[0].position.z, -200.0);
        assert_eq!(
            terrain
                .datum
                .absolute_elevation_cm(terrain.existing.points[0].position.z),
            10_300.0
        );

        TerrainController::move_terrain_vertically(&mut home, &mut history, 50.0).unwrap();
        assert_eq!(
            home.terrain.as_ref().unwrap().existing.points[0].position.z,
            -150.0
        );
        let mut datum = home.terrain.as_ref().unwrap().datum.clone();
        datum.vertical_datum = "National datum".into();
        TerrainController::set_datum_metadata(&mut home, &mut history, datum).unwrap();
        TerrainController::set_enabled(&mut home, &mut history, false).unwrap();
        assert!(!home.terrain.as_ref().unwrap().enabled);
        assert_eq!(home.levels, levels);
    }

    #[test]
    fn survey_corrections_import_collisions_display_and_removal_undo() {
        let mut home = Home::default();
        let mut terrain = Terrain::default();
        terrain.existing.points.push(point("point1", 5.0));
        home.terrain = Some(terrain);
        let mut history = ContextUndoHistory::new();

        TerrainController::correct_survey_point(
            &mut home,
            &mut history,
            &"point1".into(),
            ElevatedPoint::new(1.0, 2.0, 3.0),
        )
        .unwrap();
        TerrainController::set_survey_point_enabled(
            &mut home,
            &mut history,
            &"point1".into(),
            false,
        )
        .unwrap();
        TerrainController::add_survey_points(&mut home, &mut history, vec![point("point2", 7.0)])
            .unwrap();

        let record = SurveyImportRecord {
            id: "import1".into(),
            file_name: "survey.xyz".into(),
            format: SurveyFormat::Xyz,
            settings: ImportSettings::default(),
            content: "1 2 3".into(),
        };
        let source = TerrainSource {
            points: vec![point("point1", 9.0), point("point2", 10.0)],
            ..TerrainSource::default()
        };
        TerrainController::import_survey(&mut home, &mut history, record, source, None).unwrap();
        let ids = home
            .terrain
            .as_ref()
            .unwrap()
            .existing
            .points
            .iter()
            .map(|point| point.id.clone())
            .collect::<HashSet<_>>();
        assert_eq!(ids.len(), 4);
        history.undo(&mut home).unwrap();
        assert_eq!(home.terrain.as_ref().unwrap().existing.points.len(), 2);
        history.redo(&mut home).unwrap();
        assert_eq!(home.terrain.as_ref().unwrap().existing.points.len(), 4);

        let elevations = home
            .terrain
            .as_ref()
            .unwrap()
            .existing
            .points
            .iter()
            .map(|point| point.position.z)
            .collect::<Vec<_>>();
        let mut display = home.terrain.as_ref().unwrap().display.clone();
        display.show_survey = !display.show_survey;
        TerrainController::set_display(&mut home, &mut history, display).unwrap();
        assert_eq!(
            home.terrain
                .as_ref()
                .unwrap()
                .existing
                .points
                .iter()
                .map(|point| point.position.z)
                .collect::<Vec<_>>(),
            elevations
        );

        TerrainController::remove_survey_objects(&mut home, &mut history, &["point1".into()])
            .unwrap();
        history.undo(&mut home).unwrap();
        assert!(
            home.terrain
                .as_ref()
                .unwrap()
                .existing
                .points
                .iter()
                .any(|point| point.id == ObjectId::from("point1"))
        );

        TerrainController::remove_terrain(&mut home, &mut history).unwrap();
        assert!(home.terrain.is_none());
        history.undo(&mut home).unwrap();
        assert!(home.terrain.is_some());
    }

    #[test]
    fn invalid_changes_are_rejected_without_history_and_site_removal_suspends_terrain() {
        let mut home = Home::default();
        home.terrain = Some(Terrain::default());
        home.site = Some(Site::default());
        let mut history = ContextUndoHistory::new();
        let mut invalid = home.terrain.clone().unwrap();
        invalid.display.contour_interval_cm = 0.0;
        assert!(
            TerrainController::apply(&mut home, &mut history, Some(invalid), "Edit Terrain")
                .is_err()
        );
        assert_eq!(history.past_len(), 0);

        let before = home.terrain.clone();
        home.terrain.as_mut().unwrap().display.geometry_tolerance_cm = f64::NAN;
        assert!(
            TerrainController::commit_gesture(
                &mut home,
                &mut history,
                before.clone(),
                "Edit Terrain"
            )
            .is_err()
        );
        assert_eq!(home.terrain, before);
        assert_eq!(history.past_len(), 0);

        crate::SiteController::apply(&mut home, &mut history, None).unwrap();
        assert!(home.terrain.is_some());
        assert!(home.active_terrain().is_none());
        history.undo(&mut home).unwrap();
        assert!(home.active_terrain().is_some());
    }
}
