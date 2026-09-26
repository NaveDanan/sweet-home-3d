import java.awt.image.BufferedImage;
import java.io.File;
import javax.imageio.IIOImage;
import javax.imageio.ImageIO;
import javax.imageio.ImageTypeSpecifier;
import javax.imageio.ImageWriteParam;
import javax.imageio.ImageWriter;
import javax.imageio.metadata.IIOMetadata;
import javax.imageio.metadata.IIOMetadataNode;
import javax.imageio.stream.ImageOutputStream;
import org.w3c.dom.Node;
import org.w3c.dom.NodeList;

/** Independent bundled-JDK fixture generator; it deliberately does not use the production helper. */
public final class ImageIoJpegOracle {
  private static final int DEFAULT = 0;
  private static final int COMMENT = 1;
  private static final int STRIP_JFIF = 2;
  private static final int DENSITY = 3;

  public static void main(String[] args) throws Exception {
    if (args.length != 1 || !"1.8.0_502".equals(System.getProperty("java.version"))) {
      throw new IllegalStateException("fixtures require bundled JDK 1.8.0_502");
    }
    File output = new File(args[0]);
    if (!output.isDirectory() && !output.mkdirs()) {
      throw new IllegalStateException("can't create " + output);
    }

    writeDefault(new File(output, "black-1x1-default.jpg"), solid(1, 1, 0x000000));
    writeDefault(
        new File(output, "adversarial-3x2-default.jpg"),
        image(3, 2, new int[] {0xff0000, 0x00ff00, 0x0000ff, 0xffffff, 0x000000, 0x7f81fe}));
    writeDefault(new File(output, "transparent-5x3-default.jpg"), transparentFlattened());

    BufferedImage checker = checker(7, 5);
    write(
        new File(output, "checker-7x5-quality25.jpg"), checker, 25, -1, 0, DEFAULT, null);
    write(
        new File(output, "checker-7x5-quality90.jpg"), checker, 90, -1, 0, DEFAULT, null);
    write(
        new File(output, "gradient-16x8-quality100.jpg"),
        gradient(16, 8),
        100,
        -1,
        0,
        DEFAULT,
        null);
    write(
        new File(output, "gradient-9x7-progressive.jpg"),
        gradient(9, 7),
        -1,
        1,
        0,
        DEFAULT,
        null);
    write(
        new File(output, "gradient-9x7-sequential.jpg"),
        gradient(9, 7),
        -1,
        0,
        0,
        DEFAULT,
        null);
    write(
        new File(output, "checker-11x9-444.jpg"),
        checker(11, 9),
        75,
        0,
        1,
        DEFAULT,
        null);
    write(
        new File(output, "checker-11x9-422.jpg"),
        checker(11, 9),
        75,
        0,
        2,
        DEFAULT,
        null);
    write(
        new File(output, "checker-11x9-420.jpg"),
        checker(11, 9),
        75,
        0,
        3,
        DEFAULT,
        null);
    write(
        new File(output, "gradient-8x6-comment.jpg"),
        gradient(8, 6),
        80,
        0,
        0,
        COMMENT,
        "Sweet Home 3D r9047".getBytes("US-ASCII"));
    write(
        new File(output, "gradient-8x6-no-jfif.jpg"),
        gradient(8, 6),
        80,
        0,
        0,
        STRIP_JFIF,
        null);
    write(
        new File(output, "gradient-8x6-density300dpi.jpg"),
        gradient(8, 6),
        80,
        0,
        0,
        DENSITY,
        new byte[] {1, 1, 44, 1, 44});
  }

  private static void writeDefault(File file, BufferedImage image) throws Exception {
    if (!ImageIO.write(image, "JPEG", file)) {
      throw new IllegalStateException("no JPEG writer");
    }
  }

  private static void write(
      File file,
      BufferedImage image,
      int quality,
      int progressive,
      int subsampling,
      int metadataMode,
      byte[] metadataBytes)
      throws Exception {
    ImageWriter writer = ImageIO.getImageWritersByFormatName("JPEG").next();
    ImageWriteParam param = writer.getDefaultWriteParam();
    if (quality >= 0) {
      param.setCompressionMode(ImageWriteParam.MODE_EXPLICIT);
      param.setCompressionQuality(quality / 100f);
    }
    if (progressive >= 0) {
      param.setProgressiveMode(
          progressive == 1 ? ImageWriteParam.MODE_DEFAULT : ImageWriteParam.MODE_DISABLED);
    }
    IIOMetadata metadata = null;
    if (subsampling != 0 || metadataMode != DEFAULT) {
      metadata =
          writer.getDefaultImageMetadata(
              ImageTypeSpecifier.createFromRenderedImage(image), param);
      updateMetadata(metadata, subsampling, metadataMode, metadataBytes);
    }
    ImageOutputStream output = ImageIO.createImageOutputStream(file);
    try {
      writer.setOutput(output);
      writer.write(null, new IIOImage(image, null, metadata), param);
    } finally {
      output.close();
      writer.dispose();
    }
  }

