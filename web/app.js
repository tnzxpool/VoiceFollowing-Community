/* SPDX-FileCopyrightText: 2026 Voice Following Project contributors */
/* SPDX-License-Identifier: GPL-3.0-only */
const SETLIST = [
  {
    id: 'demo',
    title: 'Demo voice-following',
    subtitle: 'Test locale',
    text: `[Am]Questa è la riga precedente e [F]prepara il cantante
[C]Ora la voce guida il testo senza usare la [G]rete
La riga successiva resta visibile prima del cambio
Se il segnale scompare il sistema si ferma
Un comando manuale permette di riprendere subito
Telefono e tablet condividono lo stesso motore`
  },
  {
    id: 'palco',
    title: 'Prova palco',
    subtitle: 'Secondo brano',
    text: `[Dm]Sale una luce e il palco prende forma
[Bb]Ogni parola arriva prima della voce
[F]Il tempo resta chiaro anche da lontano
[C]Poi la scaletta prepara il nuovo ingresso`
  },
  {
    id: 'chiusura',
    title: 'Chiusura set',
    subtitle: 'Finale',
    text: `[Em]Resta un ultimo passo da cantare
[C]La sala segue il ritmo della frase
[G]Quando la riga chiude senza attese
[D]Il set si ferma pronto per gli applausi`
  }
];

const state = {
  snapshot: null,
  health: null,
  busy: false,
  polling: false,
  activeSongIndex: 0,
  nextTransitionTimer: null,
  preparingNext: false,
  editorSongId: null,
  setlistRenderKey: ''
};

const ACTIVE_POLL_MS = 75;
const IDLE_POLL_MS = 400;
const HIDDEN_POLL_MS = 1200;
const NEXT_LINE_PREVIEW_WORDS = 2;
const NEXT_SONG_PREPARE_DELAY_MS = 650;
const VF_LIBRARY_KEY = 'vf-song-library-v1';
const VF_DELAY_KEY = 'vf-last-word-delay-ms-v1';
const MAX_IMPORT_BYTES = 32767;
const MAX_SOURCE_FILE_BYTES = 262144;
const IMPORT_EXTENSIONS = new Set(['cho', 'chordpro', 'crd', 'pro', 'txt']);
const DEFAULT_IMPORT_TEXT = `[Am]Prima riga del nuovo brano
[F]Seconda riga pronta da seguire
[C]Ultima riga per chiudere la prova`;
let pollTimer = null;
let toastTimer = null;
const $ = (selector) => document.querySelector(selector);
const $$ = (selector) => [...document.querySelectorAll(selector)];
const isDirectFile = window.location.protocol === 'file:';

function showDirectFileNotice() {
  document.body.classList.add('file-mode');
  $('#file-mode-notice').hidden = false;
  $('.app-shell').setAttribute('aria-hidden', 'true');
  $$('button, textarea, input').forEach((control) => { control.disabled = true; });
}

async function request(path, options = {}) {
  const response = await fetch(path, options);
  if (!response.ok) throw new Error(`${response.status} ${await response.text()}`);
  return response.json();
}

function escapeHtml(value) {
  return String(value).replace(/[&<>'"]/g, (char) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', "'": '&#39;', '"': '&quot;' }[char]));
}

function comparisonLabel(level) {
  return ({ draft: 'bozza locale', sources: 'fonti registrate', compared: 'confronto parziale', reviewed: 'revisionato' })[level] || 'bozza locale';
}

function vfPrefix(level) {
  return ({ draft: 'VF-DRAFT', sources: 'VF-SOURCES', compared: 'VF-CMP', reviewed: 'VF-REVIEWED' })[level] || 'VF-DRAFT';
}

function parseSourceUrls(value) {
  const unique = [];
  for (const row of String(value || '').split(/\r?\n/).map((x) => x.trim()).filter(Boolean)) {
    let parsed;
    try { parsed = new URL(row); } catch (_) { throw new Error(`URL fonte non valido: ${row.slice(0, 80)}`); }
    if (!['http:', 'https:'].includes(parsed.protocol)) throw new Error('Le fonti devono usare http o https.');
    const normalized = parsed.href;
    if (!unique.includes(normalized)) unique.push(normalized);
  }
  if (unique.length > 12) throw new Error('Massimo 12 fonti per una versione locale.');
  return unique;
}

function normalizeChordProForTracking(value) {
  const metadata = {};
  const lines = [];
  const aliases = { t: 'title', st: 'subtitle', a: 'artist', c: 'comment', metronome: 'tempo' };
  const metadataKeys = new Set(['title', 'subtitle', 'artist', 'composer', 'key', 'tempo', 'time', 'capo', 'style', 'sorttitle']);
  for (const raw of String(value || '').replace(/\r\n?/g, '\n').split('\n')) {
    const trimmed = raw.trim();
    if (!trimmed || trimmed.startsWith('#')) continue;
    const directive = trimmed.match(/^\{([^:}\]]+)(?::\s*(.*))?[}\]]$/);
    if (directive) {
      const normalizedKey = directive[1].toLowerCase().trim().replace(/[\s-]+/g, '_');
      const key = aliases[normalizedKey] || normalizedKey;
      const directiveValue = (directive[2] || '').trim();
      if (metadataKeys.has(key) && directiveValue && !metadata[key]) metadata[key] = directiveValue;
      continue;
    }
    lines.push(raw);
  }
  return { text: lines.join('\n').trim(), metadata };
}

