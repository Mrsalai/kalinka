import { defineConfig } from 'vite'

export default defineConfig({
  css: {
    // The launcher has no PostCSS plugins. Keep parent workspaces' settings out of its build.
    postcss: { plugins: [] },
  },
})
