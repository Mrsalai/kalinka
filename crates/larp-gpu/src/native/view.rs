//! The engine's views: what its objects say of them, and the host slot each
//! keeps from its making to its end.
//!
//! # The view object
//!
//! 0x20 bytes, inside the resource's own object or made apart:
//!
//! | At | What | Shown by |
//! |---|---|---|
//! | +0x08 | The resource's object | `0034C094`, `04EC54AC`, `00CC2994` |
//! | +0x10 | Its kind: the dimension in the high bits, the resource's below (0x14: a buffer) | `0034C0A3`, `04EC54B0`. Counted up as references in targets (`057C1139`) |
//! | +0x12 | The range of levels and slices it shows, packed, all ones for everything | `054DBDA0`, `014A6830`; in targets +0x12 and +0x13 are flags and format (`00CC28F9`, `00CC2903`), the range is at +0x18 (`00CC28E1`) |
//! | +0x18 | The descriptor's slot, of shader views | `0501F563`, `04EC5C62`, `01647529` |
//! | +0x20 | The descriptor's slot, of targets and depth | `00CC2981`, `014A6961` |
//!
//! `04EC5570` and `04EC5540` only set the object's methods. `04EC5390` places a
//! buffer from a file with its view (`04EC5BB0`, which makes a typed, structured
//! or raw view by the buffer's kind at +0x10).
//!
//! # The makers
//!
//! | Function | Makes | Arguments |
//! |---|---|---|
//! | `00164EE0` | Shader view (device +0x90) | resource, description (40 bytes), slot |
//! | `016475F0` | Unordered view (device +0x98, no counter) | resource, description, slot |
//! | `00CC2960` | Target (device +0xA0) | view object, range: +0 level, +4 first slice, +8 slices, +0xC format or 0 |
//! | `014A6940` | Depth (device +0xA8) | view object, range: as above, +0x10 depth is only read, +0x11 stencil is |
//! | `04ECC800` | Shader view at an address (device +0x230) | resource description, view description, slot. Textures without a resource object, and streamed ones through their handle |
//! | `00A71DE0` | Unordered view at an address (device +0x238), of a pass's constants, into the context's own table. Made anew for each use: it keeps no slot, and wants an address |
//!
//! After each, `04ECC830` writes the descriptor's cache lines back. A PC has
//! nothing to do there.
//!
//! # The fixed slot
//!
//! The engine takes a shader view's slot from one pool (`055AC240`) for its
//! whole life, and that pool lies in the heap shaders see. VODKA mirrors that
//! heap slot for slot. So the slot a view object was given is its host slot:
//! nothing has to be allocated, only known to be made and to show the right
//! texture ([`slot`]). It ends when the engine gives the slot back: the record's
//! first word is cleared then, and the pool gets the slot only when no list in
//! flight can name it (`crate::slotfree`).
//!
//! A table's entry is a copy of the record, without the slot it came from.
//! That is why a bind today goes by a second host view, kept by the record
//! (`crate::descriptor::stage`). Who has the engine's view object does not need
//! it.
//!
//! The engine writes some slots again in place, where a texture's levels change
//! (`04ECC510`). The slot then shows the new levels to lists that name it, as it
//! does on the console.

/// Where a view object keeps its descriptor's slot.
pub const SLOT: usize = 0x18;
/// The same in a target's or a depth view's object.
pub const TARGET_SLOT: usize = 0x20;