  private static void updateMetadata(
      IIOMetadata metadata, int subsampling, int metadataMode, byte[] metadataBytes)
      throws Exception {
    String format = metadata.getNativeMetadataFormatName();
    IIOMetadataNode root = (IIOMetadataNode)metadata.getAsTree(format);
    if (subsampling != 0) {
      NodeList components = root.getElementsByTagName("componentSpec");
      int yH = subsampling == 1 ? 1 : 2;
      int yV = subsampling == 3 ? 2 : 1;
      for (int index = 0; index < components.getLength(); index++) {
        IIOMetadataNode component = (IIOMetadataNode)components.item(index);
        component.setAttribute("HsamplingFactor", Integer.toString(index == 0 ? yH : 1));
        component.setAttribute("VsamplingFactor", Integer.toString(index == 0 ? yV : 1));
      }
    }
    if (metadataMode == COMMENT) {
      IIOMetadataNode markerSequence =
          (IIOMetadataNode)root.getElementsByTagName("markerSequence").item(0);
      IIOMetadataNode comment = new IIOMetadataNode("com");
      comment.setUserObject(metadataBytes);
      markerSequence.appendChild(comment);
    } else if (metadataMode == STRIP_JFIF) {
      NodeList jfif = root.getElementsByTagName("app0JFIF");
      for (int index = jfif.getLength() - 1; index >= 0; index--) {
        Node node = jfif.item(index);
        node.getParentNode().removeChild(node);
      }
    } else if (metadataMode == DENSITY) {
      IIOMetadataNode jfif =
          (IIOMetadataNode)root.getElementsByTagName("app0JFIF").item(0);
      jfif.setAttribute("resUnits", Integer.toString(metadataBytes[0] & 0xff));
      jfif.setAttribute(
          "Xdensity",
          Integer.toString(((metadataBytes[1] & 0xff) << 8) | (metadataBytes[2] & 0xff)));
      jfif.setAttribute(
          "Ydensity",
          Integer.toString(((metadataBytes[3] & 0xff) << 8) | (metadataBytes[4] & 0xff)));
    }
    metadata.setFromTree(format, root);
  }

  private static BufferedImage solid(int width, int height, int rgb) {
    int[] pixels = new int[width * height];
    java.util.Arrays.fill(pixels, rgb);
    return image(width, height, pixels);
  }

  private static BufferedImage checker(int width, int height) {
    int[] pixels = new int[width * height];
    for (int y = 0; y < height; y++) {
      for (int x = 0; x < width; x++) {
        pixels[y * width + x] =
            ((x + y) & 1) == 0
                ? ((x * 37 & 0xff) << 16) | 0x00ff
                : 0xff0000 | ((y * 53 & 0xff) << 8);
      }
    }
    return image(width, height, pixels);
  }

  private static BufferedImage gradient(int width, int height) {
    int[] pixels = new int[width * height];
    for (int y = 0; y < height; y++) {
      for (int x = 0; x < width; x++) {
        pixels[y * width + x] =
            ((x * 255 / Math.max(1, width - 1)) << 16)
                | ((y * 255 / Math.max(1, height - 1)) << 8)
                | ((x * 29 + y * 47) & 0xff);
      }
    }
    return image(width, height, pixels);
  }

  private static BufferedImage transparentFlattened() {
    int width = 5;
    int height = 3;
    int[] pixels = new int[width * height];
    for (int index = 0; index < pixels.length; index++) {
      int red = index * 31 & 0xff;
      int green = 255 - index * 17 & 0xff;
      int blue = index * 73 & 0xff;
      int alpha = index * 19 & 0xff;
      red = (red * alpha + 127) / 255;
      green = (green * alpha + 127) / 255;
      blue = (blue * alpha + 127) / 255;
      pixels[index] = (red << 16) | (green << 8) | blue;
    }
    return image(width, height, pixels);
  }

  private static BufferedImage image(int width, int height, int[] pixels) {
    BufferedImage image = new BufferedImage(width, height, BufferedImage.TYPE_INT_RGB);
    image.setRGB(0, 0, width, height, pixels, 0, width);
    return image;
  }
}
