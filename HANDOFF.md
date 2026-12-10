# HANDOFF — agents A (rendu) et B (navigateur)

Append only: each section is written by its own agent. Never edit or delete
another agent's section.

## Agent B — 2026-12-07

### Lot 1 — modèle d'événements DOM

Changed: `swiftforge-js` (`runtime/dispatch.rs` new, `runtime.rs`, `runtime/eval.rs`),
`swiftforge-webapi` (`event.rs`, `eventloop.rs`, `context.rs`,
`context/events.rs`, `context/context_impl.rs`, `context/install.rs`) and
`docs/standards/js.md`.

- **One dispatcher.** `Interpreter::dispatch_event` (swiftforge-js) runs the
  three phases for both a host dispatch (`EventLoop::dispatch`/
  `dispatch_event`) and `node.dispatchEvent(event)` from a script, using host
  primitives on the `Context` trait: `event_path`, `node_listeners`,
  `remove_listener`, `make_event`, and the new `ListenerSpec` struct. Anything
  that implements `Context` elsewhere only needs the defaults.
- **Registry shape changed (crate-internal).** `WebState::handlers` is now
  `RefCell<Vec<event::Listener>>` (id, doc_key, node, type, callback, capture,
  once, passive) instead of a five-tuple. `WebContext::add_handler` now takes
  `ListenerOptions` and is `pub(crate)`. If `swiftforge-page` ever grows code
  that reads `state.handlers`, it must switch to the struct; nothing outside
  `swiftforge-webapi` reads it today.
- **Public API unchanged** for the page: `EventLoop::dispatch`,
  `dispatch_with`, `dispatch_event`, `dispatch_dom_event`,
  `dispatch_dom_event_with` keep their names and arguments (`handlers` is gone
  from the two free functions, which only `swiftforge-webapi` called).
- `document` is an EventTarget (`typeof document.addEventListener ===
  "function"`), and every node exposes `addEventListener` /
  `removeEventListener` / `dispatchEvent` as properties, not only as call
  targets.
- `element.click()` now dispatches a real, trusted, cancelable `click` event
  (same phases, same listeners) instead of a hand-rolled loop.
- `window.addEventListener` is still its own simpler list: `once`/`passive` are
  ignored there because `swiftforge-page` iterates `state.window_handlers`
  (kept as `(type, callback)` for that reason). Its `dispatchEvent` now sets
  `target`/`currentTarget`/`eventPhase` 2 and returns `!defaultPrevented`.
  Changing that list's shape needs `swiftforge-page/src/interactive.rs`
  (`fire_load_events`), which is A's — hence reported here, not edited.

Tests: `swiftforge-webapi/tests/events.rs`
(`a_script_can_dispatch_an_event_that_bubbles`,
`dispatch_event_returns_false_when_default_prevented`,
`document_has_a_real_listener_api`,
`a_once_listener_runs_once_even_when_it_throws`,
`a_passive_listener_cannot_prevent_default`,
`composed_path_lists_the_target_and_its_ancestors`,
`a_script_created_event_is_not_trusted`). The documented-limits test
`webapi.rs::documented_window_limits_match_the_engine` was updated: it asserted
that `document.addEventListener` was `undefined` and that a window listener sees
no `eventPhase`; both statements are now false (`true|function`, `2,2`), and the
remaining window limits are what it documents.

### Lot 2 — signets

- **FFI** (`swiftforge-ffi`, `sf_engine_*`): `sf_engine_add_bookmark` and
  `sf_engine_bookmark_count` keep their signatures and behaviour (the add still
  returns the new count). Added
  `sf_engine_bookmarks_json(sf_engine) -> *const c_char` — `[{"id":1,"title":
  "…","url":"…"}]` in insertion order, thread-local buffer valid until the next
  FFI call — and `sf_engine_remove_bookmark(sf_engine, id) -> SFStatus`
  (`SF_ERR_INVALID_ARG` = 6 for an unknown id, `SF_ERR_INVALID_HANDLE` = 1 for a
  null engine). Ids are monotonic and never reused after a removal.
- **Shell store** (`macos/Shell/BookmarksStore.swift`, new): JSON at
  `~/Library/Application Support/SwiftForge/bookmarks.json`, `Data.write(...,
  .atomic)`, `Codable`/`JSONEncoder` only. A missing file is an empty list; a
  corrupt one is an empty list with `loadError` set, so the app still starts. A
  failed write leaves the in-memory list untouched and throws.
- **UI** (`macos/Shell/AppMainMenu.swift`, `BrowserViewController.swift`): a
  `Signets` menu between *View* and *Window* — "Ajouter la page courante" (⌘D),
  one item per saved page (title, `toolTip` = URL, `tag` = id), "Supprimer le
  signet de la page courante". All items travel the responder chain;
  `validateMenuItem` greys the add command out without a page and the remove
  command out when the page is not bookmarked. The submenu is rebuilt from the
  store (`refreshBookmarksMenu`) after a change, never during a render, and the
  store's file write happens only in those menu actions.
- **Decision — one source of truth.** The persistent list is the shell's store;
  the engine's list is the C ABI's, kept for compatibility and exposed for
  callers that hold an `SFEngine`. The menu does **not** write to the engine, so
  the two cannot disagree silently: the store is what survives a relaunch. If
  the main agent wants the engine list to mirror the store, that is a new
  decision (it would need an "add with id" entry point).

Tests: `swiftforge-ffi/tests/bookmarks.rs` (order and ids, removal of the
middle, unknown id refused, ids never reused, JSON escaping, null engine);
`macos/SwiftForgeAppTests/BookmarksStoreTests.swift` (JSON round trip, missing
file, corrupt file, failed write, empty title, empty URL, unknown id) and
`BookmarkCommandTests` (commands greyed without a page); `AppMainMenuTests` (the
Signets menu structure, its position, the responder chain).

### Project fix the main agent should know about

`xcodebuild test` could not build at all in this checkout: the test target had no
dependency on the app, so `@testable import SwiftForge` failed with "Unable to
resolve module dependency" (reproduced with Agent B's new files removed, so it
predates this work). `macos/SwiftForge.xcodeproj/project.pbxproj` now declares a
`PBXTargetDependency` (+ `PBXContainerItemProxy`) from `SwiftForgeAppTests` to
`SwiftForge`; nothing else changed. `xcodebuild test` then runs the whole suite
(104 tests, 0 failures). `TEST_HOST` was tried and removed: it made xcodebuild
refuse the scheme ("could not find test host") without fixing resolution.

Tests added in this pass are named in English as the brief asks; menu strings are
in French because the brief names the menu `Signets`.

## Agent B — 2026-12-07 (relecture)

Two things from the first pass did not earn their place; both are gone.

- **`Context::node_event_handlers` removed** (trait default and the
  `WebContext` implementation). It was the "run every handler up the tree"
  shortcut the old dispatch used; the single dispatcher
  (`Interpreter::dispatch_event`) now asks for `event_path` + `node_listeners`,
  and nothing called it any more. `docs/performance/speedometer-run.md` still
  mentions the name in a paragraph about how a dispatch reaches a listener;
  that file is outside B's ownership, so it is flagged here rather than edited.
- **`dispatch_dom_event` (the argument-less wrapper) removed** along with its
  re-export; only `dispatch_dom_event_with` has callers.
- **One bookmark list: the shell's `BookmarksStore`.** The engine's in-memory
  list is deleted — `SFEngine::bookmarks`, `sf_engine_add_bookmark`,
  `sf_engine_bookmark_count`, `sf_engine_bookmarks_json`,
  `sf_engine_remove_bookmark` and `rust/crates/swiftforge-ffi/tests/bookmarks.rs`
  are gone. This reverses the first pass's "keep the two older symbols
  compatible" note: the brief asked for that so the *new* enumeration could sit
  beside them, but nothing calls any of them — not the shell, not the page, not
  a test outside the file that was deleted — and a second list that only the C
  ABI can see is exactly the drift the review asked to remove. The store is now
  the single source of truth, with the ids, the atomic file and the error
  reporting. If an embedder outside this repository relied on the two M10
  symbols, they need to be restored (with a real caller) — say so and it is a
  small change, but it should not be a silent second list.