function catalogKey(title) {
  return String(title || '').normalize('NFD').replace(/[\u0300-\u036f]/g, '').trim().replace(/\s+/g, ' ').toLocaleLowerCase('it-IT');
}

function localCatalogSongs() {
  const songs = SETLIST.filter((song) => song.local).sort((left, right) => {
    const titleOrder = left.title.localeCompare(right.title, 'it', { sensitivity: 'base', numeric: true });
    if (titleOrder) return titleOrder;
    const versionOrder = String(left.versionLabel || '').localeCompare(String(right.versionLabel || ''), 'it', { sensitivity: 'base', numeric: true });
    return versionOrder || left.id.localeCompare(right.id);
  });
  const seen = new Map();
  for (const song of songs) {
    const key = catalogKey(song.title);
    const number = (seen.get(key) || 0) + 1;
    seen.set(key, number);
    song.catalogTitle = number === 1 ? song.title : `${song.title} (${number})`;
  }
  return songs;
}

function displayTitle(song) {
  return song?.catalogTitle || song?.title || 'Brano senza titolo';
}

function contentKey(song) {
  return String(song?.sourceText || song?.text || '').replace(/\r\n?/g, '\n').trim();
}

async function makeVfId(song) {
  const canonical = JSON.stringify({ title: song.title.trim(), artist: song.artist.trim(), composer: song.composer.trim(), versionLabel: song.versionLabel.trim(), key: song.key.trim(), style: song.style.trim(), sourceText: song.sourceText.replace(/\r\n/g, '\n').trim(), sources: [...song.sources].sort(), coverage: song.coverage.trim(), comparison: song.comparison });
  const digest = await crypto.subtle.digest('SHA-256', new TextEncoder().encode(canonical));
  const shortHash = [...new Uint8Array(digest)].slice(0, 8).map((byte) => byte.toString(16).padStart(2, '0')).join('').toUpperCase();
  return `${vfPrefix(song.comparison)}-${shortHash}`;
}

function loadLocalSongs() {
  let saved = [];
  try { saved = JSON.parse(localStorage.getItem(VF_LIBRARY_KEY) || '[]'); } catch (_) { saved = []; }
  if (!Array.isArray(saved)) return;
  for (const song of saved) {
    if (!song || typeof song.id !== 'string' || !/^VF-[A-Z0-9-]{8,80}$/.test(song.id) || typeof song.title !== 'string' || typeof song.text !== 'string') continue;
    if (!SETLIST.some((item) => item.id === song.id)) SETLIST.push({ ...song, local: true });
  }
}

function persistLocalSongs() {
  const localSongs = SETLIST.filter((song) => song.local).map(({ id, title, artist, composer, versionLabel, key, style, subtitle, text, sourceText, chordProMetadata, sources, coverage, comparison, updatedAt }) => ({ id, title, artist, composer, versionLabel, key, style, subtitle, text, sourceText, chordProMetadata, sources, coverage, comparison, updatedAt, local: true }));
  localStorage.setItem(VF_LIBRARY_KEY, JSON.stringify(localSongs));
}

function renderLocalLibrary() {
  const target = $('#local-library');
  if (!target) return;
  const songs = localCatalogSongs();
  if (!songs.length) {
    target.innerHTML = '<p class="library-empty">Nessun brano VF salvato su questo dispositivo.</p>';
    return;
  }
  target.innerHTML = songs.map((song) => `<article class="library-song"><h3>${escapeHtml(displayTitle(song))}</h3><code>${escapeHtml(song.id)}</code><p>${escapeHtml(song.composer || song.artist || 'Autore non indicato')} · ${escapeHtml(song.versionLabel || 'versione non indicata')} · ${escapeHtml(song.key || 'tonalità —')} · ${escapeHtml(song.style || 'stile —')}</p><p>${escapeHtml(comparisonLabel(song.comparison))} · ${(song.sources || []).length} fonti</p><p>${escapeHtml(song.coverage || 'Nessuna nota di copertura.')}</p><div class="library-song-actions"><button type="button" data-library-prepare="${escapeHtml(song.id)}">Prepara</button><button type="button" data-library-edit="${escapeHtml(song.id)}">Modifica</button><button type="button" data-library-remove="${escapeHtml(song.id)}">Rimuovi dal dispositivo</button></div></article>`).join('');
}

function fileExtension(name) {
  const match = String(name || '').toLowerCase().match(/\.([^.]+)$/);
  return match ? match[1] : '';
}

function importableFile(file) {
  return file && IMPORT_EXTENSIONS.has(fileExtension(file.name)) && !/(^|[\\/])(__macosx|\.[^\\/]+)/i.test(file.webkitRelativePath || file.name);
}

async function decodeSongFile(file) {
  if (file.size > MAX_SOURCE_FILE_BYTES) throw new Error('file oltre 256 KiB');
  const bytes = new Uint8Array(await file.arrayBuffer());
  if (bytes[0] === 0xff && bytes[1] === 0xfe) return { text: new TextDecoder('utf-16le').decode(bytes), encoding: 'UTF-16LE' };
  if (bytes[0] === 0xfe && bytes[1] === 0xff) return { text: new TextDecoder('utf-16be').decode(bytes), encoding: 'UTF-16BE' };
  try {
    return { text: new TextDecoder('utf-8', { fatal: true }).decode(bytes), encoding: 'UTF-8' };
  } catch (_) {
    return { text: new TextDecoder('windows-1252').decode(bytes), encoding: 'Windows-1252' };
  }
}

