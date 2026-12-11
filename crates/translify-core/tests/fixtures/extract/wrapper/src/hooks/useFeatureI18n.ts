import { useTranslations } from 'next-intl';

export function useFeatureI18n(featureNamespace: string) {
  const t = useTranslations(featureNamespace);
  const tc = useTranslations("Shared");
  return { t, tc };
}
