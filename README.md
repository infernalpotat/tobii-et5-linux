# Tobii ET5 for Linux

An independent, experimental Linux client for the Tobii Eye Tracker 5 (USB `2104:0313`). It reads gaze and estimates head movement over USB. Tracking Studio adds software calibration, a full-screen accuracy check and a Wayland gaze overlay.

**Start with the simulator.** Live mode currently assumes a 2560 × 1440 display measuring 597 × 336 mm, with the tracker mounted below it. The desktop overlay requires the output name `DP-2`. Live setup temporarily changes the tracker's display geometry. Read [display recovery](#check-the-display-after-an-interrupted-or-unverified-change) before connecting hardware.

**Building your own driver?** Start with the [ET5 driver reference](docs/README.md). It includes example packets, the stream and field maps, display setup, and results from separate infrared and game experiments.

**Status** — Gaze works on the tested ET5. Head turns can appear as roll, and pitch is unavailable. Accuracy and sustained tracking quality remain unverified. This version of the Wine bridge has synthetic test coverage. [Separate cockpit trials](docs/experiments.md#star-citizen-and-wine) used experimental builds.

## Quick start

On Linux, install Rust, the libusb development files and a working OpenGL desktop. See [build requirements](#build-and-test-without-hardware) for tested versions. The launch scripts use Cargo offline. Populate the dependency cache once before starting the simulator.

```bash
cargo fetch --locked --manifest-path companion/Cargo.toml
bash companion.sh
```

## Tracking studio

### Launch from KDE

To install for your KDE account, run `bash companion/install-kde.sh` from the project directory after fetching the dependencies. Open **Application Launcher → Utilities → Tobii Tracking Studio** or search for **Tobii**. The first live launch opens full-screen [display alignment](#align-the-display). With a valid saved profile, the app opens the [dashboard](companion/saved-dashboard.png) and **starts tracking automatically** once the window is focused on a display matching DP-2. For generated gaze and head motion without tracker or profile access, right-click the launcher and choose **Launch Simulator**.

The KDE entry starts the installed build directly. It never requests sudo. If the tracker is disconnected, access is unavailable or another live instance of this launcher is open, a dialog explains how to proceed. Close with **End live** or the window close button. Let cleanup finish before unplugging the ET5. If a live session fails, follow the recovery dialog.

The installed build is independent of the source folder. To refresh it after code changes, close Tracking Studio and run `bash companion/install-kde.sh` from this project. The installer uses the offline release build, desktop-file-utils, KDialog, flock and KDE Frameworks 6. It installs only for the current account and leaves the profile and USB rule alone.

The launcher, program and icon use `$XDG_DATA_HOME` (normally `~/.local/share`). To uninstall, close the app and remove only its `applications/local.et5.TrackingStudio.desktop`, `icons/hicolor/scalable/apps/local.et5.TrackingStudio.svg`, and the two files `launch.sh` and `et5-companion` in `local.et5.TrackingStudio/`. Run `kbuildsycoca6` to refresh the menu.

### Launch the simulator from source

Start in a terminal in this directory. The default command generates gaze and head motion locally. It opens no tracker, needs no sudo and uses no game services.

```bash
bash companion.sh
```

![Tracking studio showing simulated gaze, a head pose and a simulated calibration result](companion/preview.png)

The mint marker shows gaze in a miniature of the screen, with a short trail. **Off screen** means the estimated point is outside the display. **No gaze** means no valid point is available. The head follows estimated yaw, roll and movement along three axes. **Recenter** learns a fresh neutral pose from 24 consecutive valid pairs. **Freeze view** pauses the visualisation only. Tracking continues when the view is frozen or the app is minimised.

### Live preview on DP-2 from source

Close other tracker software. Use the confirmed 2560 × 1440 DP-2 screen with the ET5 beneath it. For terminal diagnostics, run as your normal desktop user.

```bash
bash companion.sh --live-dp2
```

The launcher builds offline and uses existing USB access when available. With the [ET5 udev rule](#et5-usb-access) active, launch and exit require no sudo password. **There is no session timeout.** Tracking starts automatically with a valid saved profile on a focused matching display, or when you select **Continue** during setup. A device error ends the session without switching to simulated data.

Choose **End live** or close the window to stop tracking. Wait for the terminal to confirm display restoration. With the udev rule, access is managed by the desktop and there is no temporary permission to remove. If the launcher had to grant temporary access instead, keep the terminal open until removal is confirmed. After a long session, [sudo](https://man.archlinux.org/man/sudo.8.en) may ask for your password again to remove that temporary grant. If cleanup is interrupted or verification fails, unplug and reconnect the tracker and run `bash probe.sh --check-display` before retrying.

### ET5 USB access

The [ET5 rule](udev/70-tobii-et5.rules) is optional. If installed under `/etc/udev/rules.d/70-tobii-et5.rules`, it allows passwordless access for the active desktop user. It matches USB device nodes for vendor `2104` and product `0313`. The desktop grants access to the active local user through [systemd's uaccess mechanism](https://github.com/systemd/systemd/blob/main/src/udev/udev-builtin-uaccess.c). This applies to every matching tracker, even when the companion is closed. Other programs running as that user can also access the tracker. The rule starts no tracking process.

To undo the installation, close tracker applications and compare the installed file with the project copy from this directory. The following command removes the rule only if the contents match. If the comparison fails, inspect the differences before changing anything.

```bash
cmp udev/70-tobii-et5.rules /etc/udev/rules.d/70-tobii-et5.rules &&
    sudo rm -- /etc/udev/rules.d/70-tobii-et5.rules &&
    sudo udevadm control --reload
```

Then unplug and reconnect the tracker to clear the previous device permissions. The launcher can still request temporary access when needed.

### Align the display

1. With no usable profile, live setup opens directly on the two guides. To repeat setup, choose **Align display** at the bottom right of the dashboard. If alignment opens on the wrong screen, choose **Return to window**, move to DP-2 and select **Enter full screen**. The app checks size and focus. It cannot distinguish identical monitors by size alone.
2. Look straight at the screen. Drag each dashed guide until its lower end lines up with the middle of the corresponding white mark on top of the ET5. Click a guide or press **Tab** to focus it. Use **Left** or **Right** to move one pixel, or hold **Shift** to move ten pixels. **Reset lines** returns to the centered starting position, about 184 mm apart.
3. Select **Continue** to apply the placement and start eye calibration. **Esc** before confirmation exits first setup without opening the tracker. During realignment, **Esc** returns to the dashboard with the previous settings. The simulator starts on its own dashboard and offers alignment through **Align display** or the first **Calibrate gaze**.

[Preview the alignment screen](companion/alignment-setup.png)

The companion uses the midpoint of the guides to position the 597 × 336 mm area horizontally. It assumes symmetric marks, a 10 mm vertical gap and zero tilt. It verifies the temporary display change before requesting gaze. During realignment the current stream stays active while you adjust the guides. **Continue** ends that stream, restores and verifies the original area, then starts a fresh session on the same tracker. If cleanup fails, the app stops. The separate command-line probe still assumes a centered tracker.

### Calibrate your gaze

1. Face forward when tracking starts. To repeat only the eye targets, choose **Recalibrate** or **Calibrate gaze** on DP-2.
2. Keep your head steady and look at the center of each dot. The ring needs 16 stable readings over at least 0.4 seconds. One missed reading or gaze jump pauses the ring without counting that reading. A second interruption during the same hold or a gap longer than 120 ms between stable readings restarts just that dot. A brief message at the bottom names the dot and explains what happened. Press **Esc** or **Cancel** to stop the trial and keep any correction that still matches the alignment.
3. Nine points fit an offset, scale and skew correction. Four other points compare mean target error in DP-2 pixels before and after. A rejected trial leaves any active fit in place. **Reset** clears the session correction. In simulation the generated gaze follows the dots automatically. Its error measures the simulated run only.
4. Choose **End live** and keep the tracker connected until the terminal confirms display restoration and, if applicable, removal of temporary USB access. If interrupted or uncertain, reconnect the ET5 and run `bash probe.sh --check-display`. See [display recovery](#check-the-display-after-an-interrupted-or-unverified-change).

The software correction affects the companion preview, accuracy check and desktop bubble. No tracker calibration commands, image capture, gaze recording, game forwarding or network listeners are used. The graphical readouts are visible on your desktop. Controls support keyboard navigation with Tab and activation with Space or Enter.

### Save and reuse your DP-2 setup

1. The first validated live setup saves automatically if no profile exists. Look for **Saved calibration active** and the four-point error result. If saving fails, the correction still works for this session. **Save profile** retries the save.
2. On the next live launch, face forward for head centering. If the dashboard says **Saved profile ready**, move the window to DP-2 and focus it. Check accuracy if your seating position has changed.
3. After **Align display** or **Recalibrate**, the existing file stays unchanged unless you select **Update profile** and then **Confirm update**. Applying changed guides clears the previous gaze correction in memory. If you cancel the eye targets afterward, the new alignment stays active with uncorrected gaze. Select **Calibrate gaze** to try again or relaunch to restore your saved setup. **Reset** affects only the current session.

One unencrypted file stores the DP-2 setup, guide positions and six correction values. It contains no samples, images, device identifiers or scores. The default path is `~/.config/et5-companion/profile-v1`. An absolute `XDG_CONFIG_HOME` replaces `~/.config`. The directory and file are private to your account (0700 and 0600). Software running as you can read them. The simulator never loads or saves profiles.

If a file is incompatible or fails the privacy checks, manual setup remains available and the app leaves the file alone. Close the app and move the file aside before starting over. To forget the profile, remove that file while the app is closed. A forced exit during saving can leave a private `.saving-<number>` file in the same directory. You can remove it with all companion sessions closed.

### Check gaze across the whole display

Move Tracking studio to DP-2 and select **Gaze accuracy**. The center dot of the mint ring follows the current gaze estimate across the full screen without extra smoothing. If the point leaves the display or tracking drops, the ring disappears. Calibration is optional. With a successful calibration, **Show raw** and **Show calibrated** switch the marker and results without changing the fit.

Select **Start check** and look at each highlighted target. The bubble hides during the check. Each point normally takes 1.45 seconds. If fewer than eight readings have arrived, keep looking at the dot. The counter shows progress and the app waits up to four seconds total per point. Allow roughly 13–36 seconds without interruptions. Losing full-screen focus restarts the current point. The results and live bubble stay open until you repeat the check, return to the dashboard or exit.

The results show the average distance from each target in 2560 × 1440 screen pixels. Smaller is better. Compare raw and calibrated values from the same trial, especially at the top and right edges. **No score** means too few valid readings. The overall mean requires all nine scores. **Repeat check** starts over. **Esc** or **Back** discards the check and returns to the dashboard.

The live check recognises the DP-2 pixel dimensions and the logical dimensions at 120% scaling. It cannot identify the connector by size alone. The simulator follows the marks automatically. [See a simulated raw result](companion/gaze-check.png).

### Show gaze over desktop applications

Choose **Desktop bubble** on the dashboard. A translucent ring follows the session estimate on DP-2 while you use other windows. The desktop ring uses light smoothing. Live gaze is mint and simulated gaze is gold. The overlay requests no mouse or keyboard input. It can be visible to people nearby and in screen recordings. It does not read your desktop, move the pointer or send data to the game.

Return to Tracking studio and choose **Hide bubble** or press **Esc** with the companion focused. Freezing the view, resetting calibration, entering either full-screen mode or ending the session also turns it off. This mode requires a Wayland desktop supporting layer shell and an output named DP-2 running at 2560 × 1440. If unavailable, the full-screen check remains usable.

## Run the hardware check

Use a normal terminal in the project directory. Close any other tracker software first. The ordinary probe uses the tracker’s current display settings. The 4 × 4 mm reset area can result in no usable samples. For a matching physical display, see the opt-in [temporary DP-2 test](#temporary-dp-2-test).

```bash
bash probe.sh
```

The script builds offline, checks for exactly one ET5 and uses existing USB access if available. For supported root-owned USB permissions it can request sudo to grant this account temporary access to that device only. The driver runs as the normal user. Other software under that account can also access the device during the test. The script refuses unexpected permissions and checks restoration on exit. If interrupted before cleanup or restoration cannot be verified, unplug and reconnect the tracker. Do not run the script as root.

Face forward for about one second to establish neutral. Look between the left and right edges, turn your head both ways, then tilt it. The test lasts ten seconds and prints counts and ranges. It opens no network listener. No images, individual samples, serial numbers or calibration files are recorded.

- **Frames** count decoded notifications. **On-screen gaze** counts valid points inside the display. **Head estimates** require two plausible eye origins after 24 consecutive valid pairs.
- The movement check requires at least ten usable samples of each kind, horizontal travel of 5% of the display and a yaw span of 2°. These provisional thresholds only detect obvious lack of movement. They do not measure accuracy.
- If USB access fails, check the connected device, existing access and competing clients. A rejected command, timeout or unexpected packet stops collection. Record the error and stop there. The ordinary probe and game modes leave display geometry alone. No mode resets the tracker, negotiates restricted capabilities, flashes firmware or writes calibration.
- If a packet fails validation, keep the stage and byte counts from the error. The reader accepts complete messages whose outer length includes or excludes the eight-byte USB header. It checks the inner length separately. A short or split message still ends the probe. No raw USB capture is needed.

### Reading the diagnostic summary

The probe counts coordinate fields separately from their validity flags. A field can be present on every frame yet contain an unusable placeholder. The counters beginning with **Gaze fields** distinguish combined gaze passing flag 1b from the per-eye and unfiltered coordinates that merely fall inside the display. The latter are diagnostic only. **Eye pairs** distinguishes reported coordinates, plausible geometry, pairs that also pass flags 15 and 16, and the longest uninterrupted run of accepted pairs. A run of 24 centers the tracker. The next accepted pair can produce the first estimate.

Status and flag identifiers are hexadecimal. A present count of zero means the probe did not find a recognised value for that field. The counters report how often supported fields had specific values. The ordinary probe reads the display dimensions after sampling, including on successful runs. These dimensions describe what the tracker thinks the display looks like. They cannot establish calibration accuracy. If reporting a problem, omit raw USB dumps and personal data.

### Check the display after an interrupted or unverified change

If a previous run reported **Original display unverified**, an uncertain state, or an early unchanged 4 × 4 mm reading, stop the temporary test. Unplug and reconnect the tracker, then run only the display check.

```bash
bash probe.sh --check-display
```

This uses the same temporary USB access when needed. It opens a session, negotiates the protocol and reads the display once. It skips the gaze subscription and sends no display changes. It checks for a rectangular 4 × 4 mm area using the same guard as the temporary test. A match confirms the reset dimensions at the time of the check. It cannot establish the exact corners held in a previous session. Verify the reset dimensions and USB cleanup before retrying.

### Temporary DP-2 test

Use this option only with the ET5 centred under the confirmed DP-2 screen (2560 × 1440, 597 × 336 mm). It assumes a 10 mm gap from the tracker origin to the screen’s lower edge and zero tilt. These are estimates. The option does not detect the monitor or calibrate the user’s eyes.

```bash
bash probe.sh --temporary-dp2
```

The test saves the three display corners in memory. It proceeds only for a rectangular 4 × 4 mm starting area. It sends one temporary display change, waits for the tracker to acknowledge that command, then reads the corners back. Both checks must succeed before sampling and again to confirm restoration. Face forward for two seconds when the verified DP-2 message appears, then look across the screen, turn and tilt. The ten-second run uses the same validity and motion checks as the ordinary probe. The aim is to learn whether a plausible display area affects gaze or binocular tracking.

Leave the ET5 connected through cleanup. The test attempts to restore the saved corners and read them back even if sampling fails. A rejected transfer with unknown state stops the test without another blind write. An interruption, disconnection or rejected restore can leave the temporary geometry active. **Original tracker display verified** confirms the geometry. **Original USB permissions restored** only confirms removal of temporary access, if granted. If display recovery is uncertain, follow the display-only check above.

During a display command the probe reports any recognised display-change notification and continues waiting for the actual reply. An unexpected reply error includes the expected and observed message headers. Keep these lines and both cleanup results. No packet contents are needed.

## Build and test without hardware

The [ET5 Linux tests workflow](.github/workflows/pr-tests.yml) runs on pull requests targeting `develop` and `release`. It tests the proposed merge in an Arch Linux container on a GitHub-hosted runner. The job fetches locked dependencies, then runs `bash check.sh` and `bash companion/check-overlay.sh` as an unprivileged user. These checks use simulated tracker data, an isolated Wine prefix and a virtual KDE desktop. They do not test a physical tracker or launch Star Citizen.

Tested build environment is CachyOS x86-64, Rust 1.100.1, libusb 1.0.30, Clang/LLD 23 and Wine 11.23. The root driver has no Cargo dependencies. The separate companion build uses its locked, locally cached eframe 0.38.0 dependencies and needs an OpenGL desktop with Wayland or X11. A fresh machine will need the locked packages available before the offline build. The USB binding needs libusb 1.0.27 or newer with its development link. The Wine build uses Arch's header and import library locations in [wine/build.sh](wine/build.sh). The full checks also require Bash, Clippy, rustfmt, clang-format, coreutils and localhost socket access. The hardware script uses the ACL tools when a temporary grant is needed.

```bash
bash check.sh
```

This runs the simulated USB cleanup and KDE launcher checks, formatting and warning checks, Rust tests, a four-second synthetic movement demo, and a headless Wine test with temporary HOME and WINEPREFIX. The Wine test needs local TCP port 4455 free. Wine can report missing display, tray, graphics and service diagnostics during headless startup. Check the final exit status. The test client uses loopback to subscribe to changing gaze, registers a Windows callback pipe, requests metadata, checks changing yaw, stops, restarts and disconnects. It exits nonzero if any of those checks fail. The harness tears down its temporary prefix. Nothing launches the game.

For the four-second demo alone, run `cargo run --locked --offline --release -- demo`. It uses generated eye positions and gaze. Live errors never switch into demo mode.

For the separate overlay integration test, run `bash companion/check-overlay.sh` on the development system with KWin Wayland and D-Bus installed. It creates a temporary virtual desktop with generated data and no tracker access. Ordinary tests exercise the display math without launching a compositor.

## What is measured

[USB](src/usb.rs) opens vendor interface 0 and sends a version handshake and gaze subscription. [The decoder](src/wire.rs) reads typed fields and validity flags. Only complete single-transfer messages are supported. [Head estimation](src/motion.rs) uses the midpoint of the eyes for three translation axes and the line joining them for yaw and roll. Head rotation can also move that midpoint. A blink or missing pair invalidates the output. Re-run to recenter.

**Pitch is unavailable.** A rotation around the line through the two eyes cannot be recovered from their positions. The adapter marks that axis invalid. No camera stream is requested. True six-axis tracking would require another independent measurement.

## Experimental game bridge

[Linux](src/game.rs) exposes an experimental subset of the tracker protocol on IPv4 loopback. [Wine](wine/adapter.c) receives a 28-byte motion record over standard input and serves discovery and head events through named pipes. The bridge uses a fictitious tracker ID and provisional capability flags. It reports the tested 597 × 336 mm DP-2 geometry to clients. The adapter uses the Wine primary display for pixel dimensions. Check that Wine identifies the intended screen. Device metadata, pipe registration, missing pitch and timing could prevent the real game from recognising or using the provider. There is no automatic prefix discovery, game launcher integration, reconnect or installation.

For a manual test, identify the game’s Wine runner and prefix. Use an already running matching prefix. Test generated motion in a safe menu or stationary cockpit before considering live sharing. Set `SC_PREFIX` and `SC_WINE` to the corresponding paths before running this command.

```bash
set -o pipefail
target/release/et5-lab simulate-sc | WINEPREFIX="${SC_PREFIX:?}" "${SC_WINE:?}" target/et5-adapter.exe
```

The synthetic session lasts 30 seconds. Check whether the game detects Tobii, responds to head turning and accepts gaze separately. Test recentering, tracking loss, clean shutdown and reconnection. Keep the stock game installation and protection settings intact. Stop on game or runner warnings.

**Live tracking is a separate step.** The virtual display reply leaves the physical ET5 unchanged. The existing ten-minute `live-sc` mode does not apply the temporary geometry that enabled the successful probe. The short probe's permission grant expires when it ends. Only enable live sharing if you trust other local processes and understand the USB access requirements. Do not redirect binary output to a file. Any local process can connect to the unauthenticated gaze and presence socket during these modes. Programs sharing the Wine prefix can request motion. Raw 3D eye positions stay within the Linux process. No tracking service runs at login.

## Interoperability references

Public observations informed this implementation. The stand-in client can share mistaken assumptions with the service. It establishes transport interoperability between these programs only.

- [ET5 USB transport observations](https://github.com/simonvc/tobii_ffg/blob/main/PROTOCOL.md), [TTP and gaze field notes](https://github.com/Aetherall/tobiifree/blob/main/driver/src/tobiifree_core.zig) and [typed field descriptions](https://github.com/Aetherall/tobiifree/blob/main/driver/src/tlv.zig)
- [Star Citizen runtime architecture](https://github.com/njmill/tobii-linux/blob/main/docs/integrations/star-citizen-stock-tobii-runtime-architecture.md), [named pipe wire layout](https://github.com/njmill/tobii-linux/blob/main/tools/app/tobii-middleware-pipe-spy.c) and [TCP metadata descriptions](https://github.com/njmill/tobii-linux/blob/main/scripts/app/tobii-middleware-spy.py)
- [libusb synchronous I/O](https://libusb.sourceforge.io/api-1.0/group__libusb__syncio.html), [Rust foreign bindings](https://doc.rust-lang.org/edition-guide/rust-2024/unsafe-extern.html), [FlatBuffers format](https://flatbuffers.dev/internals/) and [Windows named pipes](https://learn.microsoft.com/en-us/windows/win32/api/winbase/nf-winbase-createnamedpipea)

## License

Copyright © 2026 infernalpotat and contributors.

You may redistribute and modify this project under the [GNU General Public License](LICENSE) as published by the Free Software Foundation, either version 3 or, at your option, any later version (`GPL-3.0-or-later`).

This project is distributed without any warranty, including the implied warranties of merchantability or fitness for a particular purpose. Third-party dependencies and fonts retain their own licenses.
