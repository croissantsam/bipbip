# Instruction — Agent C : runtime JavaScript, mémoire et GC (objectif Chrome)

Tu prends le chantier qui décide si SwiftForge peut un jour être comparé à Chrome :
le **runtime JavaScript et sa mémoire**. Aujourd'hui c'est un interpréteur
tree-walking à comptage de références, sans heap, sans GC, sans VM, sans JIT. Ton
objectif n'est pas « moins de fuites » : c'est un runtime de classe Chrome, avec
les jalons mesurables qui vont avec.

Lis d'abord : `README.md`, `docs/standards/js.md` (tout, en particulier la section
« No garbage collector »), `docs/security/threat-model.md` (ligne 169),
`docs/standards/eventloop.md`, `docs/architecture/overview.md`.

Autres fiches du dépôt : `instruction-agent-rendu.md` (A, rendu) et
`instruction-agent-navigateur.md` (B, plateforme). Elles sont livrées. Tu ne
touches pas à leurs fichiers ; tu peux lire tout le dépôt.

---

## 0. L'objectif, dit sans détour

**« Niveau Chrome » pour un runtime JS se mesure, il ne se déclare pas.** La cible
complète, celle vers laquelle tu travailles :

| Axe | Chrome / V8 | SwiftForge aujourd'hui | Cible du chantier |
|---|---|---|---|
| Conformité ECMAScript | test262 quasi complet | 0 % mesuré, aucune suite | **≥ 95 %** des parties non-annexe B, publié dans le README |
| Mémoire | GC générationnel incrémental | `Rc`, cycles fuient | **RSS stable sur 1 h**, pauses p99 < 5 ms |
| Débit | Ignition + Sparkplug + Maglev/TurboFan | interpréteur AST | VM bytecode puis **JIT baseline**, puis un tier optimisant |
| Objets | hidden classes, IC polymorphes, elements kinds | `HashMap` + `order`, IC monomorphe | shapes + transitions, IC polymorphe |
| Faibles références | `WeakRef`, `FinalizationRegistry`, `WeakMap` réels | `WeakMap`/`WeakSet` en `Rc` fort | sémantique complète après GC |
| Robustesse | fuzzing continu, vérification mémoire | tests maison | mode stress + poisoning + fuzzing |

Tu ne peux pas tout faire en un mandat. **Tu peux tout planifier, tout mesurer, et
livrer par étapes qui ne se contredisent jamais.** C'est ce que cette fiche
organise.

---

## 1. État des lieux vérifié (7 décembre 2026, `e94b7ed`)

**Le modèle de valeurs** (`rust/crates/swiftforge-js/src/value.rs`) :

```rust
pub enum Value {
    Undefined, Null, Bool(bool), Number(f64),
    String(Rc<str>), Symbol(u64, Option<Rc<str>>),
    Object(Rc<RefCell<Object>>),
    Function(Rc<Function>),
    Promise(Rc<RefCell<Promise>>),
}
pub type Env = Rc<RefCell<Scope>>;       // runtime.rs:20
pub type PropMap = HashMap<PropertyKey, Value, FxHasher>;  // + order: Vec<PropertyKey>
```

**Ce qui n'existe pas** : aucun heap, aucune racine déclarée, aucune barrière
d'écriture, aucun compteur d'objets vivants, aucun bytecode, aucun JIT, aucun
test262, aucun WPT, aucun harnais mémoire. `Interpreter` (`runtime.rs:228`) tient
`global`, `this`, `microtasks`, `module_exports` et un `ic` monomorphe keyé sur
`(uid, key, version)` ; il n'y a **aucune pile d'opérandes** — les valeurs
temporaires vivent dans les frames Rust de l'évaluateur.

**La fuite, mesurée ce jour sur HEAD, profil `release`**, avec
`rust/crates/swiftforge-js/examples/gc_probe.rs` (sonde non committée, à toi) :

| Run | RSS départ | après 100 000 appels | croissance | par appel |
|---|---|---|---|---|
| Fuite (`function make(){ function C(){} C.prototype.marker = 1; } make();`) | 4,3 Mo | **147,1 Mo** | **+142,7 Mo** | **1 461 octets** |
| Témoin (cycle cassé, `C = null`) | 2,8 Mo | 2,9 Mo | +48 Ko (bruit) | ~0 |

