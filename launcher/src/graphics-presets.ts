import { advancedEngineFields, graphicsTabFields, monitorResolutionChoice, postfxFields, upscalingTabFields, worldFields } from './controls'
import { t } from './i18n'
import { flushSettingWrites, saveConfig } from './persistence'
import { formatChoiceLabel, isNvidiaGpu, settingValue } from './render'
import { state } from './state'
import { type LaunchOptions, type Values } from './types'
import { views } from './views'

type GraphicsPreset = {
  launch: Partial<LaunchOptions>
  settings: Values
}

const profiles = [
  { id: 'performance', label: 'Performance', console: 'series-s', mode: 'performance', texture: '1 level down', draw: '80%', density: '65%', blur: 'off' },
  { id: 'balanced', label: 'Balanced', console: 'series-s', mode: 'quality', texture: 'full', draw: '100%', density: '100%', blur: 'default' },
  { id: 'quality', label: 'Quality', console: 'series-x', mode: 'native', texture: 'full', draw: '125%', density: '100%', blur: 'default' },
]

// PS5 Pro preset, ported from larp-more-better's launcher preset
// `bin/presets/launcher/PS5 Pro.ini` (GPL-3.0; also in its
// `launcher/compat/v0.6/quality.json`). Upstream runs it on the Series X
// title configuration (`_console = x`) with monitor-native resolution,
// uncapped FPS and DLSS Ray Reconstruction. Vodka has no unlimited frame
// cap, so `frame_rate` maps to its highest choice (60), and `dlss-rr`
// becomes DLSS plus Ray Reconstruction on. Keys Vodka does not define
// (`rr_mode`, `rr_preset`, `texture_bias`, `exposure`, `vram_limit`) and
// launcher-only upstream toggles with no Vodka field are left out.
const ps5ProSettings: Values = {
  frame_rate: '60', desired_fps: '30', sync_interval: 'default',
  upscaler: 'dlss', upscaler_mode: 'quality', ray_reconstruction: 'on',
  upscaler_sharpening: 'off', frame_generation: '2x', frame_generator: 'dlss',
  reflex: 'boost', texture_detail: 'default', first_person: 'off',
  scaling_mode: '1/1', taa: 'default', motion_blur: 'on',
  motion_blur_limit: 'default', motion_blur_scale: 'default', gamma: 'default',
  graphics_quality_preset: 'default', lighting_quality: 'high',
  particle_quality: 'high', subsurface_scatter_quality: 'high',
  tessellation: 'high', texture_quality: 'high', volumetrics_quality: 'medium',
  water_quality: 'high', async_compute_enabled: 'off',
  alpha_transmission: 'default', damage_models_enabled: 'on',
  decal_quality: 'high', decoration_resolution_shift: '0',
  deepsurface_quality: 'high', fur_display_quality: 'high',
  grass_lod: 'default', hair_gpu_memory_budget: 'high',
  hair_simulation_quality: 'high', lod_scale: 'default',
  tex_lod_scale_global: 'default', tex_lod_scale_mat_high: 'default',
  tex_lod_scale_mat_med: 'default', tex_lod_scale_mat_low: 'default',
  tex_lod_scale_buildings: 'default', tex_lod_scale_objects: 'default',
  tex_lod_scale_hd: 'default', tex_lod_scale_orphan_hd: 'default',
  tex_lod_scale_lod: 'default', tex_lod_scale_slod1: 'default',
  tex_lod_scale_slod2: 'default', tex_lod_scale_slod3: 'default',
  tex_lod_scale_slod4: 'default', small_cull_threshold: 'default',
  max_tex_upgrades_per_frame: 'default', texture_streaming_quality: 'medium',
  lens_flares_screen_res_div_exponent: 'default',
  ped_max_texture_quality: 'high', ped_prop_max_texture_quality: 'high',
  pom_quality: 'high', shadow_alpha_shadow_quality: 'high',
  shadow_alpha_tinted_shadows: 'on', shadow_grass_shadows: 'high',
  shadow_long_shadows: 'on', shadow_particle_shadows: 'on',
  sharpen_intensity: 'default', ssro_sample_count: 'default',
  transfer_queues_enabled: 'default', tree_quality: 'default',
  tree_tessellation_enabled: 'off', imposter_quality: 'default',
  vehicle_lod_bias: 'default', vehicle_max_texture_quality: 'ultra',
  vehicle_hd_count: '2', volumetrics_lighting_quality: 'medium',
  volumetrics_raymarch_resolution_unclamped: 'on',
  water_lighting_quality: 'high', water_reflection_res_x: 'default',
  water_reflection_res_y: 'default', water_reflection_ssr: 'default',
  water_simulation_quality: 'high', water_surface_wave_sim_quality: 'high',
  water_tessellation_quality: 'default', weapon_max_texture_quality: 'medium',
  world_height_shadow_quality: 'default', map_msaa: 'on', vrs_enabled: 'off',
  timecycle_quality: 'medium', manual_mip_bias: 'default',
  bvh_quality: 'ultra', rt_directional_shadows: 'low',
  rt_local_shadows: 'default', rt_lod_light_shadows: 'on', rt_dynamic_shadows: 'on',
  global_illumination_quality: 'high', reflection_quality: 'high',
  mirror_quality: 'high', directional_shadow_quality: 'high',
  local_shadow_quality: 'high', shadow_soft_shadows: 'high',
  directional_screen_space_shadow_quality: '2',
}

