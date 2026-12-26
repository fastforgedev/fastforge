import type { ConnectionCredentials } from '#/lib/bootstrap'

export interface CatalogFieldRule {
  key: string
  label: string
  maxChars: number
  required: boolean
  multiline: boolean
  scope: string
}

export type CatalogValidationSeverity = 'error' | 'warning'

export interface CatalogValidationIssue {
  locale: string
  field: string
  severity: CatalogValidationSeverity
  currentChars: number
  maxChars: number
  message: string
}

export interface CatalogValidationSummary {
  errorCount: number
  warningCount: number
  valid: boolean
  issues: CatalogValidationIssue[]
}

export interface CatalogLocaleEntry {
  locale: string
  fields: Record<string, string>
  filledFields: number
  totalFields: number
  errorCount: number
  warningCount: number
}

export interface CatalogScreenshotItem {
  locale: string
  deviceType: string
  fileName: string
  relativePath: string
  order: number
  sizeBytes: number
  width: number | null
  height: number | null
  mimeType: string
}

export interface CatalogVersionOption {
  platform: string
  version: string
}

export interface StoreCatalogResponse {
  storeId: string
  appId: string
  availableApps: string[]
  platform: string | null
  version: string | null
  availableVersions: CatalogVersionOption[]
  catalogRoot: string
  exists: boolean
  fieldRules: CatalogFieldRule[]
  locales: CatalogLocaleEntry[]
  screenshots: CatalogScreenshotItem[]
  validation: CatalogValidationSummary
}

export interface TranslateCatalogRequest {
  appId: string
  platform?: string | null
  version?: string | null
  sourceLocale: string
  targetLocales: string[]
  fields: string[]
  sourceFields?: Record<string, string>
  overwriteExisting: boolean
  apply: boolean
  apiBaseUrl?: string
  model?: string
  apiKey?: string
}

export interface TranslateCatalogResponse {
  mode: 'llm' | 'prompt_only'
  sourceLocale: string
  targetLocales: string[]
  applied: boolean
  model: string | null
  prompt: string
  translations: Record<string, Record<string, string>>
  warnings: string[]
  message: string
}

export interface ReorderCatalogScreenshotsResponse {
  locale: string
  deviceType: string
  items: CatalogScreenshotItem[]
}

export type CatalogSyncAction = 'pull' | 'push' | 'push_dry_run'

export interface CatalogSyncResponse {
  storeId: string
  appId: string
  action: CatalogSyncAction
  success: boolean
  exitCode: number | null
  command: string
  stdout: string
  stderr: string
  message: string
}

// ---------------------------------------------------------------------------
// Pure client-side validation & helpers
// ---------------------------------------------------------------------------

export type FieldMeterState = 'ok' | 'near' | 'over' | 'missing'

export interface FieldValidationResult {
  chars: number
  maxChars: number
  ratio: number
  state: FieldMeterState
}

/** Counts Unicode code points (matching Rust `str::chars().count()` and store limits). */
export function countChars(value: string): number {
  return Array.from(value).length
}

export function evaluateFieldRule(
  rule: CatalogFieldRule,
  value: string,
): FieldValidationResult {
  const chars = countChars(value)
  const ratio = rule.maxChars > 0 ? chars / rule.maxChars : 0
  if (chars > rule.maxChars) {
    return { chars, maxChars: rule.maxChars, ratio, state: 'over' }
  }
  if (rule.required && value.trim().length === 0) {
    return { chars, maxChars: rule.maxChars, ratio, state: 'missing' }
  }
  if (ratio >= 0.85) {
    return { chars, maxChars: rule.maxChars, ratio, state: 'near' }
  }
  return { chars, maxChars: rule.maxChars, ratio, state: 'ok' }
}

