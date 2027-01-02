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
  ShieldCheckIcon,
} from 'lucide-react'
import type {
  StoreAppSummary,
  StoreDetail,
  StoreVerificationResponse,
} from 'studio-api-client'
import {
  Inline,
  PageBody,
  PageTitle,
  SectionHeader,
  Stack,
} from '#/components/page-body'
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

export const Route = createFileRoute('/p/$projectId/stores/$storeId')({
  component: StoreDetailPage,
})

function StoreDetailPage() {
  const { storeId } = Route.useParams()
  const project = useCurrentProject()
  const { client } = useConnection()
  const { t } = useI18n()
  const navigate = useNavigate()

  const [store, setStore] = React.useState<StoreDetail | null>(null)
  const [apps, setApps] = React.useState<StoreAppSummary[]>([])
  const [loading, setLoading] = React.useState(true)
  const [error, setError] = React.useState<string | null>(null)
  const [verifying, setVerifying] = React.useState(false)
  const [verification, setVerification] =
    React.useState<StoreVerificationResponse | null>(null)

  const loadStore = React.useCallback(async () => {
    if (!client) return
    setLoading(true)
    setError(null)
    try {
      const [detail, appsResp] = await Promise.all([
        client.stores.getProjectStore({ projectId: project.id, storeId }),
        client.stores.listProjectStoreApps({ projectId: project.id, storeId }),
      ])
      setStore(detail)
      setApps(appsResp.items)
    } catch (err) {
      setError(
        err instanceof Error ? err.message : 'Failed to load store details',
      )
    } finally {
      setLoading(false)
    }
  }, [client, project.id, storeId])

  React.useEffect(() => {
    setVerification(null)
    void loadStore()
  }, [loadStore])

  const handleVerify = async () => {
    if (!client) return
    setVerifying(true)
    setError(null)
    try {
      const result = await client.stores.createProjectStoreVerification({
        projectId: project.id,
        storeId,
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
          {
            label: t('Stores'),
            to: '/p/$projectId/stores',
            params: { projectId: project.id },
          },
          { label: store?.name ?? storeId },
        ]}
        actions={
          <ActionBar>
            <Button
              size="small"
              variant="filled"
              onClick={() =>
                void navigate({
                  to: '/p/$projectId/stores/$storeId/catalog',
                  params: { projectId: project.id, storeId },
                })
              }
            >
              <BookOpenIcon size={14} />
              {t('Catalog Editor')}
            </Button>
            <Button
              size="small"
              variant="normal"
              disabled={verifying || loading}
              onClick={() => void handleVerify()}
            >
              {verifying ? (
                <Spinner size="small" />
              ) : (
                <CheckCircle2Icon size={14} />
              )}
              {verifying ? t('Verifying…') : t('Verify connection')}
            </Button>
            <Button
              size="small"
              variant="normal"
              disabled={loading}
              onClick={() => void loadStore()}
            >
              {loading ? (
                <Spinner size="small" />
              ) : (
                <RefreshCwIcon size={14} />
              )}
              {t('Refresh')}
            </Button>
          </ActionBar>
        }
      />

      <PageBody>
        {loading && !store ? (
          <Card variant="outlined" size="large">
            <Spinner size="medium" />
          </Card>
        ) : error && !store ? (
          <Callout
            tint="danger"
            icon={<AlertCircleIcon size={16} />}
            title={t('Error')}
          >
            {error}
          </Callout>
        ) : store ? (
          <>
            <PageTitle
              title={store.name}
              description={
                <Inline gap="var(--spacing-2)">
                  <Badge
                    size="small"
                    variant="tinted"
                    tint={storeCredentialTint(store.credentialStatus)}
                  >
                    {storeCredentialLabel(store.credentialStatus, t)}
                  </Badge>
                  <Tag size="small">{store.authType}</Tag>
                  <Tag size="small">
                    {t('Apps')}: {apps.length}
                  </Tag>
                </Inline>
              }
            />

            {error ? (
              <Callout tint="danger" icon={<AlertCircleIcon size={16} />}>
                {error}
              </Callout>
            ) : null}

            {store.hint ? (
              <Callout tint="neutral">{store.hint}</Callout>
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
                    {t('Checked at')}: {formatTimestamp(verification.checkedAt)}
                  </span>
                  {verification.details.map((line, index) => (
                    <span key={index}>{line}</span>
                  ))}
                </Stack>
              </Callout>
            ) : null}

            <Stack gap="var(--spacing-3)">
              <SectionHeader title={t('Credentials')} />
              <Card variant="raised" size="large">
                <Stack gap="var(--spacing-3)">
                  {store.authFields.map((field, idx) => (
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
                              {field.label}
                            </strong>
                            <Inline gap="var(--spacing-2)">
                              <Code>{field.key}</Code>
                              {field.source ? (
                                <span
                                  style={{
                                    fontSize: '12px',
                                    color: 'var(--color-content-subtle)',
                                  }}
                                >
                                  {t('Source')}: <Code>{field.source}</Code>
                                </span>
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
                  <EmptyState title={t('No apps configured for this store.')} />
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
                          <Badge size="small" variant="tinted" tint="neutral">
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
        ) : null}
      </PageBody>
    </>
  )
}