function validateTrackingText(text) {
  const encoded = new TextEncoder().encode(text);
  if (!encoded.length) throw new Error('nessuna riga cantabile');
  if (encoded.length > MAX_IMPORT_BYTES) throw new Error('testo cantabile oltre 32 KiB');
  const lines = text.split('\n').filter((line) => line.trim());
  if (lines.length > 256) throw new Error('oltre 256 righe cantabili');
  let words = 0;
  for (const line of lines) {
    if (new TextEncoder().encode(line).length > 512) throw new Error('una riga supera 512 byte');
    words += parseChordLine(line).length;
  }
  if (!words) throw new Error('nessuna parola cantabile');
  if (words > 4096) throw new Error('oltre 4096 parole');
}

function filenameTitle(name) {
  return String(name || 'Brano importato').replace(/\.[^.]+$/, '').replace(/[_]+/g, ' ').trim().slice(0, 80) || 'Brano importato';
}

async function songFromFile(file) {
  const decoded = await decodeSongFile(file);
  if (decoded.text.includes('\0')) throw new Error('contenuto binario non supportato');
  const normalized = normalizeChordProForTracking(decoded.text);
  validateTrackingText(normalized.text);
  const relativePath = String(file.webkitRelativePath || file.name).slice(0, 180);
  const title = String(normalized.metadata.title || filenameTitle(file.name)).trim().slice(0, 80);
  const artist = String(normalized.metadata.artist || 'Non indicato').trim().slice(0, 120);
  const composer = String(normalized.metadata.composer || normalized.metadata.artist || 'Non indicato').trim().slice(0, 120);
  const draft = {
    title,
    artist,
    composer,
    versionLabel: relativePath.slice(0, 120),
    key: String(normalized.metadata.key || '').slice(0, 20),
    style: String(normalized.metadata.style || '').slice(0, 80),
    text: normalized.text,
    sourceText: decoded.text.replace(/^\ufeff/, '').trim(),
    chordProMetadata: normalized.metadata,
    sources: [],
    coverage: `Import locale · ${relativePath} · ${decoded.encoding}`,
    comparison: 'draft'
  };
  const id = await makeVfId(draft);
  return { ...draft, id, subtitle: 'VF · import locale', local: true, updatedAt: new Date().toISOString() };
}

async function importSongFiles(fileList) {
  const selected = [...(fileList || [])];
  const files = selected.filter(importableFile).sort((left, right) => String(left.webkitRelativePath || left.name).localeCompare(String(right.webkitRelativePath || right.name), 'it', { sensitivity: 'base', numeric: true }));
  const ignored = selected.length - files.length;
  const status = $('#import-status');
  if (!files.length) {
    status.textContent = 'Nessun file ChordPro o testo compatibile selezionato.';
    return;
  }
  status.textContent = `Importazione di ${files.length} file…`;
  $$('[data-file-import]').forEach((button) => { button.disabled = true; });
  const existingIds = new Set(SETLIST.map((song) => song.id));
  const existingContent = new Set(SETLIST.filter((song) => song.local).map(contentKey).filter(Boolean));
  const additions = [];
  const errors = [];
  let duplicates = 0;
  for (const file of files) {
    try {
      const song = await songFromFile(file);
      const importedContent = contentKey(song);
      if (existingIds.has(song.id) || existingContent.has(importedContent)) {
        duplicates += 1;
        continue;
      }
      existingIds.add(song.id);
      existingContent.add(importedContent);
      additions.push(song);
    } catch (error) {
      errors.push(`${file.webkitRelativePath || file.name}: ${error.message}`);
    }
  }
  const startLength = SETLIST.length;
  SETLIST.push(...additions);
  try {
    persistLocalSongs();
  } catch (_) {
    SETLIST.splice(startLength);
    errors.push('Spazio locale insufficiente: nessun nuovo brano è stato salvato.');
    additions.length = 0;
  }
  renderLocalLibrary();
  updateSongChrome();
  const details = [`${additions.length} importati`, `${duplicates} duplicati identici`, `${errors.length} non validi`];
  if (ignored) details.push(`${ignored} ignorati`);
  status.textContent = details.join(' · ') + (errors.length ? ` · ${errors.slice(0, 2).join(' | ')}` : '');
  showToast(details.join(' · '));
  $$('[data-file-import]').forEach((button) => { button.disabled = false; });
}

function downloadJson(filename, payload) {
  const blob = new Blob([JSON.stringify(payload, null, 2)], { type: 'application/json' });
  const url = URL.createObjectURL(blob);
  const link = document.createElement('a');
  link.href = url; link.download = filename; link.click();
  setTimeout(() => URL.revokeObjectURL(url), 1000);
}

