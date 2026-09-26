package sh3d.help;

import java.io.BufferedInputStream;
import java.io.BufferedOutputStream;
import java.io.ByteArrayInputStream;
import java.io.DataInputStream;
import java.io.DataOutputStream;
import java.io.EOFException;
import java.io.InputStreamReader;
import java.io.PrintWriter;
import java.io.Reader;
import java.io.StringWriter;
import java.net.MalformedURLException;
import java.net.URL;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.HashSet;
import java.util.List;
import java.util.Locale;
import java.util.Set;

import javax.swing.text.BadLocationException;
import javax.swing.text.ChangedCharSetException;
import javax.swing.text.MutableAttributeSet;
import javax.swing.text.html.HTML;
import javax.swing.text.html.HTMLDocument;
import javax.swing.text.html.HTMLEditorKit;

public final class ExactHelpService {
  private static final int PARSE = 1;
  private static final int NORMALIZE = 2;
  private static final int URL_EQUALS = 3;
  private static final int MAX_STRING_BYTES = 16 * 1024 * 1024;
  private static final int MAX_DOCUMENT_BYTES = 64 * 1024 * 1024;

  private ExactHelpService() {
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
        if (command == PARSE) {
          parse(input, output);
        } else if (command == NORMALIZE) {
          normalize(input, output);
        } else if (command == URL_EQUALS) {
          urlEquals(input, output);
        } else {
          throw new IllegalArgumentException("unknown command " + command);
        }
      } catch (Throwable failure) {
        output.writeBoolean(false);
        writeString(output, stackTrace(failure));
      }
      output.flush();
    }
  }

  private static void parse(DataInputStream input, DataOutputStream output)
      throws Exception {
    Locale.setDefault(locale(readString(input)));
    URL base = new URL(readString(input));
    String query = readString(input);
    byte[] bytes = readBytes(input, MAX_DOCUMENT_BYTES);
    String[] searchedWords = query.split("\\s");
    for (int i = 0; i < searchedWords.length; i++) {
      searchedWords[i] = searchedWords[i].toLowerCase().trim();
    }
    HelpDocument document = new HelpDocument(base, searchedWords);
    document.parse(bytes);
    output.writeBoolean(true);
    writeString(output, document.title);
    output.writeInt(document.relevance);
    List<String> references = document.searchReferences();
    output.writeInt(references.size());
    for (String reference : references) {
      writeString(output, reference);
    }
  }

  private static void normalize(DataInputStream input, DataOutputStream output)
      throws Exception {
    URL url = new URL(new URL(readString(input)), readString(input));
    URL noAnchor =
        new URL(url.getProtocol(), url.getHost(), url.getPort(), url.getFile());
    output.writeBoolean(true);
    writeString(output, url.toString());
    writeString(output, noAnchor.toString());
    output.writeBoolean(isBrowserPage(url));
    output.writeBoolean(url.getFile().toLowerCase().endsWith(".html"));
  }

  private static void urlEquals(DataInputStream input, DataOutputStream output)
      throws Exception {
    URL left = new URL(readString(input));
    URL right = new URL(readString(input));
    output.writeBoolean(true);
    output.writeBoolean(left.equals(right));
  }

  private static boolean isBrowserPage(URL page) {
    String protocol = page.getProtocol();
    return protocol.equals("http") || protocol.equals("https");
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

  private static final class HelpDocument extends HTMLDocument {
    private final Set<URL> referencedDocuments = new HashSet<URL>();
    private final URL base;
    private final String[] searchedWords;
    private int relevance;
    private String title = "";

    HelpDocument(URL base, String[] searchedWords) {
      this.base = base;
      this.searchedWords = searchedWords;
      setBase(base);
    }

    void parse(byte[] bytes) throws Exception {
      HTMLEditorKit html = new HTMLEditorKit();
      Reader reader = null;
      try {
        reader = new InputStreamReader(
            new ByteArrayInputStream(bytes), "ISO-8859-1");
        putProperty("IgnoreCharsetDirective", Boolean.FALSE);
        try {
          html.read(reader, this, 0);
        } catch (ChangedCharSetException ex) {
          String mimeType = ex.getCharSetSpec();
          String encoding =
              mimeType.substring(mimeType.indexOf("=") + 1).trim();
          reader.close();
          reader = new InputStreamReader(
              new ByteArrayInputStream(bytes), encoding);
          putProperty("IgnoreCharsetDirective", Boolean.TRUE);
          html.read(reader, this, 0);
        }
      } catch (BadLocationException ex) {
        // r9047 ignores unexpected Swing document offsets.
      } finally {
        if (reader != null) {
          reader.close();
        }
      }
    }

    List<String> searchReferences() {
      List<String> references = new ArrayList<String>();
      for (URL url : this.referencedDocuments) {
        if (url.getFile().toLowerCase().endsWith(".html")) {
          references.add(url.toString());
        }
      }
      return references;
    }

    private void addReferencedDocument(String referencedDocument) {
      try {
        URL url = new URL(this.base, referencedDocument);
        if (!isBrowserPage(url)) {
          referencedDocuments.add(new URL(
              url.getProtocol(), url.getHost(), url.getPort(), url.getFile()));
        }
      } catch (MalformedURLException ex) {
        // r9047 ignores malformed links.
      }
    }

    @Override
    public HTMLEditorKit.ParserCallback getReader(int pos) {
      return new HelpReader();
    }

    private final class HelpReader extends HTMLEditorKit.ParserCallback {
      private boolean inTitle;

      @Override
      public void handleStartTag(
          HTML.Tag tag, MutableAttributeSet attributes, int pos) {
        if (tag.equals(HTML.Tag.A)) {
          String href =
              (String)attributes.getAttribute(HTML.Attribute.HREF);
          if (href != null) {
            addReferencedDocument(href);
          }
        } else if (tag.equals(HTML.Tag.TITLE)) {
          this.inTitle = true;
        }
      }

      @Override
      public void handleEndTag(HTML.Tag tag, int pos) {
        if (tag.equals(HTML.Tag.TITLE)) {
          this.inTitle = false;
        }
      }

      @Override
      public void handleSimpleTag(
          HTML.Tag tag, MutableAttributeSet attributes, int pos) {
        if (tag.equals(HTML.Tag.META)) {
          String name =
              (String)attributes.getAttribute(HTML.Attribute.NAME);
          String content =
              (String)attributes.getAttribute(HTML.Attribute.CONTENT);
          if ("keywords".equalsIgnoreCase(name) && content != null) {
            searchWords(content);
          }
        }
      }

      @Override
      public void handleText(char[] data, int pos) {
        String text = new String(data);
        if (this.inTitle) {
          title += text;
        }
        searchWords(text);
      }

      private void searchWords(String text) {
        String lowerCaseText = text.toLowerCase();
        for (String searchedWord : searchedWords) {
          for (int index = 0;
               index < lowerCaseText.length();
               index += searchedWord.length() + 1) {
            index = lowerCaseText.indexOf(searchedWord, index);
            if (index == -1) {
              break;
            }
            relevance++;
            if (this.inTitle) {
              relevance++;
            }
          }
        }
      }
    }
  }

  private static byte[] readBytes(DataInputStream input, int limit)
      throws Exception {
    int length = input.readInt();
    if (length < 0 || length > limit) {
      throw new IllegalArgumentException(
          "byte length " + length + " exceeds " + limit);
    }
    byte[] bytes = new byte[length];
    input.readFully(bytes);
    return bytes;
  }

  private static String readString(DataInputStream input) throws Exception {
    return new String(readBytes(input, MAX_STRING_BYTES), StandardCharsets.UTF_8);
  }

  private static void writeString(DataOutputStream output, String value)
      throws Exception {
    byte[] bytes = value.getBytes(StandardCharsets.UTF_8);
    output.writeInt(bytes.length);
    output.write(bytes);
  }

  private static String stackTrace(Throwable failure) {
    StringWriter text = new StringWriter();
    failure.printStackTrace(new PrintWriter(text));
    return text.toString();
  }
}
