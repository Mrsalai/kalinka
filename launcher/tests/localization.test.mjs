import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { registerHooks } from 'node:module'
import test from 'node:test'
import { runInNewContext } from 'node:vm'
import ts from 'typescript'
import {
  launchFields, dualsenseFields, advancedEngineFields, graphicsTabFields, friendlyDescriptions, allowsNative, renderDimensions, segmentedTitleControls,
  isBinarySwitchDef, titleSwitchOff, upscalingTabFields, outputSize, lowVramDlaa,
  advancedGroups, runtimeHighlights, keybindGroups, sprintModeOptions, promptStyleOptions, autoCenterOptions,
} from '../src/controls.ts'
import { getLanguage, LAUNCHER_LANGUAGES, setLanguage, systemLocale, t } from '../src/i18n.ts'
import { PALETTE_PRESETS } from '../src/palette.ts'
import { ShaderStats } from '../src/shaderStats.ts'

// Resolve the extensionless imports that Vite normally handles.
registerHooks({
  resolve(specifier, context, next) {
    return next(specifier.startsWith('./locales/') || specifier === './i18n' ? specifier + '.ts' : specifier, context)
  },
})
const { backendText } = await import('../src/backend-text.ts')
const { esc, renderChoices, renderSwitch } = await import('../src/ui.ts')
const read = file => readFileSync(new URL(file, import.meta.url), 'utf8')
const gpuDetailsOff = 'GPU failure (0x887A0005). GPU crash details were off. Enable them to collect more information in launcher.log if the crash repeats. This may reduce performance.'
const languages = LAUNCHER_LANGUAGES.map(([code]) => code).filter(code => !['en', 'auto'].includes(code))
globalThis.document = { documentElement: {} }

test('Windows display language, regional aliases and manual overrides', async () => {
  for (const [tag, expected] of [
    ['ar-SA', 'ar'], ['es_MX', 'es'], ['pt-PT', 'pt-BR'], ['zh-SG', 'zh-CN'],
    ['zh-HK', 'zh-TW'], ['zh-Hans-HK', 'zh-CN'], ['zh-Hant', 'zh-TW'], ['xx', 'en'],
  ]) assert.equal(systemLocale([tag]), expected)
  assert.equal(systemLocale(['?', 'ko-KR']), 'ko')
  assert.equal(await setLanguage('auto', 'ar-EG'), 'auto')
  assert.deepEqual(document.documentElement, { lang: 'ar', dir: 'rtl' })
  assert.match(t('Play'), /\p{Script=Arabic}/u)
  assert.match(t('Missing: {0}', 'abc.ini'), /\u2068abc.ini\u2069/)
  await setLanguage('en', 'ar-EG')
  assert.deepEqual(document.documentElement, { lang: 'en', dir: 'ltr' })
  assert.equal(t('Play'), 'Play')
  await Promise.all([setLanguage('fr', null), setLanguage('de', null)])
  assert.equal(getLanguage(), 'de')
  assert.equal(t('toString'), 'toString')
})

test('choosing the game executable as the runner points to the localized VODKA core', async () => {
  for (const code of languages) {
    await setLanguage(code, null)
    assert.equal(backendText('Select the VODKA executable (vodka.exe)'), t('Select {0}', t('VODKA Core (vodka.exe)')))
  }
  await setLanguage('en', null)
})

test('Game Default labels only the upscaler and preserves the saved off value', () => {
  const button = key => segmentedTitleControls[key].find(option => option.value === 'off')
  assert.equal(button('upscaler').label, 'Game Default (TAAU)')
  assert.equal(button('reflex').label, 'Off')
  assert.equal(renderDimensions('series-s', 'default', 'native', button('upscaler').value, true), '')
})

test('the 8 GiB DLAA hint follows only active native DLSS on NVIDIA', async () => {
  const gib = 2 ** 30
  for (const upscaler of ['dlss', 'default']) {
    assert.ok(lowVramDlaa(8 * gib, true, upscaler, 'native'))
    assert.ok(lowVramDlaa(6 * gib, true, upscaler, 'native'))
  }
  for (const input of [
    [8 * gib + 1, true, 'dlss', 'native'],
    [undefined, true, 'dlss', 'native'],
    [0, true, 'dlss', 'native'],
    [8 * gib, true, 'dlss', 'quality'],
    [8 * gib, true, 'off', 'native'],
    [8 * gib, true, 'fsr', 'native'],
    [8 * gib, false, 'default', 'native'],
  ]) assert.equal(lowVramDlaa(...input), false, JSON.stringify(input))
  const text = 'DLAA can increase video memory pressure on this GPU. Try Quality if the game stutters.'
  for (const code of languages) {
    await setLanguage(code, null)
    assert.notEqual(t(text), text, code)
  }
  await setLanguage('en', null)
})

test('Series S native mode matches supported DLSS output sizes', () => {
  for (const mode of ['dlss', 'default']) {
    for (const size of ['default', '1280x720', '1280x800', '1664x936', '1680x1050', '1920x1080', '1920x1200', '2560x1440']) assert.ok(allowsNative('series-s', size, mode, true))
    for (const size of ['2560x1600', '3440x1440', '3840x2160', '3840x2400', 'unknown']) assert.ok(!allowsNative('series-s', size, mode, true))
  }
  for (const mode of ['fsr', 'xess', 'off']) assert.ok(!allowsNative('series-s', '1280x720', mode, true))
  assert.ok(!allowsNative('series-s', '1280x720', 'default', false))
  assert.ok(allowsNative('series-x', '3840x2160', 'dlss', true))
})

test('FSR preview keeps exact Native AA dimensions only on Series X', () => {
  for (const backend of ['fsr', 'default']) {
    assert.equal(renderDimensions('series-x', '1920x1080', 'native', backend, false), '1920×1080')
    assert.equal(renderDimensions('series-s', '1920x1080', 'native', backend, false), '1280×720')
  }
  assert.equal(renderDimensions('series-x', '1920x1080', 'ultra quality', 'fsr', true), '1472×832')
  assert.equal(renderDimensions('series-x', '1920x1080', 'native', 'xess', true), '1920×1072')
})

