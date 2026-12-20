# USB session and packet format

[Driver reference](README.md) · [Stream decoding](tracking.md) · [Experiments](experiments.md)

The ET5 uses a vendor interface. Our Linux client talks to it from user space with [libusb](https://libusb.sourceforge.io/api-1.0/group__libusb__syncio.html). The two common framing mistakes are using one byte order throughout and counting the outer header twice.

## Session sequence

This recommended sequence follows [Tracking Studio's aligned session](../src/usb.rs). Use one handle throughout. If the tracker disconnects, end the session. Keep saved state tied to the original unit.

| Step | Operation | Details |
| --- | --- | --- |
| 1 | Open and claim | USB vendor `2104`, product `0313` (hex), interface 0. Use ordinary user access. The [optional udev rule](../udev/70-tobii-et5.rules) grants active desktop access. |
| 2 | Open session | Control OUT, `bmRequestType=0x41`, `bRequest=0x41`, value, index and data length all zero |
| 3 | Negotiate | Send `0x03e8` (HELLO) at sequence 0. Require a successful matching reply. |
| 4 | Query | Send `0x0596` to read the display. For a read-only display check, go straight to step 6. |
| 5 | Optional streaming | After consent and any required [display setup](#changing-and-restoring-the-display), subscribe with `0x04c4`. Dispatch by message kind and stream ID. |
| 6 | Clean up | For the normal gaze path, restore any temporary display change and verify it. Close an opened session with the same control fields as step 2 except `bRequest=0x42`. Release interface 0 and close the handle. |

The [command-line probes](../src/main.rs) use a different order. The ordinary probe subscribes first and reads geometry after sampling. The temporary DP-2 probe subscribes before checking or setting the display, then starts measuring only after successful verification. The display-only check skips subscription entirely.

Bulk requests go to endpoint **`0x05` OUT**. Replies, events and data share **`0x83` IN**. The reference uses 750 ms per USB operation and a two-second command loop. A blocking transfer can outlast a loop deadline. In a bounded capture, limit each transfer to the remaining time and abort before the timeout rounds to zero. libusb treats zero as unlimited. Check actual transfer counts, including partial transfers on timeout.

## Framing

Offsets start at the first byte of the USB envelope. Every row below is a 32-bit word. The inner protocol is commonly called TTP. See [packet construction](../src/wire.rs) and [earlier ET5 transport observations](https://github.com/simonvc/tobii_ffg/blob/main/PROTOCOL.md).

| Offset | Byte order | Meaning |
| ---: | --- | --- |
| 0 | Little | Direction, 0 outbound or 1 inbound |
| 4 | Little | Envelope length, with the counting conventions below |
| 8 | Big | Kind, `0x51` request, `0x52` reply, `0x53` stream, `0x4e` notification |
| 12 | Big | Sequence. Increment for each request within the session. |
| 16 | Big | The client emits zero on requests. The emulator uses one on non-requests. Its general meaning is unconfirmed. |
| 20 | Big | Operation on a request or reply, stream ID on a stream packet, event ID on a notification |
| 24 | Big | Status, zero for success |
| 28 | Big | Body length in bytes, excluding both headers |
| 32 onward | Mixed fields | Body, possibly empty |

For a body of `N` bytes the full USB message has `32 + N` bytes. Outbound offset 4 contains `24 + N`. Inbound the decoder accepts either `32 + N` or `24 + N`. Independently require the full inner length. These are parser rules. We did not establish that one firmware emits both conventions.

The ordinary reader requires exactly one complete message in a 65,536-byte transfer. A general reader should buffer incomplete bytes, check length arithmetic and a size limit before allocating, consume exactly one message and keep any remainder. Stop on contradictory lengths. See the [larger camera experiment](experiments.md#primary-infrared-camera) for tested limits.

### Matching replies

Accept a response only when kind, sequence **and** operation match the request, and status is zero. A stream row can arrive while a reply is pending. Handle it separately without extending the deadline. On display operations the ET5 can also send a successful `0x4e` notification with ID `0x05aa`. We saw it before readback replies during both setup and restoration. Continue waiting for the actual reply. Stop on an unexpected response, rejection or timeout and preserve any cleanup errors.

## Typed values and operations

Most bodies start with two zero bytes. The display read request has **zero body bytes**. Each typed value then starts with a one-byte type and a four-byte big-endian byte length, followed by that many bytes. This is type–length–value encoding (TLV). Check remaining bytes before each read.

| Type | Value used here |
| --- | --- |
| `01`, `02` | Four-byte integer. IDs and required gaze flags use `02`. Some diagnostic fields accept either. |
| `03` | Signed 32-bit fixed point, divide by 2¹⁶ |
| `04` | Signed 64-bit fixed point, divide by 2⁴² |
| `05` | Four-byte structure tag. Upper 16 bits count following children, lower 16 identify the structure. Children follow the tag's four-byte value. |
| `06` | Eight-byte timestamp field in the camera test. Timing measurements used the host clock. |
| `15` | Byte block in the camera experiment. A four-byte count precedes the bytes. |
| `17` | List with a four-byte element count followed by the elements |

Type codes above are hex. Counts and numeric payloads here are big-endian. In the following recipes, `u32` means a type `02` field and `list` a type `17` field. Include the two-byte prefix unless the body is empty.

| Operation | Request body or purpose |
| --- | --- |
| `0x03e8` | One list. Count 9 followed by nine **unwrapped** 32-bit versions from `0x00010000` through `0x00010008`. Body 47 bytes, USB message 79 bytes. |
| `0x04b0` | Stream catalog, read in a separate metadata experiment |
| `0x04ba` | Field descriptions for one stream, read separately. See the [observed catalog](tracking.md#stream-catalog). |
| `0x04c4` | `u32(stream ID)` followed by an empty list containing a zero count. Gaze is `0x0500`. |
| `0x0596` | Read display, empty request. Reply carries three corners. |
| `0x05a0` | Set display. Use only with the [safeguards below](#changing-and-restoring-the-display). |

The emulator's metadata is a compatibility subset. Its responses cannot establish the physical catalog or prove a USB operation is supported.

## Packet examples

Synthetic hex fixtures, independent of any person's tracking data. Each block is one complete outbound message. Whitespace separates bytes. Sequence numbers are examples.

**Read display, sequence 1** — 32 bytes. The USB length is 24 and the body length is zero.

```text
00 00 00 00 18 00 00 00
00 00 00 51 00 00 00 01 00 00 00 00
00 00 05 96 00 00 00 00 00 00 00 00
```

**Subscribe to gaze, sequence 7** — 52 bytes. The USB length is 44 and the body length is 20.

```text
00 00 00 00 2c 00 00 00
00 00 00 51 00 00 00 07 00 00 00 00
00 00 04 c4 00 00 00 00 00 00 00 14
00 00 02 00 00 00 04 00 00 05 00
17 00 00 00 04 00 00 00 00
```

An empty successful acknowledgement of that subscription could look like this with the inclusive length convention.

```text
01 00 00 00 20 00 00 00
00 00 00 52 00 00 00 07 00 00 00 01
00 00 04 c4 00 00 00 00 00 00 00 00
```

Run `cargo test --locked --offline --lib wire::tests` and `cargo test --locked --offline --lib usb::tests` from the repository root. These use synthetic data and require the [build prerequisites](../README.md#build-and-test-without-hardware).

## Changing and restoring the display

A write changes tracker state. First implement read-only inspection and a recovery path. The [display guard](../src/display.rs) is deliberately specific to the [tested setup](tracking.md#display-placement).

1. Save all three corners in memory. Require a rectangular 4 × 4 mm starting area. Refuse any other existing setup. A size alone cannot restore the original coordinates.
2. Encode top left, top right and bottom left as three signed 3D points, each tag `0x00031f41` with three type `04` values. Append tag `0x00010100` and one type `02` value of decimal `12345`. Including the prefix, the body is 164 bytes. The reader accepts bare corners or that exact suffix.
3. Send SET once. Wait for its own successful acknowledgement **before** sending a fresh GET. An early read can return the old geometry. Verify every corner against the target before using samples.
4. On a failed SET exchange use a read for recovery only. If the target is confirmed, attempt restoration even though sampling was refused. If the state is uncertain, stop without a blind write.
5. On exit, including cancellation or a decoding failure, restore the saved corners following the same SET, acknowledgement, GET and exact comparison sequence. Preserve errors from both capture and cleanup.

A successful permission cleanup says nothing about display state. On uncertain restoration stop, reconnect the ET5 and follow the [display-only recovery procedure](../README.md#check-the-display-after-an-interrupted-or-unverified-change). That check can confirm reset dimensions at the time of the check. It cannot recover a lost snapshot.
