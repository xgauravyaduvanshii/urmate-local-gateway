// i18n — en / hi / es locale switcher + Intl formatters.
// Locale persists in localStorage; document lang follows it. Page bodies are
// English-first; nav, chrome and common strings are fully translated, and
// every number/date/currency shown through these helpers is locale-aware.
import { writable, derived, get } from 'svelte/store';

export const LOCALES = [
  ['en', 'English'],
  ['hi', 'हिन्दी'],
  ['es', 'Español']
];

const dict = {
  en: {
    overview: 'Overview', providers: 'Providers', models: 'Models', combos: 'Combos',
    usage: 'Usage', clients: 'Clients', playground: 'Chat', testing: 'Testing', connections: 'Connections',
    bridges: 'Bridges', remote: 'Remote Link', sessions: 'Sessions', subagents: 'Subagents',
    logs: 'Logs', debug: 'Debug', advisor: 'Advisor', keys: 'API Keys', storage: 'Storage',
    startup: 'Startup', profiles: 'Routing Profiles', compatibility: 'Compatibility',
    tray: 'Tray', advanced: 'Advanced', settings: 'Settings',
    main: 'Main', connect: 'Connect', operate: 'Operate', system: 'System',
    everyday: 'Everyday', fineTuning: 'Fine-tuning', moreTools: 'More tools',
    home: 'Home', route: 'Route', accountsLimits: 'Accounts & limits',
    usageLogs: 'Usage & Logs', proxyDetails: 'Proxy details', allSettings: 'All settings',
    catalog: 'Catalog', protocols: 'Protocols', lab: 'Lab', workspace: 'Workspace',
    messaging: 'Messaging', delegation: 'Delegation', importers: 'Importers',
    search: 'Search models, providers, logs…', newRequest: 'New Request', refresh: 'Refresh',
    demoData: 'Demo data', gatewayOnline: 'Gateway Online', connecting: 'Connecting…',
    classic: 'Classic theme', glass: 'Glass theme', language: 'Language',
    requests: 'Requests', tokens: 'Tokens', errors: 'Errors', latency: 'Latency',
    enabled: 'Enabled', disabled: 'Disabled', save: 'Save', cancel: 'Cancel', delete: 'Delete',
    add: 'Add', edit: 'Edit', copy: 'Copy', copied: 'Copied', test: 'Test', loading: 'Loading…',
    demo: 'demo', live: 'live', all: 'All', status: 'Status', model: 'Model', provider: 'Provider',
    client: 'Client', cost: 'Est. cost', quota: 'Quota', menu: 'Menu', close: 'Close',
    skip: 'Skip to content', somethingWrong: 'Something went wrong on this page.',
    retry: 'Retry', runsLocally: 'runs 100% locally'
  },
  hi: {
    overview: 'अवलोकन', providers: 'प्रदाता', models: 'मॉडल', combos: 'कॉम्बो',
    usage: 'उपयोग', clients: 'क्लाइंट', playground: 'चैट', testing: 'टेस्टिंग', connections: 'कनेक्शन',
    bridges: 'ब्रिज', remote: 'रिमोट लिंक', sessions: 'सत्र', subagents: 'सब-एजेंट',
    logs: 'लॉग', debug: 'डीबग', advisor: 'सलाहकार', keys: 'API कुंजियाँ', storage: 'स्टोरेज',
    startup: 'स्टार्टअप', profiles: 'रूटिंग प्रोफ़ाइल', compatibility: 'संगतता',
    tray: 'ट्रे', advanced: 'उन्नत', settings: 'सेटिंग्स',
    main: 'मुख्य', connect: 'जोड़ें', operate: 'संचालन', system: 'सिस्टम',
    everyday: 'रोज़मर्रा', fineTuning: 'फ़ाइन-ट्यूनिंग', moreTools: 'और टूल',
    home: 'होम', route: 'रूट', accountsLimits: 'खाते और सीमाएँ',
    usageLogs: 'उपयोग और लॉग', proxyDetails: 'प्रॉक्सी विवरण', allSettings: 'सभी सेटिंग्स',
    catalog: 'कैटलॉग', protocols: 'प्रोटोकॉल', lab: 'लैब', workspace: 'वर्कस्पेस',
    messaging: 'संदेश', delegation: 'डेलिगेशन', importers: 'इम्पोर्टर',
    search: 'मॉडल, प्रदाता, लॉग खोजें…', newRequest: 'नया अनुरोध', refresh: 'ताज़ा करें',
    demoData: 'डेमो डेटा', gatewayOnline: 'गेटवे ऑनलाइन', connecting: 'जुड़ रहा है…',
    classic: 'क्लासिक थीम', glass: 'ग्लास थीम', language: 'भाषा',
    requests: 'अनुरोध', tokens: 'टोकन', errors: 'त्रुटियाँ', latency: 'विलंब',
    enabled: 'चालू', disabled: 'बंद', save: 'सहेजें', cancel: 'रद्द करें', delete: 'हटाएँ',
    add: 'जोड़ें', edit: 'बदलें', copy: 'कॉपी', copied: 'कॉपी हुआ', test: 'जाँचें', loading: 'लोड हो रहा है…',
    demo: 'डेमो', live: 'लाइव', all: 'सभी', status: 'स्थिति', model: 'मॉडल', provider: 'प्रदाता',
    client: 'क्लाइंट', cost: 'अनुमानित लागत', quota: 'कोटा', menu: 'मेनू', close: 'बंद करें',
    skip: 'सामग्री पर जाएँ', somethingWrong: 'इस पृष्ठ पर कुछ गलत हुआ।',
    retry: 'पुनः प्रयास', runsLocally: '100% लोकल चलता है'
  },
  es: {
    overview: 'Resumen', providers: 'Proveedores', models: 'Modelos', combos: 'Combos',
    usage: 'Uso', clients: 'Clientes', playground: 'Chat', testing: 'Pruebas', connections: 'Conexiones',
    bridges: 'Puentes', remote: 'Enlace remoto', sessions: 'Sesiones', subagents: 'Subagentes',
    logs: 'Registros', debug: 'Depuración', advisor: 'Asesor', keys: 'Claves API', storage: 'Almacenamiento',
    startup: 'Inicio', profiles: 'Perfiles de enrutamiento', compatibility: 'Compatibilidad',
    tray: 'Bandeja', advanced: 'Avanzado', settings: 'Ajustes',
    main: 'Principal', connect: 'Conectar', operate: 'Operar', system: 'Sistema',
    everyday: 'Diario', fineTuning: 'Ajuste fino', moreTools: 'Más herramientas',
    home: 'Inicio', route: 'Ruta', accountsLimits: 'Cuentas y límites',
    usageLogs: 'Uso y registros', proxyDetails: 'Detalles del proxy', allSettings: 'Todos los ajustes',
    catalog: 'Catálogo', protocols: 'Protocolos', lab: 'Laboratorio', workspace: 'Espacio de trabajo',
    messaging: 'Mensajería', delegation: 'Delegación', importers: 'Importadores',
    search: 'Buscar modelos, proveedores, registros…', newRequest: 'Nueva solicitud', refresh: 'Actualizar',
    demoData: 'Datos de demostración', gatewayOnline: 'Gateway en línea', connecting: 'Conectando…',
    classic: 'Tema clásico', glass: 'Tema cristal', language: 'Idioma',
    requests: 'Solicitudes', tokens: 'Tokens', errors: 'Errores', latency: 'Latencia',
    enabled: 'Activado', disabled: 'Desactivado', save: 'Guardar', cancel: 'Cancelar', delete: 'Eliminar',
    add: 'Añadir', edit: 'Editar', copy: 'Copiar', copied: 'Copiado', test: 'Probar', loading: 'Cargando…',
    demo: 'demo', live: 'en vivo', all: 'Todo', status: 'Estado', model: 'Modelo', provider: 'Proveedor',
    client: 'Cliente', cost: 'Costo est.', quota: 'Cuota', menu: 'Menú', close: 'Cerrar',
    skip: 'Saltar al contenido', somethingWrong: 'Algo salió mal en esta página.',
    retry: 'Reintentar', runsLocally: 'funciona 100% localmente'
  }
};

