package com.eteks.sweethome3d.plugin;

import com.eteks.sweethome3d.io.DefaultUserPreferences;
import com.eteks.sweethome3d.io.HomeFileRecorder;
import com.eteks.sweethome3d.io.HomeXMLExporter;
import com.eteks.sweethome3d.io.HomeXMLHandler;
import com.eteks.sweethome3d.io.XMLWriter;
import com.eteks.sweethome3d.model.Content;
import com.eteks.sweethome3d.model.Home;
import com.eteks.sweethome3d.model.HomeApplication;
import com.eteks.sweethome3d.model.HomeObject;
import com.eteks.sweethome3d.model.HomePieceOfFurniture;
import com.eteks.sweethome3d.model.HomeRecorder;
import com.eteks.sweethome3d.model.LengthUnit;
import com.eteks.sweethome3d.model.Selectable;
import com.eteks.sweethome3d.model.UserPreferences;
import com.eteks.sweethome3d.swing.FileContentManager;
import com.eteks.sweethome3d.swing.SwingViewFactory;
import com.eteks.sweethome3d.viewcontroller.ContentManager;
import com.eteks.sweethome3d.viewcontroller.HelpController;
import com.eteks.sweethome3d.viewcontroller.HomeController;
import com.eteks.sweethome3d.viewcontroller.ViewFactory;
import java.awt.AWTEvent;
import java.awt.EventQueue;
import java.awt.Toolkit;
import java.awt.Window;
import java.awt.event.AWTEventListener;
import java.awt.event.WindowEvent;
import java.io.ByteArrayInputStream;
import java.io.ByteArrayOutputStream;
import java.io.DataInputStream;
import java.io.DataOutputStream;
import java.io.EOFException;
import java.io.File;
import java.io.IOException;
import java.io.InputStream;
import java.io.PrintWriter;
import java.io.StringWriter;
import java.lang.reflect.Array;
import java.lang.reflect.InvocationHandler;
import java.lang.reflect.Method;
import java.lang.reflect.Proxy;
import java.net.InetAddress;
import java.net.Socket;
import java.net.URL;
import java.net.URLClassLoader;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.Collection;
import java.util.Collections;
import java.util.HashMap;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.util.concurrent.atomic.AtomicReference;
import javax.swing.JComponent;
import javax.swing.JFrame;
import javax.swing.JOptionPane;
import javax.swing.SwingUtilities;
import javax.swing.UIManager;
import javax.swing.undo.UndoManager;
import javax.swing.undo.UndoableEditSupport;
import javax.xml.parsers.SAXParserFactory;

/**
 * Trusted out-of-process host for original Sweet Home 3D application plug-ins.
 *
 * The Rust parent supplies a controlled plug-in archive explicitly. This host
 * never searches arbitrary folders and communicates only over a
 * capability-authenticated loopback socket using a bounded binary protocol.
 */
public final class RustPluginHost {
  private static final int PROTOCOL_VERSION = 2;
  private static final int START = 1;
  private static final int INVOKE = 2;
  private static final int UNDO = 3;
  private static final int REDO = 4;
  private static final int POLL = 5;
  private static final int MUTATE = 6;
  private static final int SHUTDOWN = 7;
  private static final int SHOW_HELP = 8;
  private static final int HIDE_HELP = 9;

  private static final int HOME_PROPERTY = 1;
  private static final int OBJECT_PROPERTY = 2;
  private static final int HOME_NAME = 3;
  private static final int HOME_MODIFIED = 4;
  private static final int PREFERENCE = 5;

  private final PluginManager pluginManager;
  private final File pluginArchive;
  private final int maxFrameBytes;
  private final int maxIconBytes;
  private final boolean desktopUi;
  private final String ownerTitle;
  private JFrame ownerFrame;
  private AWTEventListener focusListener;
  private boolean commandRanOnEdt;
  private int visibleWindowCount;
  private int displayableWindowCount;
  private Home home;
  private BridgeUserPreferences preferences;
  private HelpController helpController;
  private HostApplication application;
  private BridgeHomeController controller;
  private UndoManager undoManager;
  private List<Plugin> plugins = Collections.emptyList();
  private List<PluginAction[]> pluginActions =
      Collections.emptyList();
  private List<String> pluginActionErrors =
      Collections.emptyList();
  private long revision;

