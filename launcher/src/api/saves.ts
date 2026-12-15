import { invoke } from '@tauri-apps/api/core'
import type { SaveSource } from '../types'

// All dates are Unix seconds. Labels come from the save itself and may be absent.
export interface CurrentSaves {
  dataDir: string
  path: string
  slots: number
  newest: number | null
  label: string | null
}

export interface SaveProfile {
  name: string
  isDefault: boolean
  path: string
  slots: number
  newest: number | null
  label: string | null
}

export interface SaveBackup {
  id: string
  path: string
  created: number
  slots: number
  reason: string
}

export interface SaveSlot {
  profile: string
  title: string
  name: string
}

export interface ImportPreview {
  source: string
  dataDir: string
  profile?: string | null
  slots: number
  newest: number | null
  currentNewest: number | null
  older: boolean
  replacedSlots: SaveSlot[]
}

export interface ImportResult {
  slots: number
  files: number
  /** Null on a first import with no existing saves directory. */
  backupId: string | null
  message: string
}

export const currentSaves = (dataDir: string, profile: string | null = null) =>
  invoke<CurrentSaves>('current_saves', { dataDir, profile })

export const listSaveProfiles = (dataDir: string) =>
  invoke<SaveProfile[]>('list_save_profiles', { dataDir })

export const createSaveProfile = (dataDir: string, name: string) =>
  invoke<SaveProfile>('create_save_profile', { dataDir, name })

export const deleteSaveProfile = (dataDir: string, name: string) =>
  invoke<void>('delete_save_profile', { dataDir, name })

export const findSaves = (dataDir: string, extra: string | null = null) =>
  invoke<(SaveSource & { chosen: boolean })[]>('find_saves', { dataDir, extra })

export const previewSaveImport = (dataDir: string, source: string, profile: string | null = null) =>
  invoke<ImportPreview>('preview_save_import', { dataDir, source, profile })

/** Pass the confirmed preview unchanged. A changed comparison requires another review. */
export const importSaves = (preview: ImportPreview, label: string | null = null) =>
  invoke<ImportResult>('import_save_slots', { preview, label })

export const backupSaves = (dataDir: string, profile: string | null = null) =>
  invoke<SaveBackup>('backup_saves', { dataDir, profile })

export const listSaveBackups = (dataDir: string) =>
  invoke<SaveBackup[]>('list_save_backups', { dataDir })

/** Returns the undo backup ID, or null if there was no active tree. */
export const restoreSaves = (dataDir: string, backupId: string, profile: string | null = null) =>
  invoke<string | null>('restore_saves', { dataDir, backupId, profile })

export const openSavesFolder = (dataDir: string, backupId: string | null = null, profile: string | null = null) =>
  invoke<void>('open_saves_folder', { dataDir, backupId, profile })
