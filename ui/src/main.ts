import './lib/lang.ts';
import { mount } from 'svelte';
import App from './App.svelte';
import 'uplot/dist/uPlot.min.css';
import './app.css';
import { initTheme } from './lib/store.svelte.ts';
import { langSet } from './lib/api.ts';
import { lang } from './lib/i18n.ts';

document.documentElement.lang = lang;
void langSet(lang === 'en');
initTheme();

mount(App, { target: document.getElementById('app')! });