function exportLocalCollection(kind) {
  const songs = localCatalogSongs();
  if (!songs.length) return showToast('La libreria locale è vuota.');
  const exportedAt = new Date().toISOString();
  const entries = songs.map((song, position) => ({ position: position + 1, vfId: song.id, title: song.title, catalogTitle: displayTitle(song), artist: song.artist, composer: song.composer, versionLabel: song.versionLabel, key: song.key, style: song.style, sourceText: song.sourceText || song.text, trackingText: song.text, sources: song.sources || [], comparison: song.comparison, coverage: song.coverage || '' }));
  const common = { schema: 'vf-json-v1', kind, exportedAt, bundledWithSoftware: false, entries };
  if (kind === 'performance-playlist') Object.assign(common, { useCompliance: { responsibility: 'user-or-organizer', checkedOrManagedByVoiceFollowing: false, note: 'Permessi, compensi e licenze relativi alla performance o allo sfruttamento commerciale restano esterni al software.' } });
  downloadJson(`VF-${kind}-${exportedAt.slice(0, 10)}.json`, common);
  showToast(kind === 'dataset' ? 'Dataset VF locale esportato.' : 'Playlist esportata; gli adempimenti d’uso restano all’utilizzatore.');
}

function removeLocalSong(id) {
  const index = SETLIST.findIndex((song) => song.id === id && song.local);
  if (index < 0 || !window.confirm('Rimuovere questa versione dalla libreria locale?')) return;
  SETLIST.splice(index, 1);
  if (state.activeSongIndex >= SETLIST.length) state.activeSongIndex = Math.max(0, SETLIST.length - 1);
  persistLocalSongs();
  localCatalogSongs();
  updateSongChrome();
  renderLocalLibrary();
  showToast('Versione locale rimossa.');
}

function parseChordLine(value) {
  const units = [];
  let pendingChords = [];
  for (const originalToken of String(value).trim().split(/\s+/).filter(Boolean)) {
    let word = '';
    const chords = [];
    for (let index = 0; index < originalToken.length;) {
      if (originalToken[index] === '[') {
        const close = originalToken.indexOf(']', index + 1);
        const label = close > index + 1 ? originalToken.slice(index + 1, close) : '';
        if (close > index && label.length <= 48 && !/\s/.test(label)) {
          chords.push({ label, offset: [...word].length });
          index = close + 1;
          continue;
        }
      }
      word += originalToken[index++];
    }
    if (!word) {
      pendingChords.push(...chords);
      continue;
    }
    units.push({ word, chords: [...pendingChords, ...chords] });
    pendingChords = [];
  }
  return units;
}

function lyricLineMarkup(value, activeIndex = -1) {
  const units = parseChordLine(value);
  if (!units.length) return '—';
  return units.map((unit, index) => {
    const wordState = index < activeIndex ? 'passed' : index === activeIndex ? 'active-word' : '';
    const chords = unit.chords.map((chord) => `<span data-chord-offset="${chord.offset}">${escapeHtml(chord.label)}</span>`).join('');
    return `<span class="lyric-unit"><span class="lyric-word ${wordState}">${escapeHtml(unit.word)}</span><span class="chord-labels">${chords}</span></span>`;
  }).join('');
}

function currentSong() {
  return SETLIST[state.activeSongIndex];
}

function nextSong() {
  return SETLIST[state.activeSongIndex + 1] || null;
}

function updateSongChrome() {
  const song = currentSong();
  const upcoming = nextSong();
  const position = `${state.activeSongIndex + 1}/${SETLIST.length}`;
  $('#header-song-title').textContent = displayTitle(song);
  $('#performance-title').textContent = displayTitle(song);
  $('#performance-kicker').textContent = `${song.subtitle.toUpperCase()} · LIVE`;
  $('#setlist-count').textContent = position;
  $('#stage-song-position').textContent = `BRANO ${String(state.activeSongIndex + 1).padStart(2, '0')} · ${String(SETLIST.length).padStart(2, '0')}`;
  $('#context-setlist-position').textContent = `${String(state.activeSongIndex + 1).padStart(2, '0')} / ${String(SETLIST.length).padStart(2, '0')}`;
  $('#next-song-title').textContent = upcoming ? displayTitle(upcoming) : 'Fine della scaletta';
  $('#next-song-state').textContent = upcoming ? 'Pronto in scaletta' : 'Nessun altro brano';
  $('#next-song-bar').classList.toggle('is-empty', !upcoming);
  renderSetlist(true);
}

function render(snapshot) {
  state.snapshot = snapshot;
  $('#previous-line').innerHTML = lyricLineMarkup(snapshot.previousLine || '');
  $('#current-line').innerHTML = lyricLineMarkup(snapshot.currentLine || '', snapshot.wordInLine);
  $('#next-line').innerHTML = lyricLineMarkup(snapshot.nextLine || '');
  const remainingWords = snapshot.lineWordCount - snapshot.wordInLine - 1;
  $('[data-view="stage"]').classList.toggle('is-line-ready', Boolean(snapshot.nextLine) && remainingWords <= NEXT_LINE_PREVIEW_WORDS);

  const pill = $('#status-pill');
  pill.dataset.status = snapshot.status;
  pill.querySelector('span').textContent = snapshot.status;
  $('#confidence-value').textContent = `${Math.round(snapshot.confidence * 100)}%`;
  $('#progress-bar').style.width = `${Math.max(0, Math.min(100, snapshot.progress * 100))}%`;
  $('#position-label').textContent = `Riga ${snapshot.lineIndex + 1} / ${snapshot.lineCount}`;
  $('#word-label').textContent = `Parola ${snapshot.wordIndex + 1} / ${snapshot.wordCount}`;
  $('#lost-card').hidden = snapshot.status !== 'LOST';

  const toggle = $('#toggle-tracking');
  const isTracking = snapshot.status === 'TRACKING';
  toggle.dataset.command = isTracking ? 'hold' : 'start';
  toggle.querySelector('.play-icon').textContent = isTracking ? 'Ⅱ' : '▶';
  toggle.querySelector('strong').textContent = isTracking ? 'Hold' : (snapshot.status === 'LOST' ? 'Riprendi' : 'Avvia');
  $('#setlist-play-state').textContent = isTracking ? 'In esecuzione' : snapshot.status === 'HOLD' ? 'Pronta' : snapshot.status;
  renderSetlist();
  maybePrepareNext(snapshot);
}

