import java.awt.Font;
import java.awt.FontMetrics;
import java.awt.Graphics2D;
import java.awt.image.BufferedImage;

/** One-shot source oracle for the fixed Windows Basic-LAF profile in Rust tests. */
public final class TahomaMetricsOracle {
  public static void main(String[] args) {
    BufferedImage image = new BufferedImage(1, 1, BufferedImage.TYPE_INT_ARGB);
    Graphics2D graphics = image.createGraphics();
    String samples = "Room 12.34 m²|3'8⅜\"|Tahoma|North|1,000'|\u215b¼⅜½⅝¾⅞";
    for (int style : new int[] {Font.PLAIN, Font.BOLD, Font.ITALIC, Font.BOLD | Font.ITALIC}) {
      for (float size : new float[] {11, 13, 17, 18, 22, 24, 1000, 10000}) {
        Font font = new Font("Tahoma", style, 1).deriveFont(size);
        FontMetrics metrics = graphics.getFontMetrics(font);
        System.out.println("style=" + style + " size=" + size
            + " ascent=" + metrics.getAscent() + " descent=" + metrics.getDescent()
            + " leading=" + metrics.getLeading() + " height=" + metrics.getHeight());
        for (String sample : samples.split("\\|")) {
          System.out.println("  " + sample + "=" + metrics.getStringBounds(sample, graphics).getWidth()
              + " glyph=" + font.createGlyphVector(graphics.getFontRenderContext(), sample)
                  .getLogicalBounds().getWidth());
        }
        if ((size == 11 || size == 18 || size == 24)
            && (style == Font.PLAIN || style == Font.BOLD)) {
          StringBuilder characters = new StringBuilder();
          for (int character = 32; character <= 126; character++) characters.append((char)character);
          characters.append("\u00b2\u215b\u00bc\u215c\u00bd\u215d\u00be\u215e");
          java.awt.font.GlyphVector vector = font.createGlyphVector(
              graphics.getFontRenderContext(), characters.toString());
          StringBuilder positions = new StringBuilder("  glyphAdvances=");
          for (int i = 0; i < vector.getNumGlyphs(); i++) {
            if (i > 0) positions.append(',');
            positions.append((int)(vector.getGlyphPosition(i + 1).getX()
                - vector.getGlyphPosition(i).getX()));
          }
          System.out.println(positions);
        }
        if (size == 10000) {
          StringBuilder advances = new StringBuilder("  advances=");
          for (int character = 32; character <= 126; character++) {
            if (character > 32) advances.append(',');
            advances.append((int)metrics.getStringBounds(
                Character.toString((char)character), graphics).getWidth());
          }
          for (char character : new char[] {'\u00b2', '\u215b', '\u00bc', '\u215c', '\u00bd', '\u215d', '\u00be', '\u215e'}) {
            advances.append(',').append((int)metrics.getStringBounds(
                Character.toString(character), graphics).getWidth());
          }
          System.out.println(advances);
        }
      }
    }
    graphics.dispose();
  }
}
