// Java compatibility gate for Rust-produced XML-only .sh3d archives.
import com.eteks.sweethome3d.io.ContentRecording;
import com.eteks.sweethome3d.io.DefaultHomeInputStream;
import com.eteks.sweethome3d.io.HomeXMLHandler;
import com.eteks.sweethome3d.model.Home;
import java.io.FileInputStream;

public final class OpenXmlOnlyHome {
  public static void main(String[] args) throws Exception {
    DefaultHomeInputStream input = new DefaultHomeInputStream(
        new FileInputStream(args[0]), ContentRecording.INCLUDE_ALL_CONTENT,
        new HomeXMLHandler(), null, false);
    try {
      Home home = input.readHome();
      System.out.println(home.getVersion() + ":" + home.getWalls().size()
          + ":" + home.getFurniture().size());
    } finally {
      input.close();
    }
  }
}
