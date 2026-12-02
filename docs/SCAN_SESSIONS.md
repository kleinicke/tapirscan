# Scan sessions (preview)

Scan sessions turn decoded results into an intentional single scan or a list.
They own no scanner, camera, storage or UI. This is an additive preview API;
minor releases may refine it. Sessions add no decoder behavior and no native
ABI functions; they are written in each binding's own language.

## Shared behavior

- Single mode (the default) finishes after the first accepted identity. List mode finishes explicitly.
- Identity is the exact format and decoded text, including empty text, whitespace and Unicode encoding differences. No trimming, case folding or Unicode normalization is applied. Different formats remain separate.
- A repeated identity is ignored for the entire session. Explicit repeat acceptance adds one unit. Never enable repeat for every camera frame: quantities count accepted units, not distinct physical objects.
- Entries retain first-acceptance order. Undo reverses the last successful acceptance, reducing its quantity or removing it. Ignored duplicates do not add undo steps.
- Finish locks acceptance and undo, including for an empty list. Reset empties the session, clears history and retains the selected mode.
- Entries and finished results are immutable snapshots unaffected by later edits or reset.
- Keep each session on one thread, actor or isolate. History grows with accepted units; reset or finish bounded application tasks instead of keeping an unlimited session alive.
- Quantities have the JavaScript safe-integer ceiling (9,007,199,254,740,991). Overflow is an error (a precondition failure in Swift).

The application decides which decoded results to accept. When several barcodes
are visible, ask the user to select one or explicitly choose list behavior.
Temporal confirmation, camera stopping, focus, permissions, feedback, persistence
and JSON serialization remain the application's responsibility.

## Language coverage

Every binding except C accepts a decoded barcode as `accept(barcode)`.

| Binding                 | Session creation                                                                  | Accept a format and text                   | Add a unit of a duplicate                 |
| ----------------------- | --------------------------------------------------------------------------------- | ------------------------------------------ | ----------------------------------------- |
| JavaScript / TypeScript | `new ScanSession({mode: "list"})` from `tapirscan/session`                        | `session.accept({format, text})`           | `session.accept(barcode, {repeat: true})` |
| Python                  | `ScanSession(mode="list")` from `tapirscan`                                       | `session.accept(format, text)`             | `session.accept(barcode, repeat=True)`    |
| Java                    | `new ScanSession(ScanSession.Mode.LIST)` from `org.tapirscan`                     | `session.accept(format, text)`             | `session.accept(barcode, true)`           |
| Android Java / Kotlin   | Same Java API, package `org.tapirscan.android`                                    | `session.accept(format, text)`             | `session.accept(barcode, true)`           |
| Swift                   | `ScanSession(mode: .list)` from `Tapirscan`                                       | `session.accept(format: format, text: t)`  | `session.accept(barcode, repeat: true)`   |
| Dart / Flutter          | `ScanSession(mode: ScanSessionMode.list)` from `package:tapirscan/tapirscan.dart` | `session.acceptText(format, text)`         | `session.accept(barcode, repeat: true)`   |
| C++                     | `tapirscan::ScanSession session(tapirscan::ScanSessionMode::List)`                | `session.accept(format, text)`             | `session.accept(barcode, true)`           |
| Rust                    | `ScanSession::new(ScanSessionMode::List)` from `tapirscan`                        | `session.accept_text(format, text, false)` | `session.accept(barcode, true)`           |

The format-and-text forms take the same repeat option. All sessions offer
`entries`, `finished`, `undo`, `finish` and `reset` (methods in Java, C++ and
Rust), and an undo availability property: `canUndo` in JavaScript, Swift and
Dart, `canUndo()` in Java and Android, `can_undo` in Python and `can_undo()` in
C++ and Rust. C stays a decoding API without a session.

## Camera controls are separate

The JavaScript camera controller's focus, zoom, torch, confirmation and recovery
features work in supported browsers subject to their camera capabilities. These
are not native camera wrappers. Native apps continue to own their capture layer;
this session helper can consume results from that layer without controlling it.

The browser workflow example includes its own photo fallback, selection UI and
JSON export. Those UI features are not automatically provided by native sessions.