test('DLSS preview follows the output resolution on both profiles', () => {
  for (const profile of ['series-s', 'series-x']) {
    for (const [mode, size] of Object.entries({
      native: '1920×1080', 'ultra quality': '1472×832', quality: '1280×720',
      balanced: '1120×624', performance: '960×544', 'ultra performance': '640×368', default: '960×544',
    })) assert.equal(renderDimensions(profile, '1920x1080', mode, 'dlss', true), size)
  }
  assert.equal(renderDimensions('series-s', '3440x1440', 'balanced', 'dlss', true), '2000×832')
  assert.equal(renderDimensions('series-s', '3440x1440', 'native', 'dlss', true), '2288×960')
  assert.equal(renderDimensions('series-x', '3440x1440', 'native', 'dlss', true), '3440×1440')
  assert.equal(renderDimensions('series-x', '3440x1440', 'performance', 'dlss', true), '1728×720')
  assert.equal(renderDimensions('series-s', '2560x1440', 'balanced', 'dlss', true), '1488×832')
  assert.equal(renderDimensions('series-s', 'default', 'native', 'default', true), '1920×1080')
  assert.equal(renderDimensions('series-s', '2560x1440', 'quality', 'dlss', true), '1712×960')
  assert.equal(renderDimensions('series-s', '3840x2160', 'native', 'dlss', true), '2560×1440')
  assert.equal(renderDimensions('series-x', 'default', 'native', 'dlss', true), '3840×2160')
  assert.equal(renderDimensions('series-s', 'default', 'performance', 'fsr', true), '960×544')
  assert.equal(renderDimensions('series-s', 'default', 'performance', 'off', true), '')
})

test('PlayStation input uses one localized select and preserves effects while SDL is selected', async () => {
  const [input, ...effects] = dualsenseFields
  assert.equal(input, 'dsInput')
  assert.deepEqual(effects, ['dsTriggers', 'dsTriggerStrength', 'dsLightbar', 'dsHaptics'])
  const field = key => launchFields.find(f => f.key === key)
  assert.equal(field(input).control, 'select')
  assert.deepEqual(field(input).choices.map(([id]) => id), ['auto', 'native', 'sdl'])
  const main = ts.createSourceFile('main.ts', read('../src/main.ts'), ts.ScriptTarget.Latest, true)
  const names = ['renderLaunchFieldRow', 'getFieldDimState', 'launchChoiceLabel', 'isLaunchModified',
    'handleLaunchInput', 'setLaunchOptionValue']
  const functions = main.statements.filter(node => ts.isFunctionDeclaration(node) && names.includes(node.name?.text))
  const prefs = { dsTriggers: true, dsTriggerStrength: 'weak', dsLightbar: 'amber', dsHaptics: false }
  const config = { launch: { dsInput: 'auto', ...prefs } }
  const sdl = { id: 'sdl', missing: [], mismatched: [] }
  let notice
  const state = {
    config, boot: { defaultLaunch: { ...config.launch } }, launchFields, dualsenseFields,
    getLanguage, t, esc, tx: (...args) => esc(t(...args)), icons: {}, renderSwitch,
    HTMLInputElement: class {}, isNvidiaGpu: () => false, settingValue: () => 'default',
    packages: [sdl], runtimesChecked: true, refreshSettingsViewPreservingFocus() {},
    saveConfig: async text => { notice = text },
  }
  runInNewContext(ts.transpileModule(functions.map(node => node.getText()).join('\n'), {
    compilerOptions: { target: ts.ScriptTarget.ES2022, module: ts.ModuleKind.None },
  }).outputText, state)
  const render = key => state.renderLaunchFieldRow(field(key))
  for (const code of ['en', ...languages]) {
    await setLanguage(code, null)
    const labels = [t('Auto'), code === 'en' ? 'Native' : t('Native input'), 'SDL']
    assert.equal(new Set(labels).size, 3, code)
    for (const [value, label] of [['sdl', labels[2]], ['native', labels[1]], ['auto', labels[0]]]) {
      state.handleLaunchInput({ value, reportValidity: () => true }, input)
      assert.equal(notice, t('PlayStation input') + ': ' + label, code)
      assert.deepEqual(config.launch, { dsInput: value, ...prefs })
      const html = render(input)
      assert.match(html, /<select [^>]*data-option="dsInput">/)
      assert.ok(html.includes('<option value="' + value + '" selected>' + esc(label) + '</option>'), code)
      for (const key of effects) {
        const row = render(key)
        assert.equal(/<(?:select|input)\b[^>]* disabled>/.test(row), value === 'sdl' && key !== 'dsHaptics', code + ' ' + key)
        assert.equal(/<button\b[^>]* disabled>/.test(row), value === 'sdl' && key !== 'dsHaptics', code + ' ' + key)
      }
      if (value !== 'sdl') continue
      assert.ok(html.includes('SDL3.dll') && html.includes('USB'), code)
      for (const checked of [true, false]) {
        const target = Object.assign(new state.HTMLInputElement(), { type: 'checkbox', checked, reportValidity: () => true })
        state.handleLaunchInput(target, 'dsHaptics')
        assert.deepEqual(config.launch, { dsInput: 'sdl', ...prefs, dsHaptics: checked })
      }
      const warning = esc(t('Check SDL3.dll in Runtimes or in your custom SDL folder.'))
      assert.ok(!html.includes(warning))
      sdl.missing = ['sdl3-license.txt']
      assert.ok(!render(input).includes(warning))
      for (const property of ['missing', 'mismatched']) {
        sdl[property] = ['SDL3.dll']
        assert.ok(render(input).includes(warning), code)
        sdl[property] = []
      }
    }
  }
})

test('HDR UI brightness has its own localized selector with Auto (150) and explicit nit values', async () => {
  const key = 'hdr_paper_white'
  const label = 'HDR UI brightness'
  const description = 'Paper white in nits for the separate HUD plane and VODKA overlays in HDR10.'
  const choices = ['80', '100', '120', '150', '180', '203', '250', '300', '350', '400', '450', '500']
  const def = { key, label, description, choices, defaultDetail: '150', launchOnly: false, advanced: false }
  assert.equal(graphicsTabFields.filter(k => k === key).length, 1)
  assert.equal(graphicsTabFields[graphicsTabFields.indexOf('hdr') + 1], key)
  const settings = read('../../crates/larp-game/src/settings.rs')
  for (const text of [key, label, description]) assert.ok(settings.includes(JSON.stringify(text)), text)

  const main = ts.createSourceFile('main.ts', read('../src/main.ts'), ts.ScriptTarget.Latest, true)
  const names = ['renderTitleSettingRow', 'getFieldDimState', 'displayChoice', 'isTitleModified', 'settingValue', 'formatChoiceLabel']
  const declarations = main.statements.filter(node =>
    (ts.isVariableStatement(node) && node.declarationList.declarations.some(d => d.name.getText() === 'TITLE_CASE')) ||
    (ts.isFunctionDeclaration(node) && names.includes(node.name?.text)))
  const state = {
    config: { launch: {} }, values: { hdr: 'off' }, pendingSettingWrites: {}, isNvidiaGpu: () => false,
    friendlyDescriptions, segmentedTitleControls, titleSwitchOff, isBinarySwitchDef, icons: {},
    t, esc, tx: (...args) => esc(t(...args)),
  }
  runInNewContext(ts.transpileModule(declarations.map(node => node.getText()).join('\n'), {
    compilerOptions: { target: ts.ScriptTarget.ES2022, module: ts.ModuleKind.None },
  }).outputText, state)
  for (const code of ['en', ...languages]) {
    await setLanguage(code, null)
    if (code !== 'en') {
      assert.notEqual(t(label), label, code)
      assert.notEqual(t(description), description, code)
    }
    for (const selected of ['default', '150', '203', '500']) {
      state.values[key] = selected
      const html = state.renderTitleSettingRow(def)
      assert.ok(html.includes(esc(t(label))) && html.includes(esc(t(description))), code)
      assert.match(html, /<select [^>]*data-setting="hdr_paper_white">/)
      const options = [...html.matchAll(/<option value="([^"]+)"( selected)?>([^<]*)<\/option>/g)]
      assert.deepEqual(options.map(([, value]) => value), ['default', ...choices], code)
      assert.equal(options[0][3], esc(t('Auto ({0})', '150')), code)
      assert.deepEqual(options.filter(option => option[2]).map(option => option[1]), [selected], code)
      assert.equal(state.values.hdr, 'off')
    }
  }
})

