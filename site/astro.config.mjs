import starlight from "@astrojs/starlight";
import { defineConfig } from "astro/config";
import links from "starlight-links-validator";

const github = "https://github.com/ranvier-rs/ranvier";

export default defineConfig({
  site: "https://ranvier.studio",
  integrations: [
    starlight({
      title: "Ranvier",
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
          label: "People and secrets",
          translations: { ko: "사람과 비밀" },
          items: ["guides/people", "guides/secrets"],
        },
        {
          label: "HTTP",
          items: ["guides/http", "guides/uploads", "guides/websockets", "guides/signing-in", "guides/tokens", "guides/twice", "guides/versions", "guides/running"],
        },
        {
          label: "Operating",
          translations: { ko: "운영" },
          items: ["guides/production", "guides/operators", "guides/terminal", "guides/studio", "guides/watching", "guides/audit", "guides/runbook"],
        },
        "guides/from-0-59",
        {
          label: "Rules of behavior",
          translations: { ko: "동작 규칙(영어)" },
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
