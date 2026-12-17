import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { Script } from 'node:vm'
import test from 'node:test'
import ts from 'typescript'
import { launcherScript } from './launcher-source.mjs'

// Evaluate the real scale.ts handlers without booting Tauri (same pattern as
// rollback.test.mjs). Storage, the window and the webview are replaced by mocks
// so the Interface-size session fallback can be proven on the CPU alone. Every
// declaration except the imports and the export list is evaluated, so the test
// tracks the module as it evolves instead of pinning an exact statement count.
const source = readFileSync(new URL('../src/scale.ts', import.meta.url), 'utf8')
const file = ts.createSourceFile('scale.ts', source, ts.ScriptTarget.Latest, true)
const parts = file.statements.filter(node => !ts.isImportDeclaration(node) && !ts.isExportDeclaration(node))
const defined = parts.filter(node => ts.isFunctionDeclaration(node)).map(node => node.name?.text)
for (const name of ['readUiScale', 'writeUiScale', 'autoUiZoom', 'applyUiScale']) {
  assert.ok(defined.includes(name), `scale.ts must define ${name}`)
}
const script = new Script(launcherScript(parts.map(node => node.getText()).join('\n')), { filename: 'launcher:scale' })

// A window of 1040x700 at factor 1 makes the Auto zoom compute to exactly 1,
// matching the focused reproduction in the report.
function scaleHarness(storage, size = { width: 1040, height: 700 }, factor = 1) {
  const zooms = []
  const state = {
    localStorage: storage,
    getCurrentWindow: () => ({ innerSize: async () => size, scaleFactor: async () => factor }),
    getCurrentWebview: () => ({ setZoom: async zoom => { zooms.push(zoom) } }),
    document: { documentElement: { style: {} } },
  }
  script.runInNewContext(state)
  return { state, zooms }
}

// The three storage shapes from the report: fully blocked, read-only with a
// stale value, and working.
function blockedStorage() {
  return {
    getItem() { throw new Error('storage unavailable') },
    setItem() { throw new Error('storage unavailable') },
  }
}
function readOnlyStorage(value) {
  return { getItem: () => value, setItem() { throw new Error('storage unavailable') } }
}
function workingStorage(initial) {
  const map = new Map()
  if (initial !== undefined) map.set('vodka.uiScale', initial)
  return {
    map,
    getItem: key => (map.has(key) ? map.get(key) : null),
    setItem: (key, value) => { map.set(key, value) },
  }
}

test('a chosen Interface size survives a blocked write for the rest of the session', async () => {
  // Both storage operations throw: the reporter got 'auto' and zoom 1 before the fix.
  const { state, zooms } = scaleHarness(blockedStorage())
  state.writeUiScale('1.3')
  assert.equal(state.readUiScale(), '1.3', 'the session choice must win over a failed read')
  await state.applyUiScale()
  assert.deepEqual(zooms, [1.3], 'the webview must receive the chosen 130% zoom')
})

test('a newer session choice overrides a stale persisted size when only writes fail', async () => {
  // Reads return '0.9' and writes throw: the reporter got '0.9' and zoom 0.9 before the fix.
  const { state, zooms } = scaleHarness(readOnlyStorage('0.9'))
  assert.equal(state.readUiScale(), '0.9', 'before any choice the stale persisted size is read')
  state.writeUiScale('1.3')
  assert.equal(state.readUiScale(), '1.3', 'the latest choice wins within the session')
  await state.applyUiScale()
  assert.deepEqual(zooms, [1.3], 'the stale persisted 90% must not override the new choice')
})

test('working storage still persists the choice and a fresh launch reads it back', async () => {
  const storage = workingStorage()
  const { state, zooms } = scaleHarness(storage)
  state.writeUiScale('1.3')
  assert.equal(storage.map.get('vodka.uiScale'), '1.3', 'the choice is still persisted when storage works')
  assert.equal(state.readUiScale(), '1.3')
  await state.applyUiScale()
  assert.deepEqual(zooms, [1.3])

  // A fresh module (new session) reads the persisted value back from storage.
  const fresh = scaleHarness(workingStorage('1.3'))
  assert.equal(fresh.state.readUiScale(), '1.3', 'a fresh launch honours the persisted size')
  await fresh.state.applyUiScale()
  assert.deepEqual(fresh.zooms, [1.3])
})

test('Auto remains the default and the latest choice wins across repeated writes', async () => {
  const { state, zooms } = scaleHarness(blockedStorage())
  assert.equal(state.readUiScale(), 'auto', 'with no choice and no storage the default is Auto')
  await state.applyUiScale()
  assert.deepEqual(zooms, [1], 'Auto computes to zoom 1 on a 1040x700 window at factor 1')

  state.writeUiScale('0.9')
  state.writeUiScale('1.15')
  assert.equal(state.readUiScale(), '1.15', 'the most recent choice wins')
  await state.applyUiScale()
  assert.deepEqual(zooms, [1, 1.15], 'each applied change reaches the webview once')
})
