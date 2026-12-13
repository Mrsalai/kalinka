import assert from 'node:assert/strict'
import test from 'node:test'
import {
  applyThemeToDocument, buildThemeForPreset, detectActivePreset, getPreset, hasCustomTokenOverrides,
  PALETTE_PRESETS, resolveEffectiveTokens, THEME_TOKENS,
} from '../src/palette.ts'

function luminance(hex) {
  const [r, g, b] = hex.slice(1).match(/../g).map(pair => {
    const x = parseInt(pair, 16) / 255
    return x <= 0.04045 ? x / 12.92 : ((x + 0.055) / 1.055) ** 2.4
  })
  return 0.2126 * r + 0.7152 * g + 0.0722 * b
}

test('presets remain readable on launcher surfaces and primary buttons', () => {
  assert.equal(new Set(PALETTE_PRESETS.map(p => p.id)).size, 14)
  for (const { id, tokens } of PALETTE_PRESETS) {
    const check = (text, bg) => {
      const [dark, light] = [tokens[text], tokens[bg]].map(luminance).sort((a, b) => a - b)
      assert.ok((light + 0.05) / (dark + 0.05) >= 4.5, id + ' ' + text + ' on ' + bg)
    }
    for (const bg of ['bg', 'bg-elevated', 'surface']) {
      for (const text of ['fg', 'fg-muted', 'fg-subtle', 'accent', 'ok', 'warn', 'danger']) check(text, bg)
    }
    check('accent-fg', 'accent')
  }
})

test('switching themes resets every token, scheme and custom accent', () => {
  const applied = {}
  const root = { dataset: {}, style: { setProperty: (key, value) => { applied[key.slice(2)] = value } } }
  globalThis.document = { documentElement: root }
  for (const { id, tokens, scheme } of PALETTE_PRESETS) {
    const theme = buildThemeForPreset(id)
    assert.equal(detectActivePreset(theme), id)
    assert.ok(!hasCustomTokenOverrides(theme))
    applyThemeToDocument(theme)
    assert.equal(root.style.colorScheme, scheme)
    assert.equal(root.dataset.theme, id)
    assert.deepEqual(applied, tokens)
    assert.equal(Object.keys(tokens).length, THEME_TOKENS.length)
    theme.colors.accent = '#123456'
    assert.ok(hasCustomTokenOverrides(theme))
    assert.equal(resolveEffectiveTokens(theme).accent, '#123456')
    applyThemeToDocument(theme)
  }
})

test('older Ink configurations remain recognizable', () => {
  const legacy = { preset: 'obsidian', colors: { ...getPreset('ink').tokens } }
  assert.equal(detectActivePreset(legacy), 'ink')
  assert.ok(!hasCustomTokenOverrides(legacy))
})
