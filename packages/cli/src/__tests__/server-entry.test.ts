// Sample translations, not English. cspell:ignore Bonjour Accueil fréquentes
import { mkdirSync, mkdtempSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { describe, expect, it } from 'vitest';
import {
  catalogLanguages,
  createServerI18n,
  getServerTranslations,
  loadCatalogs,
  readConfig,
} from '../server-entry.js';

function createProject(files: Record<string, string>): string {
  const cwd = mkdtempSync(join(tmpdir(), 'translify-server-'));
  for (const [path, text] of Object.entries(files)) {
    mkdirSync(dirname(join(cwd, path)), { recursive: true });
    writeFileSync(join(cwd, path), text);
  }
  return cwd;
}

function splitProject(): string {
  return createProject({
    '.translify/config.yml': [
      '# yaml-language-server: $schema=https://ndnci.github.io/translify/schema/config.json',
      'translations:',
      '  default_language: en',
      '  files: ["messages/**/*.json"]',
      'routing:',
      '  locales: [en, fr]',
      '  locale_prefix: as-needed',
      '',
    ].join('\n'),
    'messages/en/common.json': JSON.stringify({
      Home: { title: 'Hello {name}', fallback: 'English only' },
    }),
    'messages/fr/common.json': JSON.stringify({ Home: { title: 'Bonjour {name}' } }),
  });
}

describe('server runtime', () => {
  it('loads the configuration and split catalogs without repeating runtime configuration', async () => {
    const cwd = splitProject();
    const i18n = await createServerI18n({ cwd, locale: 'fr' });

    expect(i18n.locale).toBe('fr');
    expect(i18n.t('Home.title', { name: 'Ada' })).toBe('Bonjour Ada');
    expect(i18n.t('Home.fallback')).toBe('English only');
  });

  it('detects each HTTP request independently and exposes a direct translator helper', async () => {
    const cwd = splitProject();
    const frenchRequest = new Request('https://example.com/', {
      headers: { 'accept-language': 'fr-FR,fr;q=0.9' },
    });
    const englishRequest = new Request('https://example.com/');

    const [french, english, home] = await Promise.all([
      createServerI18n({ cwd, request: frenchRequest }),
      createServerI18n({ cwd, request: englishRequest }),
      getServerTranslations({ cwd, locale: 'fr', namespace: 'Home' }),
    ]);

    expect(french.t('Home.title', { name: 'Lin' })).toBe('Bonjour Lin');
    expect(english.t('Home.title', { name: 'Lin' })).toBe('Hello Lin');
    expect(home('title', { name: 'Sam' })).toBe('Bonjour Sam');
  });

  it('finds the project above the working directory and applies the defaults', async () => {
    const cwd = createProject({
      '.translify/config.yml': '# Every setting has a default.\n',
      'locales/en.json': JSON.stringify({ title: 'Home' }),
      'locales/fr.json': JSON.stringify({ title: 'Accueil' }),
      'src/app/page.tsx': '',
    });
    const { root, config } = readConfig({ cwd: join(cwd, 'src', 'app') });

    expect(root).toBe(cwd);
    expect(config.translations).toEqual({
      default_language: 'en',
      files: ['messages/**/*.json', 'locales/**/*.json', 'i18n/**/*.json'],
    });
    expect(config.routing).toMatchObject({
      locales: [],
      locale_prefix: 'as-needed',
      locale_detection: true,
      locale_cookie: { name: 'translify_locale', max_age: 31_536_000, same_site: 'lax' },
      trailing_slash: 'preserve',
    });
    expect(config.runtime).toEqual({ locale: 'auto', missing_message: 'key' });

    const t = await getServerTranslations({ cwd: join(cwd, 'src'), locale: 'fr' });
    expect(t('title')).toBe('Accueil');
  });

  it('reads a configuration file given explicitly', () => {
    const cwd = createProject({
      'config/i18n.yml': 'translations:\n  default_language: fr\n',
    });
    const { root, config } = readConfig({ cwd, configPath: 'config/i18n.yml' });

    expect(root).toBe(cwd);
    expect(config.translations.default_language).toBe('fr');
  });

  it('explains how to migrate a Translify 1 project', () => {
    const cwd = createProject({ 'translify.config.ts': 'export default {};\n' });

    expect(() => readConfig({ cwd })).toThrow(/translify migrate/);
    expect(() => readConfig({ cwd: createProject({}) })).toThrow(/translify init/);
  });

  it('rejects values of the wrong type', () => {
    const cwd = createProject({
      '.translify/config.yml': 'routing:\n  locale_prefix: sometimes\n',
    });

    expect(() => readConfig({ cwd })).toThrow(
      /routing.locale_prefix must be always, as-needed or never/,
    );
  });

  it('excludes files and keeps group files with short names in their language', async () => {
    const cwd = createProject({
      '.translify/config.yml':
        'translations:\n  files: ["messages/**/*.json", "!messages/**/draft.json"]\n',
      'messages/en/faq.json': JSON.stringify({ faq: { title: 'Questions' } }),
      'messages/en/draft.json': JSON.stringify({ draft: 'Not loaded' }),
      'messages/fr/faq.json': JSON.stringify({ faq: { title: 'Questions fréquentes' } }),
    });
    const catalogs = await loadCatalogs(readConfig({ cwd }));

    expect(Object.keys(catalogs).sort()).toEqual(['en', 'fr']);
    expect(catalogs['en']).toEqual({ faq: { title: 'Questions' } });
  });
});

describe('catalog languages', () => {
  it('reads the language from the file name or the nearest directory', () => {
    expect(
      catalogLanguages(
        [
          'messages/en.json',
          'messages/pt-BR.json',
          'locales/de/auth/login.json',
          'i18n/en/faq.json',
          'i18n/fr/faq.json',
        ],
        'en',
      ),
    ).toEqual(['en', 'pt-BR', 'de', 'en', 'fr']);
    // Without a directory of the default language, a short file name looks like a language.
    expect(catalogLanguages(['i18n/fr/faq.json'], 'en')).toEqual(['faq']);
  });
});
