import { defineConfig } from "wxt";

export default defineConfig({
  manifestVersion: 3,
  manifest: ({ browser }) => ({
    name: "HFM Unified Filter",
    permissions: ["activeTab", "scripting", "storage"],
    host_permissions: ["http://127.0.0.1:8377/*"],

    ...(browser === "firefox" && {
      browser_specific_settings: {
        gecko: {
          id: "{db7a8a16-195f-47b8-8b87-a37346f21c1e}",
          data_collection_permissions: {
            required: ["none"],
          },
        },
      },
    }),
  }),
});
