/* SPDX-License-Identifier: GPL-3.0-only */
(function(root, factory) {
  const api = factory();
  if (typeof module === 'object' && module.exports) module.exports = api;
  root.VFTextLanguage = api;
})(globalThis, function() {
  'use strict';

  // A conservative selector for the two bundled models, not a general language
  // identifier. Unique cues count once: long/repeated choruses add no certainty.
  const words = value => new Set(value.split(/\s+/).filter(Boolean));
  const strong = {
    it: words('gli degli delle dello della dagli dalle dallo dalla agli alle allo alla nelle nello nella negli sulle sullo sulla sugli quello quella quelli quelle questo questa questi queste qualcosa qualcuno nessuno niente perche cosi piu sono siamo siete essere erano sarai saremo sarete sarei vorrei vorresti voglio vuoi vogliamo posso puoi possiamo devo devi abbiamo avete hanno avevo avevi aveva avremo avranno anche ancora sempre soltanto ormai intanto dunque quindi molto molta molti molte tutto tutti tutte ogni fino dentro fuori sotto sopra quando mentre senza insieme lontano vicino stesso stessa mio miei mie tuo tuoi tue suoi nostro nostra nostri nostre vostro vostra vostri vostre amore cuore notte giorno cielo occhi sogno luce strada parole'),
    'en-us': words("the and of from for but with without that this these those you your yours we our ours they their theirs them he she his hers her him my was were are been being have has had would could should must shall can all some any only just than then when where why what who which whose how here out down back away again never ever every always still about after before because through across into over under between against around until ain't gonna wanna gotta gimme lemme y'all yall aint don't doesn't didn't isn't aren't wasn't weren't haven't hasn't hadn't can't couldn't won't wouldn't shouldn't mustn't let's i'm i've i'd i'll you're you've you'll you'd we're we've we'll we'd they're they've they'll they'd he's he'll he'd she's she'll she'd it's it'll it'd")
  };
  const weak = {
    it: words('il lo le un una uno di del dal da nel col che non ma ed al ai dei se ha hai ho ti ci vi ne tra fra tu noi voi ecco'),
    'en-us': words('to be am is it as at by an not did do does get got go going want need know see say said love like time will up us')
  };
  // These cues only prevent choosing a supported model for an evidently mixed
  // text. They do not claim to identify or support the other language involved.
  const unsupported = words('je vous nous avec pour dans les des une mes mon cette ces leur sont suis etait quand pourquoi parce que los las el por para como porque estoy estamos ellos ellas usted ustedes nosotros conmigo pero sin muy nao uma umas os aos meu minha eu nos com mas voces ich und der die das nicht wir ihr euch sind ist ein eine einen einem einer mein meine mich dich auf zum zur aber durch');
  const chord = /^(?:(?:[A-G](?:#|b)?|Do|Re|Mi|Fa|Sol|La|Si)(?:(?:m(?:aj|in)?|maj|dim|aug|sus|add|no|alt|[-+°øΔ]|\d+|[#b]\d+)*)(?:\([^)]{1,16}\))?(?:\/(?:[A-G](?:#|b)?|Do|Re|Mi|Fa|Sol|La|Si))?|N\.?C\.?)$/i;
  const section = /^(?:(?:pre[ -]?)?chorus|verse|bridge|intro|outro|instrumental|strumentale|ritornello|strofa|assolo|solo|finale|refrain|interlude|interludio|coda)(?:\s*\d+)?(?:\s*[x×]\s*\d+)?\s*:?[.!]?$/i;

  function lyricTokens(text) {
    const lines = text.normalize('NFC').replace(/[‘’ʼ]/g, "'").replace(/\{[^}]*\}/g, '').split(/\r\n?|\n/);
    const lyrics = [];
    for (let line of lines) {
      if (/^\s*(?:#|\{|(?:title|titolo|artist|artista|author|autore|composer|compositore|lyricist|paroliere|album|capo|key|tonalita|tempo)\s*:)/i.test(line)) continue;
      // Removing brackets without spaces preserves chords inserted mid-word.
      line = line.replace(/\[[^\]\r\n]*\]/g, '').trim();
      if (!line || section.test(line.replace(/^\((.*)\)$/, '$1'))) continue;
      const cells = line.split(/\s+/);
      if (cells.every(cell => cell.length <= 64 && (chord.test(cell) || /^(?:[-–—|:]+|\d+[x×]|[x×]\d+)$/i.test(cell)))) continue;
      lyrics.push(line);
    }
    return (lyrics.join('\n').toLowerCase().normalize('NFD').replace(/[\u0300-\u036f]/g, '').match(/[\p{L}]+(?:'[\p{L}]+)*/gu) || []);
  }

  function detect(text) {
    const tokens = typeof text === 'string' && text.length <= 131072 ? lyricTokens(text) : [];
    const seen = { it: new Set(), 'en-us': new Set() }, strongSeen = { it: new Set(), 'en-us': new Set() }, foreign = new Set();
    for (const token of tokens) {
      const cues = [token];
      // Italian article/preposition elisions are useful; bare l'/d' also occur
      // in French and are deliberately not counted as language evidence.
      const elision = /^(dell|all|nell|sull|dall|coll)'(.+)$/.exec(token);
      if (elision) cues.push(elision[1] + 'a', elision[2]);
      else if (/^(?:l|d|un)'/.test(token)) cues.push(token.slice(token.indexOf("'") + 1));
      for (const cue of cues) {
        for (const language of ['it', 'en-us']) {
          if (strong[language].has(cue)) { seen[language].add(cue); strongSeen[language].add(cue); }
          else if (weak[language].has(cue)) seen[language].add(cue);
        }
        if (unsupported.has(cue)) foreign.add(cue);
      }
    }
    const evidence = {};
    for (const language of ['it', 'en-us']) evidence[language] = {
      distinct: seen[language].size,
      strong: strongSeen[language].size,
      score: seen[language].size + strongSeen[language].size
    };
    evidence.unsupported = { distinct: foreign.size };
    const enough = language => tokens.length >= 6 && evidence[language].distinct >= 4 && evidence[language].strong >= 2;
    const substantial = language => evidence[language].distinct >= 3 && evidence[language].strong >= 2;
    const it = enough('it'), en = enough('en-us');
    let language = null, reason = 'insufficient';
    if ((substantial('it') && substantial('en-us')) || ((it || en) && foreign.size >= 3)) reason = 'mixed';
    else if (it !== en) { language = it ? 'it' : 'en-us'; reason = 'detected'; }
    return { language, reason, tokenCount: tokens.length, evidence };
  }

  return Object.freeze({ detect });
});
