"""Halite colour proposal (step 3): roles in OKLCH for four modes, converted to sRGB hex and
checked against WCAG 2.x contrast. Run: python3 palette.py  (writes palette.json, prints checks)."""
import json, math, os, sys

# ---- OKLCH -> sRGB ------------------------------------------------------------------------------
def oklch_to_srgb(L, C, h):
    a, b = C * math.cos(math.radians(h)), C * math.sin(math.radians(h))
    l_ = L + 0.3963377774 * a + 0.2158037573 * b
    m_ = L - 0.1055613458 * a - 0.0638541728 * b
    s_ = L - 0.0894841775 * a - 1.2914855480 * b
    l, m, s = l_ ** 3, m_ ** 3, s_ ** 3
    r = 4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s
    g = -1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s
    bl = -0.0041960863 * l - 0.7034186147 * m + 1.7076147010 * s
    def enc(x):
        x = max(0.0, min(1.0, x))
        return 12.92 * x if x <= 0.0031308 else 1.055 * x ** (1 / 2.4) - 0.055
    return tuple(enc(v) for v in (r, g, bl))

def in_gamut(L, C, h):
    a, b = C * math.cos(math.radians(h)), C * math.sin(math.radians(h))
    l_ = L + 0.3963377774 * a + 0.2158037573 * b; m_ = L - 0.1055613458 * a - 0.0638541728 * b; s_ = L - 0.0894841775 * a - 1.2914855480 * b
    l, m, s = l_ ** 3, m_ ** 3, s_ ** 3
    rgb = (4.0767416621*l - 3.3077115913*m + 0.2309699292*s, -1.2684380046*l + 2.6097574011*m - 0.3413193965*s, -0.0041960863*l - 0.7034186147*m + 1.7076147010*s)
    return all(-0.001 <= v <= 1.001 for v in rgb)

def hexof(L, C, h):
    # reduce chroma until in sRGB gamut, keeping lightness and hue
    while C > 0 and not in_gamut(L, C, h):
        C -= 0.002
    r, g, b = oklch_to_srgb(L, max(C, 0), h)
    return "#%02x%02x%02x" % tuple(round(v * 255) for v in (r, g, b))

def lum(hx):
    v = [int(hx[i:i+2], 16) / 255 for i in (1, 3, 5)]
    v = [c / 12.92 if c <= 0.04045 else ((c + 0.055) / 1.055) ** 2.4 for c in v]
    return 0.2126 * v[0] + 0.7152 * v[1] + 0.0722 * v[2]

def ratio(a, b):
    x, y = sorted((lum(a), lum(b)), reverse=True)
    return (x + 0.05) / (y + 0.05)

# ---- Design inputs ------------------------------------------------------------------------------
# Neutral hue 215 (a faint brine blue-green), low chroma. Action is a deep "ink" of the same hue,
# shared by every app, so the per-app accent (D1) stays a small signal and never competes with
# status colours.
NH, NC = 215, 0.005   # light surfaces barely tinted; text and dark surfaces use more
AH = 240                      # action ink hue
STATUS = {"danger": 27, "success": 152, "warning": 75}
# Per-app accents (D1): (hue, lightness offset in light mode; dark mode uses -0.75 x the offset).
# Hues keep >= 22 degrees from status hues; offsets keep them apart under colour-vision deficiency
# (checked by accents.py: OKLab dE >= 0.10 normally, >= 0.05 under protan, deutan, tritan).
ACCENT_SETS = {
    "A": {"id": (300, -0.08), "deploy": (255, 0.04), "projects": (195, -0.04), "desk": (5, -0.08), "dash": (330, 0.04)},
    "B": {"id": (255, -0.08), "deploy": (185, 0.0), "projects": (125, -0.08), "desk": (5, -0.04), "dash": (325, 0.04)},
}
ACCENT_SET = os.environ.get("HALITE_ACCENTS", "B")   # B recommended (no purple for Halite ID, D7)
ACCENTS = ACCENT_SETS[ACCENT_SET]

def N(L, c=NC): return (L, c, NH)

