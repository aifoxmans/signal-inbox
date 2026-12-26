import React from 'react';
import { createRoot } from 'react-dom/client';
import App from './App';
import Guest from './chat/Guest';
import './styles.css';

createRoot(document.getElementById('root')!).render(
  <React.StrictMode>{location.pathname.startsWith('/chat/')?<Guest/>:<App/>}</React.StrictMode>,
);
