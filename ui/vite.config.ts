import { defineConfig } from "vite"
import react from "@vitejs/plugin-react"

// A página é servida pelo próprio lapida.exe a partir de ui/dist.
export default defineConfig({
  plugins: [react()],
  build: { outDir: "dist", emptyOutDir: true, assetsInlineLimit: 0 },
})
