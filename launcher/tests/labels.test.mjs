import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { createContext, Script } from 'node:vm'
import test from 'node:test'
import ts from 'typescript'
import { segmentedTitleControls, titleSwitchOff } from '../src/controls.ts'

// Evaluate the real handlers from main.ts without booting Tauri (same pattern as rollback.test.mjs).
const src = ts.createSourceFile('main.ts', readFileSync(new URL('../src/main.ts', import.meta.url), 'utf8'), ts.ScriptTarget.Latest)
const names = ['saveTitleSetting', 'formatChoiceLabel', 'settingValue', 'frameGenerationOptions']
const parts = src.statements.filter(node =>
  (ts.isFunctionDeclaration(node) && names.includes(node.name?.text)) ||
  (ts.isVariableStatement(node) && node.declarationList.declarations[0].name.getText(src) === 'TITLE_CASE'))
assert.equal(parts.length, names.length + 1)
const script = new Script(ts.transpileModule(parts.map(node => node.getText(src)).join('\n'), {
  compilerOptions: { target: ts.ScriptTarget.ES2022, module: ts.ModuleKind.None },
}).outputText, { filename: 'main.ts:settings' })

function launcher(gpu, saved) {
  const state = {
    values: { ...saved }, pendingSettingWrites: {}, settingsRequest: 0, settingFlushTimer: undefined,
    definitions: new Map([
      ['frame_generation', { label: 'Frame generation' }], ['frame_generator', { label: 'Frame generator' }],
      ['hdr', { label: 'HDR' }], ['display_mode', { label: 'Display mode' }], ['texture_detail', { label: 'Texture detail' }],
    ]),
    segmentedTitleControls, titleSwitchOff, t: text => text, flashes: [],
    isNvidiaGpu: () => gpu === 'nvidia', isIntelGpu: () => gpu === 'intel', vendor: () => gpu, hardware: undefined,
    flushSettingWrites(message) { state.flashes.push(message) },
    window: { clearTimeout() {}, setTimeout() {} },
  }
  script.runInContext(createContext(state))
  return state
}

test('the save confirmation names the option the player clicked, not "Auto"', () => {
  for (const [key, label] of [['frame_generation', 'Frame generation'], ['display_mode', 'Display mode'], ['texture_detail', 'Texture detail']]) {
    const app = launcher('nvidia', {})
    const clicked = segmentedTitleControls[key].find(opt => opt.value === 'default')
    assert.notEqual(clicked.label, 'Auto')
    app.saveTitleSetting(key, clicked.value)
    assert.deepEqual([...app.flashes], [label + ': ' + clicked.label])
  }
})

test('switching HDR off confirms Off, the label of the switch position', () => {
  const app = launcher('nvidia', { hdr: 'on' })
  app.saveTitleSetting('hdr', titleSwitchOff.hdr)
  assert.deepEqual([...app.flashes], ['HDR: Off'])
})
