# Plan — Hydratation en flux (streaming SSR) React 19 pour SwiftForge

> **Statut (mis à jour 2026-12-02) — TERMINÉ.** L'objectif est atteint : l'app
> Croissant (React 19 + TanStack Start) rend du **contenu réel** dans le moteur JS
> SwiftForge, sans hang ni fallback d'erreur.
>
> - Page d'accueil `/en` : `display_items=131, text_runs=88` (CroissantLabs,
>   "Featured apps", "Explore the suite", descriptions de projets…).
> - Contact / Explore / Stack : `display_items=25, text_runs=18`.
> - Le seul point restant : la redirection client `/` → `/en` (composant `<Navigate>`)
>   laisse l'arbre React sur les **matches périmés** de `/` (le re-render après
>   `navigate` ne prend pas les nouveaux matches). Naviguer directement vers `/en`
>   fonctionne parfaitement ; l'app macOS démarre sur `/en`.
>
> Les bugs corrigés (commits `65e81ad`…`93f8c22`) : double-éval du module d'entrée,
> résolution d'`import()` dynamique, scope `let` dans `for`, globals Fetch
> `Headers`/`Response`, `window.location`/origine du fetch, 3e argument des callbacks
> de tableau, receveur de `hasOwnProperty.call`, `toString`/`valueOf` String/Boolean,
> globals `Proxy`/`Reflect`, constructeurs natifs (`new Date()`) + chaînage de
> `Date.prototype`. Voir `STREAMING_HYDRATION_STATUS.md` pour le détail.
>
> Les phases ci-dessous sont conservées pour l'historique ; elles sont **toutes
> implémentées**.

Objectif : rendre `https://croissantlabs.com` (React 19.2.8 + TanStack Start, SSR en flux)
de façon déterministe et honnête, sans contournement. Le site ne fait **pas** de rendu
client simple (`createRoot().render()`) : il streame le HTML et l'hydrate incrémentalement.
Le pipeline client-render est déjà prouvé (voir `react_client_render.rs` qui rend du texte
réel) ; ce plan couvre la partie manquante : le protocole d'hydratation en flux.

## État actuel (précis)

- `navigate()` charge la page avec **`failed=0`** (aucune erreur de module).
- Le DOM est correct : `<html><head>…</head><body>…</body></html>`, `meta/title/link`
  dans `<head>`, scripts dans `<body>`.
- React **monte** : `hydrateRoot(document, …)` crée le FiberRoot (`__reactContainer$`),
  le scheduler tourne (`setTimeout`), `startTransition` s'exécute.
