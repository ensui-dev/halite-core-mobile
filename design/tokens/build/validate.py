"""Validates the Halite tokens against the DTCG 2025.10 rules we rely on, by resolving every
theme x app combination of halite.resolver.json: merge, structure, types, aliases.
Run: python3 validate.py [tokensdir]  -> exit 1 on any error. Also writes a sample CSS file."""
import json, os, re, sys, copy, itertools
T = os.path.abspath(sys.argv[1] if len(sys.argv) > 1 else os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
R = json.load(open(os.path.join(T, "halite.resolver.json")))
errors = []
assert R.get("version") == "2025.10", "resolver version must be 2025.10"

def load(ref): return json.load(open(os.path.join(T, ref["$ref"])))
def merge(a, b):
    for k, v in b.items():
        if isinstance(v, dict) and isinstance(a.get(k), dict) and "$value" not in v and "$value" not in a[k]:
            merge(a[k], v)
        else:
            a[k] = copy.deepcopy(v)
    return a
def resolve(inputs):
    tree = {}
    for step in R["resolutionOrder"]:
        kind, name = step["$ref"].split("/")[1:]
        if kind == "sets":
            for src in R["sets"][name]["sources"]: merge(tree, load(src))
        else:
            mod = R["modifiers"][name]; ctx = inputs.get(name, mod.get("default"))
            for src in mod["contexts"][ctx]: merge(tree, load(src))
    return tree

NAME = re.compile(r"^[^${}.][^{}.]*$")
def walk(node, path, inherited, out, where):
    if "$value" in node:
        kids = [k for k in node if not k.startswith("$")]
        if kids: errors.append(f"{where}: {'.'.join(path)} has $value and children {kids}")
        t = node.get("$type", inherited)
        if not t: errors.append(f"{where}: {'.'.join(path)} has no $type")
        out[".".join(path)] = (t, node["$value"]); return
    t = node.get("$type", inherited)
    for k, v in node.items():
        if k == "$root" and isinstance(v, dict):
            walk(v, path + ["$root"], t, out, where); continue
        if k.startswith("$"): continue
        if not NAME.match(k): errors.append(f"{where}: bad name {k!r} at {'.'.join(path)}")
        if isinstance(v, dict): walk(v, path + [k], t, out, where)
ALIAS = re.compile(r"^\{([^{}]+)\}$")
def deref(tokens, val, seen=()):
    if isinstance(val, str) and ALIAS.match(val):
        ref = ALIAS.match(val).group(1)
        if ref in seen: raise ValueError(f"circular alias {ref}")
        if ref not in tokens: raise KeyError(ref)
        return deref(tokens, tokens[ref][1], seen + (ref,))
    if isinstance(val, dict): return {k: deref(tokens, v, seen) for k, v in val.items()}
    return val
def check_type(name, t, v):
    ok = {"color": lambda v: isinstance(v, dict) and v.get("colorSpace") and len(v.get("components", [])) == 3,
          "dimension": lambda v: isinstance(v, dict) and v.get("unit") in ("px", "rem") and isinstance(v.get("value"), (int, float)),
          "duration": lambda v: isinstance(v, dict) and v.get("unit") in ("ms", "s"),
          "cubicBezier": lambda v: isinstance(v, list) and len(v) == 4 and 0 <= v[0] <= 1 and 0 <= v[2] <= 1,
          "fontFamily": lambda v: isinstance(v, (str, list)), "number": lambda v: isinstance(v, (int, float)),
          "typography": lambda v: all(k in v for k in ("fontFamily", "fontSize", "fontWeight", "lineHeight")),
          "transition": lambda v: all(k in v for k in ("duration", "delay", "timingFunction")),
          "shadow": lambda v: all(k in v for k in ("color", "offsetX", "offsetY", "blur", "spread"))}.get(t)
    if ok is None: errors.append(f"{name}: unknown type {t}")
    elif not ok(v): errors.append(f"{name}: value doesn't match {t}: {str(v)[:80]}")

themes = list(R["modifiers"]["theme"]["contexts"]); apps = list(R["modifiers"]["app"]["contexts"])
count = None
for th, app in itertools.product(themes, apps):
    where = f"[{th}/{app}]"; tree = resolve({"theme": th, "app": app}); tokens = {}
    walk(tree, [], None, tokens, where)
    for name, (t, v) in tokens.items():
        try: rv = deref(tokens, v)
        except (KeyError, ValueError) as e: errors.append(f"{where} {name}: unresolved alias {e}"); continue
        if t: check_type(f"{where} {name}", t, rv)
    count = len(tokens)
    if True:  # CSS for every combination (tokens/build/css/<theme>-<app>.css); sample-light-cicd.css kept
        css = [":root {"]
        for name, (t, v) in sorted(tokens.items()):
            rv = deref(tokens, v); var = "--halite-" + name.replace(".$root", "").replace(".", "-")
            if t == "color": css.append(f"  {var}: {rv['hex']};")
            elif t == "dimension": css.append(f"  {var}: {rv['value']/16:g}rem;" if name.startswith(('type', 'space')) else f"  {var}: {rv['value']}px;")
            elif t == "duration": css.append(f"  {var}: {rv['value']}{rv['unit']};")
            elif t == "cubicBezier": css.append(f"  {var}: cubic-bezier({', '.join(map(str, rv))});")
        css.append("}")
        d = os.path.join(os.path.dirname(os.path.abspath(__file__)), "css"); os.makedirs(d, exist_ok=True)
        open(os.path.join(d, f"{th}-{app}.css"), "w").write("\n".join(css) + "\n")
        if (th, app) == ("light", "cicd"):
            open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "sample-light-cicd.css"), "w").write("\n".join(css) + "\n")
