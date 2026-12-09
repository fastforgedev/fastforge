import { defineConfig } from 'vitest/config'
import { tanstackRouter } from '@tanstack/router-plugin/vite'
import viteReact from '@vitejs/plugin-react'
import { dazzuiThemes } from './vite-plugins/dazzui-themes.ts'

export default defineConfig({
  resolve: { tsconfigPaths: true },
  plugins: [
    dazzuiThemes(),
    tanstackRouter({
      target: 'react',
      autoCodeSplitting: true,
    }),
    viteReact(),
  ],
  test: {
    environment: 'jsdom',
    globals: false,
  },
})