  private RustPluginHost(
      File pluginArchive,
      int maxFrameBytes,
      int maxIconBytes,
      boolean desktopUi,
      String ownerTitle)
      throws Exception {
    this.pluginArchive = pluginArchive;
    this.pluginManager = new PluginManager(new URL[] {pluginArchive.toURI().toURL()});
    this.maxFrameBytes = maxFrameBytes;
    this.maxIconBytes = maxIconBytes;
    this.desktopUi = desktopUi;
    this.ownerTitle = ownerTitle;
    if (desktopUi) {
      initializeDesktop();
    }
  }

  public static void main(String[] args) throws Exception {
    if (args.length != 8) {
      throw new IllegalArgumentException(
          "expected plugin archive, locale, frame/icon limits, loopback port, token, UI mode, and owner title");
    }
    Locale.setDefault(parseLocale(args[1]));
    JComponent.setDefaultLocale(Locale.getDefault());
    Thread.setDefaultUncaughtExceptionHandler(
        new Thread.UncaughtExceptionHandler() {
          public void uncaughtException(Thread thread, Throwable failure) {
            System.err.println("Uncaught plug-in host failure on " + thread.getName());
            failure.printStackTrace(System.err);
          }
        });
    RustPluginHost host = new RustPluginHost(
        new File(args[0]),
        Integer.parseInt(args[2]),
        Integer.parseInt(args[3]),
        Boolean.parseBoolean(args[6]),
        args[7]);
    Socket socket = new Socket(
        InetAddress.getByName("127.0.0.1"), Integer.parseInt(args[4]));
    try {
      DataInputStream input = new DataInputStream(socket.getInputStream());
      DataOutputStream output = new DataOutputStream(socket.getOutputStream());
      writeString(output, args[5]);
      output.flush();
      host.run(input, output);
    } finally {
      socket.close();
    }
    System.exit(0);
  }

  private void initializeDesktop() throws Exception {
    runOnEdt(new ThrowableTask() {
      public void run() throws Exception {
        UIManager.setLookAndFeel(UIManager.getSystemLookAndFeelClassName());
        ownerFrame = new JFrame(ownerTitle);
        ownerFrame.setDefaultCloseOperation(JFrame.DO_NOTHING_ON_CLOSE);
        ownerFrame.setType(Window.Type.UTILITY);
        ownerFrame.setSize(1, 1);
        ownerFrame.setLocationRelativeTo(null);
        ownerFrame.addNotify();
        JOptionPane.setRootFrame(ownerFrame);
        focusListener = new AWTEventListener() {
          public void eventDispatched(AWTEvent event) {
            if (event.getID() == WindowEvent.WINDOW_OPENED) {
              Window window = ((WindowEvent)event).getWindow();
              if (window != ownerFrame) {
                window.toFront();
                window.requestFocus();
              }
            }
          }
        };
        Toolkit.getDefaultToolkit().addAWTEventListener(
            focusListener, AWTEvent.WINDOW_EVENT_MASK);
        captureWindowState();
      }
    });
  }

  private static void runOnEdt(final ThrowableTask task) throws Exception {
    if (EventQueue.isDispatchThread()) {
      try {
        task.run();
      } catch (Throwable failure) {
        rethrow(failure);
      }
      return;
    }
    final AtomicReference<Throwable> failure = new AtomicReference<Throwable>();
    SwingUtilities.invokeAndWait(new Runnable() {
      public void run() {
        try {
          task.run();
        } catch (Throwable ex) {
          failure.set(ex);
        }
      }
    });
    if (failure.get() != null) {
      rethrow(failure.get());
    }
  }

  private static void rethrow(Throwable failure) throws Exception {
    if (failure instanceof Exception) {
      throw (Exception)failure;
    } else if (failure instanceof Error) {
      throw (Error)failure;
    }
    throw new RuntimeException(failure);
  }

  private void captureWindowState() {
    int visible = 0;
    int displayable = 0;
    for (Window window : Window.getWindows()) {
      if (window.isVisible()) {
        visible++;
      }
      if (window.isDisplayable()) {
        displayable++;
      }
    }
    this.visibleWindowCount = visible;
    this.displayableWindowCount = displayable;
  }

  private interface ThrowableTask {
    void run() throws Throwable;
  }

