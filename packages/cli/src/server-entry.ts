import { existsSync, readFileSync } from 'node:fs';
import { readFile } from 'node:fs/promises';
import { basename, dirname, join, relative, resolve, sep } from 'node:path';
import { glob } from 'tinyglobby';
import { parse as parseYaml } from 'yaml';
import {
  createI18n,
  createI18nRouter,
  detectLocale,
  type I18n,
  type LocaleCookieConfig,
  type LocalizedPathname,
  type MessageTree,
  type MissingMessageBehavior,
  type RoutingConfig,
  type Translator,
} from '@ndnci/translify-runtime';

/** The configuration file, relative to the project. */
export const CONFIG_FILE = '.translify/config.yml';

/** The parts of `.translify/config.yml` that the application runtime uses, defaults applied. */
export interface TranslifyServerConfig {
  translations: {
    default_language: string;
    files: string[];
  };
  routing: Required<Omit<RoutingConfig, 'locale_cookie'>> & {
    locale_cookie: false | Required<LocaleCookieConfig>;
  };
  runtime: {
    locale: string;
    missing_message: MissingMessageBehavior;
    time_zone?: string;
  };
}

export interface ReadConfigOptions {
  /** Where to look for the project: this directory or the nearest one above with a
   * `.translify/config.yml`. Default: `process.cwd()`. */
  cwd?: string;
  /** The configuration file, relative to `cwd`; the project is the directory holding its
   * `.translify/` directory, or `cwd`. */
  configPath?: string;
}

export interface LoadedConfig {
  /** The project's directory: catalog patterns are relative to it. */
  root: string;
  /** The configuration file. */
  path: string;
  config: TranslifyServerConfig;
}

export interface CreateServerI18nOptions extends ReadConfigOptions {
  /** Explicit request locale. Takes priority over URL and header detection. */
  locale?: string;
  /** Standard Web Request, supported by Node, edge and serverless runtimes. */
  request?: Request;
  timeZone?: string;
  missingMessage?: MissingMessageBehavior;
  onError?: (error: Error) => void;
}

export interface GetServerTranslationsOptions extends CreateServerI18nOptions {
  namespace?: string;
}

const DEFAULT_FILES = ['messages/**/*.json', 'locales/**/*.json', 'i18n/**/*.json'];
const LEGACY_NAMES = ['ts', 'js', 'mjs', 'cjs', 'json'].map((ext) => `translify.config.${ext}`);

/**
 * Finds and reads `.translify/config.yml`, with the same defaults as the translify command.
 * Synchronous, so that a module can read it when it loads.
 */
export function readConfig(options: ReadConfigOptions = {}): LoadedConfig {
  const cwd = resolve(options.cwd ?? process.cwd());
  let root: string;
  let path: string;
  if (options.configPath) {
    path = resolve(cwd, options.configPath);
    root = basename(dirname(path)) === '.translify' ? dirname(dirname(path)) : cwd;
  } else {
    const found = findRoot(cwd);
    if (!found) throw new Error(missingConfigMessage(cwd));
    root = found;
    path = join(root, CONFIG_FILE);
  }
  const text = readFileSync(path, 'utf8');
  return { root, path, config: normalizeConfig(parseConfigText(text, path), path) };
}

/** Loads the JSON catalogs matched by `translations.files`, merged per language. */
export async function loadCatalogs(
  loaded: Pick<LoadedConfig, 'root' | 'config'>,
): Promise<Record<string, MessageTree>> {
  const { root, config } = loaded;
  const relativePaths = await findCatalogs(root, config.translations.files);
  const languages = catalogLanguages(relativePaths, config.translations.default_language);
  const catalogs: Record<string, Record<string, unknown>> = {};

  for (const [index, path] of relativePaths.entries()) {
    const file = join(root, path);
    const text = (await readFile(file, 'utf8')).replace(/^\uFEFF/, '');
    let data: unknown;
    try {
      data = JSON.parse(text);
    } catch (error) {
      throw new Error(`${file}: invalid JSON: ${(error as Error).message}`, { cause: error });
    }
    if (!isRecord(data)) throw new Error(`${file}: the root value must be an object`);
    const language = languages[index] as string;
    catalogs[language] = deepMerge(catalogs[language] ?? {}, data);
  }

  if (Object.keys(catalogs).length === 0) {
    throw new Error(`No translation files matched: ${config.translations.files.join(', ')}`);
  }
  return catalogs;
}

