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

## Guidelines Rust : les grosses fonctions découpées (2026-12-11)

Un passage de fond, crate par crate, sur les écarts de la page des guidelines.
Comportement et tests inchangés : aucune assertion touchée, aucun test perdu
(297 noms de test de `swiftforge-js` avant et après, identiques).

- `swiftforge-css` : `ComputedStyle` et ses aides dans `src/computed.rs`,
  at-rules dans `src/parser/at_rules.rs`, sélecteurs dans
  `src/parser/selectors.rs`. `parser.rs` 972 → 559, `cascade.rs` 945 → 733,
  `compute_subtree` de 9 à 4 arguments. 0 fonction ≥ 100 lignes.
- `swiftforge-layout` : `tree/builder.rs` (984, une fonction de 972 lignes)
  devient `tree/builder/` en six fichiers ; `build_box` fait 67 lignes, la plus
  grande fonction de la crate 69.
- `swiftforge-webapi` : `context/install.rs` 846 → 296 (`install_globals` 633 →
  61), `call_impl.rs` 583 → 31 plus `calls.rs`/`calls_read.rs`,
  `methods/` (`call_method` de 582 lignes ramené à un répartiteur),
  `props_get`/`props_set`/`get.rs` découpés par famille.
- `swiftforge-canvas` : `context.rs` 652 → 89, `webgl/mod.rs` 835 → 144, les
  tables de méthodes dans `context/` et `webgl/install/`.
- `swiftforge-display` : `emit_self` (365 lignes) dans `builder/self_paint.rs` ;
  `builder.rs` 634, `paint_context` de 7 à 5 arguments.
- `swiftforge-page` : `interactive/paint.rs` devient `paint/` (mod 424, plus
  `style`, `layout`, `display`, `patch`) ; `render` 47 lignes.
- `swiftforge-js` : builtins (`install_builtins`, `install_date`,
  `install_object` devient une liste d'installateurs), `exec.rs` et `eval.rs`
  dans `exec/` et `eval/`.

État mesuré : aucun fichier au-dessus de la limite d'un fichier (le plus gros
est `wasm/exec.rs`, 989 lignes), 8 fichiers entre 800 et 999 lignes, 92
fonctions encore au-delà du seuil de refonte forte (maximum `frames.rs::load_frame`,
439 lignes). Dette restante : `swiftforge-js` toujours au-dessus du plafond de
crate (ADR 0053), et `swiftforge-webapi` le frôle — chaque découpage y ajoute des
signatures, donc la prochaine étape est un vrai déplacement de famille.

Vérifié : `cargo test -p swiftforge-js -p swiftforge-js-syntax -p swiftforge-webapi
-p swiftforge-page -p swiftforge-css -p swiftforge-layout -p swiftforge-display
-p swiftforge-canvas -p swiftforge-renderer -p swiftforge-ffi --no-fail-fast`
→ 1379 tests passés. 4 échecs, tous dans `swiftforge-renderer` et hors de ce
découpage : `ffi_remote_links` (3 tests de lien en iframe isolée) et
`process_navigation::a_load_after_a_stop_still_paints`. Ils échouent de nouveau
à l'identique sur un second passage, sans qu'aucun corps de test ne diffère de
HEAD ; ils appartiennent au chantier d'annulation de chargement (ADR 0054).
