import test from 'node:test'
import assert from 'node:assert/strict'
import { displayChoices } from '../src/display-options.ts'

const tv = { name: 'TV', position: { x: -3840, y: 0 }, size: { width: 3840, height: 2160 } }
const panel = { ...tv, name: null, position: { x: 0, y: 0 } }
test('negative origins, unnamed screens and equal sizes remain distinct', () => {
  const rows = displayChoices([tv, panel], '', 'missing')
  assert.deepEqual(rows.map(([key]) => key), ['', 'rect:-3840,0,3840,2160', 'rect:0,0,3840,2160'])
  assert.match(rows[1][1], /TV/)
})
test('missing or cloned output keeps the saved preference with a visible fallback', () => {
  const saved = 'rect:-3840,0,3840,2160'
  for (const monitors of [[], [tv, tv]]) {
    assert.deepEqual(displayChoices(monitors, saved, 'missing'), [['', 'Default'], [saved, 'missing']])
  }
})

import { graphicsTabFields, launchFields } from '../src/controls.ts'
test('target display is a single launcher selector next to window mode', () => {
  const rows = launchFields.filter(field => field.key === 'targetDisplay')
  assert.equal(rows.length, 1)
  assert.equal(rows[0].control, 'select')
  assert.deepEqual(rows[0].choices, [['', 'Default']])
  assert.equal(graphicsTabFields[graphicsTabFields.indexOf('display_mode') - 1], 'targetDisplay')
})
test('a connected selection survives reordering and ignores invalid displays', () => {
  const key = 'rect:-3840,0,3840,2160'
  const invalid = { ...tv, size: { width: 0, height: 0 } }
  const rows = displayChoices([panel, tv, invalid], key, 'missing')
  assert.equal(rows.length, 3)
  assert.equal(rows[2][0], key)
  assert.match(rows[2][1], /TV/)
})

test('match Windows device names independently of monitor order and retain saved keys', () => {
  const external = { ...tv, name: String.raw`\\.\display9` }
  const builtIn = { ...panel, name: String.raw`\\.\DISPLAY1` }
  const labels = { [external.name.toUpperCase()]: 'HISENSE', [builtIn.name]: null }
  const rows = displayChoices([builtIn, external], '', 'missing', labels, 'Écran interne')
  assert.deepEqual(rows[1], ['rect:0,0,3840,2160', '1 · Écran interne · 3840 × 2160'])
  assert.deepEqual(rows[2], ['rect:-3840,0,3840,2160', '2 · HISENSE · 3840 × 2160'])
})
test('missing and blank friendly names retain the native name', () => {
  for (const labels of [{}, { TV: '  ' }]) {
    assert.equal(displayChoices([tv], '', 'missing', labels)[1][1], '1 · TV · 3840 × 2160')
  }
})