La croissance est linéaire (1 457 / 1 461 / 1 518 / 1 461 octets par appel). Run
soutenu : 460 000 appels en moins d'une seconde → 718 Mo. Le renderer est plafonné
à **1 Gio** (`swiftforge-browser/src/lib.rs:79`) et tué au-delà (`:607`) : la
fuite est un chemin de mise à mort, pas une dérive.

**Le cycle typique** : `runtime/exec.rs` construit
`Function::User { closure: env.clone(), .. }` puis définit la fonction **dans ce
même `env`** : `frame → function → closure → frame` survit à l'appel. Même cause
pour toute déclaration liée dans la portée qu'elle capture (`let`/`const`,
arrow, classe et méthodes).

**Ce qui existe déjà et sur quoi t'appuyer** : `uid` d'objet (identité stable,
jamais l'adresse), `version` pour invalider l'IC, un `Profile` de compteurs, une
table `FnEntry` (`runtime/proto.rs`) nettoyée par `Drop for Function`, et une
branche `spike/cycle-collector` (`8820151`) avec `release_self_cycles` — voir §6.

---

## 2. Mise en place

```sh
# Depuis la racine du dépôt. Ne nettoie pas l'arbre : travaille sur ta branche.
git worktree add -b agent/runtime ../swiftforge-runtime HEAD
cd ../swiftforge-runtime

# Build isolé, hors du dépôt.
export CARGO_TARGET_DIR=/tmp/sf-target-runtime
```

- Branche `agent/runtime` : ne rebase pas, ne merge pas, ne push pas.
- `scripts/build-engine.sh` écrit dans `rust/target` en dur : lance-le avec
  `env -u CARGO_TARGET_DIR`.
- `rust/crates/swiftforge-js/examples/gc_probe.rs` existe dans le checkout
  principal mais n'est pas committé. Récupère-le, range-le, commite-le avec la
  baseline : c'est l'outil de mesure du chantier.
- Ne touche pas `Cargo.toml` racine, `README.md`, `docs/architecture/`,
  `docs/security/`, `scripts/`, `instruction (3).md`.

---

## 3. Périmètre

**Tu possèdes :**

```
rust/crates/swiftforge-js/**
docs/standards/js.md
docs/standards/gc.md                     (nouveau, matrice du GC)
docs/decisions/0042-garbage-collection.md (nouvel ADR)
```

**Tu peux modifier, uniquement pour brancher le GC, de façon additive et sans
changement de comportement observable** (et tu le listes dans ton rapport) :

```
rust/crates/swiftforge-webapi/**     racines hôte, cycles DOM↔JS, finaliseurs
rust/crates/swiftforge-dom/**        durée de vie des wrappers
rust/crates/swiftforge-ffi/**        handles exposés au shell
rust/crates/swiftforge-browser/**    limites mémoire, télémétrie du renderer
```

**Lecture seule :** `swiftforge-page`, `swiftforge-layout`, `swiftforge-css`,
`swiftforge-display`, `swiftforge-render`, `swiftforge-oracle`, `swiftforge-html`,
`swiftforge-net`, `swiftforge-ipc`, `swiftforge-core`, `macos/`, `scripts/`.

Règle : **une modification hors de `swiftforge-js` doit être nécessaire au GC**,
pas une occasion de ranger. Si elle change un comportement, elle n'est pas
additive : écris-la dans `HANDOFF.md` et demande l'arbitrage.

---

## 4. L'architecture cible (à écrire dans l'ADR avant de coder)

### 4.1 Représentation

- `Value` compact (16 octets visés) : SMI taggé pour les entiers, pointeur taggé
  vers le heap, `f64` boxé ou NaN-boxing. Le `enum` actuel fait au moins 24 octets
  et chaque variante porte un `Rc` : il ne survivra pas au heap.
- `Heap` possédé par l'`Interpreter` : arène d'objets, `ObjId(u32)`, liste libre,
  générations (nursery semi-space + vieux mark-sweep ou Immix).
- `Handle<T>` : référence enracinée, enregistrée dans un `HandleScope`. Toute
  valeur qui survit à un point de safepoint est un handle.
- `RootSet` par interpréteur : global, pile d'opérandes VM, frames, microtâches,
  timers, listeners, `MODULE_CACHE`, registre de symboles, tables thread-local,
  racines hôte.

### 4.2 Collecteur

- **Nursery** : copie (Cheney), allocation bump-pointer, promotion au survol.
- **Vieux** : mark-sweep non compactant d'abord (les `uid` et l'IC survivent),
  puis compactant/Immix si la fragmentation le justifie.
