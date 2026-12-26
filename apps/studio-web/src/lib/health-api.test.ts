import { afterEach, describe, expect, it, vi } from 'vitest'
import {
  expiryStatusLabel,
  expiryStatusTint,
  fetchEnvironmentDoctor,
  fetchProjectSigningStatus,
  formatDaysRemaining,
  signingAssetKindLabel,
} from '#/lib/health-api'
import { translate } from '#/lib/i18n'

describe('health-api helpers', () => {
  afterEach(() => {
    vi.restoreAllMocks()
  })

  it('maps expiry statuses to tints and localized labels', () => {
    const tEn = (k: string, v?: Record<string, string | number>) =>
      translate('en', k, v)
    const tZh = (k: string, v?: Record<string, string | number>) =>
      translate('zh-CN', k, v)

    expect(expiryStatusTint('valid')).toBe('success')
    expect(expiryStatusTint('expiring_soon')).toBe('warning')
    expect(expiryStatusTint('expired')).toBe('danger')
    expect(expiryStatusTint('unknown')).toBe('neutral')

    expect(expiryStatusLabel('expiring_soon', tEn)).toBe('Expiring soon')
    expect(expiryStatusLabel('expiring_soon', tZh)).toBe('即将过期')
    expect(signingAssetKindLabel('apple_provisioning_profile', tZh)).toBe(
      'Apple 描述文件',
    )

    expect(formatDaysRemaining(12, 'expiring_soon', tEn)).toBe('12d remaining')
    expect(formatDaysRemaining(-5, 'expired', tEn)).toBe('Expired 5d ago')
    expect(formatDaysRemaining(0, 'expiring_soon', tZh)).toBe('今日到期')
  })

  it('fetches signing status and environment doctor with Bearer auth', async () => {
    const fetchMock = vi.fn().mockResolvedValue({
      ok: true,
      json: async () => ({
        projectId: 'proj-1',
        groups: [],
        assets: [
          {
            id: 'apple-profile-1',
            kind: 'apple_provisioning_profile',
            platform: 'apple',
            name: 'App Store Profile',
            source: '.fastforge/signing/app.mobileprovision',
            expiresAt: '2026-06-10T00:00:00Z',
            daysRemaining: 9,
            status: 'expiring_soon',
            warningThresholdDays: 30,
            details: [],
          },
        ],
        expirySummary: {
          total: 1,
          valid: 0,
          expiringSoon: 1,
          expired: 0,
          warningThresholdDays: 30,
        },
      }),
    })
    vi.stubGlobal('fetch', fetchMock)

    const status = await fetchProjectSigningStatus(
      { serverUrl: 'http://127.0.0.1:4310/', token: 'tok-abc' },
      'proj-1',
    )

    expect(fetchMock).toHaveBeenCalledWith(
      'http://127.0.0.1:4310/projects/proj-1/signing/status',
      expect.objectContaining({
        method: 'GET',
        headers: expect.objectContaining({
          Authorization: 'Bearer tok-abc',
        }),
      }),
    )
    expect(status.expirySummary.expiringSoon).toBe(1)
    expect(status.assets[0]?.status).toBe('expiring_soon')

    fetchMock.mockResolvedValueOnce({
      ok: true,
      json: async () => ({
        fastforgeVersion: '0.7.6',
        os: 'macos',
        arch: 'aarch64',
        groups: [],
        summary: { passed: 4, warnings: 1, errors: 0 },
      }),
    })
    const doctor = await fetchEnvironmentDoctor({
      serverUrl: 'http://127.0.0.1:4310',
      token: 'tok-abc',
    })
    expect(doctor.os).toBe('macos')
    expect(doctor.summary.passed).toBe(4)
  })
})
