"""Writes the Halite design tokens (W3C DTCG 2025.10, with a 2025.10 resolver) from the approved
foundations: colour from palette.py (D14), type (D15), space (D16), shape and elevation (D17),
motion (D18), icon sizes (D19). Run: python3 generate.py [outdir]  (default: ../tokens)."""
import json, os, sys, importlib.util

HERE = os.path.dirname(os.path.abspath(__file__))
OUT = os.path.abspath(sys.argv[1] if len(sys.argv) > 1 else os.path.join(HERE, ".."))
spec = importlib.util.spec_from_file_location("palette", os.path.join(HERE, "palette.py"))
P = importlib.util.module_from_spec(spec); spec.loader.exec_module(P)
NS = "sh.halite"                        # our $extensions namespace (reverse-DNS of halite.sh, suite D69)

def color(hx):
    return {"colorSpace": "srgb", "components": [round(int(hx[i:i+2], 16) / 255, 4) for i in (1, 3, 5)], "hex": hx}
def dim(px): return {"value": px, "unit": "px"}
def dur(ms): return {"value": ms, "unit": "ms"}
def write(rel, obj):
    path = os.path.join(OUT, rel); os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "w") as f: json.dump(obj, f, indent=2, ensure_ascii=False); f.write("\n")

def put(tree, path, token):
    """Place a token at a dotted path; a role that is also a group gets its value as $root."""
    node = tree
    parts = path.split(".")
    for p in parts[:-1]:
        nxt = node.setdefault(p, {})
        if "$value" in nxt:                      # a token that must become a group
            node[p] = {"$root": nxt}; nxt = node[p]
        node = nxt
    leaf = parts[-1]
    if leaf in node and "$value" not in node[leaf]:
        node[leaf]["$root"] = token
    else:
        node[leaf] = token

DESC = {
 "surface.page": "Behind everything.", "surface.raised": "Panels, list sections, rows.",
 "surface.container": "Grouped areas; Android navigation bar.", "surface.overlay": "Dialogs, sheets, menus (with border.subtle).",
 "surface.input": "Text-field fill.", "surface.sunken": "Code and output background (web).", "surface.inverse": "Snackbar, transient confirmation.",
 "text.default": "Body text and titles.", "text.muted": "Details, captions, the reason something is disabled (>= 4.5:1 on every surface).",
 "text.inverse": "Text on surface.inverse.", "border.subtle": "Dividers.", "border.strong": "Input and control outlines (>= 3:1).",
 "action.primary": "The one primary action per view; switches, progress, links. Shared by every app (D14).",
 "danger": "Destroys or cuts off: delete, revoke, disable, reset, abandon (D14 rule 2).",
 "overlay.scrim": "Behind modal dialogs and sheets, at 55 % opacity.",
}

# Material 3 ColorScheme slots per role (from mobile/tokens-mapping.md); [] = HaliteColors only
M3 = {
 "surface.page": ["background", "surface", "surfaceTint"], "surface.raised": ["surfaceContainerLowest", "surfaceContainerLow", "surfaceBright"],
 "surface.container": ["surfaceContainer"], "surface.overlay": ["surfaceContainerHigh"], "surface.input": ["surfaceContainerHighest", "surfaceVariant"],
 "surface.sunken": ["surfaceDim"], "surface.inverse": ["inverseSurface"], "text.inverse": ["inverseOnSurface"],
 "text.default": ["onSurface", "onBackground", "onSecondaryContainer", "onTertiaryContainer", "onSecondaryFixed", "onSecondaryFixedVariant", "onTertiaryFixed", "onTertiaryFixedVariant"],
 "text.muted": ["onSurfaceVariant"], "border.subtle": ["outlineVariant"], "border.strong": ["outline"],
 "action.primary": ["primary"], "action.primary.on": ["onPrimary"], "action.primary.subtle": ["primaryContainer", "primaryFixed", "primaryFixedDim"],
 "action.primary.subtle.on": ["onPrimaryContainer", "onPrimaryFixed", "onPrimaryFixedVariant"],
 "accent.on": ["onSecondary", "onTertiary"], "danger": ["error"], "danger.on": ["onError"], "danger.subtle": ["errorContainer"],
 "danger.subtle.on": ["onErrorContainer"], "overlay.scrim": ["scrim"],
}
M3_OPPOSITE = {"action.primary": ["inversePrimary"]}   # filled from the opposite theme (light <-> dark, light-hc <-> dark-hc)
M3_APP = {"accent": ["secondary", "tertiary"], "accent.subtle": ["secondaryContainer", "tertiaryContainer", "secondaryFixed", "secondaryFixedDim", "tertiaryFixed", "tertiaryFixedDim"]}
def ios_name(role): 
    parts = role.replace("-", ".").split("."); return parts[0] + "".join(x[:1].upper() + x[1:] for x in parts[1:])
