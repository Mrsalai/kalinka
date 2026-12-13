use super::{CODE, Feed, LDS_BYTES, candidate_key, code_key, code_rules_for, feed_code, replace_code};

#[test]
fn candidate_filter_covers_both_tables_and_rejects_unlisted_lengths() {
    let lengths = CODE.iter().map(|r| r.len).chain(LDS_BYTES.iter().map(|r| r.0));
    for len in lengths {
        let mut bytes = vec![0x42; len];
        assert_eq!(candidate_key(&bytes), Some(code_key(&bytes)));
        replace_code(&mut bytes);
        assert!(bytes.iter().all(|&b| b == 0x42));
    }
    let len = CODE.iter().map(|r| r.len).chain(LDS_BYTES.iter().map(|r| r.0)).max().unwrap();
    for size in [0, len + 4] {
        assert_eq!(candidate_key(&vec![0; size]), None);
    }
}

#[test]
fn per_program_switches_select_the_same_instructions_for_emission_and_cache() {
    assert!(!super::water_resolve_for(&[]));
    assert!(!super::water_resolve_for(&[0x42; 256]));
    let fog = std::env::var("LARP_FOG_TILE_BOUNDS").unwrap_or_default();
    let fog = !matches!(fog.trim().to_ascii_lowercase().as_str(), "0" | "off" | "no" | "false");
    let water = std::env::var("LARP_WATER_RESOLVE").as_deref() == Ok("1");
    for (len, hash, count) in [
        (2240, 0x344d_95a2_00f6_26b7, if fog { 4 } else { 0 }),
        (78528, 0x50dd_1599_dd20_8467, if water { 2 } else { 0 }),
        (2240, 0x344d_95a2_00f6_26b6, 0),
        (78524, 0x50dd_1599_dd20_8467, 0),
    ] {
        let mut f = Feed(blake3::Hasher::new());
        assert_eq!(code_rules_for(len, hash).count(), count);
        assert_eq!(feed_code(&mut f, len, hash), count != 0);
        assert_eq!(f.0.finalize() == blake3::hash(&[]), count == 0);
    }
}