- **Incrémental** : marquage par tranches, barrières d'écriture, remembered set
  vieux→jeune. Objectif de pause p99 < 5 ms.
- **Finalisation** : `WeakRef`, `FinalizationRegistry`, `WeakMap`/`WeakSet` réels,
  finaliseurs hôte (wrapper DOM mort) exécutés hors du chemin de collection.

### 4.3 Exécution

- **Bytecode** : compilateur AST → bytecode, exécuteur à pile d'opérandes
  explicite. C'est la condition des racines visibles **et** du JIT.
- **IC polymorphe** keyé sur la shape (et non plus un seul slot monomorphe), avec
  invalidation par `version`.
- **Shapes** : carte de propriétés partagée avec transitions, `elements kinds`
  (packed/holey × SMI/double/object), remplace `HashMap` + `order` sur le chemin
  chaud.
- **JIT** : baseline (traduction 1:1 du bytecode) avant tout tier optimisant ;
  déoptimisation obligatoire dès qu'une spéculation casse.

### 4.4 Ordre imposé, et pourquoi

1. Instrumenter (sinon rien n'est prouvable).
2. Cycles sur `Rc` (gain immédiat, faible risque).
3. Bytecode (racines + base du JIT).
4. Heap + GC traçant.
5. Générationnel/incrémental.
6. JIT baseline, puis optimisant.
7. Conformité et durcissement en continu.

**Ne saute pas l'étape 3 pour aller à 4.** Un GC traçant sans pile d'opérandes
explicite te force à scanner la pile Rust : shadow stack ingérable, un oubli = usage
après libération silencieux. C'est le piège qui a tué plus de moteurs amateurs que
tous les autres réunis.

---

## 5. Le programme, étape par étape

Chaque étape a un livrable, un critère de sortie mesuré, et une durée indicative
pour **une personne à plein temps**. Elles se cumulent : 3 à 5 ans pour un runtime
crédible, pas 6 mois. Ne prétends jamais avoir fini une étape sans son critère.

### Étape 0 — Instrumenter (2–3 semaines)

- Point d'allocation unique : `Heap::object()`, `Heap::function()`, `Heap::scope()`,
  `Heap::promise()`. 16 sites `Rc::new(RefCell::new(` et 698 usages de
  `Value::Object`/`Value::Function` : c'est mécanique, mais c'est ce qui rend la
  suite possible.
- Compteurs exacts (pas estimés) derrière `SF_GC_STATS=1` : vivants par type,
  octets, allocations/seconde.
- Harnais de fuite reproductible : le programme qui fuit, le témoin, et les six
  formes à couvrir (bloc, classe + méthode, classe + statique seule, objet
  littéral qui capture, `for..of`, générateur suspendu).
- Harnais 1 h : Croissant, RSS échantillonné toutes les 10 s, CSV, échec si
  croissance anormale ou mort du processus.
- ADR 0042 : les invariants (identité par `uid`, pas de sémantique dans `Drop`,
  toute table keyée par adresse est une racine invisible).

**Sortie** : compteurs qui suivent la liveness (0 sur le témoin, N sur la fuite),
harnais 1 h opérationnel, ADR écrit, **aucun test existant modifié**.

### Étape 1 — Collecteur de cycles (2–4 mois)

Trial deletion (Bacon–Rajan) sur `Object`, `Function`, `Scope`, `Promise`.
Registre des conteneurs, décréments bufferisés, marquage des candidats, essai de
suppression. Déclenchement sur seuil d'allocations et au repos, **jamais à chaque
appel** (le spike payait +1,8 %/+2,5 % pour ça).

Remplacer `Drop for Function` → `forget_function` par un balayage keyé sur `uid`.
Traiter ou documenter les cinq limites du spike (§6).

**Sortie** : 100 000 appels ≤ 5 Mo (contre 143 Mo), six scénarios à 0 quand rien
n'est retenu, régression ≤ 2 % sur Speedometer (3/20 aujourd'hui) et sur
`swiftforge-js` release, mode stress vert.

