package sh3d.oracle;

import java.lang.reflect.Field;
import java.lang.reflect.Method;
import java.io.ByteArrayOutputStream;
import java.io.File;
import java.io.FileOutputStream;
import java.io.InputStream;
import java.net.URL;
import java.text.Collator;
import java.text.DateFormat;
import java.text.NumberFormat;
import java.util.Calendar;
import java.util.Date;
import java.util.List;
import java.util.Locale;
import java.util.TimeZone;
import java.util.regex.Matcher;
import java.util.regex.Pattern;

import com.eteks.sweethome3d.io.DefaultUserPreferences;
import com.eteks.sweethome3d.model.UserPreferences;
import com.eteks.sweethome3d.swing.HelpPane;
import com.eteks.sweethome3d.viewcontroller.HelpController;

/**
 * Differential oracle for HelpController, HelpPane resources, and the locale
 * services used by the r9047 desktop application.
 */
public final class HelpI18nOracle {
  private static final String [] LANGUAGES = {
      "bg", "cs", "de", "el", "en", "es", "fr", "it", "ja", "hu",
      "nl", "pl", "pt", "pt_BR", "ru", "sv", "vi", "zh_CN", "zh_TW"
  };

  private HelpI18nOracle() {
  }

  public static void main(String [] args) throws Exception {
    System.setProperty("java.awt.headless", "true");
    TimeZone.setDefault(TimeZone.getTimeZone("UTC"));
    for (String language : LANGUAGES) {
      emitLocale(language);
    }
    emitFallback("zh_SG");
    emitFallback("fr_CA");
    emitFallback("ar_EG");
    emitController();
    emitSearch();
    emitUrlCases();
    emitAnchorHistory();
    emitHttpIndexHistory();
    emitAdversarialSearch();
  }

  private static void emitLocale(String language) throws Exception {
    Locale.setDefault(Locale.US);
    UserPreferences preferences = new DefaultUserPreferences();
    preferences.setLanguage(language);
    Locale locale = Locale.getDefault();

    Calendar calendar = Calendar.getInstance(TimeZone.getTimeZone("UTC"), locale);
    calendar.clear();
    calendar.set(2024, Calendar.FEBRUARY, 29, 13, 5, 7);
    Date date = calendar.getTime();

    Collator collator = Collator.getInstance();
    collator.setStrength(Collator.PRIMARY);
    fields("locale",
        language,
        locale.toString(),
        preferences.getLocalizedString(HelpController.class, "helpIndex"),
        preferences.getLocalizedString(HelpController.class, "helpTitle"),
        preferences.getLocalizedString(HelpPane.class, "SHOW_PREVIOUS.ShortDescription"),
        preferences.getLocalizedString(HelpPane.class, "SHOW_NEXT.ShortDescription"),
        preferences.getLocalizedString(HelpPane.class, "SEARCH.ShortDescription"),
        preferences.getLocalizedString(HelpPane.class, "searchLabel.text"),
        preferences.getLocalizedString(HelpPane.class, "searchLabel.mnemonic"),
        preferences.getLocalizedString(HelpPane.class, "SHOW_PREVIOUS.AcceleratorKey"),
        preferences.getLocalizedString(HelpPane.class, "SHOW_PREVIOUS.AcceleratorKey.Mac OS X"),
        preferences.getLocalizedString(HelpPane.class, "SHOW_NEXT.AcceleratorKey"),
        preferences.getLocalizedString(HelpPane.class, "SHOW_NEXT.AcceleratorKey.Mac OS X"),
        preferences.getLocalizedString(HelpPane.class, "SEARCH.AcceleratorKey"),
        preferences.getLocalizedString(HelpPane.class, "SEARCH.AcceleratorKey.Mac OS X"),
        preferences.getLocalizedString(HelpPane.class, "CLOSE.AcceleratorKey"),
        preferences.getLocalizedString(HelpPane.class, "CLOSE.AcceleratorKey.Mac OS X"),
        preferences.getLocalizedString(HelpPane.class, "helpEditorPane.textOrientation"),
        NumberFormat.getNumberInstance().format(1234567.89),
        NumberFormat.getIntegerInstance().format(1234567),
        NumberFormat.getPercentInstance().format(.125),
        DateFormat.getDateInstance(DateFormat.SHORT).format(date),
        DateFormat.getDateInstance(DateFormat.MEDIUM).format(date),
        DateFormat.getDateInstance(DateFormat.LONG).format(date),
        DateFormat.getDateTimeInstance(DateFormat.SHORT, DateFormat.MEDIUM).format(date),
        String.format("%,.2f|%,d|%tc", 1234567.89, 1234567, date),
        lower("ΟΣ ΣΟΣ"),
        compare(collator, "resume", "résumé"),
        compare(collator, "straße", "strasse"),
        compare(collator, "č", "c"),
        compare(collator, "å", "a"),
        compare(collator, "ё", "е"),
        compare(collator, "ά", "α"));
  }