  private void run(DataInputStream input, DataOutputStream output) throws IOException {
    while (true) {
      byte[] request;
      try {
        request = readFrame(input, this.maxFrameBytes);
      } catch (EOFException ex) {
        destroy();
        return;
      }
      DataInputStream command = new DataInputStream(new ByteArrayInputStream(request));
      final int opcode = command.readUnsignedByte();
      Throwable failure = null;
      boolean stop = opcode == SHUTDOWN;
      try {
        if (this.desktopUi) {
          runOnEdt(new ThrowableTask() {
            public void run() throws Throwable {
              dispatch(opcode, command);
            }
          });
        } else {
          dispatch(opcode, command);
        }
      } catch (Throwable ex) {
        failure = ex;
      }
      writeResponse(output, failure);
      if (stop) {
        return;
      }
    }
  }

  private void dispatch(int opcode, DataInputStream command) throws Throwable {
    this.commandRanOnEdt = EventQueue.isDispatchThread();
    try {
      switch (opcode) {
        case START:
          start(command);
          break;
        case INVOKE:
          invoke(command.readInt(), command.readInt());
          break;
        case UNDO:
          undo();
          break;
        case REDO:
          redo();
          break;
        case POLL:
          requireStarted();
          break;
        case MUTATE:
          mutate(command);
          break;
        case SHUTDOWN:
          destroy();
          break;
        case SHOW_HELP:
          showHelp();
          break;
        case HIDE_HELP:
          hideHelp();
          break;
        default:
          throw new IOException("unknown command opcode " + opcode);
      }
    } finally {
      captureWindowState();
    }
  }

  private void start(DataInputStream input) throws Exception {
    if (this.home != null) {
      throw new IllegalStateException("host already started");
    }
    int version = input.readInt();
    if (version != PROTOCOL_VERSION) {
      throw new IOException("unsupported protocol version " + version);
    }
    String locale = readString(input);
    Locale.setDefault(parseLocale(locale));
    JComponent.setDefaultLocale(Locale.getDefault());
    this.preferences = new BridgeUserPreferences(this.pluginArchive);
    int preferenceCount = readCount(input, 1024, "preference");
    for (int i = 0; i < preferenceCount; i++) {
      applyPreference(readString(input), readOptionalString(input));
    }
    this.home = parseHome(readBytes(input, this.maxFrameBytes));
    this.application = new HostApplication(this.preferences);
    this.application.addHome(this.home);
    ViewFactory viewFactory =
        this.desktopUi ? new SwingViewFactory() : HeadlessViews.viewFactory();
    ContentManager contentManager =
        this.desktopUi
            ? new FileContentManager(this.preferences)
            : HeadlessViews.contentManager();
    this.controller = new BridgeHomeController(
        this.home, this.application, viewFactory, contentManager);
    this.undoManager = new UndoManager();
    this.controller.bridgeUndoSupport().addUndoableEditListener(this.undoManager);
    this.plugins = this.pluginManager.getPlugins(
        this.application,
        this.home,
        this.preferences,
        this.controller,
        this.controller.bridgeUndoSupport());
    this.pluginActions = new ArrayList<PluginAction[]>();
    this.pluginActionErrors = new ArrayList<String>();
    for (Plugin plugin : this.plugins) {
      try {
        PluginAction[] actions = plugin.getActions();
        this.pluginActions.add(
            actions != null ? actions : new PluginAction[0]);
        this.pluginActionErrors.add(null);
      } catch (Throwable ex) {
        this.pluginActions.add(new PluginAction[0]);
        this.pluginActionErrors.add(stackTrace(ex));
      }
    }
  }

  private void invoke(int pluginIndex, int actionIndex) {
    requireStarted();
    checkedPlugin(pluginIndex);
    PluginAction[] actions = this.pluginActions.get(pluginIndex);
    if (actionIndex < 0 || actionIndex >= actions.length) {
      throw new IndexOutOfBoundsException("unknown action " + actionIndex);
    }
    PluginAction action = actions[actionIndex];
    if (!action.isEnabled()) {
      throw new IllegalStateException("action is disabled");
    }
    action.execute();
  }

  private void undo() {
    requireStarted();
    if (!this.undoManager.canUndo()) {
      throw new IllegalStateException("nothing to undo");
    }
    this.undoManager.undo();
  }