function presetOverrides(): [string, string][] {
  const pins = state.config.linux?.pins
  if (!pins) return []
  return (['upscaler', 'upscaler_mode', 'frame_generation'] as const)
    .flatMap(key => pins[key] ? [[key, pins[key]]] : [])
}

function upscalingPreset(nvidia: boolean, mode: string): GraphicsPreset {
  const provider = nvidia ? 'dlss' : 'fsr'
  const settings: Values = {
    upscaler: provider, upscaler_mode: mode, frame_generator: provider, frame_generation: '2x',
  }
  // Compute the writable subset once. Matching, preview and apply must agree.
  for (const [key] of presetOverrides()) delete settings[key]
  if (nvidia) settings.reflex = 'on'
  return { launch: nvidia ? { useMfgUnlocker: true } : {}, settings }
}

function graphicsPresets() {
  const nvidia = isNvidiaGpu()
  return profiles.map(profile => {
    const { launch, settings } = upscalingPreset(nvidia, profile.mode)
    launch.console = profile.console
    Object.assign(settings, {
      texture_detail: profile.texture, draw_scale: profile.draw, crowd_density: profile.density,
      traffic_density: profile.density, motion_blur: profile.blur, depth_of_field: profile.blur,
    })
    const mode = profile.mode === 'native' && !nvidia ? t('Native') : formatChoiceLabel(profile.mode)
    const description = [
      profile.console === 'series-s' ? 'Series S' : 'Series X',
      ...(presetOverrides().length
        ? [upscalingPresetLabel(nvidia, profile.mode)]
        : [t('{0} {1} + {0} FG 2×', nvidia ? 'DLSS' : 'FSR', mode), ...(nvidia ? [t('Reflex and MFG-Unlocker on')] : [])]),
      t('Textures {0}', formatChoiceLabel(profile.texture)),
      t('Draw distance {0}', profile.draw), t('Crowds and traffic {0}', profile.density),
      t('Motion blur and depth of field {0}', formatChoiceLabel(profile.blur)),
    ].join(' · ')
    return { id: profile.id, label: profile.label, description, launch, settings }
  })
}

// Preserve the player's output size, FPS cap and other independent choices.
// Track them alongside the preset so changing any graphics row also clears it.
function graphicsSnapshot(): string {
  return JSON.stringify([...graphicsTabFields, ...postfxFields, ...upscalingTabFields, ...worldFields, ...advancedEngineFields]
    .map(key => key in state.config.launch ? state.config.launch[key as keyof LaunchOptions] : settingValue(key)))
}

const snapshotKey = 'vodka.graphicsPreset'
let snapshot: string | null = null
function matchesPreset({ launch, settings }: GraphicsPreset): boolean {
  if (state.hardwarePending) return false
  if (!snapshot) {
    try { snapshot = localStorage.getItem(snapshotKey) } catch { /* session only */ }
  }
  return (!snapshot || snapshot === graphicsSnapshot()) &&
    Object.entries(launch).every(([key, value]) => state.config.launch[key as keyof LaunchOptions] === value) &&
    Object.entries(settings).every(([key, value]) => settingValue(key) === value)
}

function applyPreset({ launch, settings }: GraphicsPreset, label?: string): void {
  if (Object.keys(launch).length) {
    Object.assign(state.config.launch, launch)
    void saveConfig().catch(() => undefined) // saveConfig reports the error.
  }
  for (const [key, value] of Object.entries(settings)) {
    state.pendingSettingWrites[key] = value
    if (value === 'default') delete state.values[key]
    else state.values[key] = value
  }
  void flushSettingWrites(label)
}

// Selecting the PS5 Pro console profile applies its preset, as switching
// launcher presets does upstream. Pinned runner settings win, as they do
// for the upscaling presets above.
function applyPs5ProPreset(): void {
  if (state.hardwarePending) return
  capturePs5Snapshot()
  const settings: Values = { ...ps5ProSettings }
  for (const [key] of presetOverrides()) delete settings[key]
  // Monitor-native output like upstream, not the fixed 4K class default:
  // on an 8 GB card a 3840x2160 default alone pushes VRAM over budget.
  const monitor = monitorResolutionChoice(state.boot?.monitor, state.definitions?.get('resolution')?.choices ?? [])
  const launch: Partial<LaunchOptions> = {
    console: 'ps5-pro', resolution: monitor ?? 'default', dlssPreset: 'K', weatherFix: true,
  }
  if (isNvidiaGpu()) launch.useMfgUnlocker = true
  applyPreset({ launch, settings }, t('PS5 Pro'))
}

