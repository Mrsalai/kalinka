import { invoke } from '@tauri-apps/api/core'
import { open, save } from '@tauri-apps/plugin-dialog'
import { icons } from './controls'
import { setNotice } from './feedback'
import { t } from './i18n'
import { isBusyProcess, el } from './render'
import { state } from './state'
import type { Config, Values } from './types'
import { esc } from './ui'
import { views } from './views'
import { flushSettingWrites } from './persistence'

function profileEditBlocked(): boolean {
  return state.editingProfile || isBusyProcess() || state.runtimeBusy || state.updateInstalling
}

function renderProfileSelect(id: string): string {
  const names = [...new Set(['Default', state.config.active_profile, ...Object.keys(state.config.profiles)])].sort((a, b) => a.localeCompare(b))
  return `<div class="select-wrap">
    <select id="${id}" class="select-native" data-profile-select aria-label="${esc(t('Settings profile'))}">
      ${names.map(name => `<option value="${esc(name)}"${name === state.config.active_profile ? ' selected' : ''}>${esc(name)}</option>`).join('')}
      <option value="">${esc(t('New Profile'))}</option>
    </select>
    <span class="select-chevron" aria-hidden="true">${icons.chevron}</span>
  </div>`
}

function forkDefaultProfile(): boolean {
  if (state.config.active_profile !== 'Default') return false
  const names = Object.keys(state.config.profiles).map(name => name.toLowerCase())
  let index = 1
  while (names.includes(`profile ${index}`)) index++
  state.config.active_profile = `Profile ${index}`
  views.renderPane()
  return true
}

function showProfileEditor(kind: 'create' | 'rename'): void {
  const form = el<HTMLFormElement>('new-profile')
  const input = el<HTMLInputElement>('profile-name')
  if (!form || !input || profileEditBlocked()) return
  form.dataset.kind = kind
  form.hidden = false
  input.value = kind === 'rename' ? state.config.active_profile : ''
  input.focus()
  input.select()
}

type ProfileAction = { kind: 'create' | 'import' | 'rename' | 'select'; name: string } | { kind: 'delete' }

async function editProfile(action: ProfileAction): Promise<void> {
  if (profileEditBlocked()) return
  state.editingProfile = true
  views.updateChrome()
  try {
    await flushSettingWrites(undefined, true)
    await state.configQueue
    const [next, titleSettings] = await invoke<[Config, Values]>('edit_profile', { config: state.config, action })
    state.settingsRequest++
    state.config = next
    state.values = titleSettings
    views.renderPane()
  } catch (error) {
    setNotice(error, true)
  } finally {
    for (const select of document.querySelectorAll<HTMLSelectElement>('[data-profile-select]')) {
      select.value = state.config.active_profile
    }
    state.editingProfile = false
    views.updateChrome()
  }
}

function renderProfileControls(): string {
  const isDefault = state.config.active_profile === 'Default' ? ' disabled' : ''
  return `<fieldset class="profile-controls" id="profile-controls">
        <p class="profile-note">
          ${esc(t('Keep a separate settings profile for each way you play.'))}<br>
          ${esc(t('Changes save automatically to the selected profile.'))}
        </p>
        <form class="profile-editor" id="new-profile" hidden>
          <input class="input" id="profile-name" maxlength="40" required
            aria-label="${esc(t('Profile name'))}" placeholder="${esc(t('Profile name'))}">
          <button type="submit" class="btn sm icon-only primary" aria-label="${esc(t('Save profile'))}" title="${esc(t('Save profile'))}">${icons.check}</button>
        </form>
        ${renderProfileSelect('settings-profile')}
        <button type="button" class="btn sm icon-only" data-action="profile-import"
          aria-label="${esc(t('Import profile'))}" title="${esc(t('Import profile'))}">${icons.download}</button>
        <button type="button" class="btn sm icon-only" data-action="profile-export"
          aria-label="${esc(t('Export profile'))}" title="${esc(t('Export profile'))}">${icons.upload}</button>
        <button type="button" class="btn sm icon-only" data-action="profile-rename"
          aria-label="${esc(t('Rename profile'))}" title="${esc(t('Rename profile'))}"${isDefault}>${icons.edit}</button>
        <button type="button" class="btn sm icon-only" data-action="profile-delete"
          aria-label="${esc(t('Delete profile'))}" title="${esc(t('Delete profile'))}"${isDefault}>${icons.trash}</button>
      </fieldset>`
}

async function runProfileAction(name: string): Promise<void> {
  switch (name) {
    case 'profile-import': {
      if (profileEditBlocked()) break
      const path = await open({ filters: [{ name: 'JSON', extensions: ['json'] }] })
      if (typeof path === 'string') await editProfile({ kind: 'import', name: path })
      return
    }
    case 'profile-export': {
      if (profileEditBlocked()) break
      const selected = state.config.active_profile
      const filename = selected.replace(/[<>:"/\\|?*\x00-\x1f]/g, '-').replace(/[. ]+$/, '') || 'profile'
      const reserved = /^(?:con|prn|aux|nul|com[1-9¹²³]|lpt[1-9¹²³])(?:\.|$)|^launcher-config$/i.test(filename)
      const path = await save({
        defaultPath: `${reserved ? 'vodka-' : ''}${filename}.json`,
        filters: [{ name: 'JSON', extensions: ['json'] }],
      })
      if (path && !profileEditBlocked() && selected === state.config.active_profile) {
        if (selected !== 'Default') await flushSettingWrites(undefined, true)
        if (profileEditBlocked() || selected !== state.config.active_profile) break
        await invoke('export_profile', { path, config: state.config })
        setNotice(t('Profile exported.'))
      }
      return
    }
    case 'profile-rename':
      showProfileEditor('rename')
      return
    case 'profile-delete':
      await editProfile({ kind: 'delete' })
      return
  }
}

export { editProfile, forkDefaultProfile, profileEditBlocked, renderProfileControls, renderProfileSelect, runProfileAction, showProfileEditor }
