import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import test from 'node:test'
import { runInNewContext } from 'node:vm'
import ts from 'typescript'
import { advancedEngineFields, graphicsTabFields, hdrSliderFields, postfxFields, upscalingTabFields, worldFields } from '../src/controls.ts'
import { ShaderStats } from '../src/shaderStats.ts'
import { launcherScript, statements } from './launcher-source.mjs'

// Exercise the actual page logic, mocking only the host, storage and queues.
const names = ['getFieldDimState', 'runAction', 'upscalingPresetLabel', 'applyGraphicsPreset', 'applyBestPreset', 'applyPreset', 'applyPs5ProPreset', 'restorePs5ProPreset', 'capturePs5Snapshot', 'readPs5Snapshot', 'monitorResolutionChoice', 'presetOverrides', 'upscalingPreset', 'graphicsPresets',
  'showFirstRun', 'requiredSetupFailure', 'firstRunReady', 'firstRunPlayHint', 'firstRunSubtitle',
  'matchesPreset', 'graphicsSnapshot', 'settingValue', 'formatChoiceLabel', 'beginPreparation', 'finishPreparation',
  'setPlayWhenDone', 'playWhenDone', 'preparationInputs', 'preparationPaths', 'shadersReady', 'isPlaying',
  'playHeading', 'statusText', 'updateTopbarLiveChip', 'updateActionbar', 'updateShaderDrawer', 'runtimeNote', 'dlssFgStackState',
  'requestPlayAfterFocus', 'renderFactsBarInner']
const variables = ['TITLE_CASE', 'profiles', 'ps5ProSettings', 'resolutionChoices', 'ps5SnapshotKey', 'ps5Snapshot', 'snapshotKey', 'snapshot', 'activeInputs', 'preparedInputs', 'launchAfter', 'focusAfterStart']
const parts = statements.filter(node =>
  (ts.isFunctionDeclaration(node) && names.includes(node.name?.text)) ||
  (ts.isVariableStatement(node) && variables.includes(node.declarationList.declarations[0].name.getText())))
assert.equal(parts.length, names.length + variables.length)
const script = launcherScript(parts.map(node => node.getText().replace(/^export /, '')).join('\n'))

function fixture(nvidia = true) {
  const elements = {}
  const writes = []
  const state = {
    advancedEngineFields, graphicsTabFields, hdrSliderFields, postfxFields, upscalingTabFields, worldFields, elements, writes,
    ready: true, hardwarePending: false, values: { frame_rate: '40' }, pendingSettingWrites: {},
    config: { launch: { console: 'series-s', resolution: '1920x1080' }, paths: { cacheDir: 'cache' } },
    shaderStats: new ShaderStats(), telemetry: { startedAt: 1000 }, Date: { now: () => 11000 },
    setupChecks: [], selectedRuntimes: () => ({ pending: [], recommended: [] }),
    isNvidiaGpu: () => nvidia, compactGpuName: () => 'GPU', refreshSettingsViewPreservingFocus() {},
    el: id => elements[id], icons: { play: 'play', stop: 'stop' }, esc: String, tx: String,
    t: (key, ...values) => key.replace(/\{(\d+)\}/g, (_, index) => values[index]),
    pathsReady: () => true, getLanguage: () => 'en', formatDuration: ms => String(ms),
    saveConfig: async () => { writes.push('config') },
    flushSettingWrites() { writes.push({ ...state.pendingSettingWrites }); state.pendingSettingWrites = {} },
  }
  runInNewContext(script, state)
  return state
}

test('presets use one batch, preserve resolution and cap, and describe actual GPU choices', () => {
  for (const nvidia of [true, false]) {
    const s = fixture(nvidia)
    for (const [id, mode, draw, density] of [
      ['performance', 'performance', '80%', '65%'], ['balanced', 'quality', '100%', '100%'],
      ['quality', 'native', '125%', '100%'],
    ]) {
      s.applyGraphicsPreset(id)
      const [config, batch] = s.writes.splice(0)
      assert.equal(config, 'config')
      assert.equal(s.writes.length, 0)
      assert.equal(batch.frame_generation, '2x')
      assert.equal(batch.frame_generator, nvidia ? 'dlss' : 'fsr')
      assert.equal(batch.upscaler, batch.frame_generator)
      assert.equal(batch.upscaler_mode, mode)
      assert.equal(batch.draw_scale, draw)
      assert.equal(batch.crowd_density, density)
      assert.equal(batch.traffic_density, density)
      assert.equal(batch.reflex, nvidia ? 'on' : undefined)
      assert.equal(s.config.launch.useMfgUnlocker, nvidia ? true : undefined)
      assert.equal(s.config.launch.console, id === 'quality' ? 'series-x' : 'series-s')
      assert.equal(s.config.launch.resolution, '1920x1080')
      assert.equal(s.values.frame_rate, '40')
      const selected = s.graphicsPresets().find(s.matchesPreset)
      assert.equal(selected.id, id)
      assert.match(selected.description, nvidia ? /DLSS FG 2×/ : /FSR FG 2×/)
      assert.ok(selected.description.includes(draw) && selected.description.includes(density))
      assert.doesNotMatch(selected.description, /Gi?B/)
      if (!nvidia) assert.doesNotMatch(selected.description, /Reflex|DLAA|MFG/)
    }
  }
})