  private static void emitFallback(String requested) {
    Locale locale = locale(requested);
    Locale.setDefault(locale);
    UserPreferences preferences = new DefaultUserPreferences();
    fields("fallback", requested, preferences.getLanguage(), Locale.getDefault().toString());
  }

  @SuppressWarnings("unchecked")
  private static void emitController() throws Exception {
    UserPreferences preferences = new DefaultUserPreferences();
    preferences.setLanguage("en");
    HelpController controller = new HelpController(preferences, null);
    Field historyField = HelpController.class.getDeclaredField("history");
    historyField.setAccessible(true);
    Field indexField = HelpController.class.getDeclaredField("historyIndex");
    indexField.setAccessible(true);
    List<URL> history = (List<URL>)historyField.get(controller);

    URL index = controller.getHelpPage();
    URL first = new URL(index, "editingHome.html#first");
    URL second = new URL(index, "editingHome.html#second");
    controller.showPage(first);
    controller.showPage(second);
    controller.showPrevious();
    controller.showPage(new URL(index, "userInterface.html"));
    int beforeBrowser = history.size();
    URL browser = new URL("https://www.sweethome3d.com/");
    controller.showPage(browser);
    fields("controller",
        index.toString(),
        Integer.toString(history.size()),
        Integer.toString(indexField.getInt(controller)),
        Boolean.toString(controller.isPreviousPageEnabled()),
        Boolean.toString(controller.isNextPageEnabled()),
        Integer.toString(beforeBrowser),
        controller.getBrowserPage().toString(),
        controller.getHelpPage().toString());
  }

  private static void emitSearch() throws Exception {
    UserPreferences preferences = new DefaultUserPreferences();
    preferences.setLanguage("en");
    HelpController controller = new HelpController(preferences, null);
    controller.search("furniture");
    InputStream in = controller.getHelpPage().openStream();
    ByteArrayOutputStream bytes = new ByteArrayOutputStream();
    byte [] buffer = new byte [8192];
    for (int read; (read = in.read(buffer)) >= 0;) {
      bytes.write(buffer, 0, read);
    }
    in.close();
    String html = new String(bytes.toByteArray(), "UTF-8");
    Pattern row = Pattern.compile(
        "<tr><td valign='middle' nowrap><a href='([^']+)'>(.*?)</a></td><td valign='middle'>(.*?)</td></tr>");
    Matcher matcher = row.matcher(html);
    int index = 0;
    while (matcher.find()) {
      String images = matcher.group(3);
      int relevance = 0;
      for (int offset = 0; (offset = images.indexOf("<img ", offset)) >= 0; offset += 5) {
        relevance++;
      }
      fields("search",
          Integer.toString(index++),
          new URL(matcher.group(1)).getPath(),
          matcher.group(2),
          Integer.toString(relevance));
    }
  }

  private static void emitUrlCases() throws Exception {
    UserPreferences preferences = new DefaultUserPreferences();
    preferences.setLanguage("en");
    HelpController controller = new HelpController(preferences, null);
    URL base = controller.getHelpPage();
    String[] hrefs = {
        "tips.html#anchor",
        "./tips.html",
        "../en/./tips.html#%61nchor",
        "tips.html?query=1",
        "mailto:help@example.com",
        "file:/C:/Program%20Files/SweetHome3D/help.html#topic",
        "https://www.sweethome3d.com:443/a/../b"
    };
    for (String href : hrefs) {
      URL resolved = new URL(base, href);
      URL noAnchor = new URL(
          resolved.getProtocol(), resolved.getHost(),
          resolved.getPort(), resolved.getFile());
      String protocol = resolved.getProtocol();
      fields("url", href, resolved.toString(), noAnchor.toString(),
          Boolean.toString(protocol.equals("http") || protocol.equals("https")),
          Boolean.toString(resolved.getFile().toLowerCase().endsWith(".html")));
    }
  }

  @SuppressWarnings("unchecked")
  private static void emitAnchorHistory() throws Exception {
    UserPreferences preferences = new DefaultUserPreferences();
    preferences.setLanguage("en");
    HelpController controller = new HelpController(preferences, null);
    Field historyField = HelpController.class.getDeclaredField("history");
    historyField.setAccessible(true);
    Field indexField = HelpController.class.getDeclaredField("historyIndex");
    indexField.setAccessible(true);
    List<URL> history = (List<URL>)historyField.get(controller);
    URL base = controller.getHelpPage();
    URL first = new URL(base, "tips.html#one");
    URL second = new URL(base, "tips.html#two");
    controller.showPage(first);
    controller.showPage(second);
    controller.showPage(new URL(base, "tips.html#two"));
    controller.showPrevious();
    fields("anchor_history",
        Integer.toString(history.size()),
        Integer.toString(indexField.getInt(controller)),
        controller.getHelpPage().toString(),
        history.get(1).toString(),
        history.get(2).toString(),
        Boolean.toString(controller.isPreviousPageEnabled()),
        Boolean.toString(controller.isNextPageEnabled()));
  }

