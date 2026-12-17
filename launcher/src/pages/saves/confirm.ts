import { confirmAction } from '../../confirm'
import type { ImportPreview, SaveBackup } from '../../api/saves'
import { getLanguage, t } from '../../i18n'
import { tx } from '../../render'
import { esc } from '../../ui'

export function saveDate(seconds: number | null | undefined): string {
  return seconds != null ? new Date(seconds * 1000).toLocaleString(getLanguage(), {
    dateStyle: 'medium', timeStyle: 'short',
  }) : t('unknown date')
}

export function slotCount(slots: number): string {
  return slots === 1 ? t('1 slot') : t('{0} slots', slots)
}

function confirmChange(heading: string, body: string, action: string): Promise<boolean> {
  return confirmAction(heading, body + `<p>${tx('Your current saves are backed up first.')}</p>`, action)
}

// First run and Saves must show the same comparison and submit the exact preview.
export function confirmSaveImport(preview: ImportPreview): Promise<boolean> {
  const older: string[] = []
  const other: string[] = []
  for (const slot of preview.replacedSlots) {
    const dates = tx('Current {0} · Incoming {1}', saveDate(slot.current?.secs), saveDate(slot.incoming?.secs))
    const warning = slot.older ? ` <strong class="save-warning">${tx('Older save')}</strong>` : ''
    const rows = slot.older ? older : other
    rows.push(`<li><bdi dir="ltr">${esc(slot.profile)} / ${esc(slot.title)} / ${esc(slot.name)}</bdi>${warning}
      <div class="save-dates">${dates}</div></li>`)
  }
  return confirmChange(t('Import saves?'), `
    <p><bdi dir="ltr" class="save-path">${esc(preview.source)}</bdi></p>
    <p>${esc(slotCount(preview.slots))} · ${tx('Newest save {0}', saveDate(preview.newest))}</p>
    ${preview.replacedSlots.length
      ? `<p>${tx('Slots that will be replaced')}</p><ul>${older.join('')}${other.join('')}</ul>`
      : `<p>${tx('No current slots will be replaced.')}</p>`}`, older.length ? t('Replace newer saves') : t('Import'))
}

export function confirmSaveRestore(backup: SaveBackup): Promise<boolean> {
  return confirmChange(t('Restore this backup?'), `
    <p>${esc(saveDate(backup.created))} · ${esc(slotCount(backup.slots))}</p>
    <p class="save-path"><bdi dir="ltr">${esc(backup.id)}</bdi></p>
    <p>${tx('This replaces all current saves with the contents of this backup.')}</p>`, t('Restore backup'))
}
