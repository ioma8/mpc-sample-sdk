# Separation-of-Concerns review and proposal

**Status:** implemented for the SDK; minimod M1 partial, M2/M4/M6/M7 done, M3 partial, M5 open. See the status table below.
**Review date:** 2026-12-01.
**Scope:**
- `mpc-sample-sdk` — `main` at `4dd6077` (code `4d486a4`), 13.1k lines of Rust.
- `sample-converter` / `rust/crates/minimod` — `main` at `4ac0e34`, 8.8k lines of Rust. Referred to below as `../sample-converter/...`.

**Baseline (re-run for this review):**

| suite | result |
|---|---|
| SDK `cargo test --lib` (1.3) | 133 passed |
| SDK `cargo test --lib --no-default-features --features fw-1-4` | 134 passed |
| `scripts/check-firmware-table.py --self-test` | both profiles OK |
| minimod `cargo test --all-targets` | 91 (minimod) + 63 (`minimod-dsp`) passed |
| minimod `--no-default-features --features fw-1-4` | 91 + 63 passed |
| minimod `--no-default-features --features fw-1-4,dictation` | 97 + 63 passed |

This document records **where responsibilities are mixed, why that is a problem, and what seam should replace the mix**. It is deliberately conservative: most of the 17 findings are correctness-neutral today and are ranked by change cost; the ones that name a plausible defect path are called out in their severity, evidence and reasoning.

---

## Implementation status (2026-12-01)

| finding | status | where |
|---|---|---|
| S1 `sites.rs` god module | done | `sites/{mod,input,paint,replay,extract}`, `platform/text.rs` |
| S2 displaced functions | done | `OnceLock` per service; no `sites` in `platform` |
| S3 Extract model/hooks | done | `platform/{extract,command}`, `sites/extract` |
| S4 trim owner | done | `platform/trim/{v1_3,v1_4}`; `set_trim_bounds` is a shim |
| S5 layout/rate copies | done | `layout`, `write_trim`, `RATE_RANGE` |
| S6 firmware contract | done | `firmware/layout/{v1_3,v1_4}`; probe removed |
| S7 image boundary | partial | draw/slice shims moved; `image::base()` still used by hooks |
| S8 event ownership | done | `event` types; `input::held`, `sites::replay` |
| S9 loader split | done | `runtime`, `input/held`, `sites/replay` |
| S10 public surface | partial | many internals are `pub(crate)`; the contract list is not yet a CI check |
| M1 speech layers | partial | `speech/{capture,backend}` split; session/editor remain in `speech.rs` |
| M2 ui layers | done | `dispatch`, `view_restore`, `repaint`; `ui` is a 33-line facade |
| M3 jobflow | partial | `jobflow/report` owns copy; orchestration, busy flags and the menu cycle remain |
| M4 bass preset store | done | `bass_page`; menu keeps the rows |
| M5 dispatch/screen facts | open | mirrors remain; a snapshot needs a design pass |
| M6 pad counts/root | done | `pad_layout`, `tuning` |
| M7 AutoTrim variants | done | `mpc_sample_sdk::platform::trim::apply` |

Commits: `1f394f4`, `740ecc8`, `8aa09f6`, `98e2c17`, `cd7d49a`, `424bc8c`, `31ec728`,
`f6ba889`, `08395ea`, `da47cd0`, `1daf638`, `10b3cce` (SDK); `7809793`, `a4c99ea`,
`8263a6d`, `28246b5`, `0c1456c` (minimod). Also: the 1.4 trim connector stays at `+0x168`.

---

## 1. Executive summary

The codebase is **not a ball of mud**. The firmware tables, the trampoline engine, the pure DSP modules, the worker/result handoff, the minimod input decision functions and the minimod DSP backends are genuinely well separated. The problem is concentrated:

