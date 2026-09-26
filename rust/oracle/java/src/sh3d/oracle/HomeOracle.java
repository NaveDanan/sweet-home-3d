/*
 * Sweet Home 3D Java reference oracle.
 *
 * This program is distributed under the GNU General Public License, version 2
 * or (at your option) any later version, consistently with Sweet Home 3D.
 */
package sh3d.oracle;

import java.io.File;
import java.io.IOException;
import java.math.BigDecimal;
import java.util.ArrayDeque;
import java.util.ArrayList;
import java.util.Collection;
import java.util.Deque;
import java.util.List;

import com.eteks.sweethome3d.io.HomeFileRecorder;
import com.eteks.sweethome3d.io.DefaultUserPreferences;
import com.eteks.sweethome3d.model.Camera;
import com.eteks.sweethome3d.model.Home;
import com.eteks.sweethome3d.model.HomeEnvironment;
import com.eteks.sweethome3d.model.HomeFurnitureGroup;
import com.eteks.sweethome3d.model.HomeObject;
import com.eteks.sweethome3d.model.HomePieceOfFurniture;
import com.eteks.sweethome3d.model.Level;
import com.eteks.sweethome3d.model.Room;
import com.eteks.sweethome3d.model.Wall;

/**
 * Emits a stable-field-order JSON projection of the original Java model.
 */
public final class HomeOracle {
  private static final String SCHEMA = "sweet-home-3d-java-oracle/v1";

  private HomeOracle() {
  }

  public static void main(String[] args) {
    try {
      Invocation invocation = parseInvocation(args);
      Home home = invocation.file == null
          ? new Home()
          : readHome(invocation.file);

      Json json = new Json();
      writeDocument(json, invocation.file == null ? "default" : "file", home);
      System.out.println(json.finish());
    } catch (IllegalArgumentException ex) {
      System.err.println("HomeOracle: " + ex.getMessage());
      printUsage();
      System.exit(2);
    } catch (Exception ex) {
      System.err.println("HomeOracle: " + ex.getClass().getName() + ": " + ex.getMessage());
      ex.printStackTrace(System.err);
      System.exit(1);
    }
  }

  private static Invocation parseInvocation(String[] args) {
    if (args.length == 0 || args.length == 1 && "default".equals(args[0])) {
      return new Invocation(null);
    }
    if (args.length == 2 && "file".equals(args[0])) {
      File file = new File(args[1]);
      if (!file.isFile()) {
        throw new IllegalArgumentException("input is not a file: " + args[1]);
      }
      return new Invocation(file);
    }
    throw new IllegalArgumentException("expected 'default' or 'file <path>'");
  }

  private static void printUsage() {
    System.err.println("Usage: HomeOracle default");
    System.err.println("       HomeOracle file <home.sh3d|home.sh3x|home.xml>");
  }

  private static Home readHome(File file) throws Exception {
    // Matches SweetHome3D#getHomeRecorder. A fresh built-in preference/catalog set
    // keeps this headless and machine-independent while resolving catalog-relative
    // content paths used by standalone XML homes.
    HomeFileRecorder recorder = new HomeFileRecorder(
        0, false, new DefaultUserPreferences(), false, true, false);
    return recorder.readHome(file.getAbsolutePath());
  }