/**
 * Loads `.translify/config.yml` and the JSON catalogs from disk, then creates a fresh
 * request-scoped runtime. No locale state is shared between requests.
 */
export async function createServerI18n(
  options: CreateServerI18nOptions = {},
): Promise<I18n<MessageTree>> {
  const loaded = readConfig(options);
  const catalogs = await loadCatalogs(loaded);
  const { config } = loaded;
  const locale = resolveRequestLocale(config, catalogs, options);
  const timeZone = options.timeZone ?? config.runtime.time_zone;

  return createI18n({
    config: {
      translations: { default_language: config.translations.default_language },
      routing: config.routing,
      runtime: { locale: config.runtime.locale, missing_message: config.runtime.missing_message },
    },
    locale,
    messages: catalogs,
    ...(timeZone && { timeZone }),
    ...(options.missingMessage && { missingMessage: options.missingMessage }),
    ...(options.onError && { onError: options.onError }),
  });
}

/** Creates a direct server translator, optionally scoped to a namespace. */
export async function getServerTranslations(
  options: GetServerTranslationsOptions = {},
): Promise<Translator<MessageTree>> {
  const i18n = await createServerI18n(options);
  return options.namespace ? i18n.getTranslator(options.namespace) : i18n.t;
}

function resolveRequestLocale(
  config: TranslifyServerConfig,
  catalogs: Readonly<Record<string, MessageTree>>,
  options: CreateServerI18nOptions,
): string {
  if (options.locale) return options.locale;

  if (options.request && config.routing.locales.length > 0) {
    return createI18nRouter({
      translations: config.translations,
      routing: config.routing,
    }).resolve(options.request).locale;
  }

  const accepted = options.request?.headers
    .get('accept-language')
    ?.split(',')
    .map((entry) => entry.split(';')[0]?.trim())
    .filter((locale): locale is string => Boolean(locale));
  return detectLocale(Object.keys(catalogs), config.translations.default_language, accepted ?? []);
}

// ── Configuration ───────────────────────────────────────────────────────────────────────

function findRoot(start: string): string | undefined {
  for (let dir = start; ; dir = dirname(dir)) {
    if (existsSync(join(dir, CONFIG_FILE))) return dir;
    if (dirname(dir) === dir) return undefined;
  }
}

function missingConfigMessage(cwd: string): string {
  for (let dir = cwd; ; dir = dirname(dir)) {
    for (const sub of ['', 'config', '.config']) {
      for (const name of LEGACY_NAMES) {
        const legacy = join(dir, sub, name);
        if (existsSync(legacy)) {
          return `${legacy} is a Translify 1 configuration: run \`translify migrate\` in ${dir} to convert it to ${CONFIG_FILE}`;
        }
      }
    }
    if (dirname(dir) === dir) break;
  }
  return `No ${CONFIG_FILE} in ${cwd} or above: run \`translify init\` to create one`;
}

function parseConfigText(text: string, path: string): Record<string, unknown> {
  let value: unknown;
  try {
    value = parseYaml(text);
  } catch (error) {
    throw new Error(`${path}: ${(error as Error).message}`, { cause: error });
  }
  // An empty file, or one with comments only, is the default configuration.
  if (value === null || value === undefined) return {};
  if (!isRecord(value)) throw new Error(`${path}: the configuration must be a mapping`);
  return value;
}