test('Graphics groups the F9 size with its switch and translates both the label and hint', async () => {
  assert.equal(graphicsTabFields.filter(key => key === 'panel_scale').length, 1)
  assert.equal(graphicsTabFields[graphicsTabFields.indexOf('perfOverlay') + 1], 'panel_scale')
  for (const code of languages) {
    const catalog = (await import('../src/locales/' + code + '.ts')).default
    assert.ok(catalog['Performance overlay size'], code)
    assert.ok(catalog[friendlyDescriptions.panel_scale]?.includes('F9'), code)
  }
})

test('PC Setup localizes independent GPU warnings while keeping the device name', async () => {
  const warning = 'This GPU reports no mesh shaders. Parts of the world may be invisible.'
  const dxr = 'This GPU lacks DXR 1.1. Some surfaces may appear dark.'
  const radeon = 'AMD Radeon (Experimental)'
  assert.ok(read('../src-tauri/src/pcsetup.rs').includes(JSON.stringify(warning)))
  assert.ok(read('../src-tauri/src/pcsetup.rs').includes(JSON.stringify(dxr)))
  const adapter = 'AMD Radeon RX 5700 XT · 8 GB VRAM · '
  for (const code of languages) {
    await setLanguage(code, null)
    const catalog = (await import('../src/locales/' + code + '.ts')).default
    assert.ok(catalog[warning]?.trim(), code)
    assert.ok(catalog[dxr]?.trim(), code)
    for (const notes of [[warning], [dxr], [warning, dxr], [radeon, dxr]]) {
      assert.equal(backendText(adapter + notes.join(' · ')), adapter + notes.map(note => catalog[note]).join(' · '), code)
    }
  }
})

test('Graphics exposes one localized water reflection switch and names the inherited override', async () => {
  const field = launchFields.find(f => f.key === 'waterResolve')
  assert.equal(field.control, 'toggle')
  assert.equal(graphicsTabFields.filter(key => key === field.key).length, 1)
  for (const code of ['en', ...languages]) {
    await setLanguage(code, null)
    if (code !== 'en') {
      assert.notEqual(t(field.label), field.label, code)
      assert.notEqual(t(field.description), field.description, code)
    }
    assert.ok(t(field.description).includes('LARP_WATER_RESOLVE'), code)
    const html = renderSwitch('option', field.key, field.label, false)
    assert.ok(html.includes('aria-label="' + esc(t(field.label)) + '"'), code)
    assert.match(html, /data-option="waterResolve"/)
    assert.doesNotMatch(html, / checked/)
  }
})

test('shader preparation modes are available in Advanced and use translated labels', async () => {
  const field = launchFields.find(field => field.key === 'prepareMode')
  assert.equal(field.control, 'select')
  assert.deepEqual(field.choices.map(([value]) => value), ['full', 'balanced', 'fast'])
  assert.equal(advancedEngineFields.filter(key => key === field.key).length, 1)
  for (const code of languages) {
    const catalog = (await import('../src/locales/' + code + '.ts')).default
    const labels = field.choices.map(([, label]) => catalog[label])
    assert.ok(labels.every(label => label?.trim()), code)
    assert.equal(new Set(labels).size, 3, code)
    assert.ok(catalog['Balanced requires a newer vodka.exe. Update or choose Fast or Full.']?.includes('vodka.exe'), code)
  }
})

function launchFieldState(launch) {
  const main = ts.createSourceFile('main.ts', read('../src/main.ts'), ts.ScriptTarget.Latest, true)
  const names = ['renderLaunchFieldRow', 'getFieldDimState', 'isLaunchModified', 'handleLaunchInput', 'launchChoiceLabel']
  const functions = main.statements.filter(node => ts.isFunctionDeclaration(node) && names.includes(node.name?.text))
  const config = { launch }
  const state = {
    config, boot: { defaultLaunch: { ...config.launch } }, launchFields, getLanguage, renderSwitch, outputSize,
    t, esc, tx: (...args) => esc(t(...args)), icons: {},
    HTMLInputElement: class {}, isNvidiaGpu: () => false, settingValue: () => 'default',
    setLaunchOptionValue(key, value) { config.launch[key] = value },
  }
  runInNewContext(ts.transpileModule(functions.map(node => node.getText()).join('\n'), {
    compilerOptions: { target: ts.ScriptTarget.ES2022, module: ts.ModuleKind.None },
  }).outputText, state)
  return state
}

test('DLSS-G HUD and subtitle recomposition is independent of the unlocker and needs explicit DLSS at 4K', async () => {
  const field = launchFields.find(f => f.key === 'frameGenerationUi')
  assert.equal(field.control, 'toggle')
  assert.equal(upscalingTabFields.filter(k => k === field.key).length, 1)
  const state = launchFieldState({ console: 'series-x', resolution: 'default', frameGenerationUi: false, useMfgUnlocker: false })
  const settings = { frame_generator: 'default', frame_generation: '2x', upscaler: 'dlss' }
  state.settingValue = key => settings[key]
  state.isNvidiaGpu = () => true
  const disabled = () => state.getFieldDimState(field.key).disabled
  assert.equal(disabled(), true)
  state.config.launch.console = 'series-s'
  assert.equal(disabled(), false)
  state.config.launch.resolution = '3840x2160'
  assert.equal(disabled(), true)
  settings.frame_generator = 'dlss'
  assert.equal(disabled(), false)
  for (const [key, value] of [
    ['frame_generator', 'fsr'], ['frame_generator', 'xess'], ['upscaler', 'off'],
    ['frame_generation', 'default'], ['frame_generation', 'off'],
  ]) {
    const previous = settings[key]
    settings[key] = value
    assert.equal(disabled(), true, key + ' ' + value)
    settings[key] = previous
  }
  state.isNvidiaGpu = () => false
  assert.equal(disabled(), true)
  state.isNvidiaGpu = () => true
  for (const code of ['en', ...languages]) {
    await setLanguage(code, null)
    const html = state.renderLaunchFieldRow(field)
    assert.match(html, /data-option="frameGenerationUi"/)
    assert.doesNotMatch(html, / checked| disabled>/)
    for (const term of ['DLSS-G', '4K', '72 MiB', 'SDK']) assert.ok(html.includes(term), code + ' ' + term)
    if (code !== 'en') assert.notEqual(t(field.label), field.label, code)
    for (const checked of [true, false]) {
      const input = Object.assign(new state.HTMLInputElement(), { type: 'checkbox', checked, reportValidity: () => true })
      state.handleLaunchInput(input, field.key)
      assert.equal(state.config.launch.frameGenerationUi, checked)
      assert.equal(state.config.launch.useMfgUnlocker, false)
    }
  }
})