MODES = {
 "light": dict(
   surface_page=N(0.982), surface_raised=N(1.0, 0), surface_container=N(0.958), surface_overlay=N(1.0, 0),
   surface_input=N(0.993, 0.004), surface_sunken=N(0.962), surface_inverse=N(0.25, 0.015),
   text_default=N(0.235, 0.018), text_muted=N(0.47, 0.018), text_inverse=N(0.96, 0.006),
   border_subtle=N(0.89), border_strong=N(0.60, 0.016),
   action_primary=(0.30, 0.045, AH), action_primary_hover=(0.38, 0.05, AH), action_primary_on=N(0.99, 0),
   action_primary_subtle=(0.935, 0.022, AH), action_primary_subtle_on=(0.30, 0.045, AH),
   danger=(0.52, 0.19, 27), danger_hover=(0.45, 0.17, 27), danger_on=N(0.99, 0), danger_subtle=(0.955, 0.025, 27), danger_subtle_on=(0.43, 0.16, 27),
   success=(0.50, 0.13, 152), success_subtle=(0.955, 0.035, 152), success_subtle_on=(0.40, 0.10, 152),
   warning=(0.53, 0.115, 70), warning_subtle=(0.965, 0.05, 85), warning_subtle_on=(0.43, 0.09, 65),
   info=N(0.40, 0.03), info_subtle=N(0.95), info_subtle_on=N(0.30, 0.02),
   overlay_scrim=N(0.20, 0.01),
   accent_L=0.52, accent_C=0.17, accent_subtle_L=0.94, accent_subtle_C=0.035, accent_on=N(0.99, 0),
 ),
 "dark": dict(
   surface_page=N(0.175, 0.012), surface_raised=N(0.21, 0.012), surface_container=N(0.235, 0.012), surface_overlay=N(0.26, 0.012),
   surface_input=N(0.20, 0.012), surface_sunken=N(0.155, 0.012), surface_inverse=N(0.93, 0.008),
   text_default=N(0.935, 0.008), text_muted=N(0.74, 0.014), text_inverse=N(0.22, 0.015),
   border_subtle=N(0.31, 0.012), border_strong=N(0.56, 0.014),
   action_primary=(0.89, 0.04, AH), action_primary_hover=(0.95, 0.03, AH), action_primary_on=(0.20, 0.03, AH),
   action_primary_subtle=(0.30, 0.04, AH), action_primary_subtle_on=(0.90, 0.035, AH),
   danger=(0.70, 0.16, 27), danger_hover=(0.76, 0.14, 27), danger_on=(0.19, 0.03, 27), danger_subtle=(0.28, 0.06, 27), danger_subtle_on=(0.86, 0.07, 27),
   success=(0.74, 0.14, 152), success_subtle=(0.27, 0.05, 152), success_subtle_on=(0.86, 0.08, 152),
   warning=(0.81, 0.13, 80), warning_subtle=(0.29, 0.05, 75), warning_subtle_on=(0.88, 0.09, 85),
   info=N(0.80, 0.03), info_subtle=N(0.26, 0.015), info_subtle_on=N(0.90, 0.01),
   overlay_scrim=N(0.08, 0.01),
   accent_L=0.74, accent_C=0.14, accent_subtle_L=0.30, accent_subtle_C=0.06, accent_on=N(0.18, 0.02),
 ),
}
# High contrast: same hues, more separation (muted text and borders move towards text; subtle
# fills get stronger edges in components; accents darker/lighter).
hc = dict(MODES["light"]); hc.update(
   surface_page=N(1.0, 0), surface_container=N(0.95), surface_sunken=N(0.95),
   text_default=N(0.16, 0.02), text_muted=N(0.33, 0.02), border_subtle=N(0.72), border_strong=N(0.40, 0.02),
   action_primary=(0.22, 0.05, AH), action_primary_hover=(0.30, 0.05, AH), action_primary_subtle_on=(0.22, 0.05, AH),
   danger=(0.44, 0.18, 27), danger_subtle_on=(0.36, 0.15, 27), success=(0.40, 0.11, 152), success_subtle_on=(0.33, 0.09, 152),
   warning=(0.43, 0.10, 65), warning_subtle_on=(0.36, 0.08, 60), info=N(0.30, 0.03),
   accent_L=0.42, accent_C=0.16)
MODES["light_hc"] = hc
dhc = dict(MODES["dark"]); dhc.update(
   surface_page=N(0.10, 0.01), surface_raised=N(0.14, 0.01), surface_container=N(0.17, 0.01), surface_overlay=N(0.19, 0.01), surface_input=N(0.12, 0.01),
   text_default=N(0.99, 0), text_muted=N(0.86, 0.01), border_subtle=N(0.48, 0.012), border_strong=N(0.75, 0.012),
   action_primary=(0.95, 0.03, AH), danger=(0.78, 0.14, 27), success=(0.82, 0.13, 152), warning=(0.87, 0.12, 85), info=N(0.88, 0.02),
   accent_L=0.82, accent_C=0.12)
