//! The Extract command hooks: constructor, execute and free-pad finder.
//!
//! The public request model and the verdict live in `platform::extract`; this
//! module owns the in-app handshake, the operation the hooks read, and the
//! command-range patching.

use core::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use crate::platform::command;
use crate::platform::extract::{Command, Constructor, Operation, snapshot};
use crate::platform::seed;
use crate::platform::writer;

static EXECUTION: Mutex<()> = Mutex::new(());

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The app's own command constructor, recorded once at install.
static ORIGINAL_CTOR: OnceLock<Constructor> = OnceLock::new();
/// The app's own command method, recorded once at install.
static ORIGINAL_EXEC: OnceLock<Command> = OnceLock::new();
/// The app's first-free-pad finder, temporarily redirected for a seeded Extract.
static ORIGINAL_FREE_PAD: OnceLock<unsafe extern "C" fn(usize) -> u64> = OnceLock::new();

/// Record the displaced command hooks, at install time.
pub(crate) fn record(constructor: Option<Constructor>, execute: Option<Command>) {
    if let Some(constructor) = constructor {
        let _ = ORIGINAL_CTOR.set(constructor);
    }
    if let Some(execute) = execute {
        let _ = ORIGINAL_EXEC.set(execute);
    }
}

/// Record the displaced first-free-pad finder, at install time.
pub(crate) fn record_free_pad(free_pad: Option<unsafe extern "C" fn(usize) -> u64>) {
    if let Some(free_pad) = free_pad {
        let _ = ORIGINAL_FREE_PAD.set(free_pad);
    }
}

/// The native first-free-pad finder. A seeded Generated Extract temporarily
/// occupies its requested output pad with the silent source; route the native
/// handler to that same pad so it does not leave a second source copy behind.
///
/// # Safety
///
/// The app calls this with its own live program.
pub(crate) unsafe extern "C" fn free_pad_entry(program: usize) -> u64 {
    if let Some(destination) = seed::first_free_override(program)
        && let Ok(index) = u32::try_from(destination)
    {
        #[cfg(feature = "fw-1-4")]
        return u64::from(index) | (1_u64 << 32);
        #[cfg(feature = "fw-1-3")]
        return u64::from(index);
    }
    match ORIGINAL_FREE_PAD.get().copied() {
        // SAFETY: the app supplied its live program object.
        Some(find) => unsafe { find(program) },
        None => 0,
    }
}

/// The slice command's constructor: rename it and remember the command.
///
/// # Safety
///
/// The app calls this with its own arguments.
pub(crate) unsafe extern "C" fn ctor_entry(
    command: usize,
    name: usize,
    destination: usize,
    settings: usize,
    pad_state: usize,
    project: usize,
    extra1: usize,
    extra2: usize,
    extra3: usize,
) {
    let operation = snapshot();
    let mut chosen = name;
    if let Some(operation) = operation
        && pad_state == operation.source
    {
        chosen = operation.arm.name;
        lock(&operation.commands).push(command);
    }
    if let Some(forward) = ORIGINAL_CTOR.get().copied() {
        // SAFETY: the app's own call.
        unsafe {
            forward(
                command,
                chosen,
                i32::try_from(destination).unwrap_or(0),
                settings,
                pad_state,
                project,
                extra1,
                extra2,
                extra3,
            );
        }
    }
}

/// The slice command's execute: run it with the armed buffer, if any.
///
/// # Safety
///
/// The app calls this with its own command.
#[must_use]
pub(crate) unsafe extern "C" fn exec_entry(command: usize) -> i32 {
    let operation = snapshot().filter(|operation| lock(&operation.commands).contains(&command));
    let execute = ORIGINAL_EXEC.get().copied();
    let Some(operation) = operation else {
        return forward_execute(command, execute);
    };
    if operation.executing.swap(true, Ordering::AcqRel) {
        // The first invocation owns completion; a nested invocation must not
        // release resources while that invocation is still live.
        return forward_execute(command, execute);
    }
    let Ok(_guard) = EXECUTION.try_lock() else {
        // A different operation owns the writer. Forward this command unchanged,
        // and report completion only after its native execution returns.
        let status = forward_execute(command, execute);
        operation.complete();
        return status;
    };
    // SAFETY: command and method belong to this native hook invocation.
    let status = unsafe { run_command(command, &operation, execute) };
    operation.complete();
    status
}

/// Forward one command to the app's own execute method unchanged.
fn forward_execute(command: usize, execute: Option<unsafe extern "C" fn(usize) -> i32>) -> i32 {
    match execute {
        // SAFETY: the caller supplies the app's own command and method.
        Some(execute) => unsafe { execute(command) },
        None => -1,
    }
}

/// Run one armed command, patching its range for the duration of the call.
///
/// # Safety
///
/// `command` must be the app's command and `execute` its displaced method.
unsafe fn run_command(
    command: usize,
    operation: &Operation,
    execute: Option<unsafe extern "C" fn(usize) -> i32>,
) -> i32 {
    let arm = &operation.arm;
    // Arm one operation-scoped plan.  Re-arming replaces the slot atomically, so
    // a stale plan cannot leak into this command.
    let arm_id = if let Some(audio) = &arm.buffer {
        writer::arm_owned(
            Arc::clone(audio),
            (arm.end - arm.start) as usize,
            arm.channels as usize,
        )
    } else {
        writer::clear();
        None
    };
    // The constructor stores the settings object by pointer; the execute method
    // is what copies its range into the slice command.
    let Some(settings) = command::read_u64(command + command::SETTINGS)
        .and_then(|value| usize::try_from(value).ok())
        .filter(|value| *value != 0)
    else {
        if let Some(id) = arm_id {
            writer::clear_if(id);
        }
        return -1;
    };
    let mut patches = vec![
        (settings + command::RANGE_START, u64::from(arm.start)),
        (settings + command::RANGE_END, u64::from(arm.end)),
    ];
    if arm.destination >= 0 {
        patches.push((
            command + command::DESTINATION,
            u64::try_from(arm.destination).unwrap_or(0),
        ));
    }
    let status = command::with_range(&patches, || match execute {
        // SAFETY: the app's own method.
        Some(execute) => unsafe { execute(command) },
        None => -1,
    });
    let Some(status) = status else {
        if let Some(id) = arm_id {
            writer::clear_if(id);
        }
        return -1;
    };
    // The native writer consumes each descriptor synchronously on this thread.
    // Once execute returns, sleeping here cannot advance its substitution plan.
    let wrote = match arm_id {
        None => arm.buffer.is_none(),
        Some(id) => writer::finish(id),
    };
    operation.wrote.store(wrote, Ordering::Release);
    status
}

