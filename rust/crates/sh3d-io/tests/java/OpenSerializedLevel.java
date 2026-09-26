package sh3d.io.tests;

import com.eteks.sweethome3d.model.Level;
import java.io.FileInputStream;
import java.io.ObjectInputStream;

/** Reads the standalone Rust-built Level graph with the original classes. */
public final class OpenSerializedLevel {
  public static void main(String[] args) throws Exception {
    ObjectInputStream input = new ObjectInputStream(new FileInputStream(args[0]));
    Level level;
    try {
      level = (Level)input.readObject();
    } finally {
      input.close();
    }
    System.out.println(level.getId() + "|" + level.getName()
        + "|" + level.getElevation() + "|" + level.getElevationIndex()
        + "|" + level.getFloorThickness() + "|" + level.getHeight()
        + "|" + level.isViewable() + "|" + level.isVisible()
        + "|" + level.getBackgroundImage() + "|" + level.getPropertyNames().size()
        + "|" + level.getProperty("owner"));
  }
}