  private void redo() {
    requireStarted();
    if (!this.undoManager.canRedo()) {
      throw new IllegalStateException("nothing to redo");
    }
    this.undoManager.redo();
  }

  private void showHelp() {
    requireStarted();
    if (!this.desktopUi) {
      throw new IllegalStateException("desktop UI capability is required");
    }
    if (this.helpController == null) {
      this.helpController =
          new HelpController(this.preferences, new SwingViewFactory());
    }
    this.helpController.displayView();
  }

  private void hideHelp() {
    requireStarted();
    for (Window window : Window.getWindows()) {
      if (window != this.ownerFrame && window.isVisible()) {
        window.setVisible(false);
      }
    }
  }

  private void mutate(DataInputStream input) throws Exception {
    requireStarted();
    int mutation = input.readUnsignedByte();
    switch (mutation) {
      case HOME_PROPERTY:
        this.home.setProperty(readString(input), readOptionalString(input));
        break;
      case OBJECT_PROPERTY:
        HomeObject object = findObject(readString(input));
        object.setProperty(readString(input), readOptionalString(input));
        break;
      case HOME_NAME:
        this.home.setName(readOptionalString(input));
        break;
      case HOME_MODIFIED:
        this.home.setModified(input.readBoolean());
        break;
      case PREFERENCE:
        applyPreference(readString(input), readOptionalString(input));
        break;
      default:
        throw new IOException("unknown mutation opcode " + mutation);
    }
  }

  private void destroy() {
    try {
      if (this.application != null && this.home != null) {
        this.application.deleteHome(this.home);
      }
    } finally {
      if (this.focusListener != null) {
        Toolkit.getDefaultToolkit().removeAWTEventListener(this.focusListener);
        this.focusListener = null;
      }
      if (this.desktopUi) {
        JOptionPane.setRootFrame(null);
        for (Window window : Window.getWindows()) {
          window.setVisible(false);
          window.dispose();
        }
        this.ownerFrame = null;
      }
      captureWindowState();
    }
    this.plugins = Collections.emptyList();
    this.pluginActions = Collections.emptyList();
    this.pluginActionErrors = Collections.emptyList();
    this.application = null;
    this.helpController = null;
  }

  private void writeResponse(DataOutputStream output, Throwable failure)
      throws IOException {
    ByteArrayOutputStream bytes = new ByteArrayOutputStream();
    DataOutputStream response = new DataOutputStream(bytes);
    response.writeBoolean(failure == null);
    writeOptionalString(response, failure == null ? null : failure.getClass().getName());
    writeOptionalString(response, failure == null ? null : failure.getMessage());
    writeOptionalString(response, failure == null ? null : stackTrace(failure));
    boolean hasState = this.home != null;
    response.writeBoolean(hasState);
    if (hasState) {
      response.writeLong(++this.revision);
      writePlugins(response);
      writeBytes(response, exportHome(this.home));
      List<String> selection = selectedIds(this.home);
      response.writeInt(selection.size());
      for (String id : selection) {
        writeString(response, id);
      }
      response.writeBoolean(this.undoManager.canUndo());
      response.writeBoolean(this.undoManager.canRedo());
      writeOptionalString(
          response,
          this.undoManager.canUndo()
              ? this.undoManager.getUndoPresentationName()
              : null);
      writeOptionalString(
          response,
          this.undoManager.canRedo()
              ? this.undoManager.getRedoPresentationName()
              : null);
      response.writeBoolean(this.desktopUi);
      response.writeBoolean(this.commandRanOnEdt);
      writeOptionalString(response, Locale.getDefault().toString());
      writeOptionalString(
          response,
          UIManager.getLookAndFeel() == null
              ? null
              : UIManager.getLookAndFeel().getClass().getName());
      writeOptionalString(response, this.ownerTitle);
      response.writeInt(this.visibleWindowCount);
      response.writeInt(this.displayableWindowCount);
    }
    response.flush();
    writeFrame(output, bytes.toByteArray(), this.maxFrameBytes);
  }

