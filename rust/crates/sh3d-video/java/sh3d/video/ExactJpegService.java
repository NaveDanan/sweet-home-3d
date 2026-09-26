package sh3d.video;

import java.awt.image.BufferedImage;
import java.io.ByteArrayOutputStream;
import java.io.DataInputStream;
import java.io.DataOutputStream;
import java.io.EOFException;
import java.nio.charset.Charset;
import java.security.MessageDigest;
import java.util.Iterator;
import javax.imageio.IIOImage;
import javax.imageio.ImageIO;
import javax.imageio.ImageTypeSpecifier;
import javax.imageio.ImageWriteParam;
import javax.imageio.ImageWriter;
import javax.imageio.metadata.IIOMetadata;
import javax.imageio.metadata.IIOMetadataNode;
import javax.imageio.spi.ImageWriterSpi;
import javax.imageio.stream.ImageOutputStream;
import org.w3c.dom.Node;
import org.w3c.dom.NodeList;

public final class ExactJpegService {
  private static final int ENCODE = 1;
  private static final int SHUTDOWN = -1;
  private static final int TOKEN_BYTES = 32;
  private static final Charset UTF8 = Charset.forName("UTF-8");
  private static final Charset ASCII = Charset.forName("US-ASCII");

  private final DataInputStream input = new DataInputStream(System.in);
  private final DataOutputStream output = new DataOutputStream(System.out);
  private final byte[] token;
  private final int maxInputBytes;
  private final int maxOutputBytes;
  private final ImageWriter writer;

  private ExactJpegService(int maxInputBytes, int maxOutputBytes) throws Exception {
    this.maxInputBytes = maxInputBytes;
    this.maxOutputBytes = maxOutputBytes;
    this.token = decodeHex(System.getenv("SH3D_JPEG_CAPABILITY"));
    if (this.token.length != TOKEN_BYTES) {
      throw new IllegalArgumentException("missing JPEG capability");
    }
    Iterator<ImageWriter> writers = ImageIO.getImageWritersByFormatName("JPEG");
    if (!writers.hasNext()) {
      throw new IllegalStateException("no ImageIO JPEG writer");
    }
    this.writer = writers.next();
  }

  public static void main(String[] args) throws Exception {
    if (args.length != 3 || Integer.parseInt(args[0]) != 1) {
      throw new IllegalArgumentException("unsupported protocol");
    }
    ExactJpegService service =
        new ExactJpegService(Integer.parseInt(args[1]), Integer.parseInt(args[2]));
    service.writeStartup();
    service.run();
  }

  private void writeStartup() throws Exception {
    ImageWriterSpi provider = this.writer.getOriginatingProvider();
    ByteArrayOutputStream bytes = new ByteArrayOutputStream();
    DataOutputStream frame = new DataOutputStream(bytes);
    frame.writeByte(1);
    frame.write(this.token);
    writeString(frame, System.getProperty("java.version", ""));
    writeString(frame, this.writer.getClass().getName());
    writeString(frame, provider != null ? provider.getVendorName() : "");
    writeString(frame, provider != null ? provider.getVersion() : "");
    writeFrame(bytes.toByteArray());
  }

  private void run() throws Exception {
    try {
      while (true) {
        int frameLength;
        try {
          frameLength = this.input.readInt();
        } catch (EOFException ex) {
          return;
        }
        if (frameLength < 4 + TOKEN_BYTES || frameLength > this.maxInputBytes + 4096) {
          throw new IllegalArgumentException("request length limit");
        }
        byte[] frameBytes = new byte[frameLength];
        this.input.readFully(frameBytes);
        DataInputStream frame =
            new DataInputStream(new java.io.ByteArrayInputStream(frameBytes));
        int command = frame.readInt();
        byte[] requestToken = new byte[TOKEN_BYTES];
        frame.readFully(requestToken);
        if (!MessageDigest.isEqual(this.token, requestToken)) {
          throw new SecurityException("JPEG capability mismatch");
        }
        if (command == SHUTDOWN) {
          return;
        }
        if (command != ENCODE) {
          writeFailure("unknown command");
          continue;
        }
        try {
          byte[] jpeg = encode(frame);
          if (frame.available() != 0) {
            throw new IllegalArgumentException("trailing request bytes");
          }
          if (jpeg.length > this.maxOutputBytes) {
            throw new IllegalArgumentException("JPEG output limit");
          }
          ByteArrayOutputStream response = new ByteArrayOutputStream();
          DataOutputStream result = new DataOutputStream(response);
          result.writeByte(1);
          writeBytes(result, jpeg);
          writeFrame(response.toByteArray());
        } catch (Throwable error) {
          writeFailure(error.getClass().getName() + ": " + safeMessage(error));
        }
      }
    } finally {
      this.writer.dispose();
    }
  }

