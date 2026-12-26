import * as React from 'react'
import {
  ActionBar,
  Badge,
  Button,
  Callout,
  Card,
  Code,
  EmptyState,
  FormField,
  Select,
  Spinner,
  Tag,
  TextField,
} from '@dazzlabs/dazzui'
import {
  AlertCircleIcon,
  ArrowLeftIcon,
  ArrowRightIcon,
  CheckCircle2Icon,
  DownloadIcon,
  GripVerticalIcon,
  ImagePlusIcon,
  SaveIcon,
  SparklesIcon,
  Trash2Icon,
  UploadIcon,
} from 'lucide-react'
import { Inline, SectionHeader, Stack } from '#/components/page-body'
import type { ConnectionCredentials } from '#/lib/bootstrap'
import {
  DEVICE_FRAME_PRESETS,
  defaultPresetForStore,
  deleteStoreCatalogScreenshot,
  fetchScreenshotBlobUrl,
  moveArrayItem,
  renderFramedScreenshotCanvas,
  reorderStoreCatalogScreenshots,
  uploadStoreCatalogScreenshot,
  type CatalogScreenshotItem,
} from '#/lib/catalog-api'
import { useI18n } from '#/lib/i18n'

const GRADIENT_SWATCHES = [
  { label: 'Indigo Glow', start: '#1d4ed8', end: '#7c3aed' },
  { label: 'Emerald Sea', start: '#0f766e', end: '#0ea5e9' },
  { label: 'Sunset Coral', start: '#ea580c', end: '#db2777' },
  { label: 'Midnight Slate', start: '#0f172a', end: '#334155' },
  { label: 'Warm Amber', start: '#b45309', end: '#eab308' },
]

interface ScreenshotFramerProps {
  credentials: ConnectionCredentials
  projectId: string
  storeId: string
  appId: string
  platform: string | null
  version: string | null
  locales: string[]
  selectedLocale: string
  screenshots: CatalogScreenshotItem[]
  onReloadCatalog: () => Promise<void>
}

