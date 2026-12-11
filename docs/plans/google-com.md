# Plan — Afficher Google.com parfaitement dans SwiftForge

Objectif : rendre `https://www.google.com` de manière visuellement et fonctionnellement correcte,
sans contournement ni score falsifié, en respectant `instruction (3).md`.

## État actuel (résumé, mis à jour le 2026-12-09)

- Moteur Rust : HTML/CSS/JS, layout block/inline/flex/grid/tables, rendu logiciel.
- Réseau : HTTP/HTTPS via ureq, redirects, cookies, cache mémoire, CSP/CORS subset.
- JS : interpréteur tree-walking, promises, modules ES + `import()` dynamique,
  async/await, collecteur de cycles (ADR 0042).
- CSS : flex (wrap/grow/shrink), grid (pistes explicites), tables, position
  (absolute/fixed/sticky), bordures/ombres/outline, `@media`, `@keyframes`,
  `transform: translate/scale`, `@supports` ; pas de transitions, de `rotate`
  ni de `skew`.
- Layout : block, inline, flex, grid, tables ; pas de floats ni de margin collapsing.
- Texte : métriques de la plateforme (ADR 0011) et shaper déterministe en headless ;
  pas de shaping CoreText dans le moteur.
- Rendu : logiciel RGBA, damage tracking sur les frames de mutation ; pas de backend Metal.
- UI : onglets, historique, signets ; pas de downloads ni de préférences.

Google.com requiert : JS avancé (fetch, DOM, événements, async), CSS moderne (flex/grid,
animations, transforms), layout complexe, images/SVG, fonts, réseau robuste, performance.

## Phase 0 — Chargement réseau réel (fait partiellement)

- [x] `navigate` HTTP/HTTPS + subresources.
- [x] `Fetcher` trait + UreqFetcher.
- [x] Gestion robuste des erreurs réseau et timeouts (une échéance pour toute la chaîne).
- [ ] Support des charsets non UTF-8.
- [x] Compression gzip.
- [ ] Cache disque persistant.

## Phase 1 — HTML/DOM compatibilité

- [ ] Parsing robuste des tables, forms, select, template.
- [x] `querySelector`/`querySelectorAll` complets (descendant, enfant, frère, attributs).
- [x] Shadow DOM (`attachShadow`, shadowRoot) fonctionnel.
- [x] Custom Elements (`customElements.define`, upgrade).
- [x] MutationObserver.
- [x] `innerHTML`/`outerHTML` fiables.
- [x] iframes réels.

## Phase 2 — JavaScript moderne

- [x] `fetch` + Response (headers, json, blob, arrayBuffer).
- [x] `URL`/`URLSearchParams`.
- [x] `Promise` (microtâches, rejets).
- [ ] async/await avec suspension réelle (la boucle est pompée jusqu'au règlement).
- [x] ES modules (résolution relative, dynamic import).
- [x] Proxy, Reflect, Symbol, WeakMap, WeakSet.
- [x] Typed arrays / ArrayBuffer.
- [x] `requestAnimationFrame`.
- [x] `setTimeout`/`setInterval` robustes.
- [x] `Event`, `CustomEvent`, `EventTarget`.
- [x] `console`, `performance`, `navigator`, `location`.
- [x] `localStorage`/`sessionStorage` (partitionné).
- [x] Collecteur de cycles (ADR 0042) ; pas de heap traçant.

## Phase 3 — CSS moderne

- [x] Cascade complète (combinators, pseudo-classes, pseudo-elements).
- [x] Flexbox (wrap, grow, shrink, alignment, gap).
- [x] Grid (pistes explicites, `span`, `grid-template-areas`/`grid-area`, lignes explicites et `minmax()` ; pas d'`auto-flow` ni de `grid-column` avec ligne de départ).
- [x] Positioning (absolute, fixed, sticky).
- [ ] Transitions ; `transform` limité à `translate`/`scale`.
- [x] Media queries.
- [x] Custom properties.
- [x] `@keyframes`, `@supports`.
- [ ] SVG styling (les `<svg>` inline sont rendus).

## Phase 4 — Layout et texte

- [ ] Inline formatting complet (inline-block, inline-flex).
- [ ] Floats.
- [x] Tables.
- [x] Intrinsic sizing (min/max-content).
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

- [x] Onglets, historique, signets ; downloads non faits.
- [ ] Préférences.
- [ ] Inspector/diagnostics.
- [ ] Accessibilité (a11y tree, focus, ARIA).
- [x] Threat model et hardening (CSP, origin, isolation).
- [x] Isolation par site : un renderer sandboxé par site (ADR 0010).

## Critères de succès pour Google.com

- Page charge sans crash.
- Layout visuellement correct (header, search bar, footer).
- Interactions de base (recherche, clics) fonctionnent.
- Pas de fuite mémoire excessive.
- Performance acceptable (pas de freeze).

## Estimation

C'est un chantier multi-mois/années. Prioriser par phase, avec tests et documentation à chaque étape. Ne pas revendiquer de compatibilité sans tests.