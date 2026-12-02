"""Accent distance check: OKLab ΔE between app accents, normally and under protan/deutan/tritan
simulation (Machado et al. 2009, severity 1.0). Used by palette.py and to search hue sets."""
import math, itertools
import importlib.util, os
spec = importlib.util.spec_from_file_location("pal", os.path.join(os.path.dirname(os.path.abspath(__file__)), "palette.py"))

M = {
 "protan": [[0.152286, 1.052583, -0.204868], [0.114503, 0.786281, 0.099216], [-0.003882, -0.048116, 1.051998]],
 "deutan": [[0.367322, 0.860646, -0.227968], [0.280085, 0.672501, 0.047413], [-0.011820, 0.042940, 0.968881]],
 "tritan": [[1.255528, -0.076749, -0.178779], [-0.078411, 0.930809, 0.147602], [0.004733, 0.691367, 0.303900]],
}
def lin(c): return c / 12.92 if c <= 0.04045 else ((c + 0.055) / 1.055) ** 2.4
def hex_lin(hx): return [lin(int(hx[i:i+2], 16) / 255) for i in (1, 3, 5)]
def oklab(rgb):
    r, g, b = rgb
    l = 0.4122214708*r + 0.5363325363*g + 0.0514459929*b
    m = 0.2119034982*r + 0.6806995451*g + 0.1073969566*b
    s = 0.0883024619*r + 0.2817188376*g + 0.6299787005*b
    l, m, s = (max(v, 0) ** (1/3) for v in (l, m, s))
    return (0.2104542553*l + 0.7936177850*m - 0.0040720468*s, 1.9779984951*l - 2.4285922050*m + 0.4505937099*s, 0.0259040371*l + 0.7827717662*m - 0.8086757660*s)
def sim(rgb, kind):
    if kind == "normal": return rgb
    return [max(0, min(1, sum(M[kind][i][j] * rgb[j] for j in range(3)))) for i in range(3)]
def de(a, b): return math.dist(a, b)
KINDS = ("normal", "protan", "deutan", "tritan")
def distances(hexes):
    out = {}
    for k in KINDS:
        labs = {n: oklab(sim(hex_lin(h), k)) for n, h in hexes.items()}
        out[k] = {(a, b): de(labs[a], labs[b]) for a, b in itertools.combinations(hexes, 2)}
    return out
