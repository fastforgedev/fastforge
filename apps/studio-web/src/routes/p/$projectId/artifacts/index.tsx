import * as React from 'react'
import { createFileRoute } from '@tanstack/react-router'
import {
  ActionBar,
  Badge,
  Button,
  Callout,
  Card,
  Code,
  Divider,
  EmptyState,
  PillTabs,
  Select,
  Spinner,
  Table,
  TableCell,
  TableHead,
  TableRow,
  Tag,
} from '@dazzlabs/dazzui'
import {
  AlertCircleIcon,
  BarChart3Icon,
  GitCompareIcon,
  HardDriveIcon,
  RefreshCwIcon,
  ScanSearchIcon,
  ShieldAlertIcon,
  ShieldCheckIcon,
  Trash2Icon,
} from 'lucide-react'
import {
  MasterDetailPane,
  MasterListRow,
  StatusDot,
} from '#/components/master-detail'
import {
  Inline,
  SectionHeader,
  Stack,
  StatGrid,
} from '#/components/page-body'
import { PageHeader } from '#/components/page-header'
import {
  analyzeProjectArtifact,
  buildTrendPoints,
  deleteArtifactAnalysis,
  deltaTint,
  fetchArtifactAnalysis,
  fetchArtifactDiff,
  fetchProjectArtifacts,
  formatSignedBytes,
  formatSignedPercent,
  type ArtifactAnalysisDetail,
  type ArtifactAnalysisSummary,
  type ArtifactDiffResponse,
  type DiscoveredProjectArtifact,
  type TrendPoint,
} from '#/lib/analyzer-api'
import { useConnection } from '#/lib/connection'
import { formatBytes, formatTimestamp } from '#/lib/format'
import { useI18n } from '#/lib/i18n'
import { useCurrentProject } from '#/lib/project-context'

export const Route = createFileRoute('/p/$projectId/artifacts/')({
  component: ArtifactsAnalyzerWorkbenchPage,
})

const BREAKDOWN_PALETTE = [
  '#3b82f6',
  '#10b981',
  '#f59e0b',
  '#8b5cf6',
  '#ec4899',
  '#06b6d4',
  '#f97316',
  '#64748b',
]

function SizeTrendChart({ points }: { points: TrendPoint[] }) {
  const { t } = useI18n()

  if (points.length === 0) {
    return (
      <Card variant="outlined" size="large">
        <EmptyState title={t('No historical analyses yet.')} />
      </Card>
    )
  }

  const width = 680
  const height = 220
  const padLeft = 72
  const padRight = 24
  const padTop = 20
  const padBottom = 38
  const plotW = width - padLeft - padRight
  const plotH = height - padTop - padBottom

  const sizes = points.map((p) => p.sizeBytes)
  const minVal = Math.min(...sizes)
  const maxVal = Math.max(...sizes)
  const range = Math.max(1, maxVal - minVal)
  const yMin = Math.max(0, minVal - range * 0.1)
  const yMax = maxVal + range * 0.1
  const ySpan = Math.max(1, yMax - yMin)

  const coords = points.map((p, idx) => {
    const x =
      points.length === 1
        ? padLeft + plotW / 2
        : padLeft + (idx / (points.length - 1)) * plotW
    const y = padTop + plotH - ((p.sizeBytes - yMin) / ySpan) * plotH
    return { ...p, x, y }
  })

  const polyline = coords.map((c) => `${c.x},${c.y}`).join(' ')
  const areaPath =
    coords.length >= 2
      ? `M ${coords[0]!.x} ${padTop + plotH} L ${coords.map((c) => `${c.x} ${c.y}`).join(' L ')} L ${coords[coords.length - 1]!.x} ${padTop + plotH} Z`
      : ''

  return (
    <Card variant="outlined" size="medium">
      <div style={{ overflowX: 'auto' }}>
        <svg
          viewBox={`0 0 ${width} ${height}`}
          style={{ width: '100%', minWidth: '480px', height: '220px' }}
          role="img"
          aria-label={t('Historical Size Trend')}
        >
          {[0, 0.5, 1].map((ratio) => {
            const y = padTop + plotH * (1 - ratio)
            const val = yMin + ySpan * ratio
            return (
              <g key={ratio}>
                <line
                  x1={padLeft}
                  y1={y}
                  x2={width - padRight}
                  y2={y}
                  stroke="var(--color-border, rgba(148,163,184,0.3))"
                  strokeDasharray="3 3"
                />
                <text
                  x={padLeft - 8}
                  y={y + 4}
                  textAnchor="end"
                  fontSize="11"
                  fill="var(--color-content-subtle, #64748b)"
                >
                  {formatBytes(val)}
                </text>
              </g>
            )
          })}

          {areaPath ? (
            <path d={areaPath} fill="rgba(59, 130, 246, 0.12)" />
          ) : null}

          {coords.length >= 2 ? (
            <polyline
              fill="none"
              stroke="var(--color-accent, #3b82f6)"
              strokeWidth={2.2}
              points={polyline}
            />
          ) : null}

          {coords.map((pt) => (
            <g key={pt.id}>
              <circle
                cx={pt.x}
                cy={pt.y}
                r={4.5}
                fill="var(--color-accent, #3b82f6)"
                stroke="var(--color-surface, #ffffff)"
                strokeWidth={1.5}
              >
                <title>
                  {pt.label}: {formatBytes(pt.sizeBytes)} (
                  {formatTimestamp(pt.createdAt)})
                </title>
              </circle>
              <text
                x={pt.x}
                y={height - 12}
                textAnchor="middle"
                fontSize="10"
                fill="var(--color-content-subtle, #64748b)"
              >
                {pt.label.length > 14 ? `${pt.label.slice(0, 12)}…` : pt.label}
              </text>
            </g>
          ))}
        </svg>
      </div>
    </Card>
  )
}

