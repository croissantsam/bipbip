# Plan — Parité fonctionnelle avec Chrome (priorisé, tests d'abord)

Date : 2026-12-09. Statut : **étapes 1 et 2 faites** (2026-12-09, 2026-12-11) ;
**étape 3 partielle** (`object-fit`/`object-position` faits le 2026-12-11 ; la
fusion des marges était déjà faite et testée) ; **étape 5 partielle**
(WebSocket et Worker dédié) et **étape 12 partielle** (plein écran) depuis le
2026-12-11 ; les autres étapes ne sont pas commencées.

Objectif : **parité complète avec Chrome** sur trois axes mesurables —
couverture, vitesse, sûreté. Toute capacité que Chrome possède et que SwiftForge
n'a pas est une étape ci-dessous, jamais une exclusion : les étapes 8 à 15
portent ce que la v1 laissait dehors.

Ce plan ne remplace pas `docs/plans/google-com.md` (une page cible) ni
`docs/plans/streaming-hydration.md` (un framework cible). Il donne l'ordre de
travail entre les deux.

## Règles de lecture

1. **Un test d'abord.** Chaque étape nomme le test qui la prouve. Le test est
   écrit rouge, puis l'étape est finie quand il passe par le chemin normal du
   moteur (`AGENTS.md`, règles 2 et 3).
2. **Un test nommé, pas un test générique.** Le nom est une phrase en minuscules
   séparée par `_`, et son commentaire dit pourquoi il existe.
3. **La matrice suit.** La même change met à jour la ligne de
   `docs/standards/*.md` avec le nom du test. Une étape sans ligne de matrice
   n'est pas finie.
4. **Aucun chiffre sans run.** Une étape de performance n'est finie qu'avec une
   section datée dans `docs/performance/speedometer-run.md` (commande, matériel,
   date). Une impression ne compte pas.
5. **Aucune spécialisation.** Aucun cas particulier pour Speedometer, pour un
   site, ou pour une URL de test. Si le moteur ne peut pas, on écrit l'échec.

## Vue d'ensemble

L'effort est donné en ordre de grandeur, pas en date : **S** (< 1 semaine),
**M** (1–4 semaines), **L** (> 1 mois, plusieurs crates).

| # | Étape | Débloque | Effort | Dépend de |
|---|---|---|---|---|
| 1 | Canvas 2D | graphiques, cartes, libs de chart | M | — |
| 2 | Édition de texte + focus clavier | éditeurs, champs riches, formulaires | L | — |
| 3 | CSS visible : transitions, webfonts, images | design systems, animations | L | — |
| 4 | Réseau : HTTP/2, parallélisme, cache disque | vitesse de chargement, sites réels | L | — |
| 5 | API de plateforme : WebSocket, Worker, IndexedDB | apps temps réel, hors-ligne | L | 4 (broker) |
| 6 | Performance : bytecode, puis composition GPU | fluidité, Speedometer | L | 1–5 (couverture) |
| 7 | Sûreté, accessibilité, coquille | usage quotidien | M–L | 1–6 |

Ordre choisi : ce qui empêche une page de **fonctionner du tout** passe avant ce
qui la rend **plus rapide**. Un JIT sur un moteur qui ne sait pas peindre un
canvas optimise la mauvaise chose.

## Étape 1 — Canvas 2D

Pourquoi : `Canvas` absent bloque les libs de chart, les cartes, les jeux, et une
partie des pubs et des vérifications anti-robot. C'est le manque le plus visible
pour un utilisateur.

Travail :

- `swiftforge-dom` : élément `<canvas>` avec `width`/`height` par défaut 300×150.
- `swiftforge-webapi` : `getContext('2d')` renvoie un contexte réel, ou `null`
  pour un type non supporté (pas d'objet factice).
- `swiftforge-render` : cible de raster par canvas, réutilise le raster logiciel
  existant ; le canvas devient une image dans le display list.
- `swiftforge-display` : opération de peinture d'image avec son rectangle.
- Surface minimale visée : `fillRect`, `clearRect`, `strokeRect`, `beginPath` +
  `moveTo`/`lineTo`/`arc`/`closePath`, `fill`, `stroke`, `fillStyle`,
  `strokeStyle`, `lineWidth`, `save`/`restore`, `translate`/`scale`/`rotate`,
  `drawImage`, `getImageData`, `putImageData`, `measureText`.
- `toDataURL` et `getImageData` sont des chemins de lecture : ils doivent être
  contrôlés par la politique d'origine avant d'exister (voir étape 7).

Test de preuve (chemin normal, page → pixels) :

- `swiftforge-page/tests/canvas.rs::a_filled_rect_reaches_the_page_pixels` —
  un `fillStyle` bleu sur un `fillRect(10, 10, 40, 20)` peint du bleu à
  l'intérieur du rectangle et rien à l'extérieur.
- `swiftforge-webapi/tests/canvas_context.rs::get_context_2d_returns_a_context_and_an_unknown_type_returns_null` —
  un contexte réel, pas un stub.
- `swiftforge-page/tests/canvas.rs::draw_image_copies_the_source_pixels` —
  `drawImage` d'une image `data:` place ses pixels dans le rectangle.

Critère de fin : les trois tests passent ; `compat.md` gagne une ligne
`Canvas 2D` avec le premier test ; `js.md` ligne 144 est corrigée (Canvas sort de
la colonne ❌ ; WebGL y reste).

**Fait le 2026-12-09.** Les quatre tests passent (`a_filled_rect_reaches_the_page_pixels`,
`draw_image_copies_the_source_pixels`, `get_context_2d_returns_a_context_and_an_unknown_type_returns_null`,
`a_drawn_rect_reads_back_through_get_image_data`), plus
`a_canvas_without_a_script_stays_transparent`. Ce qui reste absent est écrit dans
`compat.md` : `fillText`/`strokeText`, `measureText` (largeur 0), dégradés et
`toDataURL`, `lineCap`/`lineJoin`/pointillés, et un côté limité à 4096 px. Un
canvas dans une `<iframe>` n'est pas peint : seules les surfaces du document
principal sont relevées.

Note : WebGL n'est **pas** dans cette étape. Une surface OpenGL logicielle est un
chantier séparé, à traiter après la composition GPU (étape 6b).

## Étape 2 — Édition de texte et focus clavier

Pourquoi : sans `contenteditable`, `selectionStart` et caret, aucun éditeur, aucun
champ riche, aucun brouillon de mail. Le web interactif s'arrête là.

Travail :

- `swiftforge-webapi` : modèle d'édition par nœud (point d'insertion, sélection
  de plage), `beforeinput` → mutation DOM → `input`, `contenteditable` hérité,
  `isContentEditable`.
- `swiftforge-webapi` : `selectionStart`, `selectionEnd`, `setSelectionRange`,
  `selectionDirection` sur les contrôles de texte.
- `swiftforge-page` : routage des touches vers l'élément focalisé, édition de la
  zone `contenteditable`, `execCommand` limité (`bold`, `italic`, `insertText`,
  `insertParagraph`) et dit comme limité.
