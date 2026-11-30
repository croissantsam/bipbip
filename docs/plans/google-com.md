# Plan — Afficher Google.com parfaitement dans SwiftForge

Objectif : rendre `https://www.google.com` de manière visuellement et fonctionnellement correcte,
sans contournement ni score falsifié, en respectant `instruction (3).md`.

## État actuel (résumé)

- Moteur Rust : HTML/CSS/JS subset, layout block-flow, rendu logiciel.
- Réseau : HTTP/HTTPS via ureq, redirects, cookies/cache basiques.
- JS : interpréteur tree-walking, promises, modules subset, built-ins partiels.
- CSS : subset (flex simple, variables, media queries), pas de grid/transforms/animations.
- Layout : block + inline simple, pas de flex wrap/grow/shrink, pas de grid, pas de tables.
- Texte : shaper déterministe, pas de CoreText côté moteur.
- Rendu : logiciel RGBA + CoreText côté Swift pour les glyphes.
- UI : shell minimal, pas d'onglets/downloads/préférences.

Google.com requiert : JS avancé (fetch, DOM, événements, async), CSS moderne (flex/grid,
animations, transforms), layout complexe, images/SVG, fonts, réseau robuste, performance.

## Phase 0 — Chargement réseau réel (fait partiellement)

- [x] `navigate` HTTP/HTTPS + subresources.
- [x] `Fetcher` trait + UreqFetcher.
- [ ] Gestion robuste des erreurs réseau et timeouts.
- [ ] Support des charsets non UTF-8.
- [ ] Compression (gzip déjà via ureq).
- [ ] Cache disque persistant.

## Phase 1 — HTML/DOM compatibilité

- [ ] Parsing robuste des tables, forms, select, template.
- [ ] `querySelector`/`querySelectorAll` complets (descendant, enfant, frère, attributs).
- [ ] Shadow DOM (`attachShadow`, shadowRoot) fonctionnel.
- [ ] Custom Elements (`customElements.define`, upgrade).
- [ ] MutationObserver.
- [ ] `innerHTML`/`outerHTML` fiables.
- [ ] iframes réels.

## Phase 2 — JavaScript moderne

- [ ] `fetch` robuste (déjà minimal) + Response (headers, json, blob, arrayBuffer).
- [ ] `URL`/`URLSearchParams` (fait partiel).
- [ ] `Promise` complet (microtasks, rejection handling).
- [ ] async/await avec suspension réelle.
- [ ] ES modules (résolution relative, dynamic import).
- [ ] Proxy, Reflect, Symbol, WeakMap, WeakSet.
- [ ] Typed arrays / ArrayBuffer.
- [ ] `requestAnimationFrame`.
- [ ] `setTimeout`/`setInterval` robustes.
- [ ] `Event`, `CustomEvent`, `EventTarget`.
- [ ] `console`, `performance`, `navigator`, `location`.
- [ ] `localStorage`/`sessionStorage` (partitionné).
- [ ] GC tracing ou stratégie mémoire robuste.

## Phase 3 — CSS moderne

- [ ] Cascade complète (combinators, pseudo-classes, pseudo-elements).
- [ ] Flexbox complet (wrap, grow, shrink, alignment, gap).
- [ ] Grid.
- [ ] Positioning (absolute, fixed, sticky).
- [ ] Transforms, transitions, animations.
- [ ] Media queries avancées.
- [ ] Custom properties dynamiques.
- [ ] `@keyframes`, `@supports`.
- [ ] SVG styling.

## Phase 4 — Layout et texte

- [ ] Inline formatting complet (inline-block, inline-flex).
- [ ] Floats, tables.
- [ ] Intrinsic sizing (min/max-content).
- [ ] Margin collapsing.
- [ ] Writing modes, bidi.
- [ ] CoreText shaping côté moteur.
- [ ] Font fallback, emoji.
- [ ] Sélection et caret.

## Phase 5 — Rendu et performance

- [ ] Backend Metal.
- [ ] Display list complet (clips, transforms, opacity, layers).
- [ ] Damage tracking.
- [ ] Compositor.
- [ ] Texture atlases / batching.
- [ ] Parallelisme ciblé (réseau, images, raster).
- [ ] Profiling et optimisation (Speedometer).

## Phase 6 — UI et sécurité

- [ ] Onglets, historique, bookmarks, downloads.
- [ ] Préférences.
- [ ] Inspector/diagnostics.
- [ ] Accessibilité (a11y tree, focus, ARIA).
- [ ] Threat model et hardening (CSP, origin, isolation).
- [ ] Multi-process/site isolation (long terme).

## Critères de succès pour Google.com

- Page charge sans crash.
- Layout visuellement correct (header, search bar, footer).
- Interactions de base (recherche, clics) fonctionnent.
- Pas de fuite mémoire excessive.
- Performance acceptable (pas de freeze).

## Estimation

C'est un chantier multi-mois/années. Prioriser par phase, avec tests et documentation à chaque étape. Ne pas revendiquer de compatibilité sans tests.