# How to Validate in the MPC Sample Lab

## 1. Start the lab

```sh
cd /Users/jakubkolcar/projects/customs/virtual-mpc-sample
python3 lab.py run --headless
```

- UI panel: `http://127.0.0.1:8765/`
- Guest SSH: port `2022`, key `out/keys/id_ed25519`
- Convenience: `python3 lab.py ssh "<command>"`

The panel controls used for this work:

- `SCREEN` — switch page
- `PAD n` — press/release a pad (`value` = velocity)
- `DATA` `turn ±1` — encoder
- `16 LEVELS` — press/release (hold ~3 s for the native Scale dialog)

## 2. Build the mod

```sh
cd /Users/jakubkolcar/projects/customs/sample-converter/mod
MINIMOD_FIRMWARE=1.4 ./build.sh dictation
```

Outputs:

- `mod/build/minimod-dictation.zip`
- `mod/build/minimod.so`
- `mod/build/minimod.elf` (symbols for lab probes)

Install the extracted `.so`, never the zip:

```sh
cd /Users/jakubkolcar/projects/customs/sample-converter/mod
rm -rf /tmp/mmtest && mkdir /tmp/mmtest
cd /tmp/mmtest && unzip -q .../mod/build/minimod-dictation.zip autorun/minimod.so

cd /Users/jakubkolcar/projects/customs/virtual-mpc-sample
python3 lab.py preload /tmp/mmtest/autorun/minimod.so
```

`preload` restarts `ac50`; wait until the app finishes loading its project before sending panel input.

To remove the preload:

```sh
python3 lab.py ssh "rm -f /run/systemd/system/ac50.service.d/mpclab-preload.conf; systemctl daemon-reload; systemctl reset-failed ac50; systemctl restart ac50"
```

## 3. Drive the native Scale dialog

```sh
curl -s http://127.0.0.1:8765/control \
  -H 'Content-Type: application/json' \
  -d '{"name":"16 LEVELS","action":"press"}'
sleep 3.3
curl -s http://127.0.0.1:8765/control \
  -H 'Content-Type: application/json' \
  -d '{"name":"DATA","action":"turn","value":-1}'
sleep 0.8
curl -s http://127.0.0.1:8765/screen.png -o /tmp/scale.png
```

Expected for the native Microtonal prototype:

- `Chromatic` first
- `DATA -1` → `Microtonal`
- release `16 LEVELS`
- app PID must stay the same; pads must still produce pitch

## 4. Read pitch probes

The mod exports:

- `g_levels_pitch_calls`
- `g_levels_pitch_result` (semitones)
- `g_levels_fine_result` (fine tenths)

Find the mod base from `/proc/<pid>/maps` (`/run/mpclab-preload/minimod.so`) and read `base + nm symbol`.

At the time of writing, value 19 produced **no** `g_levels_pitch_calls` when pads were played; value 18 did.

## 5. Check process stability

After selecting/releasing a scale, verify the PID did not change:

```sh
python3 lab.py ssh "ps | grep '{<MPCSample>}'"
```

A changed PID means the app restarted. Also check:

```sh
python3 lab.py ssh "journalctl -u ac50 -n 80 --no-pager"
```

The last experiments logged no SIGSEGV even when the PID changed, so do not treat “no segfault line” as proof of stability.

## 6. Runtime binary probes (optional)

Helpers previously pushed to `/tmp` in the guest:

- `trwrite <pid> <addr> <string>` — ptrace write
- `w32` / `w64` — `/proc/pid/mem` writers
- `dump <pid> <addr> <len>` — hex dump
- `trall <pid> <addr>` — all-thread breakpoint tracer
- `scans` / `scanq` — scanners

Example: apply the native candidate patches to a stock app:

```sh
base=0xaaaaaaaa0000
/tmp/trwrite $pid $((base+0x4b5eea0)) Microtonal
/tmp/w64      $pid $((base+0x76255f8)) $((base+0x4b5eea0))
/tmp/w32      $pid $((base+0x1d86328)) 0x71004c1f
# plus the four cycle wrappers at 0x1d08638…0x1d08730
```

This is testing only; it is not persistent.

## 7. Pass criteria for the Microtonal task

A candidate passes only if:

1. The native Scale dialog shows **Microtonal** as an additional item.
2. Existing scales and their pitch stay correct.
3. Selecting Microtonal, releasing `16 LEVELS`, and playing pads does **not** change the app PID.
4. Pads produce pitch-hook calls and the intended half-step grid.
5. Reopening the dialog and cycling away/back is stable.

## Notes

- The lab app is `/usr/bin/MPC Sample`; its SHA-256 is `473fb7260e597e61cc55d9d30595eb9d9aa1304ff1b88960e633ad19457dc91a`.
- `/tmp/MPC Sample` is a **different** binary and must not be used for offsets.
- The guest is BusyBox: no Python, no `head -1/-2`; use `head -n`.
