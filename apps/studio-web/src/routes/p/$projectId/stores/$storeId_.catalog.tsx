import * as React from 'react'
import { createFileRoute } from '@tanstack/react-router'
import {
  ActionBar,
  Badge,
  Button,
  Callout,
  Card,
  Code,
  CodeBlock,
  Divider,
  EmptyState,
  FormField,
  PillTabs,
  Select,
  Spinner,
  Switch,
  Table,
  TableCell,
  TableHead,
  TableRow,
  Tag,
  TextField,
} from '@dazzlabs/dazzui'
import {
  AlertCircleIcon,
  AlertTriangleIcon,
  CheckCircle2Icon,
  CloudDownloadIcon,
  CloudUploadIcon,
  CopyIcon,
  GlobeIcon,
  LanguagesIcon,
  PlusIcon,
  RefreshCwIcon,
  SaveIcon,
  SparklesIcon,
} from 'lucide-react'
import { Inline, PageBody, PageTitle, SectionHeader, Stack } from '#/components/page-body'
import { PageHeader } from '#/components/page-header'
import { ScreenshotFramer } from '#/components/screenshot-framer'
import {
  evaluateFieldRule,
  fetchStoreCatalog,
  saveStoreCatalogLocales,
  syncStoreCatalog,
  translateStoreCatalog,
  validateLocalesClient,
  type CatalogSyncAction,
  type CatalogSyncResponse,
  type StoreCatalogResponse,
  type TranslateCatalogResponse,
} from '#/lib/catalog-api'
import { useConnection } from '#/lib/connection'
import { useI18n } from '#/lib/i18n'
import { useCurrentProject } from '#/lib/project-context'

export const Route = createFileRoute('/p/$projectId/stores/$storeId_/catalog')({
  component: StoreCatalogEditorPage,
})

const COMMON_LOCALES = [
  'en-US',
  'zh-Hans',
  'zh-Hant',
  'ja',
  'ko',
  'de-DE',
  'fr-FR',
  'es-ES',
  'pt-BR',
]

function storeDisplayName(storeId: string): string {
  switch (storeId) {
    case 'appstore':
      return 'App Store Connect'
    case 'googleplay':
      return 'Google Play Console'
    case 'appgallery':
      return 'Huawei AppGallery Connect'
    case 'msstore':
      return 'Microsoft Store'
    default:
      return storeId
  }
}

