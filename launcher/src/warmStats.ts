export interface WarmStats {
  throughput: number
  compiled: number
  // Includes cached entries and passes that are disabled on this GPU.
  skipped: number
  compileRate: number | null
  skipRate: number | null
  etaSeconds: number | null
}

// The first six fields are shared by old and new runtimes. Older builds
// report an overall average only. Never present it as a recent compile rate.
export function parseWarmStats(message: string): WarmStats | null {
  const line = message.trim()
  if (!line.startsWith('[') || !line.endsWith(']')) return null
  const fields = line.slice(1, -1).split('|').map(field => field.trim())
  if (fields.length !== 6 && fields.length !== 9) return null
  const progress = fields[0].match(/^(\d+)\s*\/\s*(\d+)$/)
  const skipped = fields[1].match(/^skipped\s*=\s*(\d+)$/)
  const compiled = fields[2].match(/^compiled\s*=\s*(\d+)$/)
  const speed = fields[4].match(/^(\d+(?:\.\d+)?)\s*\/\s*s$/)
  if (!progress || !skipped || !compiled || !speed) return null
  const [done, total, skipCount, built, throughput] = [progress[1], progress[2], skipped[1], compiled[1], speed[1]].map(Number)
  if (![done, total, skipCount, built].every(Number.isSafeInteger) || !total || done > total || !Number.isFinite(throughput)) return null
  const counts = { throughput, compiled: built, skipped: skipCount }
  if (fields.length === 6) {
    const etaSeconds = throughput > 0 ? Math.ceil((total - done) / throughput) : null
    return { ...counts, compileRate: null, skipRate: null, etaSeconds }
  }

  const compileRate = fields[6].match(/^compiled\s*\/\s*s\s*=\s*(\d+(?:\.\d+)?)$/)
  const skipRate = fields[7].match(/^skipped\s*\/\s*s\s*=\s*(\d+(?:\.\d+)?)$/)
  const eta = fields[8].match(/^ETA\s*=\s*(?:--|(\d+)\s*s)$/)
  if (!compileRate || !skipRate || !eta) return null
  const etaSeconds = eta[1] === undefined ? null : Number(eta[1])
  if (etaSeconds !== null && !Number.isSafeInteger(etaSeconds)) return null
  const rates = { compileRate: Number(compileRate[1]), skipRate: Number(skipRate[1]) }
  return Number.isFinite(rates.compileRate) && Number.isFinite(rates.skipRate) ? { ...counts, ...rates, etaSeconds } : null
}