  private static void writeDocument(Json json, String sourceKind, Home home) throws IOException {
    List<HomePieceOfFurniture> allFurniture = flattenFurniture(home.getFurniture());

    json.beginObject();
    json.name("schema");
    json.value(SCHEMA);
    json.name("sourceKind");
    json.value(sourceKind);
    json.name("home");
    json.beginObject();

    json.name("version");
    json.value(home.getVersion());
    json.name("name");
    json.value(home.getName());
    json.name("wallHeight");
    json.value(home.getWallHeight());
    json.name("selectedLevelId");
    json.value(id(home.getSelectedLevel()));
    json.name("activeCameraId");
    json.value(id(home.getCamera()));

    json.name("counts");
    json.beginObject();
    count(json, "levels", home.getLevels().size());
    count(json, "furnitureTopLevel", home.getFurniture().size());
    count(json, "furnitureRecursive", allFurniture.size());
    count(json, "walls", home.getWalls().size());
    count(json, "rooms", home.getRooms().size());
    count(json, "polylines", home.getPolylines().size());
    count(json, "dimensionLines", home.getDimensionLines().size());
    count(json, "labels", home.getLabels().size());
    count(json, "storedCameras", home.getStoredCameras().size());
    json.endObject();

    json.name("topCamera");
    writeCamera(json, home.getTopCamera());
    json.name("observerCamera");
    writeCamera(json, home.getObserverCamera());
    json.name("storedCameras");
    json.beginArray();
    for (Camera camera : home.getStoredCameras()) {
      writeCamera(json, camera);
    }
    json.endArray();

    json.name("environment");
    writeEnvironment(json, home.getEnvironment());

    json.name("levels");
    json.beginArray();
    for (Level level : home.getLevels()) {
      writeLevel(json, level);
    }
    json.endArray();

    json.name("topLevelFurnitureIds");
    writeIds(json, home.getFurniture());
    json.name("furniture");
    json.beginArray();
    writeFurniturePreorder(json, home.getFurniture(), null);
    json.endArray();

    json.name("walls");
    json.beginArray();
    for (Wall wall : home.getWalls()) {
      writeWall(json, wall);
    }
    json.endArray();

    json.name("rooms");
    json.beginArray();
    for (Room room : home.getRooms()) {
      writeRoom(json, room);
    }
    json.endArray();

    json.endObject();
    json.endObject();
  }

  private static void count(Json json, String name, int value) {
    json.name(name);
    json.value(value);
  }

  private static String id(HomeObject object) {
    return object == null ? null : object.getId();
  }

  private static List<HomePieceOfFurniture> flattenFurniture(
      List<HomePieceOfFurniture> topLevelFurniture) {
    List<HomePieceOfFurniture> result = new ArrayList<HomePieceOfFurniture>();
    flattenFurniture(topLevelFurniture, result);
    return result;
  }

  private static void flattenFurniture(List<HomePieceOfFurniture> furniture,
                                       List<HomePieceOfFurniture> result) {
    for (HomePieceOfFurniture piece : furniture) {
      result.add(piece);
      if (piece instanceof HomeFurnitureGroup) {
        flattenFurniture(((HomeFurnitureGroup)piece).getFurniture(), result);
      }
    }
  }

  private static void writeIds(Json json, Collection<? extends HomeObject> objects) {
    json.beginArray();
    for (HomeObject object : objects) {
      json.value(object.getId());
    }
    json.endArray();
  }

  private static void writeCamera(Json json, Camera camera) {
    if (camera == null) {
      json.nullValue();
      return;
    }
    json.beginObject();
    field(json, "id", camera.getId());
    field(json, "kind", camera.getClass().getSimpleName());
    field(json, "name", camera.getName());
    field(json, "x", camera.getX());
    field(json, "y", camera.getY());
    field(json, "z", camera.getZ());
    field(json, "yaw", camera.getYaw());
    field(json, "pitch", camera.getPitch());
    field(json, "fieldOfView", camera.getFieldOfView());
    field(json, "lens", camera.getLens() == null ? null : camera.getLens().name());
    field(json, "renderer", camera.getRenderer());
    json.endObject();
  }

