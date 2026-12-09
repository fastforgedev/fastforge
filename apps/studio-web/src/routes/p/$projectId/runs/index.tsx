import * as React from 'react'
import { createFileRoute, useNavigate } from '@tanstack/react-router'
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
  Select,
  Spinner,
  Tag,
} from '@dazzlabs/dazzui'
import {
  AlertCircleIcon,
  ArrowUpRightIcon,
  RefreshCwIcon,
} from 'lucide-react'
import type {
  RunDetail,
  RunLogEntry,
  RunStatus,
  RunSummary,
} from 'studio-api-client'
import {
  MasterDetailPane,
  MasterListRow,
  StatusDot,
} from '#/components/master-detail'
import { Inline, SectionHeader, Stack } from '#/components/page-body'
import { PageHeader } from '#/components/page-header'
import { useConnection } from '#/lib/connection'
import {
  formatDuration,
  formatTimestamp,
  runKindLabel,
  runStatusLabel,
  runStatusTint,
} from '#/lib/format'
import { useI18n } from '#/lib/i18n'
import { useCurrentProject } from '#/lib/project-context'

export const Route = createFileRoute('/p/$projectId/runs/')({
  component: RunsWorkbenchPage,
})

type StatusFilter = 'all' | RunStatus

function statusDotTone(status: string) {
  switch (status) {
    case 'success':
      return 'success' as const
    case 'failed':
      return 'danger' as const
    case 'running':
      return 'info' as const
    case 'cancelled':
      return 'warning' as const
    default:
      return 'neutral' as const
  }
}

