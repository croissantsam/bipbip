# Recommandations — SwiftForge

Document de suivi basé sur l'état des lieux par rapport à `instruction (3).md`.
Date : 2026-11-30 (mis à jour 2026-12-02).

> **Avancement récent (2026-12-02)** : l'app Croissant (React 19 + TanStack Start)
> rend maintenant du contenu réel dans le moteur (accueil `/en` : `display_items=131,
> text_runs=88` ; contact/explore/stack : `display_items=25, text_runs=18`). Bugs
> moteur corrigés : `Proxy`/`Reflect`, constructeurs natifs (`new Date()`), 3e argument
> des callbacks de tableau, `hasOwnProperty.call`, `toString`/`valueOf` String/Boolean,
> scope `let` dans `for`, globals Fetch, résolution d'`import()` dynamique. Reste : la
> redirection client `/` → `/en` (matches périmés). Voir `STREAMING_HYDRATION_STATUS.md`.

## Priorité 0 — Stabilisation immédiate

1. **Corriger le test en échec**
   - Fichier : `rust/crates/swiftforge-webapi/tests/primitives.rs`
   - Test : `iframe_content_document_and_window`
   - Action : soit implémenter `contentDocument`/`contentWindow` pour les iframes, soit ajuster l'attente si le comportement prévu n'est pas encore supporté.
   - Objectif : `cargo test -p swiftforge-webapi` entièrement vert.

2. **Finaliser la tâche `Function` constructor**
   - Fichiers concernés : `rust/crates/swiftforge-js/src/runtime.rs`, `rust/crates/swiftforge-js/src/value.rs`
   - Action : ajouter les tests unitaires demandés (`Function("return 42")() === 42`, `Function("a","b","return a+b")(1,2) === 3`), puis appendre `RUNTIME_NOTES.md`.
   - Vérification : `cargo test -p swiftforge-js` et `SF_SPEEDO_ONLY=NewsSite-Next cargo test -p swiftforge-bench --test speedometer_full -- --nocapture`.

3. **Nettoyer l'arbre de travail**
   - Ignorer/supprimer `macos/DerivedData/` et `session.log` du suivi git si nécessaire.
   - Vérifier `.gitignore`.

## Priorité 1 — Intégration du travail parallèle

4. **Reviewer et fusionner `wt-dom`**
   - Branches : `wt-dom` (2 commits ahead de `main`)
   - Contenu : correctifs DOM/event-loop, modifications parser/runtime/tests, `DOM_NOTES.md`
   - Action : review diff, résoudre conflits, lancer `cargo test --workspace`, puis merger.
   - Risque : modifications importantes dans `runtime.rs` et `parser.rs` ; vérifier qu'aucune régression n'est introduite.

## Priorité 2 — Mise à jour documentaire

5. **Synchroniser la documentation avec l'état réel**
   - `docs/architecture/overview.md` est encore marqué M0.
   - Mettre à jour les matrices de compatibilité (`docs/standards/*`, `docs/standards/compat.md`).
   - Ajouter/mettre à jour les ADR si de nouvelles décisions structurantes sont prises.

6. **Documenter les dépendances et leur rôle**
   - Conformément à l'instruction section 3 : rôle, licence, type (standards/platform/projet).
   - Cible : `docs/` ou `README.md`.

## Priorité 3 — Fonctionnalités à fort impact compatibilité

7. **Web APIs manquantes**
   - `requestAnimationFrame` / annulation
   - `fetch` côté JS + objets `Response`
   - `URL` / `URLSearchParams`
   - Formulaires et événements d'input complets

8. **Frames et DOM avancé**
   - Iframes réels (`contentDocument`, `contentWindow`)
   - Shadow DOM (`attachShadow`)
   - Custom Elements (`customElements`)
   - `querySelector` / `querySelectorAll` complets (descendant, enfant, frère, attributs)

9. **JavaScript runtime**
   - ~~Proxy / Reflect~~ ✅ (ajoutés — `Proxy` passthrough, `Reflect` minimal ; cf. `RUNTIME_NOTES.md`)
   - WeakMap / WeakSet / Symbol
   - Typed arrays / ArrayBuffer
   - Async suspension réelle (await pending)
   - ~~ES modules : résolution de specifiers relatifs robuste~~ ✅ (`last_module`/`resolve_origin`)

10. **CSS**
    - Combinators enfant/frère et sélecteurs d'attributs
    - Flex wrap / grow / shrink / alignment
    - Grid
    - Transforms, animations, transitions
    - Pseudo-classes dynamiques (`:hover`, etc.)

11. **Texte**
    - Intégration CoreText côté moteur (shaping)
    - Fallback police, emoji, bidi, kerning

## Priorité 4 — Shell macOS et UX

12. **UI navigateur**
    - Onglets réels
    - Bookmarks UI (au-delà du compteur moteur)
    - Préférences
    - Downloads UI
    - Inspector / diagnostics toggle
    - Menus et raccourcis clavier

13. **Input**
    - Clavier, focus, saisie texte, sélection, caret
    - Scroll / wheel réel

## Priorité 5 — Performance et rendu

14. **Backend Metal**
    - Implémenter le backend GPU selon l'interface display-list existante.
    - Garder le rasterizer logiciel comme référence/test.

15. **Optimisations mesurées**
    - Cache layout/paint avec invalidation correcte
    - Parallélisme ciblé (chargement ressources, décodage images, rasterisation)
    - Évaluer GC tracing/générationnel et optimisation tiers uniquement après profiling

16. **Damage tracking réel**
    - Éviter de repeindre le contenu inchangé.

## Priorité 6 — Qualité, sécurité et observabilité

17. **Fuzzing**
    - Câbler `cargo-fuzz` pour HTML, CSS, JS, URL.
    - Exécuter en environnement non privilégié avec limites mémoire.

18. **Sécurité**
    - Threat model déjà présent ; ajouter CSP, modèle d'origine, isolation stratégie.
    - Planifier multi-process/site isolation avant usage général.

19. **Diagnostics**
    - Export de trace
    - Snapshot DOM/layout/display list
    - Rapports benchmark reproductibles et documentés

20. **Accessibilité**
    - Arbre a11y, focus, ARIA, mapping VoiceOver/NSAccessibility (via FFI).

## Vérifications à maintenir

- `cargo test --workspace` vert (hors `speedometer_full` si environnement `/tmp/speedo` absent).
- `SF_SPEEDO_ONLY=<suite> cargo test -p swiftforge-bench --test speedometer_full -- --nocapture` pour le suivi compatibilité.
- `./scripts/build-engine.sh && ./scripts/build-app.sh` pour le shell macOS.
- Aucune régression de tests après chaque optimisation.

## Règle de gouvernance

- Ne pas revendiquer de fonctionnalité sans test.
- Ne pas fabriquer de score Speedometer.
- Documenter tout gap dans `docs/standards/` et `docs/security/`.
- Garder le moteur et l'UI découplés via la C ABI.