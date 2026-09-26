package sh3d.oracle;

import com.eteks.sweethome3d.io.DefaultUserPreferences;
import com.eteks.sweethome3d.model.CatalogPieceOfFurniture;
import com.eteks.sweethome3d.model.DoorOrWindow;
import com.eteks.sweethome3d.model.FurnitureCategory;
import com.eteks.sweethome3d.model.Home;
import com.eteks.sweethome3d.model.HomeDoorOrWindow;
import com.eteks.sweethome3d.model.Level;
import com.eteks.sweethome3d.model.Room;
import com.eteks.sweethome3d.model.Wall;
import com.eteks.sweethome3d.model.UserPreferences;
import com.eteks.sweethome3d.viewcontroller.PlanController;
import com.eteks.sweethome3d.viewcontroller.PlanView;
import java.lang.reflect.Method;
import java.util.ArrayList;
import java.util.List;
import javax.swing.undo.UndoableEditSupport;

/** Executable source oracle for PlanController room and doorstep boundaries. */
public final class RoomBoundaryOracle {
  private static final Method COMPUTE_ROOM_POINTS;
  private static final DefaultUserPreferences PREFERENCES = new DefaultUserPreferences();
  private static final DoorOrWindow DOOR_TEMPLATE = findDoorTemplate();

  static {
    try {
      COMPUTE_ROOM_POINTS = PlanController.class.getDeclaredMethod(
          "computeRoomPointsAt", Float.TYPE, Float.TYPE);
      COMPUTE_ROOM_POINTS.setAccessible(true);
    } catch (Exception ex) {
      throw new ExceptionInInitializerError(ex);
    }
  }

  private RoomBoundaryOracle() {
  }

  public static void main(String[] args) throws Exception {
    if (args.length != 0) {
      throw new IllegalArgumentException("RoomBoundaryOracle accepts no arguments");
    }
    List<Case> cases = new ArrayList<Case>();
    cases.add(straightDoor(false, 0, 12, "straight-regular"));
    cases.add(straightDoor(true, 0, 20, "straight-both-sides-centered"));
    cases.add(straightDoor(true, 0.1f, 20, "straight-both-sides-offset"));
    cases.add(planDimensionDoor());
    cases.add(overlappingDoors());
    cases.add(adjacentRooms(false));
    cases.add(adjacentRooms(true));
    cases.add(nestedRooms());
    cases.add(curvedDoor(false));
    cases.add(curvedDoor(true));
    cases.add(filteredDoors());
    cases.add(crossLevelDoors());
    cases.add(sameElevationIndex());
    System.out.println(toJson(cases));
  }

  private static Case straightDoor(boolean bothSides, float wallDistance,
                                   float depth, String name) throws Exception {
    Home home = rectangularHome(200, 120, 10);
    addDoor(home, name + "-door", 100, 0, 40, depth, 200, 0,
        0, 1, wallDistance, bothSides);
    return compute(name, home, 100, 60);
  }

  private static Case overlappingDoors() throws Exception {
    Home home = rectangularHome(200, 120, 10);
    addDoor(home, "overlap-a", 88, 0, 40, 12, 200, 0,
        0, 1, 0, false);
    addDoor(home, "overlap-b", 112, 0, 40, 12, 200, 0,
        0, 1, 0, false);
    return compute("overlapping-doors", home, 100, 60);
  }

  private static Case planDimensionDoor() throws Exception {
    Home home = rectangularHome(200, 120, 10);
    HomeDoorOrWindow door = addDoor(home, "plan-dimension-door", 100, 0,
        40, 24, 200, 0, 0, 0.5f, 0.2f, true);
    door.setWidth(20);
    door.setDepth(20);
    door.setWidthInPlan(40);
    door.setDepthInPlan(24);
    door.setBoundToWall(false);
    return compute("plan-dimensions-and-unbound", home, 100, 60);
  }

  private static Case adjacentRooms(boolean right) throws Exception {
    Home home = rectangularHome(200, 120, 10);
    home.addWall(new Wall(100, 0, 100, 120, 10, 250));
    addDoor(home, "divider-door", 100, 60, 40, 12, 200,
        (float)Math.PI / 2, 0, 1, 0, false);
    return compute(right ? "adjacent-right" : "adjacent-left",
        home, right ? 150 : 50, 60);
  }

