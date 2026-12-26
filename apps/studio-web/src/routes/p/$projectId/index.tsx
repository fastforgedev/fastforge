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
  CheckIcon,
  CopyIcon,
  PlugZapIcon,
  RefreshCwIcon,
  ShieldAlertIcon,
  ShieldCheckIcon,
  StethoscopeIcon,
} from 'lucide-react'
import type {
  ProjectAnalysisResponse,
  RunSummary,
  StoreSummary,
  StoreVerificationResponse,
} from 'studio-api-client'
import {
  Inline,
  PageBody,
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
  storeCredentialLabel,
  storeCredentialTint,
  storeVerificationTint,
} from '#/lib/format'
import {
  expiryStatusLabel,
  expiryStatusTint,
  fetchProjectDiagnostics,
  fetchProjectSigningStatus,
  formatDaysRemaining,
  signingAssetKindLabel,
  type ProjectDiagnosticsWithInstallResponse,
  type ProjectSigningStatusResponse,
} from '#/lib/health-api'
import { useI18n } from '#/lib/i18n'
import { useCurrentProject } from '#/lib/project-context'

export const Route = createFileRoute('/p/$projectId/')({
  component: ProjectOverviewPage,
})

function ProjectOverviewPage() {
  const project = useCurrentProject()
  const { client, credentials } = useConnection()
  const { t } = useI18n()
  const navigate = useNavigate()

  const [analysis, setAnalysis] =
    React.useState<ProjectAnalysisResponse | null>(null)
  const [diagnostics, setDiagnostics] =
    React.useState<ProjectDiagnosticsWithInstallResponse | null>(null)
  const [signingStatus, setSigningStatus] =
    React.useState<ProjectSigningStatusResponse | null>(null)
  const [stores, setStores] = React.useState<StoreSummary[]>([])
  const [storeVerifications, setStoreVerifications] = React.useState<
    Record<string, StoreVerificationResponse>
  >({})
  const [testingStores, setTestingStores] = React.useState<
    Record<string, boolean>
  >({})
  const [recentRuns, setRecentRuns] = React.useState<RunSummary[]>([])
  const [loading, setLoading] = React.useState(true)
  const [runningDiagnostics, setRunningDiagnostics] = React.useState(false)
  const [copiedCommand, setCopiedCommand] = React.useState<string | null>(null)
  const [error, setError] = React.useState<string | null>(null)

  const loadOverview = React.useCallback(async () => {
    if (!client || !credentials) return
    setLoading(true)
    setError(null)
    try {
      const [analysisResp, diagResp, signingResp, storesResp, runsResp] =
        await Promise.all([
          client.projects.getProjectAnalysis({ projectId: project.id }),
          fetchProjectDiagnostics(credentials, project.id),
          fetchProjectSigningStatus(credentials, project.id),
          client.stores.listProjectStores({ projectId: project.id }),
          client.runs.listProjectRuns({ projectId: project.id, limit: 5 }),
        ])
      setAnalysis(analysisResp)
      setDiagnostics(diagResp)
      setSigningStatus(signingResp)
      setStores(storesResp.items)
      setRecentRuns(runsResp.items)
    } catch (err) {
      setError(
        err instanceof Error ? err.message : 'Failed to load project overview',
      )
    } finally {
      setLoading(false)
    }
  }, [client, credentials, project.id])

  React.useEffect(() => {
    void loadOverview()
  }, [loadOverview])

  const rerunDiagnostics = async () => {
    if (!credentials) return
    setRunningDiagnostics(true)
    try {
      const diagResp = await fetchProjectDiagnostics(credentials, project.id)
      setDiagnostics(diagResp)
    } catch (err) {
      setError(
        err instanceof Error ? err.message : 'Failed to run diagnostics',
      )
    } finally {
      setRunningDiagnostics(false)
    }
  }

  const copyInstallCommand = async (cmd: string) => {
    try {
      await navigator.clipboard.writeText(cmd)
      setCopiedCommand(cmd)
      window.setTimeout(() => {
        setCopiedCommand((prev) => (prev === cmd ? null : prev))
      }, 2000)
    } catch {
      // Clipboard API may be unavailable in non-secure contexts
    }
  }

  const testStoreConnection = async (storeId: string) => {
    if (!client) return
    setTestingStores((prev) => ({ ...prev, [storeId]: true }))
    try {
      const result = await client.stores.createProjectStoreVerification({
        projectId: project.id,
        storeId,
      })
      setStoreVerifications((prev) => ({ ...prev, [storeId]: result }))
    } catch (err) {
      setError(
        err instanceof Error
          ? err.message
          : `Failed to test connection for ${storeId}`,
      )
    } finally {
      setTestingStores((prev) => ({ ...prev, [storeId]: false }))
    }
  }

  const testAllStores = async () => {
    if (!client || stores.length === 0) return
    await Promise.all(stores.map((s) => testStoreConnection(s.id)))
  }

  const expirySummary = signingStatus?.expirySummary
  const hasExpiryAlert =
    !!expirySummary &&
    (expirySummary.expired > 0 || expirySummary.expiringSoon > 0)
  const readyStoresCount = stores.filter(
    (s) => s.credentialStatus === 'ready',
  ).length
  const anyStoreTesting = Object.values(testingStores).some(Boolean)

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

        {hasExpiryAlert && expirySummary ? (
          <Callout
            tint={expirySummary.expired > 0 ? 'danger' : 'warning'}
            icon={<ShieldAlertIcon size={16} />}
            title={t('Signing asset expiry alert')}
          >
            <div
              style={{
                display: 'flex',
                alignItems: 'center',
                justifyContent: 'space-between',
                gap: 'var(--spacing-3)',
                flexWrap: 'wrap',
              }}
            >
              <span>
                {expirySummary.expired > 0 && expirySummary.expiringSoon > 0
                  ? t(
                      '{expired} expired and {soon} expiring within {days} days.',
                      {
                        expired: expirySummary.expired,
                        soon: expirySummary.expiringSoon,
                        days: expirySummary.warningThresholdDays,
                      },
                    )
                  : expirySummary.expired > 0
                    ? t('{expired} signing asset(s) have already expired.', {
                        expired: expirySummary.expired,
                      })
                    : t('{soon} signing asset(s) expiring within {days} days.', {
                        soon: expirySummary.expiringSoon,
                        days: expirySummary.warningThresholdDays,
                      })}
              </span>
              <Button
                size="small"
                variant="normal"
                onClick={() =>
                  void navigate({
                    to: '/p/$projectId/settings/signing',
                    params: { projectId: project.id },
                  })
                }
              >
                {t('Inspect signing')}
                <ArrowRightIcon size={12} />
              </Button>
            </div>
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

            <Card variant="raised" size="large">
              <Stack gap="var(--spacing-2)">
                <span
                  style={{
                    fontSize: '12px',
                    color: 'var(--color-content-subtle)',
                  }}
                >
                  {t('Signing & Certificates')}
                </span>
                {expirySummary ? (
                  <Inline gap="var(--spacing-1-5, 6px)">
                    <Badge size="small" variant="tinted" tint="success">
                      {t('Valid')}: {expirySummary.valid}
                    </Badge>
                    <Badge
                      size="small"
                      variant="tinted"
                      tint={expirySummary.expiringSoon > 0 ? 'warning' : 'neutral'}
                    >
                      {t('Expiring (<30d)')}: {expirySummary.expiringSoon}
                    </Badge>
                    <Badge
                      size="small"
                      variant="tinted"
                      tint={expirySummary.expired > 0 ? 'danger' : 'neutral'}
                    >
                      {t('Expired')}: {expirySummary.expired}
                    </Badge>
                  </Inline>
                ) : (
                  <Spinner size="small" />
                )}
                <div>
                  <Button
                    size="small"
                    variant="normal"
                    onClick={() =>
                      void navigate({
                        to: '/p/$projectId/settings/signing',
                        params: { projectId: project.id },
                      })
                    }
                  >
                    <ShieldCheckIcon size={13} />
                    {t('Inspect signing')}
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
                  {t('Store Connectivity')}
                </span>
                <Inline gap="var(--spacing-1-5, 6px)">
                  <Badge
                    size="small"
                    variant="tinted"
                    tint={readyStoresCount > 0 ? 'success' : 'neutral'}
                  >
                    {t('Ready')}: {readyStoresCount}/{stores.length}
                  </Badge>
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
                <div>
                  <Button
                    size="small"
                    variant="normal"
                    disabled={anyStoreTesting || stores.length === 0}
                    onClick={() => void testAllStores()}
                  >
                    {anyStoreTesting ? (
                      <Spinner size="small" />
                    ) : (
                      <PlugZapIcon size={13} />
                    )}
                    {anyStoreTesting ? t('Testing…') : t('Test all stores')}
                  </Button>
                </div>
              </Stack>
            </Card>
          </StatGrid>
        ) : null}

        <Stack gap="var(--spacing-3)">
          <SectionHeader
            title={t('Store Connectivity')}
            actions={
              <ActionBar>
                <Button
                  size="small"
                  variant="normal"
                  disabled={anyStoreTesting || stores.length === 0}
                  onClick={() => void testAllStores()}
                >
                  {anyStoreTesting ? (
                    <Spinner size="small" />
                  ) : (
                    <PlugZapIcon size={13} />
                  )}
                  {anyStoreTesting ? t('Testing…') : t('Test all stores')}
                </Button>
                <Button
                  size="small"
                  variant="plain"
                  onClick={() =>
                    void navigate({
                      to: '/p/$projectId/stores',
                      params: { projectId: project.id },
                    })
                  }
                >
                  {t('Manage stores')}
                  <ArrowRightIcon size={13} />
                </Button>
              </ActionBar>
            }
          />
          {stores.length === 0 ? (
            <Card variant="outlined" size="large">
              <EmptyState title={t('No stores available.')} />
            </Card>
          ) : (
            <Card variant="outlined" size="small">
              <Table>
                <TableHead>
                  <TableCell head>{t('Stores')}</TableCell>
                  <TableCell head>{t('Credentials')}</TableCell>
                  <TableCell head>{t('Apps')}</TableCell>
                  <TableCell head>{t('Verification result')}</TableCell>
                  <TableCell head align="end">
                    {t('Test connection')}
                  </TableCell>
                </TableHead>
                {stores.map((store) => {
                  const verification = storeVerifications[store.id]
                  const isTesting = !!testingStores[store.id]
                  return (
                    <TableRow key={store.id}>
                      <TableCell>
                        <Stack gap="2px">
                          <strong>{store.name}</strong>
                          {store.missingFields.length > 0 ? (
                            <span
                              style={{
                                fontSize: '12px',
                                color: 'var(--color-content-subtle)',
                              }}
                            >
                              {t('Missing fields')}:{' '}
                              {store.missingFields.join(', ')}
                            </span>
                          ) : null}
                        </Stack>
                      </TableCell>
                      <TableCell>
                        <Badge
                          size="small"
                          variant="tinted"
                          tint={storeCredentialTint(store.credentialStatus)}
                        >
                          {storeCredentialLabel(store.credentialStatus, t)}
                        </Badge>
                      </TableCell>
                      <TableCell>{store.appCount}</TableCell>
                      <TableCell>
                        {verification ? (
                          <Inline gap="var(--spacing-2)">
                            <Badge
                              size="small"
                              variant="tinted"
                              tint={storeVerificationTint(verification.status)}
                            >
                              {verification.status === 'ok'
                                ? t('Verified')
                                : verification.status === 'unconfigured'
                                  ? t('Unconfigured')
                                  : t('Failed')}
                            </Badge>
                            <span
                              style={{
                                fontSize: '12px',
                                color: 'var(--color-content-subtle)',
                              }}
                            >
                              {verification.message}
                            </span>
                          </Inline>
                        ) : (
                          <span
                            style={{
                              fontSize: '12px',
                              color: 'var(--color-content-subtle)',
                            }}
                          >
                            {t('Not tested yet')}
                          </span>
                        )}
                      </TableCell>
                      <TableCell align="end">
                        <Button
                          size="small"
                          variant="normal"
                          disabled={isTesting}
                          onClick={() => void testStoreConnection(store.id)}
                        >
                          {isTesting ? (
                            <Spinner size="small" />
                          ) : (
                            <PlugZapIcon size={13} />
                          )}
                          {isTesting ? t('Testing…') : t('Test connection')}
                        </Button>
                      </TableCell>
                    </TableRow>
                  )
                })}
              </Table>
            </Card>
          )}
        </Stack>

        <Stack gap="var(--spacing-3)">
          <SectionHeader
            title={t('Certificate & Profile Expiry')}
            actions={
              <Button
                size="small"
                variant="plain"
                onClick={() =>
                  void navigate({
                    to: '/p/$projectId/settings/signing',
                    params: { projectId: project.id },
                  })
                }
              >
                {t('Inspect signing')}
                <ArrowRightIcon size={13} />
              </Button>
            }
          />
          {signingStatus && signingStatus.assets.length > 0 ? (
            <Card variant="outlined" size="small">
              <Table>
                <TableHead>
                  <TableCell head>{t('Asset')}</TableCell>
                  <TableCell head>{t('Type')}</TableCell>
                  <TableCell head>{t('Expires')}</TableCell>
                  <TableCell head>{t('Remaining')}</TableCell>
                  <TableCell head align="end">
                    {t('Source')}
                  </TableCell>
                </TableHead>
                {signingStatus.assets.map((asset) => (
                  <TableRow key={asset.id}>
                    <TableCell>
                      <Stack gap="2px">
                        <strong>{asset.name}</strong>
                        {asset.issuer ? (
                          <span
                            style={{
                              fontSize: '12px',
                              color: 'var(--color-content-subtle)',
                            }}
                          >
                            {asset.issuer}
                          </span>
                        ) : null}
                      </Stack>
                    </TableCell>
                    <TableCell>
                      <Tag size="small">
                        {signingAssetKindLabel(asset.kind, t)}
                      </Tag>
                    </TableCell>
                    <TableCell>{formatTimestamp(asset.expiresAt)}</TableCell>
                    <TableCell>
                      <Badge
                        size="small"
                        variant="tinted"
                        tint={expiryStatusTint(asset.status)}
                      >
                        {asset.daysRemaining !== null &&
                        asset.daysRemaining !== undefined
                          ? formatDaysRemaining(
                              asset.daysRemaining,
                              asset.status,
                              t,
                            )
                          : expiryStatusLabel(asset.status, t)}
                      </Badge>
                    </TableCell>
                    <TableCell align="end">
                      <Code>{asset.source}</Code>
                    </TableCell>
                  </TableRow>
                ))}
              </Table>
            </Card>
          ) : (
            <Card variant="outlined" size="large">
              <EmptyState
                title={t(
                  'No local certificates, provisioning profiles, or Android keystores detected.',
                )}
              />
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
                                {item.installCommand ? (
                                  <Inline gap="var(--spacing-2)">
                                    <span
                                      style={{
                                        fontSize: '12px',
                                        color: 'var(--color-content-subtle)',
                                      }}
                                    >
                                      {t('Install command')}:
                                    </span>
                                    <Code>{item.installCommand}</Code>
                                    <Button
                                      size="small"
                                      variant="plain"
                                      onClick={() =>
                                        void copyInstallCommand(
                                          item.installCommand!,
                                        )
                                      }
                                    >
                                      {copiedCommand === item.installCommand ? (
                                        <CheckIcon size={12} />
                                      ) : (
                                        <CopyIcon size={12} />
                                      )}
                                      {copiedCommand === item.installCommand
                                        ? t('Copied')
                                        : t('Copy command')}
                                    </Button>
                                  </Inline>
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
      </PageBody>
    </>
  )
}
