# Halite design tokens (step 6 proposal)

> Step 6. Proposed by halite-ux-web, agreed with changes by halite-ux-mobile, **approved by the owner**
> (2026-12-02, D21). This folder is the single source of truth (brief §5.10).

**Source of truth, precisely:** `tokens/` as a whole. People change values in `build/generate.py` (and
`build/palette.py` for colour); every platform reads the generated `*.tokens.json`, which is the
contract. Both are committed together, and `validate.py` must pass before any commit (D9, D21).

## What's here
| Path | What |
|---|---|
| `halite.resolver.json` | DTCG 2025.10 resolver. Inputs `theme` (light, dark, light-hc, dark-hc) and `app` (id, deploy, projects, desk, dash, vault); default light / deploy |
| `base/*.tokens.json` | space (D16), size (targets, controls, icons, layout, focus), radius (D17), shadow (the one exception, D17), type (D15), motion (D18) |
| `color/<theme>.tokens.json` | 43 colour roles per theme (D14), plus every app's accent under `color.app.<app>` |
| `app/<app>.tokens.json` | aliases `color.accent`, `color.accent.subtle`, `color.accent.focus` to that app's values |
| `build/generate.py` | writes every token file from `palette.py` (colour, D14) and the foundations. **Edit the generator, not the JSON** |
| `build/palette.py`, `build/accents.py` | the colour source and the accent distance and colour-vision checks (moved here from `web/proposals/colour/`; this copy is the one to edit) |
| `build/validate.py` | resolves all 24 theme × app combinations, checks the structure (no token that is also a group; `$root` for group values), names, types and value shapes, and resolves every alias; writes `sample-light-deploy.css` |

Result: 4 themes × 6 apps resolved, 130 tokens each, 0 errors.

## Conventions
- **Format:** W3C DTCG 2025.10 (first stable version, 28 October 2025) with the 2025.10 resolver
  module. Files end in `.tokens.json` and `.resolver.json`.
- **Names are roles:** `color.text.muted`, `space.stack.tight`, `radius.control`,
  `motion.transition.enter`. Never values (`blue-600`). A role that is also a group carries its value
  as `$root` (`color.action.primary.$root` and `color.action.primary.on`), as the spec requires.
- **Phones ignore web type sizes:** on phones each type role resolves to the platform style in
  `$extensions` (structured: `m3`, `android {family, weight}`, `ios {style, weight, design}`);
  `fontSize`, `lineHeight` and `fontFamily` are web values.
- **`sh.halite` is the `$extensions` namespace only** (D28, reverse-DNS of halite.sh). It isn't an app or
  package id; the Android package is `dev.ensui.halite.deploy`.
- **Colour roles carry their platform slots:** `$extensions."sh.halite".m3` lists the Material 3
  `ColorScheme` slots a role fills (`[]` = `HaliteColors` only), `ios` the asset-catalog name, and
  `m3FromOppositeTheme` fills `inversePrimary`. `validate.py` checks that every Material 3 slot is
  claimed exactly once per theme. Theme files say their `appearance` and `contrast`.
- **Dimensions are px in the tokens.** The web build turns type and space into rem (16 px = 1 rem)
  so text scales with the browser; dp and pt on phones are equal to px.
- **What DTCG has no type for** goes under `$extensions."sh.halite"`:
  - Material 3 shape slots on radii;
  - Material 3 type roles and iOS text styles on type roles;
  - `numeric: tabular`;
  - Compose motion-scheme slots, spring damping and stiffness, and SwiftUI springs on transitions;
  - platform limits (`platforms: ["web"]` on font families and the overlay shadow).
- **Not in tokens:** haptics (`foundations/motion.md`), icon glyphs (Phosphor, D19), safe areas and
  system margins.

## How tokens become platform values (generators are engineering work)
- **Web (Next.js, CSS custom properties):**
  - one stylesheet per app (each app is its own deployable, C.10), built with `app = <that app>`;
  - light values on `:root`;
  - dark under `@media (prefers-color-scheme: dark)` guarded by `:root:not([data-theme="light"])`,
    and again under `:root[data-theme="dark"]`;
  - high contrast under `@media (prefers-contrast: more)` with the same guards;
  - the theme choice is stored per device (C.12) and applied by the fixed `<head>` script;
  - names: `--halite-color-text-muted`, `--halite-space-stack-tight`, …;
  - typography roles become utility classes;
  - transitions become `--halite-motion-enter-duration` / `-easing`;
  - no inline styles (C.11, hash CSP).
  - `build/sample-light-deploy.css` shows the variable naming.
- **Android (Compose):**
  - a `ColorScheme` per theme with every Material 3 slot filled (`mobile/tokens-mapping.md`);
  - `HaliteColors` for success, warning, info, focus and accent;
  - `Shapes` from radius plus explicit overrides;
  - the type roles mapped to Material 3 `Typography`;
  - motion from `MaterialTheme.motionScheme`.
- **iOS (SwiftUI):**
  - asset-catalog colours with four appearances (light, dark, and each with Increase Contrast);
  - `Color.halite.*` accessors;
  - text styles per role;
  - springs from `$extensions`.
- **Tooling:** Style Dictionary v4+ reads DTCG, but its 2025.10 support is still work in progress
  in v5 (style-dictionary issue #1590), and resolver support wasn't confirmed; Terrazzo is listed as
  a DTCG adopter (not verified). Until a tool resolves 2025.10 resolvers, the engineering sessions
  can resolve with the logic in `build/validate.py` and feed the flat result to a generator.

## Pending
- Halite Vault's accent is the proposed slate-teal (W-S4-2, waiting for the owner); only
  `generate.py`'s `VAULT` line changes if the owner picks otherwise.
