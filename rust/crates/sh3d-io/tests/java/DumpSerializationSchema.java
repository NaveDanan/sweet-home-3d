package sh3d.io.tests;

import com.eteks.sweethome3d.model.HomePrint;
import com.eteks.sweethome3d.model.HomeObject;
import com.eteks.sweethome3d.model.Level;
import com.eteks.sweethome3d.model.Camera;
import com.eteks.sweethome3d.model.ObserverCamera;
import com.eteks.sweethome3d.model.Home;
import com.eteks.sweethome3d.model.HomeEnvironment;
import com.eteks.sweethome3d.model.Compass;
import com.eteks.sweethome3d.model.AspectRatio;
import java.io.ObjectStreamClass;
import java.io.ObjectStreamField;
import java.util.TimeZone;
import java.util.SimpleTimeZone;
import java.util.HashMap;
import java.math.BigDecimal;
import java.math.BigInteger;
import java.net.URL;

/** Development oracle for source-derived Java serialization descriptors. */
public final class DumpSerializationSchema {
  public static void main(String[] args) throws Exception {
    String[] additionalClasses = {
        "com.eteks.sweethome3d.model.HomePieceOfFurniture",
        "com.eteks.sweethome3d.model.HomeDoorOrWindow",
        "com.eteks.sweethome3d.model.HomeLight",
        "com.eteks.sweethome3d.model.HomeShelfUnit",
        "com.eteks.sweethome3d.model.HomeFurnitureGroup",
        "com.eteks.sweethome3d.model.Wall",
        "com.eteks.sweethome3d.model.Room",
        "com.eteks.sweethome3d.model.Polyline",
        "com.eteks.sweethome3d.model.DimensionLine",
        "com.eteks.sweethome3d.model.Label",
        "com.eteks.sweethome3d.model.HomeTexture",
        "com.eteks.sweethome3d.model.Baseboard",
        "com.eteks.sweethome3d.model.BackgroundImage",
        "com.eteks.sweethome3d.model.TextStyle",
        "com.eteks.sweethome3d.model.TextStyle$Alignment",
        "com.eteks.sweethome3d.model.HomeMaterial",
        "com.eteks.sweethome3d.model.Transformation",
        "com.eteks.sweethome3d.model.Sash",
        "com.eteks.sweethome3d.model.LightSource",
        "com.eteks.sweethome3d.model.BoxBounds",
        "com.eteks.sweethome3d.io.DefaultPatternTexture",
        "com.eteks.sweethome3d.tools.URLContent",
        "[F",
        "[[F",
        "[Ljava.lang.String;",
        "[Lcom.eteks.sweethome3d.model.HomeMaterial;",
        "[Lcom.eteks.sweethome3d.model.Transformation;",
        "[Lcom.eteks.sweethome3d.model.Sash;",
        "[Lcom.eteks.sweethome3d.model.LightSource;",
        "[Lcom.eteks.sweethome3d.model.BoxBounds;",
        "[B"
    };
    Class<?>[] baseClasses = {
        HomePrint.class,
        HomePrint.PaperOrientation.class,
        Level.class,
        HomeObject.class,
        Camera.class,
        Camera.Lens.class,
        ObserverCamera.class,
        Home.class,
        HomeEnvironment.class,
        HomeEnvironment.DrawingMode.class,
        AspectRatio.class,
        Compass.class,
        TimeZone.class,
        SimpleTimeZone.class,
        HashMap.class,
        Class.forName("java.util.Collections$SingletonMap"),
        Enum.class,
        Float.class,
        Integer.class,
        Long.class,
        Number.class
    };
    Class<?>[] classes = new Class<?>[baseClasses.length + additionalClasses.length + 5];
    System.arraycopy(baseClasses, 0, classes, 0, baseClasses.length);
    int next = baseClasses.length;
    classes[next++] = BigDecimal.class;
    classes[next++] = BigInteger.class;
    classes[next++] = URL.class;
    classes[next++] = byte[].class;
    classes[next++] = String[].class;
    for (String className : additionalClasses) {
      classes[next++] = Class.forName(className);
    }
    for (Class<?> type : classes) {
      ObjectStreamClass descriptor = ObjectStreamClass.lookup(type);
      System.out.println(type.getName() + "|" + descriptor.getSerialVersionUID()
          + "|super=" + (type.getSuperclass() != null ? type.getSuperclass().getName() : "null"));
      for (ObjectStreamField field : descriptor.getFields()) {
        System.out.println("  " + field.getTypeCode() + "|" + field.getName()
            + "|" + field.getTypeString());
      }
    }
  }
}