  private void writePlugins(DataOutputStream output) throws IOException {
    output.writeInt(this.plugins.size());
    for (int pluginIndex = 0; pluginIndex < this.plugins.size(); pluginIndex++) {
      Plugin plugin = this.plugins.get(pluginIndex);
      writeString(output, plugin.getName());
      writeString(output, plugin.getDescription());
      writeString(output, plugin.getVersion());
      writeString(output, plugin.getLicense());
      writeString(output, plugin.getProvider());
      writeString(output, plugin.getClass().getName());
      writeOptionalString(output, this.pluginActionErrors.get(pluginIndex));
      PluginAction[] actions = this.pluginActions.get(pluginIndex);
      output.writeInt(actions.length);
      for (int actionIndex = 0; actionIndex < actions.length; actionIndex++) {
        writeAction(output, actions[actionIndex]);
      }
    }
  }

  private void writeAction(DataOutputStream output, PluginAction action)
      throws IOException {
    writeOptionalString(
        output,
        stringProperty(action, PluginAction.Property.NAME));
    writeOptionalString(
        output,
        stringProperty(action, PluginAction.Property.SHORT_DESCRIPTION));
    writeOptionalString(
        output,
        stringProperty(action, PluginAction.Property.MENU));
    Object mnemonic = action.getPropertyValue(PluginAction.Property.MNEMONIC);
    writeOptionalString(output, mnemonic == null ? null : mnemonic.toString());
    Object toolbar = action.getPropertyValue(PluginAction.Property.TOOL_BAR);
    output.writeBoolean(Boolean.TRUE.equals(toolbar));
    output.writeBoolean(action.isEnabled());
    Object icon = action.getPropertyValue(PluginAction.Property.SMALL_ICON);
    if (icon instanceof Content) {
      try {
        writeOptionalBytes(output, readContent((Content)icon, this.maxIconBytes));
      } catch (IOException ex) {
        writeOptionalBytes(output, null);
      }
    } else {
      writeOptionalBytes(output, null);
    }
  }

  private static String stringProperty(
      PluginAction action, PluginAction.Property property) {
    Object value = action.getPropertyValue(property);
    return value instanceof String ? (String)value : null;
  }

  private void applyPreference(String key, String value) {
    if ("language".equals(key) && value != null) {
      this.preferences.setLanguage(value);
    } else if ("unit".equals(key) && value != null) {
      this.preferences.setUnit(LengthUnit.valueOf(value));
    } else if ("magnetismEnabled".equals(key) && value != null) {
      this.preferences.setMagnetismEnabled(Boolean.parseBoolean(value));
    } else if ("rulersVisible".equals(key) && value != null) {
      this.preferences.setRulersVisible(Boolean.parseBoolean(value));
    } else if ("gridVisible".equals(key) && value != null) {
      this.preferences.setGridVisible(Boolean.parseBoolean(value));
    } else if ("newWallHeight".equals(key) && value != null) {
      this.preferences.setNewWallHeight(Float.parseFloat(value));
    } else {
      throw new IllegalArgumentException("unsupported preference " + key);
    }
  }

  private HomeObject findObject(String id) {
    for (Object value : allObjects(this.home)) {
      if (value instanceof HomeObject
          && id.equals(((HomeObject)value).getId())) {
        return (HomeObject)value;
      }
    }
    throw new IllegalArgumentException("unknown home object id " + id);
  }

  private static List<Object> allObjects(Home home) {
    List<Object> objects = new ArrayList<Object>();
    objects.addAll(home.getLevels());
    addFurniture(objects, home.getFurniture());
    objects.addAll(home.getWalls());
    objects.addAll(home.getRooms());
    objects.addAll(home.getPolylines());
    objects.addAll(home.getDimensionLines());
    objects.addAll(home.getLabels());
    objects.add(home.getCompass());
    objects.add(home.getObserverCamera());
    objects.add(home.getTopCamera());
    objects.addAll(home.getStoredCameras());
    return objects;
  }

  private static void addFurniture(
      List<Object> objects, List<HomePieceOfFurniture> furniture) {
    for (HomePieceOfFurniture piece : furniture) {
      objects.add(piece);
      if (piece instanceof com.eteks.sweethome3d.model.HomeFurnitureGroup) {
        addFurniture(
            objects,
            ((com.eteks.sweethome3d.model.HomeFurnitureGroup)piece).getFurniture());
      }
    }
  }

  private Plugin checkedPlugin(int pluginIndex) {
    if (pluginIndex < 0 || pluginIndex >= this.plugins.size()) {
      throw new IndexOutOfBoundsException("unknown plug-in " + pluginIndex);
    }
    return this.plugins.get(pluginIndex);
  }

