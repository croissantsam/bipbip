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

## Worker sur son propre fil, WebSocket sans blocage (2026-12-11)

Deux corrections de la passe précédente, chacune avec son test.

- **Le worker ne partage plus le fil de la page.** Le realm est construit *dans*
  le fil du worker (`swiftforge-webapi/src/worker.rs`) : contexte, interpréteur
  et toutes les valeurs JS y vivent, et rien de tout cela ne traverse un fil.
  Les deux côtés s'échangent uniquement des données simples (nombre, texte,
  booléen, tableau, objet), par deux canaux `std::sync::mpsc`. Un worker qui
  boucle ne coûte donc rien à la page. Test :
  `swiftforge-webapi/tests/worker.rs::a_looping_worker_does_not_block_the_page` —
  le worker tourne 700 ms, la page lance son minuteur avant qu'il réponde, puis
  continue d'en lancer pendant qu'il tourne encore. Le script est encore
  téléchargé sur le fil de la page avant que le fil du worker démarre.
- **`new WebSocket` ne bloque plus.** La connexion, le handshake, la lecture et
  l'envoi se font dans un fil propre à la socket ; le constructeur valide l'URL
  et rend la main avec `readyState === 0` (CONNECTING). Un `send()` pendant
  l'attente est mis en file et part après le handshake. Test :
  `swiftforge-webapi/tests/websocket.rs::a_blocked_handshake_does_not_block_the_page`
  — un serveur qui se tait 500 ms ne retient pas la page, puis la socket s'ouvre.

Vérifié : `cargo test -p swiftforge-webapi --test worker --test websocket` → 8
verts (5 worker, 3 websocket).

## Worker : trois limites de plus levées (2026-12-11)

La liste de limites de la passe précédente est plus courte. Chaque point a son
test.

- **Le script se charge sur le fil du worker.** `new Worker` ne fait plus de
  requête : le fil du worker télécharge le script (transport du moteur : le
  fetcher réseau ou le miroir du document) et démarre le realm quand les octets
  arrivent. Un serveur lent ne retient plus le constructeur. Test :
  `worker.rs::a_slow_worker_script_does_not_block_the_constructor`.
- **Le realm n'est plus fuité.** Le contexte du worker vit sur la pile du fil et
  est libéré avec lui ; l'`Interpreter` l'emprunte pour la durée du fil, sans
  `Box::leak`.
- **`setTimeout`/`setInterval`/`clearTimeout`/`queueMicrotask`** tournent sur
  l'horloge et la file de timers du worker, avec une boucle de tâches qui dort
  jusqu'à la prochaine échéance. Test : `a_timer_inside_a_worker_fires`.
- **`importScripts`** télécharge et exécute un script dans le même realm, donc
  ses fonctions sont visibles pour le script du worker. Test :
  `a_worker_can_import_another_script`.

Les tests du worker utilisent maintenant un vrai serveur HTTP local, pas un
`MockFetcher` : le fil du worker ne peut pas emprunter le fetcher de la page, et
un faux transport ne traverse pas un fil. Limites restantes, écrites : worker
module ou partagé, worklets, transfert de `SharedArrayBuffer`, `fetch` dans un
worker, et pas de processus par worker. Vérifié :
`cargo test -p swiftforge-webapi --test worker --test websocket` → 11 verts
(8 worker, 3 websocket).

## Worker : quatres capacités de plus (2026-12-11)

- **`SharedArrayBuffer` partagé pour de vrai.** Le message transporte
  l'`Arc<SharedBuffer>` et non une copie : les deux realms écrivent une seule
  mémoire. Le worker hérite de l'isolation du document, donc le constructeur
  existe des deux côtés ou d'aucun. Test :
  `worker.rs::a_shared_buffer_is_shared_between_the_page_and_its_worker` — la
  page lit les 1000 `Atomics.add` du worker. Limite : une vue typée sur un buffer
  partagé est refusée dans un message ; il faut envoyer le buffer.
- **`fetch` dans le worker.** La requête tourne sur le fil du worker ; la
  promesse se règle avant la fin du gestionnaire, car le worker n'a qu'une file
  de tâches. La réponse porte `ok`, `status`, `statusText`, `url`, `text()` et
  `json()` (ce dernier parse avec le `JSON.parse` du worker). Test :
  `a_worker_fetches_a_url`. Limites : pas d'`AbortController`, pas de flux, pas
  d'en-têtes, et le contrôle CSP et CORS de la page ne s'applique pas.
- **Worker module.** `new Worker(url, { type: 'module' })` exécute le script
  comme un module et résout ses `import` sur le réseau, avec un transport créé
  dans le fil. `importScripts` y lève une `TypeError`, comme la spec le demande.
  Tout autre `type` lève une `TypeError`. Test :
  `a_module_worker_imports_another_module`.
- **Une erreur de gestionnaire ne tue plus le worker.** `ToPage::Uncaught`
  remonte un événement `error` à la page et le worker garde la main : le message
  suivant arrive. Seul l'échec du script (chargement, parse, démarrage) termine
  le worker. Test : `a_message_handler_that_throws_does_not_stop_the_worker`.

Limites restantes, écrites : worker partagé, worker imbriqué, worklets, vue
partagée dans un message, `fetch` sans flux, processus par worker. Vérifié :
`cargo test -p swiftforge-webapi --test worker` → 12 verts.

## Worker : `fetch` sous la politique de la page (2026-12-11)

Le `fetch` du worker ne contourne plus CORS ni la CSP. Il vit dans
`swiftforge-webapi/src/worker_fetch.rs` et appelle les mêmes décisions que le
`fetch` de la page (`context/install/fetch_policy.rs`) :

- contenu mixte refusé pour un document https ;
- `connect-src` refuse la destination **avant** que la requête parte ;
- préflight pour une méthode non simple ou un en-tête non safelisted d'une autre
  origine ;
- `Access-Control-Allow-Origin` exigé pour lire une réponse d'une autre origine.

Un refus est une promesse rejetée avec la chaîne exacte de la page,
`TypeError: Failed to fetch` : le corps n'arrive jamais dans le worker, et le
script ne lit pas la raison du refus, comme dans un navigateur. Une panne de
transport donne la même réponse vide que pour la page. La requête porte l'en-tête
`Origin` et le `Referer` que la `Referrer-Policy` du document demande. La politique
ne peut pas être empruntée depuis un autre fil, donc `FetchPolicy` est un
instantané (origine, `connect-src`, URL du document, politique de referrer) pris
au démarrage du worker ; il ne porte aucune poignée vers la page.

Tests : `worker.rs::a_worker_fetch_follows_the_same_cors_policy_as_the_page` (une
origine sans en-tête est refusée et son corps ne passe pas ; la même requête vers
un serveur qui envoie `*` se lit) et
`a_worker_fetch_obeys_the_page_connect_src` (destination refusée et zéro connexion
acceptée par le serveur). Un troisième lit les en-têtes reçus par le serveur :
`a_worker_fetch_carries_the_document_origin_and_referer` prouve que la requête
porte `Origin: <origine du document>` et le `Referer` de la politique par défaut,
c'est-à-dire l'origine seule et pas l'URL complète.

## Worker : scripts importés sous la même politique (2026-12-11)

`importScripts` et les `import` d'un worker module suivent maintenant les mêmes
règles que `fetch` (`worker_fetch.rs`) :

- `FetchPolicy::load` sert `importScripts` : contenu mixte, `connect-src`, puis
  `Access-Control-Allow-Origin` pour lire le corps. Un refus lève une
  `NetworkError` et le script importé ne s'exécute pas.
- `PolicyFetcher` est le transport du graphe de modules : même contrôles, et un
  refus est une erreur de transport. Le module ne se charge donc pas et le worker
  ne démarre pas ; la page reçoit un événement `error`.

Tests : `a_cross_origin_import_script_without_cors_is_refused` (le script d'une
autre origine sans en-tête CORS lève une `NetworkError`, et le même script servi
avec `Access-Control-Allow-Origin: *` s'exécute) et
`a_module_import_from_another_origin_without_cors_is_refused` (import refusé,
le corps ne tourne pas, la page reçoit `error`). Vérifié :
`cargo test -p swiftforge-webapi --test worker` → 17 verts.

### Un import refusé était demandé deux fois (2026-12-11)

Le test du module worker comptait deux connexions pour un seul import. Cause :
`exec_import` (`swiftforge-js/src/runtime/modules.rs`) demandait la source au
contexte sous la clé résolue, puis sous la clé brute si la première rendait
`None`. Pour un spécificateur absolu les deux clés sont la même URL. Un import
qui réussit est mis en cache, donc le second appel ne coûtait rien ; un import
refusé n'est pas mis en cache, donc le second appel refaisait la requête.

Le chargeur ne demande plus qu'une clé distincte : le repli sur `spec` n'a lieu
que si `resolved != spec`. Même correction dans l'`import()` dynamique
(`runtime/builtins/collections.rs`), qui avait le même repli. Le test du worker
compte maintenant une seule connexion : `closed.hits() == 1` dans
`a_module_import_from_another_origin_without_cors_is_refused`.

## Étape 3 de la parité : `object-fit` et polices web (2026-12-11)

Deux éléments de l'étape 3, chacun avec son test écrit avant le code.

- **`object-fit` / `object-position`** sur `<img>` et `<svg>` inline :
  `fill`, `contain`, `cover`, `none`, `scale-down`, et la position en
  mots-clés, pourcentages, px ou em. Le rect ajusté est calculé à la peinture,
  quand le décodeur connaît la taille de l'image (`fitted_rect` dans
  `swiftforge-page/src/interactive/images.rs`). `cover` est découpé à la boîte
  de contenu. Le rasteriseur échantillonne maintenant depuis l'origine réelle
  du rect, même négative : une image qui commence à gauche de la toile montrait
  la mauvaise tranche (`swiftforge-render/src/software/fill.rs`). Tests :
  `swiftforge-page/tests/object_fit.rs::a_contain_image_keeps_its_ratio_inside_the_box`,
  `object_position_right_shows_the_right_edge_of_a_covered_image`.
