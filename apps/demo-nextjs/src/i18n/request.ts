import { createNextI18n } from '@ndnci/translify/next';
import { readConfig } from '@ndnci/translify/server';

// The locales and the default language come from .translify/config.yml, read once on the
// server when this module loads.
const { config } = readConfig();

export const i18n = createNextI18n({
  config,
  loadMessages: async (locale) => (await import(`../../messages/${locale}.json`)).default,
  timeZone: 'UTC',
});
