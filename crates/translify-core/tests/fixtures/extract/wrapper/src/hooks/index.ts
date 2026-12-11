import { useTranslations } from 'next-intl';

export const usePanelI18n = (prefix: string, panel: string) => ({
  t: useTranslations({ namespace: panel }),
  common: useTranslations("Common"),
});