- **Polices web par `data:` URL** : un `@font-face` dont le `src` est un
  `data:` URL est décodé et enregistré auprès de CoreText avant la cascade
  (`swiftforge-page/src/interactive/fonts.rs`,
  `swiftforge-text/src/webfonts.rs`). La famille déclarée reste alors dans
  `font-family`, et le layout transporte le nom PostScript de la police, donc
  la coquille peint la même face que celle que le layout mesure. Tests :
  `swiftforge-text/tests/webfonts.rs::a_registered_face_is_used_for_its_family`,
  `swiftforge-page/tests/webfonts.rs::a_face_from_a_data_url_is_used_for_its_family`,
  `a_loaded_face_measures_the_same_on_the_next_frame`.
- **Bug de parseur corrigé** : une déclaration était coupée au premier `;`, donc
  `url(data:font/ttf;base64,…)` perdait son `;base64`. Le découpage respecte
  maintenant la profondeur des parenthèses
  (`swiftforge-css/src/parser.rs`, test
  `swiftforge-css/tests/font_faces.rs::a_data_url_source_keeps_the_semicolon_inside_the_url`).

Limites écrites : un `src` `http(s)` n'est pas encore récupéré ; un
`@font-face` imbriqué dans `@media`/`@layer` n'est pas collecté ; `object-fit`
ne s'applique pas encore à `<canvas>`, `<iframe>` ni à la vidéo. La fusion des
marges, nommée par l'étape 3, était déjà faite et testée
(`swiftforge-layout/tests/margin_collapsing.rs`, 4 verts).

Vérifié : `cargo test -p swiftforge-css -p swiftforge-text -p swiftforge-layout
--no-fail-fast` → vert ; `cargo test -p swiftforge-page --test webfonts --test
object_fit --test images --test text_metrics --test inline_runs --no-fail-fast`
→ 21 verts.

## Étape 3 : rayons par coin et elliptiques (2026-12-11)

`border-radius` prend maintenant une à quatre valeurs, un `/` pour les rayons
verticaux (`50px / 20px` fait une ellipse), `px`/`em`/`%` et les quatre
longhands. Un pourcentage se mesure sur la boîte elle-même, donc il attend la
taille finale : `resolve_corners` le résout dans
`swiftforge-layout/src/tree/builder/finish.rs`, puis applique la règle CSS qui
réduit tous les rayons d'un même facteur quand deux rayons d'un côté dépassent
ce côté (`Corners::fit`, `swiftforge-layout/src/geometry.rs`).

Le fond et la bordure peignent chaque coin séparément, rond ou elliptique :
`corners_coverage` et `inside_corners` remplacent le rayon unique dans
`swiftforge-render/src/software/geom.rs`, et la bordure retire à chaque coin
intérieur ses propres épaisseurs (`Corners::inset`). Les opérations de peinture
portent `Corners` au lieu d'un `f32` (`swiftforge-display/src/builder.rs`).

Tests : `swiftforge-page/tests/border_radii.rs::a_mixed_radius_rounds_only_the_corners_it_names`,
`an_elliptical_radius_rounds_both_axes`,
`a_mixed_radius_border_rings_only_its_rounded_corner`.

Limites écrites : le clip d'`overflow`, un dégradé de fond, une ombre et le
motif d'une bordure pointillée prennent encore le plus grand rayon
(`LayoutBox::border_radius`) ; `rem` et `calc()` ne sont pas lus.

Vérifié : `cargo test -p swiftforge-layout -p swiftforge-display --no-fail-fast`
→ vert ; `cargo test -p swiftforge-page --test border_radii … --no-fail-fast`
(six suites de bordure, ombre, contour, clip, image, dégât, échelle) → 52 verts.

## Le clip d'`overflow` suit les rayons par coin (2026-12-11)

`Clip` porte maintenant `Corners` au lieu d'un `f32` : le clip d'une boîte
`overflow: hidden` découpe la même ellipse que son fond. `Clip::radius()` donne
le plus grand rayon aux hôtes qui ne savent peindre qu'un cercle (le texte de la
coquille, sérialisé en `[x,y,w,h,rayon]`).

- `clipped` dans `swiftforge-display/src/builder.rs` garde le coin le plus
  interne, coin par coin : une boîte ronde dans une boîte carrée reste ronde,
  et un rayon mixte garde ses quatre coins.
- Le rasteriseur lit `corners_coverage` pour le clip
  (`swiftforge-render/src/software.rs`, `fill.rs`), y compris le chemin d'un
  dégradé qui compose son propre clip.
- Le clip d'une image `object-fit` perd la bordure et le padding de chaque
  coin (`image_clip`, `swiftforge-page/src/interactive/images.rs`).
- Un rayon plus grand que la boîte est réduit par `Corners::fit` dans
  `corners_coverage` : le test oracle
  `rounded_fill.rs::the_radius_is_clamped_to_half_the_shorter_side` a attrapé
  ce cas pendant la relecture.

Test : `swiftforge-page/tests/border_radii.rs::an_overflow_clip_cuts_the_same_ellipse_as_the_box`.

Limites : le texte que la coquille peint par-dessus l'image de page garde un
clip circulaire (le plus grand rayon) ; le masque oracle utilise aussi le plus
grand rayon.

Vérifié : `cargo test -p swiftforge-oracle -p swiftforge-render -p
swiftforge-display --no-fail-fast` → vert ; `cargo test -p swiftforge-page
--test border_radii --test rounded_clip --test rounded_background --test
rounded_border --test overflow_hidden --test images --test object_fit --test
device_scale --test damage --no-fail-fast` → 38 verts.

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
## `filter: blur()` sur le fond d'une boîte (2026-12-11)

`filter: blur(<n>px)` est lu dans `metrics.rs` (`filter_blur`) et porté par
`LayoutBox::filter_blur`. Le display builder peint alors le fond de la boîte
comme une silhouette à bord doux : c'est une `box-shadow` sans décalage ni
spread, donc le chemin testé de `fill_shadow` fait le travail. Le bord net
devient une rampe centrée sur l'arête, qui déborde un peu hors de la boîte.

Test : `swiftforge-page/tests/filters.rs::a_blur_softens_the_edge_of_a_box`.

Limites : seuls les fonds (couleur unie) sont floutés. Les enfants, la bordure
et le texte gardent un bord net ; `brightness()`, `grayscale()` et `opacity()`
sont ignorés ; pas de `backdrop-filter`.

Vérifié : `cargo test -p swiftforge-layout -p swiftforge-display
--no-fail-fast` → vert ; `cargo test -p swiftforge-page --test filters --test
background_shorthand --test rounded_background --test box_shadow --test damage
--test device_scale --test border_radii --no-fail-fast` → 29 verts.

## `filter: blur()` couvre aussi la bordure et le dégradé (2026-12-11)

Relecture et simplification, puis extension du flou.

- Le fond flou n'est plus peint comme une `BoxShadow` détournée : `blur` est un
  champ des opérations `FillRect`, `Gradient` et `BorderRect`. Un seul
  mécanisme couvre les trois, et le builder transmet `b.filter_blur`.
- `fit_corners` et `corner_at` sortent la logique de coin dupliquée :
  `inside_corners` et le nouveau `corners_distance` la partagent.
- `soft_coverage` remplace le calcul de rampe copié dans `fill_shadow` et dans
  l'ombre `inset`.
- Le dégradé n'a plus de rayon unique : il lit les mêmes coins que le fond.

Tests : `swiftforge-page/tests/filters.rs::a_blur_softens_the_edge_of_a_box`,
`a_blur_softens_the_border_too`, `a_blur_softens_the_gradient_too`.

Limites : les enfants, le texte et une ombre `inset` ne sont pas floutés ;
`brightness()`, `grayscale()` et `opacity()` sont ignorés ; pas de
`backdrop-filter`.

Vérifié : `cargo test -p swiftforge-render -p swiftforge-oracle -p
swiftforge-display -p swiftforge-renderer --no-fail-fast` → vert ; `cargo test
-p swiftforge-page --test filters --test rounded_border --test border_radii
--test box_shadow --test background_shorthand --test damage --no-fail-fast`
→ 26 verts, puis `--test filters --test box_shadow --test rounded_border` → 16
verts après la factorisation de `soft_coverage`.

## Une vidéo joue : MP4, H.264/VP9/AV1 et peinture dans la boîte (2026-12-11)

