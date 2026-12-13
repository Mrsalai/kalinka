use super::{Feed, code_rules_for, feed_code};

#[test]
fn water_resolve_uses_the_same_rules_for_emission_and_cache() {
    assert!(!super::water_resolve_for(&[]));
    assert!(!super::water_resolve_for(&[0x42; 256]));
    let enabled = std::env::var("LARP_WATER_RESOLVE").as_deref() == Ok("1");
    for (len, hash, count) in [
        (78528, 0x50dd_1599_dd20_8467, if enabled { 2 } else { 0 }),
        (78528, 0x50dd_1599_dd20_8466, 0),
        (78524, 0x50dd_1599_dd20_8467, 0),
    ] {
        let mut f = Feed(blake3::Hasher::new());
        assert_eq!(code_rules_for(len, hash).count(), count);
        assert_eq!(feed_code(&mut f, len, hash), count != 0);
        assert_eq!(f.0.finalize() == blake3::hash(&[]), count == 0);
    }
}
