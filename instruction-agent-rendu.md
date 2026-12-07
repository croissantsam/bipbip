# Instruction — Agent A : moteur de rendu (`agent/rendu`)

Contexte : SwiftForge, moteur de navigation indépendant (Rust + shell macOS), sans
WebKit/Chromium/Gecko. Lis `README.md`, `docs/standards/css.md` et
`docs/standards/layout.md` avant de commencer.

Un agent **B** travaille en parallèle sur la plateforme web et le shell. Vos
périmètres de fichiers sont disjoints : tout fichier hors de « Tu possèdes » est
interdit, même pour une correction d'une ligne.

## Mission

Trois lots, dans cet ordre. Un lot n'est terminé que si ses tests nommés passent.

1. **`z-index` / stacking contexts** — l'ordre de peinture est aujourd'hui
   structurel : modales, menus et tooltips passent au mauvais niveau.
2. **`position: fixed` ancré au viewport** — aujourd'hui traité comme `absolute`,
   il défile avec la page.
3. **`text-overflow: ellipsis`** — aujourd'hui le texte est coupé net.

## Mise en place

```sh
# Depuis la racine du dépôt. L'arbre peut être sale : ne le nettoie pas.
git worktree add -b agent/rendu ../swiftforge-rendu HEAD
cd ../swiftforge-rendu

# Build isolé, hors du dépôt : l'agent B compile en même temps.
export CARGO_TARGET_DIR=/tmp/sf-target-rendu
```

- Branche `agent/rendu` : ne rebase pas, ne merge pas, ne push pas.
- Repli sans worktree : même checkout, mêmes règles de fichiers, même
  `CARGO_TARGET_DIR`.
- `scripts/build-engine.sh` et `build-app.sh` écrivent dans `rust/target`
  (chemin en dur) : ne les lance pas avec `CARGO_TARGET_DIR` défini, et ils ne
  sont pas nécessaires à tes lots.

## Propriété des fichiers

**Tu possèdes :**

```
rust/crates/swiftforge-css/**
rust/crates/swiftforge-layout/**
rust/crates/swiftforge-display/**
rust/crates/swiftforge-render/**
rust/crates/swiftforge-oracle/**
rust/crates/swiftforge-page/src/**
rust/crates/swiftforge-page/tests/**
docs/standards/css.md
docs/standards/layout.md
```

**Lecture seule (propriété de B) :** `swiftforge-js`, `swiftforge-webapi`,
`swiftforge-net`, `swiftforge-ffi`, `swiftforge-browser`, `swiftforge-renderer`,
`swiftforge-ipc`, `swiftforge-core`, `swiftforge-html`, `macos/`,
`docs/standards/{js,html,networking,eventloop,accessibility}.md`.

**Interdits aux deux agents** (arbitrage par l'agent principal) : `Cargo.toml`
racine, `README.md`, `docs/architecture/`, `docs/security/`, `docs/decisions/`,
`scripts/`, `instruction (3).md`.

**Partagé, append seulement :** `HANDOFF.md` (voir plus bas).

## Lot 1 — `z-index` et stacking contexts

- Lire `z-index` dans la cascade et le porter au layout.
- Nouveau stacking context pour : `position` ≠ `static` avec `z-index` ≠ `auto` ;
  `opacity` < 1 ; `transform` ≠ `none`.
- Ordre de peinture dans `swiftforge-display/src/builder.rs` : au sein d'un
  context, fonds et descendants non positionnés dans l'ordre du document, puis
  positionnés par `z-index` croissant (négatifs, puis `auto`/`0`, puis positifs),
  ordre source à valeur égale ; un enfant ne traverse jamais le context parent.
- Ne pas casser `sticky`, `overflow: hidden`, `border-radius`, `clip-path`.

Tests (`swiftforge-display/tests/` ou `swiftforge-page/tests/`) :
`z_index_paints_a_positioned_box_above_a_later_sibling`,
`a_negative_z_index_paints_before_the_normal_flow`,
`an_element_never_escapes_its_parent_stacking_context`,
`opacity_creates_a_stacking_context`, `transform_creates_a_stacking_context`.

## Lot 2 — `position: fixed` ancré au viewport

- Nouveau champ explicite sur `LayoutBox` (pas un booléen réutilisé).
- Offsets résolus contre le viewport, boîte hors du flux comme `absolute`.
- Drapeau `fixed` sur l'op de peinture ; le scroll de
  `swiftforge-page/src/interactive.rs` ne translate pas ces ops, et
  `copy_scrolled` est désactivé quand une op `fixed` existe (comme
  `has_sticky_paint`).
- Le hit-testing utilise la position viewport.

Tests : `a_fixed_box_does_not_move_when_the_page_scrolls`,
`a_fixed_box_offsets_from_the_viewport_not_the_containing_block`,
`scrolling_with_a_fixed_box_matches_a_full_repaint`,
`a_click_on_a_fixed_box_hits_it_after_scrolling`.

## Lot 3 — `text-overflow: ellipsis`

- Parser `clip | ellipsis` et le propager au layout.
- Ellipsis seulement avec `overflow: hidden` et une seule ligne : mesurer le
  préfixe qui tient en réservant la largeur de `…`, produire le run tronqué et ne
  jamais déborder du clip.
- Le run final garde les offsets UTF-16 du texte source (pas d'index inventés).

Tests : `an_ellipsis_replaces_the_text_that_does_not_fit`,
`text_overflow_clip_cuts_without_an_ellipsis`,
`an_ellipsized_run_stays_inside_its_clip`.

## Coordination

`HANDOFF.md` à la racine, **append uniquement**, sous `## Agent A — <date>` :

- ce que tu as changé et qui doit le savoir (champs, comportements) ;
- ce dont tu as besoin de B, sans jamais éditer son code ;
- les décisions d'interface non triviales.

Ne modifie jamais la section de B et ne supprime rien. Toute nouvelle dépendance
passe par `HANDOFF.md` + accord : ne touche pas au `Cargo.toml` racine.

## Règles

- **Pas de revendication sans test** : une matrice `docs/standards/*.md` ne passe à
  ✅ que si un test nommé l'exerce ; le reste reste ❌.
- Pas de faux benchmark, pas de special-case pour une page, une URL ou un test.
- Tests nommés en anglais, décrivant le comportement.
- Ne casse aucune assertion existante ; si un test devient faux parce que le
  comportement change légitimement, mets-le à jour dans ton périmètre et explique
  pourquoi dans le commit.
- Un commit par lot, préfixes `css:`, `layout:`, `display:`, `render:`. Jamais
  `git add -A` (l'arbre peut contenir le travail de B).

## Vérifications

```sh
cargo test -p swiftforge-css
cargo test -p swiftforge-layout
cargo test -p swiftforge-display
cargo test -p swiftforge-render
cargo test -p swiftforge-page
cargo test -p swiftforge-oracle
```

Si une commande échoue à cause d'un fichier de B, ne le corrige pas : note-le dans
`HANDOFF.md`. Ne lance pas `cargo test --workspace` (B compile en parallèle).

## Livraison

- Les 3 lots et leurs tests passent ; les matrices CSS/layout sont à jour.
- `git status` ne montre que tes fichiers.
- Rapport final : ce qui est fait avec les noms de tests, ce qui ne l'est pas et
  pourquoi, les commandes et leur résultat exact (échecs inclus), ce que B ou
  l'agent principal doit savoir, les fichiers touchés.

Hors périmètre : GC, JIT, Web APIs, shell macOS, FFI, réseau, DOM ; refonte du
moteur de layout ; nettoyage opportuniste ; `target/`, `DerivedData/`, logs.