export function validateLocalesClient(
  rules: CatalogFieldRule[],
  localesMap: Record<string, Record<string, string>>,
): CatalogValidationSummary {
  const issues: CatalogValidationIssue[] = []
  let errorCount = 0
  let warningCount = 0

  for (const locale of Object.keys(localesMap).sort()) {
    const fields = localesMap[locale] ?? {}
    for (const rule of rules) {
      const value = fields[rule.key] ?? ''
      const chars = countChars(value)
      if (chars > rule.maxChars) {
        errorCount += 1
        issues.push({
          locale,
          field: rule.key,
          severity: 'error',
          currentChars: chars,
          maxChars: rule.maxChars,
          message: `${locale}: ${rule.label} exceeds ${rule.maxChars} chars (${chars}/${rule.maxChars})`,
        })
      } else if (rule.required && value.trim().length === 0) {
        warningCount += 1
        issues.push({
          locale,
          field: rule.key,
          severity: 'warning',
          currentChars: 0,
          maxChars: rule.maxChars,
          message: `${locale}: required field ${rule.label} is empty`,
        })
      }
    }
  }

  return {
    errorCount,
    warningCount,
    valid: errorCount === 0,
    issues,
  }
}

export function moveArrayItem<T>(items: readonly T[], from: number, to: number): T[] {
  if (
    from === to ||
    from < 0 ||
    to < 0 ||
    from >= items.length ||
    to >= items.length
  ) {
    return [...items]
  }
  const next = [...items]
  const [moved] = next.splice(from, 1)
  next.splice(to, 0, moved)
  return next
}

// ---------------------------------------------------------------------------
// Device frame presets & Canvas renderer
// ---------------------------------------------------------------------------

export type DeviceFormFactor = 'phone' | 'tablet' | 'desktop'

export interface DeviceFramePreset {
  id: string
  label: string
  storeIds: string[]
  deviceType: string
  width: number
  height: number
  formFactor: DeviceFormFactor
}

export const DEVICE_FRAME_PRESETS: DeviceFramePreset[] = [
  {
    id: 'iphone-69',
    label: 'iPhone 6.9" (1320×2868)',
    storeIds: ['appstore'],
    deviceType: 'APP_IPHONE_67',
    width: 1320,
    height: 2868,
    formFactor: 'phone',
  },
  {
    id: 'iphone-65',
    label: 'iPhone 6.5" (1284×2778)',
    storeIds: ['appstore'],
    deviceType: 'APP_IPHONE_65',
    width: 1284,
    height: 2778,
    formFactor: 'phone',
  },
  {
    id: 'ipad-13',
    label: 'iPad Pro 13" (2064×2752)',
    storeIds: ['appstore'],
    deviceType: 'APP_IPAD_PRO_3GEN_129',
    width: 2064,
    height: 2752,
    formFactor: 'tablet',
  },
  {
    id: 'macos-desktop',
    label: 'macOS Desktop (2880×1800)',
    storeIds: ['appstore'],
    deviceType: 'APP_DESKTOP',
    width: 2880,
    height: 1800,
    formFactor: 'desktop',
  },
  {
    id: 'android-phone',
    label: 'Android Phone (1080×1920)',
    storeIds: ['googleplay', 'appgallery'],
    deviceType: 'phone_screenshots',
    width: 1080,
    height: 1920,
    formFactor: 'phone',
  },
  {
    id: 'android-tablet',
    label: 'Android 10" Tablet (1920×1200)',
    storeIds: ['googleplay', 'appgallery'],
    deviceType: 'ten_inch_screenshots',
    width: 1920,
    height: 1200,
    formFactor: 'tablet',
  },
  {
    id: 'windows-desktop',
    label: 'Windows Desktop (1920×1080)',
    storeIds: ['msstore'],
    deviceType: 'desktop_screenshots',
    width: 1920,
    height: 1080,
    formFactor: 'desktop',
  },
]

export function defaultPresetForStore(storeId: string): DeviceFramePreset {
  return (
    DEVICE_FRAME_PRESETS.find((p) => p.storeIds.includes(storeId)) ??
    DEVICE_FRAME_PRESETS[0]
  )
}

export interface FrameComposerOptions {
  preset: DeviceFramePreset
  title: string
  subtitle: string
  bgStart: string
  bgEnd: string
  textColor: string
  frameColor: string
  sourceImage: HTMLImageElement | null
}