def platform_ext(role, m3):
    ext = {"m3": m3, "ios": ios_name(role)}
    if role in M3_OPPOSITE: ext["m3FromOppositeTheme"] = M3_OPPOSITE[role]
    return {NS: ext}

# ---------------------------------------------------------------- colour: one file per theme ----
THEMES = {"light": "light", "dark": "dark", "light-hc": "light_hc", "dark-hc": "dark_hc"}
APPS = ["id", "deploy", "projects", "desk", "dash", "vault", "fleet"]
VAULT = {"light": (0.42, 0.06), "dark": (0.62, 0.10), "light_hc": (0.36, 0.06), "dark_hc": (0.72, 0.10)}  # slate-teal h210 (owner W-S4-2 a, D34)
for theme, mode in THEMES.items():
    p = P.build(mode)
    m = P.MODES[mode]; f = 1 if mode.startswith("light") else -0.75
    p["accent.vault"] = P.hexof(*VAULT[mode], 210)
    p["accent.vault.subtle"] = P.hexof(m["accent_subtle_L"], m["accent_subtle_C"], 210)
    # Halite Fleet shares Halite Deploy's accent (D33, owner W-FL-1 a): a recorded exception to D1.
    p["accent.fleet"] = p["accent.deploy"]; p["accent.fleet.subtle"] = p["accent.deploy.subtle"]
    tree = {"$type": "color"}
    for role, hx in p.items():
        if role == "focus": continue
        tok = {"$value": color(hx)}
        if role in DESC: tok["$description"] = DESC[role]
        if not role.startswith("accent.") or role == "accent.on":
            tok["$extensions"] = platform_ext(role, M3.get(role, []))
        if role.startswith("accent.") and role != "accent.on":
            app = role.split(".")[1]
            path = "app." + app + (".subtle" if role.endswith(".subtle") else ".accent")
            put(tree, path, tok)
        else:
            put(tree, role, tok)
    tree["$extensions"] = {NS: {"appearance": "light" if theme.startswith("light") else "dark", "contrast": "high" if theme.endswith("hc") else "standard"}}
    write(f"color/{theme}.tokens.json", {"$description": f"Halite colour roles, {theme} theme (D14). Generated by build/generate.py from palette.py; do not edit by hand.", "color": tree})

# per-app accent: the shared roles alias the app's own values; selected by the resolver's app modifier
for app in APPS:
    write(f"app/{app}.tokens.json", {"$description": f"Accent roles for {app} (D1, D14): the mark, where you are, focus, playful moments.",
        "color": {"$type": "color", "accent": {
            "$root": {"$value": f"{{color.app.{app}.accent}}", "$description": "The app's accent (D1): its mark, current place in navigation, playful moments.", "$extensions": platform_ext("accent", M3_APP["accent"])},
            "subtle": {"$value": f"{{color.app.{app}.subtle}}", "$description": "Selected-state tint; never alone (D14 rule 3).", "$extensions": platform_ext("accent.subtle", M3_APP["accent.subtle"])},
            "focus": {"$value": f"{{color.app.{app}.accent}}", "$description": "Focus ring: 2 px with a 2 px gap (D14 rule 4)."}}}})

# ---------------------------------------------------------------- base: space, size, radius ------
space = {"$type": "dimension", "$description": "4 px base (D16).", "scale": {}}
for name, px in [("0", 0), ("0-5", 2), ("1", 4), ("2", 8), ("3", 12), ("4", 16), ("5", 20), ("6", 24), ("8", 32), ("10", 40), ("12", 48), ("16", 64), ("20", 80)]:
    space["scale"][name] = {"$value": dim(px)}
