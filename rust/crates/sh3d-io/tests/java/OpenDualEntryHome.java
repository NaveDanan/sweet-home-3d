package sh3d.io.tests;

import com.eteks.sweethome3d.model.Home;
import com.eteks.sweethome3d.model.HomeDoorOrWindow;
import com.eteks.sweethome3d.model.HomeFurnitureGroup;
import com.eteks.sweethome3d.model.HomeLight;
import com.eteks.sweethome3d.model.HomePieceOfFurniture;
import com.eteks.sweethome3d.model.HomeShelfUnit;
import com.eteks.sweethome3d.model.Level;
import com.eteks.sweethome3d.model.Wall;
import com.eteks.sweethome3d.tools.URLContent;
import java.io.InputStream;
import java.io.ObjectInputStream;
import java.util.ArrayList;
import java.util.List;
import java.util.zip.ZipEntry;
import java.util.zip.ZipFile;

/** Verifies the binary Home graph in a dual-entry Rust archive. */
public final class OpenDualEntryHome {
  public static void main(String[] args) throws Exception {
    Home home;
    ZipFile archive = new ZipFile(args[0]);
    try {
      ZipEntry entry = archive.getEntry("Home");
      if (entry == null) {
        throw new AssertionError("missing Home entry");
      }
      InputStream stream = archive.getInputStream(entry);
      ObjectInputStream objects = new ObjectInputStream(stream);
      try {
        home = (Home)objects.readObject();
      } finally {
        objects.close();
      }
    } finally {
      archive.close();
    }

    if (args.length == 1) {
      System.out.println(home.getVersion() + ":" + home.getWalls().size()
          + ":" + home.getFurniture().size());
      return;
    }

    check(home.getVersion() == 7400, "version");
    check("Rust dual entry".equals(home.getName()), "name");
    check("dual".equals(home.getProperty("project")), "home property");
    check(home.getLevels().size() == 2, "levels");
    check("lower".equals(home.getLevels().get(0).getProperty("note")), "object property");
    Level upper = home.getLevels().get(1);
    check(home.getSelectedLevel() == upper, "selected level identity");
    check(home.getCamera() == home.getObserverCamera(), "active camera identity");
    check(home.getStoredCameras().size() == 1, "stored cameras");
    check(home.getEnvironment().getVideoCameraPath().size() == 1, "camera path");
    check(home.getPrint().getPrintedLevels().get(0) == upper, "printed level identity");
    check("Europe/Paris".equals(home.getCompass().getTimeZone()), "time zone");
    check(home.getBackgroundImage() != null, "background");

    List<HomePieceOfFurniture> top = home.getFurniture();
    check(top.size() == 2, "top furniture");
    check(top.get(0) instanceof HomeFurnitureGroup, "group");
    List<HomePieceOfFurniture> children = ((HomeFurnitureGroup)top.get(0)).getFurniture();
    check(children.size() == 4, "group children");
    check(children.get(0) instanceof HomeDoorOrWindow, "door");
    check(children.get(1) instanceof HomeLight, "light");
    check(children.get(2) instanceof HomeShelfUnit, "shelf unit");
    check(children.get(3).getPrice().toPlainString().equals("123.450"), "price");
    check(children.get(3).getValueAddedTaxPercentage().toPlainString().equals("20.0"), "tax");
    check(children.get(3).getModelMaterials().length == 1, "materials");
    check(children.get(3).getModelTransformations().length == 1, "transformations");
    check(children.get(3).getLevel() == home.getLevels().get(0), "furniture level identity");
    check(((HomeDoorOrWindow)children.get(0)).getSashes().length == 1, "sashes");
    check(((HomeLight)children.get(1)).getLightSources().length == 1, "light sources");
    check(((HomeShelfUnit)children.get(2)).getShelfElevations().length == 1, "shelves");

    URLContent model = (URLContent)children.get(3).getModel();
    check("0".equals(model.getJAREntryName()), "packed content name");
    check(model == home.getEnvironment().getGroundTexture().getImage(), "shared content");
    check(model == home.getEnvironment().getContentProperty("asset"), "content property");

    check(home.getWalls().size() == 2, "walls");
    List<Wall> walls = new ArrayList<Wall>(home.getWalls());
    Wall firstWall = walls.get(0);
    Wall secondWall = walls.get(1);
    check(firstWall.getWallAtEnd() == secondWall, "wall forward identity");
    check(secondWall.getWallAtStart() == firstWall, "wall cycle identity");
    check(firstWall.getPattern() != null, "wall pattern");
    check(firstWall.getLeftSideBaseboard() != null, "baseboard");
    check(home.getRooms().size() == 1, "rooms");
    check(home.getPolylines().size() == 1, "polylines");
    check(home.getPolylines().get(0).getDashPattern().length == 2, "dash pattern");
    check(home.getPolylines().get(0).getLevel() == home.getLevels().get(0), "polyline level");
    check(home.getDimensionLines().size() == 1, "dimensions");
    check(home.getDimensionLines().iterator().next().isVisibleIn3D(), "dimension 3d");
    check(home.getLabels().size() == 1, "labels");
    check("Label".equals(home.getLabels().iterator().next().getText()), "label text");

    System.out.println("7400:2:2:4:2:1:1:1:0");
  }

  private static void check(boolean condition, String label) {
    if (!condition) {
      throw new AssertionError(label);
    }
  }
}
