import * as React from 'react'
import { createFileRoute, useNavigate } from '@tanstack/react-router'
import {
  ActionBar,
  Badge,
  Button,
  Callout,
  Card,
  Code,
  Dialog,
  DialogBody,
  DialogClose,
  DialogFooter,
  DialogHeader,
  Divider,
  EmptyState,
  Form,
  FormField,
  IconButton,
  SidebarInset,
  Spinner,
  Tag,
  TextField,
} from '@dazzlabs/dazzui'
import {
  AlertCircleIcon,
  FolderIcon,
  PlusIcon,
  RefreshCwIcon,
  Trash2Icon,
} from 'lucide-react'
import type { Project } from 'studio-api-client'
import { AppSidebar } from '#/components/app-sidebar'
import {
  CardGrid,
  Inline,
  PageBody,
  PageTitle,
  Stack,
  TruncatedText,
} from '#/components/page-body'
import { PageHeader } from '#/components/page-header'
import { StatusBar } from '#/components/status-bar'
import { StudioSidebarProvider } from '#/components/studio-sidebar'
import { useConnection } from '#/lib/connection'
import { formatTimestamp, runStatusLabel, runStatusTint } from '#/lib/format'
import { useI18n } from '#/lib/i18n'

export const Route = createFileRoute('/')({
  component: ProjectsHomePage,
})