const stored = typeof localStorage !== 'undefined' ? localStorage.getItem('ulg-locale') : null;
export const locale = writable(dict[stored] ? stored : 'en');
locale.subscribe((l) => {
  if (typeof localStorage !== 'undefined') localStorage.setItem('ulg-locale', l);
  if (typeof document !== 'undefined') document.documentElement.lang = l;
});

/** Reactive translator: `const t = $derived(...)` no — use `$t('key')` in templates. */
export const t = derived(locale, ($l) => (key) => dict[$l]?.[key] ?? dict.en[key] ?? key);
export const tr = (key) => dict[get(locale)]?.[key] ?? dict.en[key] ?? key;

// ---- Intl formatters (all take the active locale unless overridden) ----
const tag = (l) => ({ en: 'en-US', hi: 'hi-IN', es: 'es-ES' }[l || get(locale)] || 'en-US');
export const fmtNum = (n, l) => (n == null || isNaN(n) ? '—' : new Intl.NumberFormat(tag(l)).format(n));
export const fmtCompact = (n, l) =>
  n == null || isNaN(n) ? '—' : new Intl.NumberFormat(tag(l), { notation: 'compact', maximumFractionDigits: 1 }).format(n);
export const fmtPct = (n, l) =>
  n == null || isNaN(n) ? '—' : new Intl.NumberFormat(tag(l), { style: 'percent', maximumFractionDigits: 1 }).format(n > 1 ? n / 100 : n);
