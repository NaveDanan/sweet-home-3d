# sh3d-plugin

This crate implements Sweet Home 3D r9047 archive compatibility plus a safe
Rust-hosted bridge for legacy-shaped `.sh3p` files:

- bounded `.sh3p` ZIP/JAR inspection;
- `ApplicationPlugin.properties` discovery in root or package folders;
- Java ResourceBundle base → language → country overlays;
- the eight mandatory metadata keys plus optional `id`;
- exact source examples for application/JDK and filename-version ordering;
- Java class-file name, visibility, abstractness, public no-argument
  constructor, and in-archive superclass-chain validation;
- reverse filename-version directory loading and first-name-wins behavior.
- first-folder/basename install and existence semantics with atomic replacement,
  recoverable quarantine removal, and guarded restore.
- an optional, bounded `ApplicationPluginBridge.properties` sidecar that keeps
  the archive loadable by the original Java `PluginManager`;
- localized Java `PluginAction` properties, bounded embedded icons, menu /
  toolbar registration metadata, enabled state, and mnemonics;
- per-home init/action/destroy lifecycle with isolated diagnostics;
- allowlisted undoable home-property commands, fixed controller action routing,
  preferences/model placeholders, and explicit host command callbacks.
- an opt-in live Java 8 host for controlled original bytecode plug-ins, using
  the bundled JDK and original Sweet Home 3D classes out of process;
- bounded capability-authenticated loopback IPC isolated from plug-in
  `System.out`, deterministic shutdown, remote stack diagnostics, and polling;
- full Home XML synchronization with stable object IDs, selection, action
  state, model collection/property events, preferences, controller access, and
  Java `UndoManager` undo/redo;
- an additional explicit trusted-desktop capability that runs plug-in
  lifecycle/actions on the Swing EDT with the system look and feel, a
  host-owned dialog root, focus activation, modal window support, and complete
  window disposal;
- digest-pinned native archive entries extracted into a per-session directory,
  supplied through `java.library.path` / `PATH`, and deleted at shutdown.

## Declarative bridge

The bridge file sits beside `ApplicationPlugin.properties` and uses Java
properties syntax:

```properties
bridgeVersion=1
actions=REPORT
lifecycle.init.command=home.setProperty
lifecycle.init.argument.name=plugin.state
lifecycle.init.argument.value=ready
REPORT.resourceBundle=com.example.Actions
REPORT.command=home.setProperty
REPORT.argument.name=plugin.report
REPORT.argument.value=${plugin.name}:${home.furnitureCount}
```

`Actions.properties` uses the original `PluginAction` keys such as
`REPORT.NAME`, `SHORT_DESCRIPTION`, `SMALL_ICON`, `MNEMONIC`, `TOOL_BAR`,
`MENU`, and `ENABLED`, with language and country overlays. Supported built-in
commands are `home.setProperty`, `home.removeProperty`, and
`controller.action`; other names are passed only to a host-provided allowlist.
No archive code or process is executed by the declarative path.

## Live legacy Java host

`ControlledJavaPlugin::approve` is an explicit trust decision. The resulting
archive may be launched with `JavaPluginSession`, which compiles the trusted
host adapter against the bundled Sweet Home 3D 7.5 JAR and runs the plug-in in
a child JVM. The adapter uses the original `PluginManager`, localized metadata,
`PluginAction`, `Home`, `HomeController`, `DefaultUserPreferences`, and
`UndoableEditSupport`. Rust receives complete model snapshots after init,
actions, explicit mutations, undo/redo, polling, and destroy.

`ControlledJavaPlugin::approve` remains headless and uses noninteractive view
proxies. UI and native access require the separate
`approve_with_capabilities` trust decision. Trusted desktop sessions use the
original `SwingViewFactory` and `FileContentManager`, execute init/actions,
mutations, undo/redo, and destroy on the EDT, install the localized system look
and feel, and make null-parent `JOptionPane` dialogs children of a deterministic
host owner. The host activates newly opened windows and reports locale,
look-and-feel, EDT, and live-window evidence over IPC.

Native entries are never discovered or extracted automatically. Each
`JavaNativeLibraryApproval` names one safe archive path and its expected
SHA-256. The complete archive is digest-pinned at approval, rechecked and copied
before launch, and only approved native bytes are extracted. Dependent DLLs may
be approved as additional entries. Unexpected child exits include bounded
stdout/stderr and JVM fatal-error logs; normal shutdown invokes plug-in destroy,
disposes every AWT window, exits the JVM, and removes the deployment directory.

Because the JVM is a separate process, public AWT APIs can't make its windows
native children of an arbitrary Rust HWND; host-owned AWT ownership, modality,
task switching, and focus are provided instead. Unapproved archives remain
inspection-only, and the declarative path never executes code.