space.update({
 "inline": {"$value": "{space.scale.2}", "$description": "Between an icon and its label; between chips."},
 "stack": {"$root": {"$value": "{space.scale.3}", "$description": "Between fields in a form."}, "tight": {"$value": "{space.scale.1}", "$description": "Title and detail lines in a row."}},
 "section": {"$value": "{space.scale.8}", "$description": "Between page sections."},
 "inset": {"control": {"block": {"$value": "{space.scale.2}"}, "inline": {"$value": "{space.scale.3}"}},
           "panel": {"compact": {"$value": "{space.scale.4}"}, "roomy": {"$value": "{space.scale.6}"}}},
 "gutter": {"compact": {"$value": "{space.scale.4}"}, "medium": {"$value": "{space.scale.6}"}, "expanded": {"$value": "{space.scale.8}"},
            "$description": "Page edge and grid gutter on web and Android; iOS uses the system layout margins."},
})
size = {"$type": "dimension",
 "control": {"compact": {"$value": dim(32), "$description": "Web controls in tables and toolbars (a minimum)."}, "default": {"$value": dim(40), "$description": "Web controls in forms and dialogs (a minimum)."}},
 "target": {"web": {"$value": dim(24), "$description": "WCAG 2.2 2.5.8."}, "android": {"$value": dim(48)}, "ios": {"$value": dim(44)}},
 "row": {"android-one-line": {"$value": dim(56)}, "android-two-line": {"$value": dim(72)}, "ios": {"$value": dim(44)}, "$description": "Minimum heights, never fixed."},
 "icon": {"inline": {"$value": dim(16), "$extensions": {NS: {"scalesWithText": True}}}, "default": {"$value": dim(20)}, "nav": {"$value": dim(24)}, "empty": {"$value": dim(32)}, "$description": "Phosphor icons (D19); inline icons scale with text."},
 "focus": {"width": {"$value": dim(2)}, "offset": {"$value": dim(2)}},
 "layout": {"nav": {"$value": dim(208)}, "bar": {"$value": dim(52)}, "content-max": {"$value": dim(1200)},
            "breakpoint": {"medium": {"$value": dim(600)}, "expanded": {"$value": dim(840)}, "large": {"$value": dim(1200)}, "$description": "Material 3 window classes, on web too (D16)."}},
}
radius = {"$type": "dimension", "$description": "Radii with meaning (D17); M3 Shapes in $extensions.",
 **{k: {"$value": dim(v), "$extensions": {NS: {"m3Shape": s}}} for k, v, s in [("none", 0, "none"), ("inner", 4, "extraSmall"), ("control", 8, "small"), ("container", 12, "medium"), ("dialog", 16, "large"), ("sheet", 28, "extraLarge"), ("full", 9999, "full")]}}
radius["control"]["$description"] = "Inputs, chips, menus; web buttons. Phone buttons keep the platform pill/capsule."
write("base/space.tokens.json", {"$description": "Space (D16).", "space": space})
write("base/size.tokens.json", {"$description": "Sizes, targets, icons, layout (D16, D19).", "size": size})
write("base/radius.tokens.json", {"$description": "Shape (D17).", "radius": radius})

# ---------------------------------------------------------------- elevation -----------------------
write("base/shadow.tokens.json", {"$description": "Elevation is surface steps and borders (D14, D17); one exception.",
 "shadow": {"$type": "shadow", "overlay": {"$value": {"color": {"colorSpace": "srgb", "components": [0.0784, 0.1255, 0.1373], "alpha": 0.12, "hex": "#142023"},
   "offsetX": dim(0), "offsetY": dim(8), "blur": dim(24), "spread": dim(0)},
   "$description": "Web, light theme only: menus, popovers, dialogs, the command palette, toasts. Owner exception to 'no shadows' (D17).",
   "$extensions": {NS: {"platforms": ["web"], "themes": ["light", "light-hc"]}}}}})

# ---------------------------------------------------------------- type ---------------------------
font = {"$type": "fontFamily", "sans": {"$value": ["Atkinson Hyperlegible Next", "system-ui", "sans-serif"]},
        "mono": {"$value": ["Atkinson Hyperlegible Mono", "ui-monospace", "monospace"]},
        "$extensions": {NS: {"platforms": ["web"], "note": "Phones use the system fonts (D15)."}}}
# (role, web size, web line, web weight, family, M3 role, android {family, weight}, ios {style, weight?, design?, note?})
ROLES = [("title.display", 32, 40, 700, "sans", "headlineMedium", ("default", 400), {"style": "largeTitle"}),
         ("title.page", 28, 36, 700, "sans", "headlineSmall", ("default", 400), {"style": "title2"}),
         ("title.section", 18, 26, 650, "sans", "titleLarge", ("default", 400), {"style": "title3"}),
         ("title.group", 14, 20, 650, "sans", "titleSmall", ("default", 500), {"style": "subheadline", "weight": "semibold"}),
         ("title.row", 16, 24, 600, "sans", "titleMedium", ("default", 500), {"style": "body", "weight": "semibold"}),
         ("body", 16, 24, 400, "sans", "bodyLarge", ("default", 400), {"style": "body"}),
         ("detail", 14, 20, 400, "sans", "bodyMedium", ("default", 400), {"style": "subheadline"}),
         ("label", 14, 20, 650, "sans", "labelLarge", ("default", 500), {"style": "body", "note": "system button style"}),
         ("caption", 12, 16, 400, "sans", "bodySmall", ("default", 400), {"style": "footnote"}),
         ("mono", 14, 20, 400, "mono", "bodyMedium", ("monospace", 400), {"style": "subheadline", "design": "monospaced"}),
         ("code.display", 32, 40, 600, "sans", "displaySmall", ("default", 600), {"style": "largeTitle", "weight": "semibold", "note": "monospacedDigit"}),
         ("code.row", 20, 28, 600, "sans", "titleLarge", ("default", 600), {"style": "title3", "weight": "semibold", "note": "monospacedDigit"})]