  private static void writeEnvironment(Json json, HomeEnvironment environment) {
    json.beginObject();
    field(json, "id", environment.getId());
    field(json, "groundColor", environment.getGroundColor());
    field(json, "skyColor", environment.getSkyColor());
    field(json, "lightColor", environment.getLightColor());
    field(json, "ceilingLightColor", environment.getCeillingLightColor());
    field(json, "wallsAlpha", environment.getWallsAlpha());
    field(json, "observerCameraElevationAdjusted", environment.isObserverCameraElevationAdjusted());
    field(json, "backgroundImageVisibleOnGround3D", environment.isBackgroundImageVisibleOnGround3D());
    field(json, "allLevelsVisible", environment.isAllLevelsVisible());
    field(json, "drawingMode", environment.getDrawingMode() == null
        ? null : environment.getDrawingMode().name());
    field(json, "subpartSizeUnderLight", environment.getSubpartSizeUnderLight());
    field(json, "photoWidth", environment.getPhotoWidth());
    field(json, "photoHeight", environment.getPhotoHeight());
    field(json, "photoAspectRatio", environment.getPhotoAspectRatio() == null
        ? null : environment.getPhotoAspectRatio().name());
    field(json, "photoQuality", environment.getPhotoQuality());
    field(json, "videoWidth", environment.getVideoWidth());
    field(json, "videoHeight", environment.getVideoHeight());
    field(json, "videoAspectRatio", environment.getVideoAspectRatio() == null
        ? null : environment.getVideoAspectRatio().name());
    field(json, "videoQuality", environment.getVideoQuality());
    field(json, "videoSpeed", environment.getVideoSpeed());
    field(json, "videoFrameRate", environment.getVideoFrameRate());
    json.name("videoCameraPathIds");
    writeIds(json, environment.getVideoCameraPath());
    json.endObject();
  }

  private static void writeLevel(Json json, Level level) {
    json.beginObject();
    field(json, "id", level.getId());
    field(json, "name", level.getName());
    field(json, "elevation", level.getElevation());
    field(json, "elevationIndex", level.getElevationIndex());
    field(json, "floorThickness", level.getFloorThickness());
    field(json, "height", level.getHeight());
    field(json, "visible", level.isVisible());
    field(json, "viewable", level.isViewable());
    json.endObject();
  }

  private static void writeFurniturePreorder(Json json,
                                             List<HomePieceOfFurniture> furniture,
                                             String parentGroupId) {
    for (HomePieceOfFurniture piece : furniture) {
      writePiece(json, piece, parentGroupId);
      if (piece instanceof HomeFurnitureGroup) {
        writeFurniturePreorder(json, ((HomeFurnitureGroup)piece).getFurniture(), piece.getId());
      }
    }
  }

  private static void writePiece(Json json, HomePieceOfFurniture piece, String parentGroupId) {
    json.beginObject();
    field(json, "id", piece.getId());
    field(json, "kind", piece.getClass().getSimpleName());
    field(json, "parentGroupId", parentGroupId);
    field(json, "levelId", id(piece.getLevel()));
    field(json, "catalogId", piece.getCatalogId());
    field(json, "name", piece.getName());
    field(json, "description", piece.getDescription());
    field(json, "creator", piece.getCreator());
    field(json, "license", piece.getLicense());
    field(json, "x", piece.getX());
    field(json, "y", piece.getY());
    field(json, "elevation", piece.getElevation());
    field(json, "angle", piece.getAngle());
    field(json, "pitch", piece.getPitch());
    field(json, "roll", piece.getRoll());
    field(json, "width", piece.getWidth());
    field(json, "depth", piece.getDepth());
    field(json, "height", piece.getHeight());
    field(json, "widthInPlan", piece.getWidthInPlan());
    field(json, "depthInPlan", piece.getDepthInPlan());
    field(json, "heightInPlan", piece.getHeightInPlan());
    field(json, "dropOnTopElevation", piece.getDropOnTopElevation());
    field(json, "movable", piece.isMovable());
    field(json, "doorOrWindow", piece.isDoorOrWindow());
    field(json, "visible", piece.isVisible());
    field(json, "nameVisible", piece.isNameVisible());
    field(json, "resizable", piece.isResizable());
    field(json, "deformable", piece.isDeformable());
    field(json, "texturable", piece.isTexturable());
    field(json, "horizontallyRotatable", piece.isHorizontallyRotatable());
    field(json, "modelMirrored", piece.isModelMirrored());
    field(json, "modelCenteredAtOrigin", piece.isModelCenteredAtOrigin());
    field(json, "backFaceShown", piece.isBackFaceShown());
    field(json, "modelFlags", piece.getModelFlags());
    field(json, "color", piece.getColor());
    field(json, "shininess", piece.getShininess());
    field(json, "price", decimal(piece.getPrice()));
    field(json, "valueAddedTaxPercentage", decimal(piece.getValueAddedTaxPercentage()));
    field(json, "currency", piece.getCurrency());
    field(json, "staircaseCutOutShape", piece.getStaircaseCutOutShape());
    json.name("childIds");
    if (piece instanceof HomeFurnitureGroup) {
      writeIds(json, ((HomeFurnitureGroup)piece).getFurniture());
    } else {
      json.beginArray();
      json.endArray();
    }
    json.endObject();
  }

