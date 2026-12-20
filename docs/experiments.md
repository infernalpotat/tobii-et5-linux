# ET5 hardware and game experiments

[Driver reference](README.md) · [USB format](usb.md) · [Gaze and motion](tracking.md)

These results come from one USB `2104:0313` unit and one Linux setup. Separate experiments extended the basic client. In particular, the normal probe and Tracking Studio never request camera images. The observations below describe what worked and what still needs independent verification.

## Primary infrared camera

**Observed.** In one bounded trial we received 8-bit 280 × 280 infrared frames with a stride of 280 bytes alongside gaze. Both streams arrived at about 33 Hz with over nine seconds of overlapping delivery. At least one valid gaze reading arrived between images. Pixel data changed. The original display geometry was verified after shutdown.

A changing pixel can be sensor noise. This test did not establish what was visible, whether frames align exactly with gaze timestamps, or whether image-based orientation is accurate. No images were displayed, saved or sent to a game. The result agrees with the [independent Open-tobii camera observations](https://github.com/Krazubu/Open-tobii#the-interesting-part).

### Frame layout

The experiment sent two [subscription requests](usb.md#typed-values-and-operations) on endpoint `0x05` OUT, first for gaze `0x0500`, then for primary camera `0x050e`. Both data streams arrived on `0x83` IN. The camera row had tag `0x00060bb8` and six columns in the [same row format](tracking.md#decode-a-gaze-row). Match by ID. The following table describes what the experimental decoder accepted.

| ID | Field | Encoding and checks |
| --- | --- | --- |
| `01` | Timestamp | Type `06`, eight bytes. No clock mapping assumed. |
| `02` | Bits per pixel | Type `01` or `02`, 32 bits. Required value 8. |
| `03` | Width | Same integer encoding, positive pixel count |
| `04` | Stride | Same encoding, bytes between row starts, at least the width for this format |
| `05` | Height | Same encoding, positive row count |
| `06` | Image | Type `15`, four-byte big-endian byte count followed by pixel storage |

For the tested layout, pixel storage is `280 × 280 = 78,400` bytes. The image field's TLV length includes the four count bytes, so expect 78,404. Reject mismatches between the count, available bytes and checked product `stride × height`. At 8 bits per pixel, row `y` starts at `y × stride`. Compare only `width` bytes per row. Exclude padding, timestamps and headers when testing whether images change.

### Transport and privacy

- A single frame already exceeds the ordinary reader's 64 KiB buffer. The experiment used 128 KiB reads, a 256 KiB maximum complete message and space for one more read. These are implementation limits. Synthetic tests covered both split messages and two messages sharing a transfer. The live trial did not establish how often either occurs.
- Count receipts on a monotonic clock. Compute each rate from `(count − 1) / (last − first)` for a positive span. Overlap is the intersection of the two arrival intervals. Compare only pixels in memory and stop retaining the previous image as soon as a difference is found.
- Camera capture can include faces and surroundings. Get separate explicit permission and provide a visible stop control. The prototype bounded reads and closed the streaming session with `0x42` **before** display recovery. It cleared buffered fragments and opened a fresh control session on the same claimed handle, with a new handshake and no subscriptions, to restore and verify the saved display. If closure or restoration is unconfirmed, [stop and recover](../README.md#check-the-display-after-an-interrupted-or-unverified-change).

## Turns and tilts

**Problem.** With the game set to head-only input, roll was visible while turning left and right had little effect. We tested the [eye-line calculation](tracking.md#what-two-eye-positions-can-tell-you) before changing signs, gain or axis order.

| Test | Result | Implication |
| --- | --- | --- |
| Synthetic points with known rotations, translation and reversed endpoints | The decoder, estimator and adapter input preserved the expected yaw and roll | The formulas can distinguish those ideal geometries |
| Three runs with separate turn, tilt, forward and lean cues | Many head turns lost one or both eye origins. Surviving turns often produced more apparent roll than yaw, even before filtering. | Inspect valid-pair availability and unfiltered estimates first |
| Compare tracker origins, eyeball centers and display-relative origins | Similar angle responses on usable holds | Switching among those fields gave little separation |
| Compare relative positions, sensor-relative positions and position guides | Relative positions followed the tracker origins. Sensor-relative points were constant in one run. Guide depth changed, but some turns and tilts produced similar changes. | Guide depth alone is an unreliable yaw signal in these trials |
| Model the two eyes at equal range | The synthetic model suppressed yaw and produced apparent roll. Real range differences varied. | The model illustrates a possible failure mode. The firmware's method remains unknown. |

The physical cues specified movement direction without an independent angle measurement. They cannot establish an absolute error in degrees. To reproduce the comparison, hold each cue for five seconds, exclude the first 1.5 seconds, and compare valid-pair fractions separately from angle means. Include returns to neutral and repeat each direction. In our comparison a mean required at least 15 usable frames. Missing holds should remain missing.

A simple axis swap cannot reliably separate responses that point in nearly the same direction in the yaw–roll plane. Amplifying small differences can amplify noise. Reliable yaw and independent pitch remain open problems.

## Star Citizen and Wine

The game-facing protocol has two paths. A driver can validate the physical USB reader without either service.

| Path | What the prototype supplies | Where to look |
| --- | --- | --- |
| Gaze and presence | TTP subset on IPv4 loopback port 4455, without the eight-byte USB envelope. Presence comes from available tracking data. Client requests never pass through to USB. | [TCP implementation](../src/game.rs) |
| Head movement | A Wine process accepts motion records on standard input, handles named pipes and sends events to the client's callback pipe. | [Adapter](../wine/adapter.c) and [event layout](../wine/protocol.h) |

The **private adapter input** is 28 bytes, little-endian. Bytes 0–3 are ASCII `ET5P`, bytes 4–7 a 32-bit validity value (0 or 1), then five 32-bit floats for relative x, y, z in millimetres and yaw and roll in radians. This is our internal record. The Windows service sends a separate `sesp` message. Its movement event adds a provisional 600 mm baseline to z and leaves pitch invalid. Keep degrees and radians explicit at the conversion boundary.

The adapter offers `ETDefaultPIPE` for discovery, two marker names beginning with `TOBII-` and `TOBIIPRP-`, and `streamengineservices` for the service. A synthetic device identity and capability responses allow interoperability tests. These values do not describe a physical device. Loopback clients can request gaze and presence, and processes sharing the Wine prefix can request motion. Use generated data for integration tests unless the user explicitly enables sharing.

### Diagnosing a stationary cockpit view

1. **Check startup order.** Late-start tests produced no camera motion. In a longer trial the RSI Launcher was already running, the adapter shared the game's Wine server and the services were ready before launching the game. The cockpit then moved. A fresh game process and longer test window also changed, so startup order is a strong lead.
2. **Look for actual subscriptions.** A listening port, empty TCP connection or available pipe alone is weak evidence. Gaze and presence subscriptions and an acknowledged head-service start accompanied success. Discovery counters could remain zero.
3. **Isolate the axes.** In a separate build, seated Input Mix 1.00 responded to simulated ±6° and ±17° yaw with pitch marked unavailable and with valid zero pitch. The missing pitch flag did not prevent simulated yaw on that setup.
4. **Compare physical input.** A separate calibrated bridge trial produced responsive gaze and visible roll. Horizontal turning remained unreliable. Check valid eye pairs and raw estimates upstream of Wine before adjusting game sensitivity.

These observations do not establish sustained compatibility, reconnection behavior or support for every game version. The [repository's bridge instructions](../README.md#experimental-game-bridge) describe the available build. Its short simulation and basic live path differ from the longer diagnostic and calibrated experiments.