MODES["dark_hc"] = dhc

def build(mode):
    m = MODES[mode]; out = {}
    for k, v in m.items():
        if k.startswith("accent_"): continue
        out[k.replace("_", ".")] = hexof(*v)
    out["accent.on"] = hexof(*m["accent_on"])
    f = 1 if mode.startswith("light") else -0.75
    for app, (h, dl) in ACCENTS.items():
        out[f"accent.{app}"] = hexof(m["accent_L"] + dl * f, m["accent_C"], h)
        out[f"accent.{app}.subtle"] = hexof(m["accent_subtle_L"], m["accent_subtle_C"], h)
    out["focus"] = "= accent of the app (D1)"
    return out

# ---- Required contrast pairs ----------------------------------------------------------------------
TEXT, UI = 4.5, 3.0
def checks(p, hcmode):
    T = 7.0 if hcmode else TEXT   # high-contrast modes aim at AAA for text
    surfaces = ["surface.page", "surface.raised", "surface.container", "surface.overlay", "surface.input", "surface.sunken"]
    req = []
    for s in surfaces:
        req += [("text.default", s, T), ("text.muted", s, TEXT if not hcmode else 7.0), ("border.strong", s, UI),
                ("action.primary", s, UI), ("danger", s, TEXT), ("success", s, TEXT), ("warning", s, TEXT), ("info", s, TEXT)]
        for app in ACCENTS: req.append((f"accent.{app}", s, UI))
    req += [("action.primary.on", "action.primary", T), ("action.primary.on", "action.primary.hover", T),
            ("action.primary.subtle.on", "action.primary.subtle", T), ("danger.on", "danger", TEXT), ("danger.on", "danger.hover", TEXT),
            ("danger.subtle.on", "danger.subtle", T), ("success.subtle.on", "success.subtle", T), ("warning.subtle.on", "warning.subtle", T),
            ("info.subtle.on", "info.subtle", T), ("text.inverse", "surface.inverse", T)]
    for app in ACCENTS:
        req += [("accent.on", f"accent.{app}", TEXT), ("text.default", f"accent.{app}.subtle", T)]
    return [(a, b, need, ratio(p[a], p[b])) for a, b, need in req]

def inverse_primary_checks(allp):
    """M3 inversePrimary = action.primary of the opposite mode, on surface.inverse (>= 4.5)."""
    pairs = {"light": "dark", "dark": "light", "light_hc": "dark_hc", "dark_hc": "light_hc"}
    return [(m, ratio(allp[o]["action.primary"], allp[m]["surface.inverse"])) for m, o in pairs.items()]

def accent_distance_checks(allp):
    import importlib.util
    spec = importlib.util.spec_from_file_location("acc", os.path.join(os.path.dirname(os.path.abspath(__file__)), "accents.py"))
    A = importlib.util.module_from_spec(spec); spec.loader.exec_module(A)
    res = []
    for mode in ("light", "dark"):
        d = A.distances({a: allp[mode][f"accent.{a}"] for a in ACCENTS})
        for k in A.KINDS:
            (a, b), v = min(d[k].items(), key=lambda x: x[1])
            res.append((mode, k, a, b, v, 0.10 if k == "normal" else 0.05))
    return res

if __name__ == "__main__":
    allp, fails = {}, 0
    for mode in MODES:
        p = build(mode); allp[mode] = p
        for a, b, need, r in checks(p, mode.endswith("hc")):
            if r < need:
                fails += 1; print(f"FAIL {mode:9} {a:26} on {b:24} {r:5.2f} < {need}")
    for m, r in inverse_primary_checks(allp):
        if r < 4.5: fails += 1; print(f"FAIL {m:9} inversePrimary on surface.inverse {r:.2f} < 4.5")
    for mode, k, a, b, v, need in accent_distance_checks(allp):
        if v < need: fails += 1; print(f"FAIL {mode:9} accents {a}/{b} under {k}: dE {v:.3f} < {need}")
    here = os.path.dirname(os.path.abspath(__file__))
    json.dump(allp, open(os.path.join(here, "palette.json"), "w"), indent=1)
    print(f"{fails} failures"); sys.exit(1 if fails else 0)
