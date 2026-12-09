import * as React from 'react'
import { createFileRoute } from '@tanstack/react-router'
import {
  ActionBar,
  Badge,
  Button,
  Callout,
  Card,
  Code,
  EmptyState,
  Form,
  FormField,
  Spinner,
  TextField,
} from '@dazzlabs/dazzui'
import {
  AlertCircleIcon,
  CheckIcon,
  FilePlus2Icon,
  RefreshCwIcon,
  SaveIcon,
} from 'lucide-react'
import { ResponseError, type PackagingConfigItem } from 'studio-api-client'
import {
  MasterDetailPane,
  MasterListRow,
  StatusDot,
} from '#/components/master-detail'
import { Inline, Stack } from '#/components/page-body'
import { PageHeader } from '#/components/page-header'
import { useConnection } from '#/lib/connection'
import { useI18n } from '#/lib/i18n'
import { useCurrentProject } from '#/lib/project-context'

export const Route = createFileRoute('/p/$projectId/settings/packaging')({
  component: PackagingSettingsPage,
})

function itemKey(item: PackagingConfigItem): string {
  return `${item.platform}/${item.format}`
}

function PackagingSettingsPage() {
  const project = useCurrentProject()
  const { client } = useConnection()
  const { t } = useI18n()

  const [items, setItems] = React.useState<PackagingConfigItem[]>([])
  const [selectedKey, setSelectedKey] = React.useState<string>('')
  const [draft, setDraft] = React.useState('')
  const [loading, setLoading] = React.useState(true)
  const [saving, setSaving] = React.useState(false)
  const [savedNotice, setSavedNotice] = React.useState(false)
  const [conflict, setConflict] = React.useState(false)
  const [error, setError] = React.useState<string | null>(null)

  const loadPackaging = React.useCallback(
    async (keepKey?: string) => {
      if (!client) return
      setLoading(true)
      setError(null)
      setConflict(false)
      try {
        const resp = await client.settings.listPackagingConfigs({
          projectId: project.id,
        })
        setItems(resp.items)
        if (resp.items.length > 0) {
          const target =
            resp.items.find((i) => itemKey(i) === keepKey) ?? resp.items[0]
          setSelectedKey(itemKey(target))
          setDraft(target.content)
        } else {
          setSelectedKey('')
          setDraft('')
        }
      } catch (err) {
        setError(
          err instanceof Error
            ? err.message
            : 'Failed to load packaging configs',
        )
      } finally {
        setLoading(false)
      }
    },
    [client, project.id],
  )

  React.useEffect(() => {
    void loadPackaging()
  }, [loadPackaging])

  const selectedItem = React.useMemo(
    () => items.find((i) => itemKey(i) === selectedKey) ?? null,
    [items, selectedKey],
  )

  const handleSelectItem = (nextKey: string) => {
    setSelectedKey(nextKey)
    const found = items.find((i) => itemKey(i) === nextKey)
    setDraft(found?.content ?? '')
    setConflict(false)
    setError(null)
    setSavedNotice(false)
  }

  const isDirty = selectedItem !== null && draft !== selectedItem.content

  const handleSave = async (event?: React.FormEvent<HTMLFormElement>) => {
    event?.preventDefault()
    if (!client || !selectedItem) return
    setSaving(true)
    setError(null)
    setConflict(false)
    setSavedNotice(false)

    try {
      const updated = await client.settings.putPackagingConfig({
        projectId: project.id,
        platform: selectedItem.platform,
        format: selectedItem.format,
        updatePackagingConfigRequest: {
          content: draft,
          expectedRevision: selectedItem.revision ?? undefined,
        },
      })
      setItems((prev) =>
        prev.map((i) => (itemKey(i) === itemKey(updated) ? updated : i)),
      )
      setDraft(updated.content)
      setSavedNotice(true)
      window.setTimeout(() => setSavedNotice(false), 2000)
    } catch (err) {
      if (err instanceof ResponseError && err.response.status === 409) {
        setConflict(true)
      } else if (err instanceof ResponseError) {
        const text = await err.response.text().catch(() => err.message)
        setError(text || err.message)
      } else {
        setError(
          err instanceof Error ? err.message : 'Failed to save packaging file',
        )
      }
    } finally {
      setSaving(false)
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
          { label: t('Settings') },
          { label: t('Packaging') },
        ]}
        actions={
          <ActionBar>
            {savedNotice ? (
              <Badge size="small" variant="tinted" tint="success">
                <CheckIcon size={12} /> {t('Saved')}
              </Badge>
            ) : null}
            {selectedItem && !selectedItem._exists && draft.length === 0 ? (
              <Button
                size="small"
                variant="tinted"
                onClick={() => setDraft(selectedItem.template)}
              >
                <FilePlus2Icon size={13} />
                {t('Initialize from template')}
              </Button>
            ) : null}
            {selectedItem ? (
              <Button
                size="small"
                variant="filled"
                disabled={saving || (!isDirty && selectedItem._exists)}
                onClick={() => void handleSave()}
              >
                {saving ? <Spinner size="small" /> : <SaveIcon size={13} />}
                {saving ? t('Saving…') : t('Save')}
              </Button>
            ) : null}
            <Button
              size="small"
              variant="normal"
              disabled={loading}
              onClick={() => void loadPackaging(selectedKey)}
            >
              {loading ? <Spinner size="small" /> : <RefreshCwIcon size={13} />}
              {t('Reload')}
            </Button>
          </ActionBar>
        }
      />

      <MasterDetailPane
        defaultListSize={28}
        list={
          <div style={{ flex: 1, overflowY: 'auto' }}>
            {loading && items.length === 0 ? (
              <div style={{ padding: 'var(--spacing-4)' }}>
                <Spinner size="small" />
              </div>
            ) : items.length === 0 ? (
              <div style={{ padding: 'var(--spacing-4)' }}>
                <EmptyState
                  title={t('No packaging files available for this project.')}
                />
              </div>
            ) : (
              items.map((item) => (
                <MasterListRow
                  key={itemKey(item)}
                  active={itemKey(item) === selectedKey}
                  leading={
                    <StatusDot tone={item._exists ? 'success' : 'neutral'} />
                  }
                  title={item.label}
                  subtitle={item.relPath}
                  trailing={
                    <Badge
                      size="small"
                      variant="tinted"
                      tint={item._exists ? 'success' : 'neutral'}
                    >
                      {item._exists ? t('On disk') : t('New file')}
                    </Badge>
                  }
                  onClick={() => handleSelectItem(itemKey(item))}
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
            {selectedItem ? (
              <Stack gap="var(--spacing-4)">
                <Inline justify="space-between">
                  <Inline gap="var(--spacing-2)">
                    <strong style={{ fontSize: '15px' }}>
                      {selectedItem.label}
                    </strong>
                    <Code>{selectedItem.relPath}</Code>
                    {selectedItem.revision ? (
                      <Code>{selectedItem.revision.slice(0, 12)}</Code>
                    ) : null}
                  </Inline>
                  <Badge
                    size="small"
                    variant="tinted"
                    tint={
                      isDirty
                        ? 'warning'
                        : selectedItem._exists
                          ? 'success'
                          : 'neutral'
                    }
                  >
                    {isDirty
                      ? t('Unsaved changes')
                      : selectedItem._exists
                        ? t('On disk')
                        : t('New file')}
                  </Badge>
                </Inline>

                {conflict ? (
                  <Callout
                    tint="warning"
                    icon={<AlertCircleIcon size={16} />}
                    title={t('File changed on disk')}
                    action={
                      <Button
                        size="small"
                        variant="outlined"
                        onClick={() => void loadPackaging(selectedKey)}
                      >
                        {t('Reload')}
                      </Button>
                    }
                  >
                    {t(
                      'The file was modified externally (409 Conflict). Reload to get the latest content before saving.',
                    )}
                  </Callout>
                ) : null}

                {error ? (
                  <Callout
                    tint="danger"
                    icon={<AlertCircleIcon size={16} />}
                    title={t('Error')}
                  >
                    {error}
                  </Callout>
                ) : null}

                <Card variant="outlined" size="large">
                  <Form onSubmit={(e) => void handleSave(e)}>
                    <FormField label={selectedItem.relPath}>
                      <TextField
                        multiline
                        mono
                        rows={22}
                        value={draft}
                        onChange={(e) => setDraft(e.target.value)}
                        placeholder={selectedItem.template}
                      />
                    </FormField>
                  </Form>
                </Card>
              </Stack>
            ) : (
              <EmptyState
                title={t('No packaging files available for this project.')}
              />
            )}
          </div>
        }
      />
    </>
  )
}