# every Material 3 ColorScheme slot claimed exactly once (per theme, app included)
M3_SLOTS = ("primary onPrimary primaryContainer onPrimaryContainer inversePrimary secondary onSecondary secondaryContainer onSecondaryContainer "
            "tertiary onTertiary tertiaryContainer onTertiaryContainer background onBackground surface onSurface surfaceVariant onSurfaceVariant "
            "surfaceTint inverseSurface inverseOnSurface error onError errorContainer onErrorContainer outline outlineVariant scrim surfaceBright "
            "surfaceContainer surfaceContainerHigh surfaceContainerHighest surfaceContainerLow surfaceContainerLowest surfaceDim primaryFixed "
            "primaryFixedDim onPrimaryFixed onPrimaryFixedVariant secondaryFixed secondaryFixedDim onSecondaryFixed onSecondaryFixedVariant "
            "tertiaryFixed tertiaryFixedDim onTertiaryFixed onTertiaryFixedVariant").split()
def claims(node, out):
    if isinstance(node, dict):
        ext = node.get("$extensions", {}).get("dev.ensui.halite", {})
        for k in ("m3", "m3FromOppositeTheme"):
            if isinstance(ext.get(k), list) and "$value" in node: out.extend(ext[k])
        for k, x in node.items():
            if k != "$extensions": claims(x, out)
for th in themes:
    got = []; claims(resolve({"theme": th, "app": apps[0]}).get("color", {}), got)
    from collections import Counter
    c = Counter(got)
    missing = [s for s in M3_SLOTS if c[s] == 0]; dup = [s for s, n in c.items() if n > 1]; extra = [s for s in c if s not in M3_SLOTS]
    if missing or dup or extra: errors.append(f"[{th}] M3 slots: missing {missing} duplicated {dup} unknown {extra}")
print(f"{len(themes)} themes x {len(apps)} apps resolved, {count} tokens each, {len(errors)} errors")
for e in errors[:30]: print("ERROR", e)
sys.exit(1 if errors else 0)