### Étape 2 — Bytecode (6–12 mois)

- Compilateur AST → bytecode (pile d'opérandes, sauts, constantes, fermetures).
- Exécuteur à boucle de dispatch ; `goto` sur les sauts, pas de récursion Rust
  par nœud.
- `Frame` explicite : registres/stack slots, `this`, portée, point de reprise.
- Conserver l'évaluateur AST comme oracle de test : les deux doivent produire les
  mêmes résultats sur toute la suite existante.

**Sortie** : tous les tests passent sur les deux moteurs ; ≥ 30 % plus rapide sur
les suites Speedometer qui terminent ; pile d'opérandes inspectable (dump).

### Étape 3 — Heap et GC traçant (6–9 mois)

- `Value` compact, `Heap`, `ObjId`, `Handle`, `HandleScope`, `RootSet`.
- Mark-sweep non compactant sur le vieux, copie sur la nursery.
- Racines hôte branchées : webapi (wrappers, listeners, observers, timers),
  ffi (handles shell), browser (télémétrie).
- Finaliseurs explicites pour tout ce que `Drop` faisait.

**Sortie** : 1 h Croissant à ±10 %, 0 croissance sur la sonde, aucune régression
> 5 % sur Speedometer, test262 inchangé, aucune fuite détectée par le mode stress
sur 24 h.

### Étape 4 — Générationnel et incrémental (3–6 mois)

Barrières d'écriture, remembered set, marquage par tranches, sweeping paresseux,
politiques de promotion. **Sortie** : pauses p99 < 5 ms, débit d'allocation
soutenu, mémoire stable sur 1 h avec des pics.

### Étape 5 — Faibles références et finalisation (1–2 mois)

`WeakRef`, `FinalizationRegistry`, `WeakMap`/`WeakSet` réels (aujourd'hui en `Rc`
fort), finaliseurs hôte idempotents et hors safepoint. **Sortie** : les tests
`WeakMap`/`WeakSet` de `js.md` cessent d'être des limites documentées.

### Étape 6 — JIT (6–18 mois)

Baseline d'abord (traduction 1:1, pas d'optimisation), puis un tier optimisant
(spéculations, déoptimisation, on-stack replacement si tu y arrives).
**Sortie** : Speedometer ≥ 50 % des suites qui terminent, interaction à 60 fps sur
une page type, et aucun crash de déoptimisation sur 1 h de Croissant.

### Étape 7 — Conformité (en continu, dès l'étape 0)

- Intégrer **test262** et publier le pourcentage réel dans le README.
- Intégrer un sous-ensemble **WPT** (DOM, events, fetch) et publier de même.
- Tests différentiels : chaque écart avec Node/V8 doit être soit corrigé, soit
  documenté comme limite assumée dans `js.md`.

**Sortie** : ≥ 95 % test262 (hors annexe B), score publié et suivi à chaque commit.

### Étape 8 — Durcissement (en continu)

Mode stress (collecter à chaque allocation), poisoning des objets libérés,
`cargo-fuzz` sur le parser et le bytecode, vérification qu'aucun pointeur ne
survit à une collection. **Sortie** : 0 usage après libération sur les suites et
sur 1 h de Croissant en mode stress.

---

## 6. La branche `spike/cycle-collector`

`8820151` contient `release_self_cycles` : `runtime.rs` +87, `proto.rs` +234,
`calls.rs`, `exec.rs`. **Ne la merge pas** : elle embarque aussi des changements
réseau et deux fiches d'instructions qui ne sont pas à toi. Récupère les hunks
`runtime.rs`, `calls.rs`, `exec.rs`, `proto.rs` et réécris-les proprement.

