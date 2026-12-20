# Tobii Eye Tracker 5 driver reference

This is an independent record of what we could implement and verify on Linux with a USB `2104:0313` Eye Tracker 5. Start with the wire format if you are writing your own client. For running this project, see the [application README](../README.md).

| Goal | Start here | First useful result |
| --- | --- | --- |
| Communicate with the ET5 | [USB and packet format](usb.md) | Match a reply to a request and read the display without starting a stream |
| Get usable samples | [Stream catalog and gaze fields](tracking.md) | Decode a valid point and distinguish off-screen gaze from tracking loss |
| Fit a screen and correct gaze | [Display placement](tracking.md#display-placement) and [software calibration](tracking.md#software-calibration) | Verify the corners, then measure error on new targets |
| Investigate head tracking | [Eye geometry](tracking.md#what-two-eye-positions-can-tell-you) and [infrared camera](experiments.md#primary-infrared-camera) | Reproduce the axis tests and understand their limits |
| Connect a game | [Star Citizen and Wine](experiments.md#star-citizen-and-wine) | Test discovery, gaze and rotation independently |

## First implementation

1. Match the [synthetic packet examples](usb.md#packet-examples) offline. Reject a truncated packet even when its outer length looks plausible.
2. Open one session, negotiate a version, query display geometry and close. No subscriptions or geometry changes are necessary for this check.
3. With the user's consent, subscribe to gaze. Count decoded rows, valid gaze, on-screen gaze and valid eye pairs **separately**. A steady stream of rows can contain zero useful measurements.
4. If the display size is implausible, investigate [geometry and recovery](usb.md#changing-and-restoring-the-display) before changing validity checks. Keep calibration and any application bridge downstream of the decoder.

Treat tracking, camera capture and sharing as separate user decisions. Start with synthetic inputs. For hardware debugging, prefer counts, message sizes and status codes. Keep images, individual measurements, profiles, hardware identifiers unique to a unit and raw captures out of issues and test fixtures.

## Reading and extending the evidence

**Observed** means a physical ET5 or game session exhibited the behavior. Results come from one setup. **Implemented** describes this repository's decisions, including limits and heuristics. **Synthetic** means a constructed example or test double. **Experimental** marks separate prototypes whose behavior may be absent from the checkout. No claim covers every firmware version.

When a finding changes, update the relevant page alongside the code. Include the model, operation or field ID, units, evidence type, conditions, expected result, and what remains unknown. Link the smallest reproducible test or public source. Use invented coordinates for examples. Keep conflicting results visible until a test resolves the difference.

The repository's [interoperability references](../README.md#interoperability-references) credit earlier public work. These pages describe our own implementation and observations. They are an evolving reference, independent of Tobii.
