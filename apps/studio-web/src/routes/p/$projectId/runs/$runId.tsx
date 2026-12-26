import * as React from 'react'
import { createFileRoute, useNavigate } from '@tanstack/react-router'
import {
  Accordion,
  AccordionItem,
  ActionBar,
  Badge,
  Button,
  Callout,
  Card,
  Code,
  CodeBlock,
  Dialog,
  DialogBody,
  DialogClose,
  DialogFooter,
  DialogHeader,
  Divider,
  EmptyState,
  PillTabs,
  SearchField,
  Spinner,
  Switch,
  Tag,
} from '@dazzlabs/dazzui'
import {
  AlertCircleIcon,
  CheckIcon,
  CopyIcon,
  DownloadIcon,
  FileIcon,
  SquareIcon,
  Trash2Icon,
} from 'lucide-react'
import {
  getArtifactContentUrl,
  subscribeRunEvents,
  type RunDetail,
  type RunLogEntry,
  type RunStatus,
  type RunStep,
  type WorkflowDetail,
} from 'studio-api-client'
import {
  Inline,
  PageBody,
  PageTitle,
  SectionHeader,
  Stack,
} from '#/components/page-body'
import { PageHeader } from '#/components/page-header'
import { WorkflowDagGraph } from '#/components/workflow-dag-graph'
import { useConnection } from '#/lib/connection'
import {
  formatBytes,
  formatDuration,
  formatTimestamp,
  runKindLabel,
  runStatusLabel,
  runStatusTint,
} from '#/lib/format'
import { useI18n } from '#/lib/i18n'
import { useCurrentProject } from '#/lib/project-context'
import { groupLogsByStep } from '#/lib/workflow-dag'

export const Route = createFileRoute('/p/$projectId/runs/$runId')({
  component: RunDetailPage,
})

function isTerminalStatus(status: RunStatus): boolean {
  return (
    status === 'success' || status === 'failed' || status === 'cancelled'
  )
}

function upsertStep(steps: RunStep[], incoming: RunStep): RunStep[] {
  const index = steps.findIndex((item) => item.id === incoming.id)
  if (index === -1) return [...steps, incoming]
  const next = steps.slice()
  next[index] = incoming
  return next
}

