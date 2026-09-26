# Store the Site as First-Class Home Data

The Site is an optional root object on `Home`, following the precedent of `Home.print` and `Home.background_image`, and is written as its own element in `Home.xml`. Saving also emits a Java-serialized `Home` for compatibility with Sweet Home 3D, which has no Site field, so a home opened and re-saved in Sweet Home 3D silently loses its Site.

## Considered Options

Storing the Site inside `Home.properties` would have survived that round-trip, because the property map is written into the Java stream and Sweet Home 3D preserves unknown home properties. It was rejected because encoding a rotated rectangle and its associated flags as stringly-typed key-value pairs is hard to validate, hard to evolve, and unpleasant to read. A Site is cheap to redraw, and round-tripping through Sweet Home 3D is a niche path, so the loss is acceptable.

## Consequences

The one piece of Site-related state that *is* stored in `Home.properties` is the user's dismissal of the "define a Site" advisory, so that "I don't want a Site for this home" travels with the home and survives a round-trip even though the Site itself would not.
