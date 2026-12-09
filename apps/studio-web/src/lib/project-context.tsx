import * as React from 'react'
import type { Project } from 'studio-api-client'

const ProjectContext = React.createContext<Project | null>(null)

export function ProjectProvider({
  project,
  children,
}: {
  project: Project
  children: React.ReactNode
}) {
  return (
    <ProjectContext.Provider value={project}>
      {children}
    </ProjectContext.Provider>
  )
}

export function useCurrentProject(): Project {
  const project = React.useContext(ProjectContext)
  if (!project) {
    throw new Error('useCurrentProject must be used inside /p/$projectId')
  }
  return project
}
