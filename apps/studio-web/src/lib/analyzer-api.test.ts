import { afterEach, describe, expect, it, vi } from 'vitest'
import {
  buildTrendPoints,
  deltaTint,
  fetchArtifactDiff,
  formatSignedBytes,
  formatSignedPercent,
  type ArtifactAnalysisSummary,
} from '#/lib/analyzer-api'

describe('analyzer-api helpers', () => {
  afterEach(() => {
    vi.restoreAllMocks()
  })

  it('formats signed byte and percent deltas with tints', () => {
    expect(formatSignedBytes(0)).toBe('0 B')
    expect(formatSignedBytes(2048)).toBe('+2.00 KB')
    expect(formatSignedBytes(-1024 * 1024)).toBe('-1.00 MB')
    expect(formatSignedPercent(12.5)).toBe('+12.5%')
    expect(formatSignedPercent(-4.2)).toBe('-4.2%')
    expect(deltaTint(100)).toBe('danger')
    expect(deltaTint(-100)).toBe('success')
    expect(deltaTint(0)).toBe('neutral')
  })

  it('builds chronological trend points filtered by format', () => {
    const items: ArtifactAnalysisSummary[] = [
      {
        id: '2',
        projectId: 'p1',
        artifactName: 'app-1.1.0.apk',
        artifactPath: 'dist/app-1.1.0.apk',
        platform: 'android',
        format: 'apk',
        version: '1.1.0',
        sizeBytes: 12_000_000,
        sha256: 'bbb',
        createdAt: '2026-06-02T00:00:00Z',
      },
      {
        id: '1',
        projectId: 'p1',
        artifactName: 'app-1.0.0.apk',
        artifactPath: 'dist/app-1.0.0.apk',
        platform: 'android',
        format: 'apk',
        version: '1.0.0',
        sizeBytes: 10_000_000,
        sha256: 'aaa',
        createdAt: '2026-06-01T00:00:00Z',
      },
      {
        id: '3',
        projectId: 'p1',
        artifactName: 'app-1.0.0.dmg',
        artifactPath: 'dist/app-1.0.0.dmg',
        platform: 'macos',
        format: 'dmg',
        version: '1.0.0',
        sizeBytes: 20_000_000,
        sha256: 'ccc',
        createdAt: '2026-06-01T12:00:00Z',
      },
    ]

    const apkTrend = buildTrendPoints(items, 'apk')
    expect(apkTrend.map((p) => p.label)).toEqual(['v1.0.0', 'v1.1.0'])
    expect(apkTrend.map((p) => p.sizeBytes)).toEqual([10_000_000, 12_000_000])
  })

  it('fetches artifact diff with Bearer auth and query params', async () => {
    const fetchMock = vi.fn().mockResolvedValue({
      ok: true,
      status: 200,
      json: async () => ({
        baseId: 'a1',
        headId: 'a2',
        baseName: 'v1.apk',
        headName: 'v2.apk',
        baseSizeBytes: 1000,
        headSizeBytes: 1500,
        sizeDeltaBytes: 500,
        sizeDeltaPercent: 50.0,
        breakdownDeltas: [],
        fileDeltas: [],
        addedPermissions: ['CAMERA'],
        removedPermissions: [],
        addedComponents: [],
        removedComponents: [],
        addedTechStack: [],
        removedTechStack: [],
        signingRegression: false,
      }),
    })
    vi.stubGlobal('fetch', fetchMock)

    const diff = await fetchArtifactDiff(
      { serverUrl: 'http://127.0.0.1:4310/', token: 'tok-xyz' },
      'proj-1',
      'a1',
      'a2',
    )
    expect(fetchMock).toHaveBeenCalledWith(
      'http://127.0.0.1:4310/projects/proj-1/artifacts/diff?base=a1&head=a2',
      expect.objectContaining({
        headers: expect.objectContaining({
          Authorization: 'Bearer tok-xyz',
        }),
      }),
    )
    expect(diff.sizeDeltaBytes).toBe(500)
    expect(diff.addedPermissions).toEqual(['CAMERA'])
  })
})