  private static String decimal(BigDecimal value) {
    return value == null ? null : value.toPlainString();
  }

  private static void writeWall(Json json, Wall wall) {
    json.beginObject();
    field(json, "id", wall.getId());
    field(json, "levelId", id(wall.getLevel()));
    field(json, "xStart", wall.getXStart());
    field(json, "yStart", wall.getYStart());
    field(json, "xEnd", wall.getXEnd());
    field(json, "yEnd", wall.getYEnd());
    field(json, "thickness", wall.getThickness());
    field(json, "height", wall.getHeight());
    field(json, "heightAtEnd", wall.getHeightAtEnd());
    field(json, "arcExtent", wall.getArcExtent());
    field(json, "wallAtStartId", id(wall.getWallAtStart()));
    field(json, "wallAtEndId", id(wall.getWallAtEnd()));
    field(json, "leftSideColor", wall.getLeftSideColor());
    field(json, "rightSideColor", wall.getRightSideColor());
    field(json, "topColor", wall.getTopColor());
    field(json, "leftSideShininess", wall.getLeftSideShininess());
    field(json, "rightSideShininess", wall.getRightSideShininess());
    json.endObject();
  }

  private static void writeRoom(Json json, Room room) {
    json.beginObject();
    field(json, "id", room.getId());
    field(json, "levelId", id(room.getLevel()));
    field(json, "name", room.getName());
    json.name("points");
    json.beginArray();
    for (float[] point : room.getPoints()) {
      json.beginArray();
      json.value(point[0]);
      json.value(point[1]);
      json.endArray();
    }
    json.endArray();
    field(json, "nameXOffset", room.getNameXOffset());
    field(json, "nameYOffset", room.getNameYOffset());
    field(json, "nameAngle", room.getNameAngle());
    field(json, "areaVisible", room.isAreaVisible());
    field(json, "areaXOffset", room.getAreaXOffset());
    field(json, "areaYOffset", room.getAreaYOffset());
    field(json, "areaAngle", room.getAreaAngle());
    field(json, "floorColor", room.getFloorColor());
    field(json, "floorVisible", room.isFloorVisible());
    field(json, "floorShininess", room.getFloorShininess());
    field(json, "ceilingColor", room.getCeilingColor());
    field(json, "ceilingVisible", room.isCeilingVisible());
    field(json, "ceilingShininess", room.getCeilingShininess());
    field(json, "ceilingFlat", room.isCeilingFlat());
    json.endObject();
  }

  private static void field(Json json, String name, String value) {
    json.name(name);
    json.value(value);
  }

  private static void field(Json json, String name, boolean value) {
    json.name(name);
    json.value(value);
  }

  private static void field(Json json, String name, int value) {
    json.name(name);
    json.value(value);
  }

  private static void field(Json json, String name, float value) {
    json.name(name);
    json.value(value);
  }

  private static void field(Json json, String name, Integer value) {
    json.name(name);
    if (value == null) {
      json.nullValue();
    } else {
      json.value(value.intValue());
    }
  }

  private static void field(Json json, String name, Float value) {
    json.name(name);
    if (value == null) {
      json.nullValue();
    } else {
      json.value(value.floatValue());
    }
  }

  private static final class Invocation {
    final File file;

    Invocation(File file) {
      this.file = file;
    }
  }

