package sh3d.io.tests;

import com.eteks.sweethome3d.model.Home;
import java.io.FileInputStream;
import java.io.ObjectInputStream;

/** Minimal oracle proving a Rust-rewritten raw Home stream is Java-readable. */
public final class OpenSerializedHome {
  public static void main(String[] args) throws Exception {
    ObjectInputStream input = new ObjectInputStream(new FileInputStream(args[0]));
    Home home;
    try {
      home = (Home)input.readObject();
    } finally {
      input.close();
    }
    System.out.println(home.getVersion() + ":" + home.getWalls().size()
        + ":" + home.getFurniture().size());
  }
}