function renderHealth(health) {
  state.health = health;
  const ready = health.acousticModel && health.audioDeviceAvailable;
  $('#health-label').textContent = ready
    ? `${health.audioCapture ? 'In ascolto' : 'Pronto'} · modello locale`
    : `Non pronto${health.error ? ` · ${health.error}` : ''}`;
  $('#mic-state').checked = Boolean(health.audioCapture);
  $('#model-state').checked = Boolean(health.acousticModel);
  $('#microphone-status').textContent = health.audioCapture
    ? `MIC ${Math.round(health.inputLevelDb)} dBFS · ${health.audioChunks} blocchi`
    : 'MIC fermo · premi Avvia';
  $('#level-label').textContent = health.audioCapture ? `${Math.round(health.inputLevelDb)} dB` : 'MIC';
  const average = Number.isFinite(health.modelAverageMs) ? health.modelAverageMs : 0;
  $('#latency-status').textContent = `${health.audioBufferMs || 0} ms audio · ${average.toFixed(1)} ms modello${health.grammarActive ? ' · testo guidato' : ''}`;
  if (Number.isFinite(health.lastWordDelayMs) && document.activeElement !== $('#last-word-delay')) {
    $('#last-word-delay').value = String(health.lastWordDelayMs);
    updateDelayLabel(health.lastWordDelayMs);
  }
  $('.signal-dot').classList.toggle('is-offline', !ready);
}

function setlistBadge(index, status) {
  if (index === state.activeSongIndex) return status === 'TRACKING' ? 'IN PLAY' : 'PRONTO';
  if (index === state.activeSongIndex + 1) return 'DOPO';
  if (index < state.activeSongIndex) return 'FATTO';
  return '';
}

function renderSetlist(force = false) {
  const status = state.snapshot?.status || 'HOLD';
  const current = currentSong();
  const renderKey = [SETLIST.length, state.activeSongIndex, status, state.preparingNext,
    current?.id, displayTitle(current)].join('|');
  if (!force && renderKey === state.setlistRenderKey) return;
  state.setlistRenderKey = renderKey;
  $('#setlist-summary').textContent = `${SETLIST.length} brani · ${state.activeSongIndex + 1} in scena`;
  $('#setlist-items').innerHTML = SETLIST.map((song, index) => {
    const isCurrent = index === state.activeSongIndex;
    const isNext = index === state.activeSongIndex + 1;
    const badge = setlistBadge(index, status);
    return `<button class="setlist-row ${isCurrent ? 'is-current' : ''} ${isNext ? 'is-next' : ''}" data-song-index="${index}" ${state.preparingNext ? 'disabled' : ''}>
      <span class="setlist-index">${String(index + 1).padStart(2, '0')}</span>
      <span class="setlist-copy"><strong>${escapeHtml(displayTitle(song))}</strong><small>${escapeHtml(song.subtitle)}</small></span>
      <span class="setlist-badge">${badge}</span>
    </button>`;
  }).join('');
  const visibleCount = Math.min(5, SETLIST.length);
  let start = Math.max(0, state.activeSongIndex - 2);
  start = Math.min(start, Math.max(0, SETLIST.length - visibleCount));
  const visible = SETLIST.slice(start, start + visibleCount);
  $('#context-setlist-items').innerHTML = visible.map((song, offset) => {
    const index = start + offset;
    const isCurrent = index === state.activeSongIndex;
    const isNext = index === state.activeSongIndex + 1;
    return `<button class="context-setlist-row ${isCurrent ? 'is-current' : ''} ${isNext ? 'is-next' : ''}" data-song-index="${index}" ${state.preparingNext ? 'disabled' : ''}>
      <span class="setlist-index">${String(index + 1).padStart(2, '0')}</span>
      <span class="setlist-copy"><strong>${escapeHtml(displayTitle(song))}</strong><small>${escapeHtml(song.subtitle)}</small></span>
      <span class="setlist-badge">${setlistBadge(index, status)}</span>
    </button>`;
  }).join('');
  requestAnimationFrame(() => $('#context-setlist-items .is-current')?.scrollIntoView({ block: 'center', inline: 'center' }));
}

function cancelNextPreparation() {
  if (state.nextTransitionTimer !== null) {
    clearTimeout(state.nextTransitionTimer);
    state.nextTransitionTimer = null;
  }
}

function isSongComplete(snapshot) {
  return snapshot.status === 'TRACKING'
    && snapshot.wordCount > 0
    && snapshot.wordIndex >= snapshot.wordCount - 1;
}