/** Applies the defaults of `crates/translify-config/src/model.rs` to the sections it uses. */
function normalizeConfig(raw: Record<string, unknown>, path: string): TranslifyServerConfig {
  const fail = (field: string, expected: string): never => {
    throw new Error(`${path}: ${field} must be ${expected}`);
  };
  const section = (name: string): Record<string, unknown> => {
    const value = raw[name];
    if (value === undefined || value === null) return {};
    return isRecord(value) ? value : fail(name, 'a mapping');
  };
  const read = <T>(
    values: Record<string, unknown>,
    field: string,
    check: (value: unknown) => value is T,
    expected: string,
    fallback: T,
  ): T => {
    const value = values[field.split('.').pop() as string];
    if (value === undefined || value === null) return fallback;
    return check(value) ? value : fail(field, expected);
  };

  const translations = section('translations');
  const routing = section('routing');
  const runtime = section('runtime');

  const defaultLanguage = read(
    translations,
    'translations.default_language',
    isNonEmptyString,
    'a language tag',
    'en',
  );
  const files = read(
    translations,
    'translations.files',
    isStringArray,
    'a list of glob patterns',
    DEFAULT_FILES,
  );
  if (files.length === 0) fail('translations.files', 'a list of at least one pattern');

  const cookie = routing['locale_cookie'];
  let localeCookie: TranslifyServerConfig['routing']['locale_cookie'];
  if (cookie === false) {
    localeCookie = false;
  } else if (cookie === undefined || cookie === null || isRecord(cookie)) {
    const values = cookie ?? {};
    localeCookie = {
      name: read(
        values,
        'routing.locale_cookie.name',
        isNonEmptyString,
        'a name',
        'translify_locale',
      ),
      max_age: read(
        values,
        'routing.locale_cookie.max_age',
        isPositive,
        'a number of seconds',
        31_536_000,
      ),
      same_site: read(
        values,
        'routing.locale_cookie.same_site',
        isOneOf('lax', 'strict', 'none'),
        'lax, strict or none',
        'lax',
      ),
      secure: read(values, 'routing.locale_cookie.secure', isBoolean, 'true or false', false),
    };
  } else {
    return fail('routing.locale_cookie', "false or the cookie's settings");
  }

  const timeZone = read(runtime, 'runtime.time_zone', isNonEmptyString, 'an IANA time zone', '');
  return {
    translations: { default_language: defaultLanguage, files },
    routing: {
      locales: read(routing, 'routing.locales', isStringArray, 'a list of locales', []),
      locale_prefix: read(
        routing,
        'routing.locale_prefix',
        isOneOf('always', 'as-needed', 'never'),
        'always, as-needed or never',
        'as-needed',
      ),
      locale_detection: read(routing, 'routing.locale_detection', isBoolean, 'true or false', true),
      locale_cookie: localeCookie,
      pathnames: read(routing, 'routing.pathnames', isPathnames, 'a mapping of paths', {}),
      base_path: read(routing, 'routing.base_path', isString, 'a path', ''),
      trailing_slash: read(
        routing,
        'routing.trailing_slash',
        isOneOf('preserve', 'always', 'never'),
        'preserve, always or never',
        'preserve',
      ),
    },
    runtime: {
      locale: read(runtime, 'runtime.locale', isNonEmptyString, 'a locale or auto', 'auto'),
      missing_message: read(
        runtime,
        'runtime.missing_message',
        isOneOf('key', 'empty', 'throw'),
        'key, empty or throw',
        'key',
      ),
      ...(timeZone && { time_zone: timeZone }),
    },
  };
}

// ── Catalogs ────────────────────────────────────────────────────────────────────────────

/** The files matching the patterns, relative to `root` with `/`, sorted as strings, as the
 * translify command finds them: `!pattern` excludes, and names starting with a dot are
 * matched only when the pattern names them. */
