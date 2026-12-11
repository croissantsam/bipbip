# 0060 — The shell's chrome is SwiftUI; the page is still an `NSView`

Status: accepted (2026-12-11). Built.

## Context

The macOS shell was AppKit throughout: an `NSStackView` tab strip in an
`NSScrollView`, an autolayout toolbar, an `NSTextField` address bar, a
`LoadOverlayView`, a `FindBar` with its own highlight view, and two
`NSViewController` sheets. Every one of them existed only to place a label, a
button and a box.

That is layout work, and AppKit asks the shell to do it by hand: constraints,
`fittingSize`, `scrollToVisible`, `reloadData(forRowIndexes:)`. The page itself
is not layout work — it is a surface that draws the engine's pixels and takes
the pointer and the keyboard — so the two concerns were mixed in one framework.

## Decision

**The chrome is SwiftUI. The page surface stays an AppKit view.**

1. **One model, one publisher.** `ChromeModel` (`macos/Shell/ChromeModel.swift`)
   holds everything the chrome draws: the tab rows, the address draft and
   whether it is being edited, the status line, the overlay mode, the find bar's
   query and highlight, the sheet and its rows. `BrowserViewController` owns the
   engine and writes into the model; the SwiftUI views read it and call the
   controller back for every command. No engine call happens in a view, so a
   view update never waits on the engine (ADR 0059).
2. **The surface is hosted, not reimplemented.** `PageSurfaceView` draws the
   frame and takes the gestures, the wheel, the keys and the accessibility
   children. It is returned by `PageSurfaceRepresentable` (`NSViewRepresentable`),
   so the SwiftUI page area hosts the very same instance the controller draws
   into. SwiftUI cannot draw the engine's pixels, and pretending to would mean a
   second presentation path.
3. **AppKit keeps what is AppKit's.** The main menu stays an `NSMenu`: a menu
   with key equivalents (⌘T, ⌘W, ⌘Q) is the application's, not a view's. The
   permission prompt stays an `NSAlert`, because it is a modal decision the user
   makes before the page continues.
4. **The browser rules stay in the controller.** ⌘L, the queued commands during a
   load (ADR 0041), the tab identity a × names, the find scroll target and the
   history filter are unchanged: the SwiftUI views call the same methods the
   AppKit controls called.

## Consequences

- A tab is named by identity (`ShellTab.id`), not by position: the strip is
  rebuilt by SwiftUI from the model, so an index would point at a neighbour by
  the time it was used.
- The find highlight is drawn by SwiftUI over the page area, so the box is
  flipped into the view's own coordinates (y from the top) in
  `presentFind`, not in the drawing view.
- Loading is a transparent overlay that takes no pointer input; a failure is
  opaque and takes it, so the page behind it cannot be clicked.
- **The middle click on a tab still closes that tab.** SwiftUI has no gesture
  for mouse button 2, so each row carries a thin AppKit view
  (`TabMiddleClickView`) that claims only that button: `hitTest` returns nothing
  for any other event, so a left click still selects the tab and a right click
  still reaches the menu system. The page's own middle click (open a link in a
  new tab) is unchanged, because the page is still an `NSView` with its own
  `NSClickGestureRecognizer`.
- **One behaviour changed:** the strip's horizontal overflow is the framework's.
  `TabStripView` is a `ScrollView(.horizontal)` and scrolls the active tab into
  view with `ScrollViewReader`; no shell test pins that scrolling now, so it is
  not claimed as tested.

## Gates

- `macos/SwiftForgeAppTests/TabsTests.swift::testTheStripShowsARowForEveryTabInStripOrder`
  and `::testTheStripShowsOneButtonPerTab` read the strip's model: one row per
  tab, in strip order, and the row that names the active tab.
- `::testEachTabHasItsOwnCloseButton` and `::testACloseButtonDuringALoadClosesThatTabWhenTheLoadEnds`
  press the × through `requestCloseTab(id:)`: the tab it names closes, not the
  one on screen, and a press during a load still waits.
- `::testALoadThatEndsWhileTypingLeavesTheAddressBarAlone`,
  `::testLeavingTheAddressBarWithoutSubmittingRestoresTheShownURL`,
  `::testASubmittedAddressKeepsTheBarUntilItsLoadStarts`,
  `::testReturnInTheAddressBarOpensWhatWasTyped`,
  `::testAQueuedAddressDoesNotOverwriteTyping` and
  `::testANewTabDoesNotOverwriteTyping` drive the address draft through the same
  seams the SwiftUI field uses (`addressEditingChanged`, `submitAddress`).
- `macos/SwiftForgeAppTests/LoadOverlayTests.swift` pins the overlay model: what
  each mode shows, whether it offers a retry, and that a retry reaches the
  controller's callback.
- `macos/SwiftForgeAppTests/TabMiddleClickTests.swift::testOnlyTheMiddleButtonIsClaimed`
  pins the row's claim rule: button 2 of a mouse-down, mouse-up or drag is the
  row's, and a left click, a right click and a move are not.
- `::testAMiddleClickClosesTheTabItLandsOn` sends the middle click the row
  receives and checks that the background tab it names closes while the tab on
  screen stays; `::testAClickWithNoTabChangesNothing` covers a row with no tab.
- `Extra::testMiddleClickOnAPageWithoutALinkDoesNothing` still finds the page's
  own middle-click recognizer: the surface is the same `NSView`.

## Limits

- **A view detail is no longer tested by our own tests.** A SwiftUI button's
  label, its identifier or its disabled state is the framework's rendering; the
  tests assert the model and the controller command behind it.
- **The chrome is not screenshot-tested.** Layout of the SwiftUI chrome is not
  pinned by a test; it is checked by running the app.

## Files

| File | Change |
| --- | --- |
| `macos/Shell/ChromeModel.swift` | new: `ChromeTab`, `ChromeOverlay`, `ChromeSheet`, `ChromeModel` |
| `macos/Shell/ChromeView.swift` | new: the SwiftUI chrome, the hosted page surface, the sheets |
| `macos/Shell/BrowserViewController+Chrome.swift` | the chrome's install, commands and state publication |
| `macos/Shell/BrowserViewController.swift` | the AppKit widgets and the strip builder are gone; `syncTabs` publishes the tabs |
| `macos/Shell/ShellTab.swift` | a tab carries its own `id` |
| `macos/Shell/LoadOverlayView.swift`, `FindBar.swift`, `HistorySheet.swift`, `DownloadsSheet.swift` | removed: their state and drawing live in the chrome |
| `macos/SwiftForgeAppTests/{TabsTests,LoadOverlayTests,LoadErrorTests}.swift` | the same claims, read through the model |
| `macos/SwiftForgeAppTests/TabMiddleClickTests.swift` | new: the middle click on a tab row |
