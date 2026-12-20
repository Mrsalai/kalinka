import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import test from 'node:test'
import { amdNeuralRenderingCard, amdNeuralRenderingProblems, amdNeuralRenderingUpscaler } from '../src/runtimePlan.ts'

const radeon = arch => ({ vendorId: 0x1002, arch, gpu: 'AMD Radeon RX' })
const files = { library: true, extractor: true, model: true, supportedDlls: ['310.9.16', '310.8.0'] }
const verified = { id: 'amd-nr', status: 'Verified' }

test('AMD neural rendering runs on RX 7000/9000 after FSR, XeSS or Auto only', () => {
  assert.ok(amdNeuralRenderingCard(radeon('rdna3')) && amdNeuralRenderingCard(radeon('rdna4')))
  assert.ok(!amdNeuralRenderingCard(radeon('rdna2')) && !amdNeuralRenderingCard({ vendorId: 0x10de, arch: 'ada' }))
  assert.ok(!amdNeuralRenderingCard(undefined))
  assert.deepEqual(['default', 'fsr', 'xess', 'dlss', 'off'].map(amdNeuralRenderingUpscaler), [true, true, true, false, false])
})

test('the Play check names each missing part once and nothing when all is there', () => {
  const keys = (...args) => amdNeuralRenderingProblems(...args).map(([key]) => key)
  assert.deepEqual(amdNeuralRenderingProblems(radeon('rdna4'), 'fsr', verified, files), [])
  assert.deepEqual(keys(radeon('rdna2'), 'dlss', verified, files), [
    'Needs an AMD Radeon RX 7000 or RX 9000 card.', 'Choose FSR, XeSS or Auto as the upscaler.'])
  assert.deepEqual(keys(radeon('rdna3'), 'xess', undefined, undefined), ['Install Neural Rendering for AMD in System → Runtimes.'])
  assert.deepEqual(keys(radeon('rdna3'), 'xess', { ...verified, status: 'Missing' }, { ...files, library: false, model: false }), [
    'Install Neural Rendering for AMD in System → Runtimes.',
    'No model yet. Extract it from your own nvngx_dlssnr.dll ({0}). Nothing from NVIDIA is downloaded.'])
  assert.deepEqual(keys(radeon('rdna3'), 'default', { ...verified, status: 'Installed' }, files), [
    'Neural Rendering for AMD does not match this VODKA version. Install it again in System → Runtimes.'])
  const [[, versions]] = amdNeuralRenderingProblems(radeon('rdna3'), 'fsr', verified, { ...files, model: false })
  assert.equal(versions, '310.9.16, 310.8.0')
})

test('every AMD neural rendering string is used and translated in all 13 locales', async () => {
  const read = file => readFileSync(new URL(file, import.meta.url), 'utf8')
  const source = ['../src/amd-nr.ts', '../src/runtimePlan.ts', '../src/render.ts'].map(read).join('\n')
  const keys = [
    'Experimental AI lighting on RX 7000 and RX 9000, after FSR or XeSS. Uses a lot of performance and VRAM.',
    'Needs an AMD Radeon RX 7000 or RX 9000 card.',
    'Choose FSR, XeSS or Auto as the upscaler.',
    'Install Neural Rendering for AMD in System → Runtimes.',
    'Neural Rendering for AMD does not match this VODKA version. Install it again in System → Runtimes.',
    'No model yet. Extract it from your own nvngx_dlssnr.dll ({0}). Nothing from NVIDIA is downloaded.',
    'Extract model…', 'Choose your nvngx_dlssnr.dll', 'Model extracted.', 'Neural Rendering will not run',
    'Neural Rendering is on, but it will not run:', 'The game still starts, without Neural Rendering.', 'Play anyway',
  ]
  const codes = ['ar', 'de', 'es', 'fr', 'it', 'ja', 'ko', 'pl', 'pt-BR', 'ru', 'tr', 'zh-CN', 'zh-TW']
  for (const key of keys) assert.ok(source.includes(`'${key}'`), 'unused ' + key)
  for (const code of codes) {
    const catalog = (await import('../src/locales/' + code + '.ts')).default
    for (const key of keys) {
      assert.ok(catalog[key]?.trim(), code + ' missing ' + key)
      assert.notEqual(catalog[key], key, code + ' untranslated ' + key)
      if (key.includes('{0}')) assert.ok(catalog[key].includes('{0}'), code + ' drops {0}')
    }
  }
})