test('the PS5 Pro preset applies its ported profile in one batch', () => {
  const s = fixture(true)
  s.values.texture_detail = '1 level down'
  s.applyPs5ProPreset()
  const [config, batch] = s.writes.splice(0)
  assert.equal(config, 'config')
  assert.equal(s.config.launch.console, 'ps5-pro')
  assert.equal(s.config.launch.resolution, 'default')
  assert.equal(s.config.launch.dlssPreset, 'K')
  assert.equal(s.config.launch.weatherFix, true)
  assert.equal(s.config.launch.useMfgUnlocker, true)
  assert.equal(s.values.upscaler, 'dlss')
  assert.equal(s.values.ray_reconstruction, 'on')
  assert.equal(s.values.upscaler_mode, 'quality')
  assert.equal(s.values.frame_generation, '2x')
  assert.equal(s.values.frame_generator, 'dlss')
  assert.equal(s.values.reflex, 'boost')
  assert.equal(s.values.frame_rate, '60')
  assert.equal(s.values.bvh_quality, 'ultra')
  assert.equal(s.values.lighting_quality, 'high')
  assert.equal(s.values.vehicle_max_texture_quality, 'ultra')
  assert.equal(batch.texture_detail, 'default')
  assert.ok(!('texture_detail' in s.values))
  assert.equal(s.graphicsPresets().find(s.matchesPreset), undefined)
})

test('the PS5 Pro preset starts at the monitor resolution, not fixed 4K', () => {
  for (const [monitor, resolution] of [
    ['2560x1600', '2560x1600'], ['2560x1440', '2560x1440'], ['1920x1080', '1920x1080'],
    ['5120x2160', '3440x1440'], ['3840x2160', '3840x2160'], [null, 'default'],
  ]) {
    const s = fixture(true)
    s.boot = { monitor }
    s.applyPs5ProPreset()
    assert.equal(s.config.launch.resolution, resolution, String(monitor))
  }
})

test('leaving PS5 Pro restores the settings saved before it was applied', () => {
  const s = fixture(true)
  s.boot = { monitor: '2560x1600' }
  s.values.upscaler = 'fsr'
  s.values.texture_detail = '1 level down'
  s.applyPs5ProPreset()
  assert.equal(s.values.upscaler, 'dlss')
  assert.equal(s.config.launch.resolution, '2560x1600')
  // Re-clicking PS5 Pro must not overwrite the saved snapshot.
  s.applyPs5ProPreset()
  s.writes.length = 0
  s.restorePs5ProPreset()
  const [config, batch] = s.writes.splice(0)
  assert.equal(config, 'config')
  assert.equal(s.values.upscaler, 'fsr')
  assert.equal(s.values.texture_detail, '1 level down')
  assert.equal(s.values.frame_rate, '40')
  assert.ok(!('bvh_quality' in s.values))
  assert.equal(s.config.launch.resolution, '1920x1080')
  assert.equal(s.config.launch.dlssPreset, 'default')
  assert.equal(s.config.launch.weatherFix, false)
  assert.equal(batch.bvh_quality, 'default')
  assert.equal(batch.upscaler, 'fsr')
})

test('leaving PS5 Pro without a saved snapshot puts the defaults back', () => {
  const s = fixture(true)
  s.values.bvh_quality = 'ultra'
  s.restorePs5ProPreset()
  assert.ok(!('bvh_quality' in s.values))
  assert.equal(s.config.launch.resolution, 'default')
  assert.equal(s.config.launch.dlssPreset, 'default')
  assert.equal(s.config.launch.weatherFix, false)
})

