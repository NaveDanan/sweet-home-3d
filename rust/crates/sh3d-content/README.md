# sh3d-content

Rust content storage, digest, deduplication, and `ContentDigests` support for
Sweet Home 3D.

Implemented Java-compatible behavior:

- file, file-URL, and local ZIP-entry sources;
- source identity distinct from byte equality;
- exact entry bytes, logical content size, and SHA-1;
- whole-archive, home top-level-directory, and resource sibling-directory
  multipart rules;
- lexicographic multipart hashing with case-insensitive `LICENSE.TXT` omission;
- `ContentDigests-Version: 1` parsing and archive validation;
- first-seen deterministic digest deduplication and a stateful home content
  lookup context.

Still unported:

- HTTP/HTTPS and non-file JAR transport;
- full recovery of damaged ZIPs whose local headers omit compressed sizes;
- replacement of damaged home entries from the user's furniture or texture
  preferences;
- Java weak-reference digest/ZIP metadata caches;
- interruption checks during long reads;
- Java serialization of concrete `Content` subclasses;
- ZIP writing and saved-content name allocation (owned by the future SH3D
  writer milestone).