function maybePrepareNext(snapshot) {
  if (!isSongComplete(snapshot) || !nextSong() || state.preparingNext || state.nextTransitionTimer !== null) return;
  state.nextTransitionTimer = setTimeout(async () => {
    state.nextTransitionTimer = null;
    if (!state.snapshot || !isSongComplete(state.snapshot) || !nextSong()) return;
    await prepareSong(state.activeSongIndex + 1, 'auto');
  }, NEXT_SONG_PREPARE_DELAY_MS);
}

function showToast(message) {
  const toast = $('#toast');
  toast.textContent = message;
  toast.hidden = false;
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => { toast.hidden = true; }, 3200);
}

async function prepareSong(index, reason = 'manual') {
  if (state.busy || state.preparingNext || index < 0 || index >= SETLIST.length) return;
  cancelNextPreparation();
  state.preparingNext = true;
  renderSetlist();
  const song = SETLIST[index];
  try {
    const snapshot = await request('/api/song', {
      method: 'POST',
      headers: { 'Content-Type': 'text/plain; charset=utf-8' },
      body: song.text
    });
    state.activeSongIndex = index;
    updateSongChrome();
    render(snapshot);
    renderHealth(await request('/api/health'));
    closeDialog('setlist-dialog');
    showView('stage');
    showToast(reason === 'auto' ? `${displayTitle(song)} è pronto. Premi Avvia.` : `${displayTitle(song)} preparato.`);
    scheduleRefresh(0);
  } catch (error) {
    showToast(`Preparazione non riuscita: ${error.message}`);
  } finally {
    state.preparingNext = false;
    renderSetlist();
  }
}

async function sendCommand(command) {
  if (state.busy) return;
  if (!['start', 'reacquire'].includes(command)) cancelNextPreparation();
  state.busy = true;
  try {
    const snapshot = await request('/api/command', {
      method: 'POST',
      headers: { 'Content-Type': 'text/plain' },
      body: command
    });
    render(snapshot);
    renderHealth(await request('/api/health'));
    scheduleRefresh(0);
  } catch (error) {
    showToast(`Comando non riuscito: ${error.message}`);
  } finally {
    state.busy = false;
  }
}

async function refresh() {
  if (state.polling || state.busy) return;
  state.polling = true;
  try {
    const live = await request('/api/live');
    renderHealth(live.health);
    render(live.state);
  } catch (error) {
    $('#health-label').textContent = `Backend non raggiungibile · ${error.message}`;
  } finally {
    state.polling = false;
  }
}

function nextPollDelay() {
  if (document.hidden) return HIDDEN_POLL_MS;
  return state.health?.audioCapture ? ACTIVE_POLL_MS : IDLE_POLL_MS;
}

function scheduleRefresh(delay = nextPollDelay()) {
  if (pollTimer !== null) clearTimeout(pollTimer);
  pollTimer = setTimeout(async () => {
    await refresh();
    scheduleRefresh();
  }, delay);
}

function openDrawer() {
  $('#drawer-backdrop').hidden = false;
  $('#app-drawer').classList.add('is-open');
  $('#app-drawer').setAttribute('aria-hidden', 'false');
  $('#menu-toggle').setAttribute('aria-expanded', 'true');
  document.body.classList.add('drawer-open');
}

function closeDrawer() {
  $('#app-drawer').classList.remove('is-open');
  $('#app-drawer').setAttribute('aria-hidden', 'true');
  $('#menu-toggle').setAttribute('aria-expanded', 'false');
  document.body.classList.remove('drawer-open');
  setTimeout(() => { if (!$('#app-drawer').classList.contains('is-open')) $('#drawer-backdrop').hidden = true; }, 180);
}

function setDrawerSection(activeSection) {
  $$('[data-drawer-section]').forEach((section) => {
    const open = section === activeSection;
    section.classList.toggle('is-open', open);
    section.querySelector('[data-drawer-toggle]').setAttribute('aria-expanded', String(open));
    section.querySelector('.drawer-panel').hidden = !open;
  });
}

function toggleDrawerSection(button) {
  const section = button.closest('[data-drawer-section]');
  if (!section) return;
  const wasOpen = section.classList.contains('is-open');
  if (wasOpen) {
    section.classList.remove('is-open');
    button.setAttribute('aria-expanded', 'false');
    section.querySelector('.drawer-panel').hidden = true;
  } else {
    setDrawerSection(section);
  }
}

function showView(name) {
  $$('.view').forEach((view) => view.classList.toggle('is-active', view.dataset.view === name));
  $$('[data-nav]').forEach((button) => button.classList.toggle('is-active', button.dataset.nav === name));
  const activeButton = $(`.drawer-panel [data-nav="${name}"]`);
  const activeSection = activeButton?.closest('[data-drawer-section]');
  if (activeSection) setDrawerSection(activeSection);
  closeDrawer();
  if (name === 'library') renderLocalLibrary();
}

function openSetlist() {
  closeDrawer();
  renderSetlist();
  if (!$('#setlist-dialog').open) $('#setlist-dialog').showModal();
}

function closeDialog(id) {
  const dialog = $(`#${id}`);
  if (dialog?.open) dialog.close();
}

