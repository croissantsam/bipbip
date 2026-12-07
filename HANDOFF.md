# Handoff — SwiftForge parallel tracks

## Agent A — 2026-12-07

Branche `agent/rendu` (worktree `../swiftforge-rendu`, `CARGO_TARGET_DIR=/tmp/sf-target-rendu`).

### Changements d'interface à connaître

- `LayoutBox` gagne quatre champs publics : `z_index: Option<i32>`,
  `stacking_context: bool`, `fixed: bool`, `text_overflow: u8`. Tout code qui
  construit un `LayoutBox` littéralement doit les renseigner (`None`, `false`,
  `false`, `0` pour une boîte neutre).
- `LineBox` gagne `ellipsis: bool`, `ellipsis_x: f32`, `ellipsis_width: f32`.
- `swiftforge-layout` expose `layout_document_in_viewport(doc, styles, w, h)` ;
  `layout_document` reste compatible et délègue avec `h = w`. La page interactive
  et `pipeline::load_html` utilisent la variante avec la hauteur réelle, ce qui
  permet à `bottom` de `position: fixed` de se résoudre.
- `DisplayList` expose `has_fixed_paint()` et garde les ops fixes hors de
  `translate_y` et de `content_bottom`. `page::redraw` ne réutilise plus la
  copie de pixels quand une op fixe existe (repaint complet).
- `hit_test` (privé à `swiftforge-page`) prend maintenant `scroll_y` et un
  drapeau `in_fixed` ; une boîte fixe gagne le hit à profondeur égale sur le
  flux défilé.

### Ce dont j'ai besoin de B

Rien pour l'instant. Le collecteur/JS n'est pas touché.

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

### Agent A — 2026-12-07 (correctif)

`layout_document(doc, styles, width)` ne délègue plus avec `h = width` : sans
hauteur de viewport connue, un `position: fixed` ancré par `bottom` se résout
contre la hauteur du document mis en page (`root_box.rect.height`), jamais
contre la largeur. Test : `the_plain_layout_api_anchors_fixed_bottom_to_the_document_height`
(`swiftforge-layout/tests/position.rs`). Pour une hauteur réelle, utiliser
`layout_document_in_viewport` (c'est ce que font `InteractivePage` et
`pipeline::load_html`).
