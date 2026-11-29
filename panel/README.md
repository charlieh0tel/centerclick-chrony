# panel

`ntp250-panel`: the NTP250 front panel daemon (Rust).  Rules: `NOTES.md`
"Front panel rules".  Package: `ntp250-panel` (`package/README.md`).

## Build and check

```
cd panel
cargo fmt --check && cargo clippy && cargo test
cargo build --release --target aarch64-unknown-linux-gnu
```

Toolchain: `rust-toolchain.toml` (pinned).

## Design

One thread, one poll(2) loop; it wakes only for:

| Source | Wakes on | Then |
|---|---|---|
| GPIO `button-front` (pull-down), both edges | press, release (kernel CLOCK_MONOTONIC timestamps) | hold timing; on release `systemctl poweroff` or `reboot` |
| GPIO `poe-sense`, `barrel-mech`, both edges | change | system LED |
| rtnetlink, groups `RTMGRP_LINK`, `RTMGRP_IPV4_IFADDR`, `RTMGRP_IPV6_IFADDR` | link or address change, overflow | link and address dump on a second socket; system LED |
| timerfd, 5 s period | status | chrony (`/run/chrony/chronyd.sock`, `chrony-candm`: `tracking`, `sourcestats`), temperature, DC ADC; both LEDs |
| timerfd, absolute, armed only while a hold or a flash is in progress | next flash start or flash step | flash |

| Source file | Contents |
|---|---|
| `src/rules.rs` | LED rules, thresholds, unit newtypes (no I/O) |
| `src/button.rs` | hold windows and flash timing (no I/O) |
| `src/chrony.rs` | chronyd queries |
| `src/net.rs` | rtnetlink socket and dumps |
| `src/inputs.rs` | GPIO lines, sysfs readings |
| `src/led.rs` | sysfs LED writes |
| `src/main.rs` | the loop |

Hold n samples of the script = n x 0.5 s: flashes start at 2.5, 3.0,
6.5-8.0, 11.5-14.0 (every 0.5 s) and 17.5 s of a hold; a flash still
running at release runs to its end.  Late wakeups skip to the latest
flash step; flash starts due during a flash wait for its end, and
several due at once start one flash.

Errors: an LED write, GPIO or poll failure exits 1 (`Restart=on-failure`);
an unreadable input (chrony, sysfs, GPIO value, netlink dump) counts as
the rules say and is logged to stderr once until it changes.