Ses limites connues, à traiter ou à documenter dans `js.md` : un objet littéral qui
capture la fonction (`const o = { C: C }`), une classe en dernière instruction de
bloc (la valeur de retour du bloc retient la méthode), les états de générateurs,
les built-ins globaux installés par interpréteur, les bindings `for..of`/`for..in`.

---

## 7. Points durs du code actuel

1. **Aucune racine visible.** L'évaluateur est tree-walking ; les `Value`
   temporaires vivent dans les frames Rust. Tant que ce n'est pas réglé par le
   bytecode, un GC traçant est impossible — et c'est pour ça que l'ordre §4.4
   n'est pas négociable.
2. **`Rc` partout.** 96 `Rc<`, 46 `RefCell<` dans `swiftforge-js` ; 29 `Rc` et
   66 constructions de `Value::Object` dans `swiftforge-webapi`. Chaque site est
   une migration à faire, et chaque nouveau `Rc` ajouté d'ici là renchérit le coût.
3. **`Drop` sémantique.** `Drop for Function` supprime l'entrée de prototype,
   statics et accessors (`runtime/proto.rs`). Avec un GC, la mort n'est plus
   déterministe : sans finaliseur, tu échanges une fuite mémoire contre une fuite
   de tables.
4. **Tables thread-local keyées par adresse** : `proto.rs` (`TABLES`,
   `PENDING_FORGET`), `clone.rs`, `util.rs`, `runtime/generator.rs` (continuations
   suspendues), `builtins.rs`, registre de symboles, `MODULE_CACHE`. Racines
   invisibles **et** fuites à elles seules.
5. **Closures opaques.** `Object::assign_hook: Option<Rc<dyn Fn(&str, &Value)>>`
   et `NativeFn = Box<dyn Fn(...)>` capturent de l'état arbitraire, souvent du
   DOM. Un GC ne voit pas dedans : ce sont des feuilles, ou il faut les convertir
   en objets du heap à pointeur externe.
6. **Frontière hôte.** Les nœuds DOM et les wrappers JS se retiennent mutuellement
   (listeners, timers, observers, `Context`). Il faut un `RootSet` par contexte et
   un protocole de finalisation des wrappers, sinon le GC ne libérera rien de ce
   qui touche au DOM — ou libérera trop.
7. **Promesses et microtâches.** `reactions: Vec<(Value, Value, Option<Value>)>`
   et la file de microtâches retiennent des valeurs : racines à part entière.
8. **`Object::version` et l'IC.** L'IC monomorphe est keyé sur `(uid, key,
   version)`. Un GC déplaçant casserait une clé par adresse : garde `uid` stable,
   jamais de pointeur dans une clé ou un cache.
9. **Pas de shapes.** `PropMap` est un `HashMap` + `order` : correct, mais loin du
   chemin chaud de V8. À introduire après le heap, pas avant (sinon tu optimises
   une représentation que tu vas jeter).
10. **28 built-ins globaux par interpréteur** et un `MODULE_CACHE` global : chaque
    `Interpreter` en garde une grappe. C'est petit à l'échelle d'un onglet, mais
    c'est une fuite par interpréteur créé — et un test WPT en crée des milliers.

---

## 8. Mesure et jalons

Toute affirmation doit venir d'une commande reproductible : commit, profil, date,
nombre d'appels.

| Jalon | Mesure | Seuil |
|---|---|---|
| Baseline committée | `gc_probe leak 100000` | 147 Mo, 1 461 o/appel (référence) |
| Fin étape 0 | compteurs vs RSS | compteurs exacts, témoin à 0 |
| Fin étape 1 | `gc_probe leak 100000` | **≤ 5 Mo**, témoin 0 |
| Fin étape 2 | Speedometer + tests | ≥ 30 % plus rapide, 100 % des tests sur les deux moteurs |
| Fin étape 3 | 1 h Croissant | RSS ±10 %, 0 croissance sur la sonde |
| Fin étape 4 | pauses | p99 < 5 ms |
| Fin étape 5 | `WeakRef`/`WeakMap` | tests sémantiques verts |
| Fin étape 6 | Speedometer | ≥ 50 % des suites qui terminent |
| Fin étape 7 | test262 | ≥ 95 % (hors annexe B), publié |
| Fin étape 8 | stress/fuzz | 0 usage après libération, 0 crash |

