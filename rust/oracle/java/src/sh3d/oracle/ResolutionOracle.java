package sh3d.oracle;

import com.eteks.sweethome3d.swing.SwingTools;
import java.lang.reflect.Method;
import javax.swing.UIManager;

/** Prints the source UI scale inputs used by PlanComponent on this host. */
public final class ResolutionOracle {
  public static void main(String[] args) throws Exception {
    UIManager.setLookAndFeel(UIManager.getSystemLookAndFeelClassName());
    Method update = SwingTools.class.getDeclaredMethod("updateComponentDefaults");
    update.setAccessible(true);
    update.invoke(null);
    System.out.println("resolutionScale=" + SwingTools.getResolutionScale());
    System.out.println("panelFont=" + UIManager.getFont("Panel.font"));
  }
}