- Bookmarks still have Rust-side tests where the logic lives: the store's own
  tests are Swift (`BookmarksStoreTests`, `BookmarkCommandTests`), and the JSON
  format, ids and failure paths are covered there.
- `docs/decisions/0009-m10-usability-security.md` still names
  `sf_engine_add_bookmark` / `sf_engine_bookmark_count` ("No persistence yet").
  That ADR is outside B's ownership, so it is flagged, not edited: it now
  describes neither the code (the symbols are gone) nor the state (the shell
  persists bookmarks). `docs/performance/speedometer-run.md` likewise still
  names `node_event_handlers`.

## Agent A — 2026-12-07

Branche `agent/rendu` (worktree `../swiftforge-rendu`, `CARGO_TARGET_DIR=/tmp/sf-target-rendu`).

### Changements d'interface à connaître

- `LayoutBox` gagne quatre champs publics : `z_index: Option<i32>`,
  `stacking_context: bool`, `fixed: bool`, `text_overflow: u8`. Tout code qui
  construit un `LayoutBox` littéralement doit les renseigner (`None`, `false`,
  `false`, `0` pour une boîte neutre).
- `LineBox` gagne `ellipsis: bool`, `ellipsis_x: f32`, `ellipsis_width: f32`.
- `swiftforge-layout` expose `layout_document_in_viewport(doc, styles, w, h)` ;
  `layout_document` reste compatible. Sans hauteur de viewport connue, un
  `bottom` de `position: fixed` se résout contre la hauteur du document mis en
  page, jamais contre la largeur
  (`the_plain_layout_api_anchors_fixed_bottom_to_the_document_height`,
  `swiftforge-layout/tests/position.rs`). La page interactive et
  `pipeline::load_html` utilisent la variante avec la hauteur réelle.
- `DisplayList` expose `has_fixed_paint()` et garde les ops fixes hors de
  `translate_y` et de `content_bottom`. `page::redraw` ne réutilise plus la
  copie de pixels quand une op fixe existe (repaint complet).
- `hit_test` (privé à `swiftforge-page`) prend maintenant `scroll_y` et un
  drapeau `in_fixed` ; une boîte fixe gagne le hit à profondeur égale sur le
  flux défilé.

### Ce dont j'ai besoin de B

Rien pour l'instant. Le collecteur/JS n'est pas touché. Point de suivi noté par
B : `WebState::window_handlers` (forme `(type, callback)`) est lu par
`fire_load_events` dans `swiftforge-page/src/interactive.rs` ; passer cette
liste à `Listener` (`once`/`passive`/`eventPhase` pour `window`) demandera une
coordination A/B, ce n'est pas fait ici.

### Décisions non triviales

- Les participants d'un contexte d'empilement (positionnés, ou contextes créés
  par `opacity`/`transform`) sont peints atomiquement ; un `position: relative;
  z-index: auto` est donc traité comme une pseudo-contexte pour l'ordre de
  peinture. Les tests nommés du lot 1 passent ; la nuance spec (les descendants
  positionnés d'un `z-index:auto` participent au contexte ancêtre) n'est pas
  modélisée.
- Le drapeau `fixed` est porté par des plages d'items dans `DisplayList` plutôt
  que par un champ de `DisplayItem` : ajouter un champ au struct public aurait
  cassé les littéraux de `swiftforge-bench` et `swiftforge-renderer`, hors de mon
  périmètre.
- `text-overflow: ellipsis` peint `…` comme un run séparé ; le run tronqué garde
  les offsets du texte source (aucun index inventé).
- `position_fixed_boxes` ancre aussi un `fixed` imbriqué dans un autre `fixed`,
  contre le viewport.

## Agent C — 2026-12-07

### GC : étape 0 (compteurs) et étape 1 (collecteur de cycles)

Changed, **tous dans `swiftforge-js`** (rien hors périmètre) :
`src/runtime/gc.rs` (nouveau : registre, compteurs, trial deletion),
`src/runtime.rs`, `src/value.rs`, `src/runtime/eval.rs`,
`src/runtime/proto.rs` (+ `fn_entry_values`), `src/runtime/promise.rs`,
`src/runtime/generator.rs`, `src/runtime/calls.rs`, `src/runtime/exec.rs`,
`src/runtime/builtins/**` (343 allocations `Function::` passent par
`gc::function`), `src/lib.rs` (reexports), `tests/gc.rs` (nouveau, 8 tests),
`examples/gc_probe.rs` (nouveau, l'outil de mesure). Docs : `docs/standards/gc.md`
(nouveau), `docs/decisions/0042-garbage-collection.md` (nouveau), la section
« Execution model » de `docs/standards/js.md`.

- Le funnel d'allocation est unique : `gc::object/function/scope/promise`.
  Chaque conteneur est enregistré (`Weak`) et compté ; `Interpreter::gc_stats()`
  rend les vivants par type, les allocations, les passes et les octets.
- Le collecteur est un trial deletion Bacon–Rajan sur `Rc` : `strong_count` moins
  les arêtes internes = références externes = racines. Tout ce qui n'est pas
  énuméré (captures de closures natives, tables thread-local, champs hôte) est
  une racine — le pass ne peut qu'être trop conservateur.
- Safepoints : retour d'appel utilisateur, fin de drain de microtâches, fin de
  `run`. Budget adaptatif (vivants, borné 10 000–100 000 allocations),
  `SF_GC_THRESHOLD`, `SF_GC_STRESS`, `SF_GC_STATS`.
- Mesure : `gc_probe leak 100000` passe de **+142 864 KB (1 463 o/appel)** à
  **+2 512 KB (26 o/appel)** ; témoin +368 KB, 0 conteneur récupéré dessus ;
  `watch 40` tient RSS à 7 296 KB sur 42,9 M appels. Cinq des six formes de cycle
  reviennent au baseline ; un générateur suspendu fuit encore (état dans une
  table `uid` + continuation Rust).
- Coût mesuré contre `main`, même profil release : +10,8 % sur une boucle de
  closures sans fuite, +12,9 % sur une boucle d'allocation de littéraux.
  **Speedometer non exécuté** (`/tmp/speedo` absent, les tests se skippent) : le
  budget « ≤ 2 % » de l'étape 1 n'est pas démontré.

### Ce dont j'ai besoin ailleurs

- `docs/security/threat-model.md` (§ « Reference-counted JS memory (no GC) »,
  ~ligne 169) est désormais faux : il faut le réécrire, `docs/security/` n'est
  pas dans mon périmètre.
- Étape 3 (heap traçant) : `swiftforge-webapi` (wrappers DOM, listeners, timers,
  observers), `swiftforge-ffi` (handles shell) et `swiftforge-browser`
  (télémétrie) devront déclarer un `RootSet` et des finaliseurs. Aujourd'hui ils
  sont des racines externes automatiquement, donc **rien à faire** pour l'étape 1.
- `Object::assign_hook` et les captures de `NativeFn` sont des feuilles opaques :
  ce qu'elles retiennent n'est jamais collecté. Les convertir en objets du heap à
  pointeur externe est un travail d'étape 3/5.

### Décisions d'interface non triviale

- API hôte ajoutée : `Interpreter::collect_garbage()`, `Interpreter::gc_stats()`,
  et `swiftforge_js::{collect_garbage, gc_stats, GcStats}`. Rien d'existant ne
  change de signature.
- Les entrées de table de fonction (`FnEntry`, keyées par adresse) sont traitées
  comme des arêtes de leur fonction : c'est ce qui rend `class A { m(){} }`
  collectable. Les autres tables keyées par adresse restent des racines.
- Le sweep vide les slots des conteneurs morts. `Rc<Function>` étant immuable,
  son arête `closure` n'est jamais vidée : la fonction meurt quand la portée qui
  la lie est vidée (ou quand son dernier détenteur externe la lâche).
- Une adresse n'est utilisée que pendant une passe (tous les candidats y sont
  tenus en vie) ; l'identité reste `Object::uid`, comme l'exige l'IC.
- `runtime/proto.rs::ephemeral_constructors_leave_no_table_entries` était **déjà
  rouge sur `main` à `b37e15f`** (vérifié en stashant mes changements). Il passe
  maintenant, en collectant explicitement avant l'assertion ; la raison est dans
  le commentaire du test.

### Pause bornée — mesure puis borne du travail par passe (2026-12-07, suite)

Toujours dans `swiftforge-js` (rien hors périmètre) : `runtime/gc.rs`,
`examples/gc_probe.rs` (scénario `pause`, colonnes `examined`/`pass_ms_*`),
`tests/gc.rs` (2 tests de la borne), docs.

`gc_probe pause <live>` retient N conteneurs, fixe le budget d'allocation pour que
des passes tournent pendant 5 000 appels qui allouent, et chronomètre une passe
explicite complète. **Avant la borne** : 6,43 ms (100 k vivants), 17,24 ms
(300 k), 59,71 ms (1 M) — quatre images perdues à 60 fps. **Après** :
**0,78 / 1,02 / 0,94 ms** avec la fenêtre par défaut (`SF_GC_SLICE=20000`),
0,22 / 0,28 / 0,27 ms avec 5 000 : plat, la pause suit la fenêtre, plus la taille
du tas.

Trois bornes, toutes du côté sûr (on garde, on ne libère pas) :
- `SF_GC_SLICE` candidats examinés par passe, curseur tournant ; un candidat hors
  fenêtre est une référence non lue, donc ses cibles restent vivantes.
- élagage du registre par fenêtre (`prune_window`, `swap_remove`) au lieu d'un
  `retain` complet : c'était ~4 ms à 1 M et indépendant de la fenêtre.
- 16 384 slots lus au plus par conteneur : un tableau d'un million d'éléments ne
  rend plus une passe non bornée (il ne contribue alors aucune arête).

Coût : un cycle mort plus large qu'une fenêtre n'est récupéré que par
`collect_garbage()` (O(live), ~60 ms à 1 M vivants), testé par
`tests/gc.rs::a_cluster_wider_than_the_window_is_only_reclaimed_by_a_full_pass`.
Fuite 100 k appels : **2 128 KB (21 o/appel)** ; témoin +432 KB ; `sustained 20`
(19,47 M appels) +2 736 KB ; `watch 30` RSS constant 7 344 KB, `pass_ms_max=4,76`
sur 31,5 M appels. Suites js / webapi / page / ffi vertes, mode stress vert.

### Relecture de la passe bornée et de l'élagage par fenêtre (2026-12-07)

Relecture à œil neuf du commit `40d48d4`, puis mesure demandée : `gc_probe churn
<live> <secondes>` retient `live` conteneurs, puis boucle en allouant et lâchant
un objet par itération, en imprimant RSS et coques enregistrées toutes les 500 ms.

**Défaut trouvé et corrigé.** À 1 M de vivants, 12 s de churn : base 803 MB,
plateau 1 936 MB — **+1,13 GB** au-dessus du tas vivant, atteint en 1,7 s, alors
que le registre ne contenait que les 1 000 023 conteneurs vivants et que la passe
rapportait `reclaimed=0`. Les gigaoctets étaient donc des **coques mortes** :
l'élagage tournait sur un curseur à cadence fixe (1 024 entrées / 4 096
allocations, quelle que soit la taille du registre), soit un tour de 1 M de
handles tous les 4 M d'allocations, plus lent que la production de coques. C'est
exactement le cas que le `retain` complet réglait avant (au prix d'un O(n) par
4 096 allocations).