test('auto-soft keeps the manual launcher bias visible and inactive without changing the title setting', async () => {
  const auto = launchFields.find(f => f.key === 'autoMipBias')
  const manual = launchFields.find(f => f.key === 'mipBias')
  assert.equal(auto.control, 'toggle')
  assert.equal(manual.placeholder, 'Default')
  assert.equal(advancedEngineFields.filter(key => key === auto.key).length, 1)
  assert.equal(advancedEngineFields[advancedEngineFields.indexOf(auto.key) + 1], manual.key)
  const state = launchFieldState({ autoMipBias: false, mipBias: -0.5 })
  const toggle = Object.assign(new state.HTMLInputElement(), { type: 'checkbox', reportValidity: () => true })
  const number = Object.assign(new state.HTMLInputElement(), { type: 'number', value: '', reportValidity: () => true })
  for (const code of ['en', ...languages]) {
    await setLanguage(code, null)
    if (code !== 'en') assert.notEqual(t(auto.description), auto.description, code)
    assert.ok(state.renderLaunchFieldRow(auto).includes('auto-soft'), code)
    for (const checked of [true, false]) {
      toggle.checked = checked
      state.handleLaunchInput(toggle, auto.key)
      const row = state.renderLaunchFieldRow(manual)
      assert.match(row, /data-option="mipBias"\s+value="-0\.5"/)
      assert.equal(/<input\b[^>]* disabled>/.test(row), checked, code)
      assert.equal(/<button\b[^>]* disabled>/.test(row), checked, code)
      assert.equal(state.getFieldDimState('manual_mip_bias').disabled, false)
      if (checked) state.handleLaunchInput(number, manual.key)
      assert.deepEqual(state.config.launch, { autoMipBias: checked, mipBias: -0.5 })
    }
  }
  state.handleLaunchInput(number, manual.key)
  assert.equal(state.config.launch.mipBias, null)
})

test('Graphics exposes only supported anisotropy levels and keeps texture mip bias', async () => {
  const field = launchFields.find(f => f.key === 'anisotropy')
  assert.equal(graphicsTabFields.filter(key => key === field.key).length, 1)
  assert.equal(field.control, 'select')
  assert.deepEqual(field.choices, [['default', 'Default'], ['2', '2×'], ['4', '4×'], ['8', '8×'], ['16', '16×']])
  const state = launchFieldState({ anisotropy: 'default', mipBias: -0.5 })
  for (const code of ['en', ...languages]) {
    await setLanguage(code, null)
    if (code !== 'en') assert.notEqual(t(field.label), field.label, code)
    for (const [value, label] of field.choices) {
      state.handleLaunchInput({ value, reportValidity: () => true }, field.key)
      const html = state.renderLaunchFieldRow(field)
      assert.match(html, /<select [^>]*data-option="anisotropy">/)
      assert.ok(html.includes('LARP_ANISOTROPY'), code)
      assert.ok(html.includes('<option value="' + value + '" selected>' + esc(t(label)) + '</option>'), code)
      assert.deepEqual(state.config.launch, { anisotropy: value, mipBias: -0.5 })
    }
  }
})

test('shader threads use a localized optional number, independent of rendering threads', async () => {
  const field = launchFields.find(f => f.key === 'shaderWorkers')
  assert.equal(advancedEngineFields.filter(key => key === field.key).length, 1)
  const state = launchFieldState({ shaderWorkers: null, subrenderWorkers: 6 })
  const { config } = state
  const input = Object.assign(new state.HTMLInputElement(), { type: 'number', reportValidity: () => true })
  for (const code of ['en', ...languages]) {
    await setLanguage(code, null)
    const html = state.renderLaunchFieldRow(field)
    assert.match(html, /type="number" data-option="shaderWorkers"\s+value=""\s+min="1"\s+max="8"\s+step="1"/)
    assert.ok(html.includes('placeholder="' + esc(t('Auto')) + '"'), code)
    for (const n of [1, 8, null]) {
      input.value = n == null ? '' : String(n)
      input.valueAsNumber = n ?? NaN
      state.handleLaunchInput(input, field.key)
      assert.deepEqual(config.launch, { shaderWorkers: n, subrenderWorkers: 6 })
    }
  }
})

test('segmented controls translate visible labels without changing stored values', async () => {
  const groups = [
    ...Object.entries(segmentedTitleControls).map(([key, options]) => ['setting', key, options]),
    ...launchFields.filter(f => f.control === 'segmented').map(f =>
      ['option', f.key, f.choices.map(([value, label]) => ({ value, label }))]),
    ['kb-prompts', 'prompts', promptStyleOptions],
    ['kb-autocenter', 'vehicleAutoCenter', autoCenterOptions],
    ['kb-sprint', 'sprintMode', sprintModeOptions],
  ]
  for (const code of languages) {
    await setLanguage(code, null)
    const catalog = (await import('../src/locales/' + code + '.ts')).default
    for (const [kind, key, options] of groups) {
      const html = renderChoices(kind, key, key, options[0].value, options)
      const attr = kind.startsWith('kb-') ? kind : 'seg-value'
      for (const { value, label } of options) {
        assert.ok(html.includes('data-' + attr + '="' + esc(value) + '"'), code + ' ' + key + ' ' + value)
        assert.ok(html.includes('>' + esc(catalog[label] ?? label) + '</button>'), code + ' ' + key + ' ' + label)
      }
    }
  }
})

test('DLSS choices preserve model letters, precision and sparsity in every language', async () => {
  const technical = label => (label.match(/(?<!\p{L})(?:[A-Z]|FP16|INT8|2:4)(?!\p{L})/gu) ?? []).sort()
  for (const code of languages) {
    await setLanguage(code, null)
    for (const key of ['dlssInt8', 'dlssPreset']) {
      const { choices } = launchFields.find(field => field.key === key)
      for (const [, label] of choices) assert.deepEqual(technical(t(label)), technical(label), code + ' ' + label)
    }
  }
})

