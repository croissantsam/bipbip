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

## HSTS appliqué sur le chemin de chargement (2026-12-11)

`HstsFetcher` honorait une épingle, mais aucun chargement ne l'installait : le
document, ses sous-ressources, `fetch`, un flux et un téléchargement
construisaient tous un `UreqFetcher` nu. L'épingle n'existait donc que pour les
tests du wrapper.

Le magasin HSTS est maintenant dans `UreqFetcher` lui-même, partagé par ses
clones (`Arc<Mutex<HstsStore>>`). Chaque saut de `fetch_with` est mis à niveau
avant la vérification du schéma, donc une URL `http://` vers un hôte épinglé ne
part jamais en clair ; l'en-tête de chaque saut nourrit le magasin, et `open`
(flux, SSE, téléchargement) fait la même chose. Aucun type ne change, donc les
sept chemins existants en profitent sans modification.

Test : `swiftforge-net/tests/hsts_load_path.rs::a_plain_http_url_is_upgraded_on_the_load_path_after_the_header`.
Le serveur de test ne parle que TLS et `h2`, sur la même boucle locale : une
requête en clair ne peut pas recevoir de réponse, donc une réponse prouve la
mise à niveau. Second effet observé : les deux requêtes partagent la connexion
et le serveur ne voit que `/` puis `/next`.

Limite écrite dans `parity.md` (section 3.7 et 3.10) et `networking.md` : le
magasin est en mémoire et le shell construit un transport par chargement, donc
une navigation suivante repart vide. HSTS n'est pas encore persisté sur disque.

Vérifié : `cargo test -p swiftforge-net --no-fail-fast` → tout vert (dont
`hsts.rs` 4, `hsts_load_path.rs` 1, `http2.rs` 2, `ureq_responses.rs` 12) ;
`cargo check -p swiftforge-ffi -p swiftforge-page -p swiftforge-webapi` → OK.

## Étape 2 de parité : édition de texte et focus clavier (2026-12-11)

L'étape 2 de `docs/plans/chrome-parity.md` est faite. Les cinq tests nommés du
plan passent, avec deux tests de peinture en plus, et la matrice suit.

- `swiftforge-webapi/src/editing.rs` (nouveau) : la sélection propre à un
  contrôle de texte (`selectionStart`/`selectionEnd`/`selectionDirection`,
  `setSelectionRange`), le caret d'un hôte `contenteditable`, et l'ordre
  `beforeinput` → mutation → `input`. `apply_key` planifie l'édition avec un
  emprunt immuable, relâche l'emprunt, tire `beforeinput`, applique, tire
  `input` : un listener peut lire le DOM sans paniquer.
- `swiftforge-page/src/interactive/editing.rs` (nouveau) : ordre de focus
  `Tab`/`Shift+Tab` (saut des `disabled` et `tabindex="-1"`, bouclage),
  placement du caret au clic (x → offset par `swiftforge_layout::offset_in_run`,
  le même shaper que la ligne), et peinture du caret, de la bande de sélection et
de l'anneau de focus ajoutés à la liste d'affichage. Coût d'une frappe : les
  rectangles du caret, pas la page.
- `swiftforge-layout` : `measure_run` et `offset_in_run` sont publics, et une
  valeur d'`<input>` se peint dans sa boîte (le placeholder ne sert que si la
  valeur est vide). Un `<textarea>` peint son texte, qui est sa valeur.
- `document.execCommand('insertText')` insère au caret ; les autres commandes
  répondent `false`. `document.execCommand` est servi dans `call_static`, où
  l'interpréteur est disponible pour tirer les événements.
- Coquille : `ShellInput.engineKey` accepte `shift` et mappe le keyCode 48 à
  `Tab` / `Shift+Tab` ; `BrowserViewController.handleKey` passe le modificateur.

Tests ajoutés : `swiftforge-webapi/tests/contenteditable.rs` (3),
`text_control_selection.rs` (2), `input_events.rs` (2) ;
`swiftforge-page/tests/caret.rs` (2), `focus_order.rs` (1) ;
`SwiftForgeAppTests/ShellInputTests.swift::testTabAndShiftTabAreNamedKeys`.