function ArtifactsAnalyzerWorkbenchPage() {
  const project = useCurrentProject()
  const { credentials } = useConnection()
  const { t } = useI18n()

  const [discovered, setDiscovered] = React.useState<
    DiscoveredProjectArtifact[]
  >([])
  const [analyses, setAnalyses] = React.useState<ArtifactAnalysisSummary[]>([])
  const [selectedAnalysisId, setSelectedAnalysisId] = React.useState<
    string | null
  >(null)
  const [detail, setDetail] = React.useState<ArtifactAnalysisDetail | null>(
    null,
  )
  const [tab, setTab] = React.useState<'analyze' | 'trends' | 'diff'>('analyze')
  const [trendFormat, setTrendFormat] = React.useState<string>('all')
  const [baseId, setBaseId] = React.useState<string>('')
  const [headId, setHeadId] = React.useState<string>('')
  const [diff, setDiff] = React.useState<ArtifactDiffResponse | null>(null)
  const [loadingList, setLoadingList] = React.useState(true)
  const [loadingDetail, setLoadingDetail] = React.useState(false)
  const [analyzingPath, setAnalyzingPath] = React.useState<string | null>(null)
  const [loadingDiff, setLoadingDiff] = React.useState(false)
  const [error, setError] = React.useState<string | null>(null)

  const loadWorkspace = React.useCallback(async () => {
    if (!credentials) return
    setLoadingList(true)
    setError(null)
    try {
      const resp = await fetchProjectArtifacts(credentials, project.id)
      setDiscovered(resp.discovered)
      setAnalyses(resp.analyses)
      setSelectedAnalysisId((prev) => {
        if (prev && resp.analyses.some((a) => a.id === prev)) return prev
        return resp.analyses[0]?.id ?? null
      })
      if (resp.analyses.length >= 2) {
        setHeadId((prev) => prev || resp.analyses[0]!.id)
        setBaseId((prev) => prev || resp.analyses[1]!.id)
      }
    } catch (err) {
      setError(
        err instanceof Error ? err.message : 'Failed to load project artifacts',
      )
    } finally {
      setLoadingList(false)
    }
  }, [credentials, project.id])

  React.useEffect(() => {
    void loadWorkspace()
  }, [loadWorkspace])

  React.useEffect(() => {
    if (!credentials || !selectedAnalysisId) {
      setDetail(null)
      return
    }
    let active = true
    setLoadingDetail(true)
    void fetchArtifactAnalysis(credentials, project.id, selectedAnalysisId)
      .then((loaded) => {
        if (active) setDetail(loaded)
      })
      .catch((err) => {
        if (active) {
          setError(
            err instanceof Error
              ? err.message
              : 'Failed to load analysis detail',
          )
        }
      })
      .finally(() => {
        if (active) setLoadingDetail(false)
      })
    return () => {
      active = false
    }
  }, [credentials, project.id, selectedAnalysisId])

  const runAnalyze = async (path?: string, analyzeAll = false) => {
    if (!credentials) return
    setAnalyzingPath(path ?? '__all__')
    setError(null)
    try {
      const res = await analyzeProjectArtifact(credentials, project.id, {
        path,
        analyzeAll,
      })
      await loadWorkspace()
      if (res.items[0]) {
        setSelectedAnalysisId(res.items[0].id)
        setDetail(res.items[0])
        setTab('analyze')
      }
    } catch (err) {
      setError(
        err instanceof Error ? err.message : 'Failed to analyze artifact',
      )
    } finally {
      setAnalyzingPath(null)
    }
  }

  const runDiff = React.useCallback(async () => {
    if (!credentials || !baseId || !headId) return
    setLoadingDiff(true)
    setError(null)
    try {
      const res = await fetchArtifactDiff(
        credentials,
        project.id,
        baseId,
        headId,
      )
      setDiff(res)
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Failed to compare builds')
    } finally {
      setLoadingDiff(false)
    }
  }, [credentials, project.id, baseId, headId])

  React.useEffect(() => {
    if (tab === 'diff' && baseId && headId) {
      void runDiff()
    }
  }, [tab, baseId, headId, runDiff])

  const handleDeleteAnalysis = async (id: string) => {
    if (!credentials) return
    try {
      await deleteArtifactAnalysis(credentials, project.id, id)
      await loadWorkspace()
    } catch (err) {
      setError(
        err instanceof Error ? err.message : 'Failed to delete analysis',
      )
    }
  }

  const availableFormats = React.useMemo(() => {
    const set = new Set(analyses.map((a) => a.format))
    return Array.from(set).sort()
  }, [analyses])

  const trendPoints = React.useMemo(
    () => buildTrendPoints(analyses, trendFormat === 'all' ? null : trendFormat),
    [analyses, trendFormat],
  )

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
          { label: t('Artifacts') },
        ]}
        primary={
          <PillTabs<'analyze' | 'trends' | 'diff'>
            value={tab}
            onValueChange={setTab}
            items={[
              { value: 'analyze', label: t('Analyzer') },
              {
                value: 'trends',
                label: t('Size Trends'),
                count: analyses.length,
              },
              { value: 'diff', label: t('Compare Diff') },
            ]}
          />
        }
        actions={
          <ActionBar>
            <Button
              size="small"
              variant="filled"
              disabled={analyzingPath !== null || discovered.length === 0}
              onClick={() => void runAnalyze(undefined, true)}
            >
              {analyzingPath === '__all__' ? (
                <Spinner size="small" />
              ) : (
                <ScanSearchIcon size={13} />
              )}
              {analyzingPath === '__all__'
                ? t('Analyzing…')
                : t('Analyze dist/')}
            </Button>
            <Button
              size="small"
              variant="normal"
              disabled={loadingList}
              onClick={() => void loadWorkspace()}
            >
              {loadingList ? (
                <Spinner size="small" />
              ) : (
                <RefreshCwIcon size={13} />
              )}
              {t('Refresh')}
            </Button>
          </ActionBar>
        }
      />

      <MasterDetailPane
        defaultListSize={30}
        list={
          <div style={{ flex: 1, overflowY: 'auto' }}>
            <div
              style={{
                padding: 'var(--spacing-3) var(--spacing-3) var(--spacing-1)',
                fontSize: '11px',
                fontWeight: 600,
                textTransform: 'uppercase',
                color: 'var(--color-content-subtle)',
              }}
            >
              {t('Discovered in dist/')} ({discovered.length})
            </div>
            {discovered.length === 0 ? (
              <div
                style={{
                  padding: 'var(--spacing-3)',
                  fontSize: '12px',
                  color: 'var(--color-content-subtle)',
                }}
              >
                {t('No artifacts found under dist/.')}
              </div>
            ) : (
              discovered.map((item) => (
                <MasterListRow
                  key={item.relPath}
                  active={false}
                  leading={<HardDriveIcon size={14} />}
                  title={item.name}
                  subtitle={`${item.format.toUpperCase()} · ${formatBytes(item.sizeBytes)}`}
                  trailing={
                    <Button
                      size="small"
                      variant="normal"
                      disabled={analyzingPath !== null}
                      onClick={(e) => {
                        e.stopPropagation()
                        void runAnalyze(item.relPath, false)
                      }}
                    >
                      {analyzingPath === item.relPath ? (
                        <Spinner size="small" />
                      ) : (
                        t('Analyze')
                      )}
                    </Button>
                  }
                  onClick={() => void runAnalyze(item.relPath, false)}
                />
              ))
            )}

            <Divider />

            <div
              style={{
                padding: 'var(--spacing-3) var(--spacing-3) var(--spacing-1)',
                fontSize: '11px',
                fontWeight: 600,
                textTransform: 'uppercase',
                color: 'var(--color-content-subtle)',
              }}
            >
              {t('Analysis History')} ({analyses.length})
            </div>
            {analyses.length === 0 ? (
              <div
                style={{
                  padding: 'var(--spacing-3)',
                  fontSize: '12px',
                  color: 'var(--color-content-subtle)',
                }}
              >
                {t('No historical analyses yet.')}
              </div>
            ) : (
              analyses.map((snap) => (
                <MasterListRow
                  key={snap.id}
                  active={snap.id === selectedAnalysisId && tab === 'analyze'}
                  leading={
                    <StatusDot
                      tone={
                        snap.signed === true
                          ? 'success'
                          : snap.signed === false
                            ? 'warning'
                            : 'neutral'
                      }
                    />
                  }
                  title={
                    snap.version
                      ? `${snap.artifactName} (v${snap.version})`
                      : snap.artifactName
                  }
                  subtitle={`${formatBytes(snap.sizeBytes)} · ${formatTimestamp(snap.createdAt)}`}
                  trailing={
                    <Tag size="small">{snap.format.toUpperCase()}</Tag>
                  }
                  onClick={() => {
                    setSelectedAnalysisId(snap.id)
                    setTab('analyze')
                  }}
                />
              ))
            )}
          </div>
        }
        detail={
          <div
            style={{
              flex: 1,
              overflowY: 'auto',
              padding: 'var(--spacing-5)',
            }}
          >
            <Stack gap="var(--spacing-5)">
              {error ? (
                <Callout
                  tint="danger"
                  icon={<AlertCircleIcon size={16} />}
                  title={t('Error')}
                >
                  {error}
                </Callout>
              ) : null}

              {tab === 'analyze' ? (
                loadingDetail && !detail ? (
                  <Spinner size="medium" />
                ) : !detail ? (
                  <Card variant="outlined" size="large">
                    <EmptyState
                      title={t(
                        'Select an analyzed build or click Analyze on any artifact in dist/.',
                      )}
                    />
                  </Card>
                ) : (
                  <>
                    <Inline justify="space-between">
                      <Stack gap="var(--spacing-1)">
                        <strong style={{ fontSize: '18px' }}>
                          {detail.appName ?? detail.artifactName}
                        </strong>
                        <Inline gap="var(--spacing-2)">
                          <Code>{detail.artifactPath}</Code>
                          <Tag size="small">{detail.format.toUpperCase()}</Tag>
                          {detail.platform ? (
                            <Tag size="small">{detail.platform}</Tag>
                          ) : null}
                          {detail.version ? (
                            <Tag size="small">
                              v{detail.version}
                              {detail.buildNumber
                                ? ` (${detail.buildNumber})`
                                : ''}
                            </Tag>
                          ) : null}
                        </Inline>
                      </Stack>
                      <Button
                        size="small"
                        variant="plain"
                        tint="danger"
                        onClick={() => void handleDeleteAnalysis(detail.id)}
                      >
                        <Trash2Icon size={14} />
                        {t('Delete')}
                      </Button>
                    </Inline>

                    <StatGrid>
                      <Card variant="raised" size="large">
                        <Stack gap="var(--spacing-1)">
                          <span
                            style={{
                              fontSize: '12px',
                              color: 'var(--color-content-subtle)',
                            }}
                          >
                            {t('Package Size')}
                          </span>
                          <strong style={{ fontSize: '20px' }}>
                            {formatBytes(detail.sizeBytes)}
                          </strong>
                        </Stack>
                      </Card>
                      <Card variant="raised" size="large">
                        <Stack gap="var(--spacing-1)">
                          <span
                            style={{
                              fontSize: '12px',
                              color: 'var(--color-content-subtle)',
                            }}
                          >
                            {t('Uncompressed Size')}
                          </span>
                          <strong style={{ fontSize: '20px' }}>
                            {detail.uncompressedBytes
                              ? formatBytes(detail.uncompressedBytes)
                              : '—'}
                          </strong>
                        </Stack>
                      </Card>
                      <Card variant="raised" size="large">
                        <Stack gap="var(--spacing-1)">
                          <span
                            style={{
                              fontSize: '12px',
                              color: 'var(--color-content-subtle)',
                            }}
                          >
                            {t('Signing & Compliance')}
                          </span>
                          <Inline gap="var(--spacing-1-5, 6px)">
                            <Badge
                              size="small"
                              variant="tinted"
                              tint={
                                detail.signing.signed === true
                                  ? 'success'
                                  : detail.signing.signed === false
                                    ? 'danger'
                                    : 'neutral'
                              }
                            >
                              {detail.signing.signed === true
                                ? t('Signed')
                                : detail.signing.signed === false
                                  ? t('Unsigned')
                                  : t('Unknown')}
                            </Badge>
                            {detail.signing.notarized !== null &&
                            detail.signing.notarized !== undefined ? (
                              <Badge
                                size="small"
                                variant="tinted"
                                tint={
                                  detail.signing.notarized
                                    ? 'success'
                                    : 'warning'
                                }
                              >
                                {detail.signing.notarized
                                  ? t('Notarized')
                                  : t('Not notarized')}
                              </Badge>
                            ) : null}
                            {detail.signing.gatekeeperAccepted !== null &&
                            detail.signing.gatekeeperAccepted !== undefined ? (
                              <Badge
                                size="small"
                                variant="tinted"
                                tint={
                                  detail.signing.gatekeeperAccepted
                                    ? 'success'
                                    : 'danger'
                                }
                              >
                                {detail.signing.gatekeeperAccepted
                                  ? t('Gatekeeper OK')
                                  : t('Gatekeeper Failed')}
                              </Badge>
                            ) : null}
                          </Inline>
                        </Stack>
                      </Card>
                      <Card variant="raised" size="large">
                        <Stack gap="var(--spacing-1)">
                          <span
                            style={{
                              fontSize: '12px',
                              color: 'var(--color-content-subtle)',
                            }}
                          >
                            SHA-256
                          </span>
                          <Code>{detail.sha256.slice(0, 16)}…</Code>
                        </Stack>
                      </Card>
                    </StatGrid>

                    {detail.sizeBreakdown.length > 0 ? (
                      <Stack gap="var(--spacing-3)">
                        <SectionHeader title={t('Size Breakdown')} />
                        <Card variant="outlined" size="medium">
                          <Stack gap="var(--spacing-3)">
                            <div
                              style={{
                                display: 'flex',
                                width: '100%',
                                height: '24px',
                                borderRadius: '6px',
                                overflow: 'hidden',
                                background: 'var(--color-surface-raised)',
                              }}
                            >
                              {detail.sizeBreakdown.map((seg, idx) => (
                                <div
                                  key={seg.name}
                                  title={`${seg.name}: ${formatBytes(seg.sizeBytes)} (${seg.percent}%)`}
                                  style={{
                                    width: `${Math.max(seg.percent, 1)}%`,
                                    background:
                                      BREAKDOWN_PALETTE[
                                        idx % BREAKDOWN_PALETTE.length
                                      ],
                                  }}
                                />
                              ))}
                            </div>
                            <div
                              style={{
                                display: 'flex',
                                flexWrap: 'wrap',
                                gap: '12px',
                              }}
                            >
                              {detail.sizeBreakdown.map((seg, idx) => (
                                <Inline key={seg.name} gap="6px">
                                  <span
                                    style={{
                                      display: 'inline-block',
                                      width: '10px',
                                      height: '10px',
                                      borderRadius: '2px',
                                      background:
                                        BREAKDOWN_PALETTE[
                                          idx % BREAKDOWN_PALETTE.length
                                        ],
                                    }}
                                  />
                                  <span style={{ fontSize: '12px' }}>
                                    <strong>{seg.name}</strong>{' '}
                                    {formatBytes(seg.sizeBytes)} ({seg.percent}
                                    %)
                                  </span>
                                </Inline>
                              ))}
                            </div>
                          </Stack>
                        </Card>
                      </Stack>
                    ) : null}

                    {detail.largestFiles.length > 0 ? (
                      <Stack gap="var(--spacing-3)">
                        <SectionHeader
                          title={`${t('Top Largest Files')} (${detail.largestFiles.length})`}
                        />
                        <Card variant="outlined" size="small">
                          <Table>
                            <TableHead>
                              <TableCell head>{t('Path')}</TableCell>
                              <TableCell head align="end">
                                {t('Size')}
                              </TableCell>
                            </TableHead>
                            {detail.largestFiles.map((file) => (
                              <TableRow key={file.path}>
                                <TableCell>
                                  <Code>{file.path}</Code>
                                </TableCell>
                                <TableCell align="end">
                                  {formatBytes(file.sizeBytes)}
                                </TableCell>
                              </TableRow>
                            ))}
                          </Table>
                        </Card>
                      </Stack>
                    ) : null}

                    <StatGrid>
                      <Card variant="outlined" size="medium">
                        <Stack gap="var(--spacing-2)">
                          <strong style={{ fontSize: '13px' }}>
                            {t('Tech Stack')} ({detail.techStack.length})
                          </strong>
                          <Inline gap="6px">
                            {detail.techStack.length > 0 ? (
                              detail.techStack.map((item) => (
                                <Tag key={item} size="small">
                                  {item}
                                </Tag>
                              ))
                            ) : (
                              <span
                                style={{
                                  fontSize: '12px',
                                  color: 'var(--color-content-subtle)',
                                }}
                              >
                                {t('None')}
                              </span>
                            )}
                          </Inline>
                        </Stack>
                      </Card>

                      <Card variant="outlined" size="medium">
                        <Stack gap="var(--spacing-2)">
                          <strong style={{ fontSize: '13px' }}>
                            {t('Embedded Components')} ({detail.components.length}
                            )
                          </strong>
                          <Inline gap="6px">
                            {detail.components.length > 0 ? (
                              detail.components.map((item) => (
                                <Tag key={item} size="small">
                                  {item}
                                </Tag>
                              ))
                            ) : (
                              <span
                                style={{
                                  fontSize: '12px',
                                  color: 'var(--color-content-subtle)',
                                }}
                              >
                                {t('None')}
                              </span>
                            )}
                          </Inline>
                        </Stack>
                      </Card>

                      <Card variant="outlined" size="medium">
                        <Stack gap="var(--spacing-2)">
                          <strong style={{ fontSize: '13px' }}>
                            {t('Permissions')} ({detail.permissions.length})
                          </strong>
                          <Inline gap="6px">
                            {detail.permissions.length > 0 ? (
                              detail.permissions.map((perm) => (
                                <Badge
                                  key={perm}
                                  size="small"
                                  variant="tinted"
                                  tint="neutral"
                                >
                                  {perm}
                                </Badge>
                              ))
                            ) : (
                              <span
                                style={{
                                  fontSize: '12px',
                                  color: 'var(--color-content-subtle)',
                                }}
                              >
                                {t('None')}
                              </span>
                            )}
                          </Inline>
                        </Stack>
                      </Card>
                    </StatGrid>
                  </>
                )
              ) : tab === 'trends' ? (
                <Stack gap="var(--spacing-4)">
                  <SectionHeader
                    title={t('Historical Size Trend')}
                    actions={
                      availableFormats.length > 1 ? (
                        <Select
                          value={trendFormat}
                          onValueChange={setTrendFormat}
                          options={[
                            { value: 'all', label: t('All') },
                            ...availableFormats.map((fmt) => ({
                              value: fmt,
                              label: fmt.toUpperCase(),
                            })),
                          ]}
                        />
                      ) : undefined
                    }
                  />
                  <SizeTrendChart points={trendPoints} />
                  {analyses.length > 0 ? (
                    <Card variant="outlined" size="small">
                      <Table>
                        <TableHead>
                          <TableCell head>{t('Artifacts')}</TableCell>
                          <TableCell head>{t('Version')}</TableCell>
                          <TableCell head>{t('Size')}</TableCell>
                          <TableCell head>{t('Signing')}</TableCell>
                          <TableCell head align="end">
                            {t('Started')}
                          </TableCell>
                        </TableHead>
                        {analyses.map((row) => (
                          <TableRow
                            key={row.id}
                            interactive
                            onClick={() => {
                              setSelectedAnalysisId(row.id)
                              setTab('analyze')
                            }}
                          >
                            <TableCell>{row.artifactName}</TableCell>
                            <TableCell>{row.version ?? '—'}</TableCell>
                            <TableCell>{formatBytes(row.sizeBytes)}</TableCell>
                            <TableCell>
                              <Badge
                                size="small"
                                variant="tinted"
                                tint={
                                  row.signed === true
                                    ? 'success'
                                    : row.signed === false
                                      ? 'danger'
                                      : 'neutral'
                                }
                              >
                                {row.signed === true
                                  ? t('Signed')
                                  : row.signed === false
                                    ? t('Unsigned')
                                    : t('Unknown')}
                              </Badge>
                            </TableCell>
                            <TableCell align="end">
                              {formatTimestamp(row.createdAt)}
                            </TableCell>
                          </TableRow>
                        ))}
                      </Table>
                    </Card>
                  ) : null}
                </Stack>
              ) : (
                <Stack gap="var(--spacing-4)">
                  <SectionHeader
                    title={t('Compare Builds (Diff)')}
                    actions={
                      <Button
                        size="small"
                        variant="filled"
                        disabled={!baseId || !headId || loadingDiff}
                        onClick={() => void runDiff()}
                      >
                        {loadingDiff ? (
                          <Spinner size="small" />
                        ) : (
                          <GitCompareIcon size={13} />
                        )}
                        {t('Compare')}
                      </Button>
                    }
                  />

                  {analyses.length < 2 ? (
                    <Card variant="outlined" size="large">
                      <EmptyState
                        title={t(
                          'Analyze at least two builds to compare size and permission deltas.',
                        )}
                      />
                    </Card>
                  ) : (
                    <>
                      <StatGrid>
                        <Card variant="outlined" size="medium">
                          <Stack gap="var(--spacing-2)">
                            <strong style={{ fontSize: '12px' }}>
                              {t('Base build')}
                            </strong>
                            <Select
                              value={baseId}
                              onValueChange={setBaseId}
                              options={analyses.map((a) => ({
                                value: a.id,
                                label: `${a.artifactName}${a.version ? ` (v${a.version})` : ''} — ${formatBytes(a.sizeBytes)}`,
                              }))}
                            />
                          </Stack>
                        </Card>
                        <Card variant="outlined" size="medium">
                          <Stack gap="var(--spacing-2)">
                            <strong style={{ fontSize: '12px' }}>
                              {t('Head build')}
                            </strong>
                            <Select
                              value={headId}
                              onValueChange={setHeadId}
                              options={analyses.map((a) => ({
                                value: a.id,
                                label: `${a.artifactName}${a.version ? ` (v${a.version})` : ''} — ${formatBytes(a.sizeBytes)}`,
                              }))}
                            />
                          </Stack>
                        </Card>
                      </StatGrid>

                      {diff ? (
                        <>
                          {diff.signingRegression ? (
                            <Callout
                              tint="danger"
                              icon={<ShieldAlertIcon size={16} />}
                              title={t('Signing regression detected')}
                            >
                              {t(
                                'Base build was signed, but Head build is unsigned.',
                              )}
                            </Callout>
                          ) : null}

                          <StatGrid>
                            <Card variant="raised" size="large">
                              <Stack gap="var(--spacing-1)">
                                <span
                                  style={{
                                    fontSize: '12px',
                                    color: 'var(--color-content-subtle)',
                                  }}
                                >
                                  {t('Size Delta')}
                                </span>
                                <Inline gap="var(--spacing-2)">
                                  <strong style={{ fontSize: '20px' }}>
                                    {formatSignedBytes(diff.sizeDeltaBytes)}
                                  </strong>
                                  <Badge
                                    size="small"
                                    variant="tinted"
                                    tint={deltaTint(diff.sizeDeltaBytes)}
                                  >
                                    {formatSignedPercent(diff.sizeDeltaPercent)}
                                  </Badge>
                                </Inline>
                              </Stack>
                            </Card>
                            <Card variant="raised" size="large">
                              <Stack gap="var(--spacing-1)">
                                <span
                                  style={{
                                    fontSize: '12px',
                                    color: 'var(--color-content-subtle)',
                                  }}
                                >
                                  {t('Permission Changes')}
                                </span>
                                <Inline gap="var(--spacing-2)">
                                  <Badge
                                    size="small"
                                    variant="tinted"
                                    tint={
                                      diff.addedPermissions.length > 0
                                        ? 'warning'
                                        : 'neutral'
                                    }
                                  >
                                    +{diff.addedPermissions.length}
                                  </Badge>
                                  <Badge
                                    size="small"
                                    variant="tinted"
                                    tint="success"
                                  >
                                    -{diff.removedPermissions.length}
                                  </Badge>
                                </Inline>
                              </Stack>
                            </Card>
                            <Card variant="raised" size="large">
                              <Stack gap="var(--spacing-1)">
                                <span
                                  style={{
                                    fontSize: '12px',
                                    color: 'var(--color-content-subtle)',
                                  }}
                                >
                                  {t('Signing Status')}
                                </span>
                                <Inline gap="6px">
                                  {diff.signingRegression ? (
                                    <ShieldAlertIcon size={16} />
                                  ) : (
                                    <ShieldCheckIcon size={16} />
                                  )}
                                  <span>
                                    {diff.signingRegression
                                      ? t('Downgraded')
                                      : t('OK')}
                                  </span>
                                </Inline>
                              </Stack>
                            </Card>
                          </StatGrid>

                          {diff.breakdownDeltas.length > 0 ? (
                            <Stack gap="var(--spacing-2)">
                              <SectionHeader title={t('Breakdown Delta')} />
                              <Card variant="outlined" size="small">
                                <Table>
                                  <TableHead>
                                    <TableCell head>{t('Category')}</TableCell>
                                    <TableCell head align="end">
                                      {t('Base build')}
                                    </TableCell>
                                    <TableCell head align="end">
                                      {t('Head build')}
                                    </TableCell>
                                    <TableCell head align="end">
                                      {t('Delta')}
                                    </TableCell>
                                  </TableHead>
                                  {diff.breakdownDeltas.map((row) => (
                                    <TableRow key={row.name}>
                                      <TableCell>
                                        <strong>{row.name}</strong>
                                      </TableCell>
                                      <TableCell align="end">
                                        {formatBytes(row.baseBytes)}
                                      </TableCell>
                                      <TableCell align="end">
                                        {formatBytes(row.headBytes)}
                                      </TableCell>
                                      <TableCell align="end">
                                        <Badge
                                          size="small"
                                          variant="tinted"
                                          tint={deltaTint(row.deltaBytes)}
                                        >
                                          {formatSignedBytes(row.deltaBytes)}
                                        </Badge>
                                      </TableCell>
                                    </TableRow>
                                  ))}
                                </Table>
                              </Card>
                            </Stack>
                          ) : null}

                          {diff.addedPermissions.length > 0 ||
                          diff.removedPermissions.length > 0 ? (
                            <Card variant="outlined" size="medium">
                              <Stack gap="var(--spacing-2)">
                                <strong style={{ fontSize: '13px' }}>
                                  {t('Permission Changes')}
                                </strong>
                                <Inline gap="6px">
                                  {diff.addedPermissions.map((p) => (
                                    <Badge
                                      key={`add-${p}`}
                                      size="small"
                                      variant="tinted"
                                      tint="warning"
                                    >
                                      + {p}
                                    </Badge>
                                  ))}
                                  {diff.removedPermissions.map((p) => (
                                    <Badge
                                      key={`rem-${p}`}
                                      size="small"
                                      variant="tinted"
                                      tint="success"
                                    >
                                      - {p}
                                    </Badge>
                                  ))}
                                </Inline>
                              </Stack>
                            </Card>
                          ) : null}

                          {diff.fileDeltas.length > 0 ? (
                            <Stack gap="var(--spacing-2)">
                              <SectionHeader title={t('File Size Deltas')} />
                              <Card variant="outlined" size="small">
                                <Table>
                                  <TableHead>
                                    <TableCell head>{t('Path')}</TableCell>
                                    <TableCell head align="end">
                                      {t('Base build')}
                                    </TableCell>
                                    <TableCell head align="end">
                                      {t('Head build')}
                                    </TableCell>
                                    <TableCell head align="end">
                                      {t('Delta')}
                                    </TableCell>
                                  </TableHead>
                                  {diff.fileDeltas.map((f) => (
                                    <TableRow key={f.path}>
                                      <TableCell>
                                        <Code>{f.path}</Code>
                                      </TableCell>
                                      <TableCell align="end">
                                        {formatBytes(f.baseBytes)}
                                      </TableCell>
                                      <TableCell align="end">
                                        {formatBytes(f.headBytes)}
                                      </TableCell>
                                      <TableCell align="end">
                                        <Badge
                                          size="small"
                                          variant="tinted"
                                          tint={deltaTint(f.deltaBytes)}
                                        >
                                          {formatSignedBytes(f.deltaBytes)}
                                        </Badge>
                                      </TableCell>
                                    </TableRow>
                                  ))}
                                </Table>
                              </Card>
                            </Stack>
                          ) : null}
                        </>
                      ) : null}
                    </>
                  )}
                </Stack>
              )}
            </Stack>
          </div>
        }
      />
    </>
  )
}
