package sh3d.io.tests;

import com.eteks.sweethome3d.io.HomeFileRecorder;
import com.eteks.sweethome3d.model.Home;

/** Opens a Rust archive through the original binary-default HomeFileRecorder. */
public final class OpenArchiveBinaryRecorder {
  public static void main(String[] args) throws Exception {
    Home home = new HomeFileRecorder().readHome(args[0]);
    System.out.println(home.getVersion() + ":" + home.getWalls().size()
        + ":" + home.getFurniture().size());
  }
}