function drawRoundedRectPath(
  ctx: CanvasRenderingContext2D,
  x: number,
  y: number,
  w: number,
  h: number,
  r: number,
) {
  const radius = Math.min(r, w / 2, h / 2)
  ctx.beginPath()
  ctx.moveTo(x + radius, y)
  ctx.arcTo(x + w, y, x + w, y + h, radius)
  ctx.arcTo(x + w, y + h, x, y + h, radius)
  ctx.arcTo(x, y + h, x, y, radius)
  ctx.arcTo(x, y, x + w, y, radius)
  ctx.closePath()
}

function wrapTextLines(
  ctx: CanvasRenderingContext2D,
  text: string,
  maxWidth: number,
  maxLines: number,
): string[] {
  const trimmed = text.trim()
  if (!trimmed) return []
  const words = trimmed.split(/\s+/)
  const lines: string[] = []
  let current = ''

  for (const word of words) {
    const candidate = current ? `${current} ${word}` : word
    if (ctx.measureText(candidate).width <= maxWidth) {
      current = candidate
    } else {
      if (current) lines.push(current)
      // Handle CJK or very long unbroken tokens by slicing characters
      if (ctx.measureText(word).width > maxWidth) {
        let chunk = ''
        for (const ch of Array.from(word)) {
          if (ctx.measureText(chunk + ch).width <= maxWidth) {
            chunk += ch
          } else {
            if (chunk) lines.push(chunk)
            chunk = ch
          }
        }
        current = chunk
      } else {
        current = word
      }
    }
    if (lines.length >= maxLines) break
  }
  if (current && lines.length < maxLines) {
    lines.push(current)
  }
  return lines.slice(0, maxLines)
}