- `swiftforge-display` : caret et sélection peints dans le display list (donc
  soumis au damage tracking, pas de repaint complet).
- Focus système : `Tab`/`Shift-Tab` suivent l'ordre du document et sautent les
  éléments non focalisables ; anneau de focus peint par le moteur.

Tests de preuve :

- `swiftforge-webapi/tests/contenteditable.rs::typing_into_a_contenteditable_inserts_a_character_at_the_caret` —
  un caractère tapé apparaît au bon endroit, au milieu du texte et pas à la fin.
- `swiftforge-webapi/tests/text_control_selection.rs::set_selection_range_selects_the_given_characters` —
  `[2, 5]` sélectionne exactement trois caractères, et la lecture les rend.
- `swiftforge-webapi/tests/input_events.rs::an_edit_fires_beforeinput_then_input` —
  l'ordre des deux événements, et la mutation déjà visible dans le second.
- `swiftforge-page/tests/caret.rs::the_caret_is_painted_where_the_document_says` —
  quatre pixels de caret à la position attendue, et ailleurs intacts.
- `swiftforge-page/tests/focus_order.rs::tab_moves_focus_to_the_next_focusable_element` —
  deux champs, un `disabled`, dans l'ordre ; `Shift-Tab` revient.

Critère de fin : les cinq tests passent, `accessibility.md` met à jour sa phrase
« Tab / Shift-Tab do not move focus », `js.md` corrige la ligne
`selectionStart`/`contenteditable`.

Dette acceptée : pas d'IME, pas de composition de caractères asiatiques, pas de
glisser-déposer de texte dans cette étape. À noter explicitement dans la matrice.

**Fait le 2026-12-11.** La matrice est mise à jour (`parity.md` 3.5, 3.11,
`compat.md`, `js/host-objects.md`, `accessibility.md`). Ce qui existe et le test
qui le prouve :

- Le modèle d'édition vit dans `swiftforge-webapi/src/editing.rs` : sélection
  UTF-16 par contrôle (`selectionStart`/`selectionEnd`/`selectionDirection`,
  `setSelectionRange`), caret par hôte `contenteditable`, et l'ordre
  `beforeinput` → mutation → `input`. `apply_key` planifie l'édition sans tenir
  d'emprunt du document pendant qu'un listener tourne, puis l'applique.
- Un clic place le caret (x → offset par le même shaper que la ligne), une
  touche insère ou supprime, Entrée insère un saut de ligne dans un `textarea`,
  et `document.execCommand('insertText')` insère au caret. Les autres commandes
  répondent `false` plutôt que de faire autre chose sous le même nom.
- Une valeur d'`<input>` se peint dans sa boîte, avec les glyphes de la page ;
  le caret, la bande de sélection et l'anneau de focus sont ajoutés à la liste
  d'affichage, donc leur coût est leur propre rectangle.
- `Tab`/`Shift+Tab` parcourent les éléments focalisables dans l'ordre du
  document, sautent `disabled` et `tabindex="-1"`, tournent aux extrémités, et
  `document.activeElement` suit. La coquille envoie maintenant `Tab` (keyCode 48)
  et `Shift+Tab` au moteur.

Deux corrections de la même passe, chacune avec son test :

- Un `textarea` soumet la valeur que lit `.value` (son contenu texte, jamais un
  attribut `value` périmé). `forms.rs::a_textarea_submits_the_value_that_value_reads`
  : le balisage porte `value='stale'`, le texte vaut `old`, une touche ajoute
  `X`, et la requête porte `t=oldX`.
- L'anneau de focus du moteur ne double pas un `outline` déjà écrit par la page :
  une boîte qui peint son propre anneau n'en reçoit pas un second.
  `focus_order.rs::the_engine_ring_does_not_double_an_authored_outline` : un
  `#a:focus { outline: 4px solid #00ff00 }` peint le vert et aucun pixel de
  l'anneau du moteur ; un `#b` sans outline reçoit l'anneau.

Tests : `contenteditable.rs` (3), `text_control_selection.rs` (2),
`input_events.rs` (2), `caret.rs` (2), `focus_order.rs` (2), `forms.rs` (6) ;
`keyboard.rs`, `focus_rules.rs`, `webapi` et `layout` passent inchangés. Le caret est une barre
de 2 px sur la hauteur de ligne (le plan disait « quatre pixels ») : une barre
visible est plus utile qu'un point de test.

**Sélection de plage et IME (2026-12-11).** Une sélection dans
`contenteditable` se construit avec `Shift`+flèche et `Shift`+`Home`/`End`,
traverse plusieurs nœuds de texte, et une touche ou `Retour arrière` la
remplace ; chaque boîte de texte couverte peint sa bande. `getSelection()` lit
cette plage en direct depuis le moteur (accesseurs, pas un instantané). Un IME
écrit du texte marqué qui se remplace lui-même : `sf_page_composition` le pose
en `insertCompositionText` avec `isComposing`, et
`compositionstart`/`compositionupdate`/`compositionend` l'entourent. La coquille
macOS passe par `NSTextInputClient`, donc la saisie japonaise et chinoise arrive
par le même chemin. Tests : `contenteditable.rs` (6 pour la plage et la
composition), `caret.rs::a_contenteditable_range_paints_between_its_carets`.

**Sélection à la souris et candidat IME au caret (2026-12-11).** Un glisser sur
le texte sélectionne l'intervalle entre le point de départ et le pointeur
(`sf_page_select`), dans un contrôle comme dans un `contenteditable`, et une
touche le remplace. Un `Shift`+clic étend la sélection depuis son ancre
(`sf_page_extend_selection`). La coquille envoie ce glisser comme un pan ; aucun
des deux gestes ne retarde les événements de l'autre, et un pan ne commence
qu'après trois pixels, donc un clic place encore le caret et suit un lien. Le cadre du caret part avec la frame
(`sf_page_caret_rect`) : `NSTextInputClient.firstRect` place la liste de
candidats à cet endroit, au lieu du milieu de la surface. Tests :
`caret.rs::dragging_across_text_selects_the_range_it_covers`,
`the_caret_box_answers_where_the_caret_paints`,
`CaretWindowTests::testTheCandidateWindowOpensAtTheCaret` (le rectangle renvoyé
par `firstRect`, en coordonnées écran).

Vérifié dans l'app lancée sur une page locale, avec de vrais événements souris :
un clic place le caret, un glisser sélectionne la plage, un `Shift`+clic l'étend,
et une touche remplace la plage. La même app, avec le clavier japonais
« Romaji », affiche le texte marqué, le convertit, ouvre la liste de candidats
au caret et pose le texte choisi dans la page.

**Le texte marqué arrive en `NSAttributedString` (2026-12-11).** Kotoeri remet
le texte marqué et le commit sous forme d'`NSAttributedString`, pas de `String`.
`PageSurfaceView` ne lisait que `String` : chaque touche devenait une mise à
jour vide, donc rien ne s'affichait pendant la composition. Le client lit
maintenant les deux formes
(`IMEClientTests::testAnAttributedMarkedCandidateReachesThePage`).

