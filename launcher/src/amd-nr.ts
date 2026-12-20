// Neural rendering on Radeon RX 7000/9000 (amd_nr.rs): the model the player extracts from their own
// nvngx_dlssnr.dll, and the check before Play. Adapted from VGLALALA/vodka-rdna (ca7b525).
import { invoke } from '@tauri-apps/api/core'
import { open } from '@tauri-apps/plugin-dialog'
import { confirmAction } from './confirm'
import { icons } from './controls'
import { setNotice } from './feedback'
import { t } from './i18n'
import { isBusyProcess, settingValue, tx } from './render'
import { AMD_NR_PACKAGE, amdNeuralRenderingCard, amdNeuralRenderingProblems, vendor } from './runtimePlan'
import { state } from './state'
import { esc } from './ui'
import { views } from './views'

/** Neural rendering is on for an AMD card on Windows: the checks below apply. */
function amdNeuralRenderingWanted(): boolean {
  return vendor(state.hardware) === 'amd' && !state.config.linux && settingValue('neural_rendering') === 'on'
}

export async function refreshAmdNrStatus(redraw = false): Promise<void> {
  const larpExe = state.config?.paths.larpExe
  if (!larpExe || vendor(state.hardware) !== 'amd') {
    state.amdNrStatus = undefined
    return
  }
  try {
    state.amdNrStatus = await invoke<typeof state.amdNrStatus>('amd_nr_status', { larpExe })
  } catch {
    state.amdNrStatus = undefined
  }
  if (redraw && state.tab === 'Settings' && state.settingsTab === 'graphics') views.drawSettingsTabContent()
}

export async function extractAmdNrModel(): Promise<void> {
  const picked = await open({
    title: t('Choose your nvngx_dlssnr.dll'),
    multiple: false,
    filters: [{ name: 'nvngx_dlssnr.dll', extensions: ['dll'] }],
  })
  if (typeof picked !== 'string') return
  try {
    await invoke<string>('extract_amd_nr_model', { larpExe: state.config.paths.larpExe, dll: picked })
    setNotice(t('Model extracted.'))
  } catch (error) {
    setNotice(error, true)
  } finally {
    await refreshAmdNrStatus()
    views.drawSettingsTabContent()
  }
}

/** Graphics inspector: the library is in place but the model is not made yet. */
export function renderAmdNrModelCallout(): string {
  const files = state.amdNrStatus
  if (!amdNeuralRenderingWanted() || !amdNeuralRenderingCard(state.hardware) || !files?.library || files.model) return ''
  const disabled = !files.extractor || state.runtimeBusy || isBusyProcess() || state.updateInstalling
  return `
    <div class="callout" role="note">
      <div class="callout-body">
        <span class="callout-icon">${icons.info}</span>
        <p class="callout-text">${tx('No model yet. Extract it from your own nvngx_dlssnr.dll ({0}). Nothing from NVIDIA is downloaded.',
          files.supportedDlls.join(', '))}</p>
      </div>
      <div class="callout-actions">
        <button type="button" class="btn sm primary" data-action="amd-nr-extract"${disabled ? ' disabled' : ''}>
          ${icons.upload}<span>${tx('Extract model…')}</span>
        </button>
      </div>
    </div>`
}

/** Before Play: false cancels the launch. The game can still start without neural rendering. */
export async function confirmAmdNeuralRendering(): Promise<boolean> {
  if (!amdNeuralRenderingWanted()) return true
  await refreshAmdNrStatus()
  const pkg = state.packages.find(item => item.id === AMD_NR_PACKAGE)
  const problems = amdNeuralRenderingProblems(state.hardware, settingValue('upscaler'), pkg, state.amdNrStatus)
  if (!problems.length) return true
  const body = `<p>${tx('Neural Rendering is on, but it will not run:')}</p>
    <ul>${problems.map(([key, ...args]) => `<li>${esc(t(key, ...args))}</li>`).join('')}</ul>
    <p>${tx('The game still starts, without Neural Rendering.')}</p>`
  return confirmAction(t('Neural Rendering will not run'), body, t('Play anyway'))
}