  private void requireStarted() {
    if (this.home == null) {
      throw new IllegalStateException("host isn't started");
    }
  }

  private static Home parseHome(byte[] xml) throws Exception {
    HomeXMLHandler handler = new HomeXMLHandler();
    SAXParserFactory.newInstance()
        .newSAXParser()
        .parse(new ByteArrayInputStream(xml), handler);
    return handler.getHome();
  }

  private static byte[] exportHome(Home home) throws IOException {
    ByteArrayOutputStream output = new ByteArrayOutputStream();
    XMLWriter writer = new XMLWriter(output);
    new HomeXMLExporter().writeElement(writer, home);
    writer.close();
    return output.toByteArray();
  }

  private static List<String> selectedIds(Home home) {
    List<String> ids = new ArrayList<String>();
    for (Selectable selectable : home.getSelectedItems()) {
      if (selectable instanceof HomeObject) {
        ids.add(((HomeObject)selectable).getId());
      }
    }
    return ids;
  }

  private static Locale parseLocale(String locale) {
    String[] parts = locale.split("[-_]", 3);
    if (parts.length == 1) {
      return new Locale(parts[0]);
    } else if (parts.length == 2) {
      return new Locale(parts[0], parts[1]);
    } else {
      return new Locale(parts[0], parts[1], parts[2]);
    }
  }

  private static byte[] readContent(Content content, int limit)
      throws IOException {
    InputStream input = content.openStream();
    try {
      ByteArrayOutputStream output = new ByteArrayOutputStream();
      byte[] buffer = new byte[8192];
      int size;
      int total = 0;
      while ((size = input.read(buffer)) != -1) {
        total += size;
        if (total > limit) {
          throw new IOException("plug-in icon exceeds " + limit + " bytes");
        }
        output.write(buffer, 0, size);
      }
      return output.toByteArray();
    } finally {
      input.close();
    }
  }

  private static String stackTrace(Throwable error) {
    StringWriter output = new StringWriter();
    error.printStackTrace(new PrintWriter(output));
    return output.toString();
  }

  private static int readCount(
      DataInputStream input, int limit, String description) throws IOException {
    int count = input.readInt();
    if (count < 0 || count > limit) {
      throw new IOException("invalid " + description + " count " + count);
    }
    return count;
  }

  private static byte[] readFrame(DataInputStream input, int limit)
      throws IOException {
    int length = input.readInt();
    if (length < 0 || length > limit) {
      throw new IOException("frame length " + length + " exceeds " + limit);
    }
    byte[] bytes = new byte[length];
    input.readFully(bytes);
    return bytes;
  }

  private static void writeFrame(
      DataOutputStream output, byte[] bytes, int limit) throws IOException {
    if (bytes.length > limit) {
      throw new IOException(
          "response length " + bytes.length + " exceeds " + limit);
    }
    output.writeInt(bytes.length);
    output.write(bytes);
    output.flush();
  }

  private static String readString(DataInputStream input) throws IOException {
    byte[] bytes = readBytes(input, 16 * 1024 * 1024);
    return new String(bytes, StandardCharsets.UTF_8);
  }

  private static String readOptionalString(DataInputStream input)
      throws IOException {
    return input.readBoolean() ? readString(input) : null;
  }

  private static byte[] readBytes(DataInputStream input, int limit)
      throws IOException {
    int length = input.readInt();
    if (length < 0 || length > limit) {
      throw new IOException("byte length " + length + " exceeds " + limit);
    }
    byte[] bytes = new byte[length];
    input.readFully(bytes);
    return bytes;
  }

  private static void writeString(DataOutputStream output, String value)
      throws IOException {
    writeBytes(output, value.getBytes(StandardCharsets.UTF_8));
  }

  private static void writeOptionalString(
      DataOutputStream output, String value) throws IOException {
    output.writeBoolean(value != null);
    if (value != null) {
      writeString(output, value);
    }
  }

  private static void writeBytes(DataOutputStream output, byte[] bytes)
      throws IOException {
    output.writeInt(bytes.length);
    output.write(bytes);
  }

  private static void writeOptionalBytes(
      DataOutputStream output, byte[] bytes) throws IOException {
    output.writeBoolean(bytes != null);
    if (bytes != null) {
      writeBytes(output, bytes);
    }
  }