function RunsWorkbenchPage() {
  const project = useCurrentProject()
  const { client } = useConnection()
  const { t } = useI18n()
  const navigate = useNavigate()

  const [runs, setRuns] = React.useState<RunSummary[]>([])
  const [total, setTotal] = React.useState(0)
  const [selectedId, setSelectedId] = React.useState<string | null>(null)
  const [detail, setDetail] = React.useState<RunDetail | null>(null)
  const [logs, setLogs] = React.useState<RunLogEntry[]>([])
  const [statusFilter, setStatusFilter] = React.useState<StatusFilter>('all')
  const [loading, setLoading] = React.useState(true)
  const [loadingDetail, setLoadingDetail] = React.useState(false)
  const [error, setError] = React.useState<string | null>(null)

  const loadRuns = React.useCallback(async () => {
    if (!client) return
    setLoading(true)
    setError(null)
    try {
      const resp = await client.runs.listProjectRuns({
        projectId: project.id,
        status: statusFilter === 'all' ? undefined : statusFilter,
        limit: 100,
      })
      setRuns(resp.items)
      setTotal(resp.total)
      setSelectedId((prev) => {
        if (prev && resp.items.some((r) => r.id === prev)) return prev
        return resp.items[0]?.id ?? null
      })
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Failed to load runs')
    } finally {
      setLoading(false)
    }
  }, [client, project.id, statusFilter])

  React.useEffect(() => {
    void loadRuns()
  }, [loadRuns])

  React.useEffect(() => {
    if (!client || !selectedId) {
      setDetail(null)
      setLogs([])
      return
    }
    let active = true
    setLoadingDetail(true)
    void Promise.all([
      client.runs.getRun({ runId: selectedId }),
      client.runs.getRunLogs({ runId: selectedId, limit: 500 }),
    ])
      .then(([runDetail, logsResp]) => {
        if (!active) return
        setDetail(runDetail)
        setLogs(logsResp.items)
      })
      .catch(() => undefined)
      .finally(() => {
        if (active) setLoadingDetail(false)
      })
    return () => {
      active = false
    }
  }, [client, selectedId])

  const logText = React.useMemo(
    () =>
      logs
        .map((entry) => `[${entry.ts}] [${entry.stream}] ${entry.message}`)
        .join('\n'),
    [logs],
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
          { label: `${t('Runs')} (${total})` },
        ]}
        primary={
          <Select<StatusFilter>
            size="small"
            value={statusFilter}
            onValueChange={setStatusFilter}
            options={[
              { value: 'all', label: `${t('Status')}: ${t('All')}` },
              { value: 'queued', label: t('Queued') },
              { value: 'running', label: t('Running') },
              { value: 'success', label: t('Success') },
              { value: 'failed', label: t('Failed') },
              { value: 'cancelled', label: t('Cancelled') },
            ]}
          />
        }
        actions={
          <ActionBar>
            {detail ? (
              <Button
                size="small"
                variant="tinted"
                onClick={() =>
                  void navigate({
                    to: '/p/$projectId/runs/$runId',
                    params: { projectId: project.id, runId: detail.id },
                  })
                }
              >
                {t('Open')}
                <ArrowUpRightIcon size={13} />
              </Button>
            ) : null}
            <Button
              size="small"
              variant="normal"
              disabled={loading}
              onClick={() => void loadRuns()}
            >
              {loading ? <Spinner size="small" /> : <RefreshCwIcon size={13} />}
              {t('Refresh')}
            </Button>
          </ActionBar>
        }
      />

      <MasterDetailPane
        defaultListSize={32}
        list={
          <div style={{ flex: 1, overflowY: 'auto' }}>
            {loading && runs.length === 0 ? (
              <div style={{ padding: 'var(--spacing-4)' }}>
                <Spinner size="small" />
              </div>
            ) : runs.length === 0 ? (
              <div style={{ padding: 'var(--spacing-4)' }}>
                <EmptyState title={t('No matching runs')} />
              </div>
            ) : (
              runs.map((run) => (
                <MasterListRow
                  key={run.id}
                  active={run.id === selectedId}
                  leading={<StatusDot tone={statusDotTone(run.status)} />}
                  title={run.title}
                  subtitle={`${runKindLabel(run.kind, t)} · ${formatDuration(run.startedAt, run.finishedAt)} · ${formatTimestamp(run.startedAt ?? run.createdAt)}`}
                  trailing={
                    <Badge
                      size="small"
                      variant="tinted"
                      tint={runStatusTint(run.status)}
                    >
                      {runStatusLabel(run.status, t)}
                    </Badge>
                  }
                  onClick={() => setSelectedId(run.id)}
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
            <Stack gap="var(--spacing-4)">
              {error ? (
                <Callout
                  tint="danger"
                  icon={<AlertCircleIcon size={16} />}
                  title={t('Error')}
                >
                  {error}
                </Callout>
              ) : null}

              {loadingDetail && !detail ? (
                <Spinner size="medium" />
              ) : !detail ? (
                <EmptyState title={t('No runs yet')} />
              ) : (
                <>
                  <Stack gap="var(--spacing-1)">
                    <strong style={{ fontSize: '16px' }}>{detail.title}</strong>
                    <Inline gap="var(--spacing-2)">
                      <Badge
                        size="small"
                        variant="tinted"
                        tint={runStatusTint(detail.status)}
                      >
                        {runStatusLabel(detail.status, t)}
                      </Badge>
                      <Tag size="small">{runKindLabel(detail.kind, t)}</Tag>
                      <span
                        style={{
                          fontSize: '12px',
                          color: 'var(--color-content-subtle)',
                        }}
                      >
                        {t('Duration')}:{' '}
                        {formatDuration(detail.startedAt, detail.finishedAt)}
                      </span>
                      {detail.exitCode !== null &&
                      detail.exitCode !== undefined ? (
                        <span
                          style={{
                            fontSize: '12px',
                            color: 'var(--color-content-subtle)',
                          }}
                        >
                          {t('Exit code')}: <Code>{detail.exitCode}</Code>
                        </span>
                      ) : null}
                    </Inline>
                  </Stack>

                  {detail.steps.length > 0 ? (
                    <Card variant="outlined" size="medium">
                      <Stack gap="var(--spacing-2)">
                        <SectionHeader title={t('Steps')} />
                        {detail.steps.map((step, idx) => (
                          <React.Fragment key={step.id}>
                            {idx > 0 ? <Divider /> : null}
                            <Inline justify="space-between">
                              <span style={{ fontSize: '13px' }}>
                                {step.name}
                              </span>
                              <Badge
                                size="small"
                                variant="tinted"
                                tint={runStatusTint(step.status)}
                              >
                                {runStatusLabel(step.status, t)}
                              </Badge>
                            </Inline>
                          </React.Fragment>
                        ))}
                      </Stack>
                    </Card>
                  ) : null}

                  {logText ? (
                    <CodeBlock
                      title={`${detail.id}.log`}
                      lineNumbers
                      wrap
                      copyable
                      code={logText}
                    />
                  ) : (
                    <Card variant="outlined" size="large">
                      <EmptyState title={t('No logs recorded yet.')} />
                    </Card>
                  )}
                </>
              )}
            </Stack>
          </div>
        }
      />
    </>
  )
}
