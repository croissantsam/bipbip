# Instruction — Agent B : plateforme web & navigateur (`agent/navigateur`)

Contexte : SwiftForge, moteur de navigation indépendant (Rust + shell macOS
AppKit), sans WebKit/Chromium/Gecko. Lis `README.md`, `docs/standards/js.md` et
`docs/architecture/overview.md` avant de commencer.

Un agent **A** travaille en parallèle sur le rendu (CSS, layout, display, render,
page). Vos périmètres de fichiers sont disjoints : tout fichier hors de « Tu
possèdes » est interdit, même pour une correction d'une ligne.

## Mission

Deux lots, dans cet ordre. Un lot n'est terminé que si ses tests nommés passent.

1. **Événements DOM** — dispatch déclenché uniquement par l'hôte aujourd'hui, pas
   de `node.dispatchEvent`, pas de listeners sur `document`, options `once` /
   `passive` ignorées.
2. **Signets** — stockage moteur en mémoire seulement, aucune UI dans le shell.

## Mise en place

```sh
# Depuis la racine du dépôt. L'arbre peut être sale : ne le nettoie pas.
git worktree add -b agent/navigateur ../swiftforge-navigateur HEAD
cd ../swiftforge-navigateur

# Build isolé, hors du dépôt : l'agent A compile en même temps.
export CARGO_TARGET_DIR=/tmp/sf-target-navigateur
```

- Branche `agent/navigateur` : ne rebase pas, ne merge pas, ne push pas.
- Repli sans worktree : même checkout, mêmes règles de fichiers, même
  `CARGO_TARGET_DIR`.