test('every PS5 Pro preset key and value is defined by the backend settings', () => {
  const source = readFileSync(new URL('../../crates/larp-game/src/settings.rs', import.meta.url), 'utf8')
  const constChoices = new Map()
  for (const match of source.matchAll(/const\s+([A-Z_]+):[^=]*=\s*&\[([\s\S]*?)\];/g)) {
    constChoices.set(match[1], [...match[2].matchAll(/c\("([^"]+)"/g)].map(m => m[1]))
  }
  const starts = [...source.matchAll(/(?:key: "|untested\(")([^"]+)"/g)]
  const choicesFor = key => {
    const at = starts.findIndex(m => m[1] === key)
    if (at < 0) return null
    const chunk = source.slice(starts[at].index, starts[at + 1]?.index ?? source.length)
    const named = chunk.match(/choices:\s*([A-Z_]+)\s*,/)?.[1] ?? chunk.match(/,\s*([A-Z_]+),\s*When::/)?.[1]
    if (named) return constChoices.get(named) ?? []
    const body = chunk.split(/when:|When::/)[0]
    return [...body.matchAll(/c\("([^"]+)"/g)].map(m => m[1])
  }
  const s = fixture(true)
  s.applyPs5ProPreset()
  const batch = s.writes.find(w => typeof w === 'object')
  assert.ok(Object.keys(batch).length > 80)
  for (const [key, value] of Object.entries(batch)) {
    const choices = choicesFor(key)
    assert.ok(choices, key)
    if (value !== 'default') assert.ok(choices.includes(value), `${key} = ${value}`)
  }
})

test('individual changes clear the preset and the Settings shortcut remains limited to upscaling', () => {
  const s = fixture()
  s.hardwarePending = true
  s.applyGraphicsPreset('quality')
  assert.deepEqual(s.writes, [])
  s.hardwarePending = false
  s.applyGraphicsPreset('balanced')
  for (const [target, key, value] of [[s.config.launch, 'resolution', 'default'], [s.config.launch, 'console', 'series-x'],
    [s.values, 'frame_rate', '60'], [s.values, 'upscaler', 'fsr'], [s.values, 'motion_blur', 'off'], [s.values, 'taa', '0']]) {
    const previous = target[key]
    target[key] = value
    assert.equal(s.graphicsPresets().find(s.matchesPreset), undefined, key)
    if (previous == null) delete target[key]
    else target[key] = previous
    assert.equal(s.graphicsPresets().find(s.matchesPreset).id, 'balanced')
  }
  s.applyBestPreset()
  assert.deepEqual(s.writes.at(-1), {
    upscaler: 'dlss', upscaler_mode: 'quality', frame_generator: 'dlss', frame_generation: '2x', reflex: 'on',
  })
})

test('Play when done is consumed once and only a successful current run establishes readiness', () => {
  const s = fixture()
  assert.equal(s.shadersReady(), false)
  assert.equal(s.playHeading()[0], 'Play')
  assert.match(s.renderFactsBarInner(), /Shaders · Not checked/)
  s.beginPreparation()
  s.setPlayWhenDone(true)
  s.process = { kind: 'shaders', active: false }
  s.shaderStats.ingest('prepared 5/5 shaders (3 cached, 2 newly translated, 3 pipelines, 0 skipped)')
  assert.equal(s.finishPreparation(), true)
  assert.equal(s.shadersReady(), true)
  assert.equal(s.playHeading()[0], 'Ready to play')
  assert.match(s.renderFactsBarInner(), /Shaders ready/)
  assert.equal(s.playWhenDone(), false)
  assert.equal(s.finishPreparation(), false)
  s.values.depth_of_field = 'off'
  assert.equal(s.shadersReady(), false)
})

test('cancelling, failure, compatibility, incomplete output and changed paths never auto-launch', () => {
  for (const change of [
    s => { s.process.cancelled = true }, s => { s.process.failed = true }, s => { s.stopping = true },
    s => { s.shaderStats.compatibility = true }, s => { s.shaderStats.ingest('PROGRESS 3/10') },
    s => { s.config.paths.cacheDir = 'changed' }, s => { s.config.paths.gameDir = 'changed' },
  ]) {
    const s = fixture()
    s.beginPreparation()
    s.setPlayWhenDone(true)
    s.process = { kind: 'shaders', active: false }
    change(s)
    assert.equal(s.finishPreparation(), false)
    assert.equal(s.playWhenDone(), false)
    assert.equal(s.shadersReady(), false)
  }
})

test('shader drawer distinguishes preparation, compatibility translation and finishing', () => {
  const s = fixture()
  s.firstRunPending = false
  const drawer = {}, message = {}, cached = {}, result = {}, summary = {}
  Object.assign(s.elements, {
    'shader-drawer': drawer, 'shader-msg': message, 'shader-c-cached': cached,
    'shader-result': result, 'shader-result-text': summary,
  })
  s.process = { kind: 'shaders', active: true }
  const log = text => {
    assert.ok(s.shaderStats.ingest(text))
    s.updateShaderDrawer()
  }
  log('PROGRESS 2/5')
  assert.equal(drawer.hidden, false)
  assert.equal(message.textContent, 'Preparing shaders')
  assert.doesNotMatch(cached.textContent, /[0-9%]/)
  log('PROGRESS 5/5')
  assert.equal(message.textContent, 'Finishing…')
  log('prepared 5/5 shaders (3 cached, 2 newly translated, 3 pipelines, 0 skipped)')
  assert.equal(cached.textContent, '3')
  s.process.active = false
  s.shaderResult = { interrupted: false }
  s.updateShaderDrawer()
  assert.equal(drawer.hidden, true)
  assert.equal(result.hidden, false)
  assert.match(summary.textContent, /Cached 3 · Newly translated 2/)

  s.process = { kind: 'shaders', active: true }
  s.shaderResult = undefined
  s.shaderStats = new ShaderStats()
  log('programs 2 translated of 5')
  assert.equal(message.textContent, 'Translating shaders in compatibility mode')
  s.process = { kind: 'play', active: true }
  s.updateShaderDrawer()
  assert.equal(drawer.hidden, true)
})

test('footer has no idle status, can cancel with missing data, and estimates remaining time off Play', () => {
  const s = fixture()
  assert.equal(s.statusText(), '')
  assert.equal(s.playHeading()[0], 'Play')
  s.firstRunPending = true
  assert.deepEqual([...s.playHeading()], ['Set up VODKA', 'VODKA finds most things on its own.'])
  assert.equal(s.statusText(), '')
  s.firstRunPending = false
  s.ready = false
  assert.equal(s.statusText(), 'Finish setup to play')
  s.process = { kind: 'shaders', active: true }
  for (const id of ['topbar-launch', 'launch-more', 'prepare-play', 'shader-progress', 'play-after-label', 'play-after', 'shader-pct', 'shader-eta']) {
    s.elements[id] = { classList: { toggle() {} } }
  }
  s.updateActionbar()
  assert.match(s.elements['topbar-launch'].innerHTML, /Cancel/)
  assert.equal(s.elements['topbar-launch'].disabled, false)
  assert.equal(s.elements['play-after'].disabled, true)
  assert.equal(s.elements['shader-eta'].textContent, 'Estimating…')
  s.shaderStats.ingest('PROGRESS 2/5')
  s.updateActionbar()
  assert.equal(s.elements['shader-pct'].textContent, '40%')
  assert.equal(s.elements['shader-eta'].textContent, 'About 15000 left')
  s.ready = true
  s.process = { kind: 'play', active: true }
  assert.equal(s.playHeading()[1], 'Changes here apply the next time you start the game. Press F10 in game to change settings now.')
  assert.equal(s.statusText(), 'Running · 10000')
  s.process = { kind: 'play', active: false, failed: true, crash: {} }
  assert.deepEqual([...s.playHeading()], ['The game closed unexpectedly', ''])
  s.process.crash = null
  assert.equal(s.playHeading()[0], 'Play')
})

test('first run keeps a secondary menu and keyboard preparation focuses the checkbox only once', () => {
  for (const moved of [false, true]) {
    const s = fixture()
    const doc = s.document = { body: {} }
    for (const id of ['topbar-launch', 'launch-more', 'prepare-play', 'shader-progress', 'play-after-label', 'play-after']) {
      s.elements[id] = { classList: { toggle(key, on) { this[key] = on } }, focus() { doc.activeElement = this } }
    }
    s.ready = false
    s.updateActionbar()
    assert.equal(s.elements['topbar-launch'].disabled, true)
    assert.equal(s.elements['launch-more'].disabled, false)
    assert.equal(s.elements['launch-more'].classList.primary, false)
    s.ready = true
    s.requestPlayAfterFocus()
    s.starting = true
    s.updateActionbar()
    s.setPlayWhenDone(true)
    s.starting = false
    s.updateActionbar()
    const before = doc.activeElement = moved ? {} : doc.body
    s.process = { active: true, kind: 'shaders' }
    s.updateActionbar()
    assert.equal(doc.activeElement, moved ? before : s.elements['play-after'])
    doc.activeElement = doc.body
    s.updateActionbar()
    assert.equal(doc.activeElement, doc.body)
  }
})

test('busy footer identifies the package and percentage regardless of prior failures', () => {
  const s = fixture()
  s.process = { active: false, failed: true }
  s.runtimeBusy = true
  s.packages = [{ id: 'fsr', title: 'AMD FidelityFX FSR' }]
  s.runtimeProgress = { id: 'fsr', message: 'Downloading', bytes: 6, total: 10 }
  assert.equal(s.statusText(), 'Installing · AMD FidelityFX FSR · 60%')
})

test('inline downloads require a known missing runtime and never offer DLSS on another GPU', () => {
  const s = fixture()
  assert.equal(s.runtimeNote('dlss'), '')
  s.runtimesChecked = true
  s.packages = [{ id: 'xess', status: 'Missing' }]
  s.values.frame_generator = 'dlss'
  assert.equal(s.runtimeNote('dlss'), '')
  s.values.frame_generation = '3x'
  assert.match(s.runtimeNote('dlss'), /data-action="install-dlss-fg"/)
  assert.match(s.runtimeNote('xess'), /data-runtime="xess"/)
  s.packages = ['streamline', 'mfg', 'dlss', 'xess'].map(id => ({ id, status: 'Verified' }))
  assert.equal(s.runtimeNote('dlss'), '')
  assert.equal(s.runtimeNote('xess'), '')
  s.isNvidiaGpu = () => false
  s.packages = [{ id: 'mfg', status: 'Missing' }]
  assert.equal(s.runtimeNote('dlss'), '')
})

test('Play and Settings install only missing components and preserve a custom graphics mix', async () => {
  for (const tab of ['Play', 'Settings']) {
    const s = fixture()
    s.tab = tab
    s.runtimesChecked = true
    s.packages = [{ id: 'dlss', status: 'Verified' }, { id: 'mfg', status: 'Installed' }, { id: 'streamline', status: 'Missing' }]
    s.config.launch.useMfgUnlocker = false
    Object.assign(s.values, {
      frame_generation: '3x', frame_generator: 'dlss', upscaler: 'fsr', upscaler_mode: 'performance', reflex: 'off',
    })
    const before = structuredClone([s.config, s.values])
    const installs = []
    s.installRuntimeIds = async ids => {
      installs.push(...ids)
      for (const pkg of s.packages) if (ids.includes(pkg.id)) pkg.status = 'Verified'
    }
    const note = s.runtimeNote('dlss')
    assert.match(note, /Until they're installed, the game uses FSR/)
    assert.equal(note.match(/data-action="install-dlss-fg"/g)?.length, 1)
    await s.runAction('install-dlss-fg', { dataset: {} })
    assert.deepEqual(installs, ['streamline', 'mfg'])
    assert.deepEqual([s.config, s.values], before)
    assert.deepEqual(s.writes, [])
    assert.equal(s.runtimeNote('dlss'), '')
    await s.runAction('apply-best-preset')
    assert.equal(s.config.launch.useMfgUnlocker, true)
    assert.equal(s.values.frame_generation, '2x')
    assert.equal(s.writes.length, 2)
  }
})

test('N05 presets describe, write and match the effective values with pinned frame generation', () => {
  for (const nvidia of [true, false]) {
    const s = fixture(nvidia)
    s.config.linux = { pins: { frame_generation: 'off' } }
    s.definitions = new Map([['frame_generation', { label: 'Frame generation' }]])
    const feedback = []
    const flush = s.flushSettingWrites
    s.flushSettingWrites = label => { feedback.push(label); flush() }
    s.applyBestPreset()
    s.applyGraphicsPreset('balanced')
    const selected = s.graphicsPresets().find(s.matchesPreset)
    assert.equal(selected.id, 'balanced')
    for (const text of [selected.description, ...feedback]) {
      assert.doesNotMatch(text, /2[×x]/)
      assert.match(text, /Unchanged by preset · Frame generation: Off/)
    }
    assert.equal(feedback.length, 2)
    for (const changes of s.writes.filter(write => typeof write === 'object')) {
      assert.equal('frame_generation' in changes, false)
      assert.equal(changes.upscaler, nvidia ? 'dlss' : 'fsr')
    }
    assert.equal(s.settingValue('frame_generation'), 'off')
    delete s.config.linux.pins.frame_generation
    s.applyBestPreset()
    assert.equal(s.settingValue('frame_generation'), '2x')
    assert.match(feedback.at(-1), /2×/)
  }
})
