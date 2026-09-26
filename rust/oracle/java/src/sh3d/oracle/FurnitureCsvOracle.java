/*
 * Sweet Home 3D furniture CSV reference oracle.
 * GPL-2.0-or-later, consistently with Sweet Home 3D.
 */
package sh3d.oracle;

import java.io.File;
import java.io.FileOutputStream;

import com.eteks.sweethome3d.io.DefaultUserPreferences;
import com.eteks.sweethome3d.io.HomeFileRecorder;
import com.eteks.sweethome3d.model.Home;
import com.eteks.sweethome3d.model.LengthUnit;
import com.eteks.sweethome3d.swing.FurnitureTable;
import com.eteks.sweethome3d.viewcontroller.ExportableView;

/** Writes the exact bytes produced by FurnitureTable.exportData. */
public final class FurnitureCsvOracle {
  private FurnitureCsvOracle() {
  }

  public static void main(String[] args) {
    if (args.length != 3) {
      System.err.println("Usage: FurnitureCsvOracle <home.sh3d> <output.csv> <CENTIMETER|INCH|FOOT_DECIMALS>");
      System.exit(2);
    }
    try {
      File input = new File(args[0]);
      File output = new File(args[1]);
      DefaultUserPreferences preferences = new DefaultUserPreferences();
      preferences.setUnit(LengthUnit.valueOf(args[2]));
      Home home = new HomeFileRecorder(
          0, false, preferences, false, true, false).readHome(input.getAbsolutePath());
      FurnitureTable table = new FurnitureTable(home, preferences);
      FileOutputStream stream = new FileOutputStream(output);
      try {
        table.exportData(stream, ExportableView.FormatType.CSV, null);
      } finally {
        stream.close();
      }
      System.out.println(output.length());
    } catch (Exception ex) {
      ex.printStackTrace(System.err);
      System.exit(1);
    }
  }
}
