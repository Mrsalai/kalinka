# VIctory scheduling attribution

The experimental profile adapts scheduling ideas from [VIctory Bogdy v2.4.0](https://github.com/ByBogdy/victory-bogdy/tree/d38b4ba279039958d5be1d8ea7be567e1441edbe) by ByBogdy and contributors, distributed under [GPL-3.0](../LICENSE). VIctory Bogdy derives from VODKA by skuza and contributors and the LarpCity compatibility layer. See the [complete upstream notices](https://github.com/ByBogdy/victory-bogdy/blob/d38b4ba279039958d5be1d8ea7be567e1441edbe/NOTICE.md) for its project history and credits.

- The table writer in `crates/larp-gpu/src/list/thin.rs` uses VODKA's existing priority restoration guard.
- The storage workers in `crates/larp-hle/src/modules/dstorage.rs` can yield once after completion. The first reader and urgent work are exempt.
- The startup option in `crates/larp-gpu/src/pipeline/make.rs` uses VODKA's pipeline history and honors the lazy compilation setting.

The implementation and launcher integration were adapted for VODKA on 2026-12-16. The project is distributed without warranty under the terms of the linked license.
