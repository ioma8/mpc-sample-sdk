# Native Microtonal Scale

## Goal

Add **Microtonal** as a real 20th entry in the firmware's native 16 Levels `Scale` list, preserving every existing scale. No overlay, no repainting, no replacing Whole Tone/Chromatic.

Hold `16 LEVELS` ~3 s → native `Scale` dialog; `DATA` cycles the list.

## Repos and firmware

- SDK: `/Users/jakubkolcar/projects/customs/mpc-sample-sdk`
- Mod: `/Users/jakubkolcar/projects/customs/sample-converter`
- Lab: `/Users/jakubkolcar/projects/customs/virtual-mpc-sample`

**Correct lab firmware app used for decompilation:**

- `/tmp/MPC-Sample-lab`
- SHA-256 `473fb7260e597e61cc55d9d30595eb9d9aa1304ff1b88960e633ad19457dc91a`
- Copied from the running lab guest: `/usr/bin/MPC Sample`

Do **not** use `/tmp/MPC Sample` (`2271252f…`); it is a different update image and caused many wrong offsets.

## Tooling

- Headless Ghidra 12.2: `/Users/jakubkolcar/Applications/ghidra_12.2_PUBLIC`
- `objdump`, radare2, strings for static work. REA is not used.
- Guest helper binaries (aarch64 musl static), pushed to `/tmp`:
  - `trwrite` — ptrace write string
  - `w32`, `w64` — `/proc/pid/mem` writers
  - `trall` / `trcond` — ptrace all-thread breakpoint tracers
  - `scans`, `scanq` — string/qword scanners
  - `dump` — `/proc/pid/mem` hex dump
- SSH lab access is through `virtual-mpc-sample/lab.py`.
- Lab panel: `http://127.0.0.1:8765/`, controls `SCREEN`, `PAD n`, `DATA turn ±1`, `16 LEVELS`.

## Lab validation

```sh
cd /Users/jakubkolcar/projects/customs/sample-converter/mod
MINIMOD_FIRMWARE=1.4 ./build.sh dictation
```

Install the extracted `.so` (not the zip):

```sh
cd /Users/jakubkolcar/projects/customs/virtual-mpc-sample
python3 lab.py preload /tmp/<dir>/autorun/minimod.so
```

Then hold `16 LEVELS` ~3 s, turn `DATA` `-1`, screenshot, release, play pads.

Useful probes: `g_levels_pitch_calls`, `g_levels_pitch_result`, `g_levels_fine_result` from `mod/build/minimod.elf`.

## Correct lab-binary offsets

- `Chromatic` string `0x4b5ec10`
- `Whole Tone` string `0x4b5eea0`
- Scale name table `0x7625560`, 19 pointers
- Index-19 slot `0x76255f8`
- `scale_name` `0x1d86320`; bound `0x1d86328` (`cmp w0,#0x12`)
- Scale cycle wrappers `0x1d08638`, `0x1d08678`, `0x1d086b8`, `0x1d08718`; divisor 19 → 20
- Native Scale label call site `0x1d09e64`
- Label object context: `label - 0x68`; settings `[context + 0x210]`; scale `settings + 0x2a4`
- Native label setter `0x124d100`
- `juce::String(const char*)` `0xfe4b70`
- Suspected provider path `0x11f64f0` (reads scale as a count/index; not fully mapped)

## What worked

With the **correct** lab binary, patching all of:

- table slot `0x76255f8` → `"Microtonal"` pointer
- `scale_name` inclusive maximum at `0x1d86328` → 19 (20 entries)
- four cycle wrappers → modulo 20

makes the native dialog show **Microtonal** after turning back from Chromatic. No overlay.

A native label veneer at the real call site `0x1d09e64` also works: it can construct a `juce::String` and call the native label setter, and the dialog rendered Microtonal.

## What did not work (before the provider fix)

- Patching the wrong image (`/tmp/MPC Sample`) — all old offsets missed.
- Virtual value: keep app on Chromatic (0) and just intercept `DATA` in `on_encoder`. The app survived, but the cached native label stayed Chromatic; the SDK `on_text_assignment` hook does not control the scale label setter.
- Label-only veneer with the virtual value: label can be forced, but the trigger/flag was not reliably set from `on_encoder`; `DATA` in the Scale dialog does not reach the mod hook.
- Native value 19 + provider: the dialog labels correctly, but after using/releasing it the app restarts. Pads produce no `g_levels_pitch_calls` at 19. No SIGSEGV was logged; the exact restart cause is not established.
- Normalizing `settings+0x2a4` from inside the label callback did not prevent the delayed restart.

## State before the provider fix (historical)

- This is the state the earlier investigation ended in, before the provider fix landed.
- At that point source was reverted and no experimental build was kept.
- The implemented fix is now in `native_scale.rs`, `levels.rs` and `module.rs`; rebuild before flashing.

## Provider findings on the hash-verified lab image