type Ps5Snapshot = {
  settings: Values
  launch: { resolution?: string, dlssPreset?: string, weatherFix?: boolean }
}

const ps5SnapshotKey = 'vodka.ps5ProSnapshot'
let ps5Snapshot: Ps5Snapshot | null = null

function readPs5Snapshot(): Ps5Snapshot | null {
  if (ps5Snapshot) return ps5Snapshot
  try {
    const raw = localStorage.getItem(ps5SnapshotKey)
    if (raw) ps5Snapshot = JSON.parse(raw) as Ps5Snapshot
  } catch { /* session only */ }
  return ps5Snapshot
}

function capturePs5Snapshot(): void {
  // Keep the first snapshot: re-clicking PS5 Pro while already on it must
  // not overwrite what was saved before entering the profile.
  if (readPs5Snapshot()) return
  const settings: Values = {}
  for (const key of Object.keys(ps5ProSettings)) {
    if (key in state.values) settings[key] = state.values[key]
  }
  ps5Snapshot = {
    settings,
    launch: {
      resolution: state.config.launch.resolution,
      dlssPreset: state.config.launch.dlssPreset,
      weatherFix: state.config.launch.weatherFix,
    },
  }
  try { localStorage.setItem(ps5SnapshotKey, JSON.stringify(ps5Snapshot)) } catch { /* session only */ }
}

// Leaving PS5 Pro restores the settings saved before it was applied, like
// the PS5 Pro script's -Undo in skuza-oss/vodka#3738, instead of letting
// the bundle follow the player to Series S or Series X. Without a
// snapshot there is nothing to restore, so the defaults are put back.
function restorePs5ProPreset(): void {
  if (state.hardwarePending) return
  const snapshot = readPs5Snapshot()
  const settings: Values = {}
  for (const key of Object.keys(ps5ProSettings)) settings[key] = snapshot?.settings[key] ?? 'default'
  for (const [key] of presetOverrides()) delete settings[key]
  ps5Snapshot = null
  try { localStorage.removeItem(ps5SnapshotKey) } catch { /* session only */ }
  applyPreset({
    launch: {
      resolution: snapshot?.launch.resolution ?? 'default',
      dlssPreset: snapshot?.launch.dlssPreset ?? 'default',
      weatherFix: snapshot?.launch.weatherFix ?? false,
    },
    settings,
  }, t('PS5 Pro'))
}

function applyGraphicsPreset(id: string): void {
  const preset = graphicsPresets().find(item => item.id === id)
  if (!preset || state.hardwarePending) return
  applyPreset(preset, presetOverrides().length ? preset.description : t(preset.label))
  snapshot = graphicsSnapshot()
  try { localStorage.setItem(snapshotKey, snapshot) } catch { /* session only */ }
  views.refreshSettingsViewPreservingFocus()
}

function upscalingPresetLabel(nvidia: boolean, mode = 'quality'): string {
  const overrides = presetOverrides()
  if (overrides.length) {
    const { settings } = upscalingPreset(nvidia, mode)
    const applied = ['upscaler', 'upscaler_mode', 'frame_generator', 'frame_generation']
      .filter(key => key in settings)
      .map(key => t('{0}: {1}', t(state.definitions.get(key)?.label ?? key), formatChoiceLabel(settings[key])))
    if (nvidia) applied.push(t('Reflex and MFG-Unlocker on'))
    const excluded = overrides.map(([key, value]) =>
      t('{0}: {1}', t(state.definitions.get(key)?.label ?? key), formatChoiceLabel(value)))
    return [...applied, t('Unchanged by preset · {0}', excluded.join(', '))].join(' · ')
  }
  return nvidia ? t('DLSS Quality + DLSS FG 2× + Reflex + MFG-Unlocker') : t('FSR Quality + FSR FG 2×')
}

// The Settings shortcut changes only upscaling and frame generation.
function applyBestPreset(): void {
  if (state.hardwarePending) return
  const nvidia = isNvidiaGpu()
  applyPreset(upscalingPreset(nvidia, 'quality'), upscalingPresetLabel(nvidia))
  views.refreshSettingsViewPreservingFocus()
}

export { applyBestPreset, applyGraphicsPreset, applyPreset, applyPs5ProPreset, graphicsPresets, matchesPreset, presetOverrides, ps5ProSettings, restorePs5ProPreset, upscalingPresetLabel }
