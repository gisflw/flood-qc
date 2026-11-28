# Simplify observation storage

Use the legacy station/series/value organization and earlier Rust relational
schema as the starting point. Keep the current acquisition, review, preparation,
execution, retention and replay workflows.

Replace generic hashed metadata rows with explicit SQL tables and natural keys.
Keep immutable scientific revisions and append only changed values. Remove row,
metadata and revision membership digests, verification scans/caches, signed-zero
side columns and duplicate identity/variable-set bookkeeping. Numeric values use
ordinary SQLite numbers and NULL; positive and negative zero are equivalent.
File checksums still identify acquired evidence and registered inputs.

Acceptance covers actual SQL structure, atomic acquisition and recovery, missing
versus absent values, numeric precision, ordered corrections, historical reads,
publication, retention, pruning and replay after changed samples. Compare regional
scientific products with the preserved same-host baseline in a disposable
workspace. Existing workspaces and frozen evidence remain untouched. Update the
supported contracts and migration checklist; run repository checks and complete
the release handoff.