export function ScreenshotFramer({
  credentials,
  projectId,
  storeId,
  appId,
  platform,
  version,
  locales,
  selectedLocale,
  screenshots,
  onReloadCatalog,
}: ScreenshotFramerProps) {
  const { t } = useI18n()

  const defaultPreset = React.useMemo(() => defaultPresetForStore(storeId), [storeId])
  const [activeLocale, setActiveLocale] = React.useState(selectedLocale || locales[0] || 'en-US')
  const [presetId, setPresetId] = React.useState(defaultPreset.id)
  const [deviceType, setDeviceType] = React.useState(defaultPreset.deviceType)

  React.useEffect(() => {
    if (selectedLocale) {
      setActiveLocale(selectedLocale)
    }
  }, [selectedLocale])

  const activePreset = React.useMemo(
    () => DEVICE_FRAME_PRESETS.find((p) => p.id === presetId) ?? defaultPreset,
    [presetId, defaultPreset],
  )

  // Filtered screenshots for active locale + deviceType
  const groupScreenshots = React.useMemo(
    () =>
      screenshots
        .filter((s) => s.locale === activeLocale && s.deviceType === deviceType)
        .sort((a, b) => a.order - b.order),
    [screenshots, activeLocale, deviceType],
  )

  const [orderedItems, setOrderedItems] = React.useState<CatalogScreenshotItem[]>(groupScreenshots)
  const [orderDirty, setOrderDirty] = React.useState(false)
  const [dragIndex, setDragIndex] = React.useState<number | null>(null)
  const [savingOrder, setSavingOrder] = React.useState(false)
  const [uploading, setUploading] = React.useState(false)
  const [deletingName, setDeletingName] = React.useState<string | null>(null)
  const [feedback, setFeedback] = React.useState<{ tone: 'success' | 'danger'; text: string } | null>(
    null,
  )

  // Authenticated thumbnail object URLs
  const [thumbUrls, setThumbUrls] = React.useState<Record<string, string>>({})

  React.useEffect(() => {
    setOrderedItems(groupScreenshots)
    setOrderDirty(false)
  }, [groupScreenshots])

  React.useEffect(() => {
    let cancelled = false
    const createdUrls: string[] = []

    async function loadThumbs() {
      const next: Record<string, string> = {}
      for (const item of groupScreenshots) {
        try {
          const url = await fetchScreenshotBlobUrl(credentials, projectId, storeId, {
            app: appId,
            platform,
            version,
            locale: item.locale,
            deviceType: item.deviceType,
            fileName: item.fileName,
          })
          if (cancelled) {
            URL.revokeObjectURL(url)
            return
          }
          createdUrls.push(url)
          next[item.fileName] = url
        } catch {
          // ignore individual thumbnail fetch errors
        }
      }
      if (!cancelled) {
        setThumbUrls(next)
      }
    }

    void loadThumbs()
    return () => {
      cancelled = true
      for (const u of createdUrls) {
        URL.revokeObjectURL(u)
      }
    }
  }, [credentials, projectId, storeId, appId, platform, version, groupScreenshots])

  // Device frame composer state
  const canvasRef = React.useRef<HTMLCanvasElement | null>(null)
  const [title, setTitle] = React.useState('Ship Faster Everywhere')
  const [subtitle, setSubtitle] = React.useState('Automated builds, packaging, and store releases')
  const [bgStart, setBgStart] = React.useState(GRADIENT_SWATCHES[0].start)
  const [bgEnd, setBgEnd] = React.useState(GRADIENT_SWATCHES[0].end)
  const [textColor, setTextColor] = React.useState('#ffffff')
  const [frameColor, setFrameColor] = React.useState('#111827')
  const [exportSlug, setExportSlug] = React.useState('framed_feature')
  const [sourceImage, setSourceImage] = React.useState<HTMLImageElement | null>(null)
  const [sourceLabel, setSourceLabel] = React.useState<string | null>(null)
  const [savingFramed, setSavingFramed] = React.useState(false)

  // Re-render live canvas preview whenever composer options change
  React.useEffect(() => {
    const canvas = canvasRef.current
    if (!canvas) return
    renderFramedScreenshotCanvas(canvas, {
      preset: activePreset,
      title,
      subtitle,
      bgStart,
      bgEnd,
      textColor,
      frameColor,
      sourceImage,
    })
  }, [activePreset, title, subtitle, bgStart, bgEnd, textColor, frameColor, sourceImage])

  const loadImageFromUrl = React.useCallback((url: string, label: string) => {
    const img = new Image()
    img.crossOrigin = 'anonymous'
    img.onload = () => {
      setSourceImage(img)
      setSourceLabel(label)
    }
    img.src = url
  }, [])

  const handleComposerFilePick = (e: React.ChangeEvent<HTMLInputElement>) => {
    const file = e.target.files?.[0]
    if (!file) return
    const reader = new FileReader()
    reader.onload = () => {
      if (typeof reader.result === 'string') {
        loadImageFromUrl(reader.result, file.name)
      }
    }
    reader.readAsDataURL(file)
    e.target.value = ''
  }

  const handleRawUpload = async (e: React.ChangeEvent<HTMLInputElement>) => {
    const file = e.target.files?.[0]
    if (!file) return
    setUploading(true)
    setFeedback(null)
    try {
      const dataUrl = await new Promise<string>((resolve, reject) => {
        const reader = new FileReader()
        reader.onload = () => resolve(String(reader.result ?? ''))
        reader.onerror = () => reject(new Error('Failed to read selected file'))
        reader.readAsDataURL(file)
      })
      await uploadStoreCatalogScreenshot(credentials, projectId, storeId, {
        appId,
        platform,
        version,
        locale: activeLocale,
        deviceType,
        fileName: file.name,
        imageBase64: dataUrl,
      })
      await onReloadCatalog()
      setFeedback({ tone: 'success', text: t('Screenshot uploaded to catalog.') })
    } catch (err) {
      setFeedback({
        tone: 'danger',
        text: err instanceof Error ? err.message : 'Failed to upload screenshot',
      })
    } finally {
      setUploading(false)
      e.target.value = ''
    }
  }

  const handleMove = (fromIdx: number, toIdx: number) => {
    setOrderedItems((prev) => moveArrayItem(prev, fromIdx, toIdx))
    setOrderDirty(true)
  }

  const handleSaveOrder = async () => {
    setSavingOrder(true)
    setFeedback(null)
    try {
      await reorderStoreCatalogScreenshots(credentials, projectId, storeId, {
        appId,
        platform,
        version,
        locale: activeLocale,
        deviceType,
        orderedFileNames: orderedItems.map((i) => i.fileName),
      })
      setOrderDirty(false)
      await onReloadCatalog()
      setFeedback({ tone: 'success', text: t('Screenshot order saved.') })
    } catch (err) {
      setFeedback({
        tone: 'danger',
        text: err instanceof Error ? err.message : 'Failed to reorder screenshots',
      })
    } finally {
      setSavingOrder(false)
    }
  }

  const handleDelete = async (fileName: string) => {
    setDeletingName(fileName)
    setFeedback(null)
    try {
      await deleteStoreCatalogScreenshot(credentials, projectId, storeId, {
        app: appId,
        platform,
        version,
        locale: activeLocale,
        deviceType,
        fileName,
      })
      await onReloadCatalog()
      setFeedback({ tone: 'success', text: t('Screenshot deleted.') })
    } catch (err) {
      setFeedback({
        tone: 'danger',
        text: err instanceof Error ? err.message : 'Failed to delete screenshot',
      })
    } finally {
      setDeletingName(null)
    }
  }

  const handleExportPng = () => {
    const canvas = canvasRef.current
    if (!canvas) return
    const url = canvas.toDataURL('image/png')
    const anchor = document.createElement('a')
    anchor.href = url
    anchor.download = `${exportSlug.trim() || 'framed'}_${activePreset.width}x${activePreset.height}.png`
    anchor.click()
  }

  const handleSaveFramedToCatalog = async () => {
    const canvas = canvasRef.current
    if (!canvas) return
    setSavingFramed(true)
    setFeedback(null)
    try {
      const dataUrl = canvas.toDataURL('image/png')
      await uploadStoreCatalogScreenshot(credentials, projectId, storeId, {
        appId,
        platform,
        version,
        locale: activeLocale,
        deviceType,
        fileName: `${exportSlug.trim() || 'framed'}.png`,
        imageBase64: dataUrl,
      })
      await onReloadCatalog()
      setFeedback({
        tone: 'success',
        text: t('Framed PNG saved to catalog screenshots.'),
      })
    } catch (err) {
      setFeedback({
        tone: 'danger',
        text: err instanceof Error ? err.message : 'Failed to save framed screenshot',
      })
    } finally {
      setSavingFramed(false)
    }
  }

  const availableDeviceTypes = React.useMemo(() => {
    const set = new Set<string>([deviceType])
    for (const preset of DEVICE_FRAME_PRESETS) {
      if (preset.storeIds.includes(storeId)) {
        set.add(preset.deviceType)
      }
    }
    for (const s of screenshots) {
      set.add(s.deviceType)
    }
    return Array.from(set)
  }, [deviceType, storeId, screenshots])

  const localeOptions = React.useMemo(() => {
    const set = new Set<string>([activeLocale, ...locales])
    return Array.from(set).filter(Boolean).sort()
  }, [activeLocale, locales])

  return (
    <Stack gap="var(--spacing-5)">
      {feedback ? (
        <Callout
          tint={feedback.tone}
          icon={
            feedback.tone === 'success' ? (
              <CheckCircle2Icon size={16} />
            ) : (
              <AlertCircleIcon size={16} />
            )
          }
        >
          {feedback.text}
        </Callout>
      ) : null}

      {/* Gallery & Drag-and-Drop Reorder */}
      <Card variant="outlined" size="large">
        <Stack gap="var(--spacing-4)">
          <SectionHeader
            title={t('Screenshot Gallery')}
            actions={
              <ActionBar>
                {orderDirty ? (
                  <Button
                    size="small"
                    variant="filled"
                    disabled={savingOrder}
                    onClick={() => void handleSaveOrder()}
                  >
                    {savingOrder ? <Spinner size="small" /> : <SaveIcon size={13} />}
                    {t('Save order')}
                  </Button>
                ) : null}
                <label style={{ display: 'inline-flex' }}>
                  <input
                    type="file"
                    accept="image/png,image/jpeg,image/webp"
                    style={{ display: 'none' }}
                    onChange={(e) => void handleRawUpload(e)}
                  />
                  <Button
                    size="small"
                    variant="normal"
                    disabled={uploading}
                    onClick={(e) => {
                      const input = e.currentTarget.parentElement?.querySelector('input')
                      input?.click()
                    }}
                  >
                    {uploading ? <Spinner size="small" /> : <UploadIcon size={13} />}
                    {t('Upload screenshot')}
                  </Button>
                </label>
              </ActionBar>
            }
          />
          <span style={{ fontSize: '12px', color: 'var(--color-content-subtle)' }}>
            {t(
              'Drag cards or use arrows to reorder screenshots. Filenames are prefixed 001_, 002_, … automatically for store push.',
            )}
          </span>

          <div
            style={{
              display: 'grid',
              gridTemplateColumns: 'repeat(auto-fit, minmax(200px, 1fr))',
              gap: 'var(--spacing-3)',
            }}
          >
            <FormField label={t('Locale')}>
              <Select
                value={activeLocale}
                onValueChange={setActiveLocale}
                options={localeOptions.map((loc) => ({ value: loc, label: loc }))}
              />
            </FormField>
            <FormField label={t('Device display type')}>
              <Select
                value={deviceType}
                onValueChange={setDeviceType}
                options={availableDeviceTypes.map((dt) => ({ value: dt, label: dt }))}
              />
            </FormField>
          </div>

          {orderedItems.length === 0 ? (
            <EmptyState
              title={t('No screenshots for this locale and device type.')}
              description={t(
                'Upload a raw screenshot or generate one with the Device Frame Composer below.',
              )}
            />
          ) : (
            <div
              style={{
                display: 'grid',
                gridTemplateColumns: 'repeat(auto-fill, minmax(190px, 1fr))',
                gap: 'var(--spacing-3)',
              }}
            >
              {orderedItems.map((item, idx) => {
                const thumb = thumbUrls[item.fileName]
                return (
                  <div
                    key={item.fileName}
                    draggable
                    onDragStart={() => setDragIndex(idx)}
                    onDragOver={(e) => e.preventDefault()}
                    onDrop={() => {
                      if (dragIndex !== null && dragIndex !== idx) {
                        handleMove(dragIndex, idx)
                      }
                      setDragIndex(null)
                    }}
                    style={{
                      border: '1px solid var(--color-border-subtle)',
                      borderRadius: 'var(--radius-medium, 8px)',
                      padding: 'var(--spacing-2-5, 10px)',
                      background: 'var(--color-surface-raised)',
                      cursor: 'grab',
                      display: 'flex',
                      flexDirection: 'column',
                      gap: 'var(--spacing-2)',
                    }}
                  >
                    <div
                      style={{
                        display: 'flex',
                        alignItems: 'center',
                        justifyContent: 'space-between',
                        gap: 'var(--spacing-1)',
                      }}
                    >
                      <Inline gap="var(--spacing-1)">
                        <GripVerticalIcon size={13} style={{ opacity: 0.5 }} />
                        <Badge size="small" variant="tinted" tint="neutral">
                          #{idx + 1}
                        </Badge>
                      </Inline>
                      {item.width && item.height ? (
                        <Tag size="small">
                          {item.width}×{item.height}
                        </Tag>
                      ) : null}
                    </div>

                    <div
                      style={{
                        height: '160px',
                        borderRadius: '6px',
                        overflow: 'hidden',
                        background: 'var(--color-surface-sunken, #111827)',
                        display: 'flex',
                        alignItems: 'center',
                        justifyContent: 'center',
                      }}
                    >
                      {thumb ? (
                        <img
                          src={thumb}
                          alt={item.fileName}
                          style={{
                            maxWidth: '100%',
                            maxHeight: '100%',
                            objectFit: 'contain',
                          }}
                        />
                      ) : (
                        <Spinner size="small" />
                      )}
                    </div>

                    <Code style={{ fontSize: '11px', overflowWrap: 'anywhere' }}>
                      {item.fileName}
                    </Code>

                    <div
                      style={{
                        display: 'flex',
                        alignItems: 'center',
                        justifyContent: 'space-between',
                        gap: 'var(--spacing-1)',
                      }}
                    >
                      <Inline gap="var(--spacing-1)">
                        <Button
                          size="small"
                          variant="normal"
                          disabled={idx === 0}
                          onClick={() => handleMove(idx, idx - 1)}
                          aria-label="Move left"
                        >
                          <ArrowLeftIcon size={12} />
                        </Button>
                        <Button
                          size="small"
                          variant="normal"
                          disabled={idx === orderedItems.length - 1}
                          onClick={() => handleMove(idx, idx + 1)}
                          aria-label="Move right"
                        >
                          <ArrowRightIcon size={12} />
                        </Button>
                      </Inline>

                      <Inline gap="var(--spacing-1)">
                        {thumb ? (
                          <Button
                            size="small"
                            variant="normal"
                            onClick={() => loadImageFromUrl(thumb, item.fileName)}
                            title={t('Use in Device Framer')}
                          >
                            <SparklesIcon size={12} />
                          </Button>
                        ) : null}
                        <Button
                          size="small"
                          variant="normal"
                          disabled={deletingName === item.fileName}
                          onClick={() => void handleDelete(item.fileName)}
                          aria-label="Delete screenshot"
                        >
                          {deletingName === item.fileName ? (
                            <Spinner size="small" />
                          ) : (
                            <Trash2Icon size={12} />
                          )}
                        </Button>
                      </Inline>
                    </div>
                  </div>
                )
              })}
            </div>
          )}
        </Stack>
      </Card>

      {/* Device Frame + Headline/Subtitle PNG Composer */}
      <Card variant="outlined" size="large">
        <Stack gap="var(--spacing-4)">
          <SectionHeader
            title={t('Device Frame Screenshot Composer')}
            actions={
              <ActionBar>
                <Button size="small" variant="normal" onClick={handleExportPng}>
                  <DownloadIcon size={13} />
                  {t('Export PNG')}
                </Button>
                <Button
                  size="small"
                  variant="filled"
                  disabled={savingFramed}
                  onClick={() => void handleSaveFramedToCatalog()}
                >
                  {savingFramed ? <Spinner size="small" /> : <SaveIcon size={13} />}
                  {t('Save to Catalog')}
                </Button>
              </ActionBar>
            }
          />
          <span style={{ fontSize: '12px', color: 'var(--color-content-subtle)' }}>
            {t(
              'Wrap raw app screenshots in compliant store resolutions with device bezels, gradient backgrounds, and marketing headlines.',
            )}
          </span>

          <div
            style={{
              display: 'grid',
              gridTemplateColumns: 'minmax(280px, 1fr) minmax(260px, 380px)',
              gap: 'var(--spacing-5)',
              alignItems: 'start',
            }}
          >
            <Stack gap="var(--spacing-3)">
              <FormField label={t('Target resolution preset')}>
                <Select
                  value={presetId}
                  onValueChange={(nextId) => {
                    setPresetId(nextId)
                    const preset = DEVICE_FRAME_PRESETS.find((p) => p.id === nextId)
                    if (preset) {
                      setDeviceType(preset.deviceType)
                    }
                  }}
                  options={DEVICE_FRAME_PRESETS.map((p) => ({
                    value: p.id,
                    label: p.label,
                  }))}
                />
              </FormField>

              <FormField label={t('Source screenshot image')}>
                <Inline gap="var(--spacing-2)">
                  <label style={{ display: 'inline-flex' }}>
                    <input
                      type="file"
                      accept="image/png,image/jpeg,image/webp"
                      style={{ display: 'none' }}
                      onChange={handleComposerFilePick}
                    />
                    <Button
                      size="small"
                      variant="normal"
                      onClick={(e) => {
                        const input = e.currentTarget.parentElement?.querySelector('input')
                        input?.click()
                      }}
                    >
                      <ImagePlusIcon size={13} />
                      {t('Choose image…')}
                    </Button>
                  </label>
                  <span style={{ fontSize: '12px', color: 'var(--color-content-subtle)' }}>
                    {sourceLabel ?? t('Or click ✨ on any gallery screenshot above')}
                  </span>
                </Inline>
              </FormField>

              <FormField label={t('Headline')}>
                <TextField value={title} onValueChange={setTitle} />
              </FormField>

              <FormField label={t('Subtitle')}>
                <TextField value={subtitle} onValueChange={setSubtitle} />
              </FormField>

              <FormField label={t('Output filename slug')}>
                <TextField value={exportSlug} onValueChange={setExportSlug} />
              </FormField>

              <FormField label={t('Background gradient')}>
                <Stack gap="var(--spacing-2)">
                  <Inline gap="var(--spacing-2)">
                    {GRADIENT_SWATCHES.map((swatch) => (
                      <button
                        key={swatch.label}
                        type="button"
                        title={swatch.label}
                        onClick={() => {
                          setBgStart(swatch.start)
                          setBgEnd(swatch.end)
                        }}
                        style={{
                          width: '28px',
                          height: '28px',
                          borderRadius: '6px',
                          border:
                            bgStart === swatch.start && bgEnd === swatch.end
                              ? '2px solid var(--color-content-primary)'
                              : '1px solid var(--color-border-subtle)',
                          background: `linear-gradient(135deg, ${swatch.start}, ${swatch.end})`,
                          cursor: 'pointer',
                        }}
                      />
                    ))}
                  </Inline>
                  <Inline gap="var(--spacing-3)">
                    <label style={{ fontSize: '12px', display: 'flex', alignItems: 'center', gap: '6px' }}>
                      {t('Start')}
                      <input
                        type="color"
                        value={bgStart}
                        onChange={(e) => setBgStart(e.target.value)}
                      />
                    </label>
                    <label style={{ fontSize: '12px', display: 'flex', alignItems: 'center', gap: '6px' }}>
                      {t('End')}
                      <input
                        type="color"
                        value={bgEnd}
                        onChange={(e) => setBgEnd(e.target.value)}
                      />
                    </label>
                    <label style={{ fontSize: '12px', display: 'flex', alignItems: 'center', gap: '6px' }}>
                      {t('Text')}
                      <input
                        type="color"
                        value={textColor}
                        onChange={(e) => setTextColor(e.target.value)}
                      />
                    </label>
                    <label style={{ fontSize: '12px', display: 'flex', alignItems: 'center', gap: '6px' }}>
                      {t('Bezel')}
                      <input
                        type="color"
                        value={frameColor}
                        onChange={(e) => setFrameColor(e.target.value)}
                      />
                    </label>
                  </Inline>
                </Stack>
              </FormField>
            </Stack>

            {/* Live scaled canvas preview */}
            <Stack gap="var(--spacing-2)">
              <div
                style={{
                  display: 'flex',
                  alignItems: 'center',
                  justifyContent: 'space-between',
                }}
              >
                <span style={{ fontSize: '12px', color: 'var(--color-content-subtle)' }}>
                  {t('Live preview')}
                </span>
                <Tag size="small">
                  {activePreset.width} × {activePreset.height} PNG
                </Tag>
              </div>
              <div
                style={{
                  border: '1px solid var(--color-border-subtle)',
                  borderRadius: 'var(--radius-medium, 8px)',
                  padding: 'var(--spacing-3)',
                  background: 'var(--color-surface-sunken, rgba(0,0,0,0.04))',
                  display: 'flex',
                  justifyContent: 'center',
                }}
              >
                <canvas
                  ref={canvasRef}
                  style={{
                    maxWidth: '100%',
                    maxHeight: '440px',
                    width: 'auto',
                    height: 'auto',
                    borderRadius: '6px',
                    boxShadow: '0 8px 24px rgba(0,0,0,0.18)',
                  }}
                />
              </div>
            </Stack>
          </div>
        </Stack>
      </Card>
    </Stack>
  )
}