// Run just the launcher's formatter with an identity translator. This gives us
// the exact catalog keys used in save notices and search, including numeric
// prefixes such as "1 level down", without booting the launcher.
function titleChoiceLabels(main, settings) {
  const declarations = main.statements.filter(node =>
    (ts.isVariableStatement(node) && node.declarationList.declarations.some(d => d.name.getText() === 'TITLE_CASE')) ||
    (ts.isFunctionDeclaration(node) && node.name?.text === 'formatChoiceLabel'))
  const source = declarations.map(node => node.getText()).join('\n') + '\nformatChoiceLabel'
  const format = runInNewContext(ts.transpileModule(source, {
    compilerOptions: { target: ts.ScriptTarget.ES2022, module: ts.ModuleKind.None },
  }).outputText, { t: text => text })
  return [...settings.matchAll(/\bc\(\s*"([^"]+)",/g)].map(([, value]) => format(value))
}

function requiredMessages() {
  const required = new Set([...advancedGroups, ...Object.values(runtimeHighlights)])
  const stats = new ShaderStats()
  required.add(stats.label)
  stats.compatibility = true
  required.add(stats.label)
  for (const { actions } of keybindGroups) for (const { pad } of actions) required.add(pad)
  for (const { name } of PALETTE_PRESETS) required.add(name)
  for (const { key, choices } of launchFields) {
    for (const [value, label] of choices ?? []) {
      // Language names are autonyms. Only the system default is localized.
      if (key !== 'gameLanguage' || value === 'auto') required.add(label)
    }
  }
  const settings = read('../../crates/larp-game/src/settings.rs')
  for (const file of ['main', 'controls', 'ui', 'palette', 'backend-text', 'mods', 'shaderStats']) {
    const root = ts.createSourceFile(file + '.ts', read('../src/' + file + '.ts'), ts.ScriptTarget.Latest, true)
    if (file === 'main') for (const label of titleChoiceLabels(root, settings)) required.add(label)
    function scan(node) {
      if (ts.isStringLiteralLike(node)) {
        const p = node.parent
        const call = ts.isCallExpression(p) && (
          (['t', 'tx', 'backendText'].includes(p.expression.getText()) && p.arguments[0] === node) ||
          (['renderSwitch', 'renderChoices'].includes(p.expression.getText()) && p.arguments[2] === node) ||
          (p.expression.getText() === 'renderBindingSwitch' && p.arguments.indexOf(node) > 0)
        )
        // Status fields reach backendText later, including conditional path details.
        const expr = ts.isConditionalExpression(p) && p.condition !== node ? p : node
        const prop = expr.parent
        const field = ts.isPropertyAssignment(prop) && prop.initializer === expr &&
          (/^(label|shortLabel|help|description|placeholder|title|offHint|tagline|message|detail)$/.test(prop.name.getText()) ||
            ['TITLE_CASE', 'friendlyDescriptions'].includes(prop.parent.parent.name?.getText()))
        const pathError = ts.isBinaryExpression(p) && p.operatorToken.kind === ts.SyntaxKind.QuestionQuestionToken &&
          p.right === node && ts.isPropertyAccessExpression(p.left) && p.left.name.text === 'reason'
        if (call || field || pathError || (file === 'backend-text' && ts.isArrayLiteralExpression(p))) required.add(node.text)
      }
      ts.forEachChild(node, scan)
    }
    scan(root)
  }
  for (const match of settings.matchAll(/(?:label: |untested\("[^"]+", )"([^"]+)"/g)) required.add(match[1])
  for (const match of read('../src-tauri/src/runtimes.rs').matchAll(/detail: "([^"]+)"/g)) required.add(match[1])
  // Native diagnostics and status messages that reach the UI without a frontend literal.
  const nativeSources = ['main', 'process', 'runtimes', 'pcsetup', 'save_import', 'bindings', 'config']
    .map(name => read('../src-tauri/src/' + name + '.rs')).join('\n')
  for (const message of [
    "The driver's shader heap is raised for vodka.exe (fewer 0x887A0005 device resets).",
    "Missing shader-replace folder next to vodka.exe. Extract the full vodka-win64.zip archive (including shader-replace) into one folder.",
    "Downloading official archive",
    "Verifying archive files",
    "Installing verified files",
    "Another launcher operation is in progress",
    "Stop the current operation before importing saves.",
    "Choose 1 to 8 shader threads or leave blank for Auto.",
    "Choose Default, 2×, 4×, 8× or 16× for anisotropic filtering.",
    "Choose a save folder separate from the current VODKA saves.",
    "Backup already exists. Please retry the import.",
    "bindings.ini changed outside the launcher. Your changes were not saved. Reload the file and try again.",
    "LLVM aborted after an invalid cast (0xC0000409). Include launcher.log in your report.",
    "Game breakpoint at +0x19f4f58 (0x80000003). The 3840×2160 mode in the log is fixed and can differ from your output resolution. Include launcher.log and crashes.log in your report.",
    "Game breakpoint at +0x56a2afd (0x80000003). Try turning off Ultrawide in Graphics and restarting the game.",
    gpuDetailsOff,
    "AMD shader compiler crashed (0xC0000005). Update your Radeon driver. If it happens again, share launcher.log.",
    "Crash (0xC0000005 in AMD shader compiler): Update your AMD Radeon driver, try Series S, and share launcher.log if the crash repeats.",
  ]) {
    assert.ok(nativeSources.includes(JSON.stringify(message)), 'Native message changed: ' + message)
    required.add(message)
  }
  const processSource = read('../src-tauri/src/process.rs')
  for (const [, message] of processSource.matchAll(/output\.message\("([^"]+)"\)/g)) required.add(message)
  // Completion notices also arrive over IPC, assembled from the process kind.
  const completion = processSource.match(/let message = if active\.cancelled\b(.*?)output\.note\(&message\)/s)[1]
  for (const [, message] of completion.matchAll(/"([^"]+)"\.into\(\)/g)) required.add(message)
  const finished = completion.match(/format!\("([^"]+)", kind\.label\(\)\)/)[1]
  const kindLabels = processSource.match(/fn label\(self\).*?match self \{([^}]+)}/s)[1]
  for (const [, label] of kindLabels.matchAll(/Self::\w+ => "([^"]+)"/g)) required.add(finished.replace('{}', label))
  const brands = /^(?:Xbox|PlayStation|DLSS|XeSS|FSR|RCAS|CAS|NVIDIA Reflex|VODKA|HDR10|Series [XS]|USB|LS\+RS|[LR][SBT]|[A-Z]|MB|GB|MiB|GiB|vodka\.exe)$/
  return [...required].filter(key => /[a-z]/i.test(key) && !brands.test(key))
}

test('startup recovery renders localized notices and opens only the relevant destination', async () => {
  const breakpoints = [...read('../src-tauri/src/process.rs').matchAll(/"(Game breakpoint at [^"]+)"/g)]
    .map(match => match[1])
  const main = ts.createSourceFile('main.ts', read('../src/main.ts'), ts.ScriptTarget.Latest, true)
  const names = ['refineFailureNotice', 'setNotice', 'renderNotice', 'runAction', 'selectTab', 'refreshRuntimes', 'pickPath', 'wireEvents']
  const functions = main.statements.filter(node => ts.isFunctionDeclaration(node) && names.includes(node.name?.text))
  const calls = []
  const canvas = { scrollTop: 800 }
  let reveals = 0
  const host = {
    classList: { toggle() {} },
    scrollIntoView({ block }) { assert.equal(block, 'nearest'); reveals++; canvas.scrollTop = 0 },
  }
  const handlers = {}, capture = {}
  class Element {
    closest(selector) {
      if (selector === 'button' || selector.includes('#notice button')) return this.button
      return null
    }
  }
  const state = {
    Element, capturedButton: null, drawSettingsTabContent() {}, settingsTab: "keybinds", refreshSetup() {},
    app: { addEventListener(type, handler) { handlers[type] = handler } },
    document: { addEventListener(type, handler) { capture[type] = handler } },
    window: { addEventListener() {}, setInterval() {} },
    mouseButtonToToken: () => 'Mouse1', domKeyToToken: event => event.key,
    commitCapturedKey: token => calls.push(['binding', token]),
    t, esc, backendText, tx: (...args) => esc(t(...args)), icons: {}, notice: undefined,
    setupChecks: [{ fix: true }], isBulkSetupFix: () => true,
    config: { paths: { gameDir: 'F:/old', larpExe: 'F:/vodka.exe' } },
    pathFields: [{ key: 'gameDir', label: 'Game Folder' }], updateInstalling: false, updateRevision: 0,
    tab: 'Play', capturingBind: {}, runtimeBusy: false, runtimeRequest: 0, renderPane() {},
    el(id) {
      if (id === 'notice') return host
      if (id === 'canvas') return canvas
      if (id === 'package-agility') return { scrollIntoView: () => calls.push(id) }
      if (id.startsWith('tab-')) return { focus: () => calls.push(id) }
    },
    async invoke(command) { calls.push(command); return [] },
    async open(options) {
      assert.equal(options.directory, true)
      assert.equal(options.defaultPath, 'F:/old')
      calls.push('picker')
      return state.selection
    },
    async changePath(key, path) { calls.push([key, path]) },
  }
  runInNewContext(ts.transpileModule(functions.map(node => node.getText()).join('\n'), {
    compilerOptions: { target: ts.ScriptTarget.ES2022, module: ts.ModuleKind.None },
  }).outputText, state)
  const show = startupError => {
    const { text, actions } = state.refineFailureNotice({ startupError, message: 'original diagnostic' })
    state.setNotice(text, true, actions)
    assert.equal(actions.length, 2)
    assert.equal(actions[0].primary, true)
    assert.equal(actions[1].action, 'open-logs')
    assert.notEqual(backendText(text), text)
    assert.ok(host.innerHTML.includes(esc(backendText(text))))
    for (const { label } of actions) assert.ok(host.innerHTML.includes(esc(t(label))))
    return host.innerHTML.match(/class="btn sm primary" data-action="([^"]+)"/)[1]
  }
  for (const code of languages) {
    await setLanguage(code, null)
    assert.equal(show('agility'), 'notice-open-runtimes')
    assert.match(host.innerHTML, /0x887E0003/)
    assert.notEqual(t('Open Runtimes'), 'Open Runtimes')
    assert.equal(show('gameBuild'), 'notice-pick-game')
    assert.match(host.innerHTML, /game_scarlett_master\.exe/)
    assert.equal(show('gameImage'), 'notice-pick-game')
    assert.match(host.innerHTML, /998/)
    assert.match(host.innerHTML, /game_scarlett_master\.exe/)
    for (const [site, expected] of [
      ['+0x19f4f58', ['open-logs']],
      ['+0x56a2afd', ['notice-open-graphics', 'open-logs']],
    ]) {
      const message = breakpoints.find(text => text.includes(site))
      assert.ok(message, site)
      const { text, actions } = state.refineFailureNotice({ message })
      assert.deepEqual(Array.from(actions, item => item.action), expected)
      assert.notEqual(backendText(text), message)
      assert.ok(backendText(text).includes(site))
      assert.ok(backendText(text).includes('0x80000003'))
    }
  }
  assert.deepEqual(calls, [])
  state.wireEvents()
  for (const key of [null, 'Enter', ' ']) {
    for (const failure of ['agility', 'gameBuild', 'gameImage']) {
      state.tab = 'Settings'
      state.capturingBind = { action: 'jump', index: 0 }
      canvas.scrollTop = 800
      const previous = reveals
      const action = show(failure)
      assert.equal(canvas.scrollTop, 0)
      const before = state.notice
      canvas.scrollTop = 120
      show(failure)
      state.renderNotice()
      assert.equal(reveals, previous + 1)
      assert.equal(canvas.scrollTop, 120)
      assert.deepEqual(calls, [])
      const button = Object.assign(new Element(), { dataset: { action } })
      button.button = button
      const target = key ? button : Object.assign(new Element(), { button }) // nested label
      const event = {
        target, button: 0, detail: key ? 0 : 1, key,
        preventDefault: () => assert.fail('blocked notice action'),
        stopPropagation: () => assert.fail('swallowed notice action'),
      }
      capture[key ? 'keydown' : 'mousedown'](event)
      capture.click(event)
      await handlers.click(event)
      assert.equal(state.capturingBind, null)
      assert.equal(state.notice, before)
      if (failure === 'agility') {
        assert.equal(state.tab, 'Runtimes')
        assert.deepEqual(calls.splice(0), ['runtime_status', 'tab-Runtimes', 'package-agility'])
      } else {
        assert.deepEqual(calls.splice(0), ['picker'])
      }
    }
  }
  for (const action of ['notice-open-setup', 'notice-open-graphics']) {
    state.tab = 'Settings'
    state.settingsTab = 'keybinds'
    state.capturingBind = { action: 'jump', index: 0 }
    const button = Object.assign(new Element(), { dataset: { action } })
    button.button = button
    const event = { target: button, button: 0, detail: 1 }
    capture.mousedown(event)
    capture.click(event)
    await handlers.click(event)
    capture.mousedown({ target: new Element(), button: 0, preventDefault: () => assert.fail('hidden capture') })
    assert.equal(state.capturingBind, null)
    assert.deepEqual(calls.splice(0), action === 'notice-open-setup' ? ['tab-Setup'] : [])
  }
  state.selection = 'F:/supported'
  await state.runAction(show('gameBuild'))
  await state.runAction(state.notice.actions[1].action)
  assert.deepEqual(calls, ['picker', ['gameDir', 'F:/supported'], 'open_logs'])
  for (const message of ['Play ended with exit code 1', 'internal VODKA error: 0x887E0003', 'D3D12 XDXR Error:']) {
    const result = state.refineFailureNotice({ message, startupError: null })
    assert.equal(result.text, message)
    assert.ok(result.actions.every(a => !['notice-open-runtimes', 'notice-pick-game'].includes(a.action)))
  }
})

test('a GPU removal without diagnostics links to the existing switch without enabling it', async () => {
  const main = ts.createSourceFile('main.ts', read('../src/main.ts'), ts.ScriptTarget.Latest, true)
  const functions = main.statements.filter(node => ts.isFunctionDeclaration(node) &&
    ['refineFailureNotice', 'runAction', 'selectTab'].includes(node.name?.text))
  const filter = { value: 'unrelated' }
  const switchId = 'option-gpuCrashDiagnostics'
  assert.ok(advancedEngineFields.includes('gpuCrashDiagnostics'))
  assert.ok(renderSwitch('option', 'gpuCrashDiagnostics', 'GPU crash details', false).includes('id="' + switchId + '"'))
  let focused = 0
  const option = { checked: false, focus() { focused++ }, closest() {} }
  const state = {
    t, backendText, tab: 'Play', settingsTab: 'game', search: filter.value, capturingBind: null, notice: undefined,
    setupChecks: [{ title: 'GPU', fix: true }], isBulkSetupFix: () => true,
    drawSettingsTabContent() {}, renderPane() {}, refreshSettings() {},
    el(id) {
      if (state.tab !== 'Settings' || state.settingsTab !== 'advanced') return
      if (id === 'setting-search') return filter
      if (id === switchId && !state.search) return option
    },
  }
  runInNewContext(ts.transpileModule(functions.map(node => node.getText()).join('\n'), {
    compilerOptions: { target: ts.ScriptTarget.ES2022, module: ts.ModuleKind.None },
  }).outputText, state)
  const notice = (message, gpuDeviceReason = null) => state.refineFailureNotice({ message, gpuDeviceReason, startupError: null })
  for (const code of languages) {
    await setLanguage(code, null)
    const { text, actions } = notice(gpuDetailsOff)
    assert.deepEqual(Array.from(actions, a => a.action), ['notice-open-gpu-diagnostics', 'notice-open-setup', 'open-logs'])
    assert.notEqual(backendText(text), gpuDetailsOff)
    assert.match(backendText(text), /0x887A0005/)
    assert.match(backendText(text), /launcher\.log/)
    for (const reason of ['DXGI_ERROR_DEVICE_HUNG (0x887A0006)', 'DXGI_ERROR_DEVICE_RESET (0x887A0007)']) {
      const specific = notice('GPU failure (0x887A0005). Check the driver.', reason)
      assert.ok(specific.text.includes(t('GPU failure (0x{0})', '887A0005')))
      assert.ok(specific.text.includes(reason))
      assert.ok(specific.text.includes(t('Direct3D reported {0}.', reason)))
      assert.deepEqual(Array.from(specific.actions, a => a.action), ['setup-apply-all', 'notice-open-setup', 'open-logs'])
      const off = notice(gpuDetailsOff, reason)
      assert.ok(off.text.includes(reason) && off.text.includes(backendText(gpuDetailsOff)))
      assert.equal(off.actions[0].action, 'notice-open-gpu-diagnostics')
    }
  }
  for (const raw of ['GPU failure (0x887A0005). Check the driver.', 'internal VODKA error: ' + gpuDetailsOff]) {
    assert.ok(notice(raw).actions.every(a => a.action !== 'notice-open-gpu-diagnostics'))
  }
  state.setupChecks = []
  const { actions } = notice(gpuDetailsOff)
  assert.deepEqual(Array.from(actions, a => a.action), ['notice-open-gpu-diagnostics', 'open-logs'])
  await state.runAction(actions[0].action)
  assert.equal(focused, 1)
  state.capturingBind = { action: 'jump' }
  state.search = 'unrelated'
  await state.runAction(actions[0].action)
  assert.equal(focused, 2)
  assert.equal(filter.value, '')
  assert.equal(state.capturingBind, null)
  assert.equal(option.checked, false)
})

test('save import results and option changes render localized, escaped labels', async () => {
  const main = ts.createSourceFile('main.ts', read('../src/main.ts'), ts.ScriptTarget.Latest, true)
  const functions = main.statements.filter(node => ts.isFunctionDeclaration(node) &&
    ['renderSaves', 'setLaunchOptionValue', 'launchChoiceLabel'].includes(node.name?.text))
  const source = functions.map(node => node.getText()).join('\n') + '\n;({ renderSaves, setLaunchOptionValue })'
  const path = 'F:/Old & new'
  const setupResults = {}
  const config = { paths: { dataDir: 'F:/Current' }, launch: {} }
  let notice
  const { renderSaves, setLaunchOptionValue } = runInNewContext(ts.transpileModule(source, {
    compilerOptions: { target: ts.ScriptTarget.ES2022, module: ts.ModuleKind.None },
  }).outputText, {
    config, launchFields, getLanguage, t, esc, backendText, tx: (...args) => esc(t(...args)),
    icons: {}, saveSources: [{ label: 'Backup', dataDir: path, slots: 1 }], setupResults, setupBusy: false,
    saveConfig: async text => { notice = text }, refreshSettingsViewPreservingFocus() {},
  })
  const field = launchFields.find(f => f.key === 'dlssInt8')
  const preset = field.choices.find(([id]) => id === 'm-perf')[1]
  for (const code of languages) {
    await setLanguage(code, null)
    setLaunchOptionValue('dlssInt8', 'm-perf')
    assert.equal(config.launch.dlssInt8, 'm-perf')
    assert.equal(notice, t(field.label) + ': ' + t(preset), code)
    const imported = t('Imported {0} save files.', '3')
    for (const [raw, expected] of [
      ['Imported 3 save files.', imported],
      ['Imported 3 save files. Your previous VODKA saves were kept in ' + path + '.',
        imported + t(' Your previous VODKA saves were kept in {0}.', path)],
      ['No story saves in ' + path, t('No story saves in {0}', path)],
      ['Unusable save containers: Player, SARC0000. Choose another backup.',
        t('Unusable save containers: {0}. Choose another backup.', 'Player, SARC0000')],
    ]) {
      setupResults['saves:' + JSON.stringify([config.paths.dataDir, path])] = raw
      assert.ok(renderSaves().includes('<p class="runtime-files-note">' + esc(expected) + '</p>'), code + ' ' + raw)
    }
  }
})

test('trigger hints keep the correct pressure shortcuts in every language', async () => {
  const actions = keybindGroups.flatMap(group => group.actions)
  for (const code of ['en', ...languages]) {
    await setLanguage(code, null)
    for (const [key, hold, digits] of [['LT', 'U', '7/8'], ['RT', 'O', '9/0']]) {
      const { description } = actions.find(action => action.key === key)
      const hint = t(description)
      if (code !== 'en') assert.notEqual(hint, description, code + ' ' + key)
      assert.match(hint, /50\s*%|%50/, code + ' ' + key)
      const shortcuts = hint.match(/\b[UO]\b|\d\/\d|RightStickMouse|Alt/g)
      assert.deepEqual(new Set(shortcuts), new Set([hold, digits, 'RightStickMouse', 'Alt']), code + ' ' + key)
    }
  }
})

test('aircraft bindings match F10 defaults and have translated controls', async () => {
  const runtime = read('../../crates/larp-hle/src/modules/gameinput/mnk.rs').replaceAll('\r\n', '\n')
  const aircraft = keybindGroups.find(group => group.title === 'Vehicles & Aircraft').actions
  for (const [key, pad, binding] of [
    ['AircraftPitchForward', 'LS Up', 'Shift'],
    ['AircraftPitchBack', 'LS Down', 'Ctrl'],
    ['AircraftGear', 'LS', 'G'],
  ]) {
    const rows = aircraft.filter(action => action.key === key)
    assert.equal(rows.length, 1, key)
    const [row] = rows
    assert.equal(row.pad, pad)
    const control = runtime.split('\n').find(line => line.includes('ControlMeta { key: "' + key + '"'))
    assert.ok(control?.includes('default_text: "' + binding + '"'), key)
    assert.ok(control.includes(row.description), key)
    assert.ok(runtime.includes('\n' + key + ' = ' + binding + '\n'), key)
    for (const code of languages) {
      const catalog = (await import('../src/locales/' + code + '.ts')).default
      for (const text of [row.label, row.description]) {
        assert.ok(catalog[text]?.trim() && catalog[text] !== text, code + ' ' + key)
      }
    }
  }
})

test('PC Setup localizes low driver cache space alongside RAM and project cache details', async () => {
  const warning = 'Only {0} GB free on {1}, where your graphics driver may cache shaders. Keep at least 10 GB free.'
  const project = 'Only {0} GB free on the shader cache drive: keep at least 20 GB free.'
  for (const code of ['en', ...languages]) {
    await setLanguage(code, null)
    if (code !== 'en') assert.notEqual(t(warning), warning, code)
    for (const location of ['C:', '%LOCALAPPDATA%\\NVIDIA\\DXCache', '%LOCALAPPDATA%\\AMD\\DxcCache', '%LOCALAPPDATA%\\D3DSCache']) {
      const source = warning.replace('{0}', '4').replace('{1}', location)
      const translated = t(warning, '4', location)
      assert.equal(backendText(source), translated, code)
      for (const suffix of [project, '{0} GB free on the shader cache drive.']) {
        assert.equal(
          backendText('32 GB RAM. ' + source + ' ' + suffix.replace('{0}', '15')),
          [t('{0} GB RAM.', '32'), translated, t(suffix, '15')].join(' '),
          code,
        )
      }
    }
  }
})

test('catalogs cover launcher controls, messages and runtime descriptions', async () => {
  const required = requiredMessages()
  const tokens = text => (text.match(/\{\d+\}|<\/?[a-z]+>/gi) ?? []).sort()
  for (const code of languages) {
    const catalog = (await import('../src/locales/' + code + '.ts')).default
    assert.deepEqual(required.filter(key => !Object.hasOwn(catalog, key) || !catalog[key].trim()), [], code)
    for (const [source, text] of Object.entries(catalog)) {
      assert.deepEqual(tokens(text), tokens(source), code + ' ' + source)
    }
    await setLanguage(code, null)
    assert.equal(t('Play'), catalog.Play)
    assert.equal(backendText('containers   scanning for shaders (files scanned: 9, unique shaders: 7, processed: 4)'),
      t('{0} files scanned · {1} shaders found · {2} processed', '9', '7', '4'))
    assert.equal(backendText('Headlights accepts only one key. Remove extra bindings before saving.'),
      t('{0}: {1}', 'Headlights', t('Keep only one key for this action.')), code)
    assert.ok(backendText('Custom, up to 42 GB.').includes('42'))
    assert.notEqual(backendText('Custom, up to 42 GB.'), 'Custom, up to 42 GB.')
    assert.notEqual(backendText('The cache folder does not exist yet. Prepare shaders first.'), 'The cache folder does not exist yet. Prepare shaders first.')
    assert.notEqual(backendText('The game could not read packs.rpf. Verify your game files and try again.'), 'The game could not read packs.rpf. Verify your game files and try again.')
    assert.equal(backendText('untouched diagnostic 0x1234'), 'untouched diagnostic 0x1234')
    for (const reason of ['Certificate verification failed.', 'DNS lookup failed.', 'Connection timed out.',
      'Network request failed.', 'Connection failed.', 'HTTP error 503.']) {
      const message = backendText('Could not download SDL3 3.4.20. ' + reason)
      assert.ok(message.includes('SDL3 3.4.20') && !message.includes(reason), code + ' ' + message)
      if (reason.startsWith('HTTP')) assert.ok(message.includes('503'))
    }
  }
})

test('key capture distinguishes numpad digits and respects layout letters', () => {
  const file = ts.createSourceFile('main.ts', read('../src/main.ts'), ts.ScriptTarget.Latest, true)
  const capture = file.statements.find(node => ts.isFunctionDeclaration(node) && node.name?.text === 'domKeyToToken')
  const token = runInNewContext(ts.transpileModule(capture.getText(file) + '\ndomKeyToToken', {
    compilerOptions: { target: ts.ScriptTarget.ES2022, module: ts.ModuleKind.None },
  }).outputText)
  for (const [code, key, expected] of [
    ['Numpad8', '8', 'Num8'], ['Numpad2', '2', 'Num2'], ['Numpad8', 'ArrowUp', 'Num8'],
    ['Digit8', '8', '8'], ['Digit2', 'é', '2'], ['KeyQ', 'a', 'A'], ['KeyA', 'Q', 'Q'],
    ['KeyW', 'ц', 'W'], ['NumpadEnter', 'Enter', 'Enter'],
  ]) assert.equal(token({ code, key }), expected, code)
})
