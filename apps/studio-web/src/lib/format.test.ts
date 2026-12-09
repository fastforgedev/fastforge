import { describe, expect, it } from 'vitest'
import {
  diagnosticStatusTint,
  formatBytes,
  formatDuration,
  runStatusTint,
  signingStatusTint,
  storeCredentialTint,
  storeVerificationTint,
} from './format'

describe('format helpers', () => {
  it('maps run statuses to semantic DazzUI tints', () => {
    expect(runStatusTint('success')).toBe('success')
    expect(runStatusTint('failed')).toBe('danger')
    expect(runStatusTint('running')).toBe('info')
    expect(runStatusTint('cancelled')).toBe('warning')
    expect(runStatusTint('queued')).toBe('neutral')
  })

  it('maps diagnostic statuses to semantic DazzUI tints', () => {
    expect(diagnosticStatusTint('ok')).toBe('success')
    expect(diagnosticStatusTint('warn')).toBe('warning')
    expect(diagnosticStatusTint('error')).toBe('danger')
  })

  it('formats byte sizes cleanly', () => {
    expect(formatBytes(512)).toBe('512 B')
    expect(formatBytes(2048)).toBe('2.00 KB')
    expect(formatBytes(15 * 1024 * 1024)).toBe('15.0 MB')
  })

  it('formats durations cleanly', () => {
    expect(
      formatDuration('2026-01-01T00:00:00Z', '2026-01-01T00:00:45Z'),
    ).toBe('45s')
    expect(
      formatDuration('2026-01-01T00:00:00Z', '2026-01-01T00:03:05Z'),
    ).toBe('3m 5s')
  })

  it('maps signing statuses to semantic DazzUI tints', () => {
    expect(signingStatusTint('configured')).toBe('success')
    expect(signingStatusTint('warning')).toBe('warning')
    expect(signingStatusTint('missing')).toBe('danger')
  })

  it('maps store credential and verification statuses to semantic tints', () => {
    expect(storeCredentialTint('ready')).toBe('success')
    expect(storeCredentialTint('missing')).toBe('warning')
    expect(storeCredentialTint('invalid')).toBe('danger')
    expect(storeVerificationTint('ok')).toBe('success')
    expect(storeVerificationTint('failed')).toBe('danger')
    expect(storeVerificationTint('unconfigured')).toBe('warning')
  })
})