export const fmtMoney = (n, currency = 'USD', l) =>
  n == null || isNaN(n) ? '—' : new Intl.NumberFormat(tag(l), { style: 'currency', currency, maximumFractionDigits: n < 1 ? 4 : 2 }).format(n);
export const fmtDate = (ts, l) =>
  !ts ? '—' : new Intl.DateTimeFormat(tag(l), { dateStyle: 'medium', timeStyle: 'short' }).format(new Date(ts));
export const fmtTime = (ts, l) =>
  !ts ? '—' : new Intl.DateTimeFormat(tag(l), { hour: '2-digit', minute: '2-digit', second: '2-digit' }).format(new Date(ts));
export const fmtRelative = (ts, l) => {
  if (!ts) return '';
  const s = (new Date(ts).getTime() - Date.now()) / 1000;
  const rtf = new Intl.RelativeTimeFormat(tag(l), { numeric: 'auto' });
  if (Math.abs(s) < 60) return rtf.format(Math.round(s), 'second');
  if (Math.abs(s) < 3600) return rtf.format(Math.round(s / 60), 'minute');
  if (Math.abs(s) < 86400) return rtf.format(Math.round(s / 3600), 'hour');
  return rtf.format(Math.round(s / 86400), 'day');
};
export const fmtBytes = (n, l) => {
  if (n == null || isNaN(n)) return '—';
  const units = ['byte', 'kilobyte', 'megabyte', 'gigabyte', 'terabyte'];
  let v = n, i = 0;
  while (Math.abs(v) >= 1024 && i < units.length - 1) { v /= 1024; i++; }
  return new Intl.NumberFormat(tag(l), { style: 'unit', unit: units[i], unitDisplay: 'short', maximumFractionDigits: v >= 100 ? 0 : 1 }).format(v);
};
export const fmtDuration = (ms, l) => {
  if (ms == null || isNaN(ms)) return '—';
  if (ms < 1000) return `${fmtNum(Math.round(ms), l)}ms`;
  const s = ms / 1000;
  if (s < 60) return `${s.toFixed(1)}s`;
  return `${Math.floor(s / 60)}m ${Math.round(s % 60)}s`;
};
