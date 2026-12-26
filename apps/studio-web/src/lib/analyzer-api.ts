import type { Tint } from '@dazzlabs/dazzui'
import type { ConnectionCredentials } from '#/lib/bootstrap'
import { formatBytes } from '#/lib/format'

export interface DiscoveredProjectArtifact {
  name: string
  relPath: string
  format: string
  sizeBytes: number
  modifiedAt?: string | null
  deepSupported: boolean
}

export interface SizeBreakdownEntry {
  name: string
  sizeBytes: number
  percent: number
}

export interface LargestFileEntry {
  path: string
  sizeBytes: number
  compressedBytes?: number | null
}

export interface SigningSummaryInfo {
  signed?: boolean | null
  notarized?: boolean | null
  gatekeeperAccepted?: boolean | null
  signers: string[]
  profileExpiry?: string | null
}

export interface ArtifactAnalysisSummary {
  id: string
  projectId: string
  artifactName: string
  artifactPath: string
  platform?: string | null
  format: string
  version?: string | null
  buildNumber?: string | null
  sizeBytes: number
  uncompressedBytes?: number | null
  sha256: string
  signed?: boolean | null
  createdAt: string
}

export interface ArtifactAnalysisDetail {
  id: string
  projectId: string
  artifactName: string
  artifactPath: string
  platform?: string | null
  format: string
  appName?: string | null
  identifier?: string | null
  version?: string | null
  buildNumber?: string | null
  sizeBytes: number
  uncompressedBytes?: number | null
  sha256: string
  sizeBreakdown: SizeBreakdownEntry[]
  largestFiles: LargestFileEntry[]
  techStack: string[]
  components: string[]
  permissions: string[]
  signing: SigningSummaryInfo
  rawReport: unknown
  createdAt: string
}

export interface ProjectArtifactsResponse {
  projectId: string
  discovered: DiscoveredProjectArtifact[]
  analyses: ArtifactAnalysisSummary[]
}

export interface AnalyzeProjectArtifactResponse {
  items: ArtifactAnalysisDetail[]
}

export interface BreakdownDelta {
  name: string
  baseBytes: number
  headBytes: number
  deltaBytes: number
}

export interface FileSizeDelta {
  path: string
  baseBytes: number
  headBytes: number
  deltaBytes: number
}

export interface ArtifactDiffResponse {
  baseId: string
  headId: string
  baseName: string
  headName: string
  baseVersion?: string | null
  headVersion?: string | null
  baseSizeBytes: number
  headSizeBytes: number
  sizeDeltaBytes: number
  sizeDeltaPercent: number
  uncompressedDeltaBytes?: number | null
  breakdownDeltas: BreakdownDelta[]
  fileDeltas: FileSizeDelta[]
  addedPermissions: string[]
  removedPermissions: string[]
  addedComponents: string[]
  removedComponents: string[]
  addedTechStack: string[]
  removedTechStack: string[]
  signingRegression: boolean
}

export interface TrendPoint {
  id: string
  label: string
  sizeBytes: number
  createdAt: string
}

async function studioRequest<T>(
  credentials: ConnectionCredentials,
  path: string,
  init: RequestInit = {},
): Promise<T> {
  const baseUrl = credentials.serverUrl.replace(/\/+$/, '')
  const resp = await fetch(`${baseUrl}${path}`, {
    ...init,
    headers: {
      Authorization: `Bearer ${credentials.token}`,
      Accept: 'application/json',
      ...(init.body ? { 'Content-Type': 'application/json' } : {}),
      ...(init.headers ?? {}),
    },
  })
  if (!resp.ok) {
    let detail = `${resp.status} ${resp.statusText}`
    try {
      const body = (await resp.json()) as { message?: string }
      if (body.message) detail = body.message
    } catch {
      // ignore non-JSON body
    }
    throw new Error(detail)
  }
  if (resp.status === 204) {
    return undefined as T
  }
  return (await resp.json()) as T
}

export function fetchProjectArtifacts(
  credentials: ConnectionCredentials,
  projectId: string,
): Promise<ProjectArtifactsResponse> {
  return studioRequest<ProjectArtifactsResponse>(
    credentials,
    `/projects/${encodeURIComponent(projectId)}/artifacts`,
  )
}

export function analyzeProjectArtifact(
  credentials: ConnectionCredentials,
  projectId: string,
  options: { path?: string; analyzeAll?: boolean },
): Promise<AnalyzeProjectArtifactResponse> {
  return studioRequest<AnalyzeProjectArtifactResponse>(
    credentials,
    `/projects/${encodeURIComponent(projectId)}/artifacts/analyze`,
    {
      method: 'POST',
      body: JSON.stringify({
        path: options.path ?? null,
        analyzeAll: Boolean(options.analyzeAll),
      }),
    },
  )
}

export function fetchArtifactAnalysis(
  credentials: ConnectionCredentials,
  projectId: string,
  analysisId: string,
): Promise<ArtifactAnalysisDetail> {
  return studioRequest<ArtifactAnalysisDetail>(
    credentials,
    `/projects/${encodeURIComponent(projectId)}/artifacts/analyses/${encodeURIComponent(analysisId)}`,
  )
}

export function deleteArtifactAnalysis(
  credentials: ConnectionCredentials,
  projectId: string,
  analysisId: string,
): Promise<void> {
  return studioRequest<void>(
    credentials,
    `/projects/${encodeURIComponent(projectId)}/artifacts/analyses/${encodeURIComponent(analysisId)}`,
    { method: 'DELETE' },
  )
}

export function fetchArtifactDiff(
  credentials: ConnectionCredentials,
  projectId: string,
  baseId: string,
  headId: string,
): Promise<ArtifactDiffResponse> {
  const params = new URLSearchParams({ base: baseId, head: headId })
  return studioRequest<ArtifactDiffResponse>(
    credentials,
    `/projects/${encodeURIComponent(projectId)}/artifacts/diff?${params.toString()}`,
  )
}

export function formatSignedBytes(delta: number): string {
  if (delta === 0) return '0 B'
  const prefix = delta > 0 ? '+' : '-'
  return `${prefix}${formatBytes(Math.abs(delta))}`
}

export function formatSignedPercent(delta: number): string {
  if (delta === 0) return '0.0%'
  const prefix = delta > 0 ? '+' : ''
  return `${prefix}${delta.toFixed(1)}%`
}

export function deltaTint(delta: number): Tint {
  if (delta > 0) return 'danger'
  if (delta < 0) return 'success'
  return 'neutral'
}

export function buildTrendPoints(
  analyses: ArtifactAnalysisSummary[],
  formatFilter?: string | null,
): TrendPoint[] {
  const filtered = formatFilter
    ? analyses.filter((a) => a.format === formatFilter)
    : analyses
  return [...filtered]
    .sort((a, b) => a.createdAt.localeCompare(b.createdAt))
    .map((item) => ({
      id: item.id,
      label: item.version ? `v${item.version}` : item.artifactName,
      sizeBytes: item.sizeBytes,
      createdAt: item.createdAt,
    }))
}
