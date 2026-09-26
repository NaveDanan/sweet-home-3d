package sh3d.plugin.tests;

import com.eteks.sweethome3d.model.Library;
import com.eteks.sweethome3d.plugin.PluginManager;
import java.io.File;
import java.net.URL;
import java.util.List;

public final class InspectApplicationPlugin {
  public static void main(String[] args) throws Exception {
    PluginManager manager = new PluginManager(new URL[] {
        new File(args[0]).toURI().toURL()
    });
    List<Library> libraries = manager.getPluginLibraries();
    if (libraries.size() != 1) {
      throw new AssertionError("Expected one plug-in, got " + libraries.size());
    }
    Library library = libraries.get(0);
    System.out.println(libraries.size() + ":" + library.getName() + ":"
        + library.getVersion() + ":" + library.getId());
  }
}
