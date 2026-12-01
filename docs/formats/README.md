# Format notes

Keep one note per file format once there is enough evidence to describe it. Include the observed release and files, their relationship to the [installation inventory](../research/), and the layout facts a reader can verify. Where known, record byte order, offsets, field sizes, encodings, and version differences.

Label inferred fields and open questions. Include the observations that support an inference and what would confirm it. Link the research or reproduction steps and any independently authored test fixtures. Keep extracts of original game data outside the repository.

[PC Packfile.dat](pc-packfile.md) documents the verified directory, entry wrappers and compression in the reference copy.

- [PC .files manifests](pc-hunk-manifest.md)
- [PC .hnk containers](pc-hunk.md)
- [PC ClankBodyTemplate collision](pc-collision.md)
- [PC EntityPlacement](pc-entity-placement.md)
- [PC Level regions and area triggers](pc-regions.md)
- [PC RenderTextureSet](pc-texture.md)
- [PC RenderModelTemplate and embedded clip directory](pc-model.md)
- [PC TSEDataTable](pc-datatable.md)
- [PC SqueakSample and SqueakStream audio](pc-audio.md)
- [PC In-Engine Cutscenes (`EntityCutSceneManager`)](pc-cutscene.md)