  private static Case nestedRooms() throws Exception {
    Home home = rectangularHome(240, 180, 10);
    addRectangleWalls(home, 70, 50, 170, 130, 10);
    addDoor(home, "nested-door", 120, 50, 30, 12, 200, 0,
        0, 1, 0, false);
    return compute("nested-room", home, 120, 90);
  }

  private static Case curvedDoor(boolean bothSides) throws Exception {
    Home home = new Home();
    Wall curve = new Wall(0, 0, 200, 0, 10, 250);
    curve.setArcExtent(-0.7f);
    home.addWall(curve);
    home.addWall(new Wall(200, 0, 200, 160, 10, 250));
    home.addWall(new Wall(200, 160, 0, 160, 10, 250));
    home.addWall(new Wall(0, 160, 0, 0, 10, 250));
    float[][] wallPoints = curve.getPoints();
    int leftIndex = wallPoints.length / 4;
    int rightIndex = wallPoints.length - 1 - leftIndex;
    float x = (wallPoints[leftIndex][0] + wallPoints[rightIndex][0]) / 2;
    float y = (wallPoints[leftIndex][1] + wallPoints[rightIndex][1]) / 2;
    float angle = (float)(Math.PI / 2 + Math.atan2(
        curve.getYArcCircleCenter() - y, curve.getXArcCircleCenter() - x));
    addDoor(home, "curved-door", x, y, 34, 16, 200, angle,
        0, 0.625f, 0.1875f, bothSides);
    return compute(bothSides ? "curved-both-sides" : "curved-regular",
        home, 100, 100);
  }

  private static Case filteredDoors() throws Exception {
    Home home = rectangularHome(200, 120, 10);
    HomeDoorOrWindow visible = addDoor(home, "visible", 60, 0, 30, 12, 200,
        0, 0, 1, 0, false);
    HomeDoorOrWindow hidden = addDoor(home, "hidden", 100, 0, 30, 12, 200,
        0, 0, 1, 0, false);
    hidden.setVisible(false);
    HomeDoorOrWindow elevated = addDoor(home, "elevated", 140, 0, 30, 12, 200,
        0, 20, 1, 0, false);

    Level other = new Level("Other", 300, 20, 250);
    home.addLevel(other);
    visible.setLevel(null);
    hidden.setLevel(null);
    elevated.setLevel(null);
    HomeDoorOrWindow otherLevel = addDoor(home, "other-level", 180, 0, 30, 12,
        200, 0, 0, 1, 0, false);
    otherLevel.setLevel(other);
    home.setSelectedLevel(null);
    return compute("visibility-elevation-level-filter", home, 100, 60);
  }

  private static Case crossLevelDoors() throws Exception {
    Home home = rectangularHome(200, 120, 10);
    Level base = new Level("base", "Base", 0, 20, 250);
    Level selected = new Level("selected", "Selected", 200, 20, 250);
    base.setElevationIndex(0);
    selected.setElevationIndex(0);
    home.addLevel(base);
    home.addLevel(selected);
    for (Wall wall : home.getWalls()) {
      wall.setLevel(base);
    }
    HomeDoorOrWindow visible = addDoor(home, "cross-visible", 60, 0, 30, 12,
        201, 0, 0, 1, 0, false);
    visible.setLevel(base);
    HomeDoorOrWindow exactTop = addDoor(home, "cross-exact-top", 100, 0, 30,
        12, 200, 0, 0, 1, 0, false);
    exactTop.setLevel(base);
    home.setSelectedLevel(selected);
    return compute("cross-level-strict-top-filter", home, 100, 60);
  }

  private static Case sameElevationIndex() throws Exception {
    Home home = rectangularHome(200, 120, 10);
    Level lowerIndex = new Level("lower-index", "Lower index", 0, 20, 250);
    Level selected = new Level("selected-index", "Selected index", 0, 20, 250);
    lowerIndex.setElevationIndex(0);
    selected.setElevationIndex(1);
    home.addLevel(lowerIndex);
    home.addLevel(selected);
    for (Wall wall : home.getWalls()) {
      wall.setLevel(lowerIndex);
    }
    HomeDoorOrWindow door = addDoor(home, "lower-index-door", 100, 0, 40, 12,
        200, 0, 0, 1, 0, false);
    door.setLevel(lowerIndex);
    home.setSelectedLevel(selected);
    return compute("same-elevation-lower-index", home, 100, 60);
  }

