import type * as React from 'react'
import { Link } from '@tanstack/react-router'
import {
  SidebarContent,
  SidebarFooter,
  SidebarGroup,
  SidebarGroupLabel,
  SidebarHeader,
  SidebarMenu,
  SidebarMenuButton,
  SidebarMenuItem,
  SidebarMenuSub,
  SidebarMenuSubButton,
  SidebarMenuSubItem,
  SidebarRail,
  SidebarSeparator,
} from '@dazzlabs/dazzui'
import {
  ActivityIcon,
  FolderKanbanIcon,
  GitBranchIcon,
  HardDriveIcon,
  LayoutDashboardIcon,
  Settings2Icon,
  StoreIcon,
} from 'lucide-react'
import type { Project } from 'studio-api-client'
import { ProjectSwitcher } from '#/components/project-switcher'
import { StudioSidebar, useStudioSidebar } from '#/components/studio-sidebar'
import { useConnection } from '#/lib/connection'
import { useI18n } from '#/lib/i18n'

export function AppSidebar({
  project,
  projects,
  ...props
}: {
  project?: Project
  projects: Project[]
} & React.ComponentProps<typeof StudioSidebar>) {
  const { isMobile } = useStudioSidebar()
  const { t } = useI18n()

  return (
    <StudioSidebar variant="sidebar" collapsible="icon" {...props}>
      <SidebarHeader>
        <ProjectSwitcher project={project} projects={projects} />
      </SidebarHeader>

      <SidebarContent>
        {project ? (
          <SidebarGroup>
            <SidebarGroupLabel>{t('Project')}</SidebarGroupLabel>
            <SidebarMenu>
              <SidebarMenuItem>
                <SidebarMenuButton
                  tooltip={t('Overview')}
                  icon={<LayoutDashboardIcon size={16} />}
                  render={
                    <Link
                      to="/p/$projectId"
                      params={{ projectId: project.id }}
                      activeOptions={{ exact: true }}
                    />
                  }
                >
                  <span>{t('Overview')}</span>
                </SidebarMenuButton>
              </SidebarMenuItem>

              <SidebarMenuItem>
                <SidebarMenuButton
                  tooltip={t('Workflows')}
                  icon={<GitBranchIcon size={16} />}
                  render={
                    <Link
                      to="/p/$projectId/workflows"
                      params={{ projectId: project.id }}
                    />
                  }
                >
                  <span>{t('Workflows')}</span>
                </SidebarMenuButton>
              </SidebarMenuItem>

              <SidebarMenuItem>
                <SidebarMenuButton
                  tooltip={t('Runs')}
                  icon={<ActivityIcon size={16} />}
                  render={
                    <Link
                      to="/p/$projectId/runs"
                      params={{ projectId: project.id }}
                    />
                  }
                >
                  <span>{t('Runs')}</span>
                </SidebarMenuButton>
              </SidebarMenuItem>

              <SidebarMenuItem>
                <SidebarMenuButton
                  tooltip={t('Artifacts')}
                  icon={<HardDriveIcon size={16} />}
                  render={
                    <Link
                      to="/p/$projectId/artifacts"
                      params={{ projectId: project.id }}
                    />
                  }
                >
                  <span>{t('Artifacts')}</span>
                </SidebarMenuButton>
              </SidebarMenuItem>

              <SidebarMenuItem>
                <SidebarMenuButton
                  tooltip={t('Stores')}
                  icon={<StoreIcon size={16} />}
                  render={
                    <Link
                      to="/p/$projectId/stores"
                      params={{ projectId: project.id }}
                    />
                  }
                >
                  <span>{t('Stores')}</span>
                </SidebarMenuButton>
              </SidebarMenuItem>

              <SidebarMenuItem>
                <SidebarMenuButton
                  tooltip={t('Settings')}
                  icon={<Settings2Icon size={16} />}
                  render={
                    <Link
                      to="/p/$projectId/settings/configuration"
                      params={{ projectId: project.id }}
                    />
                  }
                >
                  <span>{t('Settings')}</span>
                </SidebarMenuButton>
                <SidebarMenuSub>
                  <SidebarMenuSubItem>
                    <SidebarMenuSubButton
                      render={
                        <Link
                          to="/p/$projectId/settings/configuration"
                          params={{ projectId: project.id }}
                        />
                      }
                    >
                      <span>{t('Configuration')}</span>
                    </SidebarMenuSubButton>
                  </SidebarMenuSubItem>
                  <SidebarMenuSubItem>
                    <SidebarMenuSubButton
                      render={
                        <Link
                          to="/p/$projectId/settings/packaging"
                          params={{ projectId: project.id }}
                        />
                      }
                    >
                      <span>{t('Packaging')}</span>
                    </SidebarMenuSubButton>
                  </SidebarMenuSubItem>
                  <SidebarMenuSubItem>
                    <SidebarMenuSubButton
                      render={
                        <Link
                          to="/p/$projectId/settings/signing"
                          params={{ projectId: project.id }}
                        />
                      }
                    >
                      <span>{t('Signing')}</span>
                    </SidebarMenuSubButton>
                  </SidebarMenuSubItem>
                </SidebarMenuSub>
              </SidebarMenuItem>
            </SidebarMenu>
          </SidebarGroup>
        ) : (
          <SidebarGroup>
            <SidebarGroupLabel>{t('Fastforge Studio')}</SidebarGroupLabel>
            <SidebarMenu>
              <SidebarMenuItem>
                <SidebarMenuButton
                  tooltip={t('Projects')}
                  icon={<FolderKanbanIcon size={16} />}
                  render={<Link to="/" activeOptions={{ exact: true }} />}
                >
                  <span>{t('Projects')}</span>
                </SidebarMenuButton>
              </SidebarMenuItem>
            </SidebarMenu>
          </SidebarGroup>
        )}
      </SidebarContent>

      {!isMobile && <SidebarRail />}
    </StudioSidebar>
  )
}
