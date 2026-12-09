import type { Tint } from '@dazzlabs/dazzui'

export function runStatusTint(status: string): Tint {
  switch (status) {
    case 'success':
      return 'success'
    case 'failed':
      return 'danger'
    case 'running':
      return 'info'
    case 'cancelled':
      return 'warning'
    default:
      return 'neutral'
  }
}

export function runStatusLabel(
  status: string,
  t: (key: string) => string,
): string {
  switch (status) {
    case 'queued':
      return t('Queued')
    case 'running':
      return t('Running')
    case 'success':
      return t('Success')
    case 'failed':
      return t('Failed')
    case 'cancelled':
      return t('Cancelled')
    case 'skipped':
      return t('Skipped')
    default:
      return status
  }
}

export function runKindLabel(kind: string, t: (key: string) => string): string {
  switch (kind) {
    case 'workflow':
      return t('Workflow')
    default:
      return kind
  }
}

export function diagnosticStatusTint(status: string): Tint {
  switch (status) {
    case 'ok':
      return 'success'
    case 'warn':
      return 'warning'
    case 'error':
      return 'danger'
    default:
      return 'neutral'
  }
}

export function diagnosticStatusLabel(
  status: string,
  t: (key: string) => string,
): string {
  switch (status) {
    case 'ok':
      return t('OK')
    case 'warn':
      return t('Warning')
    case 'error':
      return t('Error')
    default:
      return status
  }
}

export function formatTimestamp(value?: string | null): string {
  if (!value) return '—'
  const date = new Date(value)
  if (Number.isNaN(date.getTime())) return value
  return date.toLocaleString()
}

export function formatDuration(
  startedAt?: string | null,
  finishedAt?: string | null,
): string {
  if (!startedAt) return '—'
  const start = new Date(startedAt).getTime()
  const end = finishedAt ? new Date(finishedAt).getTime() : Date.now()
  if (Number.isNaN(start) || Number.isNaN(end) || end < start) return '—'
  const totalSeconds = Math.floor((end - start) / 1000)
  if (totalSeconds < 60) return `${totalSeconds}s`
  const minutes = Math.floor(totalSeconds / 60)
  const seconds = totalSeconds % 60
  if (minutes < 60) return `${minutes}m ${seconds}s`
  const hours = Math.floor(minutes / 60)
  return `${hours}h ${minutes % 60}m`
}

export function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes < 0) return '0 B'
  if (bytes < 1024) return `${bytes} B`
  const units = ['KB', 'MB', 'GB', 'TB']
  let value = bytes / 1024
  let idx = 0
  while (value >= 1024 && idx < units.length - 1) {
    value /= 1024
    idx += 1
  }
  return `${value.toFixed(value >= 10 ? 1 : 2)} ${units[idx]}`
}

export function signingStatusTint(status: string): Tint {
  switch (status) {
    case 'configured':
      return 'success'
    case 'warning':
      return 'warning'
    case 'missing':
      return 'danger'
    default:
      return 'neutral'
  }
}

export function signingStatusLabel(
  status: string,
  t: (key: string) => string,
): string {
  switch (status) {
    case 'configured':
      return t('Configured')
    case 'warning':
      return t('Warning')
    case 'missing':
      return t('Missing')
    default:
      return status
  }
}

export function storeCredentialTint(status: string): Tint {
  switch (status) {
    case 'ready':
      return 'success'
    case 'invalid':
      return 'danger'
    case 'missing':
      return 'warning'
    default:
      return 'neutral'
  }
}

export function storeCredentialLabel(
  status: string,
  t: (key: string) => string,
): string {
  switch (status) {
    case 'ready':
      return t('Ready')
    case 'invalid':
      return t('Invalid')
    case 'missing':
      return t('Missing')
    default:
      return status
  }
}

export function storeVerificationTint(status: string): Tint {
  switch (status) {
    case 'ok':
      return 'success'
    case 'failed':
      return 'danger'
    case 'unconfigured':
      return 'warning'
    default:
      return 'neutral'
  }
}


