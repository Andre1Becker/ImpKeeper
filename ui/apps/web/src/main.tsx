import { StrictMode } from 'react';
import { createRoot } from 'react-dom/client';
import '@synapbench/design-system/styles.css';
import { App } from './App';

const container = document.getElementById('root');
if (!container) {
  throw new Error('Missing root container');
}

createRoot(container).render(
  <StrictMode>
    <App />
  </StrictMode>,
);