  private static final class HostApplication extends HomeApplication {
    private final UserPreferences preferences;
    private final HomeRecorder recorder = new HomeFileRecorder();

    HostApplication(UserPreferences preferences) {
      this.preferences = preferences;
    }

    @Override
    public HomeRecorder getHomeRecorder() {
      return this.recorder;
    }

    @Override
    public UserPreferences getUserPreferences() {
      return this.preferences;
    }

    @Override
    public String getVersion() {
      return "7.5";
    }

    @Override
    public String getId() {
      return "com.eteks.sweethome3d";
    }
  }

  private static final class BridgeUserPreferences
      extends DefaultUserPreferences {
    private final List<ClassLoader> resourceClassLoaders;

    BridgeUserPreferences(File controlledArchive) throws Exception {
      List<ClassLoader> loaders = new ArrayList<ClassLoader>();
      loaders.add(new URLClassLoader(
          new URL[] {controlledArchive.toURI().toURL()},
          RustPluginHost.class.getClassLoader()));
      loaders.addAll(super.getResourceClassLoaders());
      this.resourceClassLoaders = Collections.unmodifiableList(loaders);
    }

    @Override
    public List<ClassLoader> getResourceClassLoaders() {
      return this.resourceClassLoaders != null
          ? this.resourceClassLoaders
          : super.getResourceClassLoaders();
    }
  }

  private static final class BridgeHomeController extends HomeController {
    BridgeHomeController(
        Home home,
        HomeApplication application,
        ViewFactory viewFactory,
        ContentManager contentManager) {
      super(home, application, viewFactory, contentManager);
    }

    UndoableEditSupport bridgeUndoSupport() {
      return getUndoableEditSupport();
    }
  }

  /**
   * Noninteractive view proxies let controller model commands initialize
   * without opening Swing windows. Methods return deterministic neutral values;
   * plug-ins that require actual user interaction receive no fabricated input.
   */
  private static final class HeadlessViews implements InvocationHandler {
    static ViewFactory viewFactory() {
      return (ViewFactory)Proxy.newProxyInstance(
          ViewFactory.class.getClassLoader(),
          new Class[] {ViewFactory.class},
          new HeadlessViews());
    }

    static ContentManager contentManager() {
      return (ContentManager)Proxy.newProxyInstance(
          ContentManager.class.getClassLoader(),
          new Class[] {ContentManager.class},
          new HeadlessViews());
    }

    @Override
    public Object invoke(Object proxy, Method method, Object[] arguments)
        throws Throwable {
      if (method.getDeclaringClass() == Object.class) {
        if ("toString".equals(method.getName())) {
          return "RustPluginHost.HeadlessView";
        } else if ("hashCode".equals(method.getName())) {
          return System.identityHashCode(proxy);
        } else if ("equals".equals(method.getName())) {
          return proxy == arguments[0];
        }
      }
      Class<?> type = method.getReturnType();
      if (type == Void.TYPE) {
        return null;
      } else if (type == Boolean.TYPE) {
        return Boolean.FALSE;
      } else if (type == Byte.TYPE) {
        return Byte.valueOf((byte)0);
      } else if (type == Short.TYPE) {
        return Short.valueOf((short)0);
      } else if (type == Integer.TYPE) {
        return Integer.valueOf(0);
      } else if (type == Long.TYPE) {
        return Long.valueOf(0);
      } else if (type == Float.TYPE) {
        return Float.valueOf(
            "getScale".equals(method.getName())
                || "getPixelLength".equals(method.getName()) ? 1 : 0);
      } else if (type == Double.TYPE) {
        return Double.valueOf(0);
      } else if (type == Character.TYPE) {
        return Character.valueOf('\0');
      } else if (type.isArray()) {
        return Array.newInstance(type.getComponentType(), 0);
      } else if (List.class.isAssignableFrom(type)) {
        return Collections.emptyList();
      } else if (Collection.class.isAssignableFrom(type)) {
        return Collections.emptyList();
      } else if (Map.class.isAssignableFrom(type)) {
        return Collections.emptyMap();
      } else if (type.isEnum()) {
        Object[] constants = type.getEnumConstants();
        return constants.length == 0 ? null : constants[0];
      } else if (type.isInterface()) {
        return Proxy.newProxyInstance(
            type.getClassLoader(),
            new Class[] {type},
            new HeadlessViews());
      }
      return null;
    }
  }
}
