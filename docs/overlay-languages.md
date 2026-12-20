# Overlay languages for VODKA 0.8.1

Open F10, choose Interface, then Language. Use the left and right arrows to change the language. A manual choice saved in the picture section of settings.ini takes priority. Following [CUWF's proposal](https://github.com/skuza-oss/vodka/pull/4336), Auto tries LARP_LANGUAGE, the launcher UI language (LARP_LAUNCHER_LANGUAGE), the system UI languages in order, then English. Unsupported values are skipped. Older launchers may omit the launcher hint. LARP_GAME_LANGUAGE remains independent.

## Community review

- [ThodProd](https://github.com/ikurta92-png/vodka/pull/1) contributed seven Russian catalog changes and identified the window mode status mismatch.
- [glestvargas-create](https://github.com/skuza-oss/vodka/pull/4420#issuecomment-7876612980) supplied a 499-string Brazilian Portuguese pack. Selected wording was adapted to the current catalog, including the inactive HDR10 message.
- [rainstorm](https://github.com/skuza-oss/vodka/pull/4420#issuecomment-7878968282) supplied a machine-assisted Korean review and suggested fixes. The review covered 110 keys. Three GPU text layout test strings remain unchanged. Native review is still welcome.

## Japanese and Arabic

The F10 language selector includes 日本語 and العربية. Matching strings reuse the launcher catalogs, including the Japanese work by [Jear-Bear (#2226)](https://github.com/skuza-oss/vodka/pull/2226). Both overlay translations still need native review.

Japanese requires a system font with Japanese coverage, such as Yu Gothic. Arabic requires a font with Arabic shaping support, such as Tahoma. The renderer uses unicode-bidi for visual ordering and rustybuzz for contextual forms. Arabic labels and values switch sides in the settings list. Check mixed lines containing DLSS, frame multipliers and percentages, as well as pointer targets after switching languages.

## Korean

[rainstorm](https://gist.github.com/rainstorm/ba9c38c457b9528e62899224d179f00d) contributed 226 Korean entries from [#1219](https://github.com/skuza-oss/vodka/pull/1219). The integration covers all English catalog keys, including navigation, controls and runtime feedback. Matching strings reuse the project's Korean launcher translations (Zerohoon00, [#281](https://github.com/skuza-oss/vodka/pull/281)). Korean requires system fonts such as Malgun Gothic or Noto Sans CJK. Native review is pending.

## Scope

The 0.8.1 port uses system font fallback and localization work from [CUWF (CCK_max) #4336](https://github.com/skuza-oss/vodka/pull/4336). Chinese coverage depends on installed fonts. The bitmap work described below belongs to 0.7.7.

The earlier HUD combined [Htaie (Astra) #4023](https://github.com/skuza-oss/vodka/pull/4023) and [silverspell03 (commit author Jospeh) #3980](https://github.com/skuza-oss/vodka/pull/3980). ikurta92-png integrated these features and extended Interface settings and translations for the new renderer.

This extension builds on [CUWF's #3875](https://github.com/skuza-oss/vodka/pull/3875) at 5cb3ec5. The base already provides language selection and shared column widths.

### Sources and licensing

[CUWF identified](https://github.com/skuza-oss/vodka/pull/3875#issuecomment-7841540605) https://git.larpcity.xyz/larpcity/larp.git at revision aa41b84cf318b7228f52b4afb987dc0d8dfa71b8 as the GPL-3.0-or-later source for i18n.rs, build.rs, placeholders.rs and the nine base catalogs (de, es, fr, it, pl, pt-BR, ru, tr, zh-TW). CUWF reported no separate translation terms. The English and Simplified Chinese catalogs were modified in #3875. This extension further edits all 11 catalogs.

Chinese labels and glyph rendering draw on [VGLALALA's #1641](https://github.com/skuza-oss/vodka/pull/1641) and [vodka-rdna #77](https://github.com/VGLALALA/vodka-rdna/pull/77).

**[ikurta92-png](https://github.com/ikurta92-png)** contributed the [Russian overlay and runtime feedback](https://github.com/skuza-oss/vodka/pull/3568) at 52b7ecd. In the [11-language extension](https://github.com/CUWF/vodka/pull/1), ikurta92-png connected F9 metrics, compilation progress, performance alerts and F10 status messages (including frame generation) to the language selector. This work also covers Cyrillic and accented Latin pixel glyphs, integration of the Chinese bitmap subset and tests for catalog text fitting the overlay. OpenAI Codex assisted with implementation.

CUWF [adapted the shared column-width calculation and boundary tests](https://github.com/skuza-oss/vodka/pull/3875#issuecomment-7841540605) from [ikurta92-png's original fix](https://github.com/ikurta92-png/vodka/commit/3237b53) in 5cb3ec5.

The 14 catalogs serve F10, startup progress, common F9 metrics and alert text. Russian retains additional runtime feedback. Driver replies and some diagnostic text can still appear in English. The launcher, game dialogue, subtitles and external mods have separate language settings. Native speaker review is welcome.

## Review checklist

- Run cargo test --locked -p larp-core --lib i18n and cargo test --locked -p larp-hle --lib settings.
- Switch between English, Russian, Simplified Chinese and Traditional Chinese. Check the first and last item of each F10 tab, F9 in both modes, compilation progress and frame generation feedback.
- Verify bracket spacing, long descriptions and right-aligned metrics at small resolutions. Check the saved choice after a restart and confirm that gameplay language is unchanged.
- Verify catalog provenance with the contributors before redistribution. Keep keys, placeholders and internal setting values stable across locales.
