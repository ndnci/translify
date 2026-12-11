import { useFeatureI18n } from '../hooks/useFeatureI18n';
import { usePanelI18n } from '@/hooks';

export function WidgetPanel() {
  const { t, tc } = useFeatureI18n("WidgetPanel");
  const placeholder = t("label.titlePlaceholder");
  const shared = tc("helperText");
  return <div>{placeholder}{shared}</div>;
}

export function SidePanel() {
  const { t, common: c } = usePanelI18n("ignored", "SidePanel");
  return <p title={c("close")}>{t("heading")}</p>;
}