Limites écrites dans la matrice : pas d'IME ni de composition, pas de sélection
de plage dans `contenteditable` (et pas de synchronisation avec
`getSelection()`), `beforeinput` non annulable, Entrée comme paragraphe absent,
`execCommand` limité à `insertText`, et le caret d'un hôte à plusieurs nœuds de
texte se mesure sur le premier.

Vérifié : `cargo test -p swiftforge-webapi -p swiftforge-layout -p
swiftforge-page --no-fail-fast` → tout vert, `keyboard.rs` et `focus_rules.rs`
compris.

## Étape 2, deux corrections (2026-12-11)

Deux défauts de la première passe, chacun fermé par un test.

- **Un `textarea` soumet la valeur que lit `.value`.** `forms.rs` lisait
  d'abord l'attribut `value`, alors que `.value` (et l'édition) vit dans le
  contenu texte : un attribut périmé partait dans la requête. Il passe
  maintenant par `editing::control_value`, comme le getter. Test :
  `swiftforge-webapi/tests/forms.rs::a_textarea_submits_the_value_that_value_reads`
  (`value='stale'`, texte `old`, une touche ajoute `X`, la requête porte
  `t=oldX`).
- **L'anneau de focus ne double plus un `outline` de la page.** Il n'est peint
  que si la boîte focalisée n'a pas d'`outline` propre. Test :
  `swiftforge-page/tests/focus_order.rs::the_engine_ring_does_not_double_an_authored_outline`
  (un `#a:focus { outline: 4px solid #00ff00 }` peint le vert et zéro pixel de
  l'anneau du moteur ; un `#b` sans outline reçoit l'anneau).

Vérifié : `cargo test -p swiftforge-webapi --test forms` → 6 verts ;
`cargo test -p swiftforge-page --test focus_order` → 2 verts ; puis
`cargo test -p swiftforge-webapi -p swiftforge-layout --no-fail-fast` → 75
cibles vertes, et `cargo test -p swiftforge-page` sur toutes les cibles sauf
`tests/compositor.rs` → 76 cibles vertes. `tests/compositor.rs` est un fichier
non suivi d'un autre travail en cours : il appelle `InteractivePage::last_scroll_paint`,
qui n'existe pas encore, donc `cargo test -p swiftforge-page` seul ne compile
pas aujourd'hui. Ce n'est pas ce changement.

## WebSocket transport, and the HTTP/3 row corrected (2026-12-11)

The `networking.md` row that said both were absent was half wrong and half
right: HTTP/3 had been written behind the off-by-default `http3` feature, and
WebSocket had no code at all.

- **HTTP/3**: nothing changed in the code. Its two tests run again
  (`swiftforge-net/tests/http3.rs`, `--features http3`) and the row is now
  marked available, with what stays absent named (pooling, 0-RTT, server
  push, a body).
- **WebSocket (RFC 6455)**: `swiftforge-net/src/websocket/` — handshake
  (`Sec-WebSocket-Accept` checked against the RFC's own vector), masked
  text/binary frames, fragments, ping/pong, close, `ws` and `wss` over the
  HTTP/2 TLS roots. Feature `websocket`, on by default. The SHA-1 and base64
  the handshake needs are local, small and pinned to the RFC's test vectors.
- Tests: `swiftforge-net/tests/websocket.rs` (6), plus 3 unit tests in the
  module. The page object (`new WebSocket`) is still absent and is written as
  such: it needs the broker and an IPC message, which is step 5 of
  `docs/plans/chrome-parity.md`.

Verified: `cargo test -p swiftforge-net --lib --test websocket` → 35 green;
`cargo test -p swiftforge-net --features http3 --test http3` → 2 green.

## Étape 6b : les boîtes fixes et collantes deviennent des couches (2026-12-11)

Une page avec un en-tête `position: fixed` ou `position: sticky` repeignait
toute la frame à chaque cran de scroll : la copie des pixels emportait la couche
ancrée. La liste d'affichage nommait déjà ces plages ; elle les expose maintenant
comme couches (`swiftforge-display/src/layers.rs`, `DisplayList::anchored_layers`,
`layers`, `content_ranges`), et `InteractivePage::redraw` copie le contenu puis
ne repeint que chaque couche ancrée et la bande où ses anciens pixels ont
atterri.

- Preuves : `swiftforge-display/tests/layers.rs` (3), `swiftforge-page/tests/
  compositor.rs` (5, chaque frame copiée est comparée au pixel près à un repeint
  complet, à 1x et 2x), `scroll_damage.rs`, `scroll.rs` et `fixed.rs` inchangés.
- Mesure datée avant/après, sans pourcentage : `docs/performance/
  scroll-and-layers.md`. Les opérations peintes passent de 1 603 à 10 (1x) et de
  183 à 13 ; le temps n'a pas baissé sur ces fixtures et la machine était chargée
  (load average 22 à 33), donc aucun chiffre de vitesse n'est annoncé.
- Toujours ouvert : cache de pixels par couche, couches `opacity`/vidéo/canvas,
  frame d'animation `transform` limitée à sa couche, backend Metal branché et
  comparé, et le run Speedometer 20/20 de 6c (dernier : 14/20, 2026-12-10).

## Plateforme : WebSocket, Worker dédié et plein écran (2026-12-11)

Trois trous de l'étape 5 et de l'étape 12 sont fermés, chacun avec ses tests et
sa ligne de matrice. Aucun résultat synthétique : chaque test passe par le
chemin normal du moteur, et les limites sont écrites dans la matrice, pas
tues.

- **`WebSocket`** (`swiftforge-webapi/src/websocket.rs`) : le transport RFC 6455
  de `swiftforge-net` était là, l'objet de page manquait. `new WebSocket`,
  `send`, `onmessage`, `onclose`, `readyState` et ses constantes ; `Origin` du
  document dans le handshake, `connect-src` et contenu mixte vérifiés avant
  l'ouverture ; un fil lecteur propre au socket dépose les messages, et le
  pompage de la boucle de la page les livre sur le fil de la page. Tests :
  `swiftforge-webapi/tests/websocket.rs` (2, serveur d'écho local). Limites :
  texte seulement, connexion synchrone, pas de reconnexion ni de proxy.
- **`Worker` dédié** (`swiftforge-webapi/src/worker.rs`) : un second realm JS
  complet (son `Interpreter`, ses globaux, son `postMessage`), un clone
  structuré entre les realms, une vérification d'origine, et une erreur de
  script livrée comme `error`. Tests : `swiftforge-webapi/tests/worker.rs` (4).
  Limite majeure, écrite : le realm est sur le fil de la page. Un worker qui
  attend ne coûte rien, un worker qui boucle bloque la page ; pas
  d'`importScripts`, pas de worker module ou partagé, pas de minuteur dans le
  worker.
- **Plein écran** (`swiftforge-webapi/src/fullscreen.rs`,
  `swiftforge-page/src/fullscreen.rs`) : `requestFullscreen`,
  `exitFullscreen`, `fullscreenElement`, `fullscreenEnabled`,
  `fullscreenchange` (un par transition), et `Escape` qui sort avant le contrôle
  focalisé. Tests : `swiftforge-page/tests/fullscreen.rs` (2). Limite : la
  coquille ne lit pas encore l'état, donc la fenêtre ne change pas de taille et
  ses barres restent.

Le pompage de la boucle (`EventLoop::pump`) livre maintenant les files des
sockets et des workers à chaque tâche ; le WebSocket et le Worker partagent
`src/messaging.rs` (les `EventTarget` qui ne sont pas des nœuds DOM).

Restent ouverts dans ces deux étapes : un worker sur son propre fil, un service
worker qui s'exécute et répond `respondWith`, WebRTC, `getUserMedia`, WebAuthn,
Payment Request et le glisser-déposer. Les lignes de `docs/standards/`
(`networking.md`, `parity.md`, `compat.md`, `js/host-objects.md`) et
`docs/plans/chrome-parity.md` disent lesquelles sont fermées et lesquelles ne le
sont pas.
