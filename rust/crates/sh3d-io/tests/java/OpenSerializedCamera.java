package sh3d.io.tests;

import com.eteks.sweethome3d.model.Camera;
import com.eteks.sweethome3d.model.ObserverCamera;
import java.io.FileInputStream;
import java.io.ObjectInputStream;

/** Reads a standalone Rust-built Camera graph with the original classes. */
public final class OpenSerializedCamera {
  public static void main(String[] args) throws Exception {
    ObjectInputStream input = new ObjectInputStream(new FileInputStream(args[0]));
    Camera camera;
    try {
      camera = (Camera)input.readObject();
    } finally {
      input.close();
    }
    System.out.println(camera.getClass().getSimpleName() + "|" + camera.getId()
        + "|" + camera.getName() + "|" + camera.getX() + "|" + camera.getY()
        + "|" + camera.getZ() + "|" + camera.getYaw() + "|" + camera.getPitch()
        + "|" + camera.getFieldOfView() + "|" + camera.getTime()
        + "|" + camera.getLens() + "|" + camera.getRenderer()
        + "|" + (camera instanceof ObserverCamera
            ? ((ObserverCamera)camera).isFixedSize() : "not-observer")
        + "|" + camera.getPropertyNames().size()
        + "|" + camera.getProperty("alpha") + ":" + camera.getProperty("omega"));
  }
}
