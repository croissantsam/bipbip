# Plan — WPT CSS à 100 %

Date : 2026-12-12. Statut : **phase 0 faite, phases 1 à 9 ouvertes.**

Base mesurée le 2026-12-12, checkout `/tmp/wpt` à `e5c4503ea`, run local macOS
de `scripts/run-wpt.sh --subset css` (8 jobs, build debug), **avec les glyphes
dans l'image comparée** : **4 978 / 18 930 reftests passent (26,3 %)**, 12 092
échouent, 0 sans verdict. Le rapport est `/tmp/wpt-css-glyphs-2026-12-12.md` et
sa table brute `/tmp/wpt-css-glyphs-2026-12-12.tsv`.

Les deux runs du même jour qui précèdent ne sont pas des scores du texte :
7 556 / 18 930 (39,9 %, checkout incomplet) puis 7 571 / 18 930 (40,0 %), tous
deux mesurés sur des images **sans glyphes**. La phase 0b explique l'écart ; les
26,3 % sont la première base qui compte.

**Aucun autre progrès n'est mesuré : le reste de ce plan est du travail, pas un
acquis.**

## 0. Ce que la mesure change

1. **Ce n'est pas un problème de fonte.** Aucun des 9 499 fichiers en échec ne
   déclare ni ne charge Ahem ; les échecs viennent de la géométrie, pas des
   métriques de texte.
2. **Les échecs sont des écarts de mise en page, pas des quasi-réussites.**
   8 487 des 9 499 échouent sur plus de 10 000 pixels ; 410 seulement sont à
   moins de 100 pixels de la référence. Un correctif de dessin ne rapportera pas
   des milliers de fichiers.
3. **Le premier levier est un sous-système, pas un bug.** Les cinq plus gros
   répertoires (grid 1 082, css-break 1 081, css-text 838, flexbox 683,
   css-gaps 514) font 4 198 échecs, soit 44 % : chacun demande un sous-système
   (placement de grille, fragmentation, espacement du texte, boîte flexible,
   décorations de gouttière).
4. **Le score ne couvre que la moitié de la suite.** Sur 39 696 fichiers du
   sous-ensemble `css`, 20 766 déclarent un `testharness.js` et aucune
   référence, et 1 765 attendent leur propre script (`reftest-wait`). « 100 % »
   inclut ces 22 626 fichiers, donc deux capacités du lanceur en plus du moteur :
   le pompage de frames et `getComputedStyle`.

## 1. Ce que « 100 % » veut dire

- **Tous** les `.html` du sous-ensemble `css` du checkout épinglé : 39 696
  fichiers.
- **Tous les links d'un reftest tiennent** : chaque `rel="match"` correspond,
  chaque `rel="mismatch"` diffère.
- **Tolérance exacte**, sauf celle que le test déclare lui-même dans
  `<meta name="fuzzy">`. Aucune tolérance ajoutée par le lanceur.
- **`reftest-wait` est jugé**, pas écarté : la page est pompée jusqu'à ce que son
  script retire la classe, comme le fait le harnais WPT.
- **Le `testharness.js` est jugé** : `getComputedStyle`, `assert_equals`,
  `promise_test` et `test()` doivent répondre dans le moteur.
- **Zéro fichier non jugé**, zéro timeout compté comme pass, zéro fichier sans
  verdict.
- **Checkout épinglé**, commit affiché dans chaque rapport. Un test ajouté par
  un commit plus récent baisse le score ; le rapport le montre.

**Porte A ou porte B.** 100 % du checkout inclut les propositions récentes
(`grid-lanes`, `corner-shape`, `anchor-position`, `view-transition`,
`line-clamp`, `scroll-markers`) : c'est la porte A, et c'est ce plan. La porte B
(« CSS 2026 seulement ») est un changement de périmètre, consigné dans un ADR,
jamais un filtre dans le lanceur.

## 2. État mesuré le 2026-12-12