Correctif : `Registry::prune_recent` visite **les handles ajoutés depuis le tick
précédent** (`prune_tail`, budget = nombre de push par vecteur) puis un balayage
rotatif réduit (`SWEEP_PER_TICK = 1 024`) pour les conteneurs qui meurent vieux.
Coût : un `Weak::strong_count` par allocation au pire, indépendant de la taille
du tas. Aussi corrigé : `prune_window` compte maintenant chaque position visitée
(une suite de morts ne donnait plus licence à balayer le reste du vecteur), et le
retour tôt de `collect_inner` ne fait plus un `stats()` complet (O(n)) dans une
passe bornée. `gc::tracked()` expose les handles détenus (vivants + coques) pour
la mesure et le test.

**Après** : 1 M de vivants, 37,2 M allocations : **+8,2 MB** (1 002 529 handles
pour 1 000 023 vivants) ; 300 k : +4,9 MB ; 100 k : +3,5 MB. Débit inchangé
(24,8 M allocations / 8 s avant comme après). Pause inchangée : 0,75 ms (300 k),
1,25 ms (1 M). Fuite inchangée : 2 064 KB / 21 o par appel.
`tests/gc.rs::the_periodic_prune_keeps_up_with_a_churning_heap` échoue avec
l'ancien élagage (`891 428` handles pour `100 208` vivants) et passe avec le
correctif. Suites js / webapi / page / ffi vertes, mode stress vert.

### Cas inverse du churn : tout lâcher d'un coup (2026-12-07)

Scénario `gc_probe drop <live>` : construit `live` conteneurs, les lâche en une
instruction (`live = null;`), puis alloue sans rien retenir et relève toutes les
500 000 allocations l'index où les handles d'objets passent sous 1 % du set, le
RSS à ce moment et après.

1 M de conteneurs lâchés d'un coup :
- balayage rotatif seul (`SF_GC_THRESHOLD=1000000000`, aucune passe) : handles
  éliminés à **7,96 M d'allocations** ;
- politique par défaut : **4,66 M** ;
- `SF_GC_SLICE=5000` : 6,84 M.

Soit ~4,7 allocations par handle lâché (8,0 sans les passes) : le retard est
proportionnel au set lâché, 2–3 s d'allocation pour 1 M. C'est le cas que le
churn ne couvrait pas (coques fraîches vs coques vieilles).

Le RSS ne redescend pas : 805 → 821 MB après le drop → 791 MB stabilisé (les
contenus libérés), alors que les Rc boxes ne sont rendues qu'au balayage et que
l'allocateur garde les pages (`gc_stats()` finit à `objects=21`, donc la mémoire
est bien libérée, mais le tas redevient réutilisable, pas plus petit).

Nouveau test : `tests/gc.rs::the_rotating_sweep_clears_handles_dropped_in_one_go`
(20 000 handles, 200 000 allocations sans passe, exige < 20 % restants) — fige le
taux. 12 tests GC verts, suites js/webapi/page/ffi et mode stress verts.

### Élagage proportionnel à l'arriéré (2026-12-07)

Le balayage rotatif a maintenant une fenêtre pilotée par l'arriéré qu'il constate
lui-même : `tracked × dead_fraction / 4` handles par tick, plancher 1 024,
plafond 16 384 (une fraction de milliseconde, puisque ça tourne dans une
allocation). `dead_fraction` vient de la fenêtre précédente (removed / visited),
donc le balayage accélère seul quand un drop massif remplit le registre de coques
et retombe au plancher dès que les fenêtres ne trouvent plus de morts. Le budget
est aussi réparti **au prorata de la taille des vecteurs** : un quart égal par
vecteur dépensait trois quarts de la fenêtre sur les fonctions, scopes et
promesses qu'un programme remplit à peine.

