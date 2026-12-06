# Troubleshooting

Start with:

```sh
hd60 doctor
```

It checks the firmware, the card (and that it is connected at USB high speed), USB permissions,
the virtual camera and the service, and says how to fix what it finds.

Logs: `journalctl --user -u hd60d -f`. For more detail add `-v` to the service options (see
[usage.md](usage.md#service-options)).

## The camera is black or shows "Picture is blank"

The source is sending a picture the card won't display:

- **HDCP.** Game consoles encrypt HDMI by default and the card then delivers black, by design.
  Turn HDCP off (PlayStation: *Settings › System › Enable HDCP* or *Settings › System › HDMI*),
  then **unplug and replug the HDMI cable**: consoles only apply the change on a new connection.
  Streaming apps (Netflix and the like) will ask you to turn it back on; they can't be captured.
- **Unsupported format** (480p, 1080i): set the source to 1080p or 720p.

## "No HDMI signal"

- Is the source on, and connected to **HDMI IN** (not OUT)?
- The card only notices a newly connected source when it (re)starts; the service retries every
  few seconds, so wait ~10 s after plugging in.
- A PC as the source: if the screen is locked or blanked, the GPU stops sending a picture.

## The camera isn't listed in apps

- `hd60 doctor` must show the virtual camera as OK.
- Restart PipeWire's session manager: `systemctl --user restart wireplumber`. It checks camera
  devices only when it starts, and `/dev/video60` only looks like a camera once `hd60d` runs (the
  service is ordered before WirePlumber at login for this reason).
- Browsers: use one that supports the PipeWire camera portal, or make sure no other app holds
  `/dev/video60` directly (only one direct V4L2 user at a time).

## "Another program is using the HD60"

Usually the `hd60d` service owns the card while an app uses the camera. Record in OBS, or stop
the service for `hd60 record`: `systemctl --user stop hd60d`.

## "Unplug the HD60 and plug it back in" / the card connects at full speed

- Use a **rear** USB port, directly on the mainboard. Some front-panel hubs fail to connect the
  card (kernel log: `error -71`).
- If the card stops sending video entirely, only a power cycle helps (unplug for 5 s): a USB reset
  is not enough.

## No sound

- In your app, choose **Elgato HD60 Audio**.
- The card's audio comes out about 21 dB quieter than it goes in; raise the source's volume in
  your app's mixer if needed.
- Audio only flows while the card runs, i.e. while an app records the microphone or streams the
  camera.

## The firmware

```sh
hd60 firmware status
scripts/fetch-firmware.sh        # or /usr/share/hd60/fetch-firmware.sh with the package
```

## The kernel module is missing or won't load

- **Ubuntu:** install the precompiled, signed module for your kernel:
  `sudo apt install linux-main-modules-v4l2loopback-$(uname -r)` (for generic kernels the meta
  package `linux-modules-v4l2loopback-generic` keeps it installed across kernel updates).
  Don't add `v4l2loopback-dkms` on top: on kernels that already ship the module, its install
  fails ("already installed at version …").
- **Other distributions:** `v4l2loopback-dkms` (or your distribution's package). With Secure Boot
  on, the DKMS build has to be signed with a key the firmware trusts (an enrolled MOK). Check with
  `modinfo v4l2loopback | grep signer` and `dmesg | grep -i v4l2loopback`.

## Still stuck?

Open an [issue](https://github.com/adorabledev/hd60-linux/issues/new/choose) with the output of
`hd60 doctor`, the service log and, if it's about the picture, `hd60 probe` (with the service
stopped and the source connected).
