package sh3d.io.tests;

import com.eteks.sweethome3d.model.HomePrint;
import java.io.FileInputStream;
import java.io.ObjectInputStream;

/** Reads the standalone Rust-built HomePrint graph with the original classes. */
public final class OpenSerializedHomePrint {
  public static void main(String[] args) throws Exception {
    ObjectInputStream input = new ObjectInputStream(new FileInputStream(args[0]));
    HomePrint print;
    try {
      print = (HomePrint)input.readObject();
    } finally {
      input.close();
    }
    System.out.println(print.getPaperOrientation() + "|" + print.getPaperWidth()
        + "|" + print.getPaperHeight() + "|" + print.getPaperTopMargin()
        + "|" + print.getPaperLeftMargin() + "|" + print.getPaperBottomMargin()
        + "|" + print.getPaperRightMargin() + "|" + print.isFurniturePrinted()
        + "|" + print.isPlanPrinted() + "|" + print.isView3DPrinted()
        + "|" + print.getPlanScale() + "|" + print.getHeaderFormat()
        + "|" + print.getFooterFormat() + "|" + print.getPrintedLevels());
  }
}
