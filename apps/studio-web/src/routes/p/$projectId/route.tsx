import * as React from 'react'
import { Outlet, createFileRoute } from '@tanstack/react-router'
import {
  Callout,
  Preferences,
  SidebarInset,
  Spinner,
} from '@dazzlabs/dazzui'
import { AlertCircleIcon } from 'lucide-react'
import type { Project } from 'studio-api-client'
import { AppSidebar } from '#/components/app-sidebar'
import { PageBody } from '#/components/page-body'
import { PageHeader } from '#/components/page-header'
import { StatusBar } from '#/components/status-bar'
import { StudioSidebarProvider } from '#/components/studio-sidebar'
import { useConnection } from '#/lib/connection'
import { useI18n } from '#/lib/i18n'
import { ProjectProvider } from '#/lib/project-context'

export const Route = createFileRoute('/p/$projectId')({
  component: ProjectShellLayout,
})

function ProjectShellLayout() {
  const { projectId } = Route.useParams()
  const { client, projects } = useConnection()
  const { t } = useI18n()

  const cached = projects.find((item) => item.id === projectId) ?? null
  const [project, setProject] = React.useState<Project | null>(cached)
  const [loading, setLoading] = React.useState(!cached)
  const [error, setError] = React.useState<string | null>(null)

  React.useEffect(() => {
    if (!client) return
    let active = true
    setLoading(!cached)
    setError(null)

    void client.projects
      .getProject({ projectId })
      .then((loaded) => {
        if (!active) return
        setProject(loaded)
        setLoading(false)
        return client.projects
          .updateProject({
            projectId,
            updateProjectRequest: { touchOpened: true },
          })
          .catch(() => undefined)
      })
      .catch((err) => {
        if (!active) return
        setError(err instanceof Error ? err.message : 'Failed to load project')
        setLoading(false)
      })

    return () => {
      active = false
    }
  }, [client, projectId])

  return (
    <StudioSidebarProvider>
      <AppSidebar project={project ?? undefined} projects={projects} />
      <SidebarInset style={{ minHeight: 0, overflow: 'hidden' }}>
        <div
          style={{
            flex: 1,
            minHeight: 0,
            display: 'flex',
            flexDirection: 'column',
            overflow: 'hidden',
          }}
        >
          {loading && !project ? (
            <>
              <PageHeader
                crumbs={[
                  { label: t('Projects'), to: '/' },
                  { label: t('Loading…') },
                ]}
              />
              <div style={{ flex: 1, overflowY: 'auto' }}>
                <PageBody>
                  <Spinner size="medium" />
                </PageBody>
              </div>
            </>
          ) : error || !project ? (
            <>
              <PageHeader
                crumbs={[
                  { label: t('Projects'), to: '/' },
                  { label: t('Error') },
                ]}
              />
              <div style={{ flex: 1, overflowY: 'auto' }}>
                <PageBody>
                  <Callout
                    tint="danger"
                    icon={<AlertCircleIcon size={16} />}
                    title={t('Error')}
                  >
                    {error ?? 'Project not found'}
                  </Callout>
                </PageBody>
              </div>
            </>
          ) : (
            <ProjectProvider project={project}>
              <Outlet />
            </ProjectProvider>
          )}
        </div>
        <StatusBar projectPath={project?.path} />
      </SidebarInset>
    </StudioSidebarProvider>
  )
}