Le trou nommé par la matrice (« une vidéo ne peut pas jouer ») est fermé pour un
MP4. La décision bloquante est prise et écrite : ADR 0061, le décodeur de la
plateforme (VideoToolbox, service de l'OS autorisé par la règle 1), jamais un
décodeur embarqué.

- `swiftforge-media-codec/src/mp4.rs` (nouveau) : démultiplexeur ISO BMFF réel —
  `moov`/`trak`/`stbl`, `stsd`, `stts`, `ctts`, `stsc`, `stsz`, `stco`/`co64`,
  `stss`, l'`avcC`/`hvcC`/`vpcC`/`av1C` et les jeux de paramètres. Il nomme la
  piste vidéo, sa taille, sa durée et ses échantillons.
- `swiftforge-video-decode` (nouvelle crate, 1 000 lignes) : H.264, HEVC, VP9 et
  AV1 par VideoToolbox, en RGBA. Deux pièges trouvés et écrits dans l'ADR : sur
  macOS 26/27 le point d'entrée à enregistrement de callback refuse chaque image
  (`kVTParameterErr`), donc le décodage passe par le gestionnaire de sortie
  (bloc global, sans capture) ; et VP9/AV1 exigent leur enregistrement de
  configuration dans les atomes de la description de format, plus
  `VTRegisterSupplementalVideoDecoderIfAvailable`.
- `swiftforge-media` : un MP4 se charge, `videoWidth`/`videoHeight`/`duration`
  viennent de l'en-tête, `canPlayType` interroge le décodeur, et `frame_at`
  décode l'image du playhead (en avant depuis l'image en main, depuis l'image
  clé après un retour en arrière).
- `swiftforge-layout` : `<video>` est une boîte remplacée (`BoxKind::Video`),
  300x150 par défaut, dimensionnée par `width`/`height` ou CSS, comme `<canvas>` ;
  `is_replaced` la connaît, sinon sa hauteur retombait à zéro.
- `swiftforge-page/src/interactive/media.rs` (nouveau) : une opération image par
  `<video>` qui a une image, clée par la version de l'image. `WebContext` expose
  `video_snapshots()` (`src/context/video_frames.rs`, nouveau).

