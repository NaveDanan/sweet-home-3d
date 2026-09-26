package sh3d.i18n;

import java.io.BufferedInputStream;
import java.io.BufferedOutputStream;
import java.io.DataInputStream;
import java.io.DataOutputStream;
import java.io.EOFException;
import java.nio.charset.StandardCharsets;
import java.text.Collator;
import java.util.Locale;

public final class ExactLocaleService {
  private static final int COMPARE = 1;
  private static final int MAX_STRING_BYTES = 16 * 1024 * 1024;

  private ExactLocaleService() {
  }

  public static void main(String[] args) throws Exception {
    DataInputStream input =
        new DataInputStream(new BufferedInputStream(System.in));
    DataOutputStream output =
        new DataOutputStream(new BufferedOutputStream(System.out));
    while (true) {
      final int command;
      try {
        command = input.readInt();
      } catch (EOFException ex) {
        return;
      }
      if (command == -1) {
        return;
      }
      try {
        if (command != COMPARE) {
          throw new IllegalArgumentException("unknown command " + command);
        }
        Locale locale = locale(readString(input));
        Collator collator = Collator.getInstance(locale);
        collator.setStrength(Collator.PRIMARY);
        int comparison =
            Integer.signum(collator.compare(readString(input), readString(input)));
        output.writeBoolean(true);
        output.writeInt(comparison);
      } catch (Throwable failure) {
        output.writeBoolean(false);
        writeString(output, failure.toString());
      }
      output.flush();
    }
  }

  private static Locale locale(String code) {
    String[] parts = code.split("[-_]", 3);
    if (parts.length == 1) {
      return new Locale(parts[0]);
    } else if (parts.length == 2) {
      return new Locale(parts[0], parts[1]);
    }
    return new Locale(parts[0], parts[1], parts[2]);
  }

  private static String readString(DataInputStream input) throws Exception {
    int length = input.readInt();
    if (length < 0 || length > MAX_STRING_BYTES) {
      throw new IllegalArgumentException("invalid string length " + length);
    }
    byte[] bytes = new byte[length];
    input.readFully(bytes);
    return new String(bytes, StandardCharsets.UTF_8);
  }

  private static void writeString(DataOutputStream output, String value)
      throws Exception {
    byte[] bytes = value.getBytes(StandardCharsets.UTF_8);
    output.writeInt(bytes.length);
    output.write(bytes);
  }
}
