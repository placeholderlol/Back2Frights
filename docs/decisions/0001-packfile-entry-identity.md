# Identify packfile entries by archive and directory index

Accepted 2026-11-29.

The reference PC archive has 1,603 rows and 1,265 distinct stored name hashes. All 27 occurrences in each repeated-hash group decode to the same content in this copy. Runtime selection rules and the behavior of other releases remain unknown. [Format evidence](../formats/pc-packfile.md)

Within an open archive, the library preserves every row and uses its zero-based directory index to identify an entry. A hash lookup succeeds for a single match. Multiple matches produce an ambiguity error carrying the indices. The CLI exposes the same selection rules.

A future virtual filesystem can reuse this reader and supply its own path resolution when there is evidence for it. A persisted index needs an archive identity, since a different directory can assign that index to different content.