function StoreCatalogEditorPage() {
  const { storeId } = Route.useParams()
  const project = useCurrentProject()
  const { credentials } = useConnection()
  const { t } = useI18n()

  const [tab, setTab] = React.useState<'editor' | 'matrix' | 'screenshots'>('editor')
  const [catalog, setCatalog] = React.useState<StoreCatalogResponse | null>(null)
  const [selectedApp, setSelectedApp] = React.useState<string>('')
  const [selectedPlatform, setSelectedPlatform] = React.useState<string>('')
  const [selectedVersion, setSelectedVersion] = React.useState<string>('')
  const [customAppInput, setCustomAppInput] = React.useState<string>('')

  const [draftLocales, setDraftLocales] = React.useState<Record<string, Record<string, string>>>(
    {},
  )
  const [activeLocale, setActiveLocale] = React.useState<string>('en-US')
  const [newLocaleInput, setNewLocaleInput] = React.useState<string>('')
  const [dirty, setDirty] = React.useState(false)

  const [loading, setLoading] = React.useState(true)
  const [saving, setSaving] = React.useState(false)
  const [syncingAction, setSyncingAction] = React.useState<CatalogSyncAction | null>(null)
  const [syncResult, setSyncResult] = React.useState<CatalogSyncResponse | null>(null)
  const [error, setError] = React.useState<string | null>(null)
  const [notice, setNotice] = React.useState<string | null>(null)

  // Batch translation state
  const [translateSource, setTranslateSource] = React.useState<string>('en-US')
  const [translateTargets, setTranslateTargets] = React.useState<string[]>([])
  const [translateBaseUrl, setTranslateBaseUrl] = React.useState('https://api.openai.com/v1')
  const [translateModel, setTranslateModel] = React.useState('gpt-4o-mini')
  const [translateApiKey, setTranslateApiKey] = React.useState('')
  const [translateOverwrite, setTranslateOverwrite] = React.useState(false)
  const [translating, setTranslating] = React.useState(false)
  const [translateResult, setTranslateResult] = React.useState<TranslateCatalogResponse | null>(
    null,
  )
  const [copiedPrompt, setCopiedPrompt] = React.useState(false)

  const loadCatalog = React.useCallback(
    async (opts?: { app?: string; platform?: string; version?: string }) => {
      if (!credentials) return
      setLoading(true)
      setError(null)
      try {
        const resp = await fetchStoreCatalog(credentials, project.id, storeId, {
          app: opts?.app || selectedApp || undefined,
          platform: opts?.platform || selectedPlatform || undefined,
          version: opts?.version || selectedVersion || undefined,
        })
        setCatalog(resp)
        setSelectedApp(resp.appId)
        setCustomAppInput(resp.appId)
        setSelectedPlatform(resp.platform ?? '')
        setSelectedVersion(resp.version ?? '')

        const map: Record<string, Record<string, string>> = {}
        for (const loc of resp.locales) {
          map[loc.locale] = { ...loc.fields }
        }
        setDraftLocales(map)
        setDirty(false)

        const localeNames = Object.keys(map).sort()
        setActiveLocale((prev) =>
          prev && map[prev] ? prev : (localeNames[0] ?? 'en-US'),
        )
        setTranslateSource((prev) =>
          prev && map[prev] ? prev : (localeNames[0] ?? 'en-US'),
        )
        setTranslateTargets((prev) => {
          const valid = prev.filter((l) => l !== (localeNames[0] ?? 'en-US'))
          if (valid.length > 0) return valid
          return localeNames.slice(1)
        })
      } catch (err) {
        setError(err instanceof Error ? err.message : 'Failed to load store catalog')
      } finally {
        setLoading(false)
      }
    },
    [credentials, project.id, storeId, selectedApp, selectedPlatform, selectedVersion],
  )

  React.useEffect(() => {
    void loadCatalog()
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [credentials, project.id, storeId])

  const localeKeys = React.useMemo(
    () => Object.keys(draftLocales).sort(),
    [draftLocales],
  )

  const liveValidation = React.useMemo(() => {
    if (!catalog) {
      return { errorCount: 0, warningCount: 0, valid: true, issues: [] }
    }
    return validateLocalesClient(catalog.fieldRules, draftLocales)
  }, [catalog, draftLocales])

  const handleFieldChange = (locale: string, fieldKey: string, value: string) => {
    setDraftLocales((prev) => ({
      ...prev,
      [locale]: {
        ...(prev[locale] ?? {}),
        [fieldKey]: value,
      },
    }))
    setDirty(true)
    setNotice(null)
  }

  const handleAddLocale = (localeToAdd: string) => {
    const clean = localeToAdd.trim()
    if (!clean) return
    if (!draftLocales[clean]) {
      const emptyFields: Record<string, string> = {}
      for (const rule of catalog?.fieldRules ?? []) {
        emptyFields[rule.key] = ''
      }
      setDraftLocales((prev) => ({ ...prev, [clean]: emptyFields }))
      setDirty(true)
    }
    setActiveLocale(clean)
    setNewLocaleInput('')
    if (clean !== translateSource && !translateTargets.includes(clean)) {
      setTranslateTargets((prev) => [...prev, clean])
    }
  }

  const handleSave = async () => {
    if (!credentials || !catalog) return
    setSaving(true)
    setError(null)
    setNotice(null)
    try {
      const updated = await saveStoreCatalogLocales(credentials, project.id, storeId, {
        appId: catalog.appId,
        platform: catalog.platform,
        version: catalog.version,
        locales: draftLocales,
      })
      setCatalog(updated)
      const nextMap: Record<string, Record<string, string>> = {}
      for (const loc of updated.locales) {
        nextMap[loc.locale] = { ...loc.fields }
      }
      setDraftLocales(nextMap)
      setDirty(false)
      setNotice(t('Catalog locales saved to disk.'))
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Failed to save catalog')
    } finally {
      setSaving(false)
    }
  }

  const handleSync = async (action: CatalogSyncAction) => {
    if (!credentials || !catalog) return
    setSyncingAction(action)
    setSyncResult(null)
    setError(null)
    try {
      const resp = await syncStoreCatalog(credentials, project.id, storeId, {
        appId: catalog.appId,
        action,
      })
      setSyncResult(resp)
      if (resp.success && action === 'pull') {
        await loadCatalog({
          app: catalog.appId,
          platform: catalog.platform ?? undefined,
          version: catalog.version ?? undefined,
        })
      }
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Failed to run catalog sync')
    } finally {
      setSyncingAction(null)
    }
  }

  const handleBatchTranslate = async () => {
    if (!credentials || !catalog) return
    const targets = translateTargets.filter((loc) => loc !== translateSource)
    if (targets.length === 0) {
      setError(t('Select at least one target locale to translate.'))
      return
    }
    setTranslating(true)
    setError(null)
    setTranslateResult(null)
    try {
      const resp = await translateStoreCatalog(credentials, project.id, storeId, {
        appId: catalog.appId,
        platform: catalog.platform,
        version: catalog.version,
        sourceLocale: translateSource,
        targetLocales: targets,
        fields: catalog.fieldRules.map((r) => r.key),
        sourceFields: draftLocales[translateSource],
        overwriteExisting: translateOverwrite,
        apply: false,
        apiBaseUrl: translateBaseUrl.trim() || undefined,
        model: translateModel.trim() || undefined,
        apiKey: translateApiKey.trim() || undefined,
      })
      setTranslateResult(resp)
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Translation request failed')
    } finally {
      setTranslating(false)
    }
  }

  const handleApplyTranslations = () => {
    if (!translateResult) return
    setDraftLocales((prev) => {
      const next = { ...prev }
      for (const [locale, fields] of Object.entries(translateResult.translations)) {
        next[locale] = {
          ...(next[locale] ?? {}),
          ...fields,
        }
      }
      return next
    })
    setDirty(true)
    setNotice(
      t('Translations applied to editor draft. Review character counts and click Save.'),
    )
  }

  const handleCopyPrompt = async () => {
    if (!translateResult?.prompt) return
    try {
      await navigator.clipboard.writeText(translateResult.prompt)
      setCopiedPrompt(true)
      window.setTimeout(() => setCopiedPrompt(false), 1800)
    } catch {
      // ignore clipboard errors
    }
  }

  const appOptions = React.useMemo(() => {
    const set = new Set<string>(catalog?.availableApps ?? [])
    if (selectedApp) set.add(selectedApp)
    return Array.from(set).sort()
  }, [catalog?.availableApps, selectedApp])

  return (
    <>
      <PageHeader
        crumbs={[
          { label: t('Projects'), to: '/' },
          {
            label: project.name,
            to: '/p/$projectId',
            params: { projectId: project.id },
          },
          {
            label: t('Stores'),
            to: '/p/$projectId/stores',
            params: { projectId: project.id },
          },
          {
            label: storeDisplayName(storeId),
            to: '/p/$projectId/stores/$storeId',
            params: { projectId: project.id, storeId },
          },
          { label: t('Catalog Editor') },
        ]}
        actions={
          <ActionBar>
            <Button
              size="small"
              variant="normal"
              disabled={syncingAction !== null || loading}
              onClick={() => void handleSync('pull')}
            >
              {syncingAction === 'pull' ? (
                <Spinner size="small" />
              ) : (
                <CloudDownloadIcon size={13} />
              )}
              {t('Pull')}
            </Button>
            <Button
              size="small"
              variant="normal"
              disabled={syncingAction !== null || loading}
              onClick={() => void handleSync('push_dry_run')}
            >
              {syncingAction === 'push_dry_run' ? (
                <Spinner size="small" />
              ) : (
                <CloudUploadIcon size={13} />
              )}
              {t('Dry-run Push')}
            </Button>
            <Button
              size="small"
              variant="normal"
              disabled={syncingAction !== null || loading || !liveValidation.valid}
              onClick={() => void handleSync('push')}
            >
              {syncingAction === 'push' ? (
                <Spinner size="small" />
              ) : (
                <CloudUploadIcon size={13} />
              )}
              {t('Push')}
            </Button>
            <Button
              size="small"
              variant="filled"
              disabled={saving || loading || !dirty}
              onClick={() => void handleSave()}
            >
              {saving ? <Spinner size="small" /> : <SaveIcon size={13} />}
              {saving ? t('Saving…') : t('Save')}
            </Button>
            <Button
              size="small"
              variant="normal"
              disabled={loading}
              onClick={() => void loadCatalog()}
            >
              {loading ? <Spinner size="small" /> : <RefreshCwIcon size={13} />}
              {t('Refresh')}
            </Button>
          </ActionBar>
        }
      />

      <PageBody>
        {loading && !catalog ? (
          <Card variant="outlined" size="large">
            <Spinner size="medium" />
          </Card>
        ) : !catalog || !credentials ? (
          <Callout tint="danger" icon={<AlertCircleIcon size={16} />} title={t('Error')}>
            {error ?? t('Unable to load store catalog.')}
          </Callout>
        ) : (
          <Stack gap="var(--spacing-5)">
            <PageTitle
              title={`${storeDisplayName(storeId)} · ${t('Catalog Editor')}`}
              description={
                <Inline gap="var(--spacing-2)">
                  <Code>{catalog.catalogRoot}</Code>
                  <Badge
                    size="small"
                    variant="tinted"
                    tint={
                      liveValidation.errorCount > 0
                        ? 'danger'
                        : liveValidation.warningCount > 0
                          ? 'warning'
                          : 'success'
                    }
                  >
                    {liveValidation.errorCount > 0
                      ? `${liveValidation.errorCount} ${t('Errors')}`
                      : liveValidation.warningCount > 0
                        ? `${liveValidation.warningCount} ${t('Warnings')}`
                        : t('All limits passed')}
                  </Badge>
                  {dirty ? (
                    <Badge size="small" variant="tinted" tint="warning">
                      {t('Unsaved changes')}
                    </Badge>
                  ) : null}
                </Inline>
              }
            />

            {error ? (
              <Callout tint="danger" icon={<AlertCircleIcon size={16} />} title={t('Error')}>
                {error}
              </Callout>
            ) : null}

            {notice ? (
              <Callout tint="success" icon={<CheckCircle2Icon size={16} />}>
                {notice}
              </Callout>
            ) : null}

            {syncResult ? (
              <Callout
                tint={syncResult.success ? 'success' : 'warning'}
                icon={
                  syncResult.success ? (
                    <CheckCircle2Icon size={16} />
                  ) : (
                    <AlertTriangleIcon size={16} />
                  )
                }
                title={syncResult.message}
              >
                <Stack gap="var(--spacing-2)">
                  <Code>{syncResult.command}</Code>
                  {syncResult.stdout ? <CodeBlock code={syncResult.stdout} /> : null}
                  {syncResult.stderr ? <CodeBlock code={syncResult.stderr} /> : null}
                </Stack>
              </Callout>
            ) : null}

            {/* App & Version Selector + Mode Tabs */}
            <Card variant="outlined" size="medium">
              <div
                style={{
                  display: 'flex',
                  flexWrap: 'wrap',
                  alignItems: 'flex-end',
                  justifyContent: 'space-between',
                  gap: 'var(--spacing-3)',
                }}
              >
                <Inline gap="var(--spacing-3)">
                  {appOptions.length > 0 ? (
                    <FormField label={t('App identifier')}>
                      <Select
                        value={selectedApp}
                        onValueChange={(nextApp) => {
                          setSelectedApp(nextApp)
                          void loadCatalog({ app: nextApp })
                        }}
                        options={appOptions.map((a) => ({ value: a, label: a }))}
                      />
                    </FormField>
                  ) : null}
                  <FormField label={t('Open app ID')}>
                    <Inline gap="var(--spacing-2)">
                      <TextField
                        value={customAppInput}
                        onValueChange={setCustomAppInput}
                        placeholder="com.example.app"
                      />
                      <Button
                        size="small"
                        variant="normal"
                        onClick={() => {
                          const target = customAppInput.trim()
                          if (target) {
                            setSelectedApp(target)
                            void loadCatalog({ app: target })
                          }
                        }}
                      >
                        {t('Load')}
                      </Button>
                    </Inline>
                  </FormField>
                  {storeId === 'appstore' && catalog.availableVersions.length > 0 ? (
                    <FormField label={t('Version')}>
                      <Select
                        value={`${catalog.platform ?? 'IOS'}::${catalog.version ?? '1.0.0'}`}
                        onValueChange={(val) => {
                          const [p, v] = val.split('::')
                          setSelectedPlatform(p)
                          setSelectedVersion(v)
                          void loadCatalog({ app: catalog.appId, platform: p, version: v })
                        }}
                        options={catalog.availableVersions.map((opt) => ({
                          value: `${opt.platform}::${opt.version}`,
                          label: `${opt.platform} ${opt.version}`,
                        }))}
                      />
                    </FormField>
                  ) : null}
                </Inline>

                <PillTabs<'editor' | 'matrix' | 'screenshots'>
                  value={tab}
                  onValueChange={setTab}
                  items={[
                    {
                      value: 'editor',
                      label: t('Locale Editor'),
                      count: localeKeys.length,
                    },
                    {
                      value: 'matrix',
                      label: t('Matrix & Translate'),
                    },
                    {
                      value: 'screenshots',
                      label: t('Screenshots & Framer'),
                      count: catalog.screenshots.length,
                    },
                  ]}
                />
              </div>
            </Card>

            {/* TAB 1: Real-time Locale Editor */}
            {tab === 'editor' ? (
              <div
                style={{
                  display: 'grid',
                  gridTemplateColumns: 'minmax(220px, 260px) 1fr',
                  gap: 'var(--spacing-4)',
                  alignItems: 'start',
                }}
              >
                <Card variant="outlined" size="medium">
                  <Stack gap="var(--spacing-3)">
                    <SectionHeader title={t('Locales')} />

                    <Inline gap="var(--spacing-2)">
                      <TextField
                        value={newLocaleInput}
                        onValueChange={setNewLocaleInput}
                        placeholder="zh-Hans"
                      />
                      <Button
                        size="small"
                        variant="normal"
                        onClick={() => handleAddLocale(newLocaleInput)}
                      >
                        <PlusIcon size={13} />
                      </Button>
                    </Inline>

                    <div style={{ display: 'flex', flexWrap: 'wrap', gap: '4px' }}>
                      {COMMON_LOCALES.filter((l) => !draftLocales[l])
                        .slice(0, 6)
                        .map((loc) => (
                          <Button
                            key={loc}
                            size="small"
                            variant="normal"
                            onClick={() => handleAddLocale(loc)}
                          >
                            + {loc}
                          </Button>
                        ))}
                    </div>

                    <Divider />

                    {localeKeys.length === 0 ? (
                      <EmptyState title={t('No locales yet.')} />
                    ) : (
                      <Stack gap="var(--spacing-1)">
                        {localeKeys.map((loc) => {
                          const locFields = draftLocales[loc] ?? {}
                          let filled = 0
                          let errs = 0
                          for (const r of catalog.fieldRules) {
                            const val = locFields[r.key] ?? ''
                            if (val.trim().length > 0) filled += 1
                            if (evaluateFieldRule(r, val).state === 'over') errs += 1
                          }
                          const active = loc === activeLocale
                          return (
                            <button
                              key={loc}
                              type="button"
                              onClick={() => setActiveLocale(loc)}
                              style={{
                                display: 'flex',
                                alignItems: 'center',
                                justifyContent: 'space-between',
                                padding: '8px 10px',
                                borderRadius: '6px',
                                border: active
                                  ? '1px solid var(--color-accent-border, var(--color-border-strong))'
                                  : '1px solid transparent',
                                background: active
                                  ? 'var(--color-surface-raised)'
                                  : 'transparent',
                                cursor: 'pointer',
                                textAlign: 'left',
                                color: 'inherit',
                              }}
                            >
                              <Inline gap="var(--spacing-2)">
                                <GlobeIcon size={13} />
                                <strong style={{ fontSize: '13px' }}>{loc}</strong>
                              </Inline>
                              <Inline gap="var(--spacing-1)">
                                <Tag size="small">
                                  {filled}/{catalog.fieldRules.length}
                                </Tag>
                                {errs > 0 ? (
                                  <Badge size="small" variant="tinted" tint="danger">
                                    {errs}
                                  </Badge>
                                ) : null}
                              </Inline>
                            </button>
                          )
                        })}
                      </Stack>
                    )}
                  </Stack>
                </Card>

                <Card variant="outlined" size="large">
                  {!draftLocales[activeLocale] ? (
                    <EmptyState
                      title={t('Select or add a locale to start editing.')}
                      description={t(
                        'Add a locale such as en-US or zh-Hans from the left panel.',
                      )}
                    />
                  ) : (
                    <Stack gap="var(--spacing-4)">
                      <SectionHeader
                        title={`${t('Editing locale')}: ${activeLocale}`}
                      />
                      <span style={{ fontSize: '12px', color: 'var(--color-content-subtle)' }}>
                        {t(
                          'Real-time character limits match official store submission requirements.',
                        )}
                      </span>

                      {catalog.fieldRules.map((rule) => {
                        const value = draftLocales[activeLocale]?.[rule.key] ?? ''
                        const status = evaluateFieldRule(rule, value)
                        const badgeTint =
                          status.state === 'over'
                            ? 'danger'
                            : status.state === 'near' || status.state === 'missing'
                              ? 'warning'
                              : 'success'
                        const pct = Math.min(100, Math.round(status.ratio * 100))

                        return (
                          <div key={rule.key} style={{ display: 'flex', flexDirection: 'column', gap: '6px' }}>
                            <div
                              style={{
                                display: 'flex',
                                alignItems: 'center',
                                justifyContent: 'space-between',
                                gap: 'var(--spacing-2)',
                              }}
                            >
                              <Inline gap="var(--spacing-2)">
                                <strong style={{ fontSize: '13px' }}>{rule.label}</strong>
                                <Code>{rule.key}</Code>
                                {rule.required ? (
                                  <Tag size="small">{t('Required')}</Tag>
                                ) : null}
                              </Inline>
                              <Badge size="small" variant="tinted" tint={badgeTint}>
                                {status.chars} / {status.maxChars}
                                {status.state === 'over'
                                  ? ` (+${status.chars - status.maxChars})`
                                  : ''}
                              </Badge>
                            </div>

                            {rule.multiline ? (
                              <textarea
                                value={value}
                                rows={rule.maxChars > 500 ? 6 : 3}
                                onChange={(e) =>
                                  handleFieldChange(activeLocale, rule.key, e.target.value)
                                }
                                style={{
                                  width: '100%',
                                  padding: '10px 12px',
                                  borderRadius: '6px',
                                  border:
                                    status.state === 'over'
                                      ? '1px solid var(--color-danger-solid, #dc2626)'
                                      : '1px solid var(--color-border-subtle)',
                                  background: 'var(--color-surface-base)',
                                  color: 'inherit',
                                  fontFamily: 'inherit',
                                  fontSize: '13px',
                                  resize: 'vertical',
                                }}
                              />
                            ) : (
                              <TextField
                                value={value}
                                onValueChange={(next) =>
                                  handleFieldChange(activeLocale, rule.key, next)
                                }
                              />
                            )}

                            <div
                              style={{
                                height: '4px',
                                width: '100%',
                                borderRadius: '999px',
                                background: 'var(--color-surface-sunken, rgba(128,128,128,0.18))',
                                overflow: 'hidden',
                              }}
                            >
                              <div
                                style={{
                                  width: `${pct}%`,
                                  height: '100%',
                                  background:
                                    status.state === 'over'
                                      ? '#dc2626'
                                      : status.state === 'near'
                                        ? '#d97706'
                                        : '#16a34a',
                                  transition: 'width 120ms ease',
                                }}
                              />
                            </div>
                          </div>
                        )
                      })}
                    </Stack>
                  )}
                </Card>
              </div>
            ) : null}

            {/* TAB 2: Multi-Locale Comparison Matrix & Batch Translation */}
            {tab === 'matrix' ? (
              <Stack gap="var(--spacing-5)">
                <Card variant="outlined" size="large">
                  <Stack gap="var(--spacing-3)">
                    <SectionHeader
                      title={t('Multi-Locale Comparison Matrix')}
                    />
                    <span style={{ fontSize: '12px', color: 'var(--color-content-subtle)' }}>
                      {t(
                        'Compare field completion and character compliance side by side. Click any locale cell to jump directly to editing it.',
                      )}
                    </span>

                    {localeKeys.length === 0 ? (
                      <EmptyState title={t('Add at least one locale to compare.')} />
                    ) : (
                      <div style={{ overflowX: 'auto' }}>
                        <Table>
                          <TableHead>
                            <TableCell head>{t('Field')}</TableCell>
                            <TableCell head>{t('Limit')}</TableCell>
                            {localeKeys.map((loc) => (
                              <TableCell key={loc} head>
                                {loc}
                              </TableCell>
                            ))}
                          </TableHead>
                          {catalog.fieldRules.map((rule) => (
                            <TableRow key={rule.key}>
                              <TableCell>
                                <Stack gap="2px">
                                  <strong style={{ fontSize: '13px' }}>{rule.label}</strong>
                                  <Code>{rule.key}</Code>
                                </Stack>
                              </TableCell>
                              <TableCell>
                                <Tag size="small">{rule.maxChars}</Tag>
                              </TableCell>
                              {localeKeys.map((loc) => {
                                const val = draftLocales[loc]?.[rule.key] ?? ''
                                const st = evaluateFieldRule(rule, val)
                                const snippet =
                                  val.trim().length > 48
                                    ? `${val.trim().slice(0, 48)}…`
                                    : val.trim() || '—'
                                const tint =
                                  st.state === 'over'
                                    ? 'danger'
                                    : st.state === 'missing' || st.state === 'near'
                                      ? 'warning'
                                      : val.trim().length > 0
                                        ? 'success'
                                        : 'neutral'
                                return (
                                  <TableCell key={loc}>
                                    <button
                                      type="button"
                                      onClick={() => {
                                        setActiveLocale(loc)
                                        setTab('editor')
                                      }}
                                      style={{
                                        background: 'transparent',
                                        border: 'none',
                                        padding: 0,
                                        textAlign: 'left',
                                        cursor: 'pointer',
                                        color: 'inherit',
                                        display: 'flex',
                                        flexDirection: 'column',
                                        gap: '4px',
                                        maxWidth: '220px',
                                      }}
                                    >
                                      <Badge size="small" variant="tinted" tint={tint}>
                                        {st.chars}/{st.maxChars}
                                      </Badge>
                                      <span
                                        style={{
                                          fontSize: '12px',
                                          color: 'var(--color-content-subtle)',
                                          overflowWrap: 'anywhere',
                                        }}
                                      >
                                        {snippet}
                                      </span>
                                    </button>
                                  </TableCell>
                                )
                              })}
                            </TableRow>
                          ))}
                        </Table>
                      </div>
                    )}
                  </Stack>
                </Card>

                {/* Batch Translation Assist */}
                <Card variant="outlined" size="large">
                  <Stack gap="var(--spacing-4)">
                    <SectionHeader
                      title={t('Batch Translation Assist')}
                      actions={
                        <Button
                          size="small"
                          variant="filled"
                          disabled={translating || localeKeys.length === 0}
                          onClick={() => void handleBatchTranslate()}
                        >
                          {translating ? (
                            <Spinner size="small" />
                          ) : (
                            <LanguagesIcon size={13} />
                          )}
                          {translating ? t('Translating…') : t('Translate / Generate Prompt')}
                        </Button>
                      }
                    />
                    <span style={{ fontSize: '12px', color: 'var(--color-content-subtle)' }}>
                      {t(
                        'Translate missing fields from a source locale using an OpenAI-compatible endpoint with automatic character-limit rules, or export a ready-to-use LLM prompt without an API key.',
                      )}
                    </span>

                    <div
                      style={{
                        display: 'grid',
                        gridTemplateColumns: 'repeat(auto-fit, minmax(220px, 1fr))',
                        gap: 'var(--spacing-3)',
                      }}
                    >
                      <FormField label={t('Source locale')}>
                        <Select
                          value={translateSource}
                          onValueChange={setTranslateSource}
                          options={localeKeys.map((loc) => ({ value: loc, label: loc }))}
                        />
                      </FormField>

                      <FormField label={t('API Base URL (OpenAI-compatible)')}>
                        <TextField
                          value={translateBaseUrl}
                          onValueChange={setTranslateBaseUrl}
                          placeholder="https://api.openai.com/v1"
                        />
                      </FormField>

                      <FormField label={t('Model')}>
                        <TextField
                          value={translateModel}
                          onValueChange={setTranslateModel}
                          placeholder="gpt-4o-mini"
                        />
                      </FormField>

                      <FormField
                        label={t('API Key (optional, never stored)')}
                        hint={t(
                          'Leave blank to use server env var or generate a copyable LLM prompt.',
                        )}
                      >
                        <TextField
                          type="password"
                          value={translateApiKey}
                          onValueChange={setTranslateApiKey}
                          placeholder="sk-..."
                        />
                      </FormField>
                    </div>

                    <FormField label={t('Target locales')}>
                      <div style={{ display: 'flex', flexWrap: 'wrap', gap: '8px' }}>
                        {Array.from(new Set([...localeKeys, ...COMMON_LOCALES]))
                          .filter((l) => l !== translateSource)
                          .sort()
                          .map((loc) => {
                            const selected = translateTargets.includes(loc)
                            return (
                              <Button
                                key={loc}
                                size="small"
                                variant={selected ? 'filled' : 'normal'}
                                onClick={() =>
                                  setTranslateTargets((prev) =>
                                    prev.includes(loc)
                                      ? prev.filter((item) => item !== loc)
                                      : [...prev, loc],
                                  )
                                }
                              >
                                {loc}
                              </Button>
                            )
                          })}
                      </div>
                    </FormField>

                    <Inline gap="var(--spacing-2)">
                      <Switch
                        checked={translateOverwrite}
                        onCheckedChange={setTranslateOverwrite}
                      />
                      <span style={{ fontSize: '13px' }}>
                        {t('Overwrite non-empty target fields')}
                      </span>
                    </Inline>

                    {translateResult ? (
                      <Stack gap="var(--spacing-3)">
                        <Divider />
                        <Callout
                          tint={translateResult.mode === 'llm' ? 'success' : 'neutral'}
                          icon={<SparklesIcon size={16} />}
                          title={translateResult.message}
                        >
                          <Stack gap="var(--spacing-2)">
                            {translateResult.warnings.map((w, idx) => (
                              <span key={idx}>{w}</span>
                            ))}
                          </Stack>
                        </Callout>

                        {Object.keys(translateResult.translations).length > 0 ? (
                          <Stack gap="var(--spacing-2)">
                            <SectionHeader
                              title={t('Translation preview')}
                              actions={
                                <Button
                                  size="small"
                                  variant="filled"
                                  onClick={handleApplyTranslations}
                                >
                                  <CheckCircle2Icon size={13} />
                                  {t('Apply to draft')}
                                </Button>
                              }
                            />
                            <CodeBlock
                              code={JSON.stringify(translateResult.translations, null, 2)}
                            />
                          </Stack>
                        ) : null}

                        <Stack gap="var(--spacing-2)">
                          <SectionHeader
                            title={t('Character-limit-aware prompt')}
                            actions={
                              <Button
                                size="small"
                                variant="normal"
                                onClick={() => void handleCopyPrompt()}
                              >
                                <CopyIcon size={13} />
                                {copiedPrompt ? t('Copied') : t('Copy prompt')}
                              </Button>
                            }
                          />
                          <CodeBlock code={translateResult.prompt} />
                        </Stack>
                      </Stack>
                    ) : null}
                  </Stack>
                </Card>
              </Stack>
            ) : null}

            {/* TAB 3: Screenshots Gallery & Device Frame Composer */}
            {tab === 'screenshots' ? (
              <ScreenshotFramer
                credentials={credentials}
                projectId={project.id}
                storeId={storeId}
                appId={catalog.appId}
                platform={catalog.platform}
                version={catalog.version}
                locales={localeKeys}
                selectedLocale={activeLocale}
                screenshots={catalog.screenshots}
                onReloadCatalog={() =>
                  loadCatalog({
                    app: catalog.appId,
                    platform: catalog.platform ?? undefined,
                    version: catalog.version ?? undefined,
                  })
                }
              />
            ) : null}
          </Stack>
        )}
      </PageBody>
    </>
  )
}
