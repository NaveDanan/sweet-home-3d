# Persist terrain and drawing sets as versioned typed elements

`Home.terrain` and `Home.drawing_set` are written to `Home.xml` as their own `<terrain>` and `<drawingSet>` elements carrying a `schemaVersion` and a JSON body serialized from the typed Rust model. Raw survey files travel inside the terrain as lossless import records, so a portable home never depends on an external survey path. Recovery uses the same writer.

Unlike the Site (ADR-0005), terrain is expensive to recreate, so silent loss through Java Sweet Home 3D is not accepted. The Java-serialized `Home` entry additionally carries the same payloads as the home properties `sh3d.terrain.json` and `sh3d.drawingSet.json`, which Java preserves. On load, a typed element wins; without one, a valid carrier property is migrated back into the typed field and removed.

## Considered Options

Nested XML elements for every survey object were rejected: tens of thousands of points and deeply nested profiles would add a large hand-written schema to the XML-first reader for no benefit in validation, which the typed model already provides. A string property as the primary store was rejected for the reasons in ADR-0005; here it is only a compatibility carrier.

## Consequences

A malformed payload never blocks opening the home: it is reported as a compatibility issue and kept verbatim with its original element attributes in a versioned envelope (`sh3d.terrain.unreadable`, `sh3d.drawingSet.unreadable`) so a re-save does not destroy or mislabel it; legacy plain-text values remain readable, and those internal keys are never written as ordinary `<property>` elements. A newer `schemaVersion` loads with defaults and warns that unknown data may be lost on save. The Java carrier is written with Java's long-string encoding, so large surveys are not limited by `writeUTF`'s 65,535-byte cap. Rust builds older than this feature report the new elements as unsupported, keep loading the home, and drop them on re-save; Java Sweet Home 3D keeps the carrier properties.
