# E2_L1 viewer camera and surface evidence

The source is the reference PC [packfile](../formats/pc-packfile.md), SHA-256
`1c368444377349c2c9b4214cf6b771ec333d963d730c8bbbabf61c48aa4cc38c`.
The observations combine offscreen viewer captures on RADV Vulkan with
camera rays intersected against decoded triangles before batching. Draw and
batch indices below are zero-based. A geometry ray can hit a surface whose
sampled alpha is subsequently discarded. [Model layout](../formats/pc-model.md)

## Sewer views

Run this from the project root with a local copy of the packfile. The camera
looks along the moving-platform section. Entry 508 contains region geometry,
two placements of `E2L1SewerPlatform` at `(6, 0.5, 131.5)` and
`(-8, 0.5, 131.5)`, and the nearby drain and water effects. The center ray
hits the mesh floor of the first platform at approximately
`(2.910, 1.000, 131.700)`.

```sh
cargo run --locked --release -p back2frights-viewer -- \
  --packfile /path/to/pc/Packfile.dat \
  --manifest E2_L1_LOAD_02 --extra-manifest E2_L1 --level \
  --camera fly --eye=-9,3.1,131.7 --yaw 90 --pitch -10 \
  --width 640 --height 480 --screenshot /tmp/e2-l1-sewer-platforms.png
```

For the tunnel downstream, use `--manifest E2_L1_LOAD_03` and
`--eye=-39.5,6.1,106.8 --yaw 90 --pitch -8` with the same options.
Entry 1530 contains the tunnel, pipework, the sewer raft and the collapsible
floor. The center ray reaches the queue 6 water sheet
`polySurfaceShape8209495` at distance 39.501. A ray closer to the bottom of
the viewport hits queue 7 water sheets 202 and 142 at distances 14.359
and 14.970. They use `diffuse_uvanim`, `E2AT_WaterGush_d` and
`E1HS_WaterGush_d`, respectively, with stored `diffuseColour`
`[0, 0, 0, 1]`. The viewer's lit preview adds a normal-dependent rim term
even when the albedo product is zero. At the same camera, the unlit view
removes the broad grey sheen from the water, tunnel ceiling and pipework
while retaining the brick pattern and light cones. The original effect's
UV timing and color computation still need runtime comparison.

## Region visibility and the earlier camera

At the platform camera, changing the source to
`--manifest E2_L1 --all-regions` brings distant city architecture into the
upper left. A ray at normalized viewport coordinates `(-0.8, +0.65)` from
center, with positive Y up, misses the single-region geometry and hits
`E2_L1_LOAD_01` draw 314, batch 4 (`ApartmentC3Shape`,
`e2at_brwnbrick2_d`) at distance 209.335 in the combined scene. The
root-level placements include explicit region load and unload triggers,
including `AREATRIGGER_Region02Load` and `AREATRIGGER_Region01Unload`.

The earlier camera at `--eye=-40,0,-72 --yaw 30 --pitch -8` looks along
the underside of the LOAD_05 carnival tents. In the baseline viewer at
1024 × 768, the LOAD_01-only render reproduces the solid grey panel on the
right, and the LOAD_05-only render reproduces the pink speckled effect across
the top. In the combined scene, the center ray hits LOAD_01 draw 478
(`BG3Shape`, `e2at_buildingbg_a`) at distance 7.198. The texture is present.
The merged-batch label in a viewer inspection can name another draw that
shares the material state. The distance and source-triangle identity
resolve the panel to the city backdrop.

A ray through the pink speckling at normalized viewport coordinates
`(-0.5, +0.74)` intersects two nearly coplanar, oppositely wound triangles
of LOAD_05 draw 34 (`pCubeShape502374640`, `diffuse_uvanim`,
`e1hs_lightfog_d`, stored queue 5, cull selector 2) at distances
17.203524 and 17.203530. The baseline combines two-sided rasterization with
depth writes. The queue-aware viewer removes the pink speckling at the same
camera using the authored cull selector and the queue's additive blend
without depth writes. This comparison changes both states together.

The files contain other coincident geometry. For example, all 36 triangles
of LOAD_01 draws 285 and 589 have matching position triples at a
0.0001-unit rounding grid. The two draws are named for the regular region
and the establishing shot, respectively, and both use queue 5 and
`e1hs_lightfog_d`. The original draw selection between those groups remains
open. The reference source search found a partial loose PC tree and the
original archive. A matching original-game frame was unavailable for this
comparison.