export function renderFramedScreenshotCanvas(
  canvas: HTMLCanvasElement,
  options: FrameComposerOptions,
): void {
  const { preset, title, subtitle, bgStart, bgEnd, textColor, frameColor, sourceImage } =
    options
  const w = preset.width
  const h = preset.height
  canvas.width = w
  canvas.height = h

  const ctx = canvas.getContext('2d')
  if (!ctx) return

  // 1. Gradient background
  const grad = ctx.createLinearGradient(0, 0, w, h)
  grad.addColorStop(0, bgStart)
  grad.addColorStop(1, bgEnd)
  ctx.fillStyle = grad
  ctx.fillRect(0, 0, w, h)

  // Subtle decorative glow behind device
  const radial = ctx.createRadialGradient(w * 0.5, h * 0.58, w * 0.05, w * 0.5, h * 0.58, Math.max(w, h) * 0.55)
  radial.addColorStop(0, 'rgba(255,255,255,0.16)')
  radial.addColorStop(1, 'rgba(255,255,255,0)')
  ctx.fillStyle = radial
  ctx.fillRect(0, 0, w, h)

  // 2. Headline & subtitle
  const isLandscape = w > h
  const titleFontSize = Math.round(isLandscape ? h * 0.068 : w * 0.072)
  const subtitleFontSize = Math.round(titleFontSize * 0.52)
  const textMaxWidth = w * 0.86

  ctx.textAlign = 'center'
  ctx.textBaseline = 'top'
  ctx.fillStyle = textColor

  let cursorY = Math.round(h * (isLandscape ? 0.055 : 0.055))
  if (title.trim()) {
    ctx.font = `700 ${titleFontSize}px -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, sans-serif`
    const titleLines = wrapTextLines(ctx, title, textMaxWidth, 2)
    for (const line of titleLines) {
      ctx.fillText(line, w / 2, cursorY)
      cursorY += Math.round(titleFontSize * 1.18)
    }
  }
  if (subtitle.trim()) {
    cursorY += Math.round(subtitleFontSize * 0.25)
    ctx.save()
    ctx.globalAlpha = 0.84
    ctx.font = `500 ${subtitleFontSize}px -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, sans-serif`
    const subLines = wrapTextLines(ctx, subtitle, textMaxWidth, 2)
    for (const line of subLines) {
      ctx.fillText(line, w / 2, cursorY)
      cursorY += Math.round(subtitleFontSize * 1.3)
    }
    ctx.restore()
  }

  // 3. Device frame geometry
  const topGap = Math.max(cursorY + Math.round(h * 0.035), Math.round(h * 0.19))
  const bottomMargin = Math.round(h * 0.045)
  const availH = h - topGap - bottomMargin
  const sideMargin = Math.round(w * (preset.formFactor === 'phone' ? 0.11 : 0.08))
  const availW = w - sideMargin * 2

  let frameW = availW
  let frameH = availH
  if (preset.formFactor === 'phone') {
    const aspect = 9 / 19.5
    if (frameW / frameH > aspect) {
      frameW = Math.round(frameH * aspect)
    } else {
      frameH = Math.round(frameW / aspect)
    }
  } else if (preset.formFactor === 'desktop') {
    const aspect = 16 / 10
    if (frameW / frameH > aspect) {
      frameW = Math.round(frameH * aspect)
    } else {
      frameH = Math.round(frameW / aspect)
    }
  }

  const frameX = Math.round((w - frameW) / 2)
  const frameY = Math.round(topGap + (availH - frameH) / 2)
  const bezel = Math.round(
    Math.min(frameW, frameH) *
      (preset.formFactor === 'desktop' ? 0.022 : 0.035),
  )
  const outerRadius = Math.round(
    Math.min(frameW, frameH) *
      (preset.formFactor === 'phone'
        ? 0.14
        : preset.formFactor === 'tablet'
          ? 0.06
          : 0.03),
  )
  const innerRadius = Math.max(8, outerRadius - bezel)

  // Drop shadow + outer bezel
  ctx.save()
  ctx.shadowColor = 'rgba(0, 0, 0, 0.36)'
  ctx.shadowBlur = Math.round(Math.min(w, h) * 0.04)
  ctx.shadowOffsetY = Math.round(Math.min(w, h) * 0.02)
  ctx.fillStyle = frameColor
  drawRoundedRectPath(ctx, frameX, frameY, frameW, frameH, outerRadius)
  ctx.fill()
  ctx.restore()

  // Metallic rim highlight
  ctx.save()
  ctx.strokeStyle = 'rgba(255,255,255,0.22)'
  ctx.lineWidth = Math.max(2, Math.round(bezel * 0.12))
  drawRoundedRectPath(ctx, frameX, frameY, frameW, frameH, outerRadius)
  ctx.stroke()
  ctx.restore()

  // Screen viewport
  const titleBarH =
    preset.formFactor === 'desktop' ? Math.round(frameH * 0.055) : 0
  const screenX = frameX + bezel
  const screenY = frameY + bezel + titleBarH
  const screenW = frameW - bezel * 2
  const screenH = frameH - bezel * 2 - titleBarH

  if (preset.formFactor === 'desktop') {
    // Window chrome dots
    const dotY = frameY + bezel + Math.round(titleBarH / 2)
    const dotR = Math.max(5, Math.round(titleBarH * 0.2))
    const dotStart = screenX + dotR * 2.4
    const dotColors = ['#ff5f57', '#febc2e', '#28c840']
    dotColors.forEach((c, idx) => {
      ctx.beginPath()
      ctx.fillStyle = c
      ctx.arc(dotStart + idx * dotR * 3.1, dotY, dotR, 0, Math.PI * 2)
      ctx.fill()
    })
  }

  ctx.save()
  drawRoundedRectPath(ctx, screenX, screenY, screenW, screenH, innerRadius)
  ctx.clip()

  ctx.fillStyle = '#0f172a'
  ctx.fillRect(screenX, screenY, screenW, screenH)

  if (sourceImage && sourceImage.naturalWidth > 0 && sourceImage.naturalHeight > 0) {
    // Cover-fit screenshot cleanly into the screen area
    const imgRatio = sourceImage.naturalWidth / sourceImage.naturalHeight
    const boxRatio = screenW / screenH
    let drawW = screenW
    let drawH = screenH
    let drawX = screenX
    let drawY = screenY
    if (imgRatio > boxRatio) {
      drawH = screenH
      drawW = screenH * imgRatio
      drawX = screenX - (drawW - screenW) / 2
    } else {
      drawW = screenW
      drawH = screenW / imgRatio
      drawY = screenY - (drawH - screenH) / 2
    }
    ctx.drawImage(sourceImage, drawX, drawY, drawW, drawH)
  } else {
    // Clean placeholder UI wireframe
    ctx.fillStyle = 'rgba(255,255,255,0.08)'
    drawRoundedRectPath(
      ctx,
      screenX + screenW * 0.08,
      screenY + screenH * 0.12,
      screenW * 0.84,
      screenH * 0.14,
      16,
    )
    ctx.fill()
    drawRoundedRectPath(
      ctx,
      screenX + screenW * 0.08,
      screenY + screenH * 0.3,
      screenW * 0.84,
      screenH * 0.36,
      16,
    )
    ctx.fill()
    ctx.fillStyle = 'rgba(255,255,255,0.55)'
    ctx.font = `500 ${Math.round(Math.min(screenW, screenH) * 0.055)}px sans-serif`
    ctx.textAlign = 'center'
    ctx.textBaseline = 'middle'
    ctx.fillText('Drop or select screenshot', screenX + screenW / 2, screenY + screenH * 0.78)
  }

  ctx.restore()

  // Phone Dynamic Island pill
  if (preset.formFactor === 'phone') {
    const pillW = Math.round(screenW * 0.28)
    const pillH = Math.round(screenW * 0.075)
    const pillX = Math.round(screenX + (screenW - pillW) / 2)
    const pillY = Math.round(screenY + bezel * 0.55)
    ctx.fillStyle = '#050507'
    drawRoundedRectPath(ctx, pillX, pillY, pillW, pillH, pillH / 2)
    ctx.fill()
  }
}