typo = {"$type": "typography"}
for role, size_, lh, w, fam, m3, (afam, aw), ios in ROLES:
    ios = {"design": "default", **ios} if "design" not in ios else ios
    ext = {"m3": m3, "android": {"family": afam, "weight": aw}, "ios": ios}
    if role in ("mono", "code.display", "code.row"): ext["numeric"] = "tabular"
    put(typo, role, {"$value": {"fontFamily": f"{{font.{fam}}}", "fontSize": dim(size_), "fontWeight": w, "lineHeight": round(lh / size_, 4), "letterSpacing": dim(0)},
                     "$description": f"{size_}/{lh} on the web; phones map to the system text style.", "$extensions": {NS: ext}})
write("base/type.tokens.json", {"$description": "Type (D15). On phones each type role resolves to the platform style in $extensions; fontSize, lineHeight and fontFamily are web values (px, built as rem).", "font": font, "type": typo})

# ---------------------------------------------------------------- motion -------------------------
EASE = {"standard": [0.2, 0, 0, 1], "decelerate": [0, 0, 0, 1], "accelerate": [0.3, 0, 1, 1], "emphasized": [0.2, 0, 0, 1.15]}
MOT = [("feedback", 100, "standard", "fastEffectsSpec", (1.0, 3800), ".snappy(duration: 0.15)"),
       ("state", 200, "standard", "defaultEffectsSpec", (1.0, 1600), ".smooth(duration: 0.25)"),
       ("enter", 200, "decelerate", "fastSpatialSpec", (0.9, 1400), ".smooth(duration: 0.25)"),
       ("exit", 150, "accelerate", "fastEffectsSpec", (1.0, 3800), ".smooth(duration: 0.18)"),
       ("layout", 250, "standard", "defaultSpatialSpec", (0.9, 700), ".smooth(duration: 0.3)"),
       ("celebrate", 450, "emphasized", "MotionScheme.expressive().defaultSpatialSpec", (0.8, 380), ".spring(duration: 0.45, bounce: 0.2)")]
motion = {"easing": {"$type": "cubicBezier", **{k: {"$value": v} for k, v in EASE.items()}},
          "duration": {"$type": "duration", "reduced": {"$value": dur(100), "$description": "Cross-fade under reduced motion, or nothing."}}}
for role, ms, ease, m3, spring, swift in MOT:
    motion["duration"][role] = {"$value": dur(ms)}
    motion.setdefault("transition", {"$type": "transition"})[role] = {"$value": {"duration": f"{{motion.duration.{role}}}", "delay": dur(0), "timingFunction": f"{{motion.easing.{ease}}}"},
        "$extensions": {NS: {"compose": m3 + "()", "spring": {"dampingRatio": spring[0], "stiffness": spring[1]}, "swiftui": swift}}}
# the "what changed" highlight is a timed fade, not a spring (pattern 14; agreed with the mobile design, 2026-12-03)
motion["duration"]["highlight"] = {"$value": dur(2000)}
motion["transition"]["highlight"] = {"$value": {"duration": "{motion.duration.highlight}", "delay": dur(0), "timingFunction": "{motion.easing.decelerate}"},
    "$description": "The highlight on a row or cell that changed fades over 2 s. Reduced motion: it stays 2 s, then goes with a 100 ms colour change.",
    "$extensions": {NS: {"compose": "tween(2000, easing = CubicBezierEasing(0f, 0f, 0f, 1f))", "swiftui": ".timingCurve(0, 0, 0, 1, duration: 2)"}}}
write("base/motion.tokens.json", {"$description": "Motion (D18): only to show what changed; each role carries web timing and phone springs.", "motion": motion})

# ---------------------------------------------------------------- resolver ------------------------
resolver = {"$schema": "https://www.designtokens.org/schemas/2025.10/resolver.json", "name": "Halite", "version": "2025.10",
 "description": "Halite design tokens. Inputs: theme (light, dark, light-hc, dark-hc) and app (id, deploy, projects, desk, dash, vault, fleet).",
 "sets": {"base": {"sources": [{"$ref": f"base/{n}.tokens.json"} for n in ("space", "size", "radius", "shadow", "type", "motion")]}},
 "modifiers": {
   "theme": {"description": "Colour theme and contrast (D3, D14).", "contexts": {t: [{"$ref": f"color/{t}.tokens.json"}] for t in THEMES}, "default": "light"},
   "app": {"description": "Which app's accent fills color.accent (D1).", "contexts": {a: [{"$ref": f"app/{a}.tokens.json"}] for a in APPS}, "default": "deploy"}},
 "resolutionOrder": [{"$ref": "#/sets/base"}, {"$ref": "#/modifiers/theme"}, {"$ref": "#/modifiers/app"}]}
write("halite.resolver.json", resolver)
print("written to", OUT)
