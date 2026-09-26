# sh3d-platform

Desktop compatibility services kept independent from the application shell:

- r9047-compatible single-argument and `-open <file>` parsing;
- typed `.sh3d` / `.sh3x`, `.sh3f`, `.sh3t`, `.sh3l`, and `.sh3p` activation;
- bounded authenticated-by-capability loopback forwarding to a primary process;
- stale activation-state recovery and safe shutdown cleanup;
- deterministic HKCU Windows association data using
  `"SweetHome3D.exe" -open "%1"`.

The registry plan is returned as data or an importable `.reg` string. It is
never applied implicitly. The app shell owns presentation and dispatch of
received `LaunchRequest` values.