function ProjectsHomePage() {
  const { client, projects, refreshProjects } = useConnection()
  const { t } = useI18n()
  const navigate = useNavigate()

  const [addDialogOpen, setAddDialogOpen] = React.useState(false)
  const [pathInput, setPathInput] = React.useState('')
  const [nameInput, setNameInput] = React.useState('')
  const [submitting, setSubmitting] = React.useState(false)
  const [refreshing, setRefreshing] = React.useState(false)
  const [formError, setFormError] = React.useState<string | null>(null)
  const [projectToDelete, setProjectToDelete] = React.useState<Project | null>(
    null,
  )
  const [deleting, setDeleting] = React.useState(false)

  const handleRefresh = async () => {
    setRefreshing(true)
    try {
      await refreshProjects()
    } finally {
      setRefreshing(false)
    }
  }

  const handleCreate = async (event: React.FormEvent<HTMLFormElement>) => {
    event.preventDefault()
    if (!client || !pathInput.trim()) return
    setSubmitting(true)
    setFormError(null)
    try {
      const created = await client.projects.createProject({
        createProjectRequest: {
          path: pathInput.trim(),
          name: nameInput.trim() || undefined,
        },
      })
      setPathInput('')
      setNameInput('')
      setAddDialogOpen(false)
      await refreshProjects()
      void navigate({
        to: '/p/$projectId',
        params: { projectId: created.id },
      })
    } catch (err) {
      setFormError(
        err instanceof Error ? err.message : 'Failed to register project',
      )
    } finally {
      setSubmitting(false)
    }
  }

  const handleDelete = async () => {
    if (!client || !projectToDelete) return
    setDeleting(true)
    try {
      await client.projects.deleteProject({ projectId: projectToDelete.id })
      setProjectToDelete(null)
      await refreshProjects()
    } finally {
      setDeleting(false)
    }
  }

  return (
    <StudioSidebarProvider>
      <AppSidebar projects={projects} />
      <SidebarInset style={{ minHeight: 0, overflow: 'hidden' }}>
        <PageHeader
          crumbs={[{ label: t('Projects') }]}
          actions={
            <ActionBar>
              <Button
                size="small"
                variant="normal"
                disabled={refreshing}
                onClick={() => void handleRefresh()}
              >
                {refreshing ? (
                  <Spinner size="small" />
                ) : (
                  <RefreshCwIcon size={14} />
                )}
                {t('Refresh')}
              </Button>
              <Button
                size="small"
                variant="filled"
                onClick={() => {
                  setFormError(null)
                  setAddDialogOpen(true)
                }}
              >
                <PlusIcon size={14} />
                {t('Add project')}
              </Button>
            </ActionBar>
          }
        />

        <PageBody>
          {projects.length === 0 ? (
            <Card variant="outlined" size="large">
              <EmptyState
                title={t('No projects registered yet')}
                action={
                  <Button
                    size="small"
                    variant="filled"
                    onClick={() => {
                      setFormError(null)
                      setAddDialogOpen(true)
                    }}
                  >
                    <PlusIcon size={14} />
                    {t('Add local project')}
                  </Button>
                }
              />
            </Card>
          ) : (
            <CardGrid minColumnWidth="340px">
              {projects.map((project) => (
                <Card key={project.id} variant="raised" size="large">
                  <Stack gap="var(--spacing-3)">
                    <Inline justify="space-between" wrap={false}>
                      <Inline gap="var(--spacing-2)" wrap={false}>
                        <FolderIcon size={16} style={{ flexShrink: 0 }} />
                        <strong
                          style={{
                            fontSize: '15px',
                            overflow: 'hidden',
                            textOverflow: 'ellipsis',
                            whiteSpace: 'nowrap',
                          }}
                        >
                          {project.name}
                        </strong>
                      </Inline>
                      {!project._exists ? (
                        <Badge size="small" variant="tinted" tint="danger">
                          {t('Path not found on disk')}
                        </Badge>
                      ) : (
                        <Badge
                          size="small"
                          variant="tinted"
                          tint={project.hasConfig ? 'success' : 'neutral'}
                        >
                          {project.hasConfig ? t('Has config') : t('No config')}
                        </Badge>
                      )}
                    </Inline>

                    <TruncatedText title={project.path} muted mono>
                      {project.path}
                    </TruncatedText>

                    <Inline gap="var(--spacing-1-5, 6px)">
                      {project.framework ? (
                        <Tag size="small">{project.framework}</Tag>
                      ) : null}
                      {project.platforms.map((platform) => (
                        <Tag key={platform} size="small">
                          {platform}
                        </Tag>
                      ))}
                      {project.lastRun ? (
                        <Badge
                          size="small"
                          variant="tinted"
                          tint={runStatusTint(project.lastRun.status)}
                        >
                          {runStatusLabel(project.lastRun.status, t)}
                        </Badge>
                      ) : null}
                    </Inline>

                    <Divider />

                    <ActionBar align="between">
                      <span
                        style={{
                          fontSize: '12px',
                          color: 'var(--color-content-subtle)',
                        }}
                      >
                        {project.lastRun
                          ? `${t('Last run')}: ${formatTimestamp(project.lastRun.startedAt ?? project.lastRun.createdAt)}`
                          : t('Never run')}
                      </span>
                      <ActionBar>
                        <IconButton
                          size="small"
                          tint="danger"
                          label={t('Delete')}
                          onClick={() => setProjectToDelete(project)}
                        >
                          <Trash2Icon size={14} />
                        </IconButton>
                        <Button
                          size="small"
                          variant="tinted"
                          onClick={() =>
                            void navigate({
                              to: '/p/$projectId',
                              params: { projectId: project.id },
                            })
                          }
                        >
                          {t('Open')}
                        </Button>
                      </ActionBar>
                    </ActionBar>
                  </Stack>
                </Card>
              ))}
            </CardGrid>
          )}
        </PageBody>
        <StatusBar />
      </SidebarInset>

      <Dialog
        open={addDialogOpen}
        onOpenChange={setAddDialogOpen}
        width="30rem"
      >
        <DialogHeader
          title={t('Add local project')}
          subtitle={t('Absolute path to the local project directory.')}
        />
        <Form onSubmit={(e) => void handleCreate(e)}>
          <DialogBody>
            <Stack gap="var(--spacing-4)">
              {formError ? (
                <Callout tint="danger" icon={<AlertCircleIcon size={16} />}>
                  {formError}
                </Callout>
              ) : null}

              <FormField
                label={t('Project directory path')}
                hint={t('Absolute path to the local project directory.')}
              >
                <TextField
                  mono
                  value={pathInput}
                  onValueChange={setPathInput}
                  placeholder="/Users/you/Projects/my-app"
                  required
                />
              </FormField>

              <FormField
                label={t('Project name (optional)')}
                hint={t('Defaults to the directory name.')}
              >
                <TextField
                  value={nameInput}
                  onValueChange={setNameInput}
                  placeholder="my-app"
                />
              </FormField>
            </Stack>
          </DialogBody>
          <DialogFooter>
            <ActionBar align="end">
              <DialogClose render={<Button size="small" variant="normal" />}>
                {t('Cancel')}
              </DialogClose>
              <Button
                type="submit"
                variant="filled"
                size="small"
                disabled={submitting || !pathInput.trim()}
              >
                {submitting ? <Spinner size="small" /> : <PlusIcon size={14} />}
                {submitting ? t('Registering…') : t('Register project')}
              </Button>
            </ActionBar>
          </DialogFooter>
        </Form>
      </Dialog>

      <Dialog
        open={projectToDelete !== null}
        onOpenChange={(open) => {
          if (!open) setProjectToDelete(null)
        }}
        tone="danger"
        width="26rem"
      >
        <DialogHeader
          title={t('Remove project registration?')}
          subtitle={t(
            'This removes the project from Studio only. Files on disk are not modified.',
          )}
        />
        <DialogBody>
          {projectToDelete ? (
            <Stack gap="var(--spacing-1)">
              <strong>{projectToDelete.name}</strong>
              <Code>{projectToDelete.path}</Code>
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
              {t('Remove registration')}
            </Button>
          </ActionBar>
        </DialogFooter>
      </Dialog>
    </StudioSidebarProvider>
  )
}
