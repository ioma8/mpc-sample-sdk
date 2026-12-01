//! Typing into a live native text editor.
//!
//! The Save Project dialog owns a `juce::TextEditor`; dictation replaces its
//! contents by driving the same key handler the user would.  The layout and the
//! safety contract live here so the hook sites stay event dispatch.

use crate::image;

/// Address of the loaded app's native multi-line text editor vtable.
#[must_use]
pub fn text_editor_vtable() -> usize {
    match image::base() {
        0 => 0,
        base => base + crate::firmware::TEXT_EDITOR_VTABLE.offset,
    }
}

/// Replace text in a live MPC `ui::TextEditor` using its native key handler.
///
/// # Safety
/// `editor` must be the supported firmware's live `ui::TextEditor` and this
/// must run on the UI thread that owns it.
pub unsafe fn replace_native_text_editor(editor: usize, text: &core::ffi::CStr) -> bool {
    const KEY_PRESSED_SLOT: usize = crate::firmware::layout::VTABLE_SLOT_KEY_PRESSED;
    type KeyPressed = unsafe extern "C" fn(usize, *const NativeKeyPress) -> bool;

    if !text.to_bytes().is_ascii()
        || image::read_pointer(editor)
            != Some(image::base() + crate::firmware::TEXT_EDITOR_VTABLE.offset)
    {
        return false;
    }
    let Some(vtable) = image::read_pointer(editor) else {
        return false;
    };
    let Some(address) = vtable
        .checked_add(KEY_PRESSED_SLOT * size_of::<usize>())
        .and_then(image::read_pointer)
    else {
        return false;
    };
    // The slot must be the function the tested build stores there; a moved
    // class layout would otherwise call an arbitrary pointer with this ABI.
    if address != image::base() + crate::firmware::TEXT_EDITOR_KEY.offset {
        return false;
    }
    // SAFETY: this slot is `TextEditor::keyPressed(const KeyPress&)` in the
    // supported firmware; the object vtable was checked above.
    let key_pressed: KeyPressed = unsafe { core::mem::transmute(address) };
    let select_all = NativeKeyPress {
        key_code: i32::from(b'a'),
        modifiers: 2, // JUCE ModifierKeys::ctrlModifier
        text_character: 0,
    };
    // SAFETY: the caller guarantees a live UI-thread-owned editor.
    if !unsafe { key_pressed(editor, &raw const select_all) } {
        return false;
    }
    for byte in text.to_bytes() {
        let key = NativeKeyPress {
            key_code: i32::from(*byte),
            modifiers: 0,
            text_character: u32::from(*byte),
        };
        // SAFETY: same live editor and UI thread; printable ASCII is valid.
        if !unsafe { key_pressed(editor, &raw const key) } {
            return false;
        }
    }
    true
}

#[repr(C)]
struct NativeKeyPress {
    key_code: i32,
    modifiers: u32,
    text_character: u32,
}