Une limite reste : un test unitaire ne peut pas piloter un `NSGestureRecognizer`.
Hors d'une vraie session d'événements, l'état reste `possible` même quand on lui
remet les événements à la main.

Reste ouvert et écrit dans la matrice : `beforeinput` annulable, Entrée comme
paragraphe, `bold`/`italic`/`insertParagraph`, un script qui déplace le caret
du `contenteditable` via `getSelection()`, correction orthographique,
glisser-déposer, remplissage automatique.

## Étape 3 — CSS visible : transitions, webfonts, images

Pourquoi : c'est la couche où une page « se voit » mal. Sans transitions, une
interface paraît cassée ; sans `@font-face`, la typographie est fausse ; sans
`object-fit`, les images sont déformées.

Travail, dans cet ordre (du moins risqué au plus risqué) :

1. `object-fit` / `object-position` (`swiftforge-layout`) : quatre valeurs.
2. Radii par coin et elliptiques (`swiftforge-css`, `swiftforge-display`).
3. `filter` et `backdrop-filter` : `blur`, `brightness`, `grayscale`, `opacity`
   (`swiftforge-render`, filtre logiciel sur la région peinte).
4. Pseudo-éléments `::placeholder`, `::marker`, `::selection`.
5. `@font-face` (`swiftforge-text` + `swiftforge-net`) : charger le fichier,
   l'enregistrer auprès du backend de métriques (ADR 0011), l'utiliser dans la
   famille. Platform library autorisée (CoreText) et documentée comme telle.
6. Transitions (`swiftforge-page`) : `transition-property`, `-duration`,
   `-timing-function`, `-delay` ; interpolation par le clock des frames ; une
   transition interrompue repart de la valeur courante.
7. En dernier : `float` et fusion des marges (`swiftforge-layout`). Ce sont les
   deux changements qui peuvent régresser tout le reste ; ils passent en dernier
   et exigent `cargo test --workspace --no-fail-fast` vert.

Tests de preuve :

- `swiftforge-page/tests/object_fit.rs::a_contain_image_keeps_its_ratio_inside_the_box` —
  une image 2:1 dans une boîte 1:1 est centrée avec des bandes vides.
- `swiftforge-page/tests/transitions.rs::a_width_transition_reaches_the_end_value_after_its_duration` —
  trois frames (début, milieu, fin) aux valeurs attendues, avec la tolérance
  d'arrondi en pixels ; la fin ne bouge plus après la durée.
- `swiftforge-page/tests/transitions.rs::an_interrupted_transition_starts_from_the_current_value` —
  la frame suivante part de la valeur peinte, sans saut.
- `swiftforge-text/tests/webfonts.rs::a_face_from_a_data_url_is_used_for_its_family` —
  la même chaîne mesurée avec la police du système et avec la police chargée
  donne deux largeurs différentes, et la largeur est stable entre deux frames.
- `swiftforge-page/tests/filters.rs::a_blur_softens_the_edge_of_a_box` —
  un bord net devient une rampe de valeurs sur quelques pixels.
- `swiftforge-layout/tests/float.rs::a_floated_box_shifts_the_text_beside_it`.
- `swiftforge-layout/tests/margin_collapsing.rs::adjacent_margins_collapse_to_the_larger`.

Critère de fin : tous verts ; `css.md` « Not supported » perd cinq entrées ;
`layout.md` perd `float` et « Margin collapsing ».

**Fait le 2026-12-11 (partiel).** `object-fit` (`fill`, `contain`, `cover`,
`none`, `scale-down`) et `object-position` (mots-clés, pourcentages, px/em)
s'appliquent à `<img>` et au `<svg>` inline : la photo garde son rapport dans la
boîte, la position se règle sur l'espace libre, et `cover` est découpé à la boîte
de contenu. Tests :
`swiftforge-page/tests/object_fit.rs::a_contain_image_keeps_its_ratio_inside_the_box`,
`object_position_right_shows_the_right_edge_of_a_covered_image`. Le rect ajusté
est calculé à la peinture (`fitted_rect` dans
`swiftforge-page/src/interactive/images.rs`) et le rasteriseur échantillonne
depuis l'origine réelle du rect, y compris négative
(`swiftforge-render/src/software/fill.rs`).

**Polices web (2026-12-11).** Un `@font-face` dont le `src` est un `data:` URL
est décodé et enregistré auprès de CoreText avant la cascade
(`swiftforge-page/src/interactive/fonts.rs`, `swiftforge-text/src/webfonts.rs`) :
la famille déclarée est celle que le layout mesure et que la coquille peint.
Tests : `swiftforge-text/tests/webfonts.rs::a_registered_face_is_used_for_its_family`,
`swiftforge-page/tests/webfonts.rs::a_face_from_a_data_url_is_used_for_its_family`.
Un parseur de déclarations coupait le `;` de `;base64` : corrigé
(`swiftforge-css/tests/font_faces.rs::a_data_url_source_keeps_the_semicolon_inside_the_url`).
Un `src` `http(s)` n'est pas encore récupéré.

