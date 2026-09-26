// Test-fixture generator. Run with the official Sweet Home 3D classes.
// Its output is consumed by the Rust Home.xml decoder tests; it is not part of
// the Rust implementation or required at test runtime.
import com.eteks.sweethome3d.io.DefaultHomeInputStream;
import com.eteks.sweethome3d.io.HomeXMLExporter;
import com.eteks.sweethome3d.io.XMLWriter;
import com.eteks.sweethome3d.model.Home;
import java.io.IOException;
import java.io.FileInputStream;
import java.io.FileOutputStream;

public final class ExportHomeXml {
  public static void main(String[] args) throws Exception {
    DefaultHomeInputStream input = new DefaultHomeInputStream(new FileInputStream(args[0]));
    Home home;
    try {
      home = input.readHome();
    } finally {
      input.close();
    }

    XMLWriter output = new XMLWriter(new FileOutputStream(args[1]));
    try {
      // The stock exporter upgrades Home.version as a save side effect. The
      // oracle snapshot must retain the source fixture's version instead.
      new HomeXMLExporter() {
        @Override
        protected void writeAttributes(XMLWriter writer, Home value) throws IOException {
          writer.writeAttribute("version", String.valueOf(value.getVersion()));
          writer.writeAttribute("name", value.getName(), null);
          writer.writeAttribute("camera",
              value.getCamera() == value.getObserverCamera() ? "observerCamera" : "topCamera");
          writer.writeAttribute("selectedLevel", getId(value.getSelectedLevel()), null);
          writer.writeFloatAttribute("wallHeight", value.getWallHeight());
          writer.writeBooleanAttribute("basePlanLocked", value.isBasePlanLocked(), false);
          if (value.getFurnitureSortedPropertyName() != null) {
            writer.writeAttribute("furnitureSortedProperty", value.getFurnitureSortedPropertyName());
          }
          writer.writeBooleanAttribute(
              "furnitureDescendingSorted", value.isFurnitureDescendingSorted(), false);
        }
      }.writeElement(output, home);
    } finally {
      output.close();
    }
  }
}
