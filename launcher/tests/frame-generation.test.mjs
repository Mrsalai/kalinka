import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import test from 'node:test'
import { runInNewContext } from 'node:vm'
import ts from 'typescript'

test('TAAU explains inactive frame generation without changing the saved multiplier', () => {
  const file = ts.createSourceFile('main.ts', readFileSync(new URL('../src/main.ts', import.meta.url), 'utf8'), ts.ScriptTarget.Latest)
  const functions = file.statements.filter(node => ts.isFunctionDeclaration(node)
    && ['frameGenerationHint', 'renderMfgBannerOnPlay', 'renderXessBannerOnPlay', 'renderDlssRuntimeCallouts'].includes(node.name?.text))
  const settings = { upscaler: 'off', frame_generation: '2x', frame_generator: 'dlss' }
  const state = {
    settingValue: key => settings[key], isNvidiaGpu: () => true, isIntelGpu: () => false,
    runtimesChecked: true, packages: [{ id: 'xess', status: 'Missing' }],
    t: text => text, tx: text => text, renderSwitch: () => '', config: { launch: { useMfgUnlocker: true } },
    dlssFgStackState: () => ({ checked: true, streamlineReady: true, mfgReady: true }),
  }
  runInNewContext(ts.transpileModule(functions.map(node => node.getText(file)).join('\n'), {
    compilerOptions: { target: ts.ScriptTarget.ES2022, module: ts.ModuleKind.None },
  }).outputText, state)
  for (const generator of ['default', 'fsr', 'xess', 'dlss']) {
    settings.frame_generator = generator
    assert.match(state.frameGenerationHint(), /inactive with TAAU/)
    assert.equal(state.renderMfgBannerOnPlay(), '')
    assert.equal(state.renderXessBannerOnPlay(), '')
    assert.equal(state.renderDlssRuntimeCallouts(), '')
  }
  for (const upscaler of ['default', 'dlss', 'fsr', 'xess']) {
    settings.upscaler = upscaler
    assert.doesNotMatch(state.frameGenerationHint(), /TAAU/)
    assert.match(state.renderMfgBannerOnPlay(), /Active ·/)
    assert.equal(settings.frame_generation, '2x')
  }
  settings.upscaler = 'off'
  for (const off of ['off', 'default']) {
    settings.frame_generation = off
    assert.doesNotMatch(state.frameGenerationHint(), /inactive/)
  }
})
