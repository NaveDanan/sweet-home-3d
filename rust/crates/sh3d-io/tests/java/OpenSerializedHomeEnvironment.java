package sh3d.io.tests;

import com.eteks.sweethome3d.model.HomeEnvironment;
import java.io.FileInputStream;
import java.io.ObjectInputStream;

/** Reads the standalone Rust-built HomeEnvironment with original classes. */
public final class OpenSerializedHomeEnvironment {
  public static void main(String[] args) throws Exception {
    ObjectInputStream input = new ObjectInputStream(new FileInputStream(args[0]));
    HomeEnvironment environment;
    try {
      environment = (HomeEnvironment)input.readObject();
    } finally {
      input.close();
    }
    System.out.println(environment.getId()
        + "|" + environment.isObserverCameraElevationAdjusted()
        + "|" + Integer.toHexString(environment.getGroundColor())
        + "|" + environment.getGroundTexture()
        + "|" + environment.isBackgroundImageVisibleOnGround3D()
        + "|" + Integer.toHexString(environment.getSkyColor())
        + "|" + environment.getSkyTexture()
        + "|" + Integer.toHexString(environment.getLightColor())
        + "|" + Integer.toHexString(environment.getCeillingLightColor())
        + "|" + environment.getWallsAlpha()
        + "|" + environment.getDrawingMode()
        + "|" + environment.getSubpartSizeUnderLight()
        + "|" + environment.isAllLevelsVisible()
        + "|" + environment.getPhotoWidth() + "x" + environment.getPhotoHeight()
        + "|" + environment.getPhotoAspectRatio() + "|" + environment.getPhotoQuality()
        + "|" + environment.getVideoWidth() + "|" + environment.getVideoAspectRatio()
        + "|" + environment.getVideoQuality() + "|" + environment.getVideoSpeed()
        + "|" + environment.getVideoFrameRate() + "|" + environment.getVideoCameraPath().size()
        + "|" + (environment.getVideoCameraPath().isEmpty() ? "empty"
            : environment.getVideoCameraPath().get(0).getClass().getSimpleName()
                + ":" + environment.getVideoCameraPath().get(0).getLens())
        + "|" + environment.getPropertyNames().size()
        + "|" + environment.getProperty("alpha") + ":"
        + environment.getProperty("middle") + ":" + environment.getProperty("omega"));
  }
}