1. **`src/sites.rs` is the SDK's god module.** It owns the site table, a handler for every site, two independent paint-vtable patchers, native text-editor typing, and the mod-facing capability queries. Its own header claims the displaced functions never leave the module; two other modules read them.
2. **Displaced functions are stored three ways** (`sites::Originals`, `extract`'s three `static mut`s, `control`'s atomic), and `sites` ↔ `lighting` form a dependency cycle.
3. **`platform/extract.rs` mixes a public request model with hook trampolines, raw command patching and a condvar handshake.**
4. **Trim has no owner:** scanning is in `trim.rs`, mutation is in `selection.rs`, op codes are in `control.rs`, and the 1.3 mutation re-walks a layout that `descent.rs` exists to own.
5. **A firmware bump still touches ~8 files**, because layout constants live in five platform modules (plus `extract`'s pad encoding) and vtable *slot indices* live in `sites.rs` while vtable *addresses* live in `firmware/`.

On the minimod side the worst concentration is four files: `speech.rs` (five layers), `ui.rs` (model + dispatch + page restore + repaint), `jobflow.rs` (orchestration + copywriting + pad policy), `menu.rs` (view + row dispatch + synth preset store). The first is defect-prone today: the two worker backends have already diverged, and one of them skips the cancellation check its twin performs.

The proposal is phased so that every phase is independently shippable and behaviour-preserving. Phase 0 is mechanical and low-risk; Phase 1 fixes the SDK's ownership seams; Phase 2 removes the firmware-contract split; Phase 3 does the minimod files, starting with `speech.rs`.

---

## 2. Method, scope and limitations

**What was read.** Every Rust source file in both crates, `Cargo.toml`, the build scripts (`build-mod.sh`, `mod/build.sh`), the packaging tools (`tools/package_autorun.py`, `scripts/check-firmware-table.py`) and the architecture-relevant docs (`docs/17-firmware.md`, `docs/22-build-and-install.md`, `docs/README.md`). Two independent audits were run over the SDK platform layer and the minimod crate; every finding below was then re-read and the cited lines verified by hand.

**What "separation of concerns" means here.** A module has one reason to change, and the dependency direction is explicit:

- `firmware/` knows addresses and profile facts; it knows nothing else.
- `image` and `hook` are mechanisms; they know nothing about features.
- `platform/*` are typed views over app objects; they may retain the state the app forces them to retain (a recorded surface, an armed plan), but they do not own policy.
- `sites` is the composition root: it is the only place that may wire a mechanism to a service.
- `event`, `draw`, `audio`, `browser`, `midi`, `task`, `render` are the public vocabulary/APIs.

**Severity scale.**

| level | meaning |
|---|---|
| **Critical** | can corrupt app memory, crash, or violate a stated safety contract |
| **High** | plausible defect path, or blocks a safe firmware bump |
| **Medium** | duplicated knowledge / change amplification / testability |
| **Low** | navigability, API hygiene, documentation accuracy |

**Effort:** S ≤ half a day, M ≤ 2 days, L > 2 days (including both profiles and lab re-validation).

**Limitations.**
- Static analysis only; no profiler and no allocation tracing.
- The lab currently holds only 1.4 firmware partitions (`firmware/extracted` and `firmware/1.4.0-extracted` are both 1.4 part sets), and the repository has no AZ0x updater-image extractor. **1.3 can be compiled, tested and packaged, but not booted in the lab.** Any phase that touches runtime behaviour is therefore lab-validated on 1.4 only; 1.3 validation is unit + binary-table level.
- Line numbers are from the commits named above; they will drift after the first patch.

---

## 3. The architecture as declared

### 3.1 SDK

`src/lib.rs:94-113` declares the public surface:

```rust
pub mod audio;      pub mod browser;   pub mod draw;
pub mod event;      mod firmware;      pub mod hook;
pub mod image;      pub mod loader;    pub mod midi;
pub mod platform;   pub mod render;    mod sites;
pub mod state;      pub mod task;
```

The intended layering, reconstructed from the module docs:

```text
                 mod (user crate)
                       │  implements Mod, calls public APIs
                       ▼
  event · audio · draw · browser · midi · task · render · platform
                       │
                       ▼
        services (extract orchestration, trim apply, paint/text hooks)
                       │
                       ▼
     sites (in-app dispatch)          loader (lifecycle + runtime slot)
                       │
             ┌─────────┴─────────┐
             ▼                   ▼
          hook.rs             image.rs
             │                   │
             └─────────┬─────────┘
                       ▼
                  firmware/ (offsets, guards, anchors, vtables)
```

Two rules follow from this and are stated in the docs:

- `docs/17-firmware.md:12-16`: *"Both tables use the same names … the table is still the only place addresses live."*
- `src/platform/mod.rs:3-5`: *"Every module here is a typed view over the loaded firmware: no policy, no feature state."*

The address rule is stated, and the firmware module's own header names the extra edits a firmware bump requires: "the object-layout constants in `platform`, the vtable slot indices and the anchors" (`src/firmware.rs:18-20`). Those facts are spread across five platform modules and `sites`, and the compiler cannot check that all were updated. `platform/mod.rs`'s "no feature state" is likewise qualified in practice (see S6, S10).

### 3.2 minimod

```text
lib.rs  ──►  module.rs (Mod entry points)
                 │
                 ├──► input.rs (event ownership policy)
                 │        ├── buttons.rs   (pure key decision)
                 │        ├── routing.rs   (pure CC decision)
                 │        └── pad_ledger.rs (atomic press ownership)
                 │
                 ├──► ui.rs (state + action dispatch + page restore + pump)
                 │
                 └──► features
                        spectral.rs ↔ spectral_machine.rs
                        backend/looper.rs, backend/bass.rs, backend/hpss.rs
                        jobflow.rs (render + extract)
                        autotrim.rs, levels.rs, midi.rs, menu.rs,
                        speech.rs, recent.rs, settings.rs, cfg.rs
```

`buttons.rs` and `routing.rs` are the model to copy: their headers say they are pure functions of event + state, they take the state by value, and their tests prove it. The violations are where a feature module reaches sideways into another feature (`jobflow` ↔ `menu`), or where a pure module depends on a UI module (`levels` → `ui`).

---

## 4. SDK findings

### S1 — `sites.rs` is the god module

**Severity:** High · **Effort:** L · **Type:** correctness (two patch implementations) + change cost.

**Where:** `src/sites.rs:1-1211`, with public re-exports in `src/lib.rs:108-113`.

**Evidence.**

The header states a contract that the code does not keep:

```rust
// src/sites.rs:1-5
//! The hook sites: the only code in the SDK that runs inside the app.
//!
//! Each site decodes its arguments into an event, calls the mod, and then either
//! forwards the app's own displaced function or swallows the event.  The
//! originals are stored here and never leave this module.
```

`originals()` is `pub(crate)` (`src/sites.rs:130-136`) and is read from two other modules:

```rust
// src/event.rs:424-428
fn buttons_original() -> Option<unsafe extern "C" fn(usize)> {
    // SAFETY: written once at install.
    crate::sites::originals().buttons
}
```

```rust
// src/platform/lighting.rs:243-245
fn forward_light(sender: usize, light: u64, pad: u8) -> bool {
    let Some(forward) = crate::sites::originals().lighting else { ... };
```

The paint patcher exists twice. The first version:

```rust
// src/sites.rs:980-1018 (abridged)
fn install_paint(base: usize) -> bool {
    let address = base + crate::firmware::SAMPLE_PAGE_VTABLE.offset;
    if unsafe { !image::mapped(address as *const u8) } { return false; }
    let slot = unsafe { (address as *mut usize).add(27) };
    let original = unsafe { *slot };
    if original != base + crate::firmware::PAINT.offset { return false; }
    unsafe { ORIGINAL_PAINT = core::mem::transmute(original); }
    let page = address & !0xfff;
    let unlocked = unsafe { libc::mprotect(page, 0x1000, PROT_READ | PROT_WRITE) } == 0;
    if !unlocked { return false; }
    unsafe {
        *slot = page_paint as *const () as usize;
        libc::mprotect(page, 0x1000, PROT_READ);
    }
    true
}
```

The second is the same function with a different vtable and one extra condition:

```rust
// src/sites.rs:1041-1086 (abridged)
fn install_project_save_paint(base: usize) -> bool {
    let address = base + crate::firmware::PROJECT_SAVE_SCREEN_VTABLE.offset;
    ...
    let slot = unsafe { (address as *mut usize).add(27) };
    ...
    if original != base + crate::firmware::PAINT.offset
        || original == project_save_paint as *const () as usize
    { return false; }
    ...
    if !unlocked {
        unsafe { ORIGINAL_PROJECT_SAVE_PAINT = None };
        return false;
    }
    ...
}
```

The differences are behavioural, not cosmetic: the second function guards a repeated install and clears its saved original when `mprotect` fails; the first does neither. A repeated `install_paint` would find `page_paint` in slot 27, fail the anchor, and report `PAINT_READY = false` while the hook is still installed. `loader::install` currently prevents a repeat, so this is latent, not live.

The same file also owns native text-editor typing:

```rust
// src/sites.rs:806-812, 861-866
pub unsafe fn replace_native_text_editor(editor: usize, text: &core::ffi::CStr) -> bool {
    const KEY_PRESSED_SLOT: usize = 28;
    ...
}

#[repr(C)]
struct NativeKeyPress {
    key_code: i32,
    modifiers: u32,
    text_character: u32,
}
```

and the raw decode of every input event, for example the button object at `+8` / `+9` and the surface at `context + 0x10`:

```rust
// src/sites.rs:674-695 (abridged)
unsafe extern "C" fn buttons(event: usize) -> i32 {
    let code = if event == 0 { 0 } else { u32::from(unsafe { *(event as *const u8).add(8) }) };
    let value = if event == 0 { 0 } else { u32::from(unsafe { *(event as *const u8).add(9) }) };
    let pressed = value == event::button::PRESSED;
    let surface = if event == 0 { 0 } else {
        image::read_pointer(event)
            .and_then(|context| image::read_pointer(context.wrapping_add(0x10)))
            .unwrap_or(0)
    };
    ...
}
```

**What is mixed.** Four independent responsibilities:

1. Composition root: `table()`, `index`, `Originals`, `install` (`:142-323`).
2. In-app dispatch: one handler per site, each decoding a native ABI and deciding forward/consume.
3. Patch surgery: two vtable patchers, neither using `hook.rs`, both hardcoding slot `27`.
4. Public capability API: `paint_ready`, `save_paint_ready`, `text_editor_vtable`, `project_save_screen_vtable`, `replace_native_text_editor` (`:770-866`), re-exported at the crate root.

**Why it matters.**

- A fix to the patch pattern (16 KiB page size, instruction-cache flush if the slot is ever used for code, a more precise anchor) has to be made twice, and the two copies have already diverged in their failure handling.
- The vtable **slot index** is a class-layout fact. `firmware/` owns the vtable address but not the slot; a firmware bump that inserts a virtual method before `paint` silently loses the paint hook (the anchor check fails closed, so it cannot corrupt memory, but the feature goes inert with no compile-time signal).
- The text-editor typing routine has a different safety story from "patch one instruction": it calls a live native method with a JUCE `KeyPress` layout and types ASCII. Reviewing it inside 1,200 lines of dispatch code hides that contract.
- The module's own header is wrong, so a contributor cannot trust the stated ownership boundary.

**Proposed seam.**

```text
src/sites/mod.rs      table, index, Originals, install
src/sites/input.rs    buttons, data, surface, note_on, note_off, cc, pitch, sixteen_*
src/sites/midi.rs     note handler (kept beside input if preferred)
src/sites/paint.rs    VtablePatch { vtable, slot, anchor, handler } + install()
src/platform/text.rs  TextEditor vtable + replace_native_text_editor + NativeKeyPress
```

One patch helper instead of two:

```rust
pub(crate) struct VtablePatch {
    pub vtable: usize,   // firmware offset
    pub slot: usize,     // class-layout slot
    pub anchor: usize,   // firmware offset of the expected method
}

/// Returns the displaced method, or None if the vtable/anchor does not match.
pub(crate) unsafe fn install_vtable(
    base: usize,
    patch: VtablePatch,
    handler: usize,
) -> Option<usize>;
```

The helper performs the mapped check, the anchor check, the repeated-install check (`*slot` already equals `handler`), `mprotect`, the write, the restore `mprotect`, and reports failure. Both call sites become a `VtablePatch` constant. `paint_ready` / `save_paint_ready` move to `sites::paint` and are re-exported from `lib.rs` so the public path does not change. `replace_native_text_editor` moves to `platform::text`; `lib.rs` re-exports it from there.

**Migration.**

1. Add `install_vtable`; convert `install_project_save_paint` first (it is the stricter one).
2. Convert `install_paint`; assert via tests that both return `None` on a wrong anchor and on a repeated install (test memory fixtures already exist for `image::test_memory`).
3. Move the text-editor code and its `NativeKeyPress` to `platform::text`; update `lib.rs`.
4. Split the handlers into `sites/input.rs` (mechanical move; keep `table()` order unchanged).
5. Only then move the paint patchers out.

**Validation.** `cargo test` both profiles; the existing `sites` tests for slot order and `PAINT_READY`; lab 1.4 (sample-page paint, Save Project paint, dictation text insertion).

**Alternative considered.** Using `hook.rs` for the vtable slots. Rejected: `hook.rs` patches a *code* prologue and builds a branch trampoline; a vtable slot is a data pointer. Reusing it would confuse the two mechanisms. A single vtable helper is the right abstraction.

---

### S2 — Displaced functions have three owners and a dependency cycle

**Severity:** High · **Effort:** M · **Type:** correctness (stale/duplicated native state) + testability.

**Where:** `src/sites.rs:48-136`, `src/platform/extract.rs:184-213`, `src/platform/control.rs:21-22`, `src/platform/lighting.rs:243-245`, `src/sites.rs:340`.

**Evidence.**

```rust
// src/sites.rs:49-73 (abridged)
pub(crate) struct Originals {
    pub(crate) sixteen_ctor: Option<...>,
    pub(crate) note_on: Option<...>,
    ...
    pub(crate) control: Option<control::SetControl>,
    ...
}
```

```rust
// src/platform/extract.rs:184-188
static mut ORIGINAL_CTOR: Option<Constructor> = None;
static mut ORIGINAL_EXEC: Option<Command> = None;
static mut ORIGINAL_FREE_PAD: Option<unsafe extern "C" fn(usize) -> u64> = None;
```

```rust
// src/platform/control.rs:21-22
/// The setter the SDK displaced.
static ORIGINAL: AtomicUsize = AtomicUsize::new(0);
```

`extract`'s copies are written once by `record()` and read from the hooks:

```rust
// src/platform/extract.rs:290, 317
if let Some(forward) = unsafe { *core::ptr::addr_of!(ORIGINAL_CTOR) } { ... }
let execute = unsafe { *core::ptr::addr_of!(ORIGINAL_EXEC) };
```

The cycle is explicit: `sites` calls into `lighting` while dispatching, and `lighting` calls back into `sites` to forward:

```rust
// src/sites.rs:333-340
unsafe extern "C" fn lighting(sender: usize, light: *mut u64, pad: u8) {
    let native = ...;
    crate::platform::lighting::observe(sender, pad, native);
    ...
}
```

```rust
// src/platform/lighting.rs:245
let Some(forward) = crate::sites::originals().lighting else { ... };
```

**Why it matters.**

- Three storage disciplines for the same fact: a private `Originals`, three `static mut` copies, and one `AtomicUsize`. The site table is the only thing that knows which sites were actually installed; the copies can only drift from it by construction.
- `extract`'s reads are `static mut` and unsynchronised. Install order makes them safe today (writes happen before the app threads start), but that invariant is not expressed in the type system and is restated in comments rather than enforced.
- The `sites` ↔ `lighting` cycle means `lighting` cannot be tested without the hook layer, and the dependency direction is ambiguous. `writer.rs` already demonstrates the correct alternative: the displaced pointer is passed as a parameter (`writer::substitute(closure, block, forward)`).

**Proposed seam.** One owner, one direction, parameters instead of pulls:

```rust
// sites: the only place that stores displaced functions
pub(crate) struct Originals { ... }            // unchanged shape
pub(crate) fn originals() -> Originals;        // stays pub(crate); no public use

// platform services receive what they need at install
pub(crate) unsafe fn record(ctor: Option<Constructor>, exec: Option<Command>,
                            free_pad: Option<FreePad>);
// storage becomes OnceLock/Option, not static mut

// lighting: the handler passes the forwarder down
pub(crate) fn observe(sender: usize, pad: u8, native: u64, forward: Option<LightingFn>);
pub(crate) fn send_pad_light(..., forward: Option<LightingFn>);
```

`lighting` no longer names `crate::sites`. The `sites::lighting` handler already has `originals().lighting` in hand; it passes it. `extract::record` already receives the pointers from `sites`; change the storage from `static mut` to `OnceLock` (or an `AtomicUsize` pair) and read it through a safe accessor.

**Migration.**

1. Change `extract`'s three `static mut`s to `OnceLock<Option<T>>` (one per pointer) with `fn ctor() -> Option<T>`; update the three read sites; no behaviour change.
2. Change `control`'s `ORIGINAL` to `OnceLock<SetControl>` (it is already atomic; the `OnceLock` removes the `transmute` from `usize` on read).
3. Add the `forward` parameter to `lighting::observe` and `send_pad_light`; update `sites::lighting` and the destructor paths.
4. Add a compile-time rule (grep in CI) that `src/platform/*` does not reference `crate::sites`. This is the cheapest way to keep the cycle from returning.

**Validation.** Unit tests for `lighting` with a counting forwarder (no `sites` needed); both profiles; lab 1.4 for pad lighting and Save Project paint.

**Alternative considered.** A single global `OnceLock<Originals>` and a `platform::calls()` accessor. Rejected: it keeps the upward pull and makes platform modules depend on the composition root; the parameter is both smaller and testable.

---

### S3 — `platform/extract.rs` mixes a public model, hooks and command patching

**Severity:** High · **Effort:** L · **Type:** correctness (silent partial failure) + reviewability.

**Where:** `src/platform/extract.rs:1-843`; the public entry is `run` at `:479`, the hook entries at `:223`, `:270`, `:314`, the patch window at `:353-435`, the verdict at `:586-614`.

**Evidence.**

The module's doc frames a clean boundary:

```rust
// src/platform/extract.rs:1-10 (abridged)
//! Running the app's own Extract command with a rendered buffer.
//! ...
//! The SDK owns the two command hooks (constructor and execute), the writer, and
//! the command lifetime; a mod only describes the request.
```

But the same file contains the raw layout, the hook trampolines, the operation state machine and the verification heuristic:

```rust
// src/platform/extract.rs:20-27
/// Where the command's settings object keeps the range start.
const RANGE_START: usize = 0x78;
/// Where it keeps the range end.
const RANGE_END: usize = 0xd0;
```

```rust
// src/platform/extract.rs:123-146 (abridged)
struct Operation {
    arm: Arm,
    source: usize,
    commands: Mutex<Vec<usize>>,
    executing: AtomicBool,
    finished: AtomicBool,
    wrote: AtomicBool,
    done: Mutex<()>,
    settled: Condvar,
}
static OPERATION: Mutex<Option<Arc<Operation>>> = Mutex::new(None);
static IN_FLIGHT: AtomicBool = AtomicBool::new(false);
```

```rust
// src/platform/extract.rs:353-364 (abridged)
unsafe fn run_command(command: usize, operation: &Operation, execute: ...) -> i32 {
    let arm = &operation.arm;
    let arm_id = if let Some(audio) = &arm.buffer { writer::arm_owned(...) } else { writer::clear(); None };
    let Some(settings) = read_u64(command + 0x60)... else { ... return -1; };
    let mut patches = vec![
        (settings + RANGE_START, u64::from(arm.start)),
        (settings + RANGE_END, u64::from(arm.end)),
    ];
    if arm.destination >= 0 {
        patches.push((command + 0x58, u64::try_from(arm.destination).unwrap_or(0)));
    }
    ...
}
```

The verdict ORs three independent probes, because no single one is trusted:

```rust
// src/platform/extract.rs:586-600
let assigned = match request.destination {
    Some(pad) => {
        pads::sample_for_pad(surface, pad) != before_target
            || pads::pad_slot(program, pad) != before_slot
            || pads::program_sample(program, pad)
                .is_some_and(|sample| Some(sample) != before_sample)
    }
    None => {
        (unsafe { pads::first_free_pad(program) }) != Some(first_free)
    }
};
```

**Why it matters.**

- The patch/restore window is ~80 lines inside an 850-line module and reports every partial failure as `-1`. On a failed restore it returns `-1` after clearing the writer, but the command's range may already be partly restored: the code folds `write_u64` results with `&&` and does not retry. A reviewer has to reconstruct the invariant "either all three fields are original or the command is discarded". Isolating the window makes that invariant explicit and testable.
- The success verdict is a three-way OR. It is a symptom of not knowing which population model is authoritative. Keeping it in the public module makes the public API look like it guarantees more than it does ("`Extracted` means the app assigned a pad"), while the guarantee is actually "one of three observations changed".
- The hook trampolines are installed from `sites.rs:276-281`; having the entry points in the platform module means the composition root knows the addresses but not the handlers.

**Proposed seam.**

```text
src/platform/command.rs
    struct Range { start: usize, end: usize }
    unsafe fn with_range<T>(command: usize, range: Range, destination: Option<i32>,
                            f: impl FnOnce() -> T) -> Option<T>
        // read originals, patch all-or-nothing, restore, report restore failure
src/sites/extract.rs
    ctor_entry, exec_entry, free_pad_entry
    Operation + OPERATION + IN_FLIGHT   (hook-side handshake)
src/platform/extract.rs
    Request, Generated, Source, Extracted, ExtractError
    run()/run_seeded(): validation + policy + verdict
```

The public API does not change; `run` still takes `Source<'_>` and returns `Result<Extracted, ExtractError>`.

**Migration.**

1. Extract `read_u64`/`write_u64` and the three-field patch/restore into `command::with_range` with a unit test that simulates a failed restore (the `image::test_memory` fixture can hold the patch bytes).
2. Move the three entry points and the `Operation` handshake to `sites/extract.rs`; `sites` already installs them.
3. Leave `run_inner` in `extract`, calling `command::with_range`.
4. Replace the three-way OR with a documented precedence order (surface first, then program slot, then program sample) and one boolean per source, so the failure report can say which probe disagreed.

**Validation.** SDK tests both profiles; minimod's jobflow tests (which call `extract::run`) unchanged; lab 1.4 (extract from a selection and from a generated buffer).

---

### S4 — Trim has no owner, and the 1.3 path bypasses `descent`

**Severity:** Medium-High · **Effort:** M · **Type:** change amplification + duplicated layout walk.

**Where:** `src/platform/trim.rs:1-458` (pure scanning), `src/platform/selection.rs:11-16, 96-114, 168-236` (mutation), `src/platform/control.rs:13-15` (op codes), `src/platform/descent.rs:19-37` (layout constants).

**Evidence.**

`trim.rs` is deliberately pure:

```rust
// src/platform/trim.rs:1-8
//! Finding the audible bounds of a recording.
//! ...
//! The trim page trims a recording to the first and last frame above a
//! threshold. ...
```

The mutation is in `Selection`:

```rust
// src/platform/selection.rs:11-16
#[cfg(feature = "fw-1-3")]
const TRIM_START_OFFSET: usize = 0x7b8;
#[cfg(feature = "fw-1-3")]
const TRIM_END_OFFSET: usize = 0x810;
#[cfg(feature = "fw-1-3")]
const TRIM_START_MIRROR_OFFSET: usize = 0x868;
```

```rust
// src/platform/selection.rs:181-209 (abridged)
pub unsafe fn set_trim_bounds(&self, first: u32, last: u32) -> bool {
    if !unsafe { self.is_current() } || first > last || last >= self.frames { return false; }
    let Some(layers_field) = self.state.checked_add(super::descent::STATE_LAYERS_OFFSET) else { return false; };
    let Some(layers) = image::read_pointer(layers_field) else { return false; };
    let Some(sample_slot) = layers.checked_add(super::descent::LAYERS_SAMPLE_OFFSET) else { return false; };
    if image::read_pointer(sample_slot) != Some(self.sample) { return false; }
    unsafe {
        image::write(layers + TRIM_START_OFFSET, &first.to_le_bytes())
            && image::write(layers + TRIM_END_OFFSET, &last.to_le_bytes())
            && image::write(layers + TRIM_START_MIRROR_OFFSET, &first.to_le_bytes())
    }
}
```

The 1.4 variant resolves a control context instead:

```rust
// src/platform/selection.rs:98-114 (abridged)
pub(crate) unsafe fn trim_control(&self) -> Option<(usize, usize)> {
    let first = image::read_pointer(self.screen.checked_add(0x110)?)?;
    let second = image::read_pointer(self.screen.checked_add(0x168)?)?;
    let control = image::read_pointer(first.checked_add(0x50)?)?;
    if control == 0 || image::read_pointer(second.checked_add(0x20)?)? != control { return None; }
    ...
}
```

The op codes live in `control`:

```rust
// src/platform/control.rs:13-15
pub const TRIM_START: i32 = 0x462;
pub const TRIM_END: i32 = 0x466;
```

`descent` already owns the layer walk that `selection` re-implements:

```rust
// src/platform/descent.rs:19-31 (abridged)
//! `[page + 0x178]` is the Sample page's binding ...
//! `[binding + 0x60]` is the state ...
//! `[state + 0x22e8]` is the layer list ...
//! `[layers + 0x4a8]` is the slot holding the selected sample.
```

**Why it matters.**

- A layout change (state layers, layer sample slot, trim fields) requires editing `descent.rs`, `selection.rs` and possibly `control.rs`. The 1.3 write path re-implements the `state → layers → sample` walk inline; if `descent` changes, `selection` can keep working on a stale offset while `descent`'s own tests stay green.
- "Trim a sample" has three code paths today: the SDK's 1.3 direct write, the SDK's 1.4 control call, and the mod's own `control::set_trim`/`set_trim_end` (`../sample-converter/rust/crates/minimod/src/autotrim.rs:172`, `jobflow.rs:225`). The mod has to know which one applies (see M7), which is exactly the knowledge the SDK should hide.
- The trim module is the natural owner of "trim", but it currently only scans; the writer lives in `selection`. A caller reading the API has to know that scanning is in one module and applying in another. Keeping the scan pure while the apply submodule depends on `Selection` preserves the host-testable core.

**Proposed seam.**

```text
src/platform/trim.rs          pure scan: Layout, Edges, edges(), memory_edges()
src/platform/trim/apply.rs    pub unsafe fn apply(&Selection, first, last) -> bool
    // cfg-selected body:
    //   fw-1-3: descent::State::at(state).layers()?.write_trim(...)
    //   fw-1-4: control::set_trim(...)
src/platform/trim/v1_3.rs
src/platform/trim/v1_4.rs
src/platform/selection.rs
    identity/geometry/read_current only; set_trim_bounds removed
```

`descent` gains one method so the walk is not repeated:

```rust
impl Layers {
    pub(crate) fn write_trim(&self, first: u32, last: u32) -> bool;
}
```

**Migration.**

1. Add `descent::Layers::write_trim` using the existing `Layers::at`/`sample` accessors; add a test that it rejects a stale sample pointer.
2. Move the 1.3 `set_trim_bounds` body into `trim::v1_3::apply`; it calls `Layers::write_trim`.
3. Move the 1.4 body into `trim::v1_4::apply`; it calls `control::set_trim`.
4. Keep `Selection::set_trim_bounds` as a `#[deprecated]` shim for one release, or update the two minimod call sites in the same change (the SDK and mod are pinned by rev, so a coordinated change is feasible).
5. `control::set_trim` stays public (the mod uses it), but the trim *policy* no longer lives there.

**Validation.** SDK tests both profiles (selection/trim tests already exist); minimod AutoTrim tests; lab 1.4 (three-cycle trim toast and the returned bounds).

**Ordering note.** If S4 lands first, M7 becomes much smaller: the mod no longer needs its own 1.3/1.4 branch.

---

### S5 — Three decoders of the sample metadata, one policy copied

**Severity:** Medium · **Effort:** S · **Type:** duplicated knowledge / latent divergence.

**Where:** `src/platform/descent.rs:128-140`, `src/platform/sample.rs:11-15, 83-112, 157-166`, `src/platform/wav.rs:192`.

**Evidence.**

The authoritative decoder validates rate and channel count:

```rust
// src/platform/descent.rs:128-140 (abridged)
pub(crate) fn geometry(sample: usize) -> Option<Geometry> {
    let metadata = metadata_block(sample)?;
    let channels = u16::try_from(image::read_u32(metadata)? & 0xffff).ok()?;
    let frames = image::read_u32(metadata.checked_add(4)?)?;
    let rate = image::read_u32(metadata.checked_add(8)?)?;
    let accepted = matches!(channels, 1 | 2) && frames != 0 && RATE_RANGE.contains(&rate);
    accepted.then_some(Geometry { channels, frames, rate })
}
```

`sample::frames` already goes through it, and `sample::geometry` then re-reads the same words:

```rust
// src/platform/sample.rs:11-15
pub fn frames(sample: usize) -> u32 {
    descent::geometry(sample).map_or(0, |geometry| geometry.frames)
}

// src/platform/sample.rs:157-166
pub fn geometry(sample: usize) -> Option<(u32, u16, u32)> {
    let frames = frames(sample);
    if frames == 0 { return None; }
    let metadata = descent::metadata_block(sample)?;
    let channels = u16::try_from(image::read_u32(metadata)? & 0xffff).ok()?;
    let rate = image::read_u32(metadata.checked_add(8)?)?;
    Some((frames, channels, rate))
}
```

`memory` decodes the same header a third time, with a different width (`i32`), a different bit-depth requirement, and the rate filter applied separately:

```rust
// src/platform/sample.rs:94-107 (abridged)
let (channels, frames, rate, bits) = (word(0), word(4), word(8), word(12));
if !(1..=2).contains(&channels) || frames <= 0 || bits != 32 { return None; }
let rate = u32::try_from(rate).ok()
    .filter(|rate| descent::RATE_RANGE.contains(rate))?;
```

`wav.rs` repeats the rate literal instead of importing the policy:

```rust
// src/platform/wav.rs:192
if !(format.channels <= 2 && (8_000..=192_000).contains(&format.rate)) { return None; }
```

**Current behaviour is not wrong.** `sample::geometry` cannot return an invalid rate today because `frames()` fails first on an invalid geometry. The minimod's AutoTrim is a caller (`../sample-converter/rust/crates/minimod/src/autotrim.rs:117`), so a public type change here is a coordinated rev bump. The finding is about **latent divergence**: the invariant is enforced in three places, and the public tuple-returning function hides that it depends on the private decoder. If `frames()` is ever changed to a cheaper read (a plausible optimisation), `sample::geometry` silently becomes unvalidated.

**Proposed seam.**

```text
src/platform/geometry.rs  (or keep in descent)
    pub struct Geometry { channels: u16, frames: u32, rate: u32 }
    pub const RATE_RANGE: RangeInclusive<u32>
    pub fn read(sample: usize) -> Option<Geometry>
src/platform/sample.rs
    pub fn geometry(sample: usize) -> Option<Geometry>   // delegates, no re-read
    memory() consumes Geometry (adds `bits`)
src/platform/wav.rs
    use crate::platform::geometry::RATE_RANGE
```

`wav.rs` becomes host-testable without pulling firmware code if `RATE_RANGE` lives in a module with no `image` dependency; `descent` can re-export it. Add one test that feeds the same fixture to `descent::geometry` and `sample::geometry` and asserts equality.

**Migration.** Move the struct/constant; make `sample::geometry` delegate; replace the literal; add the parity test. If the public tuple cannot change in the same release, keep a tuple-returning shim for one rev and mark it deprecated. S-sized.

**Validation.** Both profiles; no lab change needed.

---

### S6 — The firmware contract is split between `firmware/`, five platform modules and `sites.rs`

**Severity:** Medium · **Effort:** L · **Type:** change cost / wrong-layout risk.

**Where:** `src/firmware.rs:1-20`, `src/firmware/v1_3.rs`, `src/firmware/v1_4.rs`, `src/platform/{page,pads,slice,descent,selection}.rs` (layout `#[cfg]`), `src/platform/extract.rs:227-230` (profile-specific pad encoding), `src/sites.rs:812, 987, 1048`, `docs/17-firmware.md:12-16, 97-111`.

**Evidence.**

The declared contract:

```rust
// src/firmware.rs:9-19 (abridged)
//! Both tables use the same names, so modules refer to constants instead of
//! addresses. A few operations are profile-specific capabilities gated by
//! (see `platform::selection`); the table is still the only place addresses
//! live.
```

`docs/17-firmware.md:12-16` states it, then `:97-111` documents a layout table that is *not* in the firmware table:

```markdown
| object field | 1.3.0.12 | 1.4.0.8 |
| screen binding | `0x178` | `0x1b8` |
| state layers / state program | `0x22e8` / `0x2310` | `0x23a8` / `0x23d0` |
| pad tables (program and surface) | `0x2808` / `0x2810` | `0x28b0` / `0x28b8`, probed at runtime |
```

The code mirrors that table in five platform modules with `#[cfg]` (and `extract` has a profile-specific pad encoding of its own):

```rust
// src/platform/pads.rs:13-30
#[cfg(feature = "fw-1-4")]
const PAD_STATES: usize = 0x28b0;
#[cfg(feature = "fw-1-3")]
const PAD_STATES: usize = 0x2808;
...
#[cfg(feature = "fw-1-4")]
const SURFACE_PADS: usize = 0x28b0;
#[cfg(feature = "fw-1-3")]
const SURFACE_PADS: usize = 0x2808;
```

The vtable slot is not in the table at all:

```rust
// src/sites.rs:987, 1048
let slot = unsafe { (address as *mut usize).add(27) };
```

And `pads` probes the other profile's layout at runtime because the surface cannot be reached in the lab:

```rust
// src/platform/pads.rs:32-45 (abridged)
/// The surface layout of the other stock build, tried when the profile's
/// offset does not describe a pad table. The surface object cannot be reached
/// in the lab, so this proves the table instead of trusting the guess.
#[cfg(feature = "fw-1-4")]
const ALTERNATE_SURFACE_PADS: usize = 0x2808;
...
for (step, (begin_offset, end_offset)) in [
    (SURFACE_PADS, SURFACE_PADS_END),
    (ALTERNATE_SURFACE_PADS, ALTERNATE_SURFACE_PADS_END),
]
```

**Why it matters.**

- The bump note in `src/firmware.rs:18-20` already lists the extra edits (object-layout constants, vtable slot indices, anchors), which is evidence that the table is not the whole profile contract. The problem is that those edits are scattered over five modules plus two literals in `sites`, and nothing makes a missed one fail a build or a test. `PORTING-TO-1_4.md` documents the procedure; the code does not enforce it.
- The dual probe is a lab limitation encoded into production: on 1.4 it can accept a plausible table at the 1.3 offset if one exists (the loop validates each pointer and ordering, so a wrong table is unlikely, but "unlikely" is not the same as "the profile says so").
- The slot index has no instruction word to fingerprint, unlike every entry in the address table. It must be reviewed by a human on every bump; today it is buried in a 1,200-line file.

**Proposed seam.** One per-profile layout module, next to the address table:

```text
src/firmware/layout/v1_3.rs
    pub(crate) const SCREEN_BINDING: usize = 0x178;
    pub(crate) const STATE_LAYERS: usize = 0x22e8;
    pub(crate) const STATE_PROGRAM: usize = 0x2310;
    pub(crate) const PAD_STATES: usize = 0x2808;
    pub(crate) const SURFACE_PADS: (usize, usize) = (0x2808, 0x2810);
    pub(crate) const VTABLE_SLOT_PAINT: usize = 27;
    pub(crate) const VTABLE_SLOT_KEY_PRESSED: usize = 28;
    pub(crate) const DATA_TARGET: usize = 0x2da8;
src/firmware/layout/v1_4.rs        // the mirror
src/firmware/layout.rs             // cfg re-export, like firmware.rs
```

Platform modules `use crate::firmware::layout as layout;` and stop carrying `#[cfg]` for constants. `pads` uses only `layout::SURFACE_PADS` and fails closed; the `ALTERNATE_*` constants and the probe loop are deleted. `sites` uses `layout::VTABLE_SLOT_PAINT`. The layout table in `docs/17-firmware.md` becomes a render of the same facts (and the doc says so).

**Trade-off.** Layout constants have no instruction word, so `check-firmware-table.py` cannot verify them against a binary; the existing live probe and the golden tests remain the evidence. Add a cross-profile golden test (like `firmware.rs`'s `GOLDEN`) that lists the 1.3/1.4 pairs so a copy-paste of one profile's layout into the other fails a test. That is the same technique already used for the address table.

**Migration.**

1. Add the layout modules with the values from `docs/17-firmware.md`; add a test that every pair differs as expected (or is explicitly equal).
2. Convert `pads` first (it has the dual probe), then `selection`, `slice`, `descent`, `page`, `extract`.
3. Convert the slot indices in `sites` (after S1's helper).
4. Delete the `docs` table duplication or mark it generated by a script; update `PORTING-TO-1_4.md` to "one layout file per profile".

**Validation.** Both profiles; checker; lab 1.4 (pads, trim, slices, extract). This is the phase with the highest regression surface; do it after S1–S4 so the modules are smaller.

---

### S7 — The `Firmware` boundary type is bypassed, and `image` is a feature-shim drawer

**Severity:** Medium · **Effort:** M · **Type:** native-boundary discipline.

**Where:** `src/image.rs:1-13, 17-34, 181-200, 391-459`; call sites in `extract.rs:250, 577`, `pads.rs:113, 125, 212`, `sample.rs:246, 298`, `slice.rs:215-234`, `page.rs:51`, `selection.rs:71`.

**Evidence.**

`image.rs` declares a total boundary:

```rust
// src/image.rs:4-9
//! Everything the SDK does to the firmware goes through this module: the
//! address of a hooked site, the bytes of a function prologue, the fields of an
//! object the app owns. ...
```

`Firmware` exists as the verified-image type:

```rust
// src/image.rs:17-24
pub struct Firmware {
    base: usize,
}
```

But most platform code bypasses it and combines the global base with a hardcoded offset and a `transmute`:

```rust
// src/platform/extract.rs:576-578 (abridged)
let handler: unsafe extern "C" fn(usize) =
    core::mem::transmute(image::base() + EXTRACT_HANDLER);
handler(request.screen);
```

```rust
// src/platform/pads.rs:111-113 (abridged)
let find: unsafe extern "C" fn(usize) -> FreePad =
    unsafe { core::mem::transmute(image::base() + FREE_PAD) };
```

`image.rs` also carries shims that only one feature uses:

```rust
// src/image.rs:181-200 (abridged)
pub unsafe fn insert_slice(address: usize, continuation: usize, start: u32,
                           count: u32, frames: u32) -> i32 { ... }
```

```rust
// src/image.rs:391-459 (abridged)
pub unsafe fn void_of_colour(address: usize, target: usize, colour: u32) { ... }
pub unsafe fn void_of_five(address: usize, target: usize, x: i32, ...) { ... }
pub struct TextBox { pub x: i32, ... }
pub unsafe fn void_of_eight(address: usize, first: usize, second: usize, text: TextBox) { ... }
pub unsafe fn string_from_c(address: usize, out: usize, text: usize) { ... }
```

**Why it matters.**

- The boundary is advisory: any module can call `image::base()` and `transmute`, so the "verified image" invariant is not carried by the call. `effect.rs:118` shows the intended pattern (`firmware.addr(effect.factory_offset())` with a `Firmware` in hand); the rest should follow.
- The shims put feature knowledge (JUCE text layout, slice insertion, `juce::String`) in the memory module. When `draw` changes its call shape, `image` changes too — the opposite of the intended direction.
- `image.rs` is 571 lines, and its public surface is larger than the platform modules it serves.

**Proposed seam.** Keep `image` as memory + base + object validation; move the call shims next to their callers; give platform code a verified handle:

```rust
// image.rs
pub(crate) fn verified() -> Option<Firmware>;   // Some only after set_base
impl Firmware {
    pub(crate) fn addr(&self, offset: usize) -> usize;   // already exists
}
// platform/slice.rs
unsafe fn insert(continuation: usize, start: u32, count: u32, frames: u32) -> i32;
// draw.rs
unsafe fn fill_rect(graphics: usize, ...);
unsafe fn draw_text(graphics: usize, ...);
```

`platform` code starts with `let Some(fw) = image::verified() else { ... };` and uses `fw.addr(CONST)`. The typed `unsafe fn` lives beside the only code that knows the signature; the memory boundary stays in `image`.

**Migration.** Add `verified()`; convert the `image::base()` call sites one module at a time (they already validate `base != 0` implicitly through failures; make it explicit); move the shims after S1's paint split (draw.rs is touched there anyway).

**Validation.** Both profiles; no lab change.

---

### S8 — `event.rs` owns live key state, native replay and a firmware offset

**Severity:** Medium · **Effort:** M · **Type:** dependency direction / public-module clarity.

**Where:** `src/event.rs:383-422` (SHIFT/ERASE), `:387-400` (`DATA_TARGET_OFFSET`), `:424-490` (replay), `:109-133` (surface thread-local).

**Evidence.**

```rust
// src/event.rs:383-391
/// Whether SHIFT is held, tracked by the SDK from the button hook.
static SHIFT: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
/// Whether ERASE is held, tracked by the SDK from the button hook.
static ERASE: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

/// The encoder's data target inside a surface object.
pub const DATA_TARGET_OFFSET: usize = 0x2da8;
```

```rust
// src/event.rs:424-428
/// The app's own button dispatcher, for a mod that replays an event.
fn buttons_original() -> Option<unsafe extern "C" fn(usize)> {
    // SAFETY: written once at install.
    crate::sites::originals().buttons
}
```

```rust
// src/event.rs:472-489 (abridged)
pub unsafe fn replay_button(event: &[u8; 16], key: u8) -> bool {
    let Some(original) = buttons_original() else { return false; };
    ...
    unsafe { original(bytes.as_ptr() as usize) };
    ...
}
```

**Why it matters.**

- `event` is the module a mod author reads first; it should be the vocabulary (`ButtonEvent`, `Flow`, `Mod`) and nothing runtime-specific. Instead it holds mutable process state, a firmware layout constant, and a call through the displaced native dispatcher. Understanding `replay_button` requires reading `sites`, `image` and the button ABI.
- The dependency direction is `event → sites → event` (the button handler sets `SHIFT`, which `ButtonEvent` reads): a cycle at the module level, even though it is benign at runtime.
- `DATA_TARGET_OFFSET` is used to recognise the encoder object; it is a layout fact that belongs with the other layout constants (S6).

**Proposed seam.**

```text
src/input/held.rs        SHIFT/ERASE atomics + shift()/erase()/set_shift()/set_erase()
src/sites/input.rs       button handler updates held state
src/sites/replay.rs      replay_button / replay_button_live (needs originals)
src/event.rs             types + Mod only
src/firmware/layout.rs   DATA_TARGET
```

This changes the public path. The minimod calls `mpc_sample_sdk::event::replay_button` (`ui.rs:247`, `spectral.rs:441`) and `mpc_sample_sdk::shift()` (`input.rs:355`); do a coordinated rev bump — the mod already pins the SDK by rev — and update those call sites. For third-party mods, keep thin deprecated aliases in `event` for one release. The alternative (a re-export from `event`) preserves the path but keeps the module edge `event → sites`, which is the edge this finding is about.

**Migration.** Add `input/held.rs` and `sites/replay.rs`; move the bodies out of `event`; update `sites::buttons` to call `held::set_*`; move the constant. Update the minimod's four call sites in the coordinated rev; leave deprecated `event` aliases only if third-party compatibility requires them. Tests in `event.rs` (surface context) stay.

**Validation.** Both profiles; minimod compiles with the updated call sites in the coordinated rev; lab 1.4 (SHIFT+STOP AutoTrim, chop restore replay).

---

### S9 — `loader.rs` mixes install/lifecycle with the callback runtime

**Severity:** Low-Medium · **Effort:** S · **Type:** cohesion.

**Where:** `src/loader.rs:100-128` (`with_mod`, `dispatch`, `Reentry`) vs `:130-192` (`firmware_ok`, `find_main`, `install`).

**Evidence.**

```rust
// src/loader.rs:116-128
fn dispatch<R>(slot: &std::sync::Mutex<&'static mut dyn Mod>, f: ...) -> Option<R> {
    let _reentry = Reentry::enter()?;
    let mut module = match slot.try_lock() { ... };
    Some(f(&mut **module))
}
```

`with_mod` is used by `sites` on every event; `install` runs once. They are different lifecycles in one 299-line file, alongside the `export_mod!` macro.

**Why it matters.** Only navigability: a reader looking for installation has to pass the dispatch machinery, and `sites` depends on `loader::with_mod`, which makes `loader` look like a lower layer than it is. There is no defect path.

**Proposed seam.** `src/runtime.rs` owns `MODULE`, `AUDIO`, `INPUT`, `Reentry`, `dispatch`, `with_mod`, `audio_hooks`, `input_hooks`; `loader.rs` keeps `InstallError`, `note_install_error`, `firmware_ok`, `find_main`, `install`, `export_mod!`. `loader` re-exports `with_mod` for compatibility (it is public and may be used by mods).

**Validation.** Both profiles; no behaviour change.

---

### S10 — Public surface is wider than the contract, and one contract is false

**Severity:** Low · **Effort:** S · **Type:** API hygiene / documentation accuracy.

**Where:** `src/platform/mod.rs:3-5`; `src/platform/paths.rs:74, 83, 125, 145, 152`; `src/audio.rs:308-314, 726`; `src/lib.rs:108-113`.

**Evidence.**

```rust
// src/platform/mod.rs:3-5
//! Every module here is a typed view over the loaded firmware: no policy, no
//! feature state.  A mod composes them through the [`crate::Mod`] trait or calls
//! them directly from its own feature code.
```

Counter-examples in the same layer:

- `extract.rs`: operation state machine, `IN_FLIGHT`, retry policy.
- `lighting.rs`: `OVERRIDES`, `NATIVE`, `PENDING`, `CLOSED`, `IN_FLIGHT` — mod-owned feature state.
- `seed.rs`: `BORROW`.
- `sample.rs`: service generation counters and a `OnceLock` seed.
- `control.rs` / `page.rs`: cached `g_surface` / `g_screen`.

```rust
// src/platform/paths.rs:74-83
pub fn from_object(sample: usize, frames: u32) -> Option<PathBuf> { ... }
pub fn from_object_graph(object: usize, frames: u32) -> Option<PathBuf> { ... }
```

`from_object_graph`, `unique`, `in_text` and `in_text_under` have no callers outside `paths.rs` and its tests; they are `pub` only because the module is public.

```rust
// src/audio.rs:308-314
pub static mut G_OUT_DELAY: u32 = 0;
pub static mut G_OUT_DELAY_AVG: u32 = 0;
pub static mut G_OUT_PEAK_BITS: u32 = 0;
pub static mut G_OUT_WRITE_CALLS: u32 = 0;
```

`G_OUT_DELAY*`, `G_OUT_PEAK_BITS`, `G_OUT_WRITE_CALLS` and `G_AUDIO_IN_CALLS` (`:726`) are read only inside `audio.rs`; the device tests read the `#[no_mangle]` `g_outtap`/`g_buf_*` symbols, not these. They are `pub static mut`, which invites a mod to read them unsynchronised. `audio.rs` also exports `add_planes_i32` (used by the minimod) and `stream_geometry` (a general ALSA query) — those are legitimate API.

**Why it matters.** The false platform contract is the one statement a contributor will trust when deciding where new policy belongs; it is already wrong in six modules. The unnecessary `pub`s are smaller, but `pub static mut` is a soundness invitation.

**Proposed seam.**

- Rewrite `platform/mod.rs` to state the real contract: *typed access plus the state each app service forces the SDK to retain; policy and feature decisions belong to the mod.*
- Make `paths::{from_object_graph, unique, in_text, in_text_under}` `pub(crate)` (keep `for_sample`, `for_recording`, `from_object`, `TEMP_PROJECTS` public).
- Make the unused audio counters private (or `pub(crate)`); keep the `#[no_mangle]` symbols that the tests read and document that they are test ABI.
- Keep `lib.rs` re-exports; they are the stable surface.

**Validation.** `cargo doc` and both profiles; minimod still compiles.

---

## 5. minimod findings

All paths in this section are relative to `../sample-converter/rust/crates/minimod/src/`
unless they start with a repository path (the SDK lines and the `../sample-converter/...`
references in the appendices are always explicit).

### M1 — `speech.rs` is five layers in one module

**Severity:** High · **Effort:** L · **Type:** correctness (backend divergence) + testability.

**Where:** `../sample-converter/rust/crates/minimod/src/speech.rs:1-886`.

**Evidence.**

The module header is one line:

```rust
// speech.rs:1
//! Direct-ALSA voice dictation for the native Save Project name field.
```

Inside it:

- **Editor discovery by memory scan** (`:181-211`):

```rust
// speech.rs:198-199
let mut offset = PROJECT_SAVE_EDITOR_SCAN.start;
while offset < PROJECT_SAVE_EDITOR_SCAN.end {
```

- **Audio capture + ring + resample + silence trim** (`:340-452`):

```rust
// speech.rs:430-451 (abridged)
pub(crate) fn input_interleaved(samples: &[i32], channels: usize, rate: u32) {
    if !CAPTURE_ENABLED.load(Ordering::Acquire) || channels == 0 || rate == 0 { return; }
    PCM_WRITERS.fetch_add(1, Ordering::AcqRel);
    PCM_SEQ.fetch_add(1, Ordering::AcqRel);
    ...
    PCM_AUDIO[start + frame].store(i32::midpoint(l, r) as i16, Ordering::Release);
    PCM_SEQ.fetch_add(1, Ordering::Release);
    PCM_WRITERS.fetch_sub(1, Ordering::Release);
}
```

- **Two worker backends + subprocess IPC** (`:462-661`).
- **Session state machine** (`:234-338`): `SESSION`, `GENERATION`, `SESSION_LOCK`, `PENDING`, `start`/`run`.
- **Input policy and presentation** (`:86-147`): `intercepts`, `on_button`, `status::set_status("Voice: …")`.

The backends have already diverged:

```rust
// speech.rs:744-748
fn transcribe(audio: &[f32], generation: usize) -> Result<String, String> {
    if GENERATION.load(Ordering::Acquire) != generation {
        return Err("cancelled".to_owned());
    }
    ...
}

// speech.rs:621-623
fn transcribe(audio: &[f32], _generation: usize) -> Result<String, String> {
    let mut worker = rknn_worker()?;
    ...
}
```

The send functions are the same protocol with different names:

```rust
// speech.rs:527-548 and 644-661, abridged
fn send_moonshine_audio(worker: &mut MoonshineWorker, audio: &[f32]) -> Result<String, String> {
    writeln!(worker.input, "{}", audio.len())...;
    for block in audio.chunks(4096) { ... worker.input.write_all(&bytes)...; }
    worker.input.flush()...;
    worker_read_line(&mut worker.output, 30_000)
}
```

**Why it matters.** This is the one module where a bug in one layer silently changes another's behaviour:

- The cancellation check exists in one backend and not the other. Today `run` re-checks `GENERATION` after `transcribe` (`:300`), so the consequence is a wasted inference after cancel, not a stale insertion. But the asymmetry is exactly the kind of divergence a future edit will turn into a real bug.
- The capture ring is a lock-free seqlock written from the audio callback; the session state machine and the UI strings live in the same file, so a change to "what the toast says" touches the file that owns the real-time buffer.
- The pipe protocol (`send_*`) exists twice; a protocol change (a header, a timeout, a different framing) must be made twice and kept in sync via `#[cfg]`.
- The tests cover `intercepts` and the pipe reader (`worker_read_tests`); the capture ring and the session transitions have no tests, because they are entangled with the module's statics.

**Proposed seam.**

```text
src/speech/mod.rs       pub entry points: on_paint, on_button, on_start/on_stop
src/speech/editor.rs    is_save_screen(component), find_editor(screen) -> Option<usize>
src/speech/capture.rs   Capture { begin(), push(&[i32], ch, rate), finish(gen) -> Result<Vec<f32>> }
src/speech/backend.rs   trait Worker { fn name(&self) -> &'static str;
                                      fn transcribe(&mut self, &[f32]) -> Result<String, String>; }
                        enum Backend { Moonshine(...), Rknn(...) }   // chosen once
src/speech/session.rs   GENERATION/SESSION/PENDING/state machine; owns the cancel check
src/speech/mod.rs       calls session; status/toast through a small `Ui` trait
```

The generation check moves to `session` (before and after the backend call), so it cannot be forgotten per backend. One `send_audio` implementation is shared, with the worker's input/output streams passed in.

**Migration.**

1. Move the editor scan to `editor.rs` (pure memory reads; add a fixture test).
2. Move the capture ring/resample/trim to `capture.rs`; expose `Capture::finish(generation)` and keep `input_interleaved` as a thin adapter.
3. Introduce `backend::Worker`; implement it for `MoonshineWorker` and `RknnWorker`; move `send_*` to one function; delete the per-backend `transcribe` and put the generation check in `session`.
4. Move the session state to `session.rs`; `speech/mod.rs` keeps the SDK-facing entry points.
5. Keep the status strings in one `fn status(...)` at the `mod.rs` level (or a `Ui` trait), so the capture module does not format user text.

**Validation.** `cargo test --features fw-1-4,dictation` (97 tests, including `worker_read_tests`); `--features fw-1-4,dictation-rknn` if it compiles in CI; lab 1.4 with dictation. The 1.3 build is compile/test only (no 1.3 lab).

**Note.** Do not split by line count; split along the five responsibilities above. The capture type is independently testable with a fake `push` sequence, which is the main win.

---

### M2 — `ui.rs` is a model, a dispatcher, a native page-restore machine and a repaint pump

**Severity:** High · **Effort:** M · **Type:** wrong dependency direction + testability.

**Where:** `../sample-converter/rust/crates/minimod/src/ui.rs:21-340`.

**Evidence.**

It owns the 16 Levels/synth state:

```rust
// ui.rs:22-33
pub struct State {
    pub trim_step: i32,
    pub octave: i32,
    pub synth_octave: i32,
    pub microtonal: bool,
}
```

The pure pitch module depends on it:

```rust
// levels.rs:98-99
pub fn apply(applied: i32) -> i32 {
    let pitch = pitch(applied, crate::ui::octave(), crate::ui::microtonal());
```

It owns the action dispatcher:

```rust
// ui.rs:56
pub(crate) fn apply_action(action: Action, event: ButtonEvent, last_pad: i32) -> bool {
```

It owns the native page-restore machine:

```rust
// ui.rs:212, 235
pub fn queue_chop_restore(screen: usize, before: bool) { ... }
pub fn restore_pending_chop(event: &ButtonEvent) { ... }
```

It owns the repaint pump, with hardcoded feature knowledge:

```rust
// ui.rs:314-325 (abridged)
pub fn pump_component() -> usize {
    if looper::looper_is_open() != 0 { return current_component(); }
    if mpc_sample_sdk::draw::toast_repaint_due(crate::clock::now_ms()) { return current_component(); }
    if crate::jobflow::running() || crate::spectral::live_active() { return current_component(); }
    if REPAINT_REQUESTED.swap(false, Ordering::AcqRel) { current_component() } else { 0 }
}
```

**Why it matters.**

- `levels.rs` is pure arithmetic with its own tests, but its input comes from a UI module. That is a dependency inversion: the pitch math cannot be tested or reused without the UI state, and a change to `ui::State` can change pitch behaviour.
- `apply_action` is the global switch for every feature (autotrim, levels, midi, menu, jobflow, looper, settings). Every new action edits `ui.rs`, `buttons.rs` and `input.rs` — three modules for one feature.
- The chop restore is native-event replay, not UI state; it is the only place in the crate that knows the page-mode restore protocol, and it is buried under a module named "ui".
- `pump_component` enumerates the features that need frames; adding a feature with animation means editing the pump, and the pump's name suggests it is generic.

**Proposed seam.**

```text
src/levels.rs          octave/microtonal state + pitch (pure; no ui import)
src/bass_page.rs       synth_octave (with M4)
src/autotrim.rs        trim_step (view state belongs to the trim feature)
src/dispatch.rs        apply_action(action, event, last_pad) -> ReleasePads
src/view_restore.rs    CHOP_RESTORE/LAST_BUTTON/queue/restore
src/repaint.rs         RepaintPump { sources: &[fn() -> bool] } + request_repaint
src/ui.rs              thin facade re-exporting the above for compatibility
```

The pump takes its active-source list from the caller (or a registered list built in `lib.rs`), so `repaint.rs` does not name `jobflow` or `spectral`.

**Migration.** Split `State` by owner first (levels compiles without ui); then the dispatcher; then the restore; then the pump. `ui::State` is used by `module.rs` and `input.rs`; keep a `pub use` so the change is internal.

**Validation.** Minimod tests all three feature sets; lab 1.4 (octave, microtonal, chop restore after extract, looper pulse repaint).

---

### M3 — `jobflow.rs` fuses orchestration, presentation and pad policy

**Severity:** Medium · **Effort:** M · **Type:** presentation coupling + duplicated allocation.

**Where:** `../sample-converter/rust/crates/minimod/src/jobflow.rs:27-821`.

**Evidence.**

```rust
// jobflow.rs:27-33
struct Report {
    status: &'static str,
    /// Whether `status` is the whole line, rather than `"<action>: <status>"`.
    raw: bool,
    toast: &'static str,
}
```

```rust
// jobflow.rs:472-486 (abridged)
fn free_destination(surface: usize, program: usize, last: i32) -> Option<usize> {
    if surface != 0 {
        let empty = |pad: usize| pads::pad_is_empty(surface, pad) == Some(true);
        if let Some(pad) = (0..128).find(|pad| ... == last && empty(*pad))
            .or_else(|| (0..128).find(|pad| empty(*pad))) { return Some(pad); }
    }
    unsafe { pads::first_free_pad(program) }.and_then(|pad| usize::try_from(pad).ok())
}
```

It mutates the menu's state and the menu calls back into it:

```rust
// jobflow.rs:581, 621-632
menu.busy = 1;
...
fn finish_state() {
    RUNNING.store(false, Ordering::Release);
    let was_bass = crate::menu::state().bass_edit != 0;
    crate::menu::with_state_mut(|menu| { menu.busy = 0; menu.open = 0; menu.bass_edit = 0; });
    ...
}
```

```rust
// jobflow.rs:735
pub fn menu_activate(event: &[u8; 16], last_pad: i32, surface: usize) { ... }
```

**Why it matters.**

- `Report` carries user-facing strings in the same type that decides a render's outcome. A test that wants to assert "the render failed because the pad was full" has to compare a status line, and any copy edit is a code change in the job layer.
- `free_destination` re-implements pad scanning (`0..128` + `pad_is_empty` + `first_free_pad`) instead of one SDK helper; `autotrim` has its own four-strategy resolver for the *selected* pad. The two notions of "the target pad" (free destination vs selected source) can drift, and both are in feature code.
- The menu ↔ jobflow cycle is real: `jobflow` writes `menu.busy`/`menu.open`, and `menu_activate` builds `menu::Hooks` whose functions are `jobflow` functions. It is masked by function pointers, not by design.
- "Busy" has three owners: `menu.busy`, `jobflow::TASK`/`RUNNING`, `spectral::LIVE_ACTIVE`. `jobflow::busy()` (`:607`) has one internal caller (`jobflow.rs:700`) and no external one, while `running()` is the pump's source and `menu.busy` is the UI's source. Three states can disagree.

**Proposed seam.**

```text
src/jobflow/outcome.rs   enum Failure { ... }, struct JobOutcome { pad, kind, ... };
                         no strings; the view maps Failure -> (status, toast)
src/jobflow/target.rs    choose(surface, program, last) -> Option<usize>
src/jobflow.rs           start/finish/task slot; exposes `Busy` only
src/menu.rs              no `busy` field; reads jobflow::Busy (or the caller passes it)
```

`Busy` is one atomic/state machine; `menu` reads it, the pump reads it, and `finish` clears it. The menu closes because the caller (overlay/module) reacts to a completed job, not because `jobflow` mutates `menu`.

**Migration.** (1) Replace the three busy flags with one `Busy` and update the readers (this alone removes the disagreement). (2) Replace `Report` with `Failure`/`JobOutcome`, move the strings into `overlay`/`menu` rendering. (3) Move `free_destination` to `target.rs` and make `autotrim` use it too if its semantics match (they do not exactly; compare before merging). (4) Remove `menu.busy`.

**Validation.** Minimod tests; lab 1.4 (HPSS split, reverb effect, bass render, failure toast, menu closes on completion).

---

### M4 — `menu.rs` owns the synth preset store

**Severity:** Medium · **Effort:** M · **Type:** feature coupling (menu is load-bearing for synth).

**Where:** `../sample-converter/rust/crates/minimod/src/menu.rs:146-455`.

**Evidence.**

The view:

```rust
// menu.rs:147-153
const PANEL: u32 = 0xff10_1014;
const ACCENT: u32 = 0xffff_b43c;
...
// menu.rs:181
pub fn draw(graphics: usize, state: &State, busy: bool, status: &str, knobs: [f32; 3]) {
```

The row dispatcher:

```rust
// menu.rs:78
pub fn activate(state: &mut State, event: &[u8; 16], hooks: Hooks, last_pad: i32, surface: usize) {
```

The synth preset store and page:

```rust
// menu.rs:383-390
export_static!(... g_bass_knob: Global<[f32; 3]> = Global::new(Kind::Bass.defaults()));
export_static!(... g_bass_kind: Global<i32> = Global::new(0));

pub fn bass_kind() -> Kind { ... }
```

```rust
// menu.rs:441-455
pub fn bass_page(state: &mut State) {
    let knobs = bass_knobs();
    crate::ui::reset_synth_octave();
    state.bass_edit = 1;
    crate::synth_lights::show();
    crate::backend::bass::preview_set_kind(bass_kind());
    ...
}
```

The synth render depends on the menu:

```rust
// jobflow.rs:583-584
let knobs = crate::menu::bass_knobs();
let kind = crate::menu::bass_kind();
```

**Why it matters.** The bass page is a feature, not a menu row. Its parameters (`g_bass_kind`, `g_bass_knob`), its page-visibility flag (`LIVE_BASS_PAGE`, `:361`), its lights and its preview are all in `menu.rs`, so deleting or renaming the menu would break the synth. The device-test symbols (`g_bass_kind`, `g_bass_knob`) are exported from the menu as a side effect of where the state was first needed. `with_state_mut` also publishes `LIVE_BASS_PAGE` as a hidden side effect (`:370-378`), which is why the surface path and the mode path can disagree (M5).

**Proposed seam.**

```text
src/bass_page.rs     Kind, knobs[3], LIVE_BASS_PAGE, page visibility,
                     g_bass_kind/g_bass_knob exports, preview/lights transitions
src/menu/model.rs    State { open, selection }, rows, activate
src/menu/view.rs     draw(graphics, &MenuModel, &BassParams, busy, status)
src/menu.rs          re-export facade
```

`jobflow` reads `bass_page::{kind, knobs}`; `module` writes knobs through `bass_page`; `menu` no longer owns the preset.

**Migration.** Move the state and exports first (keep symbol names), then the view, then the rows. Update `input`/`module`/`jobflow` imports.

**Validation.** Minimod tests; lab 1.4 (synth page, knob CC, render, lights).

---

### M5 — Event dispatch is a hub, and screen facts have two sources

**Severity:** Medium · **Effort:** M · **Type:** drift risk (real today) + change amplification.

**Where:** `../sample-converter/rust/crates/minimod/src/input.rs:551-573`, `:345-356`, `:425-436`; `module.rs:70-100`; `spectral.rs:373-379, 513-517`; `menu.rs:361-378`.

**Evidence.**

Two predicates for the same question:

```rust
// input.rs:349 (pad path)
let bass_page = crate::menu::live_bass_page();
// input.rs:561 (mode path)
menu: menu.open != 0,
bass_edit: menu.bass_edit != 0,
```

```rust
// input.rs:352 vs :561
spectral: crate::spectral::live_active(),   // atomic mirror
spectral: crate::spectral::is_active(),     // Global state
```

`live_active` is a stored mirror (`spectral.rs:373-378`), `is_active` reads the state (`:513-517`). `input::pad` uses one, `input::modes` the other, so a divergence means a pad is consumed on one path and forwarded on the other.

`module.rs` is not wiring; it encodes ordering policy and a release-drain algorithm:

```rust
// module.rs:70-96 (abridged)
fn on_button(&mut self, event: ButtonEvent) -> Flow {
    ...
    crate::ui::note_button(&event);
    crate::overlay::poll_offpage();
    crate::spectral::on_button(&event);
    crate::ui::restore_pending_chop(&event);
    let decision = crate::input::button(&mut self.input, event);
    ...
    if release_pads {
        crate::input::cancel_forwarding();
        while let Some(release) = crate::input::take_forwarded_release() {
            unsafe { mpc_sample_sdk::midi::send_note_off(...) };
            crate::input::finish_forced_release(&release);
        }
    }
    decision.flow
}
```

**Why it matters.** The duplicate predicates are the most likely source of a "pad does nothing on one screen" bug: the two paths already use different storage. The hub means adding a screen requires editing `input.rs`, `buttons.rs::Screens`, `routing.rs::Screens` and `module.rs`; the release-drain loop is input-ledger logic living in the entry point, where it cannot be tested without the whole mod.

**Proposed seam.**

```text
src/screens.rs      struct Screens { menu_open, bass_edit, looper, spectral, levels,
                                     page_visible, chop_mode, shift, erase }
                    fn capture() -> Screens   // one owner, computed once per event
src/input.rs        fn button(..., &Screens), fn pad(..., &Screens), fn cc(..., &Screens)
src/module.rs       entry points only: capture Screens, call input, apply the action
src/input.rs        finish_forwarded(input: &mut State)  // the drain loop
```

Delete `LIVE_BASS_PAGE`/`LIVE_ACTIVE` mirrors or make the snapshot the only source; either way, one read per event.

**Migration.** Add `Screens::capture`, pass it to `input`/`buttons`/`routing`; remove the mirrors from the pad path; move the drain loop into `input` behind a test (the ledger already has tests). Remove the unused `menu::is_open`/`is_busy`; keep `jobflow::busy` (it has an internal caller) or fold it into `Busy`.

**Validation.** Minimod tests; lab 1.4 (SHIFT+STOP, pad ownership on bass page/looper/spectral, chop restore).

---

### M6 — Pad counts and the pad root are known in six places

**Severity:** Low-Medium · **Effort:** S-M · **Type:** duplicated constants + wrong dependency.

**Where:** `../sample-converter/rust/crates/minimod/src/pad_ledger.rs:11`, `input.rs:169`, `midi.rs:59,156`, `autotrim.rs:66,187`, `jobflow.rs:479`, `synth_lights.rs:12`, `midi.rs:442`.

**Evidence.**

```rust
// pad_ledger.rs:11, input.rs:169
const PADS: usize = 128;
// midi.rs:59, 156
pub replayed: [AtomicU8; 128],
slots: [[NoteSlot; PER_NOTE]; 128],
// autotrim.rs:66
for pad in 0..128 {
// jobflow.rs:479
(0..128).find(...)
// synth_lights.rs:12
const PADS: u8 = 16;
// midi.rs:442
row: i32::from(facts.number) - crate::autotrim::pad_root(last_pad),
```

**Why it matters.** A pad-count or grid change needs six edits; the 16-pad synth grid uses a separate literal instead of the bass backend's `PADS`; and the MIDI replay row asks the AutoTrim module for the pad's root note, so a change to AutoTrim's lookup can change MIDI pitch. Today the values agree, so this is change cost, not a defect.

**Proposed seam.**

```text
src/pad_layout.rs   const PADS: usize = 128;
                    const GRID: usize = 16;
                    fn row_col(pad) -> (i32, i32);
                    fn note_for(row: i32) -> i32;
src/tuning.rs       fn pad_root(pad: i32) -> i32   // reads the live pad's sample root
```

Use `bass::PADS` for the synth grid or `pad_layout::GRID`. Move `pad_root` next to the pitch code (`levels`/`tuning`); `midi` then depends on pitch, not on trim.

**Validation.** Minimod tests; no lab change.

---

### M7 — `autotrim.rs` interleaves two firmware variants and leaks 1.3 fields upward

**Severity:** Medium · **Effort:** M · **Type:** cfg leakage + duplicated flow.

**Where:** `../sample-converter/rust/crates/minimod/src/autotrim.rs:21-33, 92-180`, callers `ui.rs:92-99`.

**Evidence.**

```rust
// autotrim.rs:21-31
pub struct Context {
    #[cfg(feature = "fw-1-3")]
    pub surface: usize,
    #[cfg(feature = "fw-1-3")]
    pub control: usize,
    pub step: i32,
    pub last_pad: i32,
}
```

```rust
// autotrim.rs:92-180 (structure)
pub fn run(context: Context) -> bool {
    ...
    #[cfg(feature = "fw-1-4")]
    let selected = { ... };
    #[cfg(feature = "fw-1-4")]
    let sample = selected.sample();
    #[cfg(feature = "fw-1-3")]
    let (control, surface) = (context.control, context.surface);
    #[cfg(feature = "fw-1-3")]
    let Some((pad, sample)) = selected_sample(surface, context.last_pad) else { ... };
    ...
    #[cfg(feature = "fw-1-4")]
    { ... current.set_trim_bounds(first, last) ... }
    #[cfg(feature = "fw-1-3")]
    if surface == 0 { ... selected.set_trim_bounds(first, last) ... }
    #[cfg(feature = "fw-1-3")]
    unsafe { crate::control::set_trim(control, surface, pad, first, last + 1) };
}
```

The caller must construct the cfg'd fields:

```rust
// ui.rs:92-99 (abridged)
crate::autotrim::run(crate::autotrim::Context {
    #[cfg(feature = "fw-1-3")]
    surface: crate::control::surface(),
    #[cfg(feature = "fw-1-3")]
    control: crate::control::control(),
    step,
    last_pad,
})
```

**Why it matters.** The common flow (frames, ratio, toast, failure, repaint) is duplicated across two cfg branches; an edit to the toast order or the ratio selection must be applied twice, and the compiler will not catch a branch that was left behind. The 1.3 `selected_sample` tries four resolution strategies in one function (page→pad_for_state, program→pad_slot scan, pad_for_sample, physical last_pad); each is a different answer to "which pad".

**Proposed seam.** If S4 lands first, the SDK's `trim::apply` gives one writer for both profiles:

```rust
// autotrim.rs
struct Target { pad: i32, sample: usize }
fn resolve() -> Option<Target>;            // cfg-chosen module, one implementation each
// run: frames -> ratio -> bounds -> toast -> target.apply(first, last)
```

`Context` loses `surface`/`control`; `ui` constructs one non-cfg struct. The physical-pad fallback stays in the 1.3 resolver (or is removed if the selection-based path is reliable), not in the shared flow.

**Migration.** Do S4 first; then replace `Context` with `Target` resolution; then collapse the two branches into one `apply`. The 1.3 resolver should return `Target` and a `TrimWriter` (SDK `trim::apply` for both, once S4 exists).

**Validation.** Minimod AutoTrim tests (the three-cycle ratios); lab 1.4 (toast, bounds, repaint); 1.3 compile/test only.

---

## 6. What is already well separated (do not refactor)

These are the patterns to keep; citing them here prevents the proposal from turning into a rewrite.

| Area | Evidence | Why it is good |
|---|---|---|
| Firmware tables | `src/firmware.rs:72-207`, `v1_3.rs`, `v1_4.rs`; `scripts/check-firmware-table.py` | One name per site, golden words, cross-profile checker, anchors |
| Trampoline engine | `src/hook.rs:1-17, 154-398, 566-587` | One mechanism; two-phase prepare/commit; refuses PC-relative prologues; icache flush |
| Image boundary (memory half) | `src/image.rs:1-13, 95-131, 243-280` | `/proc/self/mem`, no raw dereference, object validation, fail-closed |
| Worker/result handoff | `src/task.rs:1-193`, `src/render.rs:1-117` | Pure concurrency + pure data; no feature knowledge |
| Trim scanning | `src/platform/trim.rs:1-458` | Pure file/memory scan, no firmware, host tests |
| WAV parsing | `src/platform/wav.rs` | Pure parser, explicit encoding/geometry, host tests |
| Writer substitution | `src/platform/writer.rs:1-40` | Crate-private, one plan, RAII lifetime, 9 tests |
| Effect ownership | `src/platform/effect.rs:96-130` | `Instance` RAII over a native object; `Firmware` in hand |
| minimod input decisions | `buttons.rs:1-10`, `routing.rs` | Pure functions of event + state; tests prove it |
| minimod DSP | `backend/{bass,hpss,spectral,looper}.rs` | No policy, no strings, no UI |
| minimod spectral/looper split | `spectral.rs` + `spectral_machine.rs`; `backend/looper.rs` + `looper_view.rs` | Machine / view / engine separated |
| minimod config | `cfg.rs` + `settings.rs` | File layer vs thread/hot path |
| minimod press ledger | `pad_ledger.rs` | Bounded, allocation-free, one ownership model |

The refactor should **not** introduce traits for these. In particular, do not put a trait object on the audio path, the pad path or the paint path; the SDK's function-pointer hooks are the right mechanism.

---

## 7. Target architecture

### 7.1 SDK module tree and allowed edges

```text
src/
  firmware/            addresses, guards, anchors, vtables, layout (S6)
  image.rs             memory + base + object validation
  hook.rs              trampolines
  runtime.rs           module slot, dispatch, hooks snapshot (S9)
  loader.rs            install/verify/errors + export_mod!
  sites/
    mod.rs             table, index, Originals, install
    input.rs           buttons, pads, encoder, surface, cc, pitch
    paint.rs           VtablePatch + paint handlers (S1)
    extract.rs         extract command trampolines (S3)
    replay.rs          replay_button* (S8)
  platform/
    command.rs         range patch/restore (S3)
    trim.rs            pure scan (S4); trim/apply.rs + trim/v1_3.rs + trim/v1_4.rs
    text.rs            TextEditor vtable + typing (S1)
    ...                typed views, no sites import (S2)
  event.rs             types + Mod only (S8)
  input/held.rs        shift/erase (S8)
  audio.rs             taps + OutputInfo + ALSA (unchanged surface)
  draw.rs              Graphics + toast (paint split moves here or to sites/paint)
  ...
```

Allowed dependency direction (enforce with a CI grep where practical):

```text
firmware  ← image ← hook
firmware  ← sites ← loader
platform  → image, firmware
sites     → platform, event, draw, midi, runtime
runtime   → event (the Mod type and the slot)
event.rs  → types only
```

Forbidden, and worth a CI check:

- `platform/*` referencing `crate::sites` (removes the S2 cycle).
- `firmware/*` referencing anything but `core`.
- `event.rs` calling `image` or `sites` (after S8).

### 7.2 minimod module tree

```text
src/
  lib.rs, module.rs          entry points only
  screens.rs                 one snapshot per event (M5)
  input.rs, buttons.rs, routing.rs, pad_ledger.rs
  dispatch.rs                apply_action (M2)
  view_restore.rs            chop restore (M2)
  repaint.rs                 pump with registered sources (M2)
  levels.rs                  pitch math + octave state (M2)
  bass_page.rs               synth preset/page (M4)
  menu/{model,view}.rs       rows + drawing (M4)
  jobflow/{mod,outcome,target}.rs
  speech/{mod,editor,capture,backend,session}.rs
  pad_layout.rs, tuning.rs
  autotrim.rs                single flow (M7)
  backend/, spectral*, looper*, recent, settings, cfg
```

Rule: a feature module may depend on `sdk` and on pure helpers; it may not depend on another feature's mutable state. The exceptions today (`jobflow` ↔ `menu`, `levels` → `ui`, `midi` → `autotrim`) are addressed by M2, M3, M4 and M6.

---

## 8. Phased plan

Every phase is behaviour-preserving and independently shippable. Each phase ends with the validation matrix in §9.

| Phase | Contents | Findings | Effort | Risk |
|---|---|---|---|---|
| **P0** Mechanical | Fix the two false contracts; make unused `pub` private; dedupe the paint installer into one helper; reuse `Layers` in 1.3 trim; share `RATE_RANGE`; parity test for geometry | S1 (helper only), S4 (Layers), S5, S10 | 1–1.5 d | very low |
| **P1** SDK ownership | `runtime.rs`; `sites/` split; text-editor move; one originals owner; `command::with_range`; `trim::apply`; `event` facade | S1, S2, S3, S4, S8, S9 | 3–4 d | medium |
| **P2** Firmware contract | `firmware/layout` per profile; remove dual probe; slot indices; doc generation | S6, S7 | 3–4 d | medium-high (widest mechanical surface) |
| **P3** minimod | `speech/` split; `ui` split; `screens` snapshot; `bass_page`; `jobflow` outcome/busy; pad layout | M1–M7 | 5–7 d | medium |

**Suggested order inside P1:** S2 → S9 → S1 → S3 → S4 → S8. S2 removes the cycle that would otherwise make S1's `sites` split pull on platform modules; S4 depends on `descent`, not on `sites`.

**Suggested order inside P3:** M1 (highest defect risk) → M5 (drift) → M2 → M3 → M4 → M6 → M7. Do M7 after SDK S4; it shrinks to a resolver change.

**Do not batch phases.** A single PR that moves `sites`, `extract` and trim is unreviewable and will hide a behaviour change. One seam per commit, with the tests that prove it.

---

## 9. Validation matrix

| Change area | SDK 1.3 | SDK 1.4 | minimod default | minimod 1.4 | minimod 1.4+dictation | checker | lab 1.4 |
|---|---|---|---|---|---|---|---|
| P0 | `cargo test --lib` | `--no-default-features --features fw-1-4` | `cargo test` | `--features fw-1-4` | `--features fw-1-4,dictation` | `--self-test` | only if a runtime path changes |
| P1 | same | same | same | same | same | same | yes (paint, trim, extract, replay) |
| P2 | same | same | same | same | same | `--self-test` + binary check | yes (pads, trim, slices, extract) |
| P3 | — | — | `cargo test` | `--features fw-1-4` | `--features fw-1-4,dictation` | — | yes (dictation, AutoTrim, menu, jobflow) |

Lab coverage available today: **1.4 only** (install/preload, Sample page paint, Save Project paint, AutoTrim, dictation, extract, looper, lights). 1.3 is compiled/tested/packaged but cannot be booted: `firmware/extracted` and `firmware/1.4.0-extracted` are both 1.4 part sets, and the repo has no AZ0x extractor. Any claim of 1.3 runtime validation must wait for a 1.3 image set (`part1` boot ext2 with `kernel.fit`, `part2` rootfs ext4, `parr` recovery ext2) or a physical device.

Acceptance per phase:

1. Both SDK profiles compile and test; clippy clean for both.
2. `check-firmware-table.py` passes (and `--self-test`).
3. minimod compiles for default, `fw-1-4`, `fw-1-4,dictation`; clippy clean.
4. No public API removal without a coordinated rev bump; `lib.rs` re-exports remain.
5. The diff contains no behavioural change outside the named seam; the commit message says which finding it closes.

---

## 10. Risks, non-goals, alternatives

**Risks.**

- **Refactor churn in a two-profile build.** Every mechanical move must compile twice. The firmware tables are safe; the platform `cfg` is not. P2 is the widest surface and should follow P1 so files are smaller.
- **Public API compatibility.** `sites`' capability helpers, `event::replay_button*`, `control::apply`/`original`, `paths::for_recording` are used by the minimod (pinned by rev) and possibly by other mods. Preserve the paths via `lib.rs`/module re-exports.
- **Layout constants cannot be fingerprinted.** Moving them into `firmware/layout` makes them easier to review, not verifiable. Keep the live probes/tests and the doc table.
- **`static mut` → `OnceLock`.** `OnceLock` has a small runtime cost on first read; these are install-time or cold paths, not the audio tap. Do not convert the audio tap's scratch buffers in the same change.

**Non-goals.**

- Splitting files by line count. `audio.rs` is big but cohesive; `firmware.rs` is big but one job.
- A trait object for every platform module. The SDK's hook ABI is function pointers; dynamic dispatch in a callback is the wrong tool.
- Rewriting the firmware tables into one runtime-selected table. The two-profile compile-time split is a safety feature; keep it.
- Changing `panic = "abort"` policy, the two-phase install, or the no-allocation-on-audio-thread rule. Those were deliberate decisions.

**Alternatives considered.**

- **"Just document the couplings."** Rejected: the `sites` header is already wrong (S1); documentation without a structural seam decays.
- **"Move all layout into `firmware/` and delete the platform cfg."** This is the direction of S6, but the full move (including every field offset in `slice`, `effect`, `sample`) is a much larger change; the proposal starts with the profile-level layout constants and the slot indices, and leaves per-module field offsets next to the code that reads them. Revisit after P2 if the bump procedure is still split.
- **"Introduce a `FirmwareCalls` service locator."** Rejected: it is another global; S2's parameter passing is smaller and testable.
- **"Split `speech.rs` by backend only."** Rejected: the capture ring and the session state machine are independent of the backend and are the parts that need tests.

---

## Appendix A — Finding index

| ID | Area | Severity | Effort | Main evidence |
|---|---|---|---|---|
| S1 | `sites.rs` god module; duplicate paint patchers; text-editor typing | High | L | `sites.rs:1-5, 130-136, 811-866, 980-1018, 1041-1086`; `lib.rs:108-113` |
| S2 | Displaced functions in three stores; `sites` ↔ `lighting` cycle | High | M | `sites.rs:49-73`; `extract.rs:184-188, 290, 317`; `control.rs:21`; `lighting.rs:245` |
| S3 | `extract.rs` model + hooks + patching + verdict | High | L | `extract.rs:20-27, 123-146, 223, 270, 314, 353-435, 586-614` |
| S4 | Trim has no owner; 1.3 walk bypasses `descent` | Med-High | M | `selection.rs:11-16, 181-209`; `control.rs:13-15`; `descent.rs:19-31`; `trim.rs:1-8` |
| S5 | Three metadata decoders; rate policy copied | Medium | S | `descent.rs:128-140`; `sample.rs:11-15, 94-107, 157-166`; `wav.rs:192` |
| S6 | Firmware contract split; slot 27/28; dual pad probe | Medium | L | `firmware.rs:9-19`; `pads.rs:13-45`; `sites.rs:987, 1048`; `docs/17-firmware.md:97-111` |
| S7 | `Firmware` boundary bypassed; feature shims in `image` | Medium | M | `image.rs:1-9, 17-24, 181-200, 391-459`; `extract.rs:577`; `sample.rs:298` |
| S8 | `event.rs` owns key state, replay, layout constant | Medium | M | `event.rs:383-391, 424-490`; `sites.rs:674-728` |
| S9 | `loader.rs` lifecycle + dispatch runtime | Low-Med | S | `loader.rs:100-128, 130-192` |
| S10 | Public surface over-wide; false platform contract | Low | S | `platform/mod.rs:3-5`; `paths.rs:74-152`; `audio.rs:308-314` |
| M1 | `speech.rs` five layers; backend divergence | High | L | `speech.rs:1, 86-147, 181-211, 340-452, 527-548, 621-623, 744-748` |
| M2 | `ui.rs` model + dispatch + page restore + pump | High | M | `ui.rs:22-33, 56, 212-235, 314-325`; `levels.rs:98-109` |
| M3 | `jobflow.rs` presentation + pad policy; menu cycle; three busy owners | Medium | M | `jobflow.rs:27-33, 472-486, 581, 607, 621-632, 735`; `menu.rs:78` |
| M4 | `menu.rs` owns synth preset store | Medium | M | `menu.rs:147-153, 181, 361-378, 383-455`; `jobflow.rs:583-584` |
| M5 | Dispatch hub; duplicate screen predicates | Medium | M | `input.rs:349-352, 551-573`; `module.rs:70-100`; `spectral.rs:373-379, 513-517` |
| M6 | Pad counts in six places; `midi` → `autotrim::pad_root` | Low-Med | S-M | `pad_ledger.rs:11`; `input.rs:169`; `midi.rs:59, 156, 442`; `autotrim.rs:66`; `synth_lights.rs:12` |
| M7 | `autotrim` cfg interleave; `Context` leak | Medium | M | `autotrim.rs:21-33, 92-180`; `ui.rs:92-99` |

---

## Appendix B — Reference index

The principal `file:line` references above, grouped by file, so a reviewer can spot-check.

### SDK

- `src/lib.rs:94-113` — public module list and re-exports.
- `src/firmware.rs:9-19, 72-207` — profile contract, `fingerprints()`, golden test.
- `src/firmware/v1_3.rs`, `src/firmware/v1_4.rs` — address tables and anchors.
- `src/hook.rs:1-17, 154-398, 425-587` — trampolines, prepare/commit, mapping.
- `src/image.rs:1-13, 17-34, 95-131, 181-200, 243-280, 391-459` — boundary, memory ops, shims.
- `src/loader.rs:100-128, 130-192` — dispatch vs install.
- `src/event.rs:109-133, 383-391, 424-490` — surface context, held keys, replay.
- `src/sites.rs:1-5, 49-73, 128-136, 142-197, 201-323, 333-340, 674-728, 770-866, 980-1086` — everything S1/S2/S8 cite.
- `src/platform/mod.rs:3-5` — the false contract.
- `src/platform/descent.rs:19-37, 128-140` — layer walk, rate policy, geometry.
- `src/platform/selection.rs:11-16, 96-114, 168-236` — trim fields, 1.4 context, 1.3/1.4 apply.
- `src/platform/trim.rs:1-58` — pure scan.
- `src/platform/control.rs:13-15, 21-22, 82, 111-136` — op codes, original, `set_trim`/`apply`.
- `src/platform/extract.rs:1-10, 20-27, 123-146, 184-188, 223, 270, 290, 314-317, 353-435, 479-614` — S3.
- `src/platform/pads.rs:10-45, 154-291` — layouts, dual probe, pad models.
- `src/platform/sample.rs:11-15, 83-112, 157-166` — frames, memory, geometry.
- `src/platform/wav.rs:186-196` — rate literal.
- `src/platform/paths.rs:38-50, 74-152` — path resolution and over-wide publics.
- `src/platform/lighting.rs:18-40, 243-252` — override state, forward read.
- `src/platform/effect.rs:96-130` — `Instance` RAII (positive example).
- `src/platform/writer.rs:1-40` — substitution plan (positive example).
- `src/audio.rs:305-320, 523-533, 626-650, 726` — exported/test symbols and delay policy.
- `src/task.rs`, `src/render.rs` — worker/result handoff (positive example).
- `scripts/check-firmware-table.py` — binary checker and `--self-test`.
- `docs/17-firmware.md:12-16, 95-125` — declared contract and layout table.

### minimod

- `../sample-converter/rust/crates/minimod/src/speech.rs:1, 52-53, 86-147, 181-211, 234-338, 340-452, 462-661, 744-800` — M1.
- `.../ui.rs:22-33, 56-138, 196-289, 299-335` — M2.
- `.../levels.rs:98-109` — the `ui` dependency.
- `.../jobflow.rs:27-33, 472-486, 570-584, 596-640, 689-749` — M3.
- `.../menu.rs:64-137, 147-181, 246-327, 361-378, 383-455, 502-510` — M4 and unused predicates.
- `.../input.rs:169, 345-356, 425-436, 551-573` — M5/M6.
- `.../module.rs:40-60, 70-120` — M5.
- `.../spectral.rs:373-379, 465, 513-517` — duplicate predicates.
- `.../autotrim.rs:21-33, 53-90, 92-180, 187` — M7/M6.
- `.../midi.rs:59, 156, 442` — M6.
- `.../pad_ledger.rs:11`, `.../synth_lights.rs:12` — M6.
- `.../buttons.rs:1-10`, `.../routing.rs:1-10`, `.../backend/*` — positive examples.

---

## Appendix C — Glossary

| Term | Meaning in this codebase |
|---|---|
| site | one firmware function the SDK branches from; `table()` has 23 |
| original | the trampoline that carries the displaced prologue; typed in `Originals` |
| anchor | the instruction word at a vtable slot's target, used to prove the class layout |
| guard / probe | a fingerprinted word that proves the image is the tested build |
| layout | object field offsets and vtable slot indices, per firmware profile |
| operation | one armed Extract: request, patches, completion |
| plan | one armed writer substitution (`writer::Plan`) |
| held | SHIFT/ERASE state tracked after the mod sees the event |
| screen | the live Sample page component recorded by the paint hook |
| busy | "a render is running"; today three different flags |