  private static Home rectangularHome(float width, float height, float thickness) {
    Home home = new Home();
    addRectangleWalls(home, 0, 0, width, height, thickness);
    return home;
  }

  private static void addRectangleWalls(Home home, float x0, float y0,
                                        float x1, float y1, float thickness) {
    home.addWall(new Wall(x0, y0, x1, y0, thickness, 250));
    home.addWall(new Wall(x1, y0, x1, y1, thickness, 250));
    home.addWall(new Wall(x1, y1, x0, y1, thickness, 250));
    home.addWall(new Wall(x0, y1, x0, y0, thickness, 250));
  }

  private static HomeDoorOrWindow addDoor(
      Home home, String id, float x, float y, float width, float depth,
        float height, float angle, float elevation, float wallThickness,
        float wallDistance, boolean bothSides) {
      HomeDoorOrWindow door = new HomeDoorOrWindow(id, DOOR_TEMPLATE);
      door.setWidth(width);
    door.setDepth(depth);
    door.setHeight(height);
    door.setWidthInPlan(width);
    door.setDepthInPlan(depth);
    door.setHeightInPlan(height);
    door.setX(x);
    door.setY(y);
    door.setAngle(angle);
    door.setElevation(elevation);
    door.setVisible(true);
    door.setWallThickness(wallThickness);
    door.setWallDistance(wallDistance);
    door.setWallCutOutOnBothSides(bothSides);
    home.addPieceOfFurniture(door);
    return door;
  }

  private static Case compute(String name, Home home, float x, float y) throws Exception {
    OraclePlanController controller = new OraclePlanController(home, PREFERENCES);
    float[][] points = (float[][])COMPUTE_ROOM_POINTS.invoke(controller, x, y);
    return new Case(name, x, y, points);
  }

  private static DoorOrWindow findDoorTemplate() {
    for (FurnitureCategory category : PREFERENCES.getFurnitureCatalog().getCategories()) {
      for (CatalogPieceOfFurniture piece : category.getFurniture()) {
        if (piece instanceof DoorOrWindow) {
          return (DoorOrWindow)piece;
        }
      }
    }
    throw new IllegalStateException("default catalog contains no door or window");
  }

  private static String toJson(List<Case> cases) {
    StringBuilder json = new StringBuilder("[");
    for (int caseIndex = 0; caseIndex < cases.size(); caseIndex++) {
      if (caseIndex != 0) {
        json.append(',');
      }
      Case value = cases.get(caseIndex);
      json.append("{\"name\":\"").append(value.name).append("\",\"query\":[")
          .append(value.x).append(',').append(value.y).append("],\"points\":");
      if (value.points == null) {
        json.append("null,\"area\":null,\"perimeter\":null}");
        continue;
      }
      json.append('[');
      for (int index = 0; index < value.points.length; index++) {
        if (index != 0) {
          json.append(',');
        }
        json.append('[').append(value.points[index][0]).append(',')
            .append(value.points[index][1]).append(']');
      }
      Room room = new Room(value.points);
      float perimeter = 0;
      for (int index = 0; index < value.points.length; index++) {
        float[] start = value.points[index];
        float[] end = value.points[(index + 1) % value.points.length];
        perimeter += (float)Math.hypot(end[0] - start[0], end[1] - start[1]);
      }
      json.append("],\"area\":").append(room.getArea())
          .append(",\"perimeter\":").append(perimeter).append('}');
    }
    return json.append(']').toString();
  }

  private static final class OraclePlanController extends PlanController {
    OraclePlanController(Home home, UserPreferences preferences) {
      super(home, preferences, null, null, new UndoableEditSupport());
    }

    @Override
    public PlanView getView() {
      return null;
    }
  }

  private static final class Case {
    final String name;
    final float x;
    final float y;
    final float[][] points;

    Case(String name, float x, float y, float[][] points) {
      this.name = name;
      this.x = x;
      this.y = y;
      this.points = points;
    }
  }
}
