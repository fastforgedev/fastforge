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
  Divider,
  EmptyState,
  Spinner,
  Table,
  TableCell,
  TableHead,
  TableRow,
  Tag,
} from '@dazzlabs/dazzui'
import {
  AlertCircleIcon,
  ArrowRightIcon,
  CheckCircle2Icon,
  RefreshCwIcon,
  StethoscopeIcon,
} from 'lucide-react'
import type {
  ProjectAnalysisResponse,
  ProjectDiagnosticsResponse,
  RunSummary,
} from 'studio-api-client'
import {
  Inline,
  PageBody,
  PageTitle,
  SectionHeader,
  Stack,
  StatGrid,
} from '#/components/page-body'
import { PageHeader } from '#/components/page-header'
import { useConnection } from '#/lib/connection'
import {
  diagnosticStatusLabel,
  diagnosticStatusTint,
  formatDuration,
  formatTimestamp,
  runKindLabel,
  runStatusLabel,
  runStatusTint,
} from '#/lib/format'
import { useI18n } from '#/lib/i18n'
import { useCurrentProject } from '#/lib/project-context'

export const Route = createFileRoute('/p/$projectId/')({
  component: ProjectOverviewPage,
})

function ProjectOverviewPage() {
  const project = useCurrentProject()
  const { client } = useConnection()
  const { t } = useI18n()
  const navigate = useNavigate()

  const [analysis, setAnalysis] =
    React.useState<ProjectAnalysisResponse | null>(null)
  const [diagnostics, setDiagnostics] =
    React.useState<ProjectDiagnosticsResponse | null>(null)
  const [recentRuns, setRecentRuns] = React.useState<RunSummary[]>([])
  const [loading, setLoading] = React.useState(true)
  const [runningDiagnostics, setRunningDiagnostics] = React.useState(false)
  const [error, setError] = React.useState<string | null>(null)

  const loadOverview = React.useCallback(async () => {
    if (!client) return
    setLoading(true)
    setError(null)
    try {
      const [analysisResp, diagResp, runsResp] = await Promise.all([
        client.projects.getProjectAnalysis({ projectId: project.id }),
        client.projects.getProjectDiagnostics({ projectId: project.id }),
        client.runs.listProjectRuns({ projectId: project.id, limit: 5 }),
      ])
      setAnalysis(analysisResp)
      setDiagnostics(diagResp)
      setRecentRuns(runsResp.items)
    } catch (err) {
      setError(
        err instanceof Error ? err.message : 'Failed to load project overview',
      )
    } finally {
      setLoading(false)
    }
  }, [client, project.id])

  React.useEffect(() => {
    void loadOverview()
  }, [loadOverview])

  const rerunDiagnostics = async () => {
    if (!client) return
    setRunningDiagnostics(true)
    try {
      const diagResp = await client.projects.getProjectDiagnostics({
        projectId: project.id,
      })
      setDiagnostics(diagResp)
    } catch (err) {
      setError(
        err instanceof Error ? err.message : 'Failed to run diagnostics',
      )
    } finally {
      setRunningDiagnostics(false)
    }
  }

  return (
    <>
      <PageHeader
        crumbs={[
          { label: t('Projects'), to: '/' },
          { label: project.name },
          { label: t('Overview') },
        ]}
        actions={
          <Button
            size="small"
            variant="normal"
            disabled={loading}
            onClick={() => void loadOverview()}
          >
            {loading ? <Spinner size="small" /> : <RefreshCwIcon size={14} />}
            {t('Refresh')}
          </Button>
        }
      />

      <PageBody>
        {error ? (
          <Callout
            tint="danger"
            icon={<AlertCircleIcon size={16} />}
            title={t('Error')}
          >
            {error}
          </Callout>
        ) : null}

        {loading && !analysis ? (
          <Card variant="outlined" size="large">
            <Spinner size="medium" />
          </Card>
        ) : analysis ? (
          <StatGrid>
            <Card variant="raised" size="large">
              <Stack gap="var(--spacing-2)">
                <span
                  style={{
                    fontSize: '12px',
                    color: 'var(--color-content-subtle)',
                  }}
                >
                  {t('Framework')} &amp; {t('Builders')}
                </span>
                <strong style={{ fontSize: '20px' }}>
                  {analysis.framework ?? t('Unknown')}
                </strong>
                <Inline gap="var(--spacing-1-5, 6px)">
                  {analysis.builders.length > 0 ? (
                    analysis.builders.map((builder) => (
                      <Tag key={builder} size="small">
                        {builder}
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

            <Card variant="raised" size="large">
              <Stack gap="var(--spacing-2)">
                <span
                  style={{
                    fontSize: '12px',
                    color: 'var(--color-content-subtle)',
                  }}
                >
                  {t('Platforms')} &amp; {t('Configuration')}
                </span>
                <Inline gap="var(--spacing-2)">
                  <Badge
                    size="small"
                    variant="tinted"
                    tint={
                      analysis.configValid === true
                        ? 'success'
                        : analysis.configValid === false
                          ? 'danger'
                          : 'neutral'
                    }
                  >
                    {analysis.configValid === true
                      ? t('Valid')
                      : analysis.configValid === false
                        ? t('Invalid')
                        : t('Not configured')}
                  </Badge>
                </Inline>
                <Inline gap="var(--spacing-1-5, 6px)">
                  {analysis.platforms.length > 0 ? (
                    analysis.platforms.map((platform) => (
                      <Tag key={platform} size="small">
                        {platform}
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

            <Card variant="raised" size="large">
              <Stack gap="var(--spacing-2)">
                <span
                  style={{
                    fontSize: '12px',
                    color: 'var(--color-content-subtle)',
                  }}
                >
                  {t('Workflows')}
                </span>
                <strong style={{ fontSize: '20px' }}>
                  {analysis.workflowCount}
                </strong>
                <div>
                  <Button
                    size="small"
                    variant="tinted"
                    onClick={() =>
                      void navigate({
                        to: '/p/$projectId/workflows',
                        params: { projectId: project.id },
                      })
                    }
                  >
                    {t('Workflows')}
                    <ArrowRightIcon size={12} />
                  </Button>
                </div>
              </Stack>
            </Card>

            <Card variant="raised" size="large">
              <Stack gap="var(--spacing-2)">
                <span
                  style={{
                    fontSize: '12px',
                    color: 'var(--color-content-subtle)',
                  }}
                >
                  {t('Doctor Diagnostics')}
                </span>
                {diagnostics ? (
                  <Inline gap="var(--spacing-1-5, 6px)">
                    <Badge size="small" variant="tinted" tint="success">
                      {t('Passed')}: {diagnostics.summary.passed}
                    </Badge>
                    <Badge size="small" variant="tinted" tint="warning">
                      {t('Warnings')}: {diagnostics.summary.warnings}
                    </Badge>
                    <Badge size="small" variant="tinted" tint="danger">
                      {t('Errors')}: {diagnostics.summary.errors}
                    </Badge>
                  </Inline>
                ) : (
                  <Spinner size="small" />
                )}
                <div>
                  <Button
                    size="small"
                    variant="normal"
                    disabled={runningDiagnostics}
                    onClick={() => void rerunDiagnostics()}
                  >
                    {runningDiagnostics ? (
                      <Spinner size="small" />
                    ) : (
                      <StethoscopeIcon size={13} />
                    )}
                    {runningDiagnostics
                      ? t('Running diagnostics…')
                      : t('Re-run diagnostics')}
                  </Button>
                </div>
              </Stack>
            </Card>
          </StatGrid>
        ) : null}

        <Stack gap="var(--spacing-3)">
          <SectionHeader
            title={t('Recent Runs')}
            actions={
              <Button
                size="small"
                variant="plain"
                onClick={() =>
                  void navigate({
                    to: '/p/$projectId/runs',
                    params: { projectId: project.id },
                  })
                }
              >
                {t('View all runs')}
                <ArrowRightIcon size={13} />
              </Button>
            }
          />
          {recentRuns.length === 0 ? (
            <Card variant="outlined" size="large">
              <EmptyState title={t('No runs yet')} />
            </Card>
          ) : (
            <Card variant="outlined" size="small">
              <Table>
                <TableHead>
                  <TableCell head>{t('Title')}</TableCell>
                  <TableCell head>{t('Kind')}</TableCell>
                  <TableCell head>{t('Status')}</TableCell>
                  <TableCell head>{t('Duration')}</TableCell>
                  <TableCell head align="end">
                    {t('Started')}
                  </TableCell>
                </TableHead>
                {recentRuns.map((run) => (
                  <TableRow
                    key={run.id}
                    interactive
                    onClick={() =>
                      void navigate({
                        to: '/p/$projectId/runs/$runId',
                        params: { projectId: project.id, runId: run.id },
                      })
                    }
                  >
                    <TableCell>{run.title}</TableCell>
                    <TableCell>
                      <Tag size="small">{runKindLabel(run.kind, t)}</Tag>
                    </TableCell>
                    <TableCell>
                      <Badge
                        size="small"
                        variant="tinted"
                        tint={runStatusTint(run.status)}
                      >
                        {runStatusLabel(run.status, t)}
                      </Badge>
                    </TableCell>
                    <TableCell>
                      {formatDuration(run.startedAt, run.finishedAt)}
                    </TableCell>
                    <TableCell align="end">
                      {formatTimestamp(run.startedAt ?? run.createdAt)}
                    </TableCell>
                  </TableRow>
                ))}
              </Table>
            </Card>
          )}
        </Stack>

        <Stack gap="var(--spacing-3)">
          <SectionHeader
            title={t('Doctor Diagnostics')}
            actions={
              <ActionBar>
                {diagnostics ? (
                  <>
                    <Badge size="small" variant="tinted" tint="success">
                      {t('Passed')}: {diagnostics.summary.passed}
                    </Badge>
                    <Badge size="small" variant="tinted" tint="warning">
                      {t('Warnings')}: {diagnostics.summary.warnings}
                    </Badge>
                    <Badge size="small" variant="tinted" tint="danger">
                      {t('Errors')}: {diagnostics.summary.errors}
                    </Badge>
                  </>
                ) : null}
              </ActionBar>
            }
          />
          {diagnostics ? (
            <Card variant="outlined" size="small">
              <Accordion
                divided
                multiple
                defaultValue={diagnostics.groups.map((g) => g.id)}
              >
                {diagnostics.groups.map((group) => (
                  <AccordionItem
                    key={group.id}
                    value={group.id}
                    title={group.title}
                    meta={
                      <Badge
                        size="small"
                        variant="tinted"
                        tint={diagnosticStatusTint(group.status)}
                      >
                        {diagnosticStatusLabel(group.status, t)}
                      </Badge>
                    }
                  >
                    <Stack gap="var(--spacing-3)">
                      {group.items.map((item, idx) => (
                        <React.Fragment key={`${group.id}-${item.name}`}>
                          {idx > 0 ? <Divider /> : null}
                          <div
                            style={{
                              display: 'flex',
                              alignItems: 'flex-start',
                              justifyContent: 'space-between',
                              gap: 'var(--spacing-4)',
                            }}
                          >
                            <div
                              style={{
                                display: 'flex',
                                alignItems: 'flex-start',
                                gap: 'var(--spacing-2-5, 10px)',
                                minWidth: 0,
                                flex: 1,
                              }}
                            >
                              <CheckCircle2Icon
                                size={15}
                                style={{
                                  flexShrink: 0,
                                  marginTop: '2px',
                                  color: 'var(--color-content-subtle)',
                                }}
                              />
                              <Stack gap="var(--spacing-1)">
                                <strong style={{ fontSize: '13px' }}>
                                  {item.name}
                                </strong>
                                <span
                                  style={{
                                    fontSize: '12px',
                                    color: 'var(--color-content-subtle)',
                                    overflowWrap: 'anywhere',
                                  }}
                                >
                                  {item.summary}
                                </span>
                                {item.version ? (
                                  <span
                                    style={{
                                      fontSize: '12px',
                                      color: 'var(--color-content-subtle)',
                                      overflowWrap: 'anywhere',
                                    }}
                                  >
                                    {t('Version')}: <Code>{item.version}</Code>
                                  </span>
                                ) : null}
                                {item.path ? (
                                  <span
                                    style={{
                                      fontSize: '12px',
                                      color: 'var(--color-content-subtle)',
                                      overflowWrap: 'anywhere',
                                    }}
                                  >
                                    {t('Path')}: <Code>{item.path}</Code>
                                  </span>
                                ) : null}
                                {item.hint ? (
                                  <span
                                    style={{
                                      fontSize: '12px',
                                      color: 'var(--color-content-subtle)',
                                      overflowWrap: 'anywhere',
                                    }}
                                  >
                                    {t('Hint')}: {item.hint}
                                  </span>
                                ) : null}
                              </Stack>
                            </div>
                            <Badge
                              size="small"
                              variant="tinted"
                              tint={diagnosticStatusTint(item.status)}
                              style={{ flexShrink: 0 }}
                            >
                              {diagnosticStatusLabel(item.status, t)}
                            </Badge>
                          </div>
                        </React.Fragment>
                      ))}
                    </Stack>
                  </AccordionItem>
                ))}
              </Accordion>
            </Card>
          ) : loading ? (
            <Card variant="outlined" size="large">
              <Spinner size="medium" />
            </Card>
          ) : null}
        </Stack>
      </PageBody>
    </>
  )
}