  private byte[] encode(DataInputStream frame) throws Exception {
    int width = frame.readInt();
    int height = frame.readInt();
    int quality = frame.readInt();
    int progressive = frame.readInt();
    int subsampling = frame.readInt();
    int metadataMode = frame.readInt();
    byte[] metadataBytes = readBytes(frame, 65000);
    byte[] rgb = readBytes(frame, this.maxInputBytes);
    if (width <= 0 || height <= 0) {
      throw new IllegalArgumentException("invalid dimensions");
    }
    long pixelCount = (long)width * (long)height;
    if (pixelCount > Integer.MAX_VALUE || rgb.length != pixelCount * 3L) {
      throw new IllegalArgumentException("invalid RGB byte count");
    }
    BufferedImage image = new BufferedImage(width, height, BufferedImage.TYPE_INT_RGB);
    int offset = 0;
    for (int y = 0; y < height; y++) {
      for (int x = 0; x < width; x++) {
        int value =
            ((rgb[offset] & 0xff) << 16)
                | ((rgb[offset + 1] & 0xff) << 8)
                | (rgb[offset + 2] & 0xff);
        image.setRGB(x, y, value);
        offset += 3;
      }
    }

    boolean exactDefault =
        quality < 0 && progressive < 0 && subsampling == 0 && metadataMode == 0;
    ByteArrayOutputStream bytes = new ByteArrayOutputStream();
    ImageOutputStream imageOutput = ImageIO.createImageOutputStream(bytes);
    if (imageOutput == null) {
      throw new IllegalStateException("could not create ImageOutputStream");
    }
    try {
      this.writer.setOutput(imageOutput);
      if (exactDefault) {
        this.writer.write(image);
      } else {
        ImageWriteParam param = this.writer.getDefaultWriteParam();
        if (quality >= 0) {
          if (!param.canWriteCompressed()) {
            throw new IllegalStateException("JPEG writer cannot set compression");
          }
          param.setCompressionMode(ImageWriteParam.MODE_EXPLICIT);
          param.setCompressionQuality(quality / 100f);
        }
        if (progressive >= 0) {
          if (!param.canWriteProgressive()) {
            throw new IllegalStateException("JPEG writer cannot set progressive mode");
          }
          param.setProgressiveMode(
              progressive == 1 ? ImageWriteParam.MODE_DEFAULT : ImageWriteParam.MODE_DISABLED);
        }
        ImageTypeSpecifier type = ImageTypeSpecifier.createFromRenderedImage(image);
        IIOMetadata metadata = null;
        if (subsampling != 0 || metadataMode != 0) {
          metadata = this.writer.getDefaultImageMetadata(type, param);
          updateMetadata(metadata, subsampling, metadataMode, metadataBytes);
        }
        this.writer.write(null, new IIOImage(image, null, metadata), param);
      }
      imageOutput.flush();
    } finally {
      imageOutput.close();
      this.writer.reset();
    }
    return bytes.toByteArray();
  }

