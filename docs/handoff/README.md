# HANDOFF — work log

Append only: each section is written by its own agent. Never edit or delete
another agent's section. Add a new section at the end of this file.

Days that are finished are archived unchanged in this folder, one file per day
(or per thread):

| Date | File |
| --- | --- |
| 2026-12-07 | `2026-12-07-shell.md` (agents A and B), `2026-12-07-gc.md` (agent C) |
| 2026-12-08 | `2026-12-08.md` |
| 2026-12-09 | `2026-12-09.md` |

When this file passes about 300 lines, move a finished day into its own file in
this folder.

## Web Audio, éléments média et sélection sortent de `swiftforge-webapi` (2026-12-10)

Trois familles lisaient `WebState` et restaient dans la crate hôte. Elles ont
suivi la recette des ADR 0048/0049 : chacune déclare le petit contrat dont elle
a besoin, la couche hôte l'implémente, et l'arête de dépendance va dans un seul
sens (ADR 0051).

- `swiftforge-webaudio` (1 249 lignes) : `AudioContext`, le graphe
  oscillateur → gain → analyseur, `AudioBuffer`, `AudioParam`. Contrat : `now_ms`.
- `swiftforge-media` (852) : `<video>`/`<audio>`, transport, `MEDIA_ERR_*`,
  l'image JPEG d'une vidéo. Contrat : `now_ms`, `schedule_task`, `fetch`,
  `dispatch_event`.
- `swiftforge-selection` (687) : `Range`/`Selection`, texte entre deux points.
  Contrat : `document`, `wrap_node`, `node_of`, `selection`, `set_selection`.
  Le format d'enveloppe (`__nodeId`/`__docKey`) reste dans la crate hôte.
- `swiftforge-media-codec` (294) : décodeurs PCM WAVE et MJPEG AVI, partagés par
  les deux premières familles ; crate feuille, sans dépendance.

La couche hôte répond dans `audio_host.rs` (14), `media_host.rs` (59) et
`selection_host.rs` (43). `swiftforge-webapi` passe de 14 403 à 11 628 lignes.
Comportement inchangé : les tests ne bougent pas et passent tels quels
(`swiftforge-webapi/tests/webaudio.rs` 2, `tests/selection.rs` 4).

## Guidelines Rust : la carte et la dette visible (2026-12-11)

Un check des guidelines (`docs/engineering/rust-guidelines.md`) a trouvé des
écarts. Ce passage corrige la carte et rend la dette nommable ; les découpages
sont faits par d'autres agents, crate par crate.

- `docs/engineering/crate-map.md` : ligne `swiftforge-gpu` ajoutée (elle
  manquait, règle 7). Lignes `swiftforge-net` et `swiftforge-origin` complétées :
  le premier porte aussi HTTP/2, HTTP/3, broker, scheduler, HSTS, CSP et disque ;
  le second porte aussi le stockage partitionné par origine, les service
  workers et COOP/COEP.
- Même page : un paragraphe « Known debt » nomme les trois fichiers de test
  au-dessus de la limite d'un fichier et le résidu de `swiftforge-js`
  au-dessus du plafond de crate, avec renvoi à l'ADR 0053. Les nombres des
  limites ne sont pas recopiés.
- Découpages de fonctions en cours : `swiftforge-css`, `swiftforge-layout`,
  `swiftforge-webapi`, `swiftforge-canvas`, `swiftforge-js`. Comportement
  inchangé, tests inchangés.

## Parité Chrome : grille, entités, canvas, notification (2026-12-11)

Quatre flux parallèles, chacun dans son worktree et sa branche, ont avancé la
parité. La base est `a0c8795`, le dernier commit qui compile : le sommet
`823469b` déclare des modules de peinture et un dossier `methods/` absents de
git, donc il ne construit pas. Les quatre branches sont fusionnées dans
`parity-integration`, sans conflit.

- `parity-grid` : `grid-template-areas`/`grid-area`, lignes explicites et
  `minmax()` (`grid_areas.rs` 2, `grid_rows.rs` 2, `grid_minmax.rs` 2).
- `parity-html` : table complète des références de caractères et
  `parse_fragment_in_context` (`char_refs.rs` 4, `fragment.rs` 2).
- `parity-canvas` : `createPattern` (`repeat`, `repeat-x`, `repeat-y`,
  `no-repeat`) et rayon intérieur d'un dégradé radial concentrique
  (`canvas_context.rs` 4, `page/tests/canvas.rs` 1).
- `parity-device` : une notification accordée sur une page renderer traverse
  l'IPC et atteint le shell une fois (`rendered_notification.rs`).
- Le lead a mis à jour `compat.md`, `parity.md`, `css.md`, les briefs et
  `chrome-parity.md`. Aucun `sf_*` nouveau, aucune ligne de `macos` changée.