Règle absolue : **aucun score fabriqué**. Si `/tmp/speedo` ou `/tmp/croissant`
manque, les tests se skippent : dis-le, ne présente pas un skip comme un succès.

---

## 9. Règles de travail

- **Pas de revendication sans mesure.** Un chiffre dans `js.md`, `gc.md` ou l'ADR
  vient d'un run que tu peux relancer en une commande.
- **Pas de special-case** pour la sonde, une page, une URL ou un test.
- **Pas de stub qui ment.** Un GC partiel documenté comme partiel vaut mieux qu'un
  `collect()` vide présenté comme complet.
- Ne casse aucune assertion existante. Un test qui devient faux parce que la
  libération change légitimement se met à jour dans ton périmètre, avec la raison
  dans le commit.
- Tests nommés en anglais, décrivant le comportement
  (`a_dead_closure_cycle_is_reclaimed`, pas `gc_test`).
- Commits petits, un livrable par commit, préfixes `js:`, `gc:`, `vm:`, `jit:`.
  Jamais `git add -A`.
- Ne push pas, ne merge pas, ne touche pas `main`.
- `HANDOFF.md` à la racine, append seulement, sous `## Agent C — <date>` : ce que
  tu changes hors `swiftforge-js`, ce dont tu as besoin ailleurs, les décisions
  d'interface non triviales.

---

## 10. Vérifications

Avant chaque livraison :

```sh
cargo test -p swiftforge-js
cargo test -p swiftforge-webapi
cargo test -p swiftforge-page
cargo test -p swiftforge-ffi
```

La mesure, avec le même binaire avant/après :

```sh
CARGO_TARGET_DIR=/tmp/sf-target-runtime cargo run --release -p swiftforge-js \
  --example gc_probe -- leak 100000
CARGO_TARGET_DIR=/tmp/sf-target-runtime cargo run --release -p swiftforge-js \
  --example gc_probe -- control 100000
```

Si tu ajoutes des tests262/WPT, ils doivent avoir un mode « court » exécutable en
CI et un mode complet à la main, avec le résultat écrit dans un fichier.

---

## 11. Livraison attendue

1. Ce qui est implémenté, étape par étape, avec les mesures avant/après.
2. Ce qui ne l'est pas, et pourquoi (une dépendance manquante, un choix d'ordre,
   une limite de temps — pas « plus tard »).
3. Les commandes lancées et leur résultat exact, échecs et skips inclus.
4. Les fichiers touchés, y compris hors `swiftforge-js` et pourquoi.
5. Ce que l'agent principal ou les autres chantiers doivent savoir : racines à
   brancher, API hôte à adapter, risques de régression.
6. La mise à jour de `docs/standards/js.md` et `docs/standards/gc.md` : ce qui est
   vrai après ton travail, avec les chiffres, et les fuites qui restent.

Ne dis jamais « la fuite est corrigée » : donne des octets par appel, un commit et
une commande.

---

## 12. Risques à garder en tête

- **Le GC est un chantier de plusieurs années** : 12–18 mois pour GC traçant + VM
  en solo, 3–5 ans pour un runtime de classe Chrome. Un mandat court doit livrer
  une étape complète, pas un tiers de trois étapes.
- **Chaque mois d'attente renchérit la migration** : chaque nouveau `Rc` est un
  site de plus à convertir. Si tu dois choisir, fais l'étape 0 et l'ADR tout de
  suite, même si le reste attend.
- **Un GC non testé est pire que pas de GC** : ramasse les mauvais objets et tu
  obtiens des crashes non déterministes. Le mode stress et le poisoning ne sont
  pas optionnels.
- **Le JIT avant le GC est une erreur classique** : tu optimises une mémoire que
  tu vas réécrire.
- **La conformité n'attend pas** : test262 dès maintenant, sinon tu ne sauras
  jamais si un bug vient du langage ou du collecteur.