  private static void updateMetadata(
      IIOMetadata metadata, int subsampling, int metadataMode, byte[] metadataBytes)
      throws Exception {
    String format = metadata.getNativeMetadataFormatName();
    IIOMetadataNode root = (IIOMetadataNode)metadata.getAsTree(format);
    if (subsampling != 0) {
      NodeList components = root.getElementsByTagName("componentSpec");
      if (components.getLength() < 3) {
        throw new IllegalStateException("JPEG metadata has no component sampling");
      }
      int yH = subsampling == 1 ? 1 : 2;
      int yV = subsampling == 3 ? 2 : 1;
      for (int index = 0; index < components.getLength(); index++) {
        IIOMetadataNode component = (IIOMetadataNode)components.item(index);
        component.setAttribute("HsamplingFactor", Integer.toString(index == 0 ? yH : 1));
        component.setAttribute("VsamplingFactor", Integer.toString(index == 0 ? yV : 1));
      }
    }
    if (metadataMode == 1) {
      IIOMetadataNode markerSequence =
          (IIOMetadataNode)root.getElementsByTagName("markerSequence").item(0);
      IIOMetadataNode com = new IIOMetadataNode("com");
      com.setUserObject(metadataBytes);
      markerSequence.appendChild(com);
    } else if (metadataMode == 2) {
      NodeList jfif = root.getElementsByTagName("app0JFIF");
      for (int index = jfif.getLength() - 1; index >= 0; index--) {
        Node node = jfif.item(index);
        node.getParentNode().removeChild(node);
      }
    } else if (metadataMode == 3) {
      if (metadataBytes.length != 5) {
        throw new IllegalArgumentException("invalid JFIF density");
      }
      IIOMetadataNode jfif =
          (IIOMetadataNode)root.getElementsByTagName("app0JFIF").item(0);
      if (jfif == null) {
        throw new IllegalStateException("JPEG metadata has no JFIF marker");
      }
      int unit = metadataBytes[0] & 0xff;
      int xDensity = ((metadataBytes[1] & 0xff) << 8) | (metadataBytes[2] & 0xff);
      int yDensity = ((metadataBytes[3] & 0xff) << 8) | (metadataBytes[4] & 0xff);
      jfif.setAttribute("resUnits", Integer.toString(unit));
      jfif.setAttribute("Xdensity", Integer.toString(xDensity));
      jfif.setAttribute("Ydensity", Integer.toString(yDensity));
    } else if (metadataMode != 0) {
      throw new IllegalArgumentException("unknown metadata mode");
    }
    metadata.setFromTree(format, root);
  }

  private void writeFailure(String message) throws Exception {
    ByteArrayOutputStream response = new ByteArrayOutputStream();
    DataOutputStream result = new DataOutputStream(response);
    result.writeByte(0);
    writeString(result, message);
    writeFrame(response.toByteArray());
  }

  private void writeFrame(byte[] bytes) throws Exception {
    if (bytes.length > this.maxOutputBytes) {
      throw new IllegalArgumentException("response output limit");
    }
    this.output.writeInt(bytes.length);
    this.output.write(bytes);
    this.output.flush();
  }

  private static byte[] readBytes(DataInputStream input, int limit) throws Exception {
    int length = input.readInt();
    if (length < 0 || length > limit) {
      throw new IllegalArgumentException("byte length limit");
    }
    byte[] bytes = new byte[length];
    input.readFully(bytes);
    return bytes;
  }

  private static void writeBytes(DataOutputStream output, byte[] bytes) throws Exception {
    output.writeInt(bytes.length);
    output.write(bytes);
  }

  private static void writeString(DataOutputStream output, String value) throws Exception {
    writeBytes(output, value.getBytes(UTF8));
  }

  private static byte[] decodeHex(String value) {
    if (value == null || (value.length() & 1) != 0) {
      return new byte[0];
    }
    byte[] bytes = new byte[value.length() / 2];
    for (int index = 0; index < bytes.length; index++) {
      int high = Character.digit(value.charAt(index * 2), 16);
      int low = Character.digit(value.charAt(index * 2 + 1), 16);
      if (high < 0 || low < 0) {
        return new byte[0];
      }
      bytes[index] = (byte)((high << 4) | low);
    }
    return bytes;
  }

  private static String safeMessage(Throwable error) {
    String message = error.getMessage();
    if (message == null) {
      return "";
    }
    return message.length() <= 4096 ? message : message.substring(0, 4096);
  }
}
