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
          label: "Guides",
          translations: { ko: "안내" },
          items: [{ autogenerate: { directory: "guides" } }],
        },
        {
          label: "Rules of behavior",
          translations: { ko: "동작 규칙(영어)" },
          link: `${github}/blob/next/docs/spec/README.md`,
        },
      ],
      social: [{ icon: "github", label: "GitHub", href: github }],
      // The build fails if a link leads nowhere. A page that is not translated
      // yet is shown in English.
      plugins: [links({ errorOnFallbackPages: false, errorOnInconsistentLocale: true })],
    }),
  ],
});