- The reverse name lookup at `0x1d86390` searches the same pointer table. Its comparison at `0x1d863bc` uses an exclusive count of 19. A complete extension needs a count of 20 here so Microtonal round-trips by name.
- The adjacent function at `0x1d86410` accepts an integer in `w0` and initializes static vectors. At `0x1d86614` it compares the saved argument against the inclusive maximum 18. For 0–18 it dispatches through the halfword jump table at `0x504baac`. For 19 it returns the default vector object (base `0x7aaead0` plus `0x258`). The fallback initialization registers a destructor without populating the vector. A new case needs an explicit provider selection, preserving the default for invalid values.
- The read at `0x11f6560` multiplies the field by eight to calculate an iteration end relative to the pointer at object offset `0x298`. The offset match alone does not establish that this object is the scale settings object.

## Implementation

Firmware 1.4 registers Microtonal at index 19. The mod extends both directions of native name lookup, cycles all four native scale controls modulo 20 and handles the new index in the interval provider. The label table points at a process-lifetime string in the mod.

The pad renderer reads its scale at `0x2612dd8`, calls `0x1d86410` at `0x2612df4`, uses the returned interval vector to compute a signed semitone offset and tail-calls the pitch setter at `0x2612e5c`. For index 19 the provider returns the Chromatic intervals and records the selection on the calling thread. The mod halves the offset at the pitch setter, where it can express the fractional part in the separate fine-tune slot. A pad one half-step below the anchor receives −1 semitone and +5 fine units.

Implementation lives in `sample-converter/rust/crates/minimod/src/native_scale.rs` and `levels.rs`. Build the firmware 1.4 dictation package and follow [the lab procedure](HOW-TO-VALIDATE-IN-LAB.md).

## Why this design works

The clean solution preserves the native meaning of index 19 end to end:

- The table slot and both name directions know Microtonal.
- The native controls can select value 19.
- The native state stores value 19; it is never rewritten to a fake value.
- The provider alone maps 19 to a valid interval vector.
- Only the pitch conversion changes, at the point where the fractional half-step can be expressed.

This keeps every consumer of the scale value consistent. The dialog, the project state, the name round-trip and the provider all agree that the selection is Microtonal; the provider simply gives it Chromatic intervals.

## Learnings from the failed attempts

1. **Do not fix an unknown value by rewriting the stored state.**
   The restart was caused by value 19 reaching code that did not understand it. Hiding 19 behind a virtual label or `settings = 0` made the label and the state disagree. The working fix keeps 19 and teaches the provider what it means.

2. **Extend every direction of a lookup.**
   The forward `scale_name` table/bound and the reverse name lookup are separate. Extending only the forward path produces a name that displays but cannot round-trip. The reverse count at `0x1d863bc` had to become 20 as well.

3. **A native dialog does not necessarily use the mod's encoder hook.**
   `DATA` in the Scale dialog never reached `on_encoder`. The native control wrappers at `0x1d08630/8670/86b0/8710` are the real selection path, including the `+`/`-` buttons.

4. **Find the provider's contract before deciding it “rejects” the value.**
   `0x1d86410` returns an interval vector. Index 19 only needs a valid vector and a way to tell the pitch stage that the selection is Microtonal. Aliasing the vector lookup is not the same as invalidating the scale.

5. **Use thread-local state when the provider and pitch setter are one call chain.**
   The provider runs immediately before the pitch setter on the pad-renderer thread. A thread-local flag is sufficient and avoids touching the stored scale.

6. **Express fractional pitch where the firmware can carry it.**
   Semitones alone cannot represent a half step. `levels::pitch` halves the offset and writes the remainder into the native fine-tune slot; five fine units are half a semitone.

7. **Verify the exact image and hook sites.**
   The early work used `/tmp/MPC Sample` instead of the running lab binary. Most offsets were wrong. Verify the SHA-256, the instruction checks and the provider/control ABIs before writing any patch.

8. **A label veneer can prove a call path without being the solution.**
   The veneer at `0x1d09e64` established the native label path, but using it to hide a mismatched value was the wrong layer. It is useful as a diagnostic, not as the final architecture.

9. **Separate “does the UI accept it?” from “does the rest of the app accept it?”**
   The native dialog rendered Microtonal long before the app was stable. The real acceptance test is: select, release, play pads, return to Chromatic, reopen — same PID throughout.

## Lab results

The final dictation preload had SHA-256 `8f4e0ceda4dffa82f8173c9d371c2155531e79cc8c68bb4d6e9e1e344d63fa2b` in the guest. The comparison used the same project and an unmodified mod built from the sample-converter repository's HEAD as the baseline.

- The native dialog displayed 20 distinct scale names. The rendered label region for each original scale matched its baseline pixel for pixel.
- All 304 combinations of the original 19 scales and 16 pads reached the pitch hook and matched the baseline semitone and fine values.
- At index 19 every pad matched half its Chromatic offset, including negative offsets. The app retained PID 13574 across selection, release, all pad checks, and wrap back to Chromatic.
- The separate gesture regression reopened the dialog, selected Microtonal backward from Chromatic and restored the original pitch grid on the forward turn.
- The mod repository's Rust check script passed formatting, Clippy, documentation, 154 host tests and the AArch64 cross-build.
- The full emulator suite passed 21/21 on the 1.4 lab image, including `microtonal`, `microtonal_pitch`, and every existing regression.
- PCM waveform comparisons on the same drum sample confirmed +1.50 semitones on pad 1 and +1.00 on pad 2 when moving from Chromatic to Microtonal. The native audio regression measures from the attack so a short drum hit supplies enough signal.
