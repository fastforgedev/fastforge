import * as React from 'react'
import { createFileRoute, useNavigate } from '@tanstack/react-router'
import {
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
  BookOpenIcon,
  CheckCircle2Icon,
  RefreshCwIcon,
  Settings2Icon,
  ShieldCheckIcon,
} from 'lucide-react'
import type {
  StoreAppSummary,
  StoreDetail,
  StoreSummary,
  StoreVerificationResponse,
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
  formatTimestamp,
  signingStatusLabel,
  signingStatusTint,
  storeCredentialLabel,
  storeCredentialTint,
  storeVerificationTint,
} from '#/lib/format'
import { useI18n } from '#/lib/i18n'
import { useCurrentProject } from '#/lib/project-context'

export const Route = createFileRoute('/p/$projectId/stores/')({
  component: StoresWorkbenchPage,
})

function storeDotTone(status: string) {
  switch (status) {
    case 'ready':
      return 'success' as const
    case 'invalid':
      return 'danger' as const
    case 'missing':
      return 'warning' as const
    default:
      return 'neutral' as const
  }
}

function StoresWorkbenchPage() {
  const project = useCurrentProject()
  const { client } = useConnection()
  const { t } = useI18n()
  const navigate = useNavigate()

  const [stores, setStores] = React.useState<StoreSummary[]>([])
  const [selectedId, setSelectedId] = React.useState<string | null>(null)
  const [detail, setDetail] = React.useState<StoreDetail | null>(null)
  const [apps, setApps] = React.useState<StoreAppSummary[]>([])
  const [loadingList, setLoadingList] = React.useState(true)
  const [loadingDetail, setLoadingDetail] = React.useState(false)
  const [verifying, setVerifying] = React.useState(false)
  const [verification, setVerification] =
    React.useState<StoreVerificationResponse | null>(null)
  const [error, setError] = React.useState<string | null>(null)

  const loadStores = React.useCallback(async () => {
    if (!client) return
    setLoadingList(true)
    setError(null)
    try {
      const resp = await client.stores.listProjectStores({
        projectId: project.id,
      })
      setStores(resp.items)
      setSelectedId((prev) => {
        if (prev && resp.items.some((s) => s.id === prev)) return prev
        return resp.items[0]?.id ?? null
      })
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Failed to load stores')
    } finally {
      setLoadingList(false)
    }
  }, [client, project.id])

  React.useEffect(() => {
    void loadStores()
  }, [loadStores])

  const loadDetail = React.useCallback(
    async (storeId: string) => {
      if (!client) return
      setLoadingDetail(true)
      setVerification(null)
      try {
        const [storeDetail, appsResp] = await Promise.all([
          client.stores.getProjectStore({ projectId: project.id, storeId }),
          client.stores.listProjectStoreApps({
            projectId: project.id,
            storeId,
          }),
        ])
        setDetail(storeDetail)
        setApps(appsResp.items)
      } catch (err) {
        setError(
          err instanceof Error ? err.message : 'Failed to load store details',
        )
      } finally {
        setLoadingDetail(false)
      }
    },
    [client, project.id],
  )

  React.useEffect(() => {
    if (selectedId) {
      void loadDetail(selectedId)
    } else {
      setDetail(null)
      setApps([])
    }
  }, [selectedId, loadDetail])

  const handleVerify = async () => {
    if (!client || !selectedId) return
    setVerifying(true)
    setError(null)
    try {
      const result = await client.stores.createProjectStoreVerification({
        projectId: project.id,
        storeId: selectedId,
      })
      setVerification(result)
    } catch (err) {
      setError(
        err instanceof Error ? err.message : 'Failed to verify store connection',
      )
    } finally {
      setVerifying(false)
    }
  }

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
          { label: t('Stores') },
        ]}
        actions={
          <ActionBar>
            {detail ? (
              <>
                <Button
                  size="small"
                  variant="filled"
                  onClick={() =>
                    void navigate({
                      to: '/p/$projectId/stores/$storeId/catalog',
                      params: { projectId: project.id, storeId: detail.id },
                    })
                  }
                >
                  <BookOpenIcon size={13} />
                  {t('Catalog Editor')}
                </Button>
                <Button
                  size="small"
                  variant="normal"
                  disabled={verifying || loadingDetail}
                  onClick={() => void handleVerify()}
                >
                  {verifying ? (
                    <Spinner size="small" />
                  ) : (
                    <CheckCircle2Icon size={13} />
                  )}
                  {verifying ? t('Verifying…') : t('Verify connection')}
                </Button>
              </>
            ) : null}
            <Button
              size="small"
              variant="normal"
              onClick={() =>
                void navigate({
                  to: '/p/$projectId/settings/configuration',
                  params: { projectId: project.id },
                })
              }
            >
              <Settings2Icon size={13} />
              {t('Edit configuration')}
            </Button>
            <Button
              size="small"
              variant="normal"
              disabled={loadingList}
              onClick={() => void loadStores()}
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
            {loadingList && stores.length === 0 ? (
              <div style={{ padding: 'var(--spacing-4)' }}>
                <Spinner size="small" />
              </div>
            ) : stores.length === 0 ? (
              <div style={{ padding: 'var(--spacing-4)' }}>
                <EmptyState title={t('No stores available.')} />
              </div>
            ) : (
              stores.map((store) => (
                <MasterListRow
                  key={store.id}
                  active={store.id === selectedId}
                  leading={<StatusDot tone={storeDotTone(store.credentialStatus)} />}
                  title={store.name}
                  subtitle={
                    store.missingFields.length > 0
                      ? store.missingFields.join(', ')
                      : `${t('Apps')}: ${store.appCount}`
                  }
                  trailing={
                    <Badge
                      size="small"
                      variant="tinted"
                      tint={storeCredentialTint(store.credentialStatus)}
                    >
                      {storeCredentialLabel(store.credentialStatus, t)}
                    </Badge>
                  }
                  onClick={() => setSelectedId(store.id)}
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

              {loadingDetail && !detail ? (
                <Spinner size="medium" />
              ) : !detail ? (
                <EmptyState title={t('No stores available.')} />
              ) : (
                <>
                  <Stack gap="var(--spacing-1)">
                    <strong style={{ fontSize: '16px' }}>{detail.name}</strong>
                    <Inline gap="var(--spacing-2)">
                      <Badge
                        size="small"
                        variant="tinted"
                        tint={storeCredentialTint(detail.credentialStatus)}
                      >
                        {storeCredentialLabel(detail.credentialStatus, t)}
                      </Badge>
                      <Tag size="small">{detail.authType}</Tag>
                      <Tag size="small">
                        {t('Apps')}: {apps.length}
                      </Tag>
                    </Inline>
                  </Stack>

                  {detail.hint ? (
                    <Callout tint="neutral">{detail.hint}</Callout>
                  ) : null}

                  {verification ? (
                    <Callout
                      tint={storeVerificationTint(verification.status)}
                      icon={<CheckCircle2Icon size={16} />}
                      title={`${t('Verification result')}: ${verification.status.toUpperCase()}`}
                    >
                      <Stack gap="var(--spacing-1)">
                        <span>{verification.message}</span>
                        <span>
                          {t('Checked at')}:{' '}
                          {formatTimestamp(verification.checkedAt)}
                        </span>
                        {verification.details.map((line, index) => (
                          <span key={index}>{line}</span>
                        ))}
                      </Stack>
                    </Callout>
                  ) : null}

                  <Stack gap="var(--spacing-3)">
                    <SectionHeader title={t('Credentials')} />
                    <Card variant="outlined" size="medium">
                      <Stack gap="var(--spacing-3)">
                        {detail.authFields.map((field, idx) => (
                          <React.Fragment key={field.key}>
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
                                  gap: 'var(--spacing-2)',
                                  minWidth: 0,
                                  flex: 1,
                                }}
                              >
                                <ShieldCheckIcon
                                  size={14}
                                  style={{
                                    flexShrink: 0,
                                    marginTop: '2px',
                                    color: 'var(--color-content-subtle)',
                                  }}
                                />
                                <Stack gap="var(--spacing-1)">
                                  <strong style={{ fontSize: '13px' }}>
                                    {field.label}
                                  </strong>
                                  <Inline gap="var(--spacing-2)">
                                    <Code>{field.key}</Code>
                                    {field.source ? (
                                      <Code>{field.source}</Code>
                                    ) : null}
                                  </Inline>
                                  {field.hint ? (
                                    <span
                                      style={{
                                        fontSize: '12px',
                                        color: 'var(--color-content-subtle)',
                                        overflowWrap: 'anywhere',
                                      }}
                                    >
                                      {field.hint}
                                    </span>
                                  ) : null}
                                </Stack>
                              </div>
                              <Badge
                                size="small"
                                variant="tinted"
                                tint={signingStatusTint(field.status)}
                                style={{ flexShrink: 0 }}
                              >
                                {signingStatusLabel(field.status, t)}
                              </Badge>
                            </div>
                          </React.Fragment>
                        ))}
                      </Stack>
                    </Card>
                  </Stack>

                  <Stack gap="var(--spacing-3)">
                    <SectionHeader
                      title={`${t('Configured Apps')} (${apps.length})`}
                    />
                    {apps.length === 0 ? (
                      <Card variant="outlined" size="large">
                        <EmptyState
                          title={t('No apps configured for this store.')}
                        />
                      </Card>
                    ) : (
                      <Card variant="outlined" size="small">
                        <Table>
                          <TableHead>
                            <TableCell head>{t('Title')}</TableCell>
                            <TableCell head>{t('Identifier')}</TableCell>
                            <TableCell head>{t('Platform')}</TableCell>
                            <TableCell head>{t('Status')}</TableCell>
                            <TableCell head align="end">
                              {t('Latest version')}
                            </TableCell>
                          </TableHead>
                          {apps.map((app) => (
                            <TableRow key={app.id}>
                              <TableCell>{app.name}</TableCell>
                              <TableCell>
                                <Code>{app.identifier}</Code>
                              </TableCell>
                              <TableCell>
                                <Tag size="small">{app.platform}</Tag>
                              </TableCell>
                              <TableCell>
                                <Badge
                                  size="small"
                                  variant="tinted"
                                  tint="neutral"
                                >
                                  {app.status}
                                </Badge>
                              </TableCell>
                              <TableCell align="end">
                                {app.latestVersion ?? '—'}
                              </TableCell>
                            </TableRow>
                          ))}
                        </Table>
                      </Card>
                    )}
                  </Stack>
                </>
              )}
            </Stack>
          </div>
        }
      />
    </>
  )
}
