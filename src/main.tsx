import { StrictMode, useEffect } from 'react';
import { createRoot } from 'react-dom/client';
import App from './App';
import { DetachedPanel } from './DetachedPanel';
import './styles.css';
import './redesign.css';

const panel = new URLSearchParams(window.location.search).get('panel');
function StartupReady() {
  useEffect(() => { window.dispatchEvent(new Event('auto-poke:ready')); }, []);
  return null;
}

createRoot(document.getElementById('root')!, {
  onUncaughtError: error => {
    console.error(error);
    window.dispatchEvent(new CustomEvent('auto-poke:startup-error', { detail: String(error) }));
  },
}).render(
  <StrictMode>
    {panel === 'video' || panel === 'logs' ? <DetachedPanel tool={panel} /> : <App />}
    <StartupReady />
  </StrictMode>,
);
