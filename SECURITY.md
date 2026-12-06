# Security

hd60-linux runs as your user. Root is used only at install time (udev rule, module
configuration). The pieces with security relevance are:

- the udev rule, which gives the logged-in user access to the card (`TAG+="uaccess"`);
- `install.sh` and `scripts/fetch-firmware.sh`, which download Elgato's software over HTTPS and
  verify its SHA-256 before using it;
- the daemon's handling of data from USB and v4l2loopback.

## Reporting a vulnerability

Please report security problems privately through
[GitHub's private vulnerability reporting](https://github.com/adorabledev/hd60-linux/security/advisories/new)
rather than a public issue. You can expect an answer within two weeks.

Only the latest release is supported.