  /** Minimal JSON writer with canonical field order and no external dependency. */
  private static final class Json {
    private final StringBuilder out = new StringBuilder(8192);
    private final Deque<Context> stack = new ArrayDeque<Context>();
    private boolean rootWritten;

    void beginObject() {
      beforeValue();
      this.out.append('{');
      this.stack.push(new Context(true));
    }

    void endObject() {
      Context context = requireContext(true);
      if (context.awaitingValue) {
        throw new IllegalStateException("object field has no value");
      }
      this.stack.pop();
      this.out.append('}');
    }

    void beginArray() {
      beforeValue();
      this.out.append('[');
      this.stack.push(new Context(false));
    }

    void endArray() {
      requireContext(false);
      this.stack.pop();
      this.out.append(']');
    }

    void name(String name) {
      Context context = requireContext(true);
      if (context.awaitingValue) {
        throw new IllegalStateException("previous object field has no value");
      }
      if (!context.first) {
        this.out.append(',');
      }
      context.first = false;
      appendQuoted(name);
      this.out.append(':');
      context.awaitingValue = true;
    }

    void value(String value) {
      if (value == null) {
        nullValue();
      } else {
        beforeValue();
        appendQuoted(value);
      }
    }

    void value(boolean value) {
      beforeValue();
      this.out.append(value ? "true" : "false");
    }

    void value(int value) {
      beforeValue();
      this.out.append(value);
    }

    void value(long value) {
      beforeValue();
      this.out.append(value);
    }

    void value(float value) {
      beforeValue();
      if (Float.isNaN(value)) {
        appendQuoted("NaN");
      } else if (value == Float.POSITIVE_INFINITY) {
        appendQuoted("Infinity");
      } else if (value == Float.NEGATIVE_INFINITY) {
        appendQuoted("-Infinity");
      } else {
        this.out.append(Float.toString(value));
      }
    }

    void nullValue() {
      beforeValue();
      this.out.append("null");
    }

    String finish() {
      if (!this.stack.isEmpty()) {
        throw new IllegalStateException("unclosed JSON container");
      }
      if (!this.rootWritten) {
        throw new IllegalStateException("no JSON value written");
      }
      return this.out.toString();
    }

    private void beforeValue() {
      if (this.stack.isEmpty()) {
        if (this.rootWritten) {
          throw new IllegalStateException("multiple JSON root values");
        }
        this.rootWritten = true;
        return;
      }

      Context context = this.stack.peek();
      if (context.object) {
        if (!context.awaitingValue) {
          throw new IllegalStateException("object value requires a field name");
        }
        context.awaitingValue = false;
      } else {
        if (!context.first) {
          this.out.append(',');
        }
        context.first = false;
      }
    }

    private Context requireContext(boolean object) {
      if (this.stack.isEmpty() || this.stack.peek().object != object) {
        throw new IllegalStateException(object ? "not in an object" : "not in an array");
      }
      return this.stack.peek();
    }

    private void appendQuoted(String value) {
      this.out.append('"');
      for (int i = 0; i < value.length(); i++) {
        char c = value.charAt(i);
        switch (c) {
          case '"':
            this.out.append("\\\"");
            break;
          case '\\':
            this.out.append("\\\\");
            break;
          case '\b':
            this.out.append("\\b");
            break;
          case '\f':
            this.out.append("\\f");
            break;
          case '\n':
            this.out.append("\\n");
            break;
          case '\r':
            this.out.append("\\r");
            break;
          case '\t':
            this.out.append("\\t");
            break;
          default:
            if (c < 0x20 || c > 0x7e) {
              this.out.append("\\u");
              String hex = Integer.toHexString(c);
              for (int padding = hex.length(); padding < 4; padding++) {
                this.out.append('0');
              }
              this.out.append(hex);
            } else {
              this.out.append(c);
            }
        }
      }
      this.out.append('"');
    }

    private static final class Context {
      final boolean object;
      boolean first = true;
      boolean awaitingValue;

      Context(boolean object) {
        this.object = object;
      }
    }
  }
}
