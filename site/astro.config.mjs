import starlight from "@astrojs/starlight";
import { defineConfig } from "astro/config";
import links from "starlight-links-validator";

const github = "https://github.com/ranvier-rs/ranvier";

export default defineConfig({
  site: "https://ranvier.studio",
  integrations: [
    starlight({
      title: "Ranvier",
      logo: { dark: "./src/assets/logo-dark.svg", light: "./src/assets/logo-light.svg", alt: "" },
      customCss: ["./src/styles/theme.css"],
      components: {
        Hero: "./src/components/Hero.astro",
        ThemeProvider: "./src/components/ThemeProvider.astro",
        ThemeSelect: "./src/components/ThemeSelect.astro",
      },
      defaultLocale: "root",
      locales: {
        root: { label: "English", lang: "en" },
        ko: { label: "한국어", lang: "ko" },
      },
      sidebar: [
        "start",
        {
          label: "Workflows",
          translations: { ko: "워크플로" },
          items: ["guides/stopped", "guides/database", "guides/another-database", "guides/larger", "guides/streams", "guides/schedules", "guides/changing", "guides/testing"],
        },
        {
          label: "Permissions and secrets",
          translations: { ko: "권한과 시크릿" },
          items: ["guides/people", "guides/secrets"],
        },
        {
          label: "HTTP",
          items: ["guides/http", "guides/uploads", "guides/websockets", "guides/signing-in", "guides/tokens", "guides/twice", "guides/versions", "guides/running"],
        },
        {
          label: "Operations",
          translations: { ko: "운영" },
          items: ["guides/production", "guides/operators", "guides/terminal", "guides/studio", "guides/watching", "guides/audit", "guides/runbook"],
        },
        "guides/from-0-59",
        {
          label: "Specification",
          translations: { ko: "명세(영어)" },
          link: `${github}/blob/main/docs/spec/README.md`,
        },
      ],
      head: [
        { tag: "meta", attrs: { property: "og:image", content: "https://ranvier.studio/og-image.png" } },
      ],
      social: [{ icon: "github", label: "GitHub", href: github }],
      // The build fails if a link leads nowhere. A page that is not translated
      // yet is shown in English.
      plugins: [links({ errorOnFallbackPages: false, errorOnInconsistentLocale: true })],
    }),
  ],
});
