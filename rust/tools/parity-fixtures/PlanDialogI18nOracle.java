import java.io.FileOutputStream;
import java.io.OutputStreamWriter;
import java.io.PrintWriter;
import java.nio.charset.StandardCharsets;
import java.util.Locale;
import java.util.ResourceBundle;
import javax.swing.UIManager;

public final class PlanDialogI18nOracle {
  private static final String[] LANGUAGES = {
      "bg", "cs", "de", "el", "en", "es", "fr", "it", "ja", "hu", "nl", "pl",
      "pt", "pt_BR", "ru", "sv", "vi", "zh_CN", "zh_TW"
  };

  private static String value(ResourceBundle bundle, String key) {
    return bundle.getString(key).replace('\t', ' ').replace('\n', ' ');
  }

  private static String plainValue(ResourceBundle bundle, String key) {
    return value(bundle, key).replaceAll("<[^>]*>", " ").trim().replaceAll("\\s+", " ");
  }

  private static Locale locale(String language) {
    String[] parts = language.split("_", 2);
    return new Locale(parts[0], parts.length == 2 ? parts[1] : "US");
  }

  public static void main(String[] args) throws Exception {
    PrintWriter output = args.length == 0
        ? new PrintWriter(new OutputStreamWriter(System.out, StandardCharsets.UTF_8), true)
        : new PrintWriter(new OutputStreamWriter(
            new FileOutputStream(args[0]), StandardCharsets.UTF_8));
    for (String language : LANGUAGES) {
      Locale locale = locale(language);
      Locale.setDefault(locale);
      ResourceBundle swing = ResourceBundle.getBundle(
          "com.eteks.sweethome3d.swing.package", locale);
      ResourceBundle controllers = ResourceBundle.getBundle(
          "com.eteks.sweethome3d.viewcontroller.package", locale);
      ResourceBundle units = ResourceBundle.getBundle(
          "com.eteks.sweethome3d.model.LengthUnit", locale);
      String[] fields = {
          "locale",
          language,
          value(swing, "CompassPanel.compass.title"),
          value(swing, "WallPanel.wall.title"),
          value(swing, "RoomPanel.room.title"),
          value(swing, "PolylinePanel.polyline.title"),
          value(swing, "DimensionLinePanel.dimensionLineModification.title"),
          value(swing, "LabelPanel.labelModification.title"),
          value(swing, "LabelPanel.labelCreation.title"),
          value(swing, "Home3DAttributesPanel.home3DAttributes.title"),
          value(swing, "LevelPanel.level.title"),
          value(swing, "ObserverCameraPanel.observerCamera.title"),
          value(controllers, "BackgroundImageWizardController.wizard.title"),
          value(swing, "HomePane.SELECT_OBJECT_MENU.Name"),
          value(swing, "HomePane.selectObject.wall"),
          value(swing, "CompassPanel.xLabel.text")
              .replace("%s", value(units, "centimeterUnit")),
          value(swing, "CompassPanel.xLabel.mnemonic"),
          value(swing, "HomePane.MODIFY_WALL.Name"),
          value(swing, "HomePane.MODIFY_WALL.MnemonicKey"),
          value(swing, "HomePane.MODIFY_WALL.AcceleratorKey"),
          UIManager.getString("OptionPane.okButtonText", locale),
          UIManager.getString("OptionPane.cancelButtonText", locale),
          value(swing, "HomePane.NoStoredPointOfView"),
          value(swing, "HomePane.showStoreCameraDialog.title"),
          value(swing, "HomePane.showStoreCameraDialog.message"),
          value(swing, "HomePane.showDeletedCamerasDialog.title"),
          value(swing, "HomePane.showDeletedCamerasDialog.message"),
          plainValue(swing, "HomePane.confirmDeleteCameras.message"),
          value(swing, "HomePane.confirmDeleteCameras.delete"),
          value(swing, "HomePane.confirmDeleteCameras.cancel")
      };
      output.println(String.join("\t", fields));
    }
    if (args.length == 0) {
      output.flush();
    } else {
      output.close();
    }
  }
}
