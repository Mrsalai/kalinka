interface DisplayInfo {
  name: string | null
  position: { x: number, y: number }
  size: { width: number, height: number }
}

// Use physical desktop coordinates across the native launcher and Wine.
// An ambiguous or missing output must never select an arbitrary device.
export function displayChoices(
  monitors: DisplayInfo[], saved: string, unavailable: string,
  labels: Record<string, string | null> = {}, internal = 'Internal display',
): [string, string][] {
  function caption(name: string | null) {
    if (!name) return ''
    const label = labels[name.toUpperCase()]
    if (label === null) return internal
    return typeof label === 'string' && label.trim() ? label.trim() : name
  }
  const choices: [string, string][] = [['', 'Default']]
  const rows = monitors.map(({ name, position: { x, y }, size: { width, height } }, i) => ({
    key: `rect:${x},${y},${width},${height}`,
    label: `${i + 1} · ${name ? caption(name) + ' · ' : ''}${width} × ${height}`,
    valid: width > 0 && height > 0 && [x, y, width, height].every(Number.isInteger),
  }))
  for (const row of rows) {
    if (row.valid && rows.filter(other => other.key === row.key).length === 1) {
      choices.push([row.key, row.label])
    }
  }
  if (saved && !choices.some(([key]) => key === saved)) choices.push([saved, unavailable])
  return choices
}