Par répertoire (les douze plus gros par nombre d'échecs) :

| Répertoire | Pass | Total | Échecs |
|---|---|---|---|
| `css/css-grid` | 709 | 3 906 | 1 082 |
| `css/css-break` | 140 | 1 633 | 1 081 |
| `css/css-text` | 636 | 3 037 | 838 |
| `css/css-flexbox` | 209 | 1 839 | 683 |
| `css/css-gaps` | 52 | 1 213 | 514 |
| `css/css-sizing` | 99 | 954 | 495 |
| `css/css-transforms` | 338 | 1 246 | 394 |
| `css/css-writing-modes` | 114 | 827 | 278 |
| `css/css-overflow` | 402 | 1 589 | 269 |
| `css/css-images` | 202 | 812 | 261 |
| `css/CSS2` | 160 | 905 | 238 |
| `css/css-multicol` | 68 | 742 | 234 |

Par fin d'exécution :

| Fin | Fichiers |
|---|---|
| image différente de la référence | 8 513 |
| image qui devrait différer et ne diffère pas | 411 |
| page qui ne se peint pas (erreur de script de la page) | 573 |
| autre | 2 |

Par taille de l'écart :

| Pixels différents | Fichiers |
|---|---|
| 1 à 99 | 410 |
| 100 à 999 | 14 |
| 1 000 à 9 999 | 13 |
| plus de 10 000 | 8 487 |

Les plus gros amas (troisième segment du chemin) :

| Amas | Fichiers | Ce qu'il demande |
|---|---|---|
| `css-grid/grid-lanes` | 512 | pistes de grille découpées en voies (`grid-lanes`) |
| `css-break/flexbox` | 299 | fragmentation d'un conteneur flexible |
| `css-text/white-space` | 298 | espaces, `break-spaces`, `preserve-breaks`, `text-wrap` |
| `css-break/grid` | 268 | fragmentation d'une grille |
| `css-sizing/aspect-ratio` | 244 | `aspect-ratio` sur élément remplacé, flex, abspos |
| `css-gaps/grid-lanes` | 207 | décorations de gouttière dans les voies |
| `css-shapes/shape-outside` | 202 | `shape-outside` autour d'un flottant |
| `css-grid/grid-items` | 164 | taille et blocage des éléments de grille |
| `css-gaps/grid` | 162 | décorations de gouttière en grille |
| `css-text/i18n` | 158 | découpe de mots par langue, `line-break` |
| `css-grid/alignment` | 143 | `align-*`/`justify-*` dans les deux axes |
| `css-masking/clip-path` | 127 | formes de `clip-path` au-delà de `inset(50%)` |
| `css-break/table` | 109 | fragmentation d'un tableau |
| `css-overflow/line-clamp` | 103 | `line-clamp` |

## 3. Les phases

Chaque phase se termine par un run daté de `scripts/run-wpt.sh --subset css`,
comparé au run précédent : gains nommés, pertes nommées, aucune perte acceptée.
Un fichier qui passe devient une ligne de `docs/standards/css.md` ou
`docs/standards/layout.md` avec le test qui le prouve.

### Phase 0b — les glyphes dans l'image comparée (faite, 2026-12-12 ; score à re-mesurer)

**Découverte, plus grave que tout le reste.** Le rasteriseur du moteur peint des
boîtes, des dégradés et des images, pas du texte : les glyphes sont dessinés par
la coquille macOS avec CoreText. Le lanceur comparait donc deux images **sans
un seul glyphe**. Conséquences : les tests de police, de shaping, de décoration
et de caractères de contrôle ne pouvaient pas réussir (`control-chars`, 62
fichiers, deux images vides), et certains succès étaient fortuits (les deux
côtés perdaient le texte de la même façon).

Fait : `swiftforge_text::draw_runs` dessine les runs de la frame avec la police
que la mise en page a mesurée (`swiftforge-text/src/draw.rs`, CoreText et
CoreGraphics dans `coretext.rs`), et `wpt_reftest` l'appelle sur la frame avant
la comparaison. Quatre tests le prouvent : glyphes présents, couleur du run,
espacement des lettres, frame inchangée sans run
(`swiftforge-text/tests/draw.rs`). Sur une cible sans système de texte, une
frame qui porte du texte est `unsupported`.

Pas encore appliqué par ce dessin : le `clip` d'un run, sa rotation et
`word-spacing`. Ces trois cas doivent être jugés à part, pas comme un pass.

**Le score de 40,0 % a été mesuré sans glyphes : il n'est pas comparable au
suivant.** Mesure sur un répertoire, le même jour, avant puis après les glyphes
(`css/css-text/white-space`, 661 fichiers) :

| | Pass | Fail |
|---|---|---|
| sans glyphes | 158 | 298 |
| avec glyphes | 96 | 360 |

62 fichiers gagnés — les 62 `control-chars`, qui passent maintenant (deux images
différentes au lieu de deux images vides) — et **124 perdus** : c'était des
succès fortuits, deux images sans texte qui se ressemblaient. Le score complet
baisse donc sous 40 %, et c'est le vrai chiffre. Un correctif qui fait baisser
le score en le rendant vrai n'est pas un recul : c'est la mesure qui change.

### Phase 0 — la justesse du score (faite, 2026-12-12)

- Le checkout doit porter `css fonts resources common dom web-animations images
  media html` : un test référence `/common/…`, `/images/…`, `/dom/…` par URL
  absolue. Fait dans `scripts/run-wpt.sh` et `docs/engineering/testing.md`.
- Un fichier que le checkout ne porte pas rend le test **non jugé**, pas en
  échec (`wpt_reftest`) : 95 fichiers sont dans ce cas et le disent.
- Preuve : `swiftforge-wpt/tests/harness.rs::a_page_that_needs_a_file_the_checkout_lacks_is_unsupported`.

### Phase 1 — les quasi-réussites (464 fichiers à moins de 100 pixels)

Le socle bon, un détail faux. Mesure du 2026-12-12, groupée par nom de fichier :

| Groupe | Fichiers | Ce qu'il faut |
|---|---|---|
| `control-chars` (`css-text/white-space`) | 62 | **fait** le 2026-12-12 : la cause n'était pas le moteur mais l'image sans glyphes (phase 0b). 62 passent, 3 restent `unsupported`, 2 échouent |
| `transform*` (`css-transforms`) | 52 | `matrix()`, `skew()`, `transform` sur une boîte `display: inline`, origine en pourcentage |
| `standard-font-family` (`css-fonts`) | 16 | `math`, `fangsong`, `ui-rounded` et les génériques système |
| `shaping` (`css-text`) | 15 | formes contextuelles et ligatures arabes/indiques |
| `font-palette` (`css-fonts`) | 13 | palettes d'une fonte couleur |
| `text-combine-upright` | 8 | chiffres en une case verticale |
| `scrollbar-color`, `slider-*` | 12 | couleurs de barre de défilement et de curseur |
| `grid-abspos-staticpos` (rtl, `vertWM`) | 16 | position statique d'un abspos en grille, de droite à gauche et en mode vertical |
| le reste | environ 270 | cas isolés, un par fichier |

Ordre : `control-chars` (62, un seul chemin de texte), puis `transform` (52).
Chaque groupe se mesure seul avant le run complet :
`scripts/run-wpt.sh --subset css/css-text/white-space`.

### Phase 2 — le texte (838 échecs)

`white-space` (298), `i18n` (158), `word-break` (76), `text-align` (60),
`text-transform` (54). Ce qu'il faut : un vrai passage de réduction des espaces
(`normal` réduit, `pre`/`pre-wrap` gardent, `break-spaces` casse après chaque
espace), les espaces de fin de ligne, `text-wrap: balance`/`pretty`, les
césures `hyphens`, et la découpe par langue. Preuve : les fichiers
`css/css-text/white-space/` passent ; `swiftforge-layout/tests/` garde un test
par règle ajoutée.

### Phase 3 — la taille et la boîte flexible (495 + 683 échecs)

`aspect-ratio` (244) sur élément remplacé, élément flexible et boîte hors flux ;
le reste de flexbox : `flex-basis: content`, `align-content` en colonne,
`gap` combiné à `wrap`, les marges automatiques sur les deux axes. Preuve :
`css/css-sizing/aspect-ratio/` et `css/css-flexbox/` passent.

### Phase 4 — la fragmentation (1 081 + 234 échecs)

`css-break` et `css-multicol` : `break-before/after/inside`, fragmentation
d'un conteneur flexible, d'une grille, d'un tableau, `box-decoration-break`,
`column-rule`, équilibrage des colonnes. C'est le plus gros sous-système
manquant du moteur (`layout.md`, « page fragmentation/pagination » en *Not
supported*). Preuve : `css/css-break/flexbox`, `css/css-break/grid` et
`css/css-multicol` passent ; une ADR décrit le modèle de fragmentation.

### Phase 5 — la grille (1 082 échecs)

`grid-lanes` (512), `grid-items`, `alignment`, `subgrid`, `grid-auto-flow`,
pistes nommées, lignes `fr`, `grid-template-columns: masonry`. La grille
actuelle place en ligne-major avec des pistes `fr` et des spans ; il manque le
placement automatique complet et les voies. Preuve : `css/css-grid/` passe.

### Phase 6 — les décorations et les formes (1 100 échecs environ)

Décorations de gouttière (514), `shape-outside` (202), masques et
`clip-path` (188), `line-clamp` (103), `scroll-markers` (80), `corner-shape` (53).

### Phase 7 — le reste (3 000 échecs environ)

Transformations 3D et `matrix` (394), modes d'écriture (278), images et
dégradés (261), `CSS2` (238), `overflow` (269), ancrage, transitions de vue,
`zoom`, `filter` complet, `@font-face` multiple.

### Phase 8 — juger ce qui n'est pas jugé (22 626 fichiers)

1. **`reftest-wait` (1 765)** : pomper les frames jusqu'à ce que la classe
   disparaisse, avec un budget. Le lanceur ne le fait pas encore ; c'est une
   capacité du lanceur, pas du moteur.
2. **`testharness.js` (20 766)** : charger `resources/testharness.js`, fournir
   `getComputedStyle`, `assert_equals`, `promise_test`, le temps réel et les
   frames. Ensuite ces tests disent ce que la cascade calcule, pas seulement ce
   qu'elle peint.

### Phase 9 — la porte

Un job CI (comme `test262 conformance run`) qui clone le checkout épinglé, lance
`scripts/run-wpt.sh --subset css`, publie le rapport daté et compare au run
précédent : un fichier qui passe et repasse à l'échec échoue le job. Le score
reste une mesure, pas une porte rouge tant qu'il n'est pas à 100 %.

## 4. Règles du plan

- **Aucun résultat inventé.** Un fichier `unsupported` n'est pas un pass, une
  tolérance ajoutée n'est pas une correction, un cas particulier pour un test
  n'existe jamais.
- **Un correctif, un test.** Chaque règle ajoutée au moteur a son test dans la
  crate qui la porte, et la matrice de `docs/standards/` la nomme.
- **Un run daté par phase**, avec le commit du checkout, le commit du dépôt et
  les pertes nommées.
- **Le score est un majorant** tant que la phase 8 n'est pas faite : la moitié
  de la suite n'est pas jugée.

## 5. Ordre proposé pour le premier lot

1. Phase 1 : les 410 quasi-réussites, groupées par cause. Coût : quelques jours.
2. Phase 2 : `white-space` seul (`css/css-text/white-space`, 298 fichiers).
   Coût : une à deux semaines ; c'est le plus gros amas corrigeable sans
   nouveau sous-système.
3. Phase 3 : `aspect-ratio` seul (244 fichiers).

Chaque lot se mesure sur `scripts/run-wpt.sh --subset css/css-text/white-space`
puis sur le sous-ensemble complet.
