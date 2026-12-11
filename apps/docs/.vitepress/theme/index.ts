import DefaultTheme from 'vitepress/theme';
import BrowserTranslator from './components/BrowserTranslator.vue';
import type { Theme } from 'vitepress';
import { h } from 'vue';
import HeroActions from './components/HeroActions.vue';
import './style.css';

export default {
  extends: DefaultTheme,
  Layout: () => h(DefaultTheme.Layout, null, { 'home-hero-actions-after': () => h(HeroActions) }),
  enhanceApp({ app }) {
    app.component('BrowserTranslator', BrowserTranslator);
  },
} satisfies Theme;