- `scripts/build-engine.sh` écrit dans `rust/target` (chemin en dur) : lance-le
  avec `env -u CARGO_TARGET_DIR` (ou avant d'exporter la variable). Sinon il
  échoue à copier la bibliothèque.

## Propriété des fichiers

**Tu possèdes :**

```
rust/crates/swiftforge-js/**
rust/crates/swiftforge-webapi/**
rust/crates/swiftforge-net/**
rust/crates/swiftforge-ffi/**
rust/crates/swiftforge-browser/**
rust/crates/swiftforge-renderer/**
rust/crates/swiftforge-ipc/**
rust/crates/swiftforge-core/**
rust/crates/swiftforge-html/**
macos/**
docs/standards/js.md
```

**Lecture seule (propriété de A) :** `swiftforge-css`, `swiftforge-layout`,
`swiftforge-display`, `swiftforge-render`, `swiftforge-oracle`,
`swiftforge-page/**` (src et tests), `docs/standards/{css,layout}.md`.

**Interdits aux deux agents** (arbitrage par l'agent principal) : `Cargo.toml`
racine, `README.md`, `docs/architecture/`, `docs/security/`, `docs/decisions/`,
`scripts/`, `instruction (3).md`.

**Partagé, append seulement :** `HANDOFF.md` (voir plus bas).

## Lot 1 — Modèle d'événements DOM

Dans `swiftforge-webapi` (`event.rs`, `dom.rs`/`dom/`, `context.rs`/`context/`) :

- `node.dispatchEvent(event)` depuis JS : capture → cible → bulle ; retourne
  `false` si `preventDefault()` a été appelé sur un événement annulable.
- `document.addEventListener` / `removeEventListener` / `dispatchEvent`.
- 3e argument : booléen ou `{ capture, once, passive }`. `once` retire le listener
  après son premier appel, même s'il lève ; `passive` rend `preventDefault()`
  sans effet et sans erreur.
- Propriétés : `target`, `currentTarget`, `eventPhase`, `defaultPrevented`,
  `cancelable`, `bubbles`, `timeStamp`, `isTrusted` (`false` pour un événement
  créé par script), `composedPath()` (cible → racine du même arbre).
- Ne pas casser le chemin hôte existant (`EventLoop::dispatch_with`).

Tests (`swiftforge-webapi/tests/`) :
`a_script_can_dispatch_an_event_that_bubbles`,
`dispatch_event_returns_false_when_default_prevented`,
`document_has_a_real_listener_api`,
`a_once_listener_runs_once_even_when_it_throws`,
`a_passive_listener_cannot_prevent_default`,
`composed_path_lists_the_target_and_its_ancestors`,
`a_script_created_event_is_not_trusted`.

## Lot 2 — Signets persistants et UI

- **FFI** : exposer l'énumération (titre, URL, id stable) et la suppression, dans
  le style existant (handle, status, last-error). Les symboles actuels
  (`sf_engine_add_bookmark`, `sf_engine_bookmark_count`) restent compatibles.
- **Stockage** shell : `BookmarksStore` en JSON dans
  `~/Library/Application Support/SwiftForge/bookmarks.json`, écriture atomique,
  erreurs remontées. `Codable` + `JSONEncoder`, pas de dépendance externe.
- **UI** : menu `Signets` (ajouter la page courante ⌘D, liste, supprimer), items
  validés (grisés sans page), dans le style de `AppMainMenu.swift` (responder
  chain, `validateMenuItem`).
- L'écriture disque ne se fait pas dans un callback de rendu.

Tests :

- Rust (`swiftforge-ffi`) : ajouter, lister, supprimer, vérifier ordre et ids.
- Swift (`macos/SwiftForgeAppTests/`) : aller-retour JSON, fichier absent, fichier
  corrompu → store vide sans crash, sans lancer NSApp.

## Coordination

`HANDOFF.md` à la racine, **append uniquement**, sous `## Agent B — <date>` :

- ce que tu as changé et qui doit le savoir (symboles FFI, options d'API) ;
- ce dont tu as besoin de A, sans jamais éditer son code (notamment
  `swiftforge-page`) ;
- les décisions d'interface non triviales.

Ne modifie jamais la section de A et ne supprime rien. Toute nouvelle dépendance
passe par `HANDOFF.md` + accord : ne touche pas au `Cargo.toml` racine.

## Règles

- **Pas de revendication sans test** : une matrice ne passe à ✅ que si un test
  nommé l'exerce.
- Pas de faux benchmark, pas de special-case pour une page, une URL ou un test.
- Pas de stub qui ment : si tu ne peux pas implémenter, documente le gap.
- Tests nommés en anglais, décrivant le comportement.
- Ne casse aucune assertion existante ; si un test devient faux parce que le
  comportement change légitimement, mets-le à jour dans ton périmètre.
- Un commit par lot, préfixes `webapi:`, `ffi:`, `shell:`. Jamais `git add -A`
  (l'arbre peut contenir le travail de A).

## Vérifications

```sh
cargo test -p swiftforge-webapi
cargo test -p swiftforge-js
cargo test -p swiftforge-ffi
cargo test -p swiftforge-net

env -u CARGO_TARGET_DIR ./scripts/build-engine.sh
./scripts/build-app.sh
xcodebuild test -project macos/SwiftForge.xcodeproj -scheme SwiftForge
```

Si `xcodebuild` échoue pour une raison d'environnement (signature, pas de
simulateur), dis-le tel quel : ne prétends pas que les tests Swift passent. Ne
lance pas `cargo test --workspace` (A compile en parallèle).

## Livraison

- Les deux lots et leurs tests passent ; `docs/standards/js.md` est à jour.
- `git status` ne montre que tes fichiers.
- Rapport final : ce qui est fait avec les noms de tests, ce qui ne l'est pas et
  pourquoi, les commandes et leur résultat exact (`xcodebuild` inclus), ce que A
  ou l'agent principal doit savoir, les fichiers touchés.

Hors périmètre : CSS, layout, display, paint ; `contenteditable` et caret ; GC,
JIT, refonte du runtime ; HTTP/2 ; nouvelles dépendances lourdes ; `target/`,
`DerivedData/`, logs.
