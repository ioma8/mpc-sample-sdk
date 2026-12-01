//! The paint vtable hooks and their readiness flags.
//!
//! A paint hook is a data pointer in the screen's vtable, not a code prologue.
//! One installer performs the mapped/anchor/repeat checks for both screens.

use core::sync::atomic::{AtomicBool, Ordering};

use crate::draw::{self, Graphics};
use crate::event::PaintEvent;
use crate::image;
use crate::platform::page;
use crate::runtime::with_mod;

/// Whether the Sample page paint hook is installed.
static PAINT_READY: AtomicBool = AtomicBool::new(false);
/// Whether the Save Project screen paint hook is installed.
static SAVE_PAINT_READY: AtomicBool = AtomicBool::new(false);

/// Publish both readiness flags after installation.
pub(super) fn set_ready(paint: bool, save: bool) {
    PAINT_READY.store(paint, Ordering::Release);
    SAVE_PAINT_READY.store(save, Ordering::Release);
}

/// Whether the Sample page paint hook is installed.
///
/// `on_paint` events for the Sample page only arrive when this is true. A mod
/// that depends on them can report the difference instead of looking inert.
#[must_use]
pub fn paint_ready() -> bool {
    PAINT_READY.load(Ordering::Acquire)
}

/// Whether the Save Project screen paint hook is installed.
#[must_use]
pub fn save_paint_ready() -> bool {
    SAVE_PAINT_READY.load(Ordering::Acquire)
}

/// The app's paint, displaced by the SDK.
static mut ORIGINAL_PAINT: Option<unsafe extern "C" fn(usize, usize)> = None;
static mut ORIGINAL_PROJECT_SAVE_PAINT: Option<unsafe extern "C" fn(usize, usize)> = None;

/// The page's paint: let the app draw, then the mod.
///
/// # Safety
///
/// The app calls this with its own component and graphics.
unsafe extern "C" fn page_paint(component: usize, graphics: usize) {
    // SAFETY: the original is the app's own paint.
    unsafe {
        if let Some(original) = *core::ptr::addr_of!(ORIGINAL_PAINT) {
            original(component, graphics);
        }
    }
    draw::set_painted(component);
    let sample_page = page::is_sample_page(component);
    if sample_page {
        page::set_screen(component);
    }
    // SAFETY: the app is painting this live component on the UI thread.
    let chop_mode = sample_page && unsafe { page::chop_mode(component) };
    let event = PaintEvent {
        component,
        graphics,
        sample_page,
        chop_mode,
    };
    let mut handle = Graphics::new(graphics);
    with_mod(|module| module.on_paint(&mut handle, event));
}

/// The slot of `paint` in the screen vtables.
const PAINT_SLOT: usize = crate::firmware::layout::VTABLE_SLOT_PAINT;

/// One vtable method the SDK replaces.
#[derive(Clone, Copy)]
struct VtablePatch {
    /// Offset of the vtable in the firmware image.
    vtable: usize,
    /// Offset of the method the slot must currently hold.
    anchor: usize,
    /// Slot index inside the vtable.
    slot: usize,
}

/// Replace one vtable method, returning the displaced method.
///
/// Fails closed unless the vtable is mapped, the slot holds the fingerprinted
/// method, and the slot does not already hold `handler`.
///
/// # Safety
///
/// `base` must be the verified image and `handler` must have the method's ABI.
unsafe fn install_vtable(base: usize, patch: VtablePatch, handler: usize) -> Option<usize> {
    let address = base.checked_add(patch.vtable)?;
    // SAFETY: the pointer is only compared, never dereferenced.
    if unsafe { !image::mapped(address as *const u8) } {
        return None;
    }
    // SAFETY: the vtable is mapped and belongs to the app image.
    let slot = unsafe { (address as *mut usize).add(patch.slot) };
    // SAFETY: see above.
    let original = unsafe { *slot };
    // A wrong vtable/anchor must not turn this into a pointer write into
    // arbitrary mapped memory; a repeated install must not re-save our handler.
    if original != base.checked_add(patch.anchor)? || original == handler {
        return None;
    }
    let page = address & !0xfff;
    // SAFETY: the vtable page is inside the app's image.
    if unsafe {
        libc::mprotect(
            page as *mut libc::c_void,
            0x1000,
            libc::PROT_READ | libc::PROT_WRITE,
        )
    } != 0
    {
        return None;
    }
    // SAFETY: the page is writable, the slot holds the anchored method, and the
    // page is restored to read-only below.
    unsafe {
        *slot = handler;
        libc::mprotect(page as *mut libc::c_void, 0x1000, libc::PROT_READ);
    }
    Some(original)
}

/// Install the page paint over the app's vtable slot.
pub(super) fn install_paint(base: usize) -> bool {
    // SAFETY: `base` is the verified image and `page_paint` matches the ABI.
    let Some(original) = (unsafe {
        install_vtable(
            base,
            VtablePatch {
                vtable: crate::firmware::SAMPLE_PAGE_VTABLE.offset,
                anchor: crate::firmware::PAINT.offset,
                slot: PAINT_SLOT,
            },
            page_paint as *const () as usize,
        )
    }) else {
        return false;
    };
    // SAFETY: `original` is the app's own paint, displaced above.
    unsafe {
        ORIGINAL_PAINT =
            core::mem::transmute::<usize, Option<unsafe extern "C" fn(usize, usize)>>(original);
    }
    true
}

/// The native Save Project screen's paint, displaced by the SDK.
unsafe extern "C" fn project_save_paint(component: usize, graphics: usize) {
    // SAFETY: the original is the app's own paint.
    unsafe {
        if let Some(original) = *core::ptr::addr_of!(ORIGINAL_PROJECT_SAVE_PAINT) {
            original(component, graphics);
        }
    }
    draw::set_painted(component);
    let event = PaintEvent {
        component,
        graphics,
        sample_page: false,
        chop_mode: false,
    };
    let mut handle = Graphics::new(graphics);
    with_mod(|module| module.on_paint(&mut handle, event));
}

/// Install a post-paint callback on the native Save Project name screen.
pub(super) fn install_project_save_paint(base: usize) -> bool {
    // SAFETY: `base` is the verified image and `project_save_paint` matches the
    // paint ABI.
    let Some(original) = (unsafe {
        install_vtable(
            base,
            VtablePatch {
                vtable: crate::firmware::PROJECT_SAVE_SCREEN_VTABLE.offset,
                anchor: crate::firmware::PAINT.offset,
                slot: PAINT_SLOT,
            },
            project_save_paint as *const () as usize,
        )
    }) else {
        return false;
    };
    // SAFETY: `original` is the app's own paint, displaced above.
    unsafe {
        ORIGINAL_PROJECT_SAVE_PAINT = Some(core::mem::transmute::<
            usize,
            unsafe extern "C" fn(usize, usize),
        >(original));
    }
    true
}
