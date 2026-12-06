import { defineConfig } from "vitest/config";

export default defineConfig({
  test: {
    environment: "node",
    include: ["src/**/*.test.ts"],
    // Mocks @tauri-apps/api/core for every test file (see the file).
    setupFiles: ["src/test/setup.ts"],
    restoreMocks: true,
  },
});
