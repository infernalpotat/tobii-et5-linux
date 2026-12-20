# From stream data to tracking

[Driver reference](README.md) · [USB format](usb.md) · [Experiments](experiments.md)

Start with three independent questions. Did a complete row arrive? Did the tracker say the measurement was valid? Is the valid point on the display? A decoder that checks only the coordinate range can turn a placeholder into convincing but false gaze.

## Stream catalog

**Observed on hardware.** A catalog read (`0x04b0`) followed by a field-description query (`0x04ba`) for each stream returned nine entries with 70 nonempty field labels. The counts describe the schema. A live row may omit fields. The shipped gaze reader does not need to enumerate streams.

| Stream ID | Device label | Field labels | Evidence |
| --- | --- | ---: | --- |
| `0x0500` | `gaze` | 37 | Decoded in the USB client |
| `0x0501` | `image` | 5 | Metadata only |
| `0x0504` | `presence` | 2 | Physical metadata only. The game bridge generates presence separately. |
| `0x0508` | `image_collection` | 15 | Metadata only |
| `0x050e` | `primary_camera_image` | 6 | [Separate infrared trial](experiments.md#primary-infrared-camera) |
| `0x1770` | `algodbg` | 1 | Metadata only |
| `0x1771` | `is5_sync_stream` | 2 | Metadata only |
| `0x1772` | `log` | 1 | Metadata only |
| `0x1774` | `custom` | 1 | Metadata only |

We found no advertised head pose, yaw, pitch, roll or facial landmark field. The contents of opaque streams remain unknown. The [game emulator](../src/game.rs) advertises only the subset its clients need.

## Decode a gaze row

For data packets with kind `0x53`, stream ID `0x0500` and status zero, parse the body using the [typed field format](usb.md#typed-values-and-operations). IDs below are hexadecimal. These are selected fields with enough evidence to describe, rather than a reconstruction of all 37 labels.

1. Skip the two-byte prefix. Read a type `05` tag. Its low half must be `0x0bb8` (row) and its high half is the column count. The [decoder](../src/wire.rs) accepts 1 through 128.
2. Each column begins with tag `0x00020bb9`. Its two children are a type `02` column ID and a typed value. Index by ID. A point can precede its validity field.
3. Skip unknown values by length and, for structures, bounded recursive descent through the declared children. Reject duplicate IDs, truncation, invalid point encodings and trailing bytes. Only interpret validity after finishing the row.

| IDs | Interpretation | Use |
| --- | --- | --- |
| `02`, `08` | Left and right 3D eye origins in tracker coordinates | Both required for motion |
| `16`, `15` | Left and right origin validity, **in that order** on the tested unit | Both must equal 1 |
| `03`, `09` | Relative eye positions | Associated validity fields `1d`, `1e` |
| `04`, `0a` | 3D gaze points | Different from the eye origins |
| `05`, `0b` | Per-eye 2D points | Range diagnostics only |
| `07`, `0d` | Per-eye status | Count observed values. No general status legend established. |
| `17`, `18` | Eyeball centers | Firmware labels. Their relationship to calibration remains unclear. |
| `19`, `1a` | Sensor-relative positions | Constant in one comparison |
| `1b`, `1c` | Combined gaze validity and 2D point | Require `1b == 1` and a decoded `1c` |
| `20` | Unfiltered 2D point | Range diagnostic only |
| `22`, `24` | Display-relative eye origins | Associated validity fields `21`, `23` |
| `25`, `27` | Position guides | Associated validity fields `26`, `28` |

### Point encodings

| Structure tag | Coordinates | Each component |
| --- | --- | --- |
| `0x00021f40` | x, y | Type `04`, signed 64-bit integer divided by 2⁴² |
| `0x00031f41` | x, y, z | Type `04`, same scaling |
| `0x00021f43` | x, y | Type `03`, signed 32-bit integer divided by 2¹⁶ |
| `0x00031f42` | x, y, z | Type `03`, same scaling |

**Synthetic example.** A two-column row has tag `0x00020bb8`. Give field `1b` the value 1 and field `1c` a `0x00021f40` point with component integers `1099511627776` and `3298534883328`. It decodes to `(0.25, 0.75)`. On a 2560 × 1440 display this maps to `(640, 1080)` in continuous pixel coordinates from the top left. Changing only the validity value to zero gives **no gaze**. See `gaze_requires_both_a_point_and_its_valid_flag` in [wire tests](../src/wire.rs).

The client uses normalized screen coordinates, increasing right and down. Apply the on-screen test `0 ≤ x,y ≤ 1` separately. Preserve off-screen values through calibration and error measurement. If indexing a pixel buffer, handle the exact upper boundary explicitly. Gaze can remain valid while one eye origin is missing.

## Display placement

**Observed.** At a reported 4 × 4 mm display size, the ET5 delivered rows with coordinate fields present but no usable on-screen gaze or plausible pairs in a probe. A separate probe with a verified 597 × 336 mm display produced both. One setup cannot establish a universal reset size or a success rate.

**Implemented.** Display geometry describes the physical screen in millimetres. Gaze calibration corrects the individual's measurements in software. The two stages solve different problems.

The example setup assumes a flat, untilted screen with the tracker below it, a 10 mm gap and symmetric tracker marks. The [alignment view's model](../companion/src/alignment.rs) uses physical pixel positions, independent of desktop scaling. Guide spacing starts near 184 mm as a convenience. It is an approximate measurement. The known screen width and the midpoint of the guides determine the offset.

```text
offset_mm = ((left_px + right_px) / 2 - width_px / 2) * width_mm / width_px
corner_x  = centered_corner_x - offset_mm
```

The [placement model](../src/display.rs) rounds the offset to 1/16 mm. A positive offset places the tracker right of screen center, so the screen shifts left in tracker coordinates. For centered guides at 885 and 1675 on this example screen, the corners in write order are as follows.

| Corner | x (mm) | y (mm) | z (mm) |
| --- | ---: | ---: | ---: |
| Top left | −298.5 | 346 | 0 |
| Top right | 298.5 | 346 | 0 |
| Bottom left | −298.5 | 10 | 0 |

Moving both guides 100 pixels right gives a rounded offset of 23.3125 mm. Top-left x becomes −321.8125 mm. These values describe one installation. Recompute them for different hardware and follow the [write and recovery sequence](usb.md#changing-and-restoring-the-display).

## Software calibration

These are [Tracking Studio's fitting choices](../companion/src/fit.rs). The device receives no personal calibration coefficients.

1. Use nine targets at all combinations of 0.12, 0.50 and 0.88 on each normalized axis. Gather 16 stable readings spanning at least 400 ms per target. Each must be within 0.085 normalized distance of the others. One missed reading or outlier pauses progress. A second interruption or a gap over 120 ms between stable readings restarts that hold.
2. Take the median on each axis per target. Fit a two-by-two matrix by least squares to map the centered measurements to the centered target grid. For raw point `p`, the corrected point is `(0.5, 0.5) + M × (p − mean_raw)`. Reject degenerate, reversed or implausible fits.
3. Reserve four different points at x = 0.30 or 0.70 and y = 0.29 or 0.71. Measure Euclidean error in physical pixels. Require improvement over raw gaze and any previous fit, a mean at most 100 px and no individual check over 180 px. Keep the prior valid fit on failure.
4. Run a [separate full-screen test](../companion/src/accuracy.rs). Score the same readings with and without correction. Allow 650 ms to settle, ordinarily advance at 1.45 s, and wait up to 4 s if necessary. Fewer than eight readings leaves a point unscored. Report the overall mean only when all nine locations have scores.

A saved fit belongs to its display placement. Recheck it after moving the tracker. A successful fit establishes improvement on the check points, with no guarantee about other locations or later sessions.

## What two eye positions can tell you

The [motion estimator](../src/motion.rs) orders the two eye origins by increasing tracker x and forms `(dx, dy, dz) = B − A`. It uses angles in degrees after evaluating the following expressions.

```text
position = (A + B) / 2
yaw      = atan2(-dz, hypot(dx, dy))
roll     = atan2(dy, dx)
```

The client rejects pairs outside 30–100 mm separation, horizontal separation below 12 mm, depths outside 150–1600 mm or absolute x or y of 1000 mm or more. These are plausibility bounds. It averages 24 consecutive accepted pairs for neutral. The next valid pair can produce relative motion. A missing pair suppresses the output and clears smoothing. It breaks an unfinished centering run. After centering, the baseline survives loss. The smoothing weight for a new measurement is 0.35.

**Synthetic check.** For `A = (−14, 0, 642)` and `B = (34, 0, 606)` mm, the difference is `(48, 0, −36)`. Expect yaw about +36.87° and roll 0°. Reversing the input order should give the same result.

**Physical limitation.** These formulas describe the line between the reported eye positions. Turning the head can also move its midpoint. A rotation about the line through the eyes can leave both points unchanged, so pitch cannot be recovered from these points alone. Even yaw and roll were difficult to separate in [controlled movement trials](experiments.md#turns-and-tilts). Keep missing axes invalid.