function RunDetailPage() {
  const { runId } = Route.useParams()
  const project = useCurrentProject()
  const { client, credentials } = useConnection()
  const { t } = useI18n()
  const navigate = useNavigate()

  const [run, setRun] = React.useState<RunDetail | null>(null)
  const [workflow, setWorkflow] = React.useState<WorkflowDetail | null>(null)
  const [logs, setLogs] = React.useState<RunLogEntry[]>([])
  const [loading, setLoading] = React.useState(true)
  const [error, setError] = React.useState<string | null>(null)
  const [streamConnected, setStreamConnected] = React.useState(false)
  const [selectedJobId, setSelectedJobId] = React.useState<string | null>(null)
  const [logView, setLogView] = React.useState<'grouped' | 'raw'>('grouped')
  const [logFilter, setLogFilter] = React.useState('')
  const [autoScroll, setAutoScroll] = React.useState(true)
  const [copied, setCopied] = React.useState(false)
  const [cancelling, setCancelling] = React.useState(false)
  const [deleteDialogOpen, setDeleteDialogOpen] = React.useState(false)
  const [deleting, setDeleting] = React.useState(false)

  const logEndRef = React.useRef<HTMLDivElement | null>(null)

  const loadRun = React.useCallback(async () => {
    if (!client) return
    try {
      const [detail, logsResp] = await Promise.all([
        client.runs.getRun({ runId }),
        client.runs.getRunLogs({ runId, limit: 1000 }),
      ])
      setRun(detail)
      setLogs(logsResp.items)
      setError(null)
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Failed to load run')
    } finally {
      setLoading(false)
    }
  }, [client, runId])

  React.useEffect(() => {
    setLoading(true)
    setWorkflow(null)
    setSelectedJobId(null)
    void loadRun()
  }, [loadRun])

  const workflowIdParam =
    run?.params &&
    typeof run.params === 'object' &&
    'workflowId' in run.params &&
    typeof (run.params as Record<string, unknown>).workflowId === 'string'
      ? ((run.params as Record<string, unknown>).workflowId as string)
      : null

  React.useEffect(() => {
    if (!client || !workflowIdParam) return
    let active = true
    void client.workflows
      .getWorkflow({ projectId: project.id, workflowId: workflowIdParam })
      .then((wf) => {
        if (active) setWorkflow(wf)
      })
      .catch(() => undefined)
    return () => {
      active = false
    }
  }, [client, project.id, workflowIdParam])

  const activeRunStatus = run?.status

  React.useEffect(() => {
    if (!credentials || !activeRunStatus || isTerminalStatus(activeRunStatus)) {
      setStreamConnected(false)
      return
    }

    setStreamConnected(true)
    const unsubscribe = subscribeRunEvents({
      baseUrl: credentials.serverUrl,
      token: credentials.token,
      runId,
      onEvent: (event) => {
        if (event.type === 'log') {
          setLogs((prev) => {
            if (prev.some((item) => item.seq === event.seq)) return prev
            return [...prev, event]
          })
          return
        }
        if (event.type === 'step_updated') {
          setRun((prev) =>
            prev ? { ...prev, steps: upsertStep(prev.steps, event) } : prev,
          )
          return
        }
        if (event.type === 'artifact_created') {
          setRun((prev) => {
            if (!prev) return prev
            if (prev.artifacts.some((item) => item.id === event.id)) return prev
            return { ...prev, artifacts: [...prev.artifacts, event] }
          })
          return
        }
        if (event.type === 'run_status') {
          setRun((prev) =>
            prev
              ? {
                  ...prev,
                  status: event.status,
                  exitCode: event.exit_code ?? prev.exitCode,
                  errorMessage: event.error_message ?? prev.errorMessage,
                }
              : prev,
          )
          return
        }
        if (event.type === 'done') {
          setStreamConnected(false)
          setRun((prev) => (prev ? { ...prev, status: event.status } : prev))
          void loadRun()
        }
      },
      onError: () => {
        setStreamConnected(false)
      },
    })

    return () => {
      unsubscribe()
      setStreamConnected(false)
    }
  }, [credentials, activeRunStatus, runId, loadRun])

  const visibleSteps = React.useMemo(() => {
    if (!run) return []
    if (!selectedJobId) return run.steps
    return run.steps.filter((s) => s.jobId === selectedJobId)
  }, [run, selectedJobId])

  const filteredLogs = React.useMemo(() => {
    const query = logFilter.trim().toLowerCase()
    const allowedStepIds = selectedJobId
      ? new Set(visibleSteps.map((s) => s.id))
      : null
    return logs.filter((entry) => {
      if (allowedStepIds && (!entry.stepId || !allowedStepIds.has(entry.stepId))) {
        return false
      }
      if (!query) return true
      return (
        entry.message.toLowerCase().includes(query) ||
        entry.stream.toLowerCase().includes(query) ||
        entry.level.toLowerCase().includes(query)
      )
    })
  }, [logs, logFilter, selectedJobId, visibleSteps])

  const stepLogGroups = React.useMemo(
    () => groupLogsByStep(visibleSteps, filteredLogs, t('General logs')),
    [visibleSteps, filteredLogs, t],
  )

  const defaultExpandedGroups = React.useMemo(() => {
    const activeIds = stepLogGroups
      .filter(
        (g) =>
          g.status === 'running' ||
          g.status === 'failed' ||
          logFilter.trim().length > 0 ||
          stepLogGroups.length <= 3,
      )
      .map((g) => g.id)
    if (activeIds.length > 0) return activeIds
    return stepLogGroups.length > 0 ? [stepLogGroups[stepLogGroups.length - 1]!.id] : []
  }, [stepLogGroups, logFilter])

  const formattedLogText = React.useMemo(
    () =>
      filteredLogs
        .map((entry) => `[${entry.ts}] [${entry.stream}] ${entry.message}`)
        .join('\n'),
    [filteredLogs],
  )

  React.useEffect(() => {
    if (autoScroll && logEndRef.current) {
      logEndRef.current.scrollIntoView({ behavior: 'smooth', block: 'end' })
    }
  }, [filteredLogs.length, autoScroll])

  const handleCopyLogs = () => {
    if (!formattedLogText) return
    void navigator.clipboard?.writeText(formattedLogText).then(
      () => {
        setCopied(true)
        window.setTimeout(() => setCopied(false), 1600)
      },
      () => undefined,
    )
  }

  const handleCancel = async () => {
    if (!client || !run) return
    setCancelling(true)
    try {
      const updated = await client.runs.updateRun({
        runId: run.id,
        updateRunRequest: { status: 'cancelled' },
      })
      setRun(updated)
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Failed to cancel run')
    } finally {
      setCancelling(false)
    }
  }

  const handleDelete = async () => {
    if (!client || !run) return
    setDeleting(true)
    try {
      await client.runs.deleteRun({ runId: run.id })
      setDeleteDialogOpen(false)
      void navigate({
        to: '/p/$projectId/runs',
        params: { projectId: project.id },
      })
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Failed to delete run')
      setDeleting(false)
    }
  }

  const isTerminal = run ? isTerminalStatus(run.status) : false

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
            label: t('Runs'),
            to: '/p/$projectId/runs',
            params: { projectId: project.id },
          },
          { label: run?.title ?? runId },
        ]}
        actions={
          run ? (
            <ActionBar>
              {!isTerminal ? (
                <Button
                  size="small"
                  variant="outlined"
                  tint="danger"
                  disabled={cancelling}
                  onClick={() => void handleCancel()}
                >
                  {cancelling ? (
                    <Spinner size="small" />
                  ) : (
                    <SquareIcon size={14} />
                  )}
                  {cancelling ? t('Cancelling…') : t('Cancel run')}
                </Button>
              ) : (
                <Button
                  size="small"
                  variant="plain"
                  tint="danger"
                  onClick={() => setDeleteDialogOpen(true)}
                >
                  <Trash2Icon size={14} />
                  {t('Delete run')}
                </Button>
              )}
            </ActionBar>
          ) : undefined
        }
      />

      <PageBody>
        {loading && !run ? (
          <Card variant="outlined" size="large">
            <Spinner size="medium" />
          </Card>
        ) : error && !run ? (
          <Callout
            tint="danger"
            icon={<AlertCircleIcon size={16} />}
            title={t('Error')}
          >
            {error}
          </Callout>
        ) : run ? (
          <>
            <PageTitle
              title={run.title}
              description={
                <Inline gap="var(--spacing-2)">
                  <Badge
                    size="small"
                    variant="tinted"
                    tint={runStatusTint(run.status)}
                  >
                    {runStatusLabel(run.status, t)}
                  </Badge>
                  <Tag size="small">{runKindLabel(run.kind, t)}</Tag>
                  <span>
                    {t('Duration')}:{' '}
                    {formatDuration(run.startedAt, run.finishedAt)}
                  </span>
                  {run.exitCode !== null && run.exitCode !== undefined ? (
                    <span>
                      {t('Exit code')}: <Code>{run.exitCode}</Code>
                    </span>
                  ) : null}
                  {streamConnected ? (
                    <Badge size="small" variant="tinted" tint="info">
                      {t('Live stream connected')}
                    </Badge>
                  ) : null}
                </Inline>
              }
            />

            {error ? (
              <Callout tint="danger" icon={<AlertCircleIcon size={16} />}>
                {error}
              </Callout>
            ) : null}

            {run.errorMessage ? (
              <Callout
                tint="danger"
                icon={<AlertCircleIcon size={16} />}
                title={t('Error')}
              >
                {run.errorMessage}
              </Callout>
            ) : null}

            {workflow && workflow.jobs.length > 0 ? (
              <Stack gap="var(--spacing-3)">
                <SectionHeader
                  title={t('Job Graph')}
                  actions={
                    selectedJobId ? (
                      <ActionBar>
                        <Tag size="small">
                          {t('Filtering by job')}: {selectedJobId}
                        </Tag>
                        <Button
                          size="small"
                          variant="plain"
                          onClick={() => setSelectedJobId(null)}
                        >
                          {t('Clear filter')}
                        </Button>
                      </ActionBar>
                    ) : undefined
                  }
                />
                <WorkflowDagGraph
                  jobs={workflow.jobs}
                  steps={run.steps}
                  selectedJobId={selectedJobId}
                  onSelectJob={setSelectedJobId}
                />
              </Stack>
            ) : null}

            {visibleSteps.length > 0 ? (
              <Stack gap="var(--spacing-3)">
                <SectionHeader title={t('Steps')} />
                <Card variant="outlined" size="medium">
                  <Stack gap="var(--spacing-3)">
                    {visibleSteps.map((step, idx) => (
                      <React.Fragment key={step.id}>
                        {idx > 0 ? <Divider /> : null}
                        <Inline justify="space-between">
                          <Stack gap="var(--spacing-0-5, 2px)">
                            <strong style={{ fontSize: '13px' }}>
                              {step.name}
                            </strong>
                            <span
                              style={{
                                fontSize: '12px',
                                color: 'var(--color-content-subtle)',
                              }}
                            >
                              {step.jobId} ·{' '}
                              {formatDuration(step.startedAt, step.finishedAt)}
                            </span>
                          </Stack>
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
              </Stack>
            ) : null}

            <Stack gap="var(--spacing-3)">
              <SectionHeader
                title={`${t('Logs')} (${filteredLogs.length})`}
                actions={
                  <ActionBar>
                    {run.steps.length > 0 ? (
                      <PillTabs<'grouped' | 'raw'>
                        value={logView}
                        onValueChange={setLogView}
                        items={[
                          {
                            value: 'grouped',
                            label: t('Grouped by step'),
                            count: stepLogGroups.length,
                          },
                          {
                            value: 'raw',
                            label: t('Raw stream'),
                          },
                        ]}
                      />
                    ) : null}
                    <SearchField
                      size="small"
                      value={logFilter}
                      onValueChange={setLogFilter}
                      aria-label={t('Filter logs…')}
                      placeholder={t('Filter logs…')}
                    />
                    <Inline gap="var(--spacing-1-5, 6px)">
                      <span style={{ fontSize: '12px' }}>
                        {t('Auto-scroll')}
                      </span>
                      <Switch
                        size="small"
                        checked={autoScroll}
                        onCheckedChange={setAutoScroll}
                      />
                    </Inline>
                    <Button
                      size="small"
                      variant="normal"
                      disabled={!formattedLogText}
                      onClick={handleCopyLogs}
                    >
                      {copied ? (
                        <CheckIcon size={14} />
                      ) : (
                        <CopyIcon size={14} />
                      )}
                      {copied ? t('Copied') : t('Copy logs')}
                    </Button>
                  </ActionBar>
                }
              />

              {logView === 'grouped' &&
              run.steps.length > 0 &&
              stepLogGroups.length > 0 ? (
                <Card variant="outlined" size="small">
                  <Accordion
                    key={`${selectedJobId ?? 'all'}-${logFilter ? 'f' : 'n'}-${stepLogGroups.length}`}
                    divided
                    multiple
                    defaultValue={defaultExpandedGroups}
                  >
                    {stepLogGroups.map((group) => {
                      const groupCode = group.logs
                        .map(
                          (entry) =>
                            `[${entry.ts}] [${entry.stream}] ${entry.message}`,
                        )
                        .join('\n')
                      return (
                        <AccordionItem
                          key={group.id}
                          value={group.id}
                          title={group.name}
                          meta={
                            <ActionBar>
                              {group.jobId ? (
                                <Tag size="small">{group.jobId}</Tag>
                              ) : null}
                              {group.startedAt ? (
                                <span
                                  style={{
                                    fontSize: '12px',
                                    color: 'var(--color-content-subtle)',
                                  }}
                                >
                                  {formatDuration(
                                    group.startedAt,
                                    group.finishedAt,
                                  )}
                                </span>
                              ) : null}
                              <Badge
                                size="small"
                                variant="tinted"
                                tint="neutral"
                              >
                                {t('{count} lines', {
                                  count: group.logs.length,
                                })}
                              </Badge>
                              {group.status ? (
                                <Badge
                                  size="small"
                                  variant="tinted"
                                  tint={runStatusTint(group.status)}
                                >
                                  {runStatusLabel(group.status, t)}
                                </Badge>
                              ) : null}
                            </ActionBar>
                          }
                        >
                          {groupCode ? (
                            <CodeBlock
                              lineNumbers
                              wrap
                              copyable
                              code={groupCode}
                            />
                          ) : (
                            <span
                              style={{
                                fontSize: '12px',
                                color: 'var(--color-content-subtle)',
                              }}
                            >
                              {t('No logs recorded yet.')}
                            </span>
                          )}
                        </AccordionItem>
                      )
                    })}
                  </Accordion>
                </Card>
              ) : formattedLogText ? (
                <CodeBlock
                  title={`${run.id}.log`}
                  lineNumbers
                  wrap
                  code={formattedLogText}
                />
              ) : (
                <Card variant="outlined" size="large">
                  <EmptyState title={t('No logs recorded yet.')} />
                </Card>
              )}
              <div ref={logEndRef} />
            </Stack>

            <Stack gap="var(--spacing-3)">
              <SectionHeader
                title={`${t('Artifacts')} (${run.artifacts.length})`}
              />
              {run.artifacts.length === 0 ? (
                <Card variant="outlined" size="large">
                  <EmptyState title={t('No artifacts produced by this run.')} />
                </Card>
              ) : (
                <Card variant="outlined" size="medium">
                  <Stack gap="var(--spacing-3)">
                    {run.artifacts.map((artifact, idx) => {
                      const downloadUrl = credentials
                        ? getArtifactContentUrl({
                            baseUrl: credentials.serverUrl,
                            token: credentials.token,
                            artifactId: artifact.id,
                          })
                        : '#'

                      return (
                        <React.Fragment key={artifact.id}>
                          {idx > 0 ? <Divider /> : null}
                          <Inline justify="space-between">
                            <Inline gap="var(--spacing-2-5, 10px)">
                              <FileIcon size={16} style={{ flexShrink: 0 }} />
                              <Stack gap="var(--spacing-1)">
                                <strong style={{ fontSize: '13px' }}>
                                  {artifact.name}
                                </strong>
                                <Inline gap="var(--spacing-2)">
                                  <span
                                    style={{
                                      fontSize: '12px',
                                      color: 'var(--color-content-subtle)',
                                    }}
                                  >
                                    {formatBytes(artifact.sizeBytes)}
                                  </span>
                                  <Tag size="small">{artifact.mimeType}</Tag>
                                  <span
                                    style={{
                                      fontSize: '12px',
                                      color: 'var(--color-content-subtle)',
                                    }}
                                  >
                                    {formatTimestamp(artifact.createdAt)}
                                  </span>
                                </Inline>
                              </Stack>
                            </Inline>
                            <a
                              href={downloadUrl}
                              download={artifact.name}
                              style={{ textDecoration: 'none' }}
                            >
                              <Button size="small" variant="tinted">
                                <DownloadIcon size={14} />
                                {t('Download')}
                              </Button>
                            </a>
                          </Inline>
                        </React.Fragment>
                      )
                    })}
                  </Stack>
                </Card>
              )}
            </Stack>
          </>
        ) : null}
      </PageBody>

      <Dialog
        open={deleteDialogOpen}
        onOpenChange={setDeleteDialogOpen}
        tone="danger"
        width="26rem"
      >
        <DialogHeader
          title={t('Delete this run?')}
          subtitle={t(
            'Logs and metadata for this run will be permanently removed.',
          )}
        />
        <DialogBody>
          {run ? (
            <Stack gap="var(--spacing-1)">
              <strong>{run.title}</strong>
              <Code>{run.id}</Code>
            </Stack>
          ) : null}
        </DialogBody>
        <DialogFooter>
          <ActionBar align="end">
            <DialogClose render={<Button size="small" variant="normal" />}>
              {t('Cancel')}
            </DialogClose>
            <Button
              size="small"
              variant="filled"
              tint="danger"
              disabled={deleting}
              onClick={() => void handleDelete()}
            >
              {t('Delete run')}
            </Button>
          </ActionBar>
        </DialogFooter>
      </Dialog>
    </>
  )
}