Tests : `swiftforge-media-codec/tests/mp4.rs` (4), `swiftforge-video-decode/tests/decode.rs`
(6, dont un par codec, macOS seulement — l'ADR le dit), `swiftforge-webapi/tests/media.rs`
(4), `swiftforge-page/tests/media.rs` (2, jusqu'aux pixels). Fixtures :
`fixtures/media/*.mp4`, une seconde de rouge 64x64, provenance dans le README du
dossier.

Toujours absent, et écrit dans `parity.md` 3.6 : la piste audio d'un MP4 (pas de
AAC/Opus, pas de sortie audio), le WebM, MSE, EME/DRM, `requestVideoFrameCallback`,
et le décodage vidéo sur une cible autre que macOS (la crate refuse en le disant).

## CSS visible : fonctions de `filter`, scroll snap, polices web `http(s)` (2026-12-11)

Trois trous de la liste « CSS visible » sont fermés. Les quatre autres
(`backdrop-filter`, transitions, `float`, sous-grille) restent ouverts et sont
écrits dans `docs/standards/css.md`.

- **`filter`** : `brightness()`, `grayscale()` et `opacity()` sont lus par
  `metrics.rs` et portés par `LayoutBox::filter`, un `Filter` qui remplace
  `filter_blur` (`blur`, `brightness`, `grayscale`, `opacity`). Le peintre
  remappe chaque couleur que la boîte peint elle-même : fond, arrêts du
  dégradé, bordure, `outline`, ombres, texte. Un descendant et une image ne
  sont pas filtrés, `contrast()`/`saturate()`/`hue-rotate()` ne sont pas lus.
- **Scroll snap** : `scroll-snap-type` sur un conteneur, `scroll-snap-align`
  sur ses enfants directs ; l'offset s'arrête sur le point le plus proche
  (`page/src/scroll.rs`). `mandatory` toujours, `proximity` à moins d'un tiers
  de la taille du conteneur.
- **Polices web `http(s)`** : une étape `Fonts` du job de chargement lit les
  `@font-face` des feuilles et des `<style>`, récupère les `url()` par le
  broker, et enregistre la police avant la première cascade. Le rapport de
  navigation compte `fonts`.

Tests : `swiftforge-page/tests/filters.rs` (6), `tests/scroll_snap.rs` (3),
`tests/webfonts.rs` (3, dont la police récupérée en HTTP).

Vérifié : `cargo test -p swiftforge-page --test filters --test scroll_snap
--test webfonts` → 12 verts ; `cargo test -p swiftforge-css -p
swiftforge-layout -p swiftforge-display` → vert.

## Phase 1 de l'ADR 0066 : le shell lit et pilote les médias par l'FFI (2026-12-11)

Le shell ne devine plus ce qu'un `<video>` joue. L'instantané est calculé là où
le document est, et seules deux appels traversent l'ABI.

- `sf_page_media_json(page, out_json)` : `{"elements":[{node, tag, url, rect,
  paused, time, duration, width, height, ready}]}`. L'`url` est le `src` résolu
  contre l'URL du document, `rect` la boîte peinte, `width`/`height` la taille
  de l'image du conteneur. La chaîne se libère par `sf_string_free`.
- `sf_page_media_command(page, node, "play"|"pause"|"seek", value, out_accepted)` :
  passe par le même état que `video.play()`, donc `play`/`pause`/`timeupdate`
  sortent comme pour un script.
- Code : `swiftforge-ffi/src/media.rs` (frontière), `swiftforge-webapi/src/context/media_state.rs`
  (état, URL résolue), `swiftforge-page/src/interactive/media_state.rs` (boîte et JSON),
  `swiftforge-media/src/element.rs::transport` (transport). Le renderer répond
  par `QueryKind::MediaJson` et `QueryKind::MediaCommand`.
- Ligne 3.6 de `docs/standards/parity.md` mise à jour.

Limites connues : le `rect` vient de la dernière frame peinte (`layout` quand
aucune frame n'existe) ; un `<audio>` a un `rect` nul ; le trajet renderer n'est
pas exercé par les tests FFI, qui tournent en in-process. `Backend::load_document`
donne maintenant l'URL à une page in-process, comme le renderer.

Tests : `cargo test -p swiftforge-ffi` → 48 verts, dont les 6 nouveaux de
`swiftforge-ffi/tests/media.rs`. La compilation de l'arbre principal était
cassée par `swiftforge-page/src/load/job.rs` (travail d'un autre agent) ; les
tests ont donc tourné dans un worktree sur `HEAD` avec ces seuls changements.

## Phase 2 de l'ADR 0066 : le shell joue les vidéos avec `AVPlayerLayer` (2026-12-11)

Le rectangle d'un `<video>` n'est plus peint par le moteur dans le renderer : le
shell pose un `AVPlayerLayer` dessus.

- `macos/Shared/MediaElement.swift` lit le JSON de `sf_page_media_json`
  (`node`, `tag`, `url`, `rect`, `paused`, `time`, `duration`, taille, `ready`).
  Un `data:` n'est pas jouable par `AVPlayer` : la couche n'est pas créée.
- `macos/Shell/MediaPlayerLayers.swift` tient un lecteur par nœud, dans une
  couche qui coupe à la page ; la boîte est mise à l'échelle et retournée (le
  view est non flippé). `paused` pilote lecture/pause, et un écart de plus de
  0,5 s recale le playhead. Un `src` changé remplace l'`AVPlayerItem`.
- La photo (`mediaJSON`) voyage avec la trame (`EngineFrames.swift`) : pas de
  second aller-retour moteur. `BrowserViewController+Frames.swift` la présente
  après `apply`. `SF_MEDIA_LOG=1` écrit chaque élément sur stderr.
- Moteur : `InteractivePage::set_video_paint(false)`, posé par le renderer. Le
  peintre ne décode plus, donc plus de crash IOSurface. `swiftforge-media`
  accepte un décodeur qui ne démarre pas : le conteneur garde sa durée et sa
  taille, `readyState` vaut `HAVE_METADATA`, et `error` reste nul.

Tests : `macos/SwiftForgeAppTests/MediaElementTests.swift` (4 verts, dont
`testTheSnapshotCarriesAResolvedURLABoxAndItsPlayhead`) et
`MediaPlayerLayersTests.swift` (3 verts : `testTheLayerSitsOnTheSnapshotBoxWithYFlipped`,
`testAHalfSizeViewScalesTheBoxAndKeepsTheFlip`, `testAnElementTheFrameNoLongerReportsLosesItsLayer`) ;
les tests Rust média
restent verts (webapi 4, page 2, ffi 6). Vérifié à l'écran : page H.264 640x360
servie en HTTP, la vidéo se joue dans la fenêtre, `ready=1 size=640x360 dur=4
paused=false // no error`. Le serveur de test doit répondre aux requêtes
`Range`, sinon `AVPlayer` échoue en -11850.

Reste : le son (piste AAC non lue), Now Playing et les touches média, PiP, le
retrait de `add_video_paints` pour une page dessinée dans un canvas.

## Fin de la liste « CSS visible » : backdrop-filter, transitions, float, sous-grille, pseudo-éléments (2026-12-11)

Les quatre trous restants sont fermés, et les pseudo-éléments sont peints.

- **`backdrop-filter: blur()`** : nouvelle opération `Paint::BackdropBlur`,
  émise avant le fond de la boîte. Le rasteriseur lit la zone avec une marge de
  rayon, la floute (deux passes de somme glissante), puis réécrit les pixels
  dans la boîte, découpés par ses coins arrondis et le clip
  (`swiftforge-render/src/software/backdrop.rs`). Le flou lit la fenêtre déjà
  peinte : sur une image de défilement, c'est l'image décalée qui est floutée.
- **`transition`** : `swiftforge-css/src/transition.rs` garde la valeur
  précédente par nœud et par propriété et écrit la valeur interpolée dans le
  style calculé ; `cascade.rs` appelle le moteur en fin de nœud. La page vide
  le cache de styles et garde une image en file pendant la durée.
- **`float: left/right`** : `swiftforge-layout/src/tree/floats.rs` place le
  flottant, rétrécit les blocs et recoupe le texte ligne par ligne ; une boîte
  de texte est scindée quand la place change de côté.
- **`grid-template-columns: subgrid`** : la boîte prend les pistes de colonnes
  du parent sur les colonnes qu'elle couvre (`tree/grid.rs`).
- **Pseudo-éléments** : `::marker` peint la puce (`•`) ou le numéro (`n.`) dans
  la gouttière, `::first-line` recolore les morceaux de la première ligne et
  `::first-letter` isole la première lettre dans son propre morceau. Ils lisent
  les couleurs stockées par la cascade (`__marker:color`, `__first-line:color`,
  `__first-letter:color`) et les passent aux boîtes de texte enfants.

Tests : `swiftforge-page/tests/backdrop_filter.rs` (3), `pseudo_paint.rs` (5),
`transitions.rs` (1) ; `swiftforge-layout/tests/float.rs` (4), `subgrid.rs` (4) ;
`swiftforge-css/tests/transitions.rs` (3).

Vérifié : `cargo test -p swiftforge-layout -p swiftforge-css -p
swiftforge-display -p swiftforge-render` → vert ; `cargo test -p
swiftforge-page` → 338 verts, 0 échec ; `cargo check --workspace --all-targets`
→ exit 0.

Limites : `clear` absent ; un flottant dans un item de grille ou une boîte fixe
n'est pas flotté ; sous-grille sur une seule profondeur ; `backdrop-filter`
seulement en `blur()` ; `transition` prend la première durée de la liste et
`all` surveille un ensemble fixe ; `::selection`, `::placeholder` et la taille
d'une `::first-letter` ne peignent pas encore.

## Now Playing, les touches média et AirPlay sur le lecteur de la page (2026-12-11)

Le lecteur posé sur le rect (ADR 0066, phase 2) porte maintenant les services de
la plateforme, et son audio vient de la piste du fichier.

- `macos/Shell/NowPlaying.swift` : `MPNowPlayingInfoCenter` reçoit le titre de la
  page, la durée et la position de l'élément, et l'état lecture/pause. Le
  dictionnaire est une fonction pure (`NowPlayingController.info`) pour les tests.
- `MPRemoteCommandCenter` : `play`, `pause`, `togglePlayPause` et
  `changePlaybackPosition` sont branchés ; `next`/`previous` restent désactivés
  parce qu'une page n'a pas de piste suivante.
- `macos/Shell/MediaPlayerLayers.swift` : l'élément que les touches pilotent est
  la première vidéo prête de la page (sinon le premier audio). Une commande
  bouge le lecteur **et** envoie `play`/`pause`/`seek` au moteur par
  `Page.mediaCommand` (`EngineBridge+Media.swift`), donc `paused`,
  `currentTime`, `play`/`pause`/`timeupdate` suivent.
- AirPlay : `AVPlayer.allowsExternalPlayback = true` sur chaque lecteur, donc la
  route AirPlay du panneau et de Control Center passe par ce lecteur.
- Le lecteur est l'horloge : `sync` ne recale plus sur le playhead du moteur
  pendant la lecture (le moteur avance par images, le joueur en temps réel). Le
  shell renvoie la position du lecteur au moteur (`seek`), et
  `swiftforge-media` recale `anchor_ms` quand `currentTime` change pendant la
  lecture, sinon la tête sautait du temps écoulé depuis l'ancrage.

Audio : un MP4 de test `testsrc2` + `sine` AAC (8 s) se joue dans la fenêtre, et
le lecteur rapporte `audio_tracks=1 muted=false volume=1.0 external=true`
(`SF_MEDIA_LOG=1`). C'est la même `AVPlayer` que celle qui peint l'image, donc
la piste AAC sort de ce lecteur, pas du moteur. Je ne l'ai pas écoutée.

Tests : `NowPlayingTests` (4) et `MediaPlayerLayersTests` (4, dont
`testARemoteCommandMovesThePlayerAndTellsThePage`) verts. Les tests Rust média
restent verts (webapi 4, page 2, ffi 6).

Reste : une pastille `AVRoutePickerView` dans la barre (le panneau et Control
Center suffisent pour choisir une route AirPlay) ; le son n'est pas coupé quand
la page met `muted`, puisque le snapshot ne porte pas encore `muted`/`volume`.

## `backdrop-filter` sous le raster en tuiles, et le coût d'une image en transition (2026-12-11)

**Le trou trouvé dans les tuiles.** Le raster parallèle découpe l'image en bandes
de lignes et promet les mêmes pixels que le chemin série. Une opération
`BackdropBlur` lit les pixels déjà peints, avec une marge autour de la boîte :
à cheval sur une frontière de bande, cette marge appartient à une bande que le
worker ne tient pas, et il moyenne des lignes non peintes. Mesuré avant
correction : avec 2 workers, le premier pixel différent est (0, 98) — 157 en
série, 170 en tuiles.

Correction : une image qui contient un `BackdropBlur` reste série, par la même
règle qu'une boîte tournée (`swiftforge-render/src/software/parallel.rs`). Le
module et son test disent pourquoi. Tests :
`swiftforge-render/tests/tile_backdrop.rs::a_backdrop_blur_frame_matches_between_serial_and_tiled`
(2, 4 et 8 workers), `the_blur_itself_is_not_a_flat_frame` (garde-fou : sans
flou, les deux images diffèrent, donc la fixture prouve quelque chose).
`tile_switch.rs` et `parallel_raster.rs` restent verts.

**Coût d'une image pendant une transition.** Mesure dans
`swiftforge-page/tests/transition_cost.rs` (horloge épinglée, `last_frame_stages`,
release, médiane de 9 images, `SF_TRANSITION_CELLS` pour la taille). Détail et
table dans `docs/performance/frame-stages.md` (2026-12-11).

- 400 boîtes : image calme 0.77 ms, image en transition 1.41 ms, cascade pleine
  sans transition 1.12 ms.
- 1600 boîtes : 2.97 ms, 5.52 ms, 4.81 ms.
- La cascade est la seule part qui bouge (0.01 → 0.67 ms ; 0.02 → 2.64 ms) ;
  layout, display et raster ne changent pas. Le moteur de transition coûte
  ~0.5–0.6 µs par élément de plus qu'une cascade pleine ordinaire.

Réserve : les nombres viennent de fixtures sur cette machine, pas d'un site ni
d'un banc ; d'autres agents compilaient en même temps. `cargo test --release -p
swiftforge-page --test transition_cost --test transitions` → vert ;
`cargo test -p swiftforge-render --test tile_backdrop --test parallel_raster` →
vert.

## `muted` et `volume` dans l'instantané, et une page muette est muette (2026-12-11)

Le snapshot média porte maintenant `muted` et `volume`, et le lecteur les suit.

- Moteur : `MediaElement` (`swiftforge-webapi/src/context/media_state.rs`) lit
  `element_property` `muted`/`volume` (volume borné à 0..1) ; le JSON de
  `swiftforge-page/src/interactive/media_state.rs` ajoute `"muted"` et
  `"volume"`. L'attribut `muted` du balisage est lu au premier chargement de la
  source et ne fait que couper le son : un `v.muted = true` écrit par un script
  n'est jamais annulé par un rechargement.
- Shell : `MediaElement` lit les deux champs, et `MediaPlayerLayers` applique
  `player.isMuted` et `player.volume` à chaque image.
- Test nommé : `MediaPlayerLayersTests.swift::testAMutedVideoPlaysNoSound`
  (« une page qui met sa vidéo en sourdine ne joue plus de son »), plus
  `testThePageVolumeReachesThePlayer`, `MediaElementTests.swift::testTheSnapshotCarriesThePagesMuteAndVolume`
  et `swiftforge-ffi/tests/media.rs::a_page_that_mutes_its_video_says_so_in_the_snapshot`.

Vérifié à l'écran (`SF_MEDIA_LOG=1`, page `muted.html`, MP4 avec piste AAC) :
`page_muted=true page_volume=1.0` dans l'instantané, et le lecteur rapporte
`audio_tracks=1 muted=true volume=1.0`. Les tests : ffi média 7, webapi 4, page
2, et côté shell 8 tests média verts.

## `object-fit` sur une vidéo passe au lecteur (2026-12-11)

L'`object-fit` que la cascade donne à la boîte est maintenant dans l'instantané
média, et le lecteur s'en sert.

- Moteur : `swiftforge-page/src/interactive/media_state.rs` lit `object_fit` sur
  la `LayoutBox` (0 fill, 1 contain, 2 cover, 3 none, 4 scale-down) et écrit
  `"objectFit"` dans le JSON.
- Shell : `MediaElement.objectFit` ; `MediaPlayerLayers.gravity(for:)` choisit
  `resize` (fill, none), `resizeAspect` (contain, scale-down) ou
  `resizeAspectFill` (cover) ; `layerBox(for:in:scale:)` donne à une vidéo
  `none` la taille de son image, centrée, et la couche la coupe.
- Tests : `swiftforge-ffi/tests/media.rs::the_snapshot_carries_the_object_fit_the_page_set`
  (ffi média : 8 verts), `MediaPlayerLayersTests.swift::testObjectFitCoverFillsTheBoxWithoutBars`
  et `testObjectFitNoneKeepsTheNaturalSizeCentred` (shell : 17 tests média verts).

Reste de la liste « média absent » : MSE, EME/DRM, WebM/Matroska, PiP,
`captureStream`, `requestVideoFrameCallback`, `WebCodecs`, `drawImage(video)`,
et le décodage hors macOS. Ce sont des projets séparés, pas une suite de
correctifs.

## `requestVideoFrameCallback` et `drawImage(video)` (2026-12-11)

Deux trous de la matrice média sont fermés.

- `requestVideoFrameCallback(callback)` garde le callback sur l'élément et rend
  un handle ; `cancelVideoFrameCallback(handle)` le retire. Quand une nouvelle
  image est présentée par `swiftforge-media::frame_at`, les callbacks en attente
  sont posés en tâche de page et appelés une fois, avec `(now, metadata)`. La
  metadata porte `width`, `height`, `mediaTime`, `presentedFrames`,
  `presentationTime`, `expectedDisplayTime` et `processingDuration`.
  Test : `swiftforge-page/tests/media.rs::a_page_hears_each_presented_frame_through_request_video_frame_callback`.
- `drawImage(video, …)` copie l'image du playhead : `NodeAccess::video_pixels`
  laisse le canvas demander les pixels au host, et le webapi répond avec
  `swiftforge_media::frame_at`. Le canvas ne décode jamais de vidéo.
  Test : `a_page_draws_a_video_frame_into_its_canvas`.

Limite, dite dans la matrice : l'image doit être présentée par le moteur. Un
onglet dont le shell peint l'image (ADR 0066) ne présente rien côté moteur, donc
`requestVideoFrameCallback` n'y répond pas encore.

Observation en marge : dans le test, un callback qui change un style ou ajoute un
élément ne se voit pas dans la peinture suivante, et `setTimeout` fait la même
chose. Le test observe donc l'état de l'élément (`muted`, `volume`) et pas les
pixels.

## Sélection de plage dans `contenteditable` et composition IME (2026-12-11)

Les deux limites d'édition encore écrites dans `compat.md` sont fermées.

- Le modèle de `swiftforge-webapi::editing` garde maintenant un couple
  ancre/focus par hôte, pas un caret seul. `Shift`+flèche et `Shift`+`Home`/`End`
  étendent une plage à travers plusieurs nœuds de texte ; une touche imprimable
  la remplace, `Retour arrière`/`Suppr` la supprime en une édition. Les
  événements `beforeinput`/`input` gardent leur ordre.
  Tests : `shift_arrow_selects_a_range_that_typing_replaces`,
  `backspace_deletes_a_range_across_two_text_nodes`.
- `window.getSelection()` lit cette plage en direct : les propriétés de
  `Selection` sont des accesseurs qui interrogent le host
  (`Host::editable_selection`), donc une touche qui déplace le caret est visible
  sans notification. La plage qu'un script pose reste celle qui répond quand
  aucun hôte éditable n'a le focus.
- Une composition IME vit dans `editing/composition.rs` : le texte marqué
  remplace le texte écrit avant (jamais un ajout), avec `compositionstart`,
  `compositionupdate`, `beforeinput`/`input` (`isComposing=true`) et
  `compositionend`. Un commit sans composition ouverte est une édition
  `insertText` ordinaire, que la coquille utilise pour la frappe simple.
  Tests : `a_composition_replaces_its_marked_text_and_ends_once`,
  `a_composition_writes_into_a_contenteditable_host`,
  `text_without_a_composition_is_one_insert_text_edit`.
- Côté coquille, `PageSurfaceView` implémente `NSTextInputClient` : le texte
  marqué part en `sf_page_composition` (nouvelle fonction `sf_*`), un commit
  ferme la composition. `keyDown` garde les touches nommées (Tab, Retour,
  flèches, Échap) pour le moteur et passe le reste au contexte d'entrée, sauf
  pendant une composition.
- La peinture suit : `swiftforge-page` calcule une bande par boîte de texte
  couverte (`caret.rs::a_contenteditable_range_paints_between_its_carets`) et un
  clic dans un hôte à plusieurs nœuds de texte place le caret dans le bon nœud.

Limites dites dans la matrice : `beforeinput` non annulable, Entrée n'est pas un
paragraphe, `execCommand` reste `insertText`, la sélection d'un contrôle texte au
clavier ne s'étend pas, et un script qui fixe `getSelection()` ne déplace pas le
caret du `contenteditable`. La saisie réelle par un IME (japonais ou chinois)
n'a pas été essayée dans l'app : le chemin moteur et la compilation de la
coquille sont vérifiés, pas une frappe dans une fenêtre.

## Picture-in-picture : la fenêtre du shell (2026-12-11)

Le prochain trou de la liste « média absent » est fermé : l'état et les
événements côté moteur, la fenêtre côté coquille.

- **Le moteur exposait la demande mais pas la méthode.** `method_fn`
  (`swiftforge-media/src/element.rs`) ne listait pas `requestPictureInPicture`,
  donc `v.requestPictureInPicture` valait `undefined` et le test FFI qui
  existait déjà échouait. Il est ajouté ; le snapshot portait déjà le drapeau.
- **Cycle complet prouvé** :
  `swiftforge-webapi/tests/media.rs::picture_in_picture_names_the_element_and_exit_fires_the_event`
  suit `document.pictureInPictureEnabled`, la demande, le nom de l'élément,
  `document.exitPictureInPicture()` et `leavepictureinpicture`.
- **La coquille montre la fenêtre** (`macos/Shell/PictureInPicture.swift`,
  ADR 0068) : `AVPictureInPictureController` sur l'`AVPlayerLayer` de
  l'élément. Un protocole `PictureInPicturePresenting` permet aux tests de
  décider sans serveur de fenêtres. `MediaPlayerLayers` démarre la fenêtre quand
  le snapshot la demande, la ferme quand la page sort, et renvoie `pip-exit` au
  moteur quand l'utilisateur ferme la fenêtre (ou quand l'ouverture échoue).
  Un élément que la coquille ne peut pas jouer (une URL `data:`) reçoit aussi
  `pip-exit` : la page ne reste pas dans un mode que rien n'affiche.
- `MediaElement` lit `pictureInPicture` du JSON du snapshot.
- Hors sujet, mais la cible app ne compilait plus avec le SDK courant : la
  conformance `PageSurfaceView: NSTextInputClient` est marquée `@MainActor`
  (`ConformanceIsolation` de Swift 6.2).

Tests : `cargo test -p swiftforge-webapi --test media` → 5 verts ;
`cargo test -p swiftforge-ffi --test media` → 9 verts ;
`PictureInPictureTests` 5, `MediaElementTests` 6 et `MediaPlayerLayersTests` 8
verts (`xcodebuild test-without-building`, cibles seules). Je n'ai pas lancé
l'app : une vraie fenêtre PiP n'a pas été vue à l'écran, seulement les décisions
de la coquille avec une fausse fenêtre.

Docs : ADR 0068, `docs/standards/parity.md` 3.6, `compat.md`,
`engineering/crate-map.md`, `docs/README.md`, et les renvois PiP de 0067 vers
0068 (0067 est BigInt).

Limites : `:picture-in-picture` n'est pas matché par la cascade, il n'y a pas de
bouton PiP dans la chrome, et `document.pictureInPictureEnabled` répond toujours
`true` (le shell macOS est l'hôte de production ; une demande qu'il ne peut pas
servir est refusée par `pip-exit`).

## WebM et Matroska : le conteneur EBML est lu (2026-12-11)

Le deuxième trou de la liste « média absent » est fermé côté moteur.

- `swiftforge-media-codec/src/webm.rs` (nouveau) : lecture EBML réelle —
  en-tête et `DocType` (`webm`/`matroska`), `Segment`, `Info` (échelle de temps
  et durée), `Tracks` (numéro, type, `CodecID`, `CodecPrivate`, taille),
  `Cluster` (`Timecode`, `SimpleBlock`, `BlockGroup`). Le premier `SimpleBlock`
  ou `BlockGroup` porteur d'une image devient un `Sample` ; un bloc lacé est
  refusé plutôt que lu à moitié.
- Codecs : H.264 (`V_MPEG4/ISO/AVC`, `CodecPrivate` = `avcC`), HEVC
  (`V_MPEGH/ISO/HEVC`, `hvcC`), AV1 (`V_AV1`, `av1C` dans `CodecPrivate`),
  VP8 et VP9 (aucun `CodecPrivate`). `Codec::Vp8` est ajouté ; VideoToolbox n'a
  pas de décodeur VP8, `is_supported` répond donc `false`.
- `swiftforge-media` : `Source::Mp4` devient `Source::Coded`, car le même état
  porte un MP4, un WebM ou un Matroska. `load_webm` garde la durée, la taille
  et les échantillons ; il ne démarre le décodeur que si le conteneur fournit un
  enregistrement de configuration. Un VP8/VP9 se charge donc avec
  `readyState=1` et sans erreur : la coquille joue l'URL avec son lecteur
  système (ADR 0066), le moteur ne prétend pas décoder l'image.
- `canPlayType` : `video/webm` et `video/x-matroska` sont reconnus. H.264, HEVC
  et AV1 (si le décodeur est là) répondent `probably` ; VP8/VP9 répondent
  `maybe` (le conteneur est réel, le moteur ne décode pas lui-même). L'ancien
  test MP4 attendait `""` pour WebM : il attend maintenant `maybe`.
- Fixtures : `red-vp8.webm`, `red-vp9.webm`, `red-av1.webm`, `red-h264.mkv`,
  une seconde de rouge 64x64 à 10 fps, commandes dans
  `fixtures/media/README.md`.

Tests :
- `swiftforge-media-codec/tests/webm.rs` → 5 verts (track, taille, durée,
  10 échantillons, clé au premier, configuration avcC/av1C, absence de config
  VP8/VP9, fichier refusé sans conteneur).
- `swiftforge-webapi/tests/media.rs` → 8 verts, dont
  `a_webm_video_reports_its_size_duration_and_codec_support`,
  `a_matroska_h264_video_decodes_its_picture` et
  `a_webm_av1_video_decodes_its_picture` (macOS, image rouge décodée).
- `swiftforge-ffi/tests/media.rs` 9 verts, `swiftforge-page/tests/media.rs`
  4 verts ; `swiftforge-video-decode` 7 + 2 verts.

- **Non vérifié à l'écran** : je n'ai pas lancé l'app sur un WebM. Les tests
  prouvent le moteur et les fixtures, pas la coquille : la lecture par `AVPlayer`
  est une intention, aucune fenêtre n'a montré une vidéo WebM.

Limites : pas de piste audio (AAC/Opus non lus), pas de bloc vidéo lacé, un
`Cluster` de taille inconnue est lu jusqu'à la fin de son parent, et la lecture
WebM par la coquille reste non vérifiée à l'écran (voir ci-dessus).
`canPlayType` ne promet donc que `maybe` pour VP8/VP9.

Docs : `docs/standards/parity.md` 3.6, `compat.md`, `engineering/crate-map.md`,
`plans/agents/04-graphics-media.md`, `fixtures/media/README.md`.

## MSE : premier morceau, un fichier entier par source (2026-12-11)

Le troisième trou de la liste « média absent » a son premier morceau.

- `swiftforge-media/src/media_source.rs` (nouveau) : les `MediaSource` d'une
  page, leur type MIME, leurs octets, une génération incrémentée à chaque
  ajout, et `ended`. L'URL d'objet est `blob:swiftforge/<n>`.
- `swiftforge-webapi/src/media_source.rs` (nouveau) : `new MediaSource()`,
  `addSourceBuffer(type)`, `appendBuffer`, `endOfStream`, les événements
  `updateend`/`error`/`sourceended`, et `URL.createObjectURL` /
  `URL.revokeObjectURL` posés sur le `URL` du moteur JS. Un type non lu lève,
  des octets non-conteneur remplissent `sourceBuffer.error` en
  `NotSupportedError` puis tirent `error`.
- `swiftforge-media/src/element.rs` : pour un `src` `blob:`, l'élément lit les
  octets ajoutés au lieu d'appeler le réseau. Une nouvelle génération recharge ; une source encore vide attend le premier ajout sans erreur ; une URL d'objet
  révoquée donne `MEDIA_ERR_SRC_NOT_SUPPORTED`.
- `resolve_against` laisse passer `blob:` comme `data:` : le snapshot de la
  coquille nomme l'URL d'objet sans la réécrire sous la page.

Tests : `swiftforge-webapi/tests/media.rs` → 11 verts, dont
`a_media_source_appended_bytes_become_the_video_source` (WebM VP9 ajouté,
`duration` 1, `videoWidth` 64, `readyState` 1, `updateend`, `ended`),
`a_media_source_appended_h264_mp4_decodes_its_picture` (macOS : image rouge
décodée) et `a_media_source_refuses_what_it_cannot_read` (type et octets
refusés, jamais une source vide silencieuse).

Limites : un fichier entier par source (pas de segments fragmentés `moof`, un
second ajout est refusé), un seul `SourceBuffer` par source, pas de
`sourceopen`/`sourceclose`, ni `buffered`, `remove()` ou `changeType()`, et pas
de piste audio. La coquille ne peut pas ouvrir l'URL `blob:` : l'image vient du
décodeur du moteur, donc VP8/VP9 n'ont pas d'image par ce chemin.

Docs : ADR 0069, `docs/standards/parity.md` 3.6, `compat.md`,
`engineering/crate-map.md`, `plans/agents/04-graphics-media.md`.

## WebCodecs : premier morceau, `VideoDecoder` (2026-12-11)

Le quatrième trou de la liste « média absent » a son premier morceau.

- `swiftforge-webcodecs` (nouvelle crate) : `VideoDecoder` (`configure`,
  `decode`, `flush`, `close`, `state`, `decodeQueueSize`), `EncodedVideoChunk`
  (`type`, `timestamp`, `data`, `byteLength`) et `VideoFrame` (`codedWidth`,
  `codedHeight`, `format`, `timestamp`, `allocationSize()`, `copyTo()`,
  `close()`). Le décodeur est celui de `swiftforge-video-decode`, le même que
  celui des éléments.
- `configure` lit la chaîne de codec et l'enregistrement de configuration
  (`avcC`/`hvcC`/`av1C`) que la page passe ; un codec non décodable sur la
  machine est refusé par son nom.
- `swiftforge-webapi` dépend de la crate et installe les trois globales ; les
  tests de page sont dans `swiftforge-webapi/tests/webcodecs.rs`.

Tests : `a_video_decoder_turns_a_chunk_into_a_frame_the_page_reads` (macOS :
`avcC` du MP4 rouge, premier échantillon clé, `copyTo` rend le rouge) et
`a_decoder_for_a_codec_this_machine_lacks_is_refused` (cible sans décodeur).

Limites : la sortie arrive dans `decode` (pas de file de décodeur), donc `flush`
répond une promesse déjà tenue ; pas de `VideoEncoder`, pas de
`AudioDecoder`/`AudioEncoder`, pas de `VideoFrame` depuis un canvas ou une
image, pas d'options de rognage/redimensionnement dans `copyTo`, et VP8/VP9 se
configurent seulement depuis un enregistrement que le décodeur de la plateforme
accepte.

- Les octets d'un `EncodedVideoChunk` sont libérés par `decode` : une longue
  lecture ne garde que le chunk en main, `byteLength` reste lisible, et un
  second `decode` du même chunk est refusé.

Docs : ADR 0070, `docs/standards/parity.md` 3.6, `compat.md`,
`engineering/crate-map.md`, `plans/agents/04-graphics-media.md`.

## `captureStream` : premier morceau, une piste vidéo lue en `VideoFrame` (2026-12-11)

Le cinquième trou de la liste « média absent » a son premier morceau.

- `swiftforge-capture` (nouvelle crate) : `captureStream()` rend un
  `MediaStream` avec une piste vidéo vivante (`id`, `kind`, `label`, `enabled`,
  `muted`, `readyState`, `getSettings()`, `stop()`, `getVideoTracks`/
  `getAudioTracks`/`getTracks`/`getTrackById`, `active`, événements
  `addtrack`/`ended`/`inactive`) et `MediaStreamTrackProcessor`, dont le
  `readable.getReader().read()` rend la `VideoFrame` WebCodecs du moment.
- La crate ne connaît ni document ni horloge : la coquille lui passe une
  fermeture qui lit l'élément avec `frame_at`. L'horodatage de la frame est le
  playhead de l'élément, en microsecondes.
- `swiftforge-webapi` dépend de la crate, installe le processeur et ajoute
  `captureStream` aux méthodes d'un `<video>` (`dom/handle/get.rs`).

- `stop()` libère ce que la piste tenait : entrée de `TRACKS`, entrée de
  `STREAMS`, écouteurs, et la fermeture de lecture. Des compteurs de diagnostic
  (`live_tracks`, `live_streams`, `live_listeners`) le rendent visible au test.
- `video.srcObject = stream` joue le flux : l'élément prend l'image courante par
  une fermeture (`first_track_frame`), répond `duration` Infinity et
  `readyState` 4, et `null` rend le `src`. Pour cela, la gestion des sources est
  sortie de `element.rs` vers `source.rs` (le fichier était à 1209 lignes, au-delà
  de la limite) ; il est maintenant à 982 lignes, et `swiftforge-media` ne dépend
  pas de `swiftforge-capture`.

- `srcObject = null` efface le flux et rend le `src` : l'élément recharge
  l'attribut comme avant le flux (`clearing_src_object_gives_the_src_back`).
  Après un `stop()` du flux capturé, l'élément qui le jouait garde sa dernière
  taille, ne peint plus de nouvelle image et ne tire pas `ended`.

Tests : `swiftforge-webapi/tests/capture.rs` → 4 verts :
`a_video_element_captures_a_live_video_track` (piste, taille, stop et
événements, absence sur `<audio>`, nouvelle piste à chaque appel, compteurs à
zéro après `stop`), `a_captured_track_reads_the_elements_picture` (macOS :
lecture à 0,3 s, frame 64x64 rouge, `done` après `stop`),
`a_video_plays_a_captured_stream_through_src_object` (macOS : les deux éléments
peignent l'image rouge) et `clearing_src_object_gives_the_src_back` (macOS :
`srcObject = null`, puis la durée et l'image du `src`). Les tests média restent
verts (webapi 11, ffi 9, page 4).

Limites : pas de file d'images (une lecture entre deux images rend la même), une
lecture avant la première image rejette en `InvalidStateError`, pas de piste
audio, `captureStream` absent sur `<audio>`, et pas de `MediaRecorder` ni
`RTCPeerConnection` : le flux se lit et se joue, il ne s'enregistre pas encore.

Docs : ADR 0073, `docs/standards/parity.md` 3.6, `compat.md`,
`engineering/crate-map.md`, `plans/agents/04-graphics-media.md`.

## Le collecteur quitte l'interpréteur (2026-12-11)

La famille `runtime/gc` sort derrière un contrat, comme ADR 0053 le demandait.

- `swiftforge-js-gc` (1 253 lignes) porte le registre, la passe de trial
  deletion bornée, le prune, les réglages et les statistiques. Crate feuille :
  aucun `Value`, aucun `Env`, aucune crate du workspace.
- Contrat : `GcNode { edges, clear }`, objet-safe, et `GcCell` pour un conteneur
  cellé, avec l'impl générique sur `RefCell<T>`. `NodeId`/`NodeKind` restent
  l'identité d'une passe.
- `swiftforge-js` garde les bords (`runtime/gc/nodes.rs`), le `RootSet` et le
  probe `SF_GC_ROOTS`. Les chemins `crate::runtime::gc::…` restent ;
  `count-alloc` repasse par `set_alloc_counter`.
- `proto::push_fn_entry_values` prend `*const Function` : un `GcNode` voit
  `&Function`, pas le `Rc`.
- Même passage : l'API de `swiftforge-js-intl` est serrée. Modules privés,
  surface unique à la racine (1 291 lignes), shims qui énumèrent leurs
  réexports.

Mesures : `swiftforge-js` 26 290 lignes (`src/` 19 682 + `tests/` 6 608),
résidu 6 290 au-dessus du plafond. Tests : `cargo test -p swiftforge-js` vert
avant le formatage final, `--test gc` 13/13 après, `-p swiftforge-js-intl` 9/9,
`cargo check -p swiftforge-js --examples` vert. `cargo check --workspace` échoue
sur `swiftforge-capture`, modifié par un autre flux.

Docs : ADR 0074, ADR 0072 (chiffres), `engineering/crate-map.md`,
`standards/gc.md`.

## Les aides UTF-16 quittent l'interpréteur (2026-12-11)

`runtime/strings.rs` mêlait deux responsabilités. La moitié texte sort.

- `swiftforge-js-text` (255 lignes) porte la longueur en unités UTF-16, l'unité
  à un index, la tranche par unités, l'index de caractère et le cache ASCII,
  plus `fmt_number_pub`/`format_radix`. Crate feuille, sans dépendance ; surface
  unique à la racine, modules privés.
- `runtime/strings.rs` (208 lignes) garde la moitié `Value` : `lastIndex`, les
  tableaux de `match`, les groupes nommés, `percent_decode`. Il réexporte les
  noms déplacés, donc les chemins `crate::runtime::…` restent.
- `utf16_unit_at`, sans appelant, disparaît avec la moitié texte.

Mesures : `swiftforge-js` 26 077 lignes (`src/` 19 469 + `tests/` 6 608),
résidu 6 077. Tests : `--test strings_and_encoding` 7/7, `--test gc` 13/13,
sans assertion modifiée.

Docs : ADR 0075, `engineering/crate-map.md`.

## Un contrat d'hôte pour les fonctions natives (2026-12-11)

Premier pas du changement de `NativeFn`. Le type prend encore `&mut Interpreter` ;
le contrat qu'il prendra est en place et testé.

- `runtime/native.rs` (159 lignes) déclare `NativeHost` avec les opérations que
  les built-ins, les méthodes et le générateur appellent déjà : appels et
  construction, lecture/écriture de membre, clés, conversions, promesses, `eval`,
  valeur d'erreur, pile de diagnostic — 36 méthodes et 3 accesseurs.
- `Interpreter` l'implémente par délégation. La liste est écrite une fois ; une
  macro génère le trait et l'implémentation.
- Un test (`runtime::native::tests::the_host_contract_forwards_to_the_interpreter`)
  lit un membre et crée une promesse à travers le contrat.

Passage au crible des trois déplacements du tour :

- `swiftforge-js-gc` : `remove_dead` remplace le bloc dupliqué de `prune_window`
  et de `prune_tail`.
- `runtime/gc/nodes.rs` : un seul `id(kind, rc)` remplace les quatre
  constructeurs de `NodeId`.
- `runtime/gc.rs` : un réexport inutilisé de `id_of_value` disparaît.
- `swiftforge-js-intl` et `swiftforge-js-text` : rien à retirer ; leurs surfaces
  sont déjà minimales.

Mesures : `swiftforge-js` 26 241 lignes (`src/` 19 633 + `tests/` 6 608), soit
6 241 au-dessus du plafond. Le contrat ajoute 164 lignes ; c'est une exception
nommée dans l'ADR 0076, que le basculement paiera. Tests : `--lib runtime::native`
1/1, `--test gc` 13/13.

Docs : ADR 0076.

## `NativeFn` passe au contrat d'hôte (2026-12-11)

Le basculement est fait : une fonction native ne nomme plus `Interpreter`.

- `NativeFn = Box<dyn Fn(&mut dyn NativeHost, Value, Vec<Value>) -> Result<Value>>`.
  `NativeHost` gagne les opérations que les appelants demandaient :
  `run_reaction`, `promise_then_chain`, `set_current_module`,
  `native_construct`, `enqueue`, `resume_generator` et `drive_generator`.
- `Microtask` prend aussi `&mut dyn NativeHost` : la file de microtâches ne
  nomme plus l'interpréteur.
- Le générateur reste dans la crate ; deux points d'entrée du contrat le
  laissent piloter `next`/`throw`/`return` sans exposer `Interpreter`.
- Appelants adaptés : `member/string.rs`, `member/array_methods.rs`,
  `builtins/object.rs`, `builtins/collections.rs`, `clone.rs`, `bigint::boxed`,
  `builtins/shared_memory.rs`, `objects.rs`, `generator/drive.rs`. Les crates
  dépendantes annotent `&mut dyn swiftforge_js::runtime::native::NativeHost` :
  `webaudio`, `webcodecs`, `canvas`, `cache-storage`, exemple `test262_run`.

Mesures : `swiftforge-js` 26 344 lignes (`src/` 19 736 + `tests/` 6 608),
6 344 au-dessus du plafond. Tests : suite `swiftforge-js` verte, exemples et
`--tests` des quatre crates dépendantes compilent.

Reste : `Env`/`Scope` puis `Chunk` hors de `value.rs`, ensuite la crate de
valeurs et les deux familles.

Simplification du contrat : une seule liste alimente le trait et son
implémentation. L'arm `@field` génère la paire get/set d'un champ `Copy` ;
`enqueue`, `drive_generator` et `resume_generator` sont passés dans la liste
`@mut`, donc plus de forwarder écrit à la main. `runtime/native.rs` : 211 lignes.

## `Env` et `Scope` sortent de `runtime.rs` (2026-12-11)

Étape 3 de l'ADR 0076, première moitié : `src/env.rs` (131 lignes) porte `Env`,
`Scope` et `enclosing_var_scope`. `runtime.rs` les réexporte, donc les chemins
`crate::runtime::Env` et `crate::runtime::Scope` continuent de résoudre.
`value.rs` nomme `crate::env::Env` : il ne reste que `Chunk` comme dépendance
vers `runtime`. Les champs de `Scope` sont `pub(crate)` parce que le collecteur
les lit dans `runtime/gc/nodes.rs`. La création d'un scope passe toujours par
`runtime::gc` ; cette dépendance partira avec la crate de valeurs.

Mesures : `swiftforge-js` 26 350 lignes (`src/` 19 742 + `tests/` 6 608).
Suite `swiftforge-js` verte (13 + 20 + 5 + 23 + 11 + 6 + 6 + 10 + 9 + 3 tests).

Reste : la crate de valeurs et les deux familles.

## `Chunk` et le contrat sortent de `runtime` (2026-12-11)

Fin de l'étape 3 de l'ADR 0076 : `value.rs` ne nomme plus aucun type de
`runtime`.

- `src/chunk.rs` (115 lignes) porte `Instr` et `Chunk`. `runtime::bytecode` les
  réexporte, donc `crate::runtime::bytecode::Chunk`, `compile` et le VM ne
  changent pas.
- `src/host.rs` (212 lignes) porte le trait `NativeHost` et son implémentation
  pour `Interpreter`, à côté de `NativeFn`. `runtime/native.rs` devient un
  réexport de 6 lignes, donc l'ancien chemin résout encore. Les champs
  `global` et `current_module` de `Interpreter` passent `pub(crate)` pour que
  l'implémentation générée les lise depuis le nouveau module.
- `value.rs` appelle encore `runtime::gc` et `runtime::bigint` pour des
  fonctions, mais ne nomme plus de type de `runtime`. `crate::host::NativeHost`
  et la racine restent publics.

Mesures : `swiftforge-js` 26 372 lignes (`src/` 19 764 + `tests/` 6 608).
`runtime.rs` perd 118 lignes, `runtime/bytecode/mod.rs` 126. `src/chunk.rs`
n'est pas passé à `rustfmt` : c'est un déplacement octet pour octet, et
`rustfmt` éclaterait les variantes de `Instr`.

Suite `swiftforge-js` verte (13 exécutables). `--tests` des quatre crates
dépendantes compile. `swiftforge-js-gc`, `-text` et `-intl` verts.

Reste : la crate de valeurs (avec le contrat) et les deux familles.

## Crate de valeurs : tentative arrêtée (2026-12-11)

Le contrat ne nomme plus `Context` : il demande `module_source` et
`page_identity`, et les trois appelants (`builtins/collections.rs`,
`builtins/install.rs`) passent par lui. Le trait peut donc vivre hors de
l'interpréteur.

J'ai créé `swiftforge-js-value` et déplacé `Value`, `Env`, `Chunk`, le contrat,
le demi-collecteur typé et les règles BigInt. `cargo check` a rendu **264
erreurs** : les méthodes inhérentes de `Value` (`as_object` dans
`runtime/objects.rs`, les conversions de `runtime/strings.rs`, les aides de
`member/*`, `proto.rs`) vivent dans `runtime`, et un `impl Value` hors de la
crate qui définit `Value` est illégal. J'ai tout annulé (`/tmp/bipbro-js-src`
restauré) : l'arbre est propre et `cargo test -p swiftforge-js` passe.

Ordre qui reste, avant `builtins` et `generator` :

1. Rassembler les `impl Value` / `impl Function` / `impl Object` épars dans le
   modèle de valeurs, sans changer le comportement.
2. Créer la crate de valeurs avec le trait, puis déplacer `builtins`.
3. Déplacer `generator` ; son pilotage reste derrière le contrat.

Docs : ADR 0076.

## Un `<video>` charge sa source au document (2026-12-11)

Le renderer confiné ne peint pas l'image d'une vidéo : le lecteur de la coquille
la montre (ADR 0066), et le renderer pose `video_paint(false)`. Donc rien sur ce
chemin ne lisait une propriété média, `ensure_loaded` ne partait jamais :
`loadedmetadata` ne venait pas, et la coquille n'avait pas d'URL à jouer.

- `swiftforge-media` : `start_load(dom, node)` démarre la sélection de source
  maintenant, comme le fait un navigateur au document.
- `swiftforge-webapi` : `WebContext::start_media_loads()` parcourt `media_nodes`
  et appelle `start_load`.
- `swiftforge-page` : `fire_load_events` appelle `start_media_loads` avant les
  gestionnaires, donc avant que `load` n'atteigne un script.

Test : `swiftforge-renderer/tests/media_load.rs::a_video_loads_its_source_when_the_page_is_ready`
(renderer confiné, vidéo `data:`, aucun script qui lit une propriété) : le texte
peint et `loadedmetadata` arrive à `readyState` 1. Il remplace le diagnostic
temporaire `tmp_media_diag.rs`. Vert dans un worktree sur `dbc62ea` : 1 test,
1,24 s. L'arbre principal ne compile pas pendant le refactor `NativeHost` d'un
autre agent, donc le test n'y a pas encore tourné.

À l'écran, renderer confiné, `http://127.0.0.1:8767/test.html` : la page peint,
la vidéo HTTP devient rouge (serveur avec `Range`), et le journal donne
`from: 64x64 readyState=1`, `track: video readyState=live`,
`to: 0x0 duration=Infinity readyState=2`. La boîte `srcObject` reste noire et la
lecture du processeur rejette : le renderer ne décode pas (ADR 0066).

Reste : une image pour `captureStream` dans le renderer confiné demande un
service média ou des images RGBA fournies par la coquille.

Docs : `parity.md` 3.6, `compat.md`.

## L'image que la page lit vient de la coquille (2026-12-12)

Dans le renderer confiné, `captureStream` refusait la lecture : ce processus ne
décode aucune image (ADR 0066), donc `frame_at` n'avait rien à rendre. La suite
du point précédent est faite : la coquille prête l'image qu'elle peint.

- L'élément note que la page veut son image : `captureStream()`,
  `drawImage(video)` et le chemin du canvas appellent
  `swiftforge_media::request_picture`. Le snapshot média porte `needsPicture`.
- La coquille lit ce drapeau sur l'élément, ajoute un `AVPlayerItemVideoOutput`
  au lecteur, copie l'image du playhead, la convertit de BGRA en RGBA et
  l'envoie par `sf_page_media_picture`. Le renderer la range avec
  `swiftforge_media::set_picture` (clé `(document, node)`), et `frame_at` s'en
  sert quand le décodeur du moteur n'a rien. Un `AVPlayer` en pause prête
  toujours l'image qu'il montre ; un lecteur sans image ne prête rien.
- Une taille qui ne correspond pas aux octets est refusée aux trois étages
  (crate média, requête IPC, ABI). Une lecture avant la première image rend
  toujours `InvalidStateError` : rien n'est inventé.
- Test : `swiftforge-renderer/tests/media_picture.rs::a_page_reads_the_picture_its_host_lends_the_element`
  (renderer confiné normal : refus, puis image rouge 64x64 lue par le track de
  `captureStream`).
- Docs : ADR 0077, `parity.md` 3.6, `compat.md` (`captureStream`), la ligne
  `swiftforge-media` de `crate-map.md`.
- Vu à l'écran le 2026-12-12 (renderer confiné, page servie en HTTP) : la
  coquille a prêté 367 images en 20 s et le moteur les a rangées, mais la page
  lisait toujours `InvalidStateError` : ses 1002 lectures ont toutes eu lieu
  avant le premier prêt, parce que la coquille n'apprend la demande qu'avec une
  frame peinte, et cette page lisait dans un seul rendu. Le chemin marche, le
  moment de la demande reste à régler (un message du renderer au moment de la
  demande, ou une lecture qui attend l'image du host).
- Limites : une URL `data:` reste sans image (le lecteur de la coquille ne
  l'ouvre pas) ; la copie n'est pas encore limitée en fréquence ni passée par la
  mémoire partagée ; l'image lue est celle du playhead du lecteur.

## `MediaRecorder` enregistre le son, et `Blob` arrive (2026-12-12)

La famille média savait lire un flux ; elle sait maintenant en écrire le son.

- `Blob` (`swiftforge-webapi/src/blob.rs`), objet hôte : `new Blob(parts,
  { type })` avec des chaînes, des `ArrayBuffer` et des vues typées, `size`,
  `type`, `text()`, `arrayBuffer()`, `slice(start, end, type)`. Les octets sont
  copiés à l'entrée et rendus tels quels ; une liste de parties au-delà de
  64 Mio est refusée. Pas de `File`, de `FileReader` ni de
  `URL.createObjectURL`.
- `MediaRecorder` (`swiftforge-webapi/src/recorder.rs`) : `start`, `stop`,
  `requestData`, `state`, `stream`, `mimeType`, `onstart`/`onstop`/
  `ondataavailable`. La prise est le PCM de la piste audio du flux, écrite en
  un `audio/wav` mono 16 bits au taux du flux. `swiftforge-capture` garde la
  source audio de la piste et répond `recording_audio(stream_id)`.
- Pas d'encodeur vidéo dans l'arbre : un `mimeType` `video/*` (ou autre que
  `audio/wav`) est refusé à la construction, avec un message qui commence par
  `NotSupportedError`. L'erreur est un `Error`, pas encore une `DOMException`.
- `start(timeslice)` enregistre toute la prise et la remet à `stop()` : aucun
  morceau sur minuterie. Pas de `pause`/`resume`, et seuls les attributs
  `on<événement>` se déclenchent (pas d'`addEventListener` sur un
  enregistreur).
- Tests : `swiftforge-host-tests/tests/blob.rs` 2 verts,
  `tests/recorder.rs` 2 verts, plus `tests/capture.rs` 8 verts inchangés.
- Docs : ADR 0082, `compat.md` (ligne `MediaRecorder` + `Blob`),
  `standards/js/host-objects.md` (lignes `Blob` et `MediaRecorder`).
- Reste à faire : la prise vidéo (il faut un encodeur : VideoToolbox côté
  coquille ou un encodeur interne) et `RTCPeerConnection` (SDP, ICE,
  DTLS/SRTP), qui n'est pas commencé.