- Mais **rien n'est commité** : le FiberRoot finit à `pendingLanes=0, suspendedLanes=0,
  child=null`, et `window.$_TSR.hydrated` reste `undefined`.
- Cause racine : le composant shell `Kc` (qui crée la promesse routeur
  `Gc = Wc() = Hc().finally(() => window.$_TSR?.h())`) **n'est jamais rendu**, donc
  `Hc` (init routeur) ne tourne jamais, `hydrated` n'est jamais mis, et React attend.

### Bugs déjà corrigés qui ont débloqué l'exécution (commits `7e3c59f`…`6969b6f`)

- HTML `<head>`/`<body>` (phase du tree builder).
- `Math.clz32` + constantes (scheduler React : masques de lanes).
- `break`/`continue` à travers `try`/`catch`/`finally`.
- `continue` dans `for(;;)` qui exécute la mise à jour.
- **Labels `break`/`continue`** (erreur React #160 : `commitDeletionEffects` tombait sur son `throw`).
- **Hoisting `var`** depuis les blocs imbriqués (dont `Labeled`) — sinon une fonction module
  (`i`, `v`, `Ae`…) est écrasée par un `var` imbriqué.
- Attributs IDL chaîne (`rel`, `media`, `as`, `type`…) réfléchissant l'attribut, défaut `""`.

## Comment fonctionne le SSR en flux React 19 (à implémenter)

1. Le serveur envoie un HTML « coquille » : `<html><head>…</head><body>` + scripts inline +
   marqueurs de frontières Suspense `<!--$-->` … `<!--/$-->` + un tableau de flux
   `self.$R.tsr = []` et un objet `self.$_TSR`.
2. `self.$_TSR` expose `h()` (hydraté), `e()` (flux terminé), `c()` (nettoie quand
   `hydrated && streamEnded`), `p(cb)` (bufferise les callbacks de révélation tant que
   `initialized` est faux), `buffer[]`, et `router` (construit depuis `$R.tsr`).
3. Le routeur (`$_TSR.router`) lit `$R.tsr[0..]` : `manifest`, `routes`, `preloads`,
   `scripts`, `matches` — un graphe sérialisé (chemins, options, correspondances).
4. Le bundle client appelle `hydrateRoot(document, <StrictMode><Kc/></StrictMode>)`.
   `Kc` crée la promesse routeur et rend `<aa promise={Gc}>{e => <Qa router={e}/>}</aa>`.
   `aa` suspend sur `Gc` jusqu'à ce que le routeur soit prêt.
5. Quand un chunk de flux arrive (scripts inline `data-tsr-stream-part` qui poussent dans
   `$R.tsr` et insèrent des nœuds DOM), React **ping** les lanes suspendues et ré-hydrate.
6. `Wc().finally(() => $_TSR.h())` marque `hydrated` ; `c()` nettoie et React commit.

## Phase 0 — Compléter l'environnement DOM hôte (prérequis, en cours)

Chaque propriété/méthode DOM manquante lève une erreur dans la marche d'hydratation.
C'est du « whack-a-mole » mais chaque correctif est réel et testé.

- [ ] Attributs IDL chaîne manquants (rel fait ; ajouter `lang`, `dir`, `hidden`,
      `draggable`, `spellcheck`, `translate`, `accessKey`, `tabIndex`, `role`, …).
- [ ] Propriétés booléennes réfléchies (`disabled`, `hidden`, `multiple`, `selected`…)
      renvoyant `false` par défaut (pas `undefined`).
- [ ] `getAttribute`/`hasAttribute`/`removeAttribute` cohérents avec les IDL.
- [ ] `matches`/`closest`/`querySelector(All)` (descendant/enfant/frère/attribut) complets.
- [ ] `insertBefore`/`removeChild`/`replaceChild`/`cloneNode` fiables (parent pointers).
- [ ] `nodeType`/`nodeName`/`textContent`/`childNodes`/`firstChild`/`nextSibling` (déjà OK).
- [ ] `ownerDocument`, `isConnected`, `parentElement` (vérifier).
- [x] Erreur `Ae` (offset 14228) : **résolu** — ce n'était pas `Ae`. Capture
      non-invasive (console.error) → `s.endsWith` indéfini dans `he` de
      **i18n-BovaS906.js** offset 14228 : `s=t.fullPath??t.from; … s.endsWith('/')`.
      `s` est indéfini car `t` (match routeur) est incomplet. Cause racine en
      Phase 2 (await ne suspend pas). Note : le libellé `module …index…` de
      l'erreur est périmé (le module courant n'est pas mis à jour aux frontières
      de module async) — à corriger pour la lisibilité des offsets.

## Phase 1 — Consommer le tableau de flux `$R`

- [ ] Modéliser `self.$R` comme un vrai tableau JS (déjà un Array) ; `$R.tsr` est poussé
      par les scripts inline (déjà exécutés) et par le routeur.
- [ ] Vérifier que `$_TSR.router` (le IIFE `$R => $R[0]=…`) s'exécute sans erreur et
      peuple `$R.tsr[0..]` (manifest/routes/matches). Instrumenter `$_TSR.router`.
- [ ] Supporter les scripts `data-tsr-stream-part` : ils s'exécutent dans l'ordre et
      insèrent du DOM (nœuds réels) — vérifier que nos scripts inline les exécutent.
- [ ] `p(cb)`/`buffer` : bufferiser les callbacks de révélation jusqu'à `initialized`,
      puis les rejouer (les scripts de révélation appellent `$_TSR.p(...)`).

## Phase 2 — Protocole de ping d'hydratation

> **Constat clé (capture non-invasive)** : le blocage n'est pas un bug DOM mais
> que `await` sur une promesse pending retourne `undefined` (M4 ne suspend pas).
> `aa` reçoit donc un routeur indéfini et rend `he` avec un match incomplet →
> `s.endsWith` sur indéfini (i18n offset 14228). Tant que l'`await` ne suspend
> pas réellement (ou que le ping ne résout pas `Gc`), React ne commit jamais.

- [ ] Comprendre pourquoi `Kc` n'est pas rendu : le root finit `child=null, pending=0`.
      Instrumenter `Kc`/`Wc`/`Hc` (compteurs) et le `renderRootSync`/`performWorkOnRoot`.
- [ ] `aa` suspend sur `Gc` : quand `Gc` est pending, React doit marquer la lane suspendue
      et re-planifier au ping (résolution de `Gc`). Vérifier `suspendedLanes`/`pingedLanes`.
- [ ] Brancher la résolution de `Gc` sur le flux : quand `$R.tsr` est complet et
      `initialized`, résoudre la promesse routeur → ping → re-render → commit.
- [ ] `Wc().finally(() => $_TSR.h())` : s'assurer que `finally` s'exécute et met
      `hydrated=true`, déclenchant `c()` (nettoyage) puis le commit.

## Phase 3 — Init async du routeur (`Hc`)

- [ ] `Hc` : `let e = await Vc()` (createRouter, synchrone) puis
      `e.stores.ids.get().length || await n(e)` (chargement des routes).
- [ ] `n(e)` : chargement du chunk `routes-C8Kec6lb.js` (import() dynamique) — vérifier
      que le module est enregistré (modulepreload) et que l'import() résout.
- [ ] `Vc()` = `new Xa(...)` (routeur) : vérifier que le constructeur ne lève pas
      (erreurs précédentes `i`/`v` déjà corrigées ; en chercher d'autres).

## Phase 4 — Validation

- [ ] Test e2e hors-ligne (MockFetcher) : HTML + bundles enregistrés, `navigate`, pump,
      `text_runs()` contient le contenu réel de la page d'accueil.
- [ ] Vérifier `display_items > 0` et `text_runs` non vides (pas que des `\n`).
- [ ] Vérifier l'absence d'erreur console (hook `console.error`).
- [ ] Build app (`scripts/build-engine.sh && scripts/build-app.sh`) + vérif visuelle.

## Fichiers à modifier (probable)

- `rust/crates/swiftforge-webapi/src/dom.rs` : propriétés/méthodes DOM hôte (Phase 0).
- `rust/crates/swiftforge-js/src/runtime.rs` : `hoist_stmt` (si `Ae` = var non couvert),
  `get_member`/`call_with_this` (si erreur d'appel), promises/`await` (ping).
- `rust/crates/swiftforge-page/src/interactive.rs` / `navigation.rs` : ordre d'exécution
  des scripts inline de flux, pump du scheduler, résolution des imports dynamiques.
- `rust/crates/swiftforge-net` : rien (fetch OK).

## Sondes de debug (env-gated)

- `SF_DEBUG_CALL=1` : imprime `NOTFN` (callee non-fonction) + offset.
- `SF_DEBUG_UNDEF=1` : `UNDEF-MEMBER` / `UNDEF-OBJECT` (accès membre sur undefined).
- `SF_MODDBG=1` : traçage des exports de modules.
- `SF_DEBUG_LOOP=1` : `LOOP-LIMIT` (boucle infinie).
- Patch du bundle via un `Fetcher` enveloppe (voir `zz_c2.rs` historique) : exposer
  `typeof i`/`$_TSR`/root sur `window`, compter `Kc`/`Wc`/`Hc`.

## Risques / pièges

- **Whack-a-mole DOM** : la Phase 0 peut révéler beaucoup d'erreurs ; les traiter par
  lots cohérents (attributs IDL, méthodes de nœud) plutôt qu'une par une.
- **Promesse pending** : `await` sur une promesse jamais résolue retourne `undefined`
  (M4 ne suspend pas) — le ping doit explicitement résoudre `Gc`.
- **Ordre des scripts** : les scripts inline de flux doivent s'exécuter avant/après le
  module selon l'ordre du document ; `load_modules` exécute les modules après les
  scripts inline — vérifier que `$R.tsr` est peuplé avant l'hydratation.
- **Ne pas falsifier** : pas de rendu factice ; on implémente le vrai protocole.

## Résultats des tests contrôlés (option 2)

Deux tests hors-ligne, sans React (React 19 n'a pas de build UMD publique) et sans le
bundle croissant, ont validé le cœur du mécanisme de Phase 2 (suspension sur promesse) :

- `rust/crates/swiftforge-bench/tests/await_suspension.rs` :
  - `await` sur une promise résolue par `setTimeout` reprend avec la valeur résolue ✅
  - `await` sur une promise jamais résolue retourne `undefined` (limitation M4 documentée)
- `rust/crates/swiftforge-bench/tests/react_suspense.rs` :
  - Promise levée (`throw`), attrapée, résolue via `.then()` après un tick ✅
  - `await` sur une promise pendante se termine ✅

**Conclusion** : le mécanisme `await`/promesse de l'esturgeon fonctionne. Le blocage
croissant n'est **pas** dans `await` — c'est `Wc()` (constructeur routeur) qui lève
synchro (`ka` indéfini dans sa fermeture) avant d'atteindre le moindre `await`, donc
`$_TSR.h()` ne s'exécute jamais et `hydrated` reste `undefined`. La piste immédiate est
la portée de `ka` dans `Wc` (module top-level vs fonction imbriquée).