**Rayons par coin et elliptiques (2026-12-11).** `border-radius` accepte une
à quatre valeurs, un `/` pour les rayons verticaux, `px`/`em`/`%` et les quatre
longhands. Un pourcentage attend la taille finale de la boîte (il se mesure sur
elle), puis la règle CSS réduit tous les rayons d'un même facteur quand deux
rayons d'un côté le dépassent. Le fond et la bordure peignent chaque coin, rond
ou elliptique (`corners_coverage`, `swiftforge-render/src/software/geom.rs`).
Tests : `swiftforge-page/tests/border_radii.rs` (coin mixte, ellipse, bordure à
coin mixte, clip d'`overflow` elliptique). Le clip d'`overflow` porte les
mêmes coins que le fond : une boîte `50px / 20px` découpe la même ellipse
(`Clip` porte `Corners`, `corners_coverage` peint le clip). Restent au rayon le
plus grand : un dégradé de fond, une ombre, le motif d'une bordure pointillée
et le texte que la coquille peint par-dessus l'image de page ; `rem` et
`calc()` ne sont pas lus.

**`filter: blur()` (2026-12-11, partiel).** Le fond, le dégradé de fond et la
bordure d'une boîte dont le `filter` demande un `blur(<n>px)` sont peints avec
un bord doux : les opérations portent `blur` et le rasteriseur transforme la
distance au bord en rampe (`soft_coverage`, `corners_distance` dans
`swiftforge-render/src/software/geom.rs`). Tests :
`swiftforge-page/tests/filters.rs::a_blur_softens_the_edge_of_a_box`,
`a_blur_softens_the_border_too`, `a_blur_softens_the_gradient_too`.
Limites : les enfants et le texte ne sont pas floutés, ni une ombre `inset`.

**Les fonctions de couleur de `filter` (2026-12-11).** `brightness()`,
`grayscale()` et `opacity()` sont lues par `metrics.rs` et portées par
`LayoutBox::filter` (un `Filter` : `blur`, `brightness`, `grayscale`,
`opacity`). Le peintre remappe chaque couleur que la boîte peint elle-même :
le fond, les arrêts du dégradé, la bordure, l'`outline`, les ombres et le
texte. Ce sont des fonctions par pixel, donc remapper les formes une à une
donnera les mêmes pixels que filtrer le sous-arbre aplati, sauf pour un
frère qui recouvrirait la boîte. Tests :
`swiftforge-page/tests/filters.rs::brightness_scales_every_colour_the_box_paints`,
`grayscale_mixes_the_hue_out_of_the_box`,
`filter_opacity_fades_the_box_but_leaves_the_page_under_it`.
Limites : un descendant et une image ne sont pas filtrés, `contrast()`,
`saturate()` et `hue-rotate()` ne sont pas lus, et l'ordre de la liste est
fixé (brightness puis grayscale).

**Polices web en `http(s)` (2026-12-11).** Le job de chargement a une étape
`Fonts` entre les feuilles et la construction de la page : il lit les
`@font-face` des feuilles récupérées **et** des `<style>` du document, récupère
chaque `url()` par le broker (identité, cache, contenu mixte), puis
l'enregistre auprès de CoreText avant la première cascade — sinon la cascade
retire la famille déclarée. Test :
`swiftforge-page/tests/webfonts.rs::a_face_fetched_over_http_is_used_for_its_family`
(le rapport compte `fonts = 1`, et le run mesuré avec la police est plus large
que le même texte en Helvetica). Limites : pas de `font-src` en CSP, une seule
face par famille, pas de `unicode-range`.

**Scroll snap (2026-12-11).** `scroll-snap-type` sur un conteneur et
`scroll-snap-align` sur ses enfants directs : l'offset du conteneur s'arrête
sur le point le plus proche (`start`/`center`/`end`), toujours en `mandatory`,
seulement à moins d'un tiers de sa propre taille en `proximity`. Tests :
`swiftforge-page/tests/scroll_snap.rs` (3). Limites : le document lui-même
n'a pas de snap, et seuls les enfants directs sont des points.

**Les quatre autres trous (2026-12-11).**

- `backdrop-filter: blur()` : une opération `Paint::BackdropBlur` est émise avant
  le fond de la boîte ; le rasteriseur lit la zone (avec une marge autour), la
  floute par somme glissante (deux passes) et réécrit les pixels dans la boîte,
  coins arrondis compris (`swiftforge-render/src/software/backdrop.rs`). Tests :
  `swiftforge-page/tests/backdrop_filter.rs` (3).
- `transition` : durée, propriété, courbe et délai lus par
  `swiftforge-css/src/transition.rs` ; la valeur interpolée est écrite dans le
  style calculé avant que la cascade rende la main, et la page continue de
  peindre tant qu'une transition tourne. Tests :
  `swiftforge-css/tests/transitions.rs` (3),
  `swiftforge-page/tests/transitions.rs` (1).
- `float` : shrink-to-fit, au bord gauche ou droit, lignes et blocs rétrécis à
  côté (`swiftforge-layout/src/tree/floats.rs`). Tests :
  `swiftforge-layout/tests/float.rs` (4). Sans `clear`, et un flottant dans un
  item de grille ou une boîte fixe n'est pas traité.
- `subgrid` : une boîte de grille prend les pistes de colonnes du parent sur
  les colonnes qu'elle couvre (`tree/grid.rs`). Tests :
  `swiftforge-layout/tests/subgrid.rs` (4). Une seule profondeur.
- Pseudo-éléments : `::marker` peint la puce ou le numéro dans la gouttière,
  `::first-line` recolore la première ligne, `::first-letter` isole la première
  lettre. Tests : `swiftforge-page/tests/pseudo_paint.rs` (5). Restent non
  peints : la couleur de `::selection`, `::placeholder`, et la taille d'une
  `::first-letter` (seule la couleur est appliquée).

La fusion des marges, nommée par l'étape, était déjà en place et testée
(`swiftforge-layout/tests/margin_collapsing.rs`).

## Étape 4 — Réseau : HTTP/2, parallélisme, cache disque

Pourquoi : le chargement est séquentiel et en HTTP/1.1. Une page avec vingt
images paie vingt allers-retours en série. Aucune optimisation du moteur ne
compense ça.

Travail :

- **HTTP/2 sur ALPN** (`swiftforge-net`) : négociation TLS, multiplexage des flux.
  Si ureq 3 ne le fait pas, ajouter une dépendance `h2` + `rustls` avec licence
  `MIT OR Apache-2.0` notée dans `Cargo.toml`.
- **Chargement parallèle et prioritaire** : plusieurs sous-ressources en vol
  (un plafond par hôte), styles et scripts prioritaires, images après.
- **Annulation** : une navigation ou une frame détruite annule les requêtes en
  cours ; l'annulation n'est pas un timeout.
- **Cache disque** : entrées sur disque par origine, ETag / `Last-Modified`,
  revalidation `304` qui réutilise le corps stocké.
- **Charsets** : décodage non UTF-8 (`windows-1252`, `iso-8859-1`) au minimum.
- **Brotli** (et `zstd` si la dépendance est déjà là).
- Chaque fetch reste brokerisé dans le processus navigateur (ADR 0010), donc le
  parallélisme vit côté broker, pas dans le renderer sandboxé.

Tests de preuve :

- `swiftforge-net/tests/http2.rs::an_https_request_negotiates_http_2_by_alpn` —
  un serveur local `h2` en dev-dependency répond, et deux requêtes partagent une
  connexion (`conn_id` identique).
- `swiftforge-page/tests/subresources.rs::four_images_are_in_flight_at_once` —
  un `Fetcher` de test enregistre les fenêtres d'activité : au moins deux
  requêtes se chevauchent, la première ne finit pas avant que la deuxième parte.
- `swiftforge-page/tests/subresources.rs::a_navigation_cancels_the_pending_loads` —
  une navigation pendant le chargement laisse le compteur de requêtes vivantes à
  zéro, et le rapport ne compte pas l'annulation comme un échec.
- `swiftforge-net/tests/cache_revalidation.rs::a_304_answers_with_the_stored_body` —
  le serveur répond `304`, le corps servi vient du cache, et `If-None-Match`
  porte bien l'ETag précédent.
- `swiftforge-net/tests/charset.rs::a_windows_1252_document_decodes_to_accented_text` —
  `0xE9` devient `é`, pas `�`.
- `swiftforge-net/tests/compression.rs::a_brotli_body_is_decoded`.

Critère de fin : les six tests passent ; `networking.md` passe trois lignes de ❌
à ✅ et note ce qui reste (HTTP/3, SSE, proxy, OCSP).

Risque : le cache disque touche le disque de l'utilisateur. Il doit vivre sous
`SF_HOME`, être borné en taille, et ne jamais servir une entrée d'une autre
origine. Test de non-régression dédié : `a_cached_entry_is_never_served_to_another_origin`.

## Étape 5 — API de plateforme : WebSocket, Worker, IndexedDB

Pourquoi : sans elles, pas de chat, pas de carte collaborative, pas de calcul
hors du fil principal, pas de stockage structuré. Ce sont les trois API les plus
demandées après Canvas.

Travail, un par un, dans cet ordre :

1. **WebSocket** : `new WebSocket`, `send`, messages, `close` ; la socket est
   ouverte par le broker du processus navigateur, pas par le renderer sandboxé
   (le renderer n'a pas de réseau). Cela demande un message IPC et une ligne de
   politique d'origine dans le handshake.
2. **Worker** : script dans un fil ou un processus séparé, `postMessage`,
   `onmessage`, `terminate`, `importScripts` et modules. C'est une décision de
   structure : nouvel ADR (processus ? fil ? partage de mémoire ?) avant le code.
3. **IndexedDB** : `open`, `createObjectStore`, `transaction`, `put`, `get`,
   `cursor`, `index`. Le stockage vit dans le processus navigateur, partitionné
   par origine, avec un quota (comme Web Storage).

Tests de preuve :

- `swiftforge-webapi/tests/websocket.rs::a_sent_message_comes_back_through_the_socket` —
  contre un serveur d'écho local en dev-dependency ; l'`onmessage` reçoit le même
  texte.
- `swiftforge-webapi/tests/websocket.rs::a_second_origin_cannot_connect_without_the_handshake_policy` —
  la vérification d'origine du handshake refuse.
- `swiftforge-webapi/tests/worker.rs::a_worker_posts_a_message_back_to_the_page` —
  le worker calcule et renvoie ; la page reçoit, et la boucle principale n'a pas
  été bloquée (le compteur de frames continue d'avancer).
- `swiftforge-webapi/tests/worker.rs::a_worker_error_reaches_the_page`.
- `swiftforge-webapi/tests/indexeddb.rs::a_stored_record_survives_a_new_document_of_the_same_origin` —
  deux documents, même origine, la valeur relue est là ; une autre origine ne la
  voit pas.
- `swiftforge-webapi/tests/storage_quota.rs::an_indexeddb_write_past_the_quota_is_refused`.

Critère de fin : les six tests passent ; `js.md` ligne 144 se réduit à ce qui
reste absent ; `threat-model.md` décrit le broker WebSocket et le quota IndexedDB.

Reportés aux étapes 10 et 11 : `ServiceWorker` et les éléments média
(`<video>`, `<audio>`). Le premier suppose un cache d'origine et un contrôle de
navigation qui n'existent pas ; le second suppose des codecs (platform library)
et la composition GPU.

**Fait le 2026-12-11 (partiel).** Ce qui existe, et le test qui le prouve :

- **WebSocket** : `new WebSocket(url)`, `send`, `onmessage` et `onclose`, les
  quatre constantes de `readyState`, sur le transport RFC 6455 de
  `swiftforge-net`. Le handshake porte l'`Origin` du document, `connect-src` et
  le contenu mixte sont vérifiés avant l'ouverture, et un fil lecteur propre au
  socket dépose les messages qu'un pompage de la boucle de la page livre.
  Tests : `swiftforge-webapi/tests/websocket.rs::a_sent_message_comes_back_through_the_socket`
  (serveur d'écho local), `a_url_that_is_not_a_socket_throws_a_syntax_error`.
  La connexion et le handshake se font sur un fil propre à la socket : le
  constructeur rend la main tout de suite, même si le serveur se tait
  (`a_blocked_handshake_does_not_block_the_page`). Limites : texte seulement,
  pas de reconnexion ni de proxy.
- **Worker dédié sur son propre fil** : `new Worker`, `postMessage` dans les deux
  sens, `onmessage`, `terminate`, des messages en données simples entre les deux
  realms et une erreur de script livrée comme événement `error`. Tests :
  `swiftforge-webapi/tests/worker.rs::a_worker_posts_a_message_back_to_the_page`,
  `the_worker_runs_in_a_scope_of_its_own`, `a_worker_that_throws_reaches_the_page_as_an_error`,
  `a_worker_script_from_another_origin_is_refused`. Un worker qui boucle ne
  bloque plus la page : `a_looping_worker_does_not_block_the_page` (la page lance
  son minuteur pendant que le worker tourne, puis continue). Le script est
  téléchargé sur le fil du worker, donc un serveur lent ne retient plus le
  constructeur (`a_slow_worker_script_does_not_block_the_constructor`) ;
  `importScripts` exécute un script importé dans le même realm
  (`a_worker_can_import_another_script`) et `setTimeout`/`setInterval`
  fonctionnent sur l'horloge du worker (`a_timer_inside_a_worker_fires`).
  `importScripts` et les `import` d'un worker module suivent la même politique
  que `fetch` : contenu mixte, `connect-src`, puis CORS pour lire le corps. Un
  script d'une autre origine sans `Access-Control-Allow-Origin` est refusé
  (`a_cross_origin_import_script_without_cors_is_refused`,
  `a_module_import_from_another_origin_without_cors_is_refused`).
  `fetch` se résout dans le worker, sous la politique de la page : contenu mixte
  refusé, `connect-src` refuse la destination avant tout départ, préflight et
  `Access-Control-Allow-Origin` pour une autre origine (`a_worker_fetches_a_url`,
  `a_worker_fetch_follows_the_same_cors_policy_as_the_page`,
  `a_worker_fetch_obeys_the_page_connect_src`). Un worker ne contourne donc ni
  CORS ni la CSP. La requête porte `Origin` et le `Referer` que la
  `Referrer-Policy` du document demande
  (`a_worker_fetch_carries_the_document_origin_and_referer`).
  `new Worker(url, { type: 'module' })` exécute un module et résout son `import`
  (`a_module_worker_imports_another_module`). Une erreur dans un gestionnaire
  remonte en `error` et le worker continue (`a_message_handler_that_throws_does_not_stop_the_worker`).
  Un document isolé partage un seul `SharedArrayBuffer` avec son worker : le
  message transporte l'allocation, pas une copie, donc 1000 `Atomics.add` du
  worker se lisent dans la page (`a_shared_buffer_is_shared_between_the_page_and_its_worker`).
  Limites : le script du worker et ses imports passent par le transport du
  moteur, pas par le fetcher injecté par la page ; ni worker partagé ou imbriqué, ni worklet, ni
  vue typée sur un buffer partagé dans un message ; le `fetch` du worker n'a ni
  `AbortController`, ni flux, et il applique `connect-src` plutôt que toute la
  CSP du document ; pas de processus séparé (une faute native emporte la page).
- `IndexedDB` était déjà fait (étape 5, item 3) : rien n'a changé.

## Étape 6 — Performance : bytecode, puis composition GPU

Pourquoi : c'est l'écart que l'utilisateur sent en premier, mais il ne se traite
qu'après la couverture. Deux sous-étapes, séparées parce qu'elles n'ont pas le
même risque.

### 6a — Bytecode VM (ADR 0042 étape 2)

- Garder l'évaluateur d'arbre comme oracle : le bytecode doit produire le même
  résultat sur le corpus de `fixtures/`.
- Le collecteur actuel est conservé ; la VM ne change pas la sémantique, seulement
  la représentation.
- Nouvel ADR avant le code (structure du cadre, propriété des valeurs).

Test de preuve :

- `swiftforge-js/tests/bytecode.rs::the_bytecode_vm_agrees_with_the_tree_walker_on_the_corpus` —
  chaque fixture s'exécute deux fois (arbre, puis bytecode) et les résultats et
  les erreurs sont identiques, y compris la ligne et l'offset.
- `swiftforge-js/tests/bytecode.rs::an_error_in_bytecode_carries_the_same_position_as_in_the_tree_walker`.

Preuve de vitesse : une section datée dans `speedometer-run.md` avec la même
suite et le même matériel qu'avant la change. Aucun pourcentage annoncé sans ce
run.

### 6b — Composition GPU et couches

- Couches par `transform`, `opacity`, `position: fixed`, vidéo, canvas.
- Le scroll déplace une couche au lieu de repeindre.
- Backend Metal à côté du raster logiciel, pas à sa place : le logiciel reste la
  référence de comparaison.

Tests de preuve :

- `swiftforge-display/tests/layers.rs::a_scrolling_layer_is_moved_not_repainted` —
  le nombre d'opérations de peinture de la frame de scroll est nul pour la couche
  déplacée.
- `swiftforge-page/tests/compositor.rs::a_transform_animation_repaints_only_its_layer` —
  la zone repeinte est celle de la couche, pas la page.
- `swiftforge-oracle` : les pixels du backend Metal et du raster logiciel sont
  comparés sur les fixtures ; une différence au-delà de la tolérance est un
  échec (`swiftforge-oracle/tests/metal_matches_software.rs`).

État au 2026-12-11, pour que ce qui reste ouvert soit nommé :

- **Fait** — les boîtes `position: fixed` et `position: sticky` sont des
  couches nommées par la liste d'affichage (`DisplayList::anchored_layers`,
  `swiftforge-display/tests/layers.rs`). Une frame de scroll copie le contenu et
  ne repeint que ces couches, plus la bande où leurs anciens pixels ont atterri ;
  elle reste identique au pixel près à un repeint complet
  (`swiftforge-page/tests/compositor.rs`). Run daté avant/après, sans
  pourcentage : `docs/performance/scroll-and-layers.md` (1 603 opérations peintes
  deviennent 10 à 1x ; le temps n'a pas baissé sur ces fixtures).
- **Pas fait** — le cache de pixels par couche, la couche `opacity`/vidéo/canvas,
  une frame d'animation `transform` qui ne repeint que sa couche (aucun test),
  le backend Metal branché et comparé au raster logiciel, et le run Speedometer
  20/20 de 6c. Le nom des tests de preuve ci-dessus reste donc la cible : aucun
  n'existe encore sous ce nom.

### 6c — Porte de sortie performance

Aucune étape n'est finie sur une impression. La porte est un run réel :

```
cargo test -p swiftforge-bench --test speedometer_full -- --nocapture
```

Critère : **20 suites sur 20 complètent**, avec un score officiel publié et daté.
Tant que ce n'est pas le cas, le plan ne dit pas « rapide » et le rapport écrit
pourquoi chaque suite échoue, dans ses propres mots (pas « échec inconnu »).

## Étape 7 — Sûreté, accessibilité, coquille

Pourquoi : c'est ce qui sépare « ça marche sur mes pages » de « je peux l'ouvrir
tous les jours ». Cette étape peut commencer en parallèle dès maintenant ; elle
devient bloquante avant tout usage sur des sites non fiables.

### 7a — Politique d'origine complète et permissions (ADR 0010 phase 5)

- Policier complet (accès aux propriétés entre origines, `postMessage` avec
  origine, `window.length`, `top`/`parent` selon l'origine).
- Permissions : caméra, micro, géolocalisation, notifications, presse-papiers.
  Une demande passe par le shell (prompt), jamais par le renderer seul.
- CSP : nonces, hashes, `'strict-dynamic'`.
- HSTS et `upgrade-insecure-requests`.
- Fuzzing branché sur HTML, CSS, JS et URL (`cargo-fuzz`), avec limites de
  ressources.

Tests de preuve :

- `swiftforge-webapi/tests/same_origin.rs::another_origin_cannot_read_a_property_of_a_frame_document` —
  `TypeError` de sécurité, pas `undefined`.
- `swiftforge-ffi` : nouvelle paire `sf_page_set_permission_handler` +
  `sf_page_resolve_permission`, header régénéré par `./scripts/build-engine.sh`,
  wrapper Swift dans `EngineBridge.swift`.
  Test : `swiftforge-page/tests/permissions.rs::a_denied_camera_request_rejects_and_never_touches_the_device`.
- `swiftforge-page/tests/csp.rs::a_script_carrying_the_document_nonce_runs_and_one_without_it_does_not`.
- `swiftforge-net/tests/hsts.rs::a_plain_http_url_is_upgraded_after_the_header`.

### 7b — Accessibilité

- Arbre d'accessibilité depuis le layout + les rôles (bouton, lien, champ, titre,
  liste), nom calculé (`aria-label`, `<label>`, contenu texte), états (coché,
  désactivé, focalisé), cadre géométrique.
- Exposition à VoiceOver via `NSAccessibility` côté shell, sur le modèle du C ABI.
- ARIA de base : `role`, `aria-label`, `aria-hidden`, `aria-expanded`,
  `aria-checked`, `aria-live`.

Tests de preuve :

- `swiftforge-page/tests/a11y.rs::a_button_exposes_its_role_its_name_and_its_frame` —
  rôle `button`, nom du texte, cadre égal à celui du layout.
- `swiftforge-page/tests/a11y.rs::a_live_region_announces_its_change` — la mutation
  produit une annonce, pas un silence.
- `macos/SwiftForgeAppTests/AccessibilityTreeTests.swift::testAButtonNodeKeepsItsRoleAndName`
  (Swift, sans lancer l'UI).

### 7c — Coquille : ce qui manque au navigateur

État vérifié dans `macos/Shell/` : onglets, barre d'adresse, signets, précédent /
suivant. Absents : vue d'historique, téléchargements, recherche dans la page,
zoom de la page, outil de développement, gestionnaire de mots de passe, profils.

Ordre : vue d'historique → recherche dans la page → téléchargements → zoom →
outil de développement (lecture du DOM, de la console, du display list). Les
extensions et les comptes synchronisés sont l'étape 15.

Tests de preuve :

- `macos/SwiftForgeAppTests/HistoryStoreTests.swift::testAHistoryListsAPageOnceWithItsLastVisit` —
  deux visites du même URL, une entrée, date la plus récente.
- `swiftforge-product/tests/find_in_page.rs::find_highlights_every_match_and_wraps` —
  côté moteur ; l'UI appelle un `sf_page_find`, header et wrapper compris.
- `macos/SwiftForgeAppTests/DownloadsTests.swift::testADownloadStartsAndReportsProgress`
  avec un `Fetcher` de test, et `testACancelledDownloadLeavesNoPartialFile`.
- `swiftforge-product/tests/zoom.rs::a_zoomed_page_lays_out_at_the_new_viewport_width` —
  le zoom change le layout, pas seulement les pixels.
- `swiftforge-page/tests/console.rs::a_console_error_is_recorded_for_the_host` —
  ce que l'outil de développement lira.

## Étapes 8 à 15 — la parité complète

La v1 d'ADR 0010 mettait hors de sa portée `WebAssembly`, WebGL/WebGPU, la
lecture média et le DRM, WebRTC et les notifications. La cible est désormais la
parité complète avec Chrome : ces exclusions deviennent des étapes. ADR 0010
reste l'histoire de la v1 ; c'est ce plan qui porte la portée complète.

| # | Étape | Débloque | Effort |
|---|---|---|---|
| 8 | Conformité HTML/CSS et WPT : analyseur complet (foster parenting, adoption agency, espaces de noms), `@container`, propriétés logiques, conteneurs de défilement, multi-colonnes, sous-grille, ancrage, transitions | pages réelles, WPT mesurable | L |
| 9 | `WebAssembly`, conformité JS (test262), second palier JIT | apps Wasm, conformité chiffrée | L |
| 10 | Média, GPU et formats : `<video>`/`<audio>`, codecs, MSE, EME/DRM, Web Audio, WebCodecs, WebGL/WebGL2/WebGPU, WebP/AVIF, SVG complet (filtres, masques, `SMIL`), canvas texte | jeux, cartes, vidéo, design systems | L |
| 11 | Stockage et arrière-plan : Service Worker, Cache Storage, OPFS, File System Access, Workers, `SharedArrayBuffer`/`Atomics`, COOP/COEP, WebTransport, Push | hors-ligne, calcul hors fil principal | L |
| 12 | Appareil et temps réel : WebRTC, `getUserMedia`, permissions, notifications, géolocalisation, presse-papiers, USB/Serial/HID/Bluetooth/NFC, capteurs, capture d'écran, WebAuthn, Payment Request, Web Speech, Web MIDI, plein écran, glisser-déposer | visio, paiement, matériel | L |
| 13 | Réseau complet : HTTP/2 et HTTP/3, priorités, cache disque, HSTS, OCSP, certificats client, proxy, téléchargements et envois, plage et flux, SSE, DoH, brotli/zstd, charsets | vitesse de chargement, gros fichiers | L |
| 14 | Langue et accessibilité : bidi, modes d'écriture, césure, variantes de police, CLDR complet et fuseaux horaires, correction orthographique, arbre d'accessibilité, VoiceOver, IME, navigation au curseur | web non latin, accessibilité | L |
| 15 | Produit et outillage : extensions, DevTools, synchronisation, profils, PDF, impression, traduction, Safe Browsing, remplissage automatique, mots de passe, mode lecture, groupes d'onglets, restauration de session, omnibox, Cast, protocole d'automatisation | usage quotidien, migration depuis Chrome | M–L |

### Tests de preuve

Chaque étape nomme au moins un test, comme les étapes 1 à 7. Le nom est écrit
avant le code ; son commentaire dit pourquoi il existe. Une étape dont le test
ne passe pas n'est pas finie, même si le code est écrit.

**Étape 8 — conformité HTML/CSS**

- `swiftforge-html/tests/html.rs::a_cell_opened_inside_a_paragraph_is_moved_before_the_table`
  (foster parenting : la cellule sort du paragraphe au lieu de le fermer).
- `swiftforge-html/tests/html.rs::a_misnested_bold_tag_closes_with_its_ancestor`
  (adoption agency : `<b><i></b></i>` ne laisse pas un `<i>` orphelin).
- `swiftforge-html/tests/html.rs::a_foreign_element_keeps_its_namespace_and_an_unknown_prefix_is_dropped`
  (SVG/MathML gardent leur espace de noms).
- `swiftforge-css/tests/at_rules.rs::a_container_query_matches_by_the_containers_own_width`
  (deux conteneurs de largeurs différentes, une seule requête satisfaite).
- `swiftforge-layout/tests/logical_properties.rs::inline_size_becomes_width_in_a_horizontal_writing_mode`.
- `swiftforge-page/tests/scroll_containers.rs::a_short_box_scrolls_only_its_own_overflow`
  (le parent ne défile pas).
- `swiftforge-page/tests/multicol.rs::a_long_paragraph_splits_into_two_balanced_columns`.
- Porte : `scripts/run-wpt.sh --subset dom,css` écrit un score daté, écarts listés.

**Étape 9 — WebAssembly, test262, JIT**

**Fait le 2026-12-11 (score test262).** `scripts/run-test262.sh` charge
maintenant le vrai harnais (`assert.js`, `sta.js`, `doneprintHandle.js` pour
`$DONE`, puis les `includes` de chaque fichier), résout les modules par URL et
lance les deux modes stricts. Score complet, sans sous-ensemble : **12 706 /
53 998 (23,5 %)**, 32 fichiers `raw` comptés à part, chaque fichier avec un
verdict. Le lancement se fait dans la CI (tâche `test262 conformance run`,
Linux, à la demande ou une fois par semaine) : sur un portable, un processus
par fichier rend la machine inutilisable. Détail et écarts dans
`docs/standards/js.md` et `gc.md`. Restent le JIT et les écarts de langue que le
score nomme.

- `swiftforge-wasm/tests/wasm.rs::an_exported_add_returns_the_sum_of_its_two_arguments`.
- `swiftforge-wasm/tests/wasm.rs::memory_grown_by_the_module_is_visible_to_its_js_import`.
- `swiftforge-js/tests/jit.rs::a_deoptimised_function_returns_what_the_interpreter_returns`
  (le second palier ne change jamais un résultat, seulement la vitesse).
- Porte : `scripts/run-test262.sh` écrit un score daté, sans sous-ensemble choisi à la main.

**Étape 10 — média, GPU, formats**

- `swiftforge-page/tests/media.rs::a_video_paints_a_decoded_frame_inside_its_box`.
- `swiftforge-webapi/tests/media.rs::play_advances_current_time_and_pause_stops_it`.
- `swiftforge-page/tests/webgl.rs::a_cleared_webgl_canvas_reaches_the_page_pixels`.
- `swiftforge-page/tests/canvas_text.rs::fill_text_paints_the_shaped_run_inside_the_box`
  (le texte du canvas vient du même shaper que les runs de la page).
- `swiftforge-render/tests/image_formats.rs::a_webp_image_decodes_to_its_pixels`
  et `an_avif_image_decodes_to_its_pixels`.
- `swiftforge-webapi/tests/webaudio.rs::an_oscillator_reaches_an_analyser_at_its_frequency`.

**Étape 11 — stockage et arrière-plan**

- `swiftforge-webapi/tests/service_worker.rs::a_cached_response_answers_the_fetch_with_the_network_off`.
- `swiftforge-webapi/tests/cache_storage.rs::a_put_entry_is_read_back_by_its_request`.
- `swiftforge-webapi/tests/opfs.rs::a_written_file_is_read_back_in_a_later_document`.
- `swiftforge-js/tests/shared_memory.rs::two_workers_increment_one_shared_counter`.
- `swiftforge-page/tests/coop.rs::a_cross_origin_isolated_document_gets_shared_memory_and_one_that_is_not_does_not`.
  (Worker et IndexedDB gardent leurs tests de l'étape 5.)

**Étape 12 — appareil et temps réel**

**Fait le 2026-12-11 (plein écran).** `element.requestFullscreen()`,
`document.exitFullscreen()`, `document.fullscreenElement`,
`document.fullscreenEnabled`, l'événement `fullscreenchange` (un par transition)
et `Escape` qui sort du plein écran avant le contrôle focalisé. Tests :
`swiftforge-page/tests/fullscreen.rs::an_element_enters_fullscreen_and_leaves_it_on_escape`,
`a_script_can_leave_fullscreen_and_a_second_request_fires_one_change`. La
coquille ne lit pas encore cet état : elle ne masque pas ses barres et ne
redimensionne pas la fenêtre. Restent WebRTC, `getUserMedia`, WebAuthn, Payment
Request, glisser-déposer et les autres API de l'appareil.

- `swiftforge-page/tests/permissions.rs::a_prompt_the_user_denies_reaches_the_page_as_an_error`
  (la version accordée est déjà testée en 7a).
- `swiftforge-webapi/tests/webrtc.rs::a_data_channel_delivers_a_message_to_the_other_peer`
  (deux pairs en boucle locale, sans réseau).
- `swiftforge-webapi/tests/geolocation.rs::a_granted_position_request_reports_the_host_position`.
- `swiftforge-webapi/tests/notifications.rs::a_granted_notification_reaches_the_shell_once`.
- `swiftforge-webapi/tests/clipboard.rs::text_written_by_the_page_reads_back_from_the_host_clipboard`.
- `swiftforge-page/tests/fullscreen.rs::an_element_enters_fullscreen_and_leaves_it_on_escape`.

**Étape 13 — réseau complet**

- `swiftforge-net/tests/http3.rs::a_quic_handshake_carries_one_request`
  (serveur local en dev-dependency ; HTTP/2 a déjà son test en étape 4).
- `swiftforge-net/tests/disk_cache.rs::a_disk_entry_answers_a_request_after_a_restart`.
- `swiftforge-net/tests/range.rs::a_range_request_answers_only_the_asked_bytes`.
- `swiftforge-net/tests/sse.rs::an_event_stream_delivers_three_events_in_order`.
- `swiftforge-net/tests/download.rs::a_download_writes_its_bytes_and_reports_progress`.

**Étape 14 — langue et accessibilité**

- `swiftforge-layout/tests/bidi.rs::a_hebrew_run_sits_right_to_left_inside_its_line`.
- `swiftforge-layout/tests/writing_modes.rs::a_vertical_rl_line_stacks_downwards`.
- `swiftforge-js/tests/intl.rs::a_tokyo_date_formats_in_its_zone_and_its_own_language`
  (CLDR et fuseaux réels, pas une table `en`/`fr`).
- `swiftforge-layout/tests/hyphenation.rs::a_word_breaks_at_its_language_hyphenation_point`.
- `swiftforge-page/tests/ime.rs::a_composition_replaces_its_preedit_text_on_commit`
  (l'arbre d'accessibilité et la région `aria-live` ont leurs tests en 7b).

**Étape 15 — produit et outillage**

- `swiftforge-webapi/tests/extensions.rs::a_content_script_sees_only_the_document_it_declares`.
- `swiftforge-product/tests/devtools.rs::the_dom_snapshot_lists_nodes_in_tree_order`.
- `macos/SwiftForgeAppTests/SyncStoreTests.swift::testABookmarkChangedOnOneDeviceArrivesOnTheOther`.
- `swiftforge-product/tests/print.rs::a_printed_page_becomes_a_pdf_with_its_heading_text`.
- `macos/SwiftForgeAppTests/AutofillTests.swift::testASavedPasswordFillsOnlyItsOwnOrigin`.
- `swiftforge-product/tests/reader_mode.rs::reader_mode_keeps_the_article_text_and_drops_the_menu`.
  (Vue d'historique, téléchargements, zoom et recherche dans la page ont leurs
tests en 7c.)

Discipline : la même qu'aux étapes 1 à 7 — test rouge d'abord, ligne de matrice
le même jour, run daté pour tout chiffre, aucune spécialisation d'un site ou
d'une suite. Aucune étape ne se déclare « hors parité » : une capacité de Chrome
absente est une étape, pas une exception. `docs/standards/parity.md` suit chaque
ligne, côté « have » et côté « missing ».

## Ce qui prouve la parité (portes de sortie)

Aucune de ces portes n'est franchie par une impression. Chacune a une commande.

| Porte | Commande | Critère |
|---|---|---|
| Couverture framework | `cargo test -p swiftforge-test-support --test compat` | 100 % des capacités `[PASS]`, zéro `FAIL` |
| Couverture Speedometer | `cargo test -p swiftforge-bench --test speedometer_full` | 20/20 suites complètent, score publié et daté |
| Rapport Speedometer honnête | `cargo test -p swiftforge-bench --test speedometer_reporting` | une étape dont un listener jette n'est pas un OK |
| Conformité JS | suite test262 (à brancher, ADR 0042 étape 7) | score publié, pas un sous-ensemble choisi à la main |
| Conformité web | sous-ensemble WPT (DOM, CSS, réseau) | score publié, écarts listés |
| Stabilité | un parcours de 20 sites réels, documenté dans `speedometer-run.md` | aucune page ne bloque le shell, aucun renderer ne dépasse son plafond |
| Sûreté | `./scripts/smoke-release.sh` + tests de 7a | le binaire release échoue fermé, les tests de politique passent |

## Suivi

- Le découpage par agent pour les étapes 8 à 15 est dans `agents/README.md`
  (une brief par flux, propriété des fichiers, vagues de départ).
- Une étape commencée met à jour la ligne de la matrice le même jour.
- Une étape finie ajoute une ligne à `docs/handoff/README.md` (log en français,
  append-only) avec le test qui la prouve.
- Une étape abandonnée reste dans ce plan avec sa raison, plutôt que d'être
  effacée : un manque écrit vaut mieux qu'un manque oublié.