// ---------------------------------------------------------------------------
// Authenticated Studio API requests (uses ConnectionCredentials directly)
// ---------------------------------------------------------------------------

async function apiJson<T>(
  credentials: ConnectionCredentials,
  path: string,
  init?: RequestInit,
): Promise<T> {
  const url = `${credentials.serverUrl.replace(/\/+$/, '')}${path}`
  const resp = await fetch(url, {
    ...init,
    headers: {
      Authorization: `Bearer ${credentials.token}`,
      ...(init?.body ? { 'Content-Type': 'application/json' } : {}),
      ...(init?.headers ?? {}),
    },
  })
  if (!resp.ok) {
    let message = `HTTP ${resp.status}`
    try {
      const errBody = (await resp.json()) as { message?: string }
      if (errBody.message) message = errBody.message
    } catch {
      // ignore parse failure
    }
    throw new Error(message)
  }
  return (await resp.json()) as T
}

export async function fetchStoreCatalog(
  credentials: ConnectionCredentials,
  projectId: string,
  storeId: string,
  params?: { app?: string; platform?: string; version?: string },
): Promise<StoreCatalogResponse> {
  const query = new URLSearchParams()
  if (params?.app) query.set('app', params.app)
  if (params?.platform) query.set('platform', params.platform)
  if (params?.version) query.set('version', params.version)
  const qs = query.toString()
  return apiJson<StoreCatalogResponse>(
    credentials,
    `/projects/${encodeURIComponent(projectId)}/stores/${encodeURIComponent(storeId)}/catalog${qs ? `?${qs}` : ''}`,
  )
}

export async function saveStoreCatalogLocales(
  credentials: ConnectionCredentials,
  projectId: string,
  storeId: string,
  payload: {
    appId: string
    platform?: string | null
    version?: string | null
    locales: Record<string, Record<string, string>>
  },
): Promise<StoreCatalogResponse> {
  return apiJson<StoreCatalogResponse>(
    credentials,
    `/projects/${encodeURIComponent(projectId)}/stores/${encodeURIComponent(storeId)}/catalog/locales`,
    {
      method: 'PUT',
      body: JSON.stringify(payload),
    },
  )
}

export async function translateStoreCatalog(
  credentials: ConnectionCredentials,
  projectId: string,
  storeId: string,
  payload: TranslateCatalogRequest,
): Promise<TranslateCatalogResponse> {
  return apiJson<TranslateCatalogResponse>(
    credentials,
    `/projects/${encodeURIComponent(projectId)}/stores/${encodeURIComponent(storeId)}/catalog/translate`,
    {
      method: 'POST',
      body: JSON.stringify(payload),
    },
  )
}

