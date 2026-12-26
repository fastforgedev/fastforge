import * as React from 'react'
import { createFileRoute } from '@tanstack/react-router'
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
  RefreshCwIcon,
  ShieldAlertIcon,
  ShieldCheckIcon,
} from 'lucide-react'
import {
  PageBody,
  SectionHeader,
  Stack,
} from '#/components/page-body'
import { PageHeader } from '#/components/page-header'
import { useConnection } from '#/lib/connection'
import {
  formatTimestamp,
  signingStatusLabel,
  signingStatusTint,
} from '#/lib/format'
import {
  expiryStatusLabel,
  expiryStatusTint,
  fetchProjectSigningStatus,
  formatDaysRemaining,
  signingAssetKindLabel,
  type ProjectSigningStatusResponse,
} from '#/lib/health-api'
import { useI18n } from '#/lib/i18n'
import { useCurrentProject } from '#/lib/project-context'

export const Route = createFileRoute('/p/$projectId/settings/signing')({
  component: SigningSettingsPage,
})

function SigningSettingsPage() {
  const project = useCurrentProject()
  const { credentials } = useConnection()
  const { t } = useI18n()

  const [signing, setSigning] =
    React.useState<ProjectSigningStatusResponse | null>(null)
  const [loading, setLoading] = React.useState(true)
  const [error, setError] = React.useState<string | null>(null)

  const loadSigning = React.useCallback(async () => {
    if (!credentials) return
    setLoading(true)
    setError(null)
    try {
      const resp = await fetchProjectSigningStatus(credentials, project.id)
      setSigning(resp)
    } catch (err) {
      setError(
        err instanceof Error
          ? err.message
          : 'Failed to load signing readiness',
      )
    } finally {
      setLoading(false)
    }
  }, [credentials, project.id])

  React.useEffect(() => {
    void loadSigning()
  }, [loadSigning])

  const expirySummary = signing?.expirySummary
  const hasExpiryAlert =
    !!expirySummary &&
    (expirySummary.expired > 0 || expirySummary.expiringSoon > 0)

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
          { label: t('Settings') },
          { label: t('Signing') },
        ]}
        actions={
          <Button
            size="small"
            variant="normal"
            disabled={loading}
            onClick={() => void loadSigning()}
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
          </Callout>
        ) : null}

        {loading && !signing ? (
          <Card variant="outlined" size="large">
            <Spinner size="medium" />
          </Card>
        ) : !signing ? (
          <Card variant="outlined" size="large">
            <EmptyState title={t('No signing checks reported.')} />
          </Card>
        ) : (
          <>
            <Stack gap="var(--spacing-3)">
              <SectionHeader
                title={t('Certificate & Profile Expiry')}
                actions={
                  <ActionBar>
                    <Badge size="small" variant="tinted" tint="success">
                      {t('Valid')}: {signing.expirySummary.valid}
                    </Badge>
                    <Badge
                      size="small"
                      variant="tinted"
                      tint={
                        signing.expirySummary.expiringSoon > 0
                          ? 'warning'
                          : 'neutral'
                      }
                    >
                      {t('Expiring (<30d)')}:{' '}
                      {signing.expirySummary.expiringSoon}
                    </Badge>
                    <Badge
                      size="small"
                      variant="tinted"
                      tint={
                        signing.expirySummary.expired > 0 ? 'danger' : 'neutral'
                      }
                    >
                      {t('Expired')}: {signing.expirySummary.expired}
                    </Badge>
                  </ActionBar>
                }
              />
              {signing.assets.length === 0 ? (
                <Card variant="outlined" size="large">
                  <EmptyState
                    title={t(
                      'No local certificates, provisioning profiles, or Android keystores detected.',
                    )}
                  />
                </Card>
              ) : (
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
                    {signing.assets.map((asset) => (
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
                            {asset.details.length > 0 ? (
                              <span
                                style={{
                                  fontSize: '11px',
                                  color: 'var(--color-content-subtle)',
                                  overflowWrap: 'anywhere',
                                }}
                              >
                                {asset.details.join(' · ')}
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
              )}
            </Stack>

            {signing.groups.length === 0 ? (
              <Card variant="outlined" size="large">
                <EmptyState title={t('No signing checks reported.')} />
              </Card>
            ) : (
              <Card variant="outlined" size="small">
                <Accordion
                  divided
                  multiple
                  defaultValue={signing.groups.map((g) => g.platform)}
                >
                  {signing.groups.map((group) => (
                    <AccordionItem
                      key={group.platform}
                      value={group.platform}
                      title={group.label}
                      meta={
                        <ActionBar>
                          <Tag size="small">{group.platform}</Tag>
                          <Badge size="small" variant="tinted" tint="neutral">
                            {group.items.length}
                          </Badge>
                        </ActionBar>
                      }
                    >
                      <Stack gap="var(--spacing-3)">
                        {group.items.map((item, idx) => (
                          <React.Fragment key={item.id}>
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
                                <ShieldCheckIcon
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
                                  {item.source ? (
                                    <span
                                      style={{
                                        fontSize: '12px',
                                        color: 'var(--color-content-subtle)',
                                      }}
                                    >
                                      {t('Source')}: <Code>{item.source}</Code>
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
                                tint={signingStatusTint(item.status)}
                                style={{ flexShrink: 0 }}
                              >
                                {signingStatusLabel(item.status, t)}
                              </Badge>
                            </div>
                          </React.Fragment>
                        ))}
                      </Stack>
                    </AccordionItem>
                  ))}
                </Accordion>
              </Card>
            )}
          </>
        )}
      </PageBody>
    </>
  )
}