  @SuppressWarnings("unchecked")
  private static void emitHttpIndexHistory() throws Exception {
    UserPreferences preferences = new DefaultUserPreferences() {
      @Override
      public String getLocalizedString(Class<?> resourceClass,
                                       String resourceKey,
                                       Object... resourceParameters) {
        if (resourceClass == HelpController.class && "helpIndex".equals(resourceKey)) {
          return "https://docs.example/help/en/index.html";
        }
        return super.getLocalizedString(resourceClass, resourceKey, resourceParameters);
      }
    };
    preferences.setLanguage("en");
    HelpController controller = new HelpController(preferences, null);
    Field historyField = HelpController.class.getDeclaredField("history");
    historyField.setAccessible(true);
    Field indexField = HelpController.class.getDeclaredField("historyIndex");
    indexField.setAccessible(true);
    List<URL> history = (List<URL>)historyField.get(controller);
    fields("http_index",
        controller.getBrowserPage().toString(),
        Integer.toString(history.size()),
        Integer.toString(indexField.getInt(controller)),
        Boolean.toString(controller.getHelpPage() == null),
        Boolean.toString(controller.isPreviousPageEnabled()),
        Boolean.toString(controller.isNextPageEnabled()));
  }

  private static void emitAdversarialSearch() throws Exception {
    File workspace = new File(System.getProperty("sh3d.oracle.root", "."));
    File folder = new File(workspace, "rust/oracle/java/build/help-adversarial");
    delete(folder);
    if (!folder.mkdirs() && !folder.isDirectory()) {
      throw new IllegalStateException("Can't create " + folder);
    }
    write(new File(folder, "index.html"),
        "<meta charset='UTF-8'><title>Index needle</title>"
        + "<a href='alpha.html#first'>A</a>"
        + "<a href='./beta.html'>B</a>"
        + "<a href='folder/../gamma.html'>G</a>"
        + "<a href='alpha.html#second'>duplicate</a>"
        + "<a href='beta.html?ignored=1'>query</a>"
        + "<a href='https://example.com/external.html'>external</a>");
    write(new File(folder, "alpha.html"),
        "<meta charset='UTF-8'><title>Alpha</title><p>needle</p>");
    write(new File(folder, "beta.html"),
        "<meta charset='UTF-8'><title>Beta</title><p>needle</p>");
    write(new File(folder, "gamma.html"),
        "<meta charset='UTF-8'><title>Gamma</title><p>needle</p>");

    for (String language : LANGUAGES) {
      UserPreferences preferences = new DefaultUserPreferences();
      preferences.setLanguage(language);
      HelpController controller = new HelpController(preferences, null);
      Method wordsMethod =
          HelpController.class.getDeclaredMethod("getLowerCaseSearchedWords", String.class);
      wordsMethod.setAccessible(true);
      Method searchMethod = HelpController.class.getDeclaredMethod(
          "searchInHelpDocuments", URL.class, String[].class);
      searchMethod.setAccessible(true);
      String[] words = (String[])wordsMethod.invoke(controller, "needle");
      @SuppressWarnings("unchecked")
      List<Object> documents = (List<Object>)searchMethod.invoke(
          controller, new File(folder, "index.html").toURI().toURL(), words);
      int index = 0;
      for (Object document : documents) {
        Method getBase = document.getClass().getMethod("getBase");
        Method getTitle = document.getClass().getDeclaredMethod("getTitle");
        Method getRelevance = document.getClass().getDeclaredMethod("getRelevance");
        getBase.setAccessible(true);
        getTitle.setAccessible(true);
        getRelevance.setAccessible(true);
        fields("adversarial_search",
            language,
            Integer.toString(index++),
            ((URL)getBase.invoke(document)).toString(),
            (String)getTitle.invoke(document),
            Integer.toString(((Integer)getRelevance.invoke(document)).intValue()));
      }
    }
  }

  private static void write(File file, String text) throws Exception {
    FileOutputStream output = new FileOutputStream(file);
    try {
      output.write(text.getBytes("UTF-8"));
    } finally {
      output.close();
    }
  }

  private static void delete(File file) {
    if (file.isDirectory()) {
      File[] children = file.listFiles();
      if (children != null) {
        for (File child : children) {
          delete(child);
        }
      }
    }
    if (file.exists() && !file.delete()) {
      throw new IllegalStateException("Can't delete " + file);
    }
  }

  private static Locale locale(String code) {
    int separator = code.indexOf('_');
    return separator < 0
        ? new Locale(code)
        : new Locale(code.substring(0, separator), code.substring(separator + 1));
  }

  private static String lower(String value) {
    return value.toLowerCase();
  }

  private static String compare(Collator collator, String left, String right) {
    return Integer.toString(Integer.signum(collator.compare(left, right)));
  }

  private static void fields(String... values) {
    StringBuilder line = new StringBuilder();
    for (int i = 0; i < values.length; i++) {
      if (i > 0) {
        line.append('\t');
      }
      line.append(escape(values[i]));
    }
    System.out.println(line);
  }

  private static String escape(String value) {
    return value.replace("\\", "\\\\")
        .replace("\t", "\\t")
        .replace("\r", "\\r")
        .replace("\n", "\\n");
  }
}
