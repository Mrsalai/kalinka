//! More room in the title's record pool (Series 1.0.2.1).
//!
//! The title keeps a 48-byte record for each set of resources a draw names (`gpupool_record48_rebuild_q`), in a
//! pool of 20,000 made once at start. When all are in use, its allocator (title+0x4f3fad0) looks once more under a
//! lock, returns null and writes the record there: an access violation writing 0x10 at title+0x4f3fc13, on every
//! thread that wants a record at that moment (skuza-oss/vodka #3166, #3594).
//!
//! The pool lies behind the frame heaps in a memory region the title reserves and commits whole, and the rest of
//! that region stays unused. Right after the title lays the region out, the pool's size is raised into that rest.
//! The title makes the pool, its free list and the cards' view of it from this size. No memory is added. Twice the
//! title's records is the most: those given back in a frame go into a list of 40,000 places that nothing checks.

use larp_game::hooks::RecordRoom;
use std::sync::OnceLock;

/// Records the pool is made for: twice the title's, and the most ([`RecordRoom::most`]).
const RECORDS: usize = 40_000;

struct Room {
    base: usize,
    room: RecordRoom,
    records: usize,
}

static ROOM: OnceLock<Room> = OnceLock::new();

/// `LARP_RECORD_POOL`: how many records to make room for; 0 leaves the title's.
fn asked(value: Option<&str>) -> Option<usize> {
    let Some(text) = value.map(str::trim).filter(|text| !text.is_empty()) else {
        return Some(RECORDS);
    };
    match text.parse() {
        Ok(0) => None,
        Ok(records) => Some(records),
        Err(_) => {
            tracing::warn!("record pool: LARP_RECORD_POOL={text} is not a number; using {RECORDS}");
            Some(RECORDS)
        }
    }
}

/// The pool's size in bytes for `records`, from its extent as the title laid it out (address, bytes) and the region
/// it lies in (address, bytes): as much of the region's rest as that takes, and none where the extent is not what
/// the title's code makes of it. Never under what the title gave it.
fn bytes(room: &RecordRoom, records: usize, pool: (usize, usize), region: (usize, usize)) -> Option<usize> {
    let end = region.0.checked_add(region.1)?;
    if pool.0 < region.0 || pool.1 == 0 || !pool.1.is_multiple_of(room.record) || pool.0.checked_add(pool.1)? > end {
        return None;
    }
    let wanted = (records.min(room.most) * room.record).min(end - pool.0);
    let wanted = wanted - wanted % room.record;
    (wanted > pool.1).then_some(wanted)
}

/// Right after the title's frame heaps are laid out.
fn laid_out(_: usize, _: usize) {
    let Some(Room { base, room, records }) = ROOM.get() else {
        return;
    };
    // SAFETY: globals of the image the table is for, on the thread that has just written them; the pool is made
    // from them later on this thread.
    unsafe {
        let long = |at: usize| ((base + at) as *const usize).read_volatile();
        let size = (base + room.bytes) as *mut u32;
        let was = size.read_volatile() as usize;
        match bytes(room, *records, (long(room.records), was), (long(room.region), long(room.region_size))) {
            Some(now) => {
                size.write_volatile(now as u32);
                tracing::info!("record pool: room for {} records, the title's {}", now / room.record, was / room.record);
            }
            None => tracing::info!("record pool: the title's {} records", was / room.record),
        }
    }
}

/// Raises the pool of the image at `base`, if it is a build there is a table for. Call before the title runs.
pub fn install(hash: &str, base: usize) {
    let Some(records) = asked(std::env::var("LARP_RECORD_POOL").ok().as_deref()) else {
        return;
    };
    let Some(room) = larp_game::hooks::hooks(hash).and_then(|h| h.record_room) else {
        return;
    };
    if ROOM.set(Room { base, room, records }).is_err() {
        return;
    }
    // SAFETY: the table names a call in this exact image, whose bytes are compared; the function it names returns;
    // no title code runs yet.
    if let Err(e) = unsafe { larp_loader::call_after(base + room.laid_out.rva, &room.laid_out.bytes, laid_out, 0) } {
        tracing::warn!("record pool: the title's size kept ({e})");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn room() -> RecordRoom {
        larp_game::hooks::hooks("b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93").unwrap().record_room.unwrap()
    }

    // As the title lays it out on the Series X profile.
    const REGION: (usize, usize) = (0x4EBD_0000, 49_283_072);
    const POOL: (usize, usize) = (0x50FD_0000, 20_000 * 48);

    #[test]
    fn the_pool_grows_into_the_rest_of_its_region_only() {
        let r = room();
        assert_eq!(bytes(&r, RECORDS, POOL, REGION), Some(40_000 * 48));
        assert_eq!(bytes(&r, 25_000, POOL, REGION), Some(25_000 * 48));
        // Not past what the title's code is safe with, nor the region.
        for records in [40_001, 60_000, usize::MAX] {
            assert_eq!(bytes(&r, records, POOL, REGION), Some(40_000 * 48));
        }
        assert_eq!(bytes(&r, RECORDS, POOL, (REGION.0, POOL.0 - REGION.0 + 30_000 * 48 + 7)), Some(30_000 * 48));
        // Never smaller, and nothing to do without room.
        assert_eq!(bytes(&r, 20_000, POOL, REGION), None);
        assert_eq!(bytes(&r, 5_000, POOL, REGION), None);
        assert_eq!(bytes(&r, RECORDS, POOL, (REGION.0, POOL.0 - REGION.0 + POOL.1)), None);
    }

    #[test]
    fn an_extent_the_title_would_not_make_is_left_alone() {
        let r = room();
        for pool in [(0, 0), (POOL.0, 0), (POOL.0, 100), (REGION.0 - 48, POOL.1), (REGION.0 + REGION.1, 48), (usize::MAX - 8, 48)] {
            assert_eq!(bytes(&r, RECORDS, pool, REGION), None, "{pool:x?}");
        }
        assert_eq!(bytes(&r, RECORDS, POOL, (0, 0)), None);
        assert_eq!(bytes(&r, RECORDS, POOL, (usize::MAX - 5, 10)), None);
    }

    #[test]
    fn the_switch_names_records_or_turns_it_off() {
        assert_eq!(asked(None), Some(RECORDS));
        assert_eq!(asked(Some(" ")), Some(RECORDS));
        assert_eq!(asked(Some("0")), None);
        assert_eq!(asked(Some(" 30000 ")), Some(30_000));
        assert_eq!(asked(Some("many")), Some(RECORDS));
    }
}
