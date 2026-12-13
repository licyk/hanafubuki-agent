import { zhCN } from "@fumadocs/language/zh-cn";
import { uiTranslations } from "fumadocs-ui/i18n";
import type { BaseLayoutProps } from "fumadocs-ui/layouts/shared";

import ThemeToggle from "@/components/theme-toggle";
import { i18n } from "@/lib/i18n";

export const SITE_NAME = "hanafubuki-agent";
export const REPOSITORY_URL = "https://github.com/licyk/hanafubuki-agent";

export const translations = i18n
  .translations()
  .extend(uiTranslations())
  .preset("zh-CN", zhCN())
  .add({
    "zh-CN": { displayName: "简体中文" },
    en: { displayName: "English" },
  });

export function SiteBrand() {
  return (
    <span className="site-brand">
      <img src={`${import.meta.env.BASE_URL}favicon.svg`} alt="" width="38" height="34" />
      Hanafubuki Agent
    </span>
  );
}

export function docsOptions(): BaseLayoutProps {
  return {
    slots: { themeSwitch: ThemeToggle },
    nav: {
      title: <SiteBrand />,
      url: "/",
    },
    githubUrl: REPOSITORY_URL,
  };
}
