# Product naming

Temporary working name: **Local Remote Desktop**, identifier `lrd` (CLI) /
`lrdd` (agent), package `lrd-*`, config directory `lrd`. The name is easy to
change: it appears in `Cargo.toml`, the i18n table (`app_name`), the binaries
and documentation.

## Five candidate names

| Name | Rationale | Package / binary idea |
|---|---|---|
| **LinkDeck** | "Deck" = desktop, "link" = direct LAN link. Short, memorable, professional. | `linkdeck`, `linkdeckd` |
| **LanDesk Lite** | Descriptive but likely conflicts with the existing "LANDesk" product family — avoid. | — |
| **NearDesk** | Suggests proximity (same LAN) without implying cloud. Short and brandable. | `neardesk`, `neardeskd` |
| **DirectDesk** | Emphasises direct peer-to-peer connection, no relay. | `directdesk` |
| **MeshScreen** | Suggests local network mesh of screens. Slightly technical. | `meshscreen` |
| **Local Remote Desktop (chosen for now)** | Plain, self-explanatory, low trademark risk; longer and generic, so intended as a placeholder. | `lrd`, `lrdd` |

## Chosen for 0.1.0

`Local Remote Desktop` / `lrd` — neutral, descriptive, no known conflict, and
the rename cost is small because identifiers are centralised in `Cargo.toml`,
`i18n.rs` and the paths in `lrd-core::config::Paths`.

## Rename checklist

1. `Cargo.toml` workspace member package names and binary names (`[[bin]]`).
2. `crates/lrd-core/src/i18n.rs` key `app_name`.
3. `Paths::resolve()` directory names and `LRD_CONFIG_DIR` env var.
4. Documentation references and packaging scripts.
5. Windows application identifier / Linux desktop entry names when installers
   are added.


## 0.2.0 note

Product name remains **Local Remote Desktop**, identifier `lrd`/`lrdd` and
graphical binary `lrd-desktop` (package `lrd-gui`). The rename checklist above
still applies if the product is renamed later.