async function findCatalogs(root: string, patterns: readonly string[]): Promise<string[]> {
  const strip = (pattern: string) => (pattern.startsWith('./') ? pattern.slice(2) : pattern);
  const includes = patterns.filter((pattern) => !pattern.startsWith('!')).map(strip);
  const ignore = patterns
    .filter((pattern) => pattern.startsWith('!'))
    .map((pattern) => strip(pattern.slice(1)));
  if (includes.length === 0) return [];
  const found = await glob(includes, {
    cwd: root,
    ignore,
    onlyFiles: true,
    expandDirectories: false,
  });
  const normalized = found.map((path) => relative(root, resolve(root, path)).split(sep).join('/'));
  return [...new Set(normalized)].sort();
}

/**
 * The language of each catalog path, as the translify command reads it: the file name if it
 * looks like a language tag, otherwise the nearest directory that does. A directory named
 * after the default language marks its parent as holding one directory per language, so
 * that group files with short names (`messages/en/faq.json`) are not taken for languages.
 */
export function catalogLanguages(paths: readonly string[], defaultLanguage: string): string[] {
  const languages = paths.map(languageFromPath);
  const roots = new Set<string>();
  for (const path of paths) {
    const parts = path.split('/');
    parts.slice(0, -1).forEach((part, position) => {
      if (part === defaultLanguage) roots.add(parts.slice(0, position).join('/'));
    });
  }
  const ordered = [...roots].sort().reverse();
  paths.forEach((path, index) => {
    const parts = path.split('/');
    for (const root of ordered) {
      const depth = root === '' ? 0 : root.split('/').length;
      const underRoot = root === '' || path.startsWith(`${root}/`);
      if (underRoot && depth + 1 < parts.length && isLanguageTag(parts[depth] as string)) {
        languages[index] = parts[depth] as string;
        break;
      }
    }
  });
  return languages;
}

function languageFromPath(path: string): string {
  const parts = path.split('/').filter(Boolean);
  const name = parts[parts.length - 1] ?? path;
  const stem = name.endsWith('.json') ? name.slice(0, -'.json'.length) : name;
  if (isLanguageTag(stem)) return stem;
  return parts.slice(0, -1).reverse().find(isLanguageTag) ?? stem;
}

/** Two or three lowercase letters, then subtags of 2 to 8 letters or digits after `-` or `_`. */
function isLanguageTag(value: string): boolean {
  return /^[a-z]{2,3}([-_][A-Za-z0-9]{2,8})*$/.test(value);
}

function deepMerge(
  target: Record<string, unknown>,
  source: Record<string, unknown>,
): Record<string, unknown> {
  const result = { ...target };
  for (const [key, value] of Object.entries(source)) {
    const current = result[key];
    result[key] = isRecord(value) && isRecord(current) ? deepMerge(current, value) : value;
  }
  return result;
}

// ── Checks ──────────────────────────────────────────────────────────────────────────────

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

function isString(value: unknown): value is string {
  return typeof value === 'string';
}

function isNonEmptyString(value: unknown): value is string {
  return typeof value === 'string' && value.trim() !== '';
}

function isBoolean(value: unknown): value is boolean {
  return typeof value === 'boolean';
}

function isPositive(value: unknown): value is number {
  return typeof value === 'number' && Number.isInteger(value) && value >= 1;
}

function isStringArray(value: unknown): value is string[] {
  return Array.isArray(value) && value.every(isString);
}

function isOneOf<const T extends string>(...values: T[]) {
  return (value: unknown): value is T => values.includes(value as T);
}

function isPathnames(value: unknown): value is Record<string, LocalizedPathname> {
  return (
    isRecord(value) &&
    Object.values(value).every(
      (pathname) =>
        isString(pathname) || (isRecord(pathname) && Object.values(pathname).every(isString)),
    )
  );
}

export type { I18n, MessageTree, MissingMessageBehavior, Translator };