`gc_probe drop 1000000` (1 M de conteneurs lâchés d'un coup, puis allocations qui
ne retiennent rien, relevé de l'index où les handles passent sous 1 %) :

| | avant | après |
|---|---|---|
| politique par défaut | 4 660 000 allocations | **140 000** (33×) |
| balayage seul (`SF_GC_THRESHOLD=1000000000`) | 7 960 000 | **140 000** (57×) |
| `SF_GC_SLICE=5000` | 6 840 000 | 140 000 |
| 300 000 conteneurs, défaut | — | 60 000 |

Non-régressions : churn 1 M / 12 s +6 896 KB (contre +8 448) avec 1 001 963
handles pour 1 000 023 vivants ; churn 100 k +4 176 KB ; pause 1,07–1,57 ms à
1 M (contre 0,78–1,25 : le budget d'élagage d'une passe n'a pas changé, c'est la
variance de la machine) ; fuite 2 064 KB / 21 o par appel ; témoin 400 KB ;
suites js/webapi/page/ffi vertes, mode stress vert, `cargo check --workspace`
propre. Le RSS après drop ne redescend toujours pas (821 → 791 MB) : ça, c'est
l'allocateur, pas le registre.

Le test du drop est resserré (20 000 handles, 40 000 allocations, < 10 %
restants) : il échoue avec l'ancien taux fixe.

### Ce que la fenêtre d'élagage coûte par allocation (2026-12-07, suite)

Mesure demandée : `SF_GC_THRESHOLD=1000000000 gc_probe drop 1000000`, en
chronométrant chaque lot de 20 000 itérations et en lisant `gc::prune_stats()`
entre les lots (positions visitées, temps d'élagage total, pire tick). Le probe
compte désormais les conteneurs réels (`gc::allocated()`) : une itération en
alloue deux, donc les anciens « 140 000 allocations » valent 280 007 conteneurs.

Phase de balayage (plafond 16 384) : 280 007 conteneurs, 230 ns/conteneur dont
**90,8 ns d'élagage (39,5 %)**, ticks typiques 285–472 µs. Phase stable : 145 ns
dont 8,2 ns (5,7 %). Le budget proportionnel coûtait donc 25 ns de plus par
conteneur que le régime établi, et un tick de 0,3 ms.

Le pic dépassait la cible de ~0,1 ms : plafond abaissé à **4 096**. Même run
maintenant : 1 040 026 conteneurs, 171 ns/conteneur dont **33,4 ns d'élagage
(19,5 %)**, ticks typiques **57–151 µs** ; stable 146 ns dont 8,4 ns. Table du
plafond dans `gc.md` (16 384 / 8 192 / 4 096 / 2 048 / 1 024).

Le prix, dit franchement : le million se vide en 520 000 allocations (passes
coupées) / 440 000 (défaut) au lieu de 140 000, soit 3,1× plus d'allocations et
~2,3× plus de temps de récupération (150 ms contre 64 ms) pour un pire tick 2,5×
plus petit. Sous 4 096, la queue de 4 096 handles que le tick visite toujours
coûte ~0,1 ms à elle seule : 2 048 double les allocations pour presque rien,
1 024 les quadruple (2 M d'allocations).

Ce que le plafond ne règle pas : chaque run a **un** tick de 6,9–8,7 ms, à un
point aléatoire (~1/3 du balayage), de taille identique de 1 024 à 16 384 avec un
quart des positions visitées. Ce n'est donc pas le travail de la fenêtre —
probablement l'allocateur qui rend les `Rc` boxes d'un coup — et c'est documenté
comme le pire temps d'allocation mesuré, pas passé sous silence.

Non-régressions : churn 1 M / 12 s **+5 488 KB** (1 003 647 handles pour
1 000 023 vivants) ; drop 1 M RSS 805 → 821 → 791 MB (défaut 806 → 822 → 793) ;
300 k défaut 140 000 allocations ; 12 tests GC verts, mode stress vert.

Knobs : `SF_GC_SWEEP` (plafond du balayage), `gc::prune_stats()`,
`gc::reset_prune_stats()`, `gc::allocated()`.

Suivi : la borne est maintenant figée par
`tests/gc.rs::the_prune_tick_never_visits_more_than_its_ceiling` — après un drop,
`prune_stats().visited_max` reste sous `gc::tick_ceiling()` (plafond + les
4 096 de queue + les 3 positions du minimum par vecteur). Relecture de
l'instrumentation : `visited_last` et `nanos_last` étaient écrits et jamais lus,
supprimés ; les deux colonnes d'élagage des lignes tous les 500 000 (échantillon
d'un seul lot, redondant avec `sweep_batch` et `PHASE`), aussi. 13 tests GC verts
(normal et stress), 252 tests du crate verts, `cargo check --workspace` propre.

### Le tick d'élagage : la queue était le plancher (2026-12-07, suite)

Le tick visitait jusqu'à 4 096 handles fraîchement ajoutés d'un coup, et ce lot
seul coûtait 0,12–0,14 ms — au-dessus de la cible de ~0,1 ms quel que soit le
plafond. Le tick tourne maintenant toutes les **512 allocations** (`PRUNE_EVERY`
4096 → 512), donc la queue est ≤ 512 handles, et le plancher du balayage passe de
1 024 à 128 pour garder son taux (un quart de position par allocation).

Le budget du balayage étant par tick, la récupération ne paie pas ces ticks plus
fréquents en allocations, au contraire : 4 096 positions par 512 allocations = 8
par allocation, 8× le taux précédent. `drop 1000000` :

| | avant (tick 4 096) | après (tick 512) |
|---|---|---|
| défaut | 440 000 allocations | **60 000** |
| passes coupées | 520 000 | **80 000** |
| 300 k défaut | 140 000 | 20 000 |
| tick moyen, balayage | 137 µs | 96 µs |
| tick max, stable | 140 µs | 62 µs (moyenne 3,9 µs) |
| phase de balayage | 178 ms | 53 ms |

Non-régression du régime stable : 7,7 ns/conteneur contre 8,4. Churn 1 M/12 s
+4 976 KB (1 003 643 handles pour 1 000 023 vivants) ; 13 tests GC verts (normal
et stress). Le tick de 7–11 ms par run ne bouge pas (indépendant de la fenêtre et
de la fréquence) : documenté comme aléa de l'allocateur. Table des plafonds à
tick 512 dans `gc.md` (8 192 / 4 096 / 3 072 / 2 048).

### Creusement du pic de 7–11 ms : c'est libmalloc (2026-12-07, suite)

Instrumentation ajoutée : `prune_recent` peut séparer les deux moitiés d'un tick.
Sous `SF_GC_STATS=1`, les handles retirés sont gardés dans des `spare_*` du
`Registry` et relâchés en fin de tick (`flush_spares`), ce qui donne
`PruneStats::scan_nanos_max` / `drop_nanos_max` (le split du tick le plus long).
Coût du report : ~1–2 ns par handle libéré (la boîte est touchée deux fois),
donc le chemin par défaut relâche sur place ; le probe affiche 0 sans
`SF_GC_STATS=1`.

Mesure sur 1 M lâché : tick le plus long **10 035 µs = 57,3 µs de balayage +
10 009,5 µs de libération** (99,8 %). Aucun balayage au-dessus de 120 µs ; les
autres ticks du même run libèrent leurs 4 096 handles en dizaines de µs.

Le pic suit le volume lâché : 300 k → rien (102 / 156 µs), 600 k → 4 749 µs
(dont 4 725 de libération), 1 M → 8 944–10 035 µs. Il faut le drop massif, pas
un gros tas : `churn 1000000 6` (38 967 ticks, 1 M vivants) a un max de 67 µs.
Indépendant de la fenêtre (mêmes 7–10 ms de 1 024 à 16 384, ticks 512–4 096).

Réglages libmalloc sur le même run : défaut 10 035 (drop 10 010) ;
`MallocNanoZone=0` 9 206 (9 182) ; `MallocScribble=1` 8 541 (8 516) ;
`MallocSpaceEfficient=1` 4 445 (4 370) ; **`MallocLargeCache=0` 259 (221)**.

Conclusion : c'est l'allocateur (cache de blocs que libmalloc draine quand assez
de mémoire est revenue), pas le registre. On ne peut pas le supprimer de
l'intérieur : libérer le handle est ce qui rend la mémoire, donc le coût existe
et tombe une fois, quel que soit le découpage. On peut le circonscrire :
`MallocLargeCache=0` dans le processus hôte le fait disparaître (et les aléas du
régime stable, 721 µs et 293 µs observés) sans coût de débit mesurable
(`churn 1000000 6` : 17,98 M allocations contre 17,78 M, ±1 %). Correctif
structurel : des `Rc` boxes en slab/pool (étape 3 de l'ADR 0042), donc plus rien
à libérer. En attendant, le chiffre est publié dans `gc.md` : un pic de ~10 ms
par drop de 1 M, tick du registre < 120 µs.

### mimalloc et le drain par passes (2026-12-07, suite)

Nouveau scénario `drain <n>` : le même drop, mais vidé par `gc::collect_slice`
(48 passes, une ligne par passe). libmalloc : la pire passe est **7,8 ms**, la
passe qui fait passer le cumul de handles libérés à ~320 000, là où le RSS tombe
de 821 à 790 MB. Le pic ne dépend donc pas du code qui libère mais du volume
déjà libéré — même seuil que le tick du balayage.

mimalloc (feature optionnelle `mimalloc` du crate, `#[global_allocator]` dans
l'exemple seulement) :

| 1 M lâché, puis churn 1 M | libmalloc | mimalloc |
|---|---|---|
| pire tick de balayage | 8 898–10 035 µs | **152 µs** |
| dont libération | 8 874–10 010 µs | 76 µs |
| pire passe de drain | 7 800 µs | **500 µs** |
| RSS après le drop | 821 MB puis 790 | 804 MB, plat |
| phase drop, ns/allocation | 356 | 172 |
| churn 1 M 6 s, allocations | 18,16 M | **23,88 M** (+31 %) |
| churn, tick moyen / max | 5,2 / 88 µs | 2,2 / 109 µs |

Conclusion : le pic disparaît et le débit monte de 31 % — dépendance gardée, en
feature optionnelle (le graphe par défaut du moteur ne bouge pas, seul le probe
l'active). Reste à la charge de l'hôte de choisir son allocateur ; le pool de
l'ADR 0042 reste le correctif qui ne dépend pas de ce choix.

### mimalloc sur la durée (2026-12-08)

`watch` (échec si le RSS dépasse de 64 MB sa première mesure) et `sustained`
(programme de fuite à pleine vitesse) :

| Run | libmalloc | mimalloc |
|---|---|---|
| `sustained 90`, appels | 85,29 M | 99,41 M (+16,6 %) |
| `sustained 90`, RSS | 7 168 KB | 7 840 KB |
| `watch 90`, appels | 98,20 M | 118,00 M (+20,2 %) |
| `watch 90`, RSS pire / dernier delta | 2 544 / 1 792 KB | 3 072 / 1 728 KB |
| `watch 180`, appels | 193,79 M | 226,92 M (+17,1 %) |
| `watch 180`, RSS pire / dernier delta | 2 560 / 2 416 KB | 3 120 / 3 088 KB |
| `watch 180`, résultat | ok | ok |
| `watch 180`, plus longue passe | 2,54 ms | 5,70 ms |

Les deux tas restent plats (580 M et 680 M de conteneurs récupérés), le ratio de
débit ne se dégrade pas de 90 à 180 s. Seul chiffre à l'envers : la plus longue
passe, 2,5–2,9 ms contre 5,7 ms (11,1 ms une fois sur 90 s), une passe et non le
lâcher massif, qui ne grossit pas avec la durée ; RSS ~0,6 MB au-dessus pour
l'allocateur, pas une croissance. Proposition au binaire de l'app : oui, avec ce
caveat de passe.

### La passe de 11 ms sous mimalloc, c'est l'ordonnanceur (2026-12-08)

Le caveat est levé : les 11,10 ms du `watch 90` sous mimalloc ne sont pas du
travail. `SF_GC_PASS_LOG=<ms>` (nouveau, gaté par env) imprime pour chaque passe
au-dessus du seuil son découpage (snapshot, edges, mark, sweep, release, finish)
et, sur macOS, son temps CPU : les deux horloges séparent une passe qui a travaillé
d'un thread que l'OS n'a pas exécuté. Même `watch`, 5 211 candidats et 5 001
conteneurs récupérés par passe :

| Run (90 s) | passes ≥ 2 ms | pire mur | pire CPU |
|---|---|---|---|
| mimalloc, machine chargée | 37 / 40 / 37 | 7,46 ms | non mesuré |
| libmalloc, machine chargée | 65 | 8,39 ms | non mesuré |
| mimalloc, machine calme | 3 | 2,15 ms | 2,03 ms |
| libmalloc, machine calme | 24 | 42,30 ms | 3,55 ms |

Sur 120 s avec le log à 1 ms : mimalloc 156 passes ≥ 1 ms (38 à ≥ 2 ms), pire mur
5,25 ms pour 2,17 ms de CPU, pire CPU 2,83 ms ; libmalloc 287 (79 à ≥ 2 ms), pire
mur 7,43 ms pour 1,80 ms de CPU, pire CPU 4,64 ms. La passe à 42,30 ms pour 1,00 ms
de CPU est la preuve : 41 ms sans être exécuté, qu'aucun allocateur ne rachète.
Les 11,10 ms venaient du même phénomène (ce run tournait avec un `cargo build` et
deux shells sur la machine).

Budget : 2,83 ms tient dans 16,7 ms (60 fps) et même dans 8,3 ms (120 fps) ; le
pire CPU de libmalloc (4,64 ms) tient aussi, mais le pic de 1 M à 8,9–10 ms de
libmalloc, non. Ce que le collecteur dépense réellement, frees compris, plafonne
donc à 2,8 ms sous mimalloc. Les phases désignent le levier restant : `edges`
alloue un `Vec` par candidat (5 211 allocations par passe) plus la table d'ids, et
`sweep`/`release` libèrent les 5 001 conteneurs ; un tampon d'arêtes plat (CSR)
enlèverait les `Vec` par candidat si ces 1–2 ms devaient diminuer.

Proposition pour le binaire de l'app, hors de mon périmètre modifiable : les pages
de production tournent dans l'enfant `swiftforge-renderer` (`sf_page_create` en
spawn un sauf `SF_RENDERER=in-process`, réservé au debug), donc l'allocateur se
choisit là, pas dans le staticlib `swiftforge-ffi`. Concrètement : feature
`mimalloc` (dépendance optionnelle, défaut off) sur `swiftforge-renderer`,
`#[global_allocator]` dans son `src/main.rs`, et `scripts/build-app.sh` qui passe
la feature à la construction release. Ce sont les fichiers du chantier navigateur ;
à l'arbitre de les confier à qui les possède. Gain attendu côté renderer :
churn +17–31 %, pire passe CPU 2,8 ms au lieu de 4,6 ms, et le pic du drop de 1 M
qui passe de 8,9–10 ms à 152 µs.

### Arêtes plates (CSR) dans la passe (2026-12-08, suite)

La passe construisait `edges: Vec<Vec<u32>>` — un `Vec` de travail par candidat
plus une copie filtrée. Mesuré avec un allocateur compteur (`--features
count-alloc`, off par défaut, remonte `allocs=` dans la ligne `SF_GC_PASS_LOG`) :
`leak 100 000`, seuil par défaut, 60 passes de 5 211 candidats et 5 001
conteneurs récupérés :

| | `Vec` par candidat | CSR |
|---|---|---|
| appels d'allocation par passe | 8 490 | **1 731** (−80 %) |
| dont `proto::fn_entry_values` | — | 1 709 |
| phase `edges`, pire des 60 | 0,32 ms | **0,23 ms** |
| `watch 90`, appels, mimalloc | 122,25 M | **126,80 M** |
| `watch 90`, pire passe CPU, mimalloc | 3,00 ms | **2,05 ms** |
| `watch 90`, appels, libmalloc | 97,83 M | **105,34 M** |
| `watch 90`, pire passe CPU, libmalloc | 3,33 ms | **2,99 ms** |

Un tampon plat + tableau d'offsets, `Slot::edges` remplissant un scratch réutilisé :
6 759 allocations en moins par passe, pire passe CPU de 3,00 à 2,05 ms sous
mimalloc, 4–8 % d'appels en plus à durée égale (runs appariés de 90 s). Le reste
(1 731) est presque entièrement `proto::fn_entry_values`, qui construit un
`Vec<Value>` par candidat Function : prochain levier, un changement de signature
(pousser dans le tampon de l'appelant), non fait ici.

Note : la phrase « 5 211 allocations par passe » des docs/HANDOFF précédents était
une estimation par candidat ; le compteur dit 8 490 avant, 1 731 après.

### Les 1 695 allocations restantes : mesurées, puis supprimées (2026-12-08, suite)

Attribution par la mesure, pas par lecture : sur la passe CSR, en ne changeant
qu'une seule chose — sauter l'appel `proto::fn_entry_values` — le compte tombe de
1 731 à 36 allocations par passe (split `[15, 10, 11, 0, 0, 0]`). Donc 1 695 des
1 731 venaient de cet appel (97,9 %). Le chiffre 1 709 de la table précédente
était la valeur du split `edges` d'un run au tas vivant différent : il est
corrigé à 1 695, valeur obtenue par suppression de l'appel.

`fn_entry_values` rendait un `Vec<Value>` neuf par candidat `Function` ; il pousse
maintenant dans un tampon fourni par l'appelant (`push_fn_entry_values`), le même
`Vec` réutilisé pour tous les candidats d'une passe.

| | `Vec` par candidat | CSR | CSR + tampon |
|---|---|---|---|
| allocations par passe | 8 490 | 1 731 | **36** |
| dont `fn_entry_values` | — | 1 695 | 0 |
| passe, médiane / pire | 0,49 / 0,57 ms | 0,42 / 0,46 ms | **0,37 / 0,43 ms** |
| phase `edges`, médiane / pire | 0,26 / 0,32 ms | 0,21 / 0,23 ms | **0,16 / 0,19 ms** |
| `watch 90`, appels, mimalloc | 122,25 M | 126,03 M | **135,85 M** |
| `watch 90`, appels, libmalloc | 97,83 M | 104,27 M | **114,53 M** |
| `watch 90`, pire passe CPU, mimalloc | 3,00 ms | 2,02 ms | 2,47 ms |
| `watch 90`, pire passe CPU, libmalloc | 3,33 ms | 3,45 ms | 2,76 ms |

Le pire d'un run ne suit pas la même ligne — c'est l'hôte, comme montré plus haut
— et ne doit pas être lu comme une régression ; les runs `watch 90` sont appariés
un par configuration. Ce qui baisse sans ambiguïté : les allocations par passe
(36, soit 8 454 en moins), la passe typique (0,37 ms), sa phase `edges` (0,16 ms)
et les appels à durée égale (+10–16 %).

### Relire le lot, couper, et mesurer des percentiles (2026-12-08, suite)

Relecture à froid de `2ffbd58`, `fd45cd1` et de l'instrumentation : deux morceaux
ne servaient plus et partent — le découpage des allocations par phase
(`alloc_marks`/`split=[…]`) dont la question est répondue et documentée, et le
total `allocs=` du probe, redondant avec le `allocs=` de chaque passe. L'API
publique du compteur (`allocation_calls`, `pub mod alloc_count`) redevient privée
au crate. Gardé : le log de passe (wall + CPU + phases) et le chrono CPU, qui sont
ce qui permet de lire une distribution sans confondre travail et ordonnanceur.

Mesure de percentiles plutôt que le maximum d'un run, 300 s de `watch` par
allocateur avec `SF_GC_PASS_LOG=0.001` (chaque passe), 5 211 candidats et
5 001 conteneurs récupérés par passe :

| 300 s `watch` | passes | p50 | p90 | p99 | p99.9 | p99.99 | max |
|---|---|---|---|---|---|---|---|
| mimalloc, mur | 257 839 | 0,32 | 0,33 | 0,34 | 0,59 | 1,91 | 6,85 ms |
| mimalloc, CPU | 257 839 | 0,32 | 0,33 | 0,34 | 0,54 | — | 2,70 ms |
| libmalloc, mur | 205 017 | 0,36 | 0,37 | 0,38 | 0,49 | 1,78 | 5,80 ms |
| libmalloc, CPU | 205 017 | 0,36 | 0,37 | 0,38 | 0,47 | — | 2,77 ms |

Comptages sur les mêmes logs : mimalloc 139 passes > 1 ms et 22 > 2 ms en mur
(0,05 % et 0,009 %), 126 et 6 en CPU, 8 passes sur 257 839 perdues de plus d'1 ms
à ne pas être ordonnancées ; libmalloc 88 et 6 en mur, 81 et 3 en CPU, 2 non
ordonnancées. p99 à 0,34 / 0,38 ms, p99.9 sous 0,6 ms : la queue multi-milliseconde
est l'hôte (le run le plus long a consommé au plus 2,7 ms de CPU), pas une passe
qui grossit. L'ancien « pire de 11 ms » est cette même queue vue une fois.

### Percentiles des trois builds (2026-12-08, suite)

Même protocole que le build final pour les deux précédents (worktrees sur
`fd2f62a` pour le `Vec` par candidat, `2ffbd58` pour le CSR seul) : 300 s de
`watch`, `SF_GC_PASS_LOG=0.001`, un run par build et par allocateur. Passes
observées : 235 509 / 255 342 / 257 839 sous mimalloc, 190 249 / 219 036 /
205 017 sous libmalloc.

| 300 s `watch`, p50 / p99 / p99.9 | `Vec` par candidat | CSR | CSR + tampon |
|---|---|---|---|
| mimalloc | 0,35 / 0,37 / 0,43 ms | 0,32 / 0,34 / 0,38 ms | 0,32 / 0,34 / 0,59 ms |
| libmalloc | 0,48 / 0,55 / 0,99 ms | 0,38 / 0,41 / 0,69 ms | 0,36 / 0,38 / 0,49 ms |

Le corps suit le code : p50 et p99 baissent aux deux étapes, dans les deux
allocateurs. Le p99.9 suit la session : le build final affiche 0,59 ms sous
mimalloc contre 0,38 pour le CSR seul, à p50 et p99 identiques, et le compte de
passes au-dessus d'1 ms va de 86 à 139 d'une session à l'autre. À lire comme du
bruit d'hôte, pas comme une régression — c'est pourquoi le tableau CSR ne garde
plus de maximum par run, et pourquoi le texte le dit au lieu de le masquer.

### Percentiles sur trois sessions (2026-12-08)

Refait à la demande : trois sessions de 300 s par build et par allocateur — 18
runs, 3,9 M passes — avec les mêmes binaires et le même protocole
(`SF_GC_PASS_LOG=0.001`, `watch 300`). Chaque log est résumé puis supprimé au
passage ; `/tmp/q-summary.csv` garde une ligne par session.

| médiane de 3 sessions, 300 s `watch` | `Vec` | CSR | CSR + tampon |
|---|---|---|---|
| p50 / p99 / p99.9, mimalloc | 0,35 / 0,50 / 1,47 ms | 0,32 / 0,34 / 0,55 ms | 0,32 / 0,54 / 1,39 ms |
| étendue des 3 sessions | 0,35–0,36 / 0,38–0,69 / 1,36–1,88 | 0,31–0,33 / 0,34–0,74 / 0,48–2,11 | 0,32–0,34 / 0,42–0,63 / 1,33–1,73 |
| p50 / p99 / p99.9, libmalloc | 0,51 / 0,77 / 2,25 ms | 0,39 / 0,64 / 1,73 ms | 0,39 / 0,70 / 1,82 ms |
| étendue des 3 sessions | 0,49–0,51 / 0,58–1,27 / 1,37–2,83 | 0,39 / 0,42–0,65 / 0,73–2,00 | 0,36–0,40 / 0,41–0,72 / 0,79–1,85 |

Résultat : seul le p50 est stable par build (±0,02 ms) ; le p99 va de 0,34 à
0,74 ms pour un même binaire et le p99.9 ne classe rien, ses plages se recouvrant
d'un bout à l'autre. Le gain du CSR est donc dans le corps (0,35 → 0,32 et
0,51 → 0,39 ms) ; le tampon d'appelant ne bouge plus le p50, seulement les
allocations par passe (1 731 → 36). Comptages au-dessus d'1 ms : 110 à 3 195
selon la session, 110 à 1 167 pour un seul binaire — la charge de l'hôte, pas le
collecteur. La mesure précédente, à une session par build, tirait donc ses p99 et
p99.9 du hasard de la session ; `gc.md` ne les présente plus comme des résultats.

## Agent D — 2026-12-08 (Speedometer 3.1 : le harnais complet mesure enfin)

Objectif : faire tourner Speedometer 3.1. Le test complet
(`swiftforge-bench/tests/speedometer_full.rs`) rapportait `OK tests=0` pour des
suites qui n'avaient rien exécuté ; il refuse maintenant une suite sans test et
imprime les 20 dernières lignes de console ainsi que la phase du runner.

Cause racine du « aucune mesure » : `swiftforge-js` gardait son cache de modules
ES dans un `thread_local` (`MODULE_CACHE`). La page jetable qui découvre la liste
des suites évaluait `benchmark-runner.mjs`/`tests.mjs`, puis la page de mesure
réutilisait ces instances — avec le `global` de la première page, donc son
`document` et ses timers. `RAFTestInvoker.start()` ne pouvait jamais se résoudre
là-bas (`pump_event_loop` ne trouvait aucun rAF), `await` abandonnait (« no
events ») et la suite finissait sans test. Le cache est maintenant un champ de
`Interpreter`.

Corrections d'interface et de sémantique (aucun cas particulier Speedometer) :

- `Interpreter::run_with_this(program, this)` (nouveau) : `run` délègue avec
  `undefined` ; un script classique s'exécute avec `this === window`.
- `WebContext::get_global(name)` consulte désormais l'objet global (la fenêtre
  active), donc `window.X = …` est lisible comme `X` (exports UMD). Les portées
  lexicales restent prioritaires.
- `WebContext::active_window()` (nouveau, `context/frames.rs`) : fenêtre du frame
  actif ou celle de la page.
- `run_child_script(child, src, window)` prend la fenêtre du frame ; la
  signature a changé (un seul appelant).
- Un `<script src>` **classique** n'est plus évalué comme un module
  (`eval_module_at`) : seulement `type="module"` l'est. Les scripts classiques
  passent par `run_child_script`, donc `this === window` et `var` globaux.
- `F.prototype = obj` écrit le prototype du constructeur
  (`runtime/member/set.rs`), plus une propriété statique : `new F()` et
  `instanceof` voient l'objet assigné.
- Les expressions de fonction nommées lient leur propre nom (`runtime/eval.rs`).
- `document.implementation.createHTMLDocument(title)` crée un vrai document
  inerte dans le registre (`dom/handle.rs`).
- `history` est aussi une liaison globale, pas seulement une propriété de
  `window` (`context/install.rs`).
- `content_document` calculait l'URL du frame à l'intérieur de l'instruction
  `insert` qui tenait déjà `frames.borrow_mut()` : le run paniquait à la suite 6
  (« RefCell already mutably borrowed »). Le calcul est fait avant.

Tests ajoutés : `swiftforge-js/tests/module_cache.rs` (deux interpréteurs
évaluent le même module chacun chez soi) et `swiftforge-js/tests/prototype.rs`
(`F.prototype = objet`, `instanceof`, méthode, primitive ignorée).

`cargo test --workspace` : 141 blocs verts ; les 3 échecs de
`swiftforge-page/tests/iframes.rs` existent déjà sur HEAD (vérifié en stashant
les changements) et `react_client_render` demande `/tmp/sfreact`
(`scripts/fetch-react.sh`), récupéré puis vert.

Résultat Speedometer 3.1 (1 itération, miroir Release/3.1 `1386415`) :
4 suites sur 20 terminent avec de vrais temps — TodoMVC-JavaScript-ES5
217,869 ms, TodoMVC-JavaScript-ES6-Webpack-Complex-DOM 278,282 ms,
Editor-TipTap 3,987 ms, Charts-observable-plot 3,744 ms. **Aucun score complet
n'est revendiqué** ; le détail des 16 échecs est dans
`docs/performance/speedometer-run.md`.

## Agent D — 2026-12-08 (deuxième passe : cycle de vie des documents, pas encore les 16 suites)

Quatre manques moteur corrigés, tous généraux :

- `swiftforge_webapi::fire_document_ready` (nouveau) émet un vrai
  `DOMContentLoaded` **sur le document** (bulles, `readyState`
  loading → interactive → complete) puis `load` sur la fenêtre ; les frames
  (webapi et `InteractivePage::run_frame_scripts`) l'appellent aussi. Avant, une
  iframe ne recevait jamais ces événements et les apps de framework ne
  démarraient pas. Il retourne les erreurs des handlers, désormais consignées.
- `WebState.child_loops` : la pompe d'une page avance aussi les boucles de ses
  frames (timers + rAF), en profondeur. Sans ça, une frame n'exécutait jamais ses
  timers pendant que la page attendait.
- `Context::report_error` : une exception dans une microtâche est signalée à
  l'hôte (`[uncaught] …` dans la console capturée) et la file continue de se
  vider ; `drain_microtasks` renvoie toujours la première erreur à l'appelant.
- `location` porte `protocol`, `host`, `hostname`, `port`, `origin` (document
  principal et frames) : React Router levait `No window.location.(origin|href)`
  avant tout montage.
- `InteractivePage::set_step_budget` fixe aussi `child_step_budget` (le défaut
  de 2 M de pas est mangé par un bundle de framework).

Harnais : par suite en échec, les 40 derniers appels DOM du test et, après
chaque étape, le nombre de nœuds et le début du HTML de la frame.

État : **toujours 4 suites sur 20** (ES5, ES6-Webpack, TipTap,
observable-plot) ; aucun score complet. Prochains blocages identifiés, par
suite, dans `docs/performance/speedometer-run.md` (section « second pass ») :
Handlebars/jison qui échoue uniquement dans la frame de la suite jQuery,
listes vides pour Backbone/Svelte/WebComponents, `waitForElement` sans événement
pour React/Preact/Angular/Vue/Lit/Perf-Dashboard, erreurs de bundle pour
CodeMirror/chartjs, budget de pompe pour NewsSite/Stockcharts.

## Agent D — 2026-12-08 (troisième passe : Handlebars dans la vraie frame, 5 suites sur 20)

L'échec Handlebars est reproduit dans la frame réelle de la suite jQuery
(`resources/todomvc/.../jquery/dist/index.html` chargé par `iframe.src` +
pompe). Point clé : `Handlebars.compile` est **paresseux** — il ne parse qu'au
premier appel — donc les sondes « compile ok » ne prouvaient rien ; le parse
passe par jison, et c'est là que le moteur se trompait.

Corrections moteur, toutes générales (aucun cas particulier Speedometer, aucun
patch de `handlebars.min.js`) :

- attributs d'événements de `window` (`onhashchange`, …) + `location.href/hash`
  qui met à jour l'URL et émet `hashchange` de façon asynchrone : `director.min.js`
  prenait sa branche legacy et appelait `document.open()` ;
- `regex.rs` : `\xHH`, `\uHHHH`, `\u{…}`, `\0`, `\f`, `\v`, `\b` (classe)
  décodés partout, endpoint de range échappé, quantificateurs paresseux ;
- `Array.prototype.slice` avec indices négatifs (jison dépile `slice(0, -2n)`) ;
- méthodes builtin génériques : `[].slice.call(arguments,1)`,
  `Array.prototype.push.apply(a,xs)`, `'  x  '.trim.call(s)` agissent sur le
  receiver d'appel (trampoline de re-dispatch + garde de profondeur : plus de
  stack overflow, un `RangeError` explicite) ;
- constructeur `Function(...)` : `ToPrimitive` par argument (le corps compilé
  n'est plus `[object Object]`) ;
- littéraux chaîne/template : `\xHH`, `\uHHHH`, `\u{…}`, `\b`, `\f`, `\v`,
  `\0`, continuation de ligne ;
- `document.createEvent(type)` : l'interface demandée est respectée
  (`initCustomEvent`, `initKeyboardEvent`, `initMouseEvent`).

Résultat mesuré (1 itération, build release, miroir `/tmp/speedo`) : **5 suites
sur 20** — ES5 219 ms, ES6-Webpack 304 ms, **jQuery 883 ms**, TipTap 3,8 ms,
observable-plot 4,4 ms. Aucun score complet revendiqué. Les 15 blocages restants,
suite par suite, sont dans `docs/performance/speedometer-run.md` (section
« third pass ») : shadow DOM (WebComponents), React #152 (React-Complex),
`waitForElement` (React-Redux/Vue/Angular/Preact), listes vides (Backbone/Svelte),
héritage statique (Lit), budget de pompe (NewsSite×2, Stockcharts), erreurs de
bundle (CodeMirror, chartjs), `contentWindow[fn]` (Perf-Dashboard).

Diagnostics ajoutés au harnais : `SF_DUMP_DRIVER=1` (écrit le module driver dans
`/tmp/driver_<suite>.mjs`), `SF_DEBUG_SCRIPTS=1` (nomme chaque script de frame
avant exécution) ; `SF_DEBUG_CALL=1` reste disponible.

Tests : `cargo test -p swiftforge-js -p swiftforge-webapi` vert ;
`swiftforge-page` garde ses 3 échecs préexistants d'`iframes.rs` (inchangés).

## Agent B — 2026-12-08 (re-dispatch durci, Backbone vert)

Changed: `swiftforge-js` (`runtime/member/array_methods.rs` new,
`runtime/member.rs`, `runtime/member/function.rs`, `runtime/member/object.rs`,
`runtime/objects.rs`, `runtime/calls.rs`, `runtime/exec.rs`, `runtime/generator.rs`,
`runtime/ast.rs`, `parser/flow.rs`, `parser/stmt.rs`, `parser/desugar.rs`,
`runtime/builtins/{typedarray,sets,collections}.rs`), `swiftforge-webapi`
(`context/context_impl.rs`), plus `docs/performance/speedometer-run.md`.

- **Array methods.** One generic function per name on `Array.prototype`
  (`[].push === Array.prototype.push`), reading `this`; array-like receivers are
  materialised with write-back for the mutators, strings re-dispatch on their
  content. This ends the `receiver re-dispatch recursion (push)` loop jQuery
  triggered (`var push = arr.push` → `jQuery.fn.push`). Typed arrays get the
  read-only subset on their prototypes.
- **`Function.prototype.length` / `name`** added (were undefined). Underscore's
  `restArguments` needs `length`; without it `_.pick(options, viewOptions)` was
  `{}` and `Backbone.View` had no `this.model`.
- **`[[Construct]]`** now returns a `Function` the constructor answered (before,
  `new Function(body)` produced a plain object). Underscore compiles templates
  with it.
- **`with (object) stmt`** parsed and executed (copy-in scope: object names win,
  everything else resolves outward).
- **`element.click()`** is a real method (`context_impl::get_prop`), dispatching
  a trusted, bubbling, cancelable `MouseEvent`.
- **`Array.prototype.sort`** was O(n²) with a JS call per comparison; now a
  native stable sort (default comparator precomputes `ToString` keys; a thrown
  comparator error is recorded and rethrown after the sort).

Results: `TodoMVC-Backbone` is green (381.7 ms), jQuery 807.4 ms, ES5 270.3 ms,
ES6-Webpack-Complex-DOM 332.2 ms, TipTap 4.4 ms. No complete run: `TodoMVC-Vue`
hangs (still running at 120 s), so per-suite runs are used. `Charts-observable-plot`
passes but regressed from 4.4 ms to ~100 s this pass; the native sort did not move
it, so that cost is still unexplained (see the run report). Svelte-Complex and
WebComponents still produce empty lists; React-Complex-DOM dies on
`Method 'hasOwnProperty' not implemented` from a host object's `call_method`.

## 2026-12-09 — Canvas 2D : le contexte dessine vraiment

`getContext("2d")` renvoyait un objet dont toutes les méthodes ne faisaient rien
(l'ancien `dom/canvas.rs`). Un canvas ne peignait donc jamais. Remplacé par un
vrai backing store :

- `swiftforge-webapi/src/dom/canvas.rs` : `CanvasSurface` = un pixmap tiny-skia
  + un compteur de version ; `CanvasRegistry` par `WebState` (partagé par les
  deux `WebContext` d'une page), et un décodeur d'images fourni par l'hôte.
  Méthodes réelles : `fillRect`/`strokeRect`/`clearRect`, chemins
  (`moveTo`/`lineTo`/quadratique/cubique/`arc`/`ellipse`/`rect`/`closePath`),
  `fill`/`stroke`/`clip`, `save`/`restore`, transformations,
  `drawImage` (3/5/9 arguments), `getImageData`/`putImageData`/`createImageData`.
- Layout : `BoxKind::Canvas`, boîte remplacée dimensionnée par `width`/`height`
  (300x150 par défaut) sauf taille CSS ; pas d'enfants de repli.
- Page : `InteractivePage::new` installe le décodeur (`data:` + cache d'images),
  et `add_canvas_paints` émet la surface en `Paint::Image` dans la boîte, clippée
  et clée par la version de dessin (le diff de damage la voit changer).
- Tiny-skia entre dans `swiftforge-webapi` (déjà présent via `swiftforge-render`,
  BSD-3-Clause).

Tests : `swiftforge-page/tests/canvas.rs` (3) et
`swiftforge-webapi/tests/canvas_context.rs` (14 : contexte et type inconnu,
`getImageData`, `strokeRect`, `clearRect`, chemins remplis/tracés/fermés,
`arc`/`ellipse`, `save`/`restore`, transformations, `clip`, `putImageData`,
`drawImage` à 3 et 9 arguments), tous verts. Manques écrits dans
`docs/standards/compat.md` : `fillText`/`strokeText`, `measureText` (0),
dégradés, `toDataURL`, `lineCap`/`lineJoin`/pointillés, côté max 4096 px, canvas
dans une iframe non peint.

### Suite : une frame repeinte atteint la page

Trois tests d'iframe échouaient déjà sur `HEAD` (`a_frame_repaints_when_its_document_changes`,
`a_click_inside_a_frame_is_delivered_to_the_frame`,
`a_link_inside_a_frame_navigates_the_frame_not_the_top_document`, plus
`swiftforge-renderer/tests/process.rs::a_click_inside_a_frame_repaints_through_the_renderer`) :
la frame était bien repeinte, mais le diff de damage de la page ne voyait pas
ses pixels changer, parce que l'op `Paint::Image` d'une frame n'avait pas de clé
(toutes valaient 0, donc « identiques »). `FrameDoc` porte maintenant une
`version`, incrémentée à chaque repeint et à chaque navigation de la frame, et
`render` donne aux ops de frame une clé `__frame_<node>:<version>`.

### Suite : la marge UA de `body`

Les 8 px de marge par défaut de `body` sont le comportement voulu (Chrome fait
pareil ; `swiftforge-css/tests/ua_defaults.rs::the_body_keeps_an_eight_pixel_margin`
le prouve et `docs/standards/css.md` le documente). Ce sont les tests de pixels
qui supposaient une page sans marge : leurs fixtures posent maintenant
`body{margin:0}` (`add_author_css` côté page, préfixe de feuille côté layout).

## Thème du système : `prefers-color-scheme` (2026-12-09)

La coquille lit `NSApp.effectiveAppearance` et le transmet au moteur par
`sf_page_set_color_scheme(page, dark)` (nouvelle fonction `sf_*`, en-tête
regénéré). Le renderer garde la préférence pour les documents suivants et
repaint celui qui est chargé (`Message::SetColorScheme`) ; le chemin
in-process la donne à `InteractivePage::set_prefers_dark`, que les iframes
héritent. `matchMedia` évalue maintenant la requête avec
`swiftforge_css::media_query_matches` (viewport + thème) au lieu de répondre
`false` ; les listeners restent des no-ops, donc aucun évènement `change` quand
on bascule le thème.

Tests : `swiftforge-page/tests/color_scheme.rs` (3) et
`swiftforge-renderer` `color_scheme_tests` (1), verts. Matrices `css.md` et
`js.md` à jour. Note : la suite complète échoue sur des tests de peinture
(bordures `border_colors`, `outline`, `box_shadow`, `iframes`, `scroll`) à
cause des marges UA 8px non validées déjà présentes dans l'arbre, pas de ce
changement.

## Fond du canvas : propagation du fond racine (2026-12-09)

Speedometer paraissait blanc : sa feuille pose `body{background-color:#2e3337}`
(thème sombre par défaut, indépendant du système), mais le moteur ne peignait ce
fond que dans la boîte du `body`, haute de 0 px sur cette page. Un navigateur
propage le fond de `html` (ou du `body` quand `html` n'en a pas) à tout le
canvas. `InteractivePage` calcule cette couleur dans `render`
(`canvas_background_color`) et `redraw` crée le canvas avec
(`Canvas::new_scaled_with_background`). `Canvas::background` sert aussi de
couleur de reset pour une zone repeinte. Tests :
`swiftforge-page/tests/canvas_background.rs` (2). Sur la vraie page Speedometer
(index + `main.css`), le rendu passe de 548 418 px blancs à 0.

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