function openEditor(songId = null) {
  closeDialog('setlist-dialog');
  const song = typeof songId === 'string' ? SETLIST.find((item) => item.id === songId && item.local) : null;
  state.editorSongId = song?.id || null;
  $('#song-editor-title').textContent = song ? 'Modifica versione VF' : 'Nuovo brano';
  $('#song-title').value = song?.title || 'Brano importato';
  $('#song-artist').value = song?.artist || 'Da indicare';
  $('#song-composer').value = song?.composer || song?.artist || 'Da indicare';
  $('#song-version-label').value = song?.versionLabel || 'Versione personale';
  $('#song-key').value = song?.key || '';
  $('#song-style').value = song?.style || '';
  $('#song-sources').value = (song?.sources || []).join('\n');
  $('#song-comparison').value = song?.comparison || 'draft';
  $('#song-coverage').value = song?.coverage || '';
  $('#song-text').value = song?.sourceText || song?.text || DEFAULT_IMPORT_TEXT;
  updateVfPreview();
  if (!$('#song-editor').open) $('#song-editor').showModal();
}

async function loadSong() {
  const title = $('#song-title').value.trim();
  const artist = $('#song-artist').value.trim();
  const composer = $('#song-composer').value.trim();
  const versionLabel = $('#song-version-label').value.trim();
  const key = $('#song-key').value.trim();
  const style = $('#song-style').value.trim();
  const sourceText = $('#song-text').value.trim();
  const normalized = normalizeChordProForTracking(sourceText);
  const comparison = $('#song-comparison').value;
  const coverage = $('#song-coverage').value.trim();
  if (!title || !artist || !composer || !versionLabel || !sourceText) return;
  if (!normalized.text) return showToast('Il contenuto non contiene righe utilizzabili dal motore.');
  let sources;
  try { sources = parseSourceUrls($('#song-sources').value); } catch (error) { showToast(error.message); return; }
  if (comparison === 'sources' && sources.length < 1) return showToast('Registra almeno una fonte per questo stato.');
  if (['compared', 'reviewed'].includes(comparison) && sources.length < 2) return showToast('Un confronto richiede almeno due fonti dichiarate.');
  if (comparison === 'reviewed' && coverage.length < 20) return showToast('La revisione richiede una nota di copertura concreta.');
  const draft = { title, artist, composer, versionLabel, key, style, text: normalized.text, sourceText, chordProMetadata: normalized.metadata, sources, coverage, comparison };
  const id = await makeVfId(draft);
  const song = { ...draft, id, subtitle: `VF · ${comparisonLabel(comparison)}`, local: true, updatedAt: new Date().toISOString() };
  let index = state.editorSongId ? SETLIST.findIndex((item) => item.id === state.editorSongId && item.local) : -1;
  if (index >= 0) SETLIST[index] = song;
  else { SETLIST.push(song); index = SETLIST.length - 1; }
  persistLocalSongs();
  renderLocalLibrary();
  state.editorSongId = null;
  closeDialog('song-editor');
  showToast(`${id} salvato soltanto su questo dispositivo.`);
  await prepareSong(index, 'manual');
}

function updateVfPreview() {
  let count = 0;
  try { count = parseSourceUrls($('#song-sources').value).length; } catch (_) { count = 0; }
  const level = $('#song-comparison').value;
  $('#vf-id-preview').textContent = `${vfPrefix(level)} · ${count} fonti · ID al salvataggio`;
}

function applyTheme(theme) {
  const resolved = theme === 'dark' ? 'dark' : 'light';
  document.documentElement.dataset.theme = resolved;
  localStorage.setItem('vf-theme', resolved);
  const dark = resolved === 'dark';
  $('#theme-toggle').setAttribute('aria-label', dark ? 'Attiva tema chiaro' : 'Attiva tema scuro');
  $('#settings-theme-label').textContent = dark ? 'Tema scuro' : 'Tema chiaro';
}

function toggleTheme() {
  applyTheme(document.documentElement.dataset.theme === 'dark' ? 'light' : 'dark');
}

function normalizeDelayValue(value) {
  const numeric = Number(value);
  if (!Number.isFinite(numeric)) return 200;
  return Math.max(0, Math.min(700, Math.round(numeric / 50) * 50));
}

function updateDelayLabel(value) {
  const delay = normalizeDelayValue(value);
  $('#last-word-delay-value').textContent = `${delay} ms`;
  if (delay === 0) {
    $('#last-word-delay-note').textContent = 'Solo l’ultima parola · passaggio immediato';
  } else {
    $('#last-word-delay-note').textContent = `Solo l’ultima parola · attesa di ${delay} ms prima della riga seguente`;
  }
}

async function saveDelaySetting() {
  const value = normalizeDelayValue($('#last-word-delay').value);
  updateDelayLabel(value);
  try {
    const settings = await request('/api/settings', {
      method: 'POST',
      headers: { 'Content-Type': 'text/plain' },
      body: String(value)
    });
    localStorage.setItem(VF_DELAY_KEY, String(settings.lastWordDelayMs));
    updateDelayLabel(settings.lastWordDelayMs);
    showToast(`Ritardo ultima parola: ${settings.lastWordDelayMs} ms.`);
  } catch (error) {
    showToast(`Regolazione non salvata: ${error.message}`);
  }
}

async function applySavedDelaySetting() {
  const saved = localStorage.getItem(VF_DELAY_KEY);
  if (saved === null) return;
  const value = normalizeDelayValue(saved);
  await request('/api/settings', {
    method: 'POST',
    headers: { 'Content-Type': 'text/plain' },
    body: String(value)
  });
}