export async function uploadStoreCatalogScreenshot(
  credentials: ConnectionCredentials,
  projectId: string,
  storeId: string,
  payload: {
    appId: string
    platform?: string | null
    version?: string | null
    locale: string
    deviceType: string
    fileName?: string
    imageBase64: string
  },
): Promise<CatalogScreenshotItem> {
  return apiJson<CatalogScreenshotItem>(
    credentials,
    `/projects/${encodeURIComponent(projectId)}/stores/${encodeURIComponent(storeId)}/catalog/screenshots`,
    {
      method: 'POST',
      body: JSON.stringify(payload),
    },
  )
}

export async function reorderStoreCatalogScreenshots(
  credentials: ConnectionCredentials,
  projectId: string,
  storeId: string,
  payload: {
    appId: string
    platform?: string | null
    version?: string | null
    locale: string
    deviceType: string
    orderedFileNames: string[]
  },
): Promise<ReorderCatalogScreenshotsResponse> {
  return apiJson<ReorderCatalogScreenshotsResponse>(
    credentials,
    `/projects/${encodeURIComponent(projectId)}/stores/${encodeURIComponent(storeId)}/catalog/screenshots/order`,
    {
      method: 'PUT',
      body: JSON.stringify(payload),
    },
  )
}

export async function deleteStoreCatalogScreenshot(
  credentials: ConnectionCredentials,
  projectId: string,
  storeId: string,
  params: {
    app: string
    platform?: string | null
    version?: string | null
    locale: string
    deviceType: string
    fileName: string
  },
): Promise<void> {
  const query = new URLSearchParams({
    app: params.app,
    locale: params.locale,
    deviceType: params.deviceType,
    fileName: params.fileName,
  })
  if (params.platform) query.set('platform', params.platform)
  if (params.version) query.set('version', params.version)
  const url = `${credentials.serverUrl.replace(/\/+$/, '')}/projects/${encodeURIComponent(projectId)}/stores/${encodeURIComponent(storeId)}/catalog/screenshots?${query.toString()}`
  const resp = await fetch(url, {
    method: 'DELETE',
    headers: { Authorization: `Bearer ${credentials.token}` },
  })
  if (!resp.ok) {
    let message = `HTTP ${resp.status}`
    try {
      const errBody = (await resp.json()) as { message?: string }
      if (errBody.message) message = errBody.message
    } catch {
      // ignore
    }
    throw new Error(message)
  }
}

export async function fetchScreenshotBlobUrl(
  credentials: ConnectionCredentials,
  projectId: string,
  storeId: string,
  params: {
    app: string
    platform?: string | null
    version?: string | null
    locale: string
    deviceType: string
    fileName: string
  },
): Promise<string> {
  const query = new URLSearchParams({
    app: params.app,
    locale: params.locale,
    deviceType: params.deviceType,
    fileName: params.fileName,
  })
  if (params.platform) query.set('platform', params.platform)
  if (params.version) query.set('version', params.version)
  const url = `${credentials.serverUrl.replace(/\/+$/, '')}/projects/${encodeURIComponent(projectId)}/stores/${encodeURIComponent(storeId)}/catalog/screenshots/content?${query.toString()}`
  const resp = await fetch(url, {
    headers: { Authorization: `Bearer ${credentials.token}` },
  })
  if (!resp.ok) {
    throw new Error(`Failed to load screenshot (${resp.status})`)
  }
  const blob = await resp.blob()
  return URL.createObjectURL(blob)
}

export async function syncStoreCatalog(
  credentials: ConnectionCredentials,
  projectId: string,
  storeId: string,
  payload: { appId: string; action: CatalogSyncAction },
): Promise<CatalogSyncResponse> {
  return apiJson<CatalogSyncResponse>(
    credentials,
    `/projects/${encodeURIComponent(projectId)}/stores/${encodeURIComponent(storeId)}/catalog/sync`,
    {
      method: 'POST',
      body: JSON.stringify(payload),
    },
  )
}
