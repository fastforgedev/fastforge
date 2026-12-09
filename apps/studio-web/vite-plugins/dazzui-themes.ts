import { readFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import type { Plugin } from 'vite'

/** Derive the theme list from the installed DazzUI package stylesheet. */
export function dazzuiThemes(): Plugin {
  const id = 'virtual:dazzui-themes'
  return {
    name: 'dazzui-themes',
    resolveId(source) {
      if (source === id) return `\0${id}`
    },
    load(source) {
      if (source !== `\0${id}`) return
      const css = readFileSync(
        fileURLToPath(import.meta.resolve('@dazzlabs/dazzui/style.css')),
        'utf8',
      )
      const names = new Set(['studio'])
      for (const match of css.matchAll(
        /\[data-theme=['"](.+?)-(?:light|dark)['"]\]/g,
      )) {
        names.add(match[1])
      }
      return `export const themeNames = ${JSON.stringify([...names])};`
    },
  }
}