async function toggleFullscreen() {
  try {
    if (document.fullscreenElement) await document.exitFullscreen();
    else await document.documentElement.requestFullscreen();
  } catch (error) {
    showToast('Il browser non consente il tutto schermo.');
  }
}

$$('[data-command]').forEach((button) => button.addEventListener('click', () => sendCommand(button.dataset.command)));
$$('[data-nav]').forEach((button) => button.addEventListener('click', () => showView(button.dataset.nav)));
$$('[data-drawer-toggle]').forEach((button) => button.addEventListener('click', () => toggleDrawerSection(button)));
$$('[data-open-setlist]').forEach((button) => button.addEventListener('click', openSetlist));
$$('[data-open-menu]').forEach((button) => button.addEventListener('click', openDrawer));
$$('[data-import-song]').forEach((button) => button.addEventListener('click', () => openEditor()));
$$('[data-close-dialog]').forEach((button) => button.addEventListener('click', () => closeDialog(button.dataset.closeDialog)));
$('#menu-toggle').addEventListener('click', openDrawer);
$('#menu-close').addEventListener('click', closeDrawer);
$('#drawer-backdrop').addEventListener('click', closeDrawer);
$('#setlist-toggle').addEventListener('click', openSetlist);
$('#open-editor').addEventListener('click', () => openEditor());
$('#setlist-import').addEventListener('click', () => openEditor());
$('#theme-toggle').addEventListener('click', toggleTheme);
$('#settings-theme').addEventListener('click', toggleTheme);
$('#last-word-delay').addEventListener('input', (event) => updateDelayLabel(event.target.value));
$('#last-word-delay').addEventListener('change', () => saveDelaySetting().catch(console.error));
$('#fullscreen-toggle').addEventListener('click', toggleFullscreen);
$('#export-dataset').addEventListener('click', () => exportLocalCollection('dataset'));
$('#export-performance').addEventListener('click', () => exportLocalCollection('performance-playlist'));
$('#import-files').addEventListener('click', () => $('#song-file-input').click());
$('#import-folder').addEventListener('click', () => $('#song-folder-input').click());
$('#song-file-input').addEventListener('change', (event) => { importSongFiles(event.target.files).catch(console.error).finally(() => { event.target.value = ''; }); });
$('#song-folder-input').addEventListener('change', (event) => { importSongFiles(event.target.files).catch(console.error).finally(() => { event.target.value = ''; }); });
$('#load-song').addEventListener('click', (event) => { event.preventDefault(); loadSong().catch(console.error); });
$('#song-sources').addEventListener('input', updateVfPreview);
$('#song-comparison').addEventListener('change', updateVfPreview);
$('#local-library').addEventListener('click', (event) => {
  const prepare = event.target.closest('[data-library-prepare]');
  const edit = event.target.closest('[data-library-edit]');
  const remove = event.target.closest('[data-library-remove]');
  if (prepare) { const index = SETLIST.findIndex((song) => song.id === prepare.dataset.libraryPrepare); if (index >= 0) prepareSong(index, 'manual'); }
  if (edit) openEditor(edit.dataset.libraryEdit);
  if (remove) removeLocalSong(remove.dataset.libraryRemove);
});
$('#setlist-items').addEventListener('click', (event) => {
  const row = event.target.closest('[data-song-index]');
  if (row) prepareSong(Number(row.dataset.songIndex), 'manual');
});
$('#context-setlist-items').addEventListener('click', (event) => {
  const row = event.target.closest('[data-song-index]');
  if (row) prepareSong(Number(row.dataset.songIndex), 'manual');
});

document.addEventListener('fullscreenchange', () => {
  const active = Boolean(document.fullscreenElement);
  $('#fullscreen-toggle').classList.toggle('is-active', active);
  $('#fullscreen-toggle').setAttribute('aria-label', active ? 'Esci da tutto schermo' : 'Vai a tutto schermo');
});

document.addEventListener('keydown', (event) => {
  const dialogOpen = $('#song-editor').open || $('#setlist-dialog').open;
  if (event.key === 'Escape' && $('#app-drawer').classList.contains('is-open')) closeDrawer();
  if (dialogOpen || ['TEXTAREA', 'INPUT'].includes(document.activeElement.tagName)) return;
  if (event.code === 'Space') {
    event.preventDefault();
    sendCommand(state.snapshot?.status === 'TRACKING' ? 'hold' : 'start');
  }
  if (event.code === 'ArrowRight') sendCommand('next-line');
  if (event.code === 'ArrowLeft') sendCommand('previous-line');
  if (event.key.toLowerCase() === 's') openSetlist();
  if (event.key.toLowerCase() === 'f') toggleFullscreen();
});

(async function boot() {
  applyTheme(localStorage.getItem('vf-theme') || 'light');
  loadLocalSongs();
  renderLocalLibrary();
  updateSongChrome();
  if (isDirectFile) {
    showDirectFileNotice();
    return;
  }
  try {
    await applySavedDelaySetting();
    const live = await request('/api/live');
    renderHealth(live.health);
    render(live.state);
    scheduleRefresh();
  } catch (error) {
    $('#health-label').textContent = 'Backend non raggiungibile';
    console.error(error);
  }
})();
