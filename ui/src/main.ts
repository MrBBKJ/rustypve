import './lib/lang.ts';
import { mount } from 'svelte';
import App from './App.svelte';
import 'uplot/dist/uPlot.min.css';
import './app.css';
import { initTheme } from './lib/store.svelte.ts';

initTheme();

mount(App, { target: document.getElementById('app')! });
