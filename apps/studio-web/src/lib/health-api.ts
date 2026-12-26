import type { Tint } from '@dazzlabs/dazzui'
import type {
  DiagnosticGroup,
  DiagnosticItem,
  DiagnosticSummary,
  ProjectDiagnosticsResponse,
  ProjectSigningResponse,
} from 'studio-api-client'
import type { ConnectionCredentials } from '#/lib/bootstrap'

export interface DiagnosticItemWithInstall extends DiagnosticItem {
  installCommand?: string | null
}

export interface DiagnosticGroupWithInstall
  extends Omit<DiagnosticGroup, 'items'> {
  items: DiagnosticItemWithInstall[]
}

export interface ProjectDiagnosticsWithInstallResponse
  extends Omit<ProjectDiagnosticsResponse, 'groups'> {
  groups: DiagnosticGroupWithInstall[]
}

export interface EnvironmentDoctorResponse {
  fastforgeVersion: string
  os: string
  arch: string
  groups: DiagnosticGroupWithInstall[]
  summary: DiagnosticSummary
}

export type SigningAssetKind =
  | 'apple_certificate'
  | 'apple_provisioning_profile'
  | 'android_keystore'

export type ExpiryStatus = 'valid' | 'expiring_soon' | 'expired' | 'unknown'

export interface SigningAssetExpiry {
  id: string
  kind: SigningAssetKind
  platform: string
  name: string
  identifier?: string | null
  issuer?: string | null
  source: string
  expiresAt?: string | null
  daysRemaining?: number | null
  status: ExpiryStatus
  warningThresholdDays: number
  details: string[]
}

export interface SigningExpirySummary {
  total: number
  valid: number
  expiringSoon: number
  expired: number
  warningThresholdDays: number
}

export interface ProjectSigningStatusResponse extends ProjectSigningResponse {
  assets: SigningAssetExpiry[]
  expirySummary: SigningExpirySummary
}

async function studioFetchJson<T>(
  credentials: ConnectionCredentials,
  path: string,
): Promise<T> {
  const baseUrl = credentials.serverUrl.replace(/\/+$/, '')
  const resp = await fetch(`${baseUrl}${path}`, {
    method: 'GET',
    headers: {
      Authorization: `Bearer ${credentials.token}`,
      Accept: 'application/json',
    },
  })
  if (!resp.ok) {
    let detail = `${resp.status} ${resp.statusText}`
    try {
      const body = (await resp.json()) as { message?: string }
      if (body.message) detail = body.message
    } catch {
      // ignore non-JSON error bodies
    }
    throw new Error(detail)
  }
  return (await resp.json()) as T
}

export function fetchProjectDiagnostics(
  credentials: ConnectionCredentials,
  projectId: string,
): Promise<ProjectDiagnosticsWithInstallResponse> {
  return studioFetchJson<ProjectDiagnosticsWithInstallResponse>(
    credentials,
    `/projects/${encodeURIComponent(projectId)}/diagnostics`,
  )
}

export function fetchEnvironmentDoctor(
  credentials: ConnectionCredentials,
): Promise<EnvironmentDoctorResponse> {
  return studioFetchJson<EnvironmentDoctorResponse>(
    credentials,
    '/environment/doctor',
  )
}

export async function fetchProjectSigningStatus(
  credentials: ConnectionCredentials,
  projectId: string,
): Promise<ProjectSigningStatusResponse> {
  const raw = await studioFetchJson<Partial<ProjectSigningStatusResponse>>(
    credentials,
    `/projects/${encodeURIComponent(projectId)}/signing/status`,
  )
  return {
    projectId: raw.projectId ?? projectId,
    groups: raw.groups ?? [],
    assets: raw.assets ?? [],
    expirySummary: raw.expirySummary ?? {
      total: 0,
      valid: 0,
      expiringSoon: 0,
      expired: 0,
      warningThresholdDays: 30,
    },
  }
}

export function expiryStatusTint(status: ExpiryStatus | string): Tint {
  switch (status) {
    case 'valid':
      return 'success'
    case 'expiring_soon':
      return 'warning'
    case 'expired':
      return 'danger'
    default:
      return 'neutral'
  }
}

export function expiryStatusLabel(
  status: ExpiryStatus | string,
  t: (key: string) => string,
): string {
  switch (status) {
    case 'valid':
      return t('Valid')
    case 'expiring_soon':
      return t('Expiring soon')
    case 'expired':
      return t('Expired')
    default:
      return t('Unknown')
  }
}

export function signingAssetKindLabel(
  kind: SigningAssetKind | string,
  t: (key: string) => string,
): string {
  switch (kind) {
    case 'apple_certificate':
      return t('Apple Certificate')
    case 'apple_provisioning_profile':
      return t('Provisioning Profile')
    case 'android_keystore':
      return t('Android Keystore')
    default:
      return kind
  }
}

export function formatDaysRemaining(
  daysRemaining: number | null | undefined,
  status: ExpiryStatus | string,
  t: (key: string, values?: Record<string, string | number>) => string,
): string {
  if (daysRemaining === null || daysRemaining === undefined) {
    return t('Unknown')
  }
  if (status === 'expired' || daysRemaining < 0) {
    return t('Expired {days}d ago', { days: Math.abs(daysRemaining) })
  }
  if (daysRemaining === 0) {
    return t('Expires today')
  }
  return t('{days}d remaining', { days: daysRemaining })
}
