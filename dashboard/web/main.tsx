import '@fontsource-variable/anek-latin/wdth.css';
import './styles/base.css';
import './styles/kit.css';
import './styles/charts.css';
import './styles/views.css';
import './styles/motion.css';
import { QueryClientProvider } from '@tanstack/react-query';
import { StrictMode } from 'react';
import { createRoot } from 'react-dom/client';
import { App } from './app.tsx';
import { client } from './lib/data.ts';
import { Whole } from './ui/broken.tsx';

createRoot(document.getElementById('root')!).render(<StrictMode><Whole><QueryClientProvider client={client}><App /></QueryClientProvider></Whole></StrictMode>);